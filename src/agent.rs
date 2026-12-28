//! Motore dell'agente: turni di chat con Jyaq, loop dei tool, generazione media.
//! Comunica con l'interfaccia tramite `UiEvent` (TUI) oppure stampa direttamente (plain).

use crate::jyaq;
use crate::kimih::MascotState;
use crate::media;
use crate::net::{Api, ChatRequest, LlmMessage, SearchResult};
use crate::store::{
    clean_file_tags, clean_memory_tags, extract_file_blocks, extract_memory_suggestions, now_secs,
    tidy_blank_lines, Approvals, Config, GeneratedFile, MediaItem, MemoryEntry,
};
use crate::tools::{self, split_tool_blocks, Approver, Executor, ToolCall};
use serde_json::json;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, Notify};

pub const MAX_TOOL_ITERATIONS: usize = 12;
const CANCELLED_SENTINEL: &str = "__skola_cancelled__";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaKind {
    Image,
    Video,
    Music,
    Tts,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaMode {
    Text,
    Code,
    Advanced,
    Image,
    Video,
    Music,
    Tts,
}

impl MediaMode {
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "testo" | "text" | "chat" => Some(Self::Text),
            "codice" | "code" | "coding" => Some(Self::Code),
            "avanzati" | "avanzato" | "advanced" | "adv" => Some(Self::Advanced),
            "immagine" | "image" | "img" => Some(Self::Image),
            "video" => Some(Self::Video),
            "musica" | "music" | "audio" => Some(Self::Music),
            "tts" | "voce" | "voice" => Some(Self::Tts),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Text => "testo",
            Self::Code => "codice",
            Self::Advanced => "avanzati",
            Self::Image => "immagine",
            Self::Video => "video",
            Self::Music => "musica",
            Self::Tts => "tts",
        }
    }

    /// Le modalità che limitano la scelta dei modelli testo di Jyaq.
    pub fn is_model_restricted(self) -> bool {
        matches!(self, Self::Code | Self::Advanced)
    }
}

#[derive(Clone, Debug, Default)]
pub struct TurnOutput {
    /// Testo finale pulito (senza blocchi tool, tag memoria o tag file).
    pub content: String,
    pub route_note: String,
    pub attribution: String,
    /// Etichetta leggibile del modello (es. "GPT 5.3 Codex").
    pub model: Option<String>,
    pub model_id: Option<String>,
    pub thinking: Option<String>,
    pub notes: Vec<String>,
    pub media: Vec<MediaItem>,
    pub files: Vec<GeneratedFile>,
    pub memories: Vec<String>,
    pub tool_lines: Vec<String>,
    pub error: Option<String>,
}

pub enum UiEvent {
    Route {
        note: String,
        model: String,
        thinking: String,
    },
    State(MascotState),
    TextDelta(String),
    ToolStarted(String),
    ToolFinished {
        ok: bool,
        summary: String,
    },
    Status(String),
    Done(Box<TurnOutput>),
    Error(String),
}

/// Stampante incrementale per la modalità plain: mostra solo la parte visibile
/// del testo (nasconde i blocchi ```tool``` e i tag [MEMORY]/[FILE]).
pub struct PlainPrinter {
    pub color: bool,
    pub raw: String,
    pub printed: String,
}

impl PlainPrinter {
    pub fn new(color: bool) -> Self {
        Self {
            color,
            raw: String::new(),
            printed: String::new(),
        }
    }
}

/// Canale eventi TUI etichettato con l'ID della tab che ha originato l'evento.
pub type TaggedUiSender = mpsc::UnboundedSender<(usize, UiEvent)>;

#[derive(Clone)]
pub enum EventSink {
    Tui { tab: usize, tx: TaggedUiSender },
    Plain(Arc<Mutex<PlainPrinter>>),
}

impl EventSink {
    pub fn tui(tab: usize, tx: TaggedUiSender) -> Self {
        Self::Tui { tab, tx }
    }

    pub fn plain(color: bool) -> Self {
        Self::Plain(Arc::new(Mutex::new(PlainPrinter::new(color))))
    }

    pub fn send(&self, ev: UiEvent) {
        match self {
            Self::Tui { tab, tx } => {
                let _ = tx.send((*tab, ev));
            }
            Self::Plain(printer) => {
                let color = printer.lock().map(|p| p.color).unwrap_or(false);
                render_plain_event(&ev, color);
            }
        }
    }

    /// Invia un pezzo di testo grezzo in streaming.
    pub fn delta(&self, text: &str) {
        match self {
            Self::Tui { tab, tx } => {
                let _ = tx.send((*tab, UiEvent::TextDelta(text.to_string())));
            }
            Self::Plain(printer) => {
                if let Ok(mut p) = printer.lock() {
                    p.raw.push_str(text);
                    flush_plain(&mut p);
                }
            }
        }
    }

    /// Separa due iterazioni (dopo un blocco tool) con una riga vuota.
    pub fn paragraph_break(&self) {
        match self {
            Self::Tui { tab, tx } => {
                let _ = tx.send((*tab, UiEvent::TextDelta("\n\n".into())));
            }
            Self::Plain(printer) => {
                if let Ok(mut p) = printer.lock() {
                    p.raw.push_str("\n\n");
                    flush_plain(&mut p);
                }
            }
        }
    }

    /// Chiude la stampa di un turno (aggiunge il newline finale se manca).
    pub fn finish_text(&self) {
        if let Self::Plain(printer) = self {
            if let Ok(mut p) = printer.lock() {
                flush_plain(&mut p);
                if !p.printed.is_empty() && !p.printed.ends_with('\n') {
                    println!();
                    p.printed.push('\n');
                }
                let _ = std::io::stdout().flush();
            }
        }
    }

    pub fn is_plain(&self) -> bool {
        matches!(self, Self::Plain(_))
    }
}

fn floor_char_boundary(s: &str, mut idx: usize) -> usize {
    if idx > s.len() {
        return s.len();
    }
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

fn flush_plain(p: &mut PlainPrinter) {
    let cleaned = stream_visible(&p.raw);
    if cleaned == p.printed {
        return;
    }
    if let Some(new_part) = cleaned.strip_prefix(&p.printed) {
        if !new_part.is_empty() {
            print!("{new_part}");
            let _ = std::io::stdout().flush();
            p.printed = cleaned;
        }
    } else if cleaned.len() > p.printed.len() {
        // Pulizia retroattiva rara (es. tag rimossi): stampa solo la coda nuova.
        let common = p
            .printed
            .bytes()
            .zip(cleaned.bytes())
            .take_while(|(a, b)| a == b)
            .count();
        let boundary = floor_char_boundary(&cleaned, common);
        let new_part = &cleaned[boundary..];
        if !new_part.is_empty() {
            print!("{new_part}");
            let _ = std::io::stdout().flush();
        }
        p.printed = cleaned;
    }
}

fn render_plain_event(ev: &UiEvent, color: bool) {
    let dim = if color { "\x1b[2m" } else { "" };
    let gold = if color { "\x1b[33m" } else { "" };
    let red = if color { "\x1b[31m" } else { "" };
    let green = if color { "\x1b[32m" } else { "" };
    let reset = if color { "\x1b[0m" } else { "" };
    match ev {
        UiEvent::Route { note, .. } => {
            eprintln!("{dim}{note}{reset}");
        }
        UiEvent::State(_) => {}
        UiEvent::TextDelta(_) => {
            // I delta TUI non vengono inviati a render_plain_event: gestiti da EventSink::delta.
        }
        UiEvent::ToolStarted(s) => {
            eprintln!("{gold}⚙ {s}…{reset}");
        }
        UiEvent::ToolFinished { ok, summary } => {
            let (mark, c) = if *ok { ("✓", green) } else { ("✗", red) };
            eprintln!("{c}{mark} {summary}{reset}");
        }
        UiEvent::Status(s) => {
            eprintln!("{dim}{s}{reset}");
        }
        UiEvent::Error(e) => {
            eprintln!("{red}⚠ {e}{reset}");
        }
        UiEvent::Done(_) => {
            // Media, file ed errori vengono stampati dal chiamante (app::print_turn_artifacts).
        }
    }
}

pub fn media_icon(kind: &str) -> &'static str {
    match kind {
        "image" => "🖼",
        "video" => "🎬",
        "music" => "🎵",
        "tts" => "🔊",
        _ => "✦",
    }
}

/// Testo visibile durante lo streaming/finale: nasconde blocchi tool e tag speciali.
pub fn stream_visible(raw: &str) -> String {
    let (no_tools, _) = split_tool_blocks(raw);
    let no_tags = clean_file_tags(&clean_memory_tags(&no_tools));
    let stripped = strip_partial_tags(&no_tags);
    strip_partial_fence(&stripped)
}

/// Nasconde una fence di apertura tool ancora incompleta in coda allo streaming
/// (es. "```to" o "```jso"): evita che il blocco tecnico lampeggi nella risposta.
fn strip_partial_fence(text: &str) -> String {
    let line_start = text.rfind('\n').map(|i| i + 1).unwrap_or(0);
    let tail = &text[line_start..];
    let trimmed = tail.trim_start();
    if let Some(rest) = trimmed.strip_prefix("```") {
        let info = rest.trim().to_ascii_lowercase();
        if !info.contains('\n') {
            let candidate = info.split_whitespace().next().unwrap_or("");
            let is_prefix = !candidate.is_empty()
                && ("tool".starts_with(candidate)
                    || "tool_call".starts_with(candidate)
                    || "toolcall".starts_with(candidate)
                    || "json".starts_with(candidate));
            if is_prefix {
                return text[..line_start].trim_end().to_string();
            }
        }
    }
    text.to_string()
}

/// Nasconde un eventuale tag [MEMORY... o [FILE:... ancora incompleto.
fn strip_partial_tags(text: &str) -> String {
    if let Some(open) = text.rfind('[') {
        let tail = &text[open + 1..];
        if !tail.contains(']') && !tail.contains('\n') {
            let upper = tail.to_ascii_uppercase();
            let looks_partial = "MEMORY:".starts_with(upper.as_str())
                || upper.starts_with("MEMORY:")
                || "FILE:".starts_with(upper.as_str())
                || upper.starts_with("FILE:");
            let before_ok = open == 0 || text.as_bytes()[open - 1].is_ascii_whitespace();
            if looks_partial && before_ok {
                return text[..open].trim_end().to_string();
            }
        }
    }
    text.to_string()
}

#[derive(Clone)]
pub struct TurnCtx {
    pub api: Api,
    pub workspace: PathBuf,
    pub backups_dir: PathBuf,
    pub output_dir: PathBuf,
    pub approvals: Approvals,
    pub session_auto: Arc<AtomicBool>,
    pub cancel: Arc<AtomicBool>,
    pub cancel_notify: Arc<Notify>,
    pub approver: Arc<dyn Approver>,
    pub sink: EventSink,
}

impl TurnCtx {
    pub fn executor(&self) -> Executor {
        Executor::new(
            &self.workspace,
            self.backups_dir.clone(),
            self.approvals,
            self.session_auto.clone(),
            self.approver.clone(),
            self.api.clone(),
        )
    }

    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }
}

pub struct ChatTurnInput {
    pub prompt: String,
    /// Messaggi precedenti (senza system e senza il prompt corrente).
    pub history: Vec<LlmMessage>,
    pub images: Vec<String>,
    pub attachment_text: String,
    pub config: Config,
    pub memory: Vec<MemoryEntry>,
    pub agent: bool,
    pub lang: String,
    pub mode: MediaMode,
    pub mode_note: Option<String>,
    pub search_results: Option<String>,
    pub speak_reply: bool,
}

async fn wait_for_cancel(cancel: &Arc<AtomicBool>, notify: &Arc<Notify>) {
    loop {
        if cancel.load(Ordering::SeqCst) {
            return;
        }
        tokio::select! {
            _ = notify.notified() => {
                if cancel.load(Ordering::SeqCst) {
                    return;
                }
            }
            _ = tokio::time::sleep(Duration::from_millis(120)) => {}
        }
    }
}

async fn stream_generate(ctx: &TurnCtx, req: ChatRequest) -> Result<String, String> {
    if ctx.cancelled() {
        return Err(CANCELLED_SENTINEL.into());
    }
    let acc = Arc::new(Mutex::new(String::new()));
    let got = Arc::new(AtomicBool::new(false));
    let first = Arc::new(AtomicBool::new(true));
    let acc2 = acc.clone();
    let got2 = got.clone();
    let first2 = first.clone();
    let sink2 = ctx.sink.clone();
    let fut = ctx.api.generate(req, move |d: &str| {
        if d.is_empty() {
            return;
        }
        if let Ok(mut a) = acc2.lock() {
            a.push_str(d);
        }
        got2.store(true, Ordering::SeqCst);
        if first2.swap(false, Ordering::SeqCst) {
            sink2.send(UiEvent::State(MascotState::Writing));
        }
        sink2.delta(d);
    });
    tokio::pin!(fut);
    let outcome = tokio::select! {
        r = &mut fut => r,
        _ = wait_for_cancel(&ctx.cancel, &ctx.cancel_notify) => Err(CANCELLED_SENTINEL.to_string()),
    };
    match outcome {
        Ok(g) => {
            let streamed = acc.lock().map(|s| s.clone()).unwrap_or_default();
            if !got.load(Ordering::SeqCst) && !g.text.is_empty() {
                if first.swap(false, Ordering::SeqCst) {
                    ctx.sink.send(UiEvent::State(MascotState::Writing));
                }
                ctx.sink.delta(&g.text);
            }
            if !g.text.is_empty() {
                Ok(g.text)
            } else {
                Ok(streamed)
            }
        }
        Err(e) if e == CANCELLED_SENTINEL => Err(CANCELLED_SENTINEL.into()),
        Err(e) => Err(e),
    }
}

pub async fn run_agent_turn(ctx: TurnCtx, input: ChatTurnInput) -> TurnOutput {
    let mut out = TurnOutput::default();
    ctx.sink.send(UiEvent::State(MascotState::Thinking));
    if ctx.cancelled() {
        out.error = Some("Annullato dall'utente.".into());
        return out;
    }

    let prompt = input.prompt.trim().to_string();
    let route_prompt = if prompt.is_empty() {
        "ciao".to_string()
    } else {
        prompt.clone()
    };
    let decision = jyaq::route(
        &ctx.api,
        &input.config,
        &route_prompt,
        !input.images.is_empty(),
        input.agent,
        input.mode,
    )
    .await;

    let (model_req, model_label, thinking, route_note, attribution) = if ctx.api.endpoint.is_some()
    {
        let m = ctx.api.local_model(input.config.model.as_deref());
        (
            m.clone(),
            m.clone(),
            decision.thinking.clone(),
            format!("✦ Endpoint personalizzato → {m}"),
            format!("Endpoint personalizzato: **{m}**"),
        )
    } else {
        (
            decision.model.clone(),
            decision.label.clone(),
            decision.thinking.clone(),
            decision.note(),
            decision.attribution(),
        )
    };

    out.model = Some(model_label.clone());
    out.model_id = Some(model_req.clone());
    out.thinking = Some(thinking.clone());
    out.route_note = route_note.clone();
    out.attribution = attribution;
    ctx.sink.send(UiEvent::Route {
        note: route_note.clone(),
        model: model_label,
        thinking,
    });
    out.notes.push(route_note);

    let system = jyaq::build_system_prompt(
        &input.config,
        &input.memory,
        &input.lang,
        &ctx.workspace,
        input.agent,
        input.mode_note.as_deref(),
    );
    let mut msgs: Vec<LlmMessage> = Vec::new();
    msgs.push(LlmMessage::text("system", system));
    for h in &input.history {
        msgs.push(h.clone());
    }
    let mut user_content = String::new();
    if let Some(sr) = &input.search_results {
        user_content.push_str(sr);
        user_content.push_str("\n\n");
    }
    user_content.push_str(&prompt);
    if !input.attachment_text.trim().is_empty() {
        user_content.push_str("\n\n[ALLEGATI DELL'UTENTE]\n");
        user_content.push_str(&input.attachment_text);
    }
    let mut user_msg = LlmMessage::text("user", user_content);
    user_msg.images = input.images.clone();
    msgs.push(user_msg);

    let mut raw_all = String::new();
    let mut tool_count = 0usize;
    let mut stop_error: Option<String> = None;

    for iter in 0..=MAX_TOOL_ITERATIONS {
        if ctx.cancelled() {
            stop_error = Some("Annullato dall'utente.".into());
            break;
        }
        if iter > 0 {
            ctx.sink.paragraph_break();
            ctx.sink.send(UiEvent::State(MascotState::Thinking));
        }
        let req = ChatRequest {
            model: model_req.clone(),
            messages: msgs.clone(),
            temperature: input.config.temperature,
        };
        let raw_iter = match stream_generate(&ctx, req).await {
            Ok(raw) => raw,
            Err(e) if e == CANCELLED_SENTINEL => {
                stop_error = Some("Annullato dall'utente.".into());
                break;
            }
            Err(e) => {
                stop_error = Some(e);
                break;
            }
        };
        raw_all.push_str(&raw_iter);

        let (_, calls) = split_tool_blocks(&raw_iter);
        if calls.is_empty() {
            break;
        }
        if !input.agent {
            break;
        }
        if iter == MAX_TOOL_ITERATIONS {
            out.notes.push(
                "⚠ Limite di iterazioni tool raggiunto: proseguo con la risposta disponibile."
                    .to_string(),
            );
            break;
        }
        msgs.push(LlmMessage::text("assistant", raw_iter));
        let mut results = String::new();
        let mut limit_hit = false;
        for call in calls {
            if tool_count >= MAX_TOOL_ITERATIONS {
                limit_hit = true;
                break;
            }
            if ctx.cancelled() {
                break;
            }
            tool_count += 1;
            let started = format!("{} · {}", call.tool, call.target());
            ctx.sink.send(UiEvent::ToolStarted(started));
            ctx.sink.send(UiEvent::State(MascotState::Working));
            let exec = ctx.executor();
            let outcome = tools::execute(&exec, &call).await;
            ctx.sink.send(UiEvent::ToolFinished {
                ok: outcome.ok,
                summary: outcome.summary.clone(),
            });
            out.tool_lines.push(outcome.summary.clone());
            out.notes.push(format!("⚙ {}", outcome.summary));
            results.push_str(&format!(
                "\n[RISULTATO TOOL: {}]\n{}\n",
                call.tool, outcome.output
            ));
        }
        if ctx.cancelled() {
            stop_error = Some("Annullato dall'utente.".into());
            break;
        }
        if limit_hit {
            out.notes
                .push("⚠ Limite di 12 chiamate tool raggiunto in questo turno.".to_string());
            results.push_str(
                "\n[LIMITE TOOL RAGGIUNTO: non chiamare altri tool, rispondi ora all'utente con ciò che hai.]\n",
            );
        }
        msgs.push(LlmMessage::text(
            "user",
            format!(
                "[RISULTATI TOOL]\n{results}\nUsa questi risultati per proseguire. Se hai abbastanza informazioni, fornisci ora la risposta finale all'utente senza altri blocchi tool; altrimenti chiama un altro tool."
            ),
        ));
    }

    // File generati tramite blocchi [FILE:ext:nome]...[/FILE]
    let memories = extract_memory_suggestions(&raw_all);
    let blocks = extract_file_blocks(&raw_all);
    for b in blocks {
        match media::save_file_block(&b, &ctx.output_dir) {
            Ok(f) => {
                ctx.sink.send(UiEvent::Status(format!(
                    "📄 File salvato: {} → {}",
                    f.name, f.path
                )));
                out.files.push(f);
            }
            Err(e) => out.notes.push(format!("⚠ File non salvato: {e}")),
        }
    }

    let content = tidy_blank_lines(stream_visible(&raw_all).trim());
    out.content = content;
    out.memories = memories;

    // Modalità TTS: legge la risposta di Jyaq.
    if input.speak_reply && !out.content.is_empty() && stop_error.is_none() {
        ctx.sink
            .send(UiEvent::Status("🔊 Sintetizzo la voce…".into()));
        match synthesize_to_file(
            &ctx.api,
            &out.content,
            &input.config.response_lang,
            &ctx.output_dir,
            "voce",
        )
        .await
        {
            Ok(item) => out.media.push(item),
            Err(e) => out.notes.push(format!("⚠ Voce non generata: {e}")),
        }
    }

    if let Some(err) = stop_error {
        out.error = Some(err);
        ctx.sink.send(UiEvent::State(MascotState::Error));
    } else {
        ctx.sink.send(UiEvent::State(MascotState::Happy));
    }
    ctx.sink.finish_text();
    out
}

/// Esegue un singolo tool richiesto direttamente da un comando slash (senza LLM).
pub async fn run_direct_tool(ctx: TurnCtx, call: ToolCall) -> TurnOutput {
    let mut out = TurnOutput::default();
    ctx.sink.send(UiEvent::State(MascotState::Working));
    let started = format!("{} · {}", call.tool, call.target());
    ctx.sink.send(UiEvent::ToolStarted(started));
    let exec = ctx.executor();
    let outcome = tools::execute(&exec, &call).await;
    ctx.sink.send(UiEvent::ToolFinished {
        ok: outcome.ok,
        summary: outcome.summary.clone(),
    });
    out.notes.push(format!("⚙ {}", outcome.summary));
    let fence = if outcome.output.contains("```") {
        "````"
    } else {
        "```"
    };
    out.content = format!("{fence}\n{}\n{fence}", outcome.output.trim_end());
    ctx.sink.send(UiEvent::State(if outcome.ok {
        MascotState::Happy
    } else {
        MascotState::Error
    }));
    ctx.sink.finish_text();
    out
}

/// Cerca sul web e poi fa rispondere Jyaq usando i risultati come fonti.
pub async fn run_search_turn(ctx: TurnCtx, input: ChatTurnInput, query: String) -> TurnOutput {
    ctx.sink.send(UiEvent::State(MascotState::Working));
    ctx.sink
        .send(UiEvent::Status(format!("🔎 Cerco sul web: {query}")));
    let results: Vec<SearchResult> = match ctx.api.web_search(&query).await {
        Ok(r) => r,
        Err(e) => {
            let mut out = TurnOutput::default();
            out.error = Some(format!("Ricerca web fallita: {e}"));
            ctx.sink.send(UiEvent::State(MascotState::Error));
            return out;
        }
    };
    let count = results.len();
    let mut sr = String::new();
    if results.is_empty() {
        sr.push_str(&format!(
            "La ricerca web per \"{query}\" non ha restituito risultati. Rispondi con le tue conoscenze e segnala che non hai trovato fonti aggiornate."
        ));
    } else {
        sr.push_str(&format!(
            "Risultati di ricerca web per \"{query}\" (usali come fonti e cita gli URL):\n"
        ));
        for (i, r) in results.iter().enumerate() {
            sr.push_str(&format!(
                "{}. {}\n   {}\n   {}\n",
                i + 1,
                r.title,
                r.url,
                r.snippet
            ));
        }
    }
    let mut out = run_agent_turn(
        ctx,
        ChatTurnInput {
            search_results: Some(sr),
            ..input
        },
    )
    .await;
    let note = format!("🔎 Ricerca web · {count} risultati");
    let pos = 1.min(out.notes.len());
    out.notes.insert(pos, note);
    out
}

async fn synthesize_to_file(
    api: &Api,
    text: &str,
    lang_setting: &str,
    out_dir: &Path,
    prefix: &str,
) -> Result<MediaItem, String> {
    let model = jyaq::TTS_CANDIDATES
        .first()
        .map(|c| c.id)
        .unwrap_or("openai/tts-1");
    let voice = jyaq::TTS_CANDIDATES
        .first()
        .map(|c| c.voice)
        .unwrap_or("nova");
    let (bytes, ext, backend) =
        media::synthesize_speech(api, model, voice, text, lang_setting).await?;
    let name = format!("skola-qyal-{prefix}-{}.{ext}", media::timestamp_slug());
    let path = media::unique_path(out_dir, &name);
    fs::write(&path, &bytes).map_err(|e| format!("salvo audio: {e}"))?;
    Ok(MediaItem {
        kind: "tts".into(),
        path: path.display().to_string(),
        label: backend,
        prompt: crate::net::truncate(text.trim(), 200),
        ts: now_secs(),
    })
}

/// Genera un media (immagine, video, musica o voce) e lo salva nella cartella output.
pub async fn run_media_task(
    ctx: TurnCtx,
    kind: MediaKind,
    prompt: String,
    lang_setting: String,
) -> TurnOutput {
    let mut out = TurnOutput::default();
    let prompt = prompt.trim().to_string();
    if prompt.is_empty() {
        out.error = Some("Prompt vuoto: scrivi una descrizione dopo il comando.".into());
        return out;
    }
    ctx.sink.send(UiEvent::State(MascotState::Thinking));
    if let Err(e) = fs::create_dir_all(&ctx.output_dir) {
        out.error = Some(format!("Impossibile creare la cartella output: {e}"));
        ctx.sink.send(UiEvent::State(MascotState::Error));
        return out;
    }

    let result: Result<(MediaItem, Option<String>), String> = match kind {
        MediaKind::Image => generate_image(&ctx, &prompt, None)
            .await
            .map(|item| (item, None)),
        MediaKind::Video => generate_video(&ctx, &prompt).await.map(|item| (item, None)),
        MediaKind::Music => generate_music(&ctx, &prompt)
            .await
            .map(|(item, note)| (item, Some(note))),
        MediaKind::Tts => {
            synthesize_to_file(&ctx.api, &prompt, &lang_setting, &ctx.output_dir, "voce")
                .await
                .map(|item| (item, None))
        }
    };

    match result {
        Ok((item, note)) => {
            if let Some(n) = note {
                out.notes.push(n);
            }
            out.notes.push(format!("✦ Jyaq → {}", item.label));
            ctx.sink.send(UiEvent::Status(format!(
                "{} {} → {}",
                media_icon(&item.kind),
                item.label,
                item.path
            )));
            out.media.push(item);
            ctx.sink.send(UiEvent::State(MascotState::Happy));
            ctx.sink.finish_text();
            out
        }
        Err(e) => {
            out.error = Some(e);
            ctx.sink.send(UiEvent::State(MascotState::Error));
            out
        }
    }
}

async fn generate_image(
    ctx: &TurnCtx,
    prompt: &str,
    prefix: Option<&str>,
) -> Result<MediaItem, String> {
    let mut last_err = String::new();
    for attempt in 0..2u64 {
        let seed = (now_secs().wrapping_mul(1000) ^ (attempt.wrapping_mul(7919)) ^ 0x51A7) as u64;
        let url = media::image_url(prompt, 1024, 1024, seed);
        ctx.sink
            .send(UiEvent::Status("🎨 Genero l'immagine con Flux…".into()));
        match ctx.api.download(&url).await {
            Ok((bytes, ctype)) => {
                if bytes.len() < 128 {
                    last_err = "risposta immagine troppo piccola".into();
                } else {
                    let ext = media::detect_image_ext(&bytes, &ctype);
                    let dir = ctx.output_dir.as_path();
                    let name = format!(
                        "skola-qyal-{}-{}.{ext}",
                        prefix.unwrap_or("immagine"),
                        media::timestamp_slug()
                    );
                    let path = media::unique_path(dir, &name);
                    fs::write(&path, &bytes).map_err(|e| format!("salvo immagine: {e}"))?;
                    return Ok(MediaItem {
                        kind: "image".into(),
                        path: path.display().to_string(),
                        label: "Flux · Pollinations".into(),
                        prompt: prompt.to_string(),
                        ts: now_secs(),
                    });
                }
            }
            Err(e) => last_err = e,
        }
        if attempt == 0 {
            tokio::time::sleep(Duration::from_millis(700)).await;
        }
    }
    Err(format!("Generazione immagine non riuscita: {last_err}"))
}

async fn generate_video(ctx: &TurnCtx, prompt: &str) -> Result<MediaItem, String> {
    let ts = media::timestamp_slug();
    ctx.sink
        .send(UiEvent::Status("🎬 Genero i fotogrammi del video…".into()));
    let mut frames: Vec<PathBuf> = Vec::new();
    let mut last_err = String::new();
    for i in 0..3u64 {
        let seed = now_secs().wrapping_mul(1000) ^ (i.wrapping_mul(104729)) ^ 0x9E37;
        let url = media::image_url(prompt, 1280, 720, seed);
        match ctx.api.download(&url).await {
            Ok((bytes, ctype)) if bytes.len() > 128 => {
                let ext = media::detect_image_ext(&bytes, &ctype);
                let name = format!("skola-qyal-frame-{ts}-{}.{ext}", i + 1);
                let path = media::unique_path(&ctx.output_dir, &name);
                if fs::write(&path, &bytes).is_ok() {
                    frames.push(path);
                }
            }
            Ok(_) => last_err = "fotogramma vuoto".into(),
            Err(e) => last_err = e,
        }
    }
    if frames.is_empty() {
        return Err(format!("Nessun fotogramma generato: {last_err}"));
    }
    ctx.sink
        .send(UiEvent::Status("🎞 Monto il video con ffmpeg…".into()));
    let base = format!("skola-qyal-video-{ts}");
    let (path, backend) = media::build_video(&frames, &ctx.output_dir, &base, prompt).await?;
    if path.extension().and_then(|e| e.to_str()) == Some("mp4") {
        for f in &frames {
            let _ = fs::remove_file(f);
        }
    }
    Ok(MediaItem {
        kind: "video".into(),
        path: path.display().to_string(),
        label: backend,
        prompt: prompt.to_string(),
        ts: now_secs(),
    })
}

async fn generate_music(ctx: &TurnCtx, prompt: &str) -> Result<(MediaItem, String), String> {
    ctx.sink
        .send(UiEvent::Status("🎵 Jyaq compone la melodia…".into()));
    let model = if ctx.api.endpoint.is_some() {
        ctx.api.local_model(None)
    } else {
        "openai".to_string()
    };
    let system = "Sei un compositore per il sintetizzatore WAV di Skola Qyal. Rispondi SOLO con JSON valido, senza testo attorno: {\"title\":\"titolo breve\",\"bpm\":110,\"notes\":[{\"freq\":261.63,\"start\":0,\"dur\":1,\"wave\":\"sine\"}]}. Regole: massimo 24 note; freq in Hz tra 110 e 1200; start e dur in battiti (numeri); wave uno tra sine, triangle, square, sawtooth. Crea una melodia piacevole e coerente con la richiesta.";
    let req = ChatRequest {
        model,
        messages: vec![
            LlmMessage::text("system", system),
            LlmMessage::text("user", format!("Componi una breve melodia per: {prompt}")),
        ],
        temperature: 0.6,
    };
    let llm_text = tokio::time::timeout(Duration::from_secs(30), ctx.api.complete(req))
        .await
        .ok()
        .and_then(|r| r.ok())
        .map(|r| r.text);
    let (spec, source) = match llm_text {
        Some(text) if text.contains('{') => {
            let mut s = media::parse_music_spec(&text);
            if s.title.is_none() {
                s.title = Some(prompt.chars().take(40).collect());
            }
            (s, "Jyaq + sintetizzatore WAV")
        }
        _ => {
            let mut s = media::MusicSpec::default();
            s.title = Some(prompt.chars().take(40).collect());
            (s, "Sintetizzatore WAV (melodia predefinita)")
        }
    };
    ctx.sink
        .send(UiEvent::Status("🎼 Sintetizzo il file WAV…".into()));
    let bytes = media::synthesize_music_wav(&spec);
    let name = format!("skola-qyal-musica-{}.wav", media::timestamp_slug());
    let path = media::unique_path(&ctx.output_dir, &name);
    fs::write(&path, &bytes).map_err(|e| format!("salvo musica: {e}"))?;
    Ok((
        MediaItem {
            kind: "music".into(),
            path: path.display().to_string(),
            label: source.to_string(),
            prompt: prompt.to_string(),
            ts: now_secs(),
        },
        format!("🎵 {source}"),
    ))
}

/// Costruisce un messaggio JSON leggibile per i tool (utile in test).
pub fn tool_call_json(tool: &str, args: serde_json::Value) -> String {
    json!({ "tool": tool, "args": args }).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{Approvals, Config};
    use crate::tools::AutoApprover;

    #[test]
    fn stream_visible_hides_tool_blocks_and_tags() {
        let raw = "Ciao!\n```tool\n{\"tool\":\"read_file\",\"args\":{\"path\":\"x\"}}\n```\nFatto [MEMORY: ama Rust] [FILE:txt:note.txt]\ncontenuto\n[/FILE]";
        let clean = stream_visible(raw);
        assert!(clean.contains("Ciao!"));
        assert!(clean.contains("Fatto"));
        assert!(!clean.contains("read_file"));
        assert!(!clean.contains("MEMORY"));
        assert!(!clean.contains("FILE"));
    }

    #[test]
    fn stream_visible_hides_partial_tags() {
        assert_eq!(stream_visible("Ciao [MEM").trim(), "Ciao");
        assert_eq!(stream_visible("Ciao [MEMORY: piccolo").trim(), "Ciao");
        assert_eq!(stream_visible("Ciao [normale").trim(), "Ciao [normale");
        let full = stream_visible("Ciao [MEMORY: fatto] mondo");
        assert_eq!(full.trim(), "Ciao  mondo");
    }

    #[test]
    fn plain_printer_is_incremental() {
        let p = PlainPrinter::new(false);
        let sink = EventSink::Plain(Arc::new(Mutex::new(p)));
        sink.delta("Ec");
        sink.delta("o\n```to");
        sink.delta("ol\n{\"tool\":\"x\"}\n```\nfinale");
        if let EventSink::Plain(p) = &sink {
            let p = p.lock().unwrap();
            assert_eq!(p.printed, "Eco\nfinale");
        }
    }

    #[tokio::test]
    async fn media_empty_prompt_errors() {
        let api = Api::from_config(&Config::default());
        let (tx, _rx) = mpsc::unbounded_channel();
        let ctx = TurnCtx {
            api,
            workspace: std::env::temp_dir(),
            backups_dir: std::env::temp_dir(),
            output_dir: std::env::temp_dir(),
            approvals: Approvals::ReadOnly,
            session_auto: Arc::new(AtomicBool::new(false)),
            cancel: Arc::new(AtomicBool::new(false)),
            cancel_notify: Arc::new(Notify::new()),
            approver: Arc::new(AutoApprover),
            sink: EventSink::Tui { tab: 0, tx },
        };
        let out = run_media_task(ctx, MediaKind::Image, "   ".into(), "it".into()).await;
        assert!(out.error.is_some());
    }

    #[test]
    fn tool_call_json_helper() {
        let s = tool_call_json("read_file", json!({"path":"a.txt"}));
        assert!(s.contains("read_file"));
    }
}
