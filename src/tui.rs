//! Interfaccia TUI di Skola Qyal: loop principale, gestione input, tab multitasking,
//! turni asincroni, approvazioni e integrazione con Kimih.

use crate::agent::{
    self, ChatTurnInput, EventSink, MediaKind, MediaMode, TurnCtx, TurnOutput, UiEvent,
};
use crate::app::{self, CliOptions, PendingAttachment};
use crate::commands::{self, Action, Session};
use crate::kimih::{Kimih, MascotState};
use crate::screen::TerminalGuard;
use crate::store::{self, AttachmentMeta, Message, Store};
use crate::tools::{
    self, ApprovalDecision, ApprovalRequest, ApprovalResponder, Approver, ChannelApprover, ToolCall,
};
use crossterm::event::{
    self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent,
    MouseEventKind,
};
use ratatui::backend::CrosstermBackend;
use ratatui::layout::Rect;
use ratatui::Terminal;
use std::fs;
use std::io::{self, Stdout};
use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, Notify};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// Numero massimo di tab aperte (e quindi di pannelli in tiling).
pub const MAX_TABS: usize = 5;
/// Righe di scroll per ogni tacca della rotellina.
const WHEEL_SCROLL_LINES: u16 = 3;

/// Stato del turno in corso (o appena concluso) mostrato nella chat.
#[derive(Clone, Debug, Default)]
pub struct LiveTurn {
    pub model_label: Option<String>,
    pub thinking: Option<String>,
    pub route_note: Option<String>,
    pub raw_text: String,
    pub tool_log: Vec<(bool, String)>,
    pub current_tool: Option<String>,
    pub status: Option<String>,
    pub error: Option<String>,
}

impl LiveTurn {
    pub fn is_empty(&self) -> bool {
        self.model_label.is_none()
            && self.thinking.is_none()
            && self.route_note.is_none()
            && self.raw_text.is_empty()
            && self.tool_log.is_empty()
            && self.current_tool.is_none()
            && self.status.is_none()
            && self.error.is_none()
    }
}

pub struct PendingApproval {
    pub req: ApprovalRequest,
    pub responder: ApprovalResponder,
}

/// Aree cliccabili rilevate durante l'ultimo disegno della TUI.
#[derive(Clone, Debug, Default)]
pub struct UiHits {
    pub tabs: Vec<(usize, Rect)>,
    pub new_tab: Option<Rect>,
    pub close_tab: Option<Rect>,
    pub tile: Option<Rect>,
    pub panes: Vec<(usize, Rect)>,
    pub approval: Option<ApprovalHits>,
    pub autocomplete: Option<AutocompleteHits>,
    pub input: Option<Rect>,
}

#[derive(Clone, Debug)]
pub struct ApprovalHits {
    pub yes: Rect,
    pub no: Rect,
    pub always: Rect,
}

#[derive(Clone, Debug)]
pub struct AutocompleteHits {
    pub rect: Rect,
    pub rows: usize,
}

fn hit(rect: Rect, col: u16, row: u16) -> bool {
    col >= rect.x
        && col < rect.x.saturating_add(rect.width)
        && row >= rect.y
        && row < rect.y.saturating_add(rect.height)
}

/// Stato indipendente di una tab: sessione/chat, modello/config, modalità, input,
/// turno in corso, approvazioni e Kimih.
pub struct TabState {
    pub id: usize,
    pub session: Session,
    pub live: LiveTurn,
    pub busy: bool,
    pub scroll_back: u16,
    pub input: String,
    pub cursor: usize,
    pub autocomplete_idx: usize,
    pub kimih: Kimih,
    pub pending_approval: Option<PendingApproval>,
    pub history_pos: Option<usize>,
    pub history_draft: String,
    pub happy_deadline: Option<Instant>,
    pub cancel: Arc<AtomicBool>,
    pub cancel_notify: Arc<Notify>,
    pub approver: Arc<dyn Approver>,
}

impl Deref for TabState {
    type Target = Session;
    fn deref(&self) -> &Session {
        &self.session
    }
}

impl DerefMut for TabState {
    fn deref_mut(&mut self) -> &mut Session {
        &mut self.session
    }
}

impl TabState {
    pub fn new(id: usize, session: Session, approver: Arc<dyn Approver>) -> Self {
        Self {
            id,
            session,
            live: LiveTurn::default(),
            busy: false,
            scroll_back: 0,
            input: String::new(),
            cursor: 0,
            autocomplete_idx: 0,
            kimih: Kimih::new(),
            pending_approval: None,
            history_pos: None,
            history_draft: String::new(),
            happy_deadline: None,
            cancel: Arc::new(AtomicBool::new(false)),
            cancel_notify: Arc::new(Notify::new()),
            approver,
        }
    }

    fn push_user_message(
        &mut self,
        display: String,
        title_src: &str,
        attachments: Vec<AttachmentMeta>,
    ) {
        let mut m = Message::user(display);
        m.attachments = attachments;
        if self.session.current.title.trim().is_empty()
            || self.session.current.title == "Nuova chat"
        {
            let t = store::generate_title(title_src);
            if !t.trim().is_empty() {
                self.session.current.title = t;
            }
        }
        self.session.current.messages.push(m);
    }

    fn push_system(&mut self, text: String) {
        self.session
            .current
            .messages
            .push(commands::system_notice(text));
    }

    fn take_pending(&mut self) -> (Vec<String>, String, Vec<AttachmentMeta>) {
        let drained: Vec<PendingAttachment> = self.session.pending.drain(..).collect();
        let mut images = Vec::new();
        let mut texts = Vec::new();
        let mut metas = Vec::new();
        for att in drained {
            metas.push(att.meta.clone());
            if let Some(d) = att.data_url {
                images.push(d);
            }
            if let Some(t) = att.injected_text {
                texts.push(t);
            }
        }
        (images, texts.join("\n\n"), metas)
    }

    fn commit_turn(&mut self, out: TurnOutput) {
        self.busy = false;
        self.pending_approval = None;
        self.live = LiveTurn::default();
        let temp = self.session.current.temp;
        let mut notes = out.notes.clone();
        if !temp && !out.memories.is_empty() {
            self.session.store.refresh_memory();
            let mut saved_any = false;
            for mem in &out.memories {
                if self.session.store.add_memory(mem) {
                    saved_any = true;
                    notes.push(format!("🧠 Memoria salvata: {mem}"));
                }
            }
            if saved_any {
                let _ = self.session.store.save_memory();
            }
        }
        let has_content = !out.content.trim().is_empty();
        if has_content || !out.media.is_empty() || !out.files.is_empty() {
            let mut m = Message::assistant(out.content.clone());
            m.model = out.model.clone();
            m.thinking = out.thinking.clone();
            m.notes = notes.clone();
            m.media = out.media.clone();
            m.files = out.files.clone();
            self.session.current.messages.push(m);
        }
        if let Some(err) = &out.error {
            if !notes.iter().any(|n| n.contains(err)) {
                self.push_system(format!("⚠ {err}"));
            }
            if err.to_lowercase().contains("annullat") {
                self.kimih.set_state(MascotState::Idle);
                self.happy_deadline = None;
            }
        }
        self.session.persist_current();
        self.scroll_back = 0;
    }

    fn handle_ui_event(&mut self, ev: UiEvent) {
        match ev {
            UiEvent::Route {
                note,
                model,
                thinking,
            } => {
                self.live.model_label = Some(model);
                self.live.thinking = Some(thinking);
                self.live.route_note = Some(note);
            }
            UiEvent::State(s) => {
                self.kimih.set_state(s);
                if s == MascotState::Happy {
                    self.happy_deadline = Some(Instant::now() + Duration::from_millis(2200));
                } else {
                    self.happy_deadline = None;
                }
            }
            UiEvent::TextDelta(d) => {
                if self.live.raw_text.len() < 600_000 {
                    self.live.raw_text.push_str(&d);
                }
            }
            UiEvent::ToolStarted(s) => {
                self.live.current_tool = Some(s);
                self.live.status = None;
            }
            UiEvent::ToolFinished { ok, summary } => {
                self.live.current_tool = None;
                self.live.tool_log.push((ok, summary));
            }
            UiEvent::Status(s) => {
                self.live.status = Some(s);
            }
            UiEvent::Done(out) => self.commit_turn(*out),
            UiEvent::Error(e) => {
                self.live.error = Some(e);
            }
        }
    }

    fn on_approval_request(&mut self, req: ApprovalRequest, responder: ApprovalResponder) {
        if self.pending_approval.is_some() {
            let _ = responder.send(ApprovalDecision::No);
            return;
        }
        self.kimih.set_state(MascotState::Working);
        self.live.current_tool = Some(format!("{} · {}", req.tool, req.title));
        self.pending_approval = Some(PendingApproval { req, responder });
    }

    fn resolve_approval(&mut self, decision: ApprovalDecision) {
        if let Some(p) = self.pending_approval.take() {
            let _ = p.responder.send(decision);
            if decision == ApprovalDecision::Always {
                self.session.session_auto.store(true, Ordering::SeqCst);
            }
            self.live.status = Some(
                match decision {
                    ApprovalDecision::Yes => "Approvato",
                    ApprovalDecision::No => "Rifiutato",
                    ApprovalDecision::Always => "Approvato per tutta la sessione",
                }
                .into(),
            );
        }
    }

    fn request_cancel(&mut self) {
        if !self.busy {
            return;
        }
        self.cancel.store(true, Ordering::SeqCst);
        self.cancel_notify.notify_waiters();
        self.cancel_notify.notify_one();
        if let Some(p) = self.pending_approval.take() {
            let _ = p.responder.send(ApprovalDecision::No);
        }
        self.live.status = Some("Annullamento in corso…".into());
    }

    fn on_tick(&mut self) {
        self.kimih.tick();
        if let Some(deadline) = self.happy_deadline {
            if Instant::now() >= deadline {
                self.happy_deadline = None;
                if !self.busy && self.kimih.state == MascotState::Happy {
                    self.kimih.set_state(MascotState::Idle);
                }
            }
        }
    }

    fn insert_text(&mut self, text: &str) {
        let clean: String = text
            .chars()
            .map(|c| {
                if c == '\n' || c == '\r' || c == '\t' {
                    ' '
                } else {
                    c
                }
            })
            .filter(|c| !c.is_control())
            .collect();
        if clean.is_empty() {
            return;
        }
        let cursor = self.cursor.min(self.input.len());
        self.input.insert_str(cursor, &clean);
        self.cursor = cursor + clean.len();
        self.autocomplete_idx = 0;
        self.history_pos = None;
    }

    fn insert_char(&mut self, c: char) {
        let cursor = self.cursor.min(self.input.len());
        self.input.insert(cursor, c);
        self.cursor = cursor + c.len_utf8();
        self.autocomplete_idx = 0;
        self.history_pos = None;
    }

    fn delete_word_before(&mut self) {
        let cursor = self.cursor.min(self.input.len());
        let before = &self.input[..cursor];
        let trimmed = before.trim_end();
        let pos = trimmed
            .rfind(char::is_whitespace)
            .map(|i| {
                i + trimmed[i..]
                    .chars()
                    .next()
                    .map(|c| c.len_utf8())
                    .unwrap_or(0)
            })
            .unwrap_or(0);
        self.input.replace_range(pos..cursor, "");
        self.cursor = pos;
        self.autocomplete_idx = 0;
    }

    /// Scorre la chat di `lines` righe (su = verso i messaggi precedenti).
    fn scroll_chat(&mut self, up: bool, lines: u16) {
        if up {
            self.scroll_back = self.scroll_back.saturating_add(lines).min(600);
        } else {
            self.scroll_back = self.scroll_back.saturating_sub(lines);
        }
    }
}

pub type UiSender = mpsc::UnboundedSender<(usize, UiEvent)>;
pub type ApproverFactory = Arc<dyn Fn(usize) -> Arc<dyn Approver> + Send + Sync>;

pub struct App {
    pub tabs: Vec<TabState>,
    pub active: usize,
    pub next_tab_id: usize,
    pub tiled: bool,
    pub history: Vec<String>,
    pub should_quit: bool,
    pub ui_tx: UiSender,
    pub approver_factory: ApproverFactory,
    pub yes: bool,
    pub hits: UiHits,
}

impl Deref for App {
    type Target = TabState;
    fn deref(&self) -> &TabState {
        &self.tabs[self.active]
    }
}

impl DerefMut for App {
    fn deref_mut(&mut self) -> &mut TabState {
        &mut self.tabs[self.active]
    }
}

impl App {
    pub fn new(
        store: Store,
        workspace: PathBuf,
        ui_tx: UiSender,
        approver_factory: ApproverFactory,
        yes: bool,
    ) -> Self {
        let session_auto = Arc::new(AtomicBool::new(yes));
        let session = Session::new(store, workspace, session_auto);
        let history = load_history(&session.store.data_dir);
        let approver = approver_factory(0);
        let tab = TabState::new(0, session, approver);
        Self {
            tabs: vec![tab],
            active: 0,
            next_tab_id: 1,
            tiled: false,
            history,
            should_quit: false,
            ui_tx,
            approver_factory,
            yes,
            hits: UiHits::default(),
        }
    }

    pub fn tab(&self) -> &TabState {
        &self.tabs[self.active]
    }

    pub fn tab_mut(&mut self) -> &mut TabState {
        &mut self.tabs[self.active]
    }

    pub fn tab_by_id_mut(&mut self, id: usize) -> Option<&mut TabState> {
        self.tabs.iter_mut().find(|t| t.id == id)
    }

    pub fn mascot_allowed(&self) -> bool {
        self.tab().session.store.config.mascot
    }

    pub fn show_kimih_panel(&self, area: Rect) -> bool {
        self.mascot_allowed() && area.width >= 76 && area.height >= 20
    }

    pub fn autocomplete(&self) -> Vec<(String, String)> {
        let tab = self.tab();
        if tab.busy || tab.pending_approval.is_some() {
            return Vec::new();
        }
        let t = tab.input.trim_start();
        if !t.starts_with('/') || t.chars().any(|c| c.is_whitespace()) {
            return Vec::new();
        }
        let q = t.to_ascii_lowercase();
        app::COMMANDS
            .iter()
            .filter(|(n, _)| n.starts_with(&q))
            .take(16)
            .map(|(n, d)| (n.to_string(), d.to_string()))
            .collect()
    }

    // ------------------------------------------------------------------
    // Gestione tab
    // ------------------------------------------------------------------
    pub fn new_tab(&mut self) {
        if self.tabs.len() >= MAX_TABS {
            self.tabs[self.active]
                .push_system(format!("⚠ Massimo {MAX_TABS} tab aperte in tiling."));
            return;
        }
        let id = self.next_tab_id;
        let (store, workspace, mode) = {
            let active = self.tab();
            let mut store = active.session.store.clone();
            store.refresh_chats();
            store.refresh_memory();
            (
                store,
                active.session.workspace.clone(),
                active.session.media_mode,
            )
        };
        let mut session = Session::new(store, workspace, Arc::new(AtomicBool::new(self.yes)));
        session.current = store::Chat::new("Nuova chat");
        session.media_mode = mode;
        let approver = (self.approver_factory)(id);
        self.tabs.push(TabState::new(id, session, approver));
        self.next_tab_id += 1;
        self.active = self.tabs.len() - 1;
        // Con due tab si apre subito la vista double-tab in tiling.
        if self.tabs.len() == 2 {
            self.tiled = true;
        }
    }

    pub fn close_tab(&mut self) {
        if self.tabs.len() <= 1 {
            self.tabs[self.active]
                .push_system("⚠ È aperta una sola tab: usa /quit o Ctrl+C per uscire.".into());
            return;
        }
        let closed_id = {
            let tab = &mut self.tabs[self.active];
            if let Some(p) = tab.pending_approval.take() {
                let _ = p.responder.send(ApprovalDecision::No);
            }
            if tab.busy {
                tab.request_cancel();
            }
            tab.session.persist_current();
            tab.id
        };
        self.tabs.remove(self.active);
        if self.active >= self.tabs.len() {
            self.active = self.tabs.len() - 1;
        }
        if self.tabs.len() <= 1 {
            self.tiled = false;
        }
        self.tabs[self.active].push_system(format!("Tab #{closed_id} chiusa."));
    }

    pub fn switch_tab(&mut self, index: usize) {
        if index < self.tabs.len() {
            self.active = index;
        }
    }

    pub fn next_tab(&mut self) {
        if self.tabs.len() > 1 {
            self.active = (self.active + 1) % self.tabs.len();
        }
    }

    pub fn prev_tab(&mut self) {
        if self.tabs.len() > 1 {
            self.active = if self.active == 0 {
                self.tabs.len() - 1
            } else {
                self.active - 1
            };
        }
    }

    pub fn toggle_tiled(&mut self) {
        if self.tabs.len() <= 1 {
            self.tiled = false;
            self.tabs[self.active].push_system("Apri almeno 2 tab (Ctrl+T) per il tiling.".into());
            return;
        }
        self.tiled = !self.tiled;
        let state = if self.tiled {
            "tiling attivo"
        } else {
            "vista singola"
        };
        self.tabs[self.active].push_system(format!("Layout: {state}."));
    }

    fn tabs_summary(&self) -> String {
        let mut s = format!(
            "### Tab ({}/{}) — layout: {}\n",
            self.tabs.len(),
            MAX_TABS,
            if self.tiled { "tiling" } else { "singola" }
        );
        for (i, tab) in self.tabs.iter().enumerate() {
            let mark = if i == self.active { "● " } else { "◦ " };
            let state = if tab.busy { " · in corso" } else { "" };
            let model = tab.session.store.config.model.as_deref().unwrap_or("auto");
            s.push_str(&format!(
                "- {mark}#{} **{}** · {} · modello {}{}\n",
                i + 1,
                tab.session.current.title,
                tab.session.media_mode.label(),
                model,
                state
            ));
        }
        s.push_str("\nScorciatoie: Ctrl+T nuova · Ctrl+X chiude · Alt+←/→ o Alt+1…5 cambia · Ctrl+G tiling (fino a 5 tab).");
        s
    }

    fn run_tab_command(&mut self, text: &str) -> bool {
        let mut parts = text.split_whitespace();
        let Some(cmd) = parts.next() else {
            return false;
        };
        if !matches!(cmd.to_ascii_lowercase().as_str(), "/tab" | "/tabs") {
            return false;
        }
        let arg = parts.next().unwrap_or("").to_ascii_lowercase();
        let extra = parts.next().unwrap_or("").to_ascii_lowercase();
        match arg.as_str() {
            "" | "list" | "ls" => {
                let s = self.tabs_summary();
                self.tabs[self.active].push_system(s);
            }
            "new" | "open" => self.new_tab(),
            "close" | "kill" | "del" => self.close_tab(),
            "next" => {
                self.next_tab();
                self.tabs[self.active].push_system(format!("Tab attiva: #{}", self.active + 1));
            }
            "prev" | "previous" => {
                self.prev_tab();
                self.tabs[self.active].push_system(format!("Tab attiva: #{}", self.active + 1));
            }
            "tile" | "tiling" | "grid" => {
                let on = match extra.as_str() {
                    "on" | "1" | "true" => true,
                    "off" | "0" | "false" => false,
                    _ => !self.tiled,
                };
                self.tiled = on && self.tabs.len() > 1;
                let msg = if self.tiled {
                    "Layout tiling attivo (fino a 5 tab)."
                } else if on {
                    "Apri almeno 2 tab per il tiling."
                } else {
                    "Layout singolo attivo."
                };
                self.tabs[self.active].push_system(msg.into());
            }
            "single" => {
                self.tiled = false;
                self.tabs[self.active].push_system("Layout singolo attivo.".into());
            }
            n => match n.parse::<usize>() {
                Ok(i) if i >= 1 && i <= self.tabs.len() => {
                    self.switch_tab(i - 1);
                    self.tabs[self.active].push_system(format!("Tab attiva: #{}", self.active + 1));
                }
                _ => {
                    self.tabs[self.active]
                        .push_system("Uso: /tab [new|close|next|prev|<n>|tile [on|off]].".into());
                }
            },
        }
        true
    }

    // ------------------------------------------------------------------
    // Ciclo di vita del turno
    // ------------------------------------------------------------------
    fn begin_turn(&mut self) -> TurnCtx {
        let ui_tx = self.ui_tx.clone();
        let tab = &mut self.tabs[self.active];
        tab.busy = true;
        tab.live = LiveTurn::default();
        tab.scroll_back = 0;
        tab.happy_deadline = None;
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_notify = Arc::new(Notify::new());
        tab.cancel = cancel.clone();
        tab.cancel_notify = cancel_notify.clone();
        let sink = EventSink::tui(tab.id, ui_tx);
        commands::make_ctx(
            &tab.session,
            cancel,
            cancel_notify,
            tab.approver.clone(),
            sink,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn launch_agent(
        &mut self,
        prompt: String,
        force_agent: bool,
        speak_reply: bool,
        search: Option<String>,
        display: String,
        title_src: String,
        take_attachments: bool,
    ) {
        let input = {
            let tab = &mut self.tabs[self.active];
            let history = app::history_for_llm(&tab.session.current);
            let (images, attachment_text, metas) = if take_attachments {
                tab.take_pending()
            } else {
                (Vec::new(), String::new(), Vec::new())
            };
            tab.push_user_message(display, &title_src, metas);
            let config = tab.session.store.config.clone();
            let memory = tab.session.store.memory.clone();
            let lang = crate::jyaq::resolve_lang(&config.response_lang, &title_src).to_string();
            let agent_on = force_agent || config.agent;
            let mode_note = if speak_reply {
                Some("Modalità voce attiva: la risposta verrà letta ad alta voce.".to_string())
            } else {
                None
            };
            ChatTurnInput {
                prompt,
                history,
                images,
                attachment_text,
                config,
                memory,
                agent: agent_on,
                lang,
                mode: tab.session.media_mode,
                mode_note,
                search_results: None,
                speak_reply,
            }
        };
        let ctx = self.begin_turn();
        let sink = ctx.sink.clone();
        tokio::spawn(async move {
            let out = match search {
                Some(q) => agent::run_search_turn(ctx, input, q).await,
                None => agent::run_agent_turn(ctx, input).await,
            };
            sink.send(UiEvent::Done(Box::new(out)));
        });
    }

    fn launch_media(&mut self, kind: MediaKind, prompt: String, display: String) {
        let lang = {
            let tab = &mut self.tabs[self.active];
            tab.push_user_message(display, &prompt, Vec::new());
            tab.session.store.config.response_lang.clone()
        };
        let ctx = self.begin_turn();
        let sink = ctx.sink.clone();
        tokio::spawn(async move {
            let out = agent::run_media_task(ctx, kind, prompt, lang).await;
            sink.send(UiEvent::Done(Box::new(out)));
        });
    }

    fn launch_direct_tool(&mut self, call: ToolCall, display: String) {
        let title_src = call.target();
        {
            let tab = &mut self.tabs[self.active];
            tab.push_user_message(display, &title_src, Vec::new());
        }
        let ctx = self.begin_turn();
        let sink = ctx.sink.clone();
        tokio::spawn(async move {
            let out = agent::run_direct_tool(ctx, call).await;
            sink.send(UiEvent::Done(Box::new(out)));
        });
    }

    fn launch_tree(&mut self, path: String, display: String) {
        {
            let tab = &mut self.tabs[self.active];
            tab.push_user_message(display, &path, Vec::new());
        }
        let ctx = self.begin_turn();
        tokio::spawn(async move {
            ctx.sink.send(UiEvent::State(MascotState::Working));
            ctx.sink
                .send(UiEvent::ToolStarted(format!("tree · {path}")));
            let exec = ctx.executor();
            let res = tools::tree_text(&exec, &path, 4);
            let out = match res {
                Ok(tree) => {
                    let summary = format!("tree · {path}");
                    ctx.sink.send(UiEvent::ToolFinished {
                        ok: true,
                        summary: summary.clone(),
                    });
                    TurnOutput {
                        content: format!("```\n{}\n```", tree.trim_end()),
                        notes: vec![format!("⚙ {summary}")],
                        ..Default::default()
                    }
                }
                Err(e) => {
                    ctx.sink.send(UiEvent::ToolFinished {
                        ok: false,
                        summary: format!("tree · {path}"),
                    });
                    TurnOutput {
                        error: Some(e),
                        ..Default::default()
                    }
                }
            };
            ctx.sink.send(UiEvent::State(if out.error.is_some() {
                MascotState::Error
            } else {
                MascotState::Happy
            }));
            ctx.sink.send(UiEvent::Done(Box::new(out)));
        });
    }

    fn launch_doctor(&mut self) {
        let (
            config,
            data_dir,
            config_dir,
            output_dir,
            backups_dir,
            workspace,
            memory_count,
            chats_count,
        ) = {
            let tab = &mut self.tabs[self.active];
            tab.push_user_message("/doctor".into(), "doctor", Vec::new());
            let store = &tab.session.store;
            (
                store.config.clone(),
                store.data_dir.clone(),
                store.config_dir.clone(),
                store.output_dir(),
                store.backups_dir(),
                tab.session.workspace.clone(),
                store.memory.len(),
                store.chats.iter().filter(|c| !c.temp).count(),
            )
        };
        let ctx = self.begin_turn();
        tokio::spawn(async move {
            ctx.sink.send(UiEvent::State(MascotState::Working));
            ctx.sink
                .send(UiEvent::Status("🩺 Controllo backend e strumenti…".into()));
            let report = app::doctor_report(
                &ctx.api,
                &config,
                &data_dir,
                &config_dir,
                &output_dir,
                &backups_dir,
                &workspace,
                memory_count,
                chats_count,
            )
            .await;
            let out = TurnOutput {
                content: report,
                notes: vec!["🩺 Diagnostica completata".into()],
                ..Default::default()
            };
            ctx.sink.send(UiEvent::State(MascotState::Happy));
            ctx.sink.send(UiEvent::Done(Box::new(out)));
        });
    }

    // ------------------------------------------------------------------
    // Eventi
    // ------------------------------------------------------------------
    fn handle_ui_event(&mut self, tab_id: usize, ev: UiEvent) {
        if let Some(tab) = self.tab_by_id_mut(tab_id) {
            tab.handle_ui_event(ev);
        }
    }

    fn on_approval_request(
        &mut self,
        tab_id: usize,
        req: ApprovalRequest,
        responder: ApprovalResponder,
    ) {
        if let Some(tab) = self.tab_by_id_mut(tab_id) {
            tab.on_approval_request(req, responder);
        } else {
            let _ = responder.send(ApprovalDecision::No);
        }
    }

    fn resolve_approval(&mut self, decision: ApprovalDecision) {
        self.tabs[self.active].resolve_approval(decision);
    }

    fn request_cancel(&mut self) {
        self.tabs[self.active].request_cancel();
    }

    fn on_tick(&mut self) {
        for tab in &mut self.tabs {
            tab.on_tick();
        }
    }

    fn handle_term_event(&mut self, ev: Event) {
        match ev {
            Event::Key(k) if k.kind != KeyEventKind::Release => self.handle_key(k),
            Event::Paste(s) => {
                let tab = &mut self.tabs[self.active];
                if tab.pending_approval.is_none() && !tab.busy {
                    tab.insert_text(&s);
                }
            }
            Event::Mouse(m) => self.handle_mouse(m),
            _ => {}
        }
    }

    fn handle_key(&mut self, key: KeyEvent) {
        let mods = key.modifiers;
        let ctrl = mods.contains(KeyModifiers::CONTROL);
        let alt = mods.contains(KeyModifiers::ALT);

        // Scorciatoie globali delle tab, valide anche con una modale aperta.
        if ctrl && !alt {
            match key.code {
                KeyCode::Char(c) if c.to_ascii_lowercase() == 't' => {
                    self.new_tab();
                    return;
                }
                KeyCode::Char(c) if c.to_ascii_lowercase() == 'x' => {
                    self.close_tab();
                    return;
                }
                KeyCode::Char(c) if c.to_ascii_lowercase() == 'g' => {
                    self.toggle_tiled();
                    return;
                }
                _ => {}
            }
        }
        if alt {
            match key.code {
                KeyCode::Left => self.prev_tab(),
                KeyCode::Right => self.next_tab(),
                KeyCode::Char(c) => {
                    if let Some(d) = c.to_digit(10) {
                        if d >= 1 {
                            self.switch_tab(d as usize - 1);
                        }
                    }
                }
                _ => {}
            }
            return;
        }

        if self.tabs[self.active].pending_approval.is_some() {
            match key.code {
                KeyCode::Char(c) if ctrl && c.eq_ignore_ascii_case(&'c') => self.request_cancel(),
                KeyCode::Char(c) => match c.to_ascii_lowercase() {
                    's' | 'y' => self.resolve_approval(ApprovalDecision::Yes),
                    'n' => self.resolve_approval(ApprovalDecision::No),
                    'a' => self.resolve_approval(ApprovalDecision::Always),
                    _ => {}
                },
                KeyCode::Esc => self.resolve_approval(ApprovalDecision::No),
                KeyCode::Enter => self.resolve_approval(ApprovalDecision::Yes),
                _ => {}
            }
            return;
        }

        if ctrl {
            match key.code {
                KeyCode::Char(c) if c.eq_ignore_ascii_case(&'c') => {
                    if self.tabs[self.active].busy {
                        self.request_cancel();
                    } else {
                        self.should_quit = true;
                    }
                }
                KeyCode::Char(c) if c.eq_ignore_ascii_case(&'d') => {
                    let tab = &self.tabs[self.active];
                    if tab.input.is_empty() && !tab.busy {
                        self.should_quit = true;
                    }
                }
                KeyCode::Char('a') => {
                    self.tabs[self.active].cursor = 0;
                }
                KeyCode::Char('e') => {
                    let tab = &mut self.tabs[self.active];
                    tab.cursor = tab.input.len();
                }
                KeyCode::Char('u') => {
                    let tab = &mut self.tabs[self.active];
                    let c = tab.cursor.min(tab.input.len());
                    tab.input.replace_range(..c, "");
                    tab.cursor = 0;
                    tab.autocomplete_idx = 0;
                }
                KeyCode::Char('k') => {
                    let tab = &mut self.tabs[self.active];
                    let c = tab.cursor.min(tab.input.len());
                    tab.input.truncate(c);
                }
                KeyCode::Char('w') => {
                    self.tabs[self.active].delete_word_before();
                }
                // Scorciatoie alternative per cambiare tab, utili anche se il
                // terminale non invia Alt+freccia o Alt+numero.
                KeyCode::PageUp | KeyCode::Left => self.prev_tab(),
                KeyCode::PageDown | KeyCode::Right => self.next_tab(),
                KeyCode::Char(c) if c.eq_ignore_ascii_case(&'n') => self.next_tab(),
                KeyCode::Char(c) if c.eq_ignore_ascii_case(&'p') => self.prev_tab(),
                _ => {}
            }
            return;
        }

        match key.code {
            KeyCode::Esc => {
                if self.tabs[self.active].busy {
                    self.request_cancel();
                } else {
                    let tab = &mut self.tabs[self.active];
                    if !tab.input.is_empty() {
                        tab.input.clear();
                        tab.cursor = 0;
                        tab.autocomplete_idx = 0;
                        tab.history_pos = None;
                    }
                }
            }
            KeyCode::Enter => self.submit(),
            KeyCode::Backspace => {
                let tab = &mut self.tabs[self.active];
                if tab.cursor > 0 {
                    let p = prev_boundary(&tab.input, tab.cursor);
                    tab.input.replace_range(p..tab.cursor, "");
                    tab.cursor = p;
                    tab.autocomplete_idx = 0;
                }
            }
            KeyCode::Delete => {
                let tab = &mut self.tabs[self.active];
                if tab.cursor < tab.input.len() {
                    let n = next_boundary(&tab.input, tab.cursor);
                    tab.input.replace_range(tab.cursor..n, "");
                }
            }
            KeyCode::Left => {
                let tab = &mut self.tabs[self.active];
                tab.cursor = prev_boundary(&tab.input, tab.cursor);
            }
            KeyCode::Right => {
                let tab = &mut self.tabs[self.active];
                tab.cursor = next_boundary(&tab.input, tab.cursor);
            }
            KeyCode::Home => {
                self.tabs[self.active].cursor = 0;
            }
            KeyCode::End => {
                let tab = &mut self.tabs[self.active];
                tab.cursor = tab.input.len();
            }
            KeyCode::Up => {
                let matches = self.autocomplete();
                if !matches.is_empty() {
                    let len = matches.len();
                    let tab = &mut self.tabs[self.active];
                    tab.autocomplete_idx = if tab.autocomplete_idx == 0 {
                        len - 1
                    } else {
                        tab.autocomplete_idx - 1
                    };
                } else {
                    self.history_prev();
                }
            }
            KeyCode::Down => {
                let matches = self.autocomplete();
                if !matches.is_empty() {
                    let len = matches.len();
                    let tab = &mut self.tabs[self.active];
                    tab.autocomplete_idx = (tab.autocomplete_idx + 1) % len;
                } else {
                    self.history_next();
                }
            }
            KeyCode::Tab => self.complete_autocomplete(),
            KeyCode::PageUp => self.tabs[self.active].scroll_chat(true, 8),
            KeyCode::PageDown => self.tabs[self.active].scroll_chat(false, 8),
            KeyCode::Char(c) => {
                if !c.is_control() {
                    self.tabs[self.active].insert_char(c);
                }
            }
            _ => {}
        }
    }

    fn handle_mouse(&mut self, m: MouseEvent) {
        match m.kind {
            // La rotellina scorre la conversazione sotto il puntatore (o quella
            // attiva), mai l'elenco dei comandi.
            MouseEventKind::ScrollUp => self.scroll_under(m.column, m.row, true),
            MouseEventKind::ScrollDown => self.scroll_under(m.column, m.row, false),
            MouseEventKind::Down(MouseButton::Left) => self.handle_click(m.column, m.row),
            _ => {}
        }
    }

    fn scroll_under(&mut self, col: u16, row: u16, up: bool) {
        let idx = self
            .hits
            .panes
            .iter()
            .find(|(_, r)| hit(*r, col, row))
            .map(|(i, _)| *i)
            .filter(|i| *i < self.tabs.len())
            .unwrap_or(self.active);
        self.tabs[idx].scroll_chat(up, WHEEL_SCROLL_LINES);
    }

    fn handle_click(&mut self, col: u16, row: u16) {
        // La modale di approvazione è modale anche per il mouse.
        if let Some(ap) = self.hits.approval.clone() {
            if hit(ap.yes, col, row) {
                self.resolve_approval(ApprovalDecision::Yes);
            } else if hit(ap.no, col, row) {
                self.resolve_approval(ApprovalDecision::No);
            } else if hit(ap.always, col, row) {
                self.resolve_approval(ApprovalDecision::Always);
            }
            return;
        }
        if self.tabs[self.active].pending_approval.is_some() {
            return;
        }

        if let Some(r) = self.hits.new_tab {
            if hit(r, col, row) {
                self.new_tab();
                return;
            }
        }
        if let Some(r) = self.hits.close_tab {
            if hit(r, col, row) {
                self.close_tab();
                return;
            }
        }
        if let Some(r) = self.hits.tile {
            if hit(r, col, row) {
                self.toggle_tiled();
                return;
            }
        }
        for (idx, r) in self.hits.tabs.clone() {
            if hit(r, col, row) {
                self.switch_tab(idx);
                return;
            }
        }
        if let Some(ac) = self.hits.autocomplete.clone() {
            if hit(ac.rect, col, row) {
                let offset = row.saturating_sub(ac.rect.y) as usize;
                if offset < ac.rows {
                    self.tabs[self.active].autocomplete_idx = offset;
                    self.complete_autocomplete();
                }
                return;
            }
        }
        if let Some(r) = self.hits.input {
            if hit(r, col, row) {
                let cursor = self.input_cursor_at(col, r);
                self.tabs[self.active].cursor = cursor;
                return;
            }
        }
        for (idx, r) in self.hits.panes.clone() {
            if hit(r, col, row) {
                self.switch_tab(idx);
                return;
            }
        }
    }

    fn input_cursor_at(&self, col: u16, r: Rect) -> usize {
        let tab = &self.tabs[self.active];
        let input = &tab.input;
        if input.is_empty() {
            return 0;
        }
        let avail = r.width.max(1) as usize;
        let mut cursor = tab.cursor.min(input.len());
        while cursor > 0 && !input.is_char_boundary(cursor) {
            cursor -= 1;
        }
        let max_before = avail.saturating_sub(1).max(1);
        let before_w = UnicodeWidthStr::width(&input[..cursor]);
        let mut start = 0usize;
        if before_w > max_before {
            let mut w = before_w;
            for (idx, ch) in input.char_indices() {
                if idx >= cursor || w <= max_before {
                    break;
                }
                w -= UnicodeWidthChar::width(ch).unwrap_or(0);
                start = idx + ch.len_utf8();
            }
        }
        let clicked = col.saturating_sub(r.x) as usize;
        let mut best = start;
        let mut used = 0usize;
        for (rel, ch) in input[start..].char_indices() {
            let cw = UnicodeWidthChar::width(ch).unwrap_or(0);
            if used + cw > clicked {
                break;
            }
            used += cw;
            best = start + rel + ch.len_utf8();
        }
        best.min(input.len())
    }

    fn complete_autocomplete(&mut self) {
        let matches = self.autocomplete();
        if matches.is_empty() {
            return;
        }
        let idx = self.tabs[self.active]
            .autocomplete_idx
            .min(matches.len() - 1);
        let name = matches[idx].0.clone();
        let tab = &mut self.tabs[self.active];
        tab.input = format!("{name} ");
        tab.cursor = tab.input.len();
        tab.autocomplete_idx = 0;
        tab.history_pos = None;
    }

    fn submit(&mut self) {
        if self.tabs[self.active].busy {
            return;
        }
        let text = self.tabs[self.active].input.trim().to_string();
        if text.is_empty() {
            return;
        }
        {
            let tab = &mut self.tabs[self.active];
            tab.input.clear();
            tab.cursor = 0;
            tab.autocomplete_idx = 0;
            tab.history_pos = None;
            tab.scroll_back = 0;
        }
        self.push_history(&text);
        if text.starts_with('/') {
            self.run_command(&text);
        } else {
            self.launch_from_prompt(text.clone(), text);
        }
    }

    fn launch_from_prompt(&mut self, prompt: String, title_src: String) {
        match self.tabs[self.active].session.media_mode {
            MediaMode::Image => {
                let display = format!("/image {prompt}");
                self.launch_media(MediaKind::Image, prompt, display);
            }
            MediaMode::Video => {
                let display = format!("/video {prompt}");
                self.launch_media(MediaKind::Video, prompt, display);
            }
            MediaMode::Music => {
                let display = format!("/music {prompt}");
                self.launch_media(MediaKind::Music, prompt, display);
            }
            MediaMode::Tts => {
                self.launch_agent(prompt.clone(), false, true, None, prompt, title_src, true);
            }
            MediaMode::Text | MediaMode::Code | MediaMode::Advanced => {
                self.launch_agent(prompt.clone(), false, false, None, prompt, title_src, true);
            }
        }
    }

    fn run_command(&mut self, text: &str) {
        if self.run_tab_command(text) {
            let tab = &mut self.tabs[self.active];
            tab.live = LiveTurn::default();
            tab.session.persist_current();
            return;
        }
        let action = {
            let tab = &mut self.tabs[self.active];
            commands::handle(&mut tab.session, text)
        };
        match action {
            Action::NotCommand => self.launch_from_prompt(text.to_string(), text.to_string()),
            Action::Handled => {
                let tab = &mut self.tabs[self.active];
                tab.live = LiveTurn::default();
                tab.session.persist_current();
            }
            Action::Message(m) => {
                let tab = &mut self.tabs[self.active];
                tab.live = LiveTurn::default();
                tab.push_system(m);
                tab.session.persist_current();
            }
            Action::Quit => {
                self.tabs[self.active].session.persist_current();
                self.should_quit = true;
            }
            Action::Media { kind, prompt } => {
                let display = format!("{} {prompt}", commands::media_command(kind));
                self.launch_media(kind, prompt, display);
            }
            Action::Tool(call) => {
                let display = text.to_string();
                self.launch_direct_tool(call, display);
            }
            Action::Tree(path) => {
                let display = text.to_string();
                self.launch_tree(path, display);
            }
            Action::Search(q) => {
                let display = text.to_string();
                self.launch_agent(q.clone(), false, false, Some(q.clone()), display, q, true);
            }
            Action::Code(p) => {
                self.launch_agent(p.clone(), true, false, None, p.clone(), p, true);
            }
            Action::Doctor => self.launch_doctor(),
        }
    }

    // ------------------------------------------------------------------
    // Cronologia input
    // ------------------------------------------------------------------
    fn push_history(&mut self, text: &str) {
        if self.history.last().map(|s| s.as_str()) != Some(text) {
            self.history.push(text.to_string());
            if self.history.len() > 200 {
                let drop_n = self.history.len() - 200;
                self.history.drain(..drop_n);
            }
        }
    }

    fn set_history(&mut self, pos: usize) {
        let text = self.history[pos].clone();
        let tab = &mut self.tabs[self.active];
        tab.history_pos = Some(pos);
        tab.input = text;
        tab.cursor = tab.input.len();
        tab.autocomplete_idx = 0;
    }

    fn history_prev(&mut self) {
        if self.history.is_empty() {
            return;
        }
        let pos = self.tabs[self.active].history_pos;
        match pos {
            None => {
                let draft = self.tabs[self.active].input.clone();
                self.tabs[self.active].history_draft = draft;
                let p = self.history.len() - 1;
                self.set_history(p);
            }
            Some(0) => {}
            Some(p) => self.set_history(p - 1),
        }
    }

    fn history_next(&mut self) {
        match self.tabs[self.active].history_pos {
            Some(p) if p + 1 < self.history.len() => self.set_history(p + 1),
            Some(_) => {
                let draft = std::mem::take(&mut self.tabs[self.active].history_draft);
                let tab = &mut self.tabs[self.active];
                tab.history_pos = None;
                tab.input = draft;
                tab.cursor = tab.input.len();
                tab.autocomplete_idx = 0;
            }
            None => {}
        }
    }

    pub fn save_history(&self) {
        if self.history.is_empty() {
            return;
        }
        if let Some(tab) = self.tabs.get(self.active) {
            if let Ok(data) = serde_json::to_string(&self.history) {
                let _ = fs::write(tab.session.store.data_dir.join("history.json"), data);
            }
        }
    }
}

fn load_history(data_dir: &Path) -> Vec<String> {
    fs::read_to_string(data_dir.join("history.json"))
        .ok()
        .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
        .map(|mut h| {
            h.truncate(200);
            h
        })
        .unwrap_or_default()
}

fn prev_boundary(s: &str, mut i: usize) -> usize {
    if i == 0 {
        return 0;
    }
    i = i.min(s.len());
    i -= 1;
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn next_boundary(s: &str, mut i: usize) -> usize {
    i = i.min(s.len());
    if i >= s.len() {
        return s.len();
    }
    i += 1;
    while i < s.len() && !s.is_char_boundary(i) {
        i += 1;
    }
    i
}

/// Avvia la TUI a schermo intero.
pub async fn run_tui(opts: CliOptions, mut store: Store, workspace: PathBuf) -> Result<(), String> {
    if opts.no_mascot {
        store.config.mascot = false;
    }
    let guard = TerminalGuard::new().map_err(|e| format!("inizializzazione terminale: {e}"))?;
    let backend = CrosstermBackend::new(io::stdout());
    let mut terminal: Terminal<CrosstermBackend<Stdout>> =
        Terminal::new(backend).map_err(|e| format!("terminale: {e}"))?;
    let _ = terminal.clear();

    let (input_tx, mut input_rx) = mpsc::unbounded_channel::<Event>();
    std::thread::spawn(move || loop {
        match event::read() {
            Ok(ev) => {
                if input_tx.send(ev).is_err() {
                    break;
                }
            }
            Err(_) => break,
        }
    });

    let (ui_tx, mut ui_rx) = mpsc::unbounded_channel::<(usize, UiEvent)>();
    let (approval_tx, mut approval_rx) =
        mpsc::unbounded_channel::<(usize, ApprovalRequest, ApprovalResponder)>();
    let approval_tx_factory = approval_tx.clone();
    let approver_factory: ApproverFactory = Arc::new(move |tab| {
        Arc::new(ChannelApprover {
            tab,
            tx: approval_tx_factory.clone(),
        }) as Arc<dyn Approver>
    });

    let mut app = App::new(store, workspace, ui_tx, approver_factory, opts.yes);
    let mut ticker = tokio::time::interval(Duration::from_millis(120));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    loop {
        let mut frame_hits = UiHits::default();
        terminal
            .draw(|f| {
                frame_hits = crate::ui::draw(f, &app);
            })
            .map_err(|e| format!("disegno TUI: {e}"))?;
        app.hits = frame_hits;
        tokio::select! {
            biased;
            ev = ui_rx.recv() => {
                if let Some((tab_id, ev)) = ev {
                    app.handle_ui_event(tab_id, ev);
                }
            }
            ap = approval_rx.recv() => {
                if let Some((tab_id, req, responder)) = ap {
                    app.on_approval_request(tab_id, req, responder);
                }
            }
            ev = input_rx.recv() => {
                if let Some(ev) = ev {
                    app.handle_term_event(ev);
                }
            }
            _ = ticker.tick() => {
                app.on_tick();
            }
        }
        if app.should_quit {
            break;
        }
    }

    for tab in &mut app.tabs {
        tab.session.persist_current();
    }
    app.save_history();
    drop(terminal);
    drop(guard);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_app() -> App {
        let data_dir = std::env::temp_dir().join(format!(
            "skola-qyal-tui-test-{}-{}",
            std::process::id(),
            store::now_ms()
        ));
        let _ = fs::create_dir_all(&data_dir);
        let store = Store {
            config: crate::store::Config::default(),
            chats: Vec::new(),
            memory: Vec::new(),
            data_dir,
            config_dir: std::env::temp_dir(),
        };
        let (ui_tx, _ui_rx) = mpsc::unbounded_channel::<(usize, UiEvent)>();
        let factory: ApproverFactory = Arc::new(|_| Arc::new(crate::tools::AutoApprover));
        App::new(store, PathBuf::from("."), ui_tx, factory, false)
    }

    #[test]
    fn boundaries_respect_utf8() {
        let s = "caffè";
        assert_eq!(prev_boundary(s, s.len()), s.len() - 'è'.len_utf8());
        assert_eq!(next_boundary(s, 0), 1);
        assert_eq!(next_boundary(s, s.len()), s.len());
        assert_eq!(prev_boundary(s, 0), 0);
    }

    #[test]
    fn mouse_wheel_scrolls_chat_not_commands() {
        let mut app = test_app();
        app.input = "/".into();
        app.cursor = 1;
        let matches = app.autocomplete().len();
        assert!(matches > 1);
        let idx_before = app.autocomplete_idx;

        app.handle_term_event(Event::Mouse(MouseEvent {
            kind: MouseEventKind::ScrollUp,
            column: 0,
            row: 0,
            modifiers: KeyModifiers::NONE,
        }));
        assert_eq!(app.scroll_back, WHEEL_SCROLL_LINES);
        assert_eq!(app.autocomplete_idx, idx_before);

        // Le frecce continuano a scorrere l'elenco dei comandi.
        app.handle_term_event(Event::Key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE)));
        assert_eq!(app.autocomplete_idx, (idx_before + 1) % matches);

        app.handle_term_event(Event::Mouse(MouseEvent {
            kind: MouseEventKind::ScrollDown,
            column: 0,
            row: 0,
            modifiers: KeyModifiers::NONE,
        }));
        assert_eq!(app.scroll_back, 0);
    }

    #[test]
    fn live_turn_emptiness() {
        let l = LiveTurn::default();
        assert!(l.is_empty());
        let l2 = LiveTurn {
            model_label: Some("x".into()),
            ..Default::default()
        };
        assert!(!l2.is_empty());
    }

    #[test]
    fn tabs_are_independent_and_capped_at_five() {
        let mut app = test_app();
        app.tabs[0].input = "prima".into();
        app.tabs[0].session.media_mode = MediaMode::Code;
        app.new_tab();
        assert_eq!(app.tabs.len(), 2);
        assert_eq!(app.active, 1);
        assert!(app.tiled, "la seconda tab apre il double-tab in tiling");
        assert_eq!(app.tabs[1].session.media_mode, MediaMode::Code);
        app.tabs[1].session.media_mode = MediaMode::Image;
        app.tabs[1].input = "seconda".into();
        app.tabs[1].session.store.config.model = Some("openai/gpt-5.3-codex".into());
        app.switch_tab(0);
        assert_eq!(app.tabs[0].input, "prima");
        assert_eq!(app.tabs[0].session.media_mode, MediaMode::Code);
        assert_eq!(app.tabs[0].session.store.config.model, None);

        // Ctrl+T crea tab fino al massimo di 5.
        for _ in 0..4 {
            app.handle_term_event(Event::Key(KeyEvent::new(
                KeyCode::Char('t'),
                KeyModifiers::CONTROL,
            )));
        }
        assert_eq!(app.tabs.len(), MAX_TABS);
        let id_before = app.tabs.last().unwrap().id;
        app.handle_term_event(Event::Key(KeyEvent::new(
            KeyCode::Char('t'),
            KeyModifiers::CONTROL,
        )));
        assert_eq!(app.tabs.len(), MAX_TABS);
        assert_eq!(app.tabs.last().unwrap().id, id_before);

        // Alt+1 torna alla prima tab, Ctrl+X chiude solo la tab attiva.
        app.handle_term_event(Event::Key(KeyEvent::new(
            KeyCode::Char('1'),
            KeyModifiers::ALT,
        )));
        assert_eq!(app.active, 0);
        app.handle_term_event(Event::Key(KeyEvent::new(
            KeyCode::Char('x'),
            KeyModifiers::CONTROL,
        )));
        assert_eq!(app.tabs.len(), MAX_TABS - 1);
        app.handle_term_event(Event::Key(KeyEvent::new(
            KeyCode::Char('g'),
            KeyModifiers::CONTROL,
        )));
        assert!(!app.tiled);
    }

    #[test]
    fn ui_events_and_approvals_route_by_tab() {
        let mut app = test_app();
        app.new_tab();
        let id0 = app.tabs[0].id;
        let id1 = app.tabs[1].id;
        app.handle_ui_event(id0, UiEvent::TextDelta("bg".into()));
        assert_eq!(app.tabs[0].live.raw_text, "bg");
        assert!(app.tabs[1].live.raw_text.is_empty());

        let (tx, mut rx) = tokio::sync::oneshot::channel();
        app.on_approval_request(
            id0,
            ApprovalRequest {
                tool: "write_file".into(),
                title: "scrivi".into(),
                detail: "x".into(),
                warning: None,
            },
            tx,
        );
        assert!(app.tabs[0].pending_approval.is_some());
        assert!(app.tabs[1].pending_approval.is_none());
        // La tab attiva è la 1: la modale della 0 non blocca l'input della 1.
        app.tabs[1].input = "ciao".into();
        app.tabs[1].cursor = app.tabs[1].input.len();
        app.handle_term_event(Event::Key(KeyEvent::new(
            KeyCode::Char('!'),
            KeyModifiers::NONE,
        )));
        assert_eq!(app.tabs[1].input, "ciao!");
        app.resolve_approval(ApprovalDecision::Yes); // nessuna modale attiva
        assert!(rx.try_recv().is_err());

        app.switch_tab(0);
        app.resolve_approval(ApprovalDecision::No);
        assert_eq!(rx.try_recv().unwrap(), ApprovalDecision::No);
        assert!(app.tabs[0].pending_approval.is_none());
        assert!(app.tabs[1].pending_approval.is_none());
        let _ = id1;
    }

    #[test]
    fn tab_command_and_tiled_render_up_to_five_tabs() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let mut app = test_app();
        assert!(app.run_tab_command("/tab new"));
        assert_eq!(app.tabs.len(), 2);
        assert!(app.tiled, "la seconda tab apre il double-tab");
        assert!(app.run_tab_command("/tab tile off"));
        assert!(!app.tiled);
        assert!(app.run_tab_command("/tab tile on"));
        assert!(app.tiled);
        assert!(app.run_tab_command("/tab 1"));
        assert_eq!(app.active, 0);
        assert!(app.run_tab_command("/tab next"));
        assert_eq!(app.active, 1);
        assert!(app.run_tab_command("/tab close"));
        assert_eq!(app.tabs.len(), 1);
        assert!(!app.tiled);

        for _ in 1..MAX_TABS {
            app.new_tab();
        }
        app.tiled = true;
        assert_eq!(app.tabs.len(), MAX_TABS);
        app.tabs[0].live.raw_text = "risposta in background".into();
        app.tabs[1].busy = true;
        app.tabs[1].live.current_tool = Some("write_file".into());
        for (w, h) in [(120u16, 40u16), (80, 24), (48, 14)] {
            let backend = TestBackend::new(w, h);
            let mut terminal = Terminal::new(backend).expect("terminale di test");
            terminal
                .draw(|f| {
                    let _ = crate::ui::draw(f, &app);
                })
                .expect("disegno tiled");
        }
    }

    fn render_hits(app: &mut App, w: u16, h: u16) -> UiHits {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;
        let backend = TestBackend::new(w, h);
        let mut terminal = Terminal::new(backend).expect("terminale di test");
        let mut hits = UiHits::default();
        terminal
            .draw(|f| {
                hits = crate::ui::draw(f, app);
            })
            .expect("disegno");
        app.hits = hits.clone();
        hits
    }

    fn mouse_event(kind: MouseEventKind, col: u16, row: u16) -> Event {
        Event::Mouse(MouseEvent {
            kind,
            column: col,
            row,
            modifiers: KeyModifiers::NONE,
        })
    }

    fn click(app: &mut App, col: u16, row: u16) {
        app.handle_term_event(mouse_event(
            MouseEventKind::Down(MouseButton::Left),
            col,
            row,
        ));
    }

    fn sample_request() -> ApprovalRequest {
        ApprovalRequest {
            tool: "write_file".into(),
            title: "scrivi file".into(),
            detail: "Anteprima\n+riga\n-riga".into(),
            warning: None,
        }
    }

    #[test]
    fn mouse_controls_tabs_tiling_and_panes() {
        let mut app = test_app();
        let hits = render_hits(&mut app, 100, 30);
        assert_eq!(hits.tabs.len(), 1);
        let new_btn = hits.new_tab.expect("pulsante nuova tab");
        click(&mut app, new_btn.x + 1, new_btn.y);
        assert_eq!(app.tabs.len(), 2);
        assert!(app.tiled, "la seconda tab apre il double-tab");
        assert_eq!(app.active, 1);

        let hits = render_hits(&mut app, 100, 30);
        assert_eq!(hits.tabs.len(), 2);
        assert_eq!(hits.panes.len(), 2);
        let (_, first_tab) = hits.tabs.iter().find(|(i, _)| *i == 0).unwrap();
        click(&mut app, first_tab.x + 1, first_tab.y);
        assert_eq!(app.active, 0, "click sulla tab la attiva");

        let hits = render_hits(&mut app, 100, 30);
        let (_, pane1) = hits.panes.iter().find(|(i, _)| *i == 1).unwrap();
        click(&mut app, pane1.x + 2, pane1.y + 2);
        assert_eq!(app.active, 1, "click su un pannello lo attiva");

        let hits = render_hits(&mut app, 100, 30);
        let tile_btn = hits.tile.expect("pulsante tiling");
        click(&mut app, tile_btn.x + 1, tile_btn.y);
        assert!(!app.tiled);
        let hits = render_hits(&mut app, 100, 30);
        click(&mut app, hits.tile.unwrap().x + 1, hits.tile.unwrap().y);
        assert!(app.tiled);

        let hits = render_hits(&mut app, 100, 30);
        let close_btn = hits.close_tab.expect("pulsante chiudi");
        click(&mut app, close_btn.x + 1, close_btn.y);
        assert_eq!(app.tabs.len(), 1);
        assert!(!app.tiled);
    }

    #[test]
    fn mouse_works_with_five_tiled_tabs_and_hover_scroll() {
        let mut app = test_app();
        for _ in 1..MAX_TABS {
            app.new_tab();
        }
        app.tiled = true;
        for (w, h) in [(120u16, 40u16), (80, 24), (48, 14)] {
            let hits = render_hits(&mut app, w, h);
            assert_eq!(
                hits.tabs.len(),
                MAX_TABS,
                "tutte le tab cliccabili a {w}x{h}"
            );
            assert_eq!(hits.panes.len(), MAX_TABS);
            assert!(hits.new_tab.is_some());
            assert!(hits.tile.is_some());
            assert!(hits.close_tab.is_some());
        }
        let hits = render_hits(&mut app, 100, 30);
        // La tab attiva è la 5; la rotellina sul primo pannello scorre la tab 1.
        let (_, pane0) = hits.panes.iter().find(|(i, _)| *i == 0).unwrap();
        app.handle_term_event(mouse_event(
            MouseEventKind::ScrollUp,
            pane0.x + 2,
            pane0.y + 2,
        ));
        assert_eq!(app.tabs[0].scroll_back, WHEEL_SCROLL_LINES);
        assert_eq!(app.tabs[4].scroll_back, 0);
        // Clic su una qualsiasi tab della barra con 5 tab.
        let (_, tab2) = hits.tabs.iter().find(|(i, _)| *i == 2).unwrap();
        click(&mut app, tab2.x, tab2.y);
        assert_eq!(app.active, 2);
    }

    #[test]
    fn mouse_clicks_autocomplete_and_input_cursor() {
        let mut app = test_app();
        app.tabs[0].input = "/he".into();
        app.tabs[0].cursor = 3;
        let hits = render_hits(&mut app, 100, 30);
        let ac = hits.autocomplete.expect("popup autocompletamento");
        click(&mut app, ac.rect.x + 2, ac.rect.y);
        assert_eq!(app.tabs[0].input, "/help ");

        app.tabs[0].input = "abc".into();
        app.tabs[0].cursor = 3;
        let hits = render_hits(&mut app, 100, 30);
        let input = hits.input.expect("area input");
        click(&mut app, input.x + 1, input.y);
        assert_eq!(app.tabs[0].cursor, 1);
        click(&mut app, input.x + 3, input.y);
        assert_eq!(app.tabs[0].cursor, 3);
    }

    #[test]
    fn mouse_approval_buttons_resolve_each_decision() {
        let mut app = test_app();
        let id = app.tabs[0].id;
        for (which, expected) in [
            (0usize, ApprovalDecision::Yes),
            (1, ApprovalDecision::No),
            (2, ApprovalDecision::Always),
        ] {
            let (tx, mut rx) = tokio::sync::oneshot::channel();
            app.on_approval_request(id, sample_request(), tx);
            let hits = render_hits(&mut app, 80, 24);
            let ap = hits.approval.expect("pulsanti approvazione");
            let rect = match which {
                0 => ap.yes,
                1 => ap.no,
                _ => ap.always,
            };
            click(&mut app, rect.x + 1, rect.y);
            assert_eq!(rx.try_recv().unwrap(), expected);
            assert!(app.tabs[0].pending_approval.is_none());
        }
    }

    #[test]
    fn keyboard_switch_tab_fallbacks() {
        let mut app = test_app();
        app.new_tab();
        app.new_tab();
        assert_eq!(app.active, 2);
        for (code, mods, expected) in [
            (KeyCode::PageUp, KeyModifiers::CONTROL, 1usize),
            (KeyCode::PageDown, KeyModifiers::CONTROL, 2),
            (KeyCode::Left, KeyModifiers::CONTROL, 1),
            (KeyCode::Right, KeyModifiers::CONTROL, 2),
            (KeyCode::Char('p'), KeyModifiers::CONTROL, 1),
            (KeyCode::Char('n'), KeyModifiers::CONTROL, 2),
            (KeyCode::Left, KeyModifiers::ALT, 1),
            (KeyCode::Right, KeyModifiers::ALT, 2),
        ] {
            app.handle_term_event(Event::Key(KeyEvent::new(code, mods)));
            assert_eq!(app.active, expected, "{code:?} {mods:?}");
        }
    }
}
