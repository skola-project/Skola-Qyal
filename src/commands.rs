//! Sessione condivisa e gestione dei comandi slash (usata da TUI e modalità plain).

use crate::agent::{EventSink, MediaKind, MediaMode, TurnCtx};
use crate::app::{self, PendingAttachment};
use crate::media;
use crate::net::{self, Api};
use crate::store::{Approvals, AttachmentMeta, Chat, Message, Store};
use crate::tools::{self, Approver, ToolCall};
use chrono::TimeZone;
use serde_json::json;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::sync::Notify;

/// Azione risultante dall'elaborazione di una riga di input.
pub enum Action {
    /// Non è un comando: va inviato a Jyaq come prompt normale.
    NotCommand,
    /// Comando eseguito senza testo da mostrare.
    Handled,
    /// Comando eseguito con un avviso da aggiungere alla chat.
    Message(String),
    /// Chiudi l'applicazione.
    Quit,
    /// Genera un media.
    Media { kind: MediaKind, prompt: String },
    /// Esegue un tool direttamente.
    Tool(ToolCall),
    /// Mostra l'albero del progetto.
    Tree(String),
    /// Cerca sul web e risponde con fonti.
    Search(String),
    /// Avvia un turno di coding forzando i tool.
    Code(String),
    /// Esegue la diagnostica.
    Doctor,
}

/// Stato condiviso tra interfaccia e comandi: configurazione, chat corrente e allegati.
pub struct Session {
    pub store: Store,
    pub workspace: PathBuf,
    pub api: Api,
    pub pending: Vec<PendingAttachment>,
    pub media_mode: MediaMode,
    pub current: Chat,
    pub session_auto: Arc<AtomicBool>,
}

impl Session {
    pub fn new(store: Store, workspace: PathBuf, session_auto: Arc<AtomicBool>) -> Self {
        let api = Api::from_config(&store.config);
        let current = store
            .chats
            .iter()
            .filter(|c| !c.temp)
            .max_by_key(|c| c.updated)
            .cloned()
            .unwrap_or_else(|| Chat::new("Nuova chat"));
        Self {
            store,
            workspace,
            api,
            pending: Vec::new(),
            media_mode: MediaMode::Text,
            current,
            session_auto,
        }
    }

    pub fn chat(&self) -> &Chat {
        &self.current
    }

    pub fn current_chat(&self) -> &Chat {
        &self.current
    }

    pub fn media_mode(&self) -> MediaMode {
        self.media_mode
    }

    pub fn has_conversation(&self) -> bool {
        self.current
            .messages
            .iter()
            .any(|m| m.role == "user" || m.role == "assistant")
    }

    /// Salva la chat corrente in `store.chats` (in testa) e su disco, se non è temporanea.
    pub fn persist_current(&mut self) {
        if self.current.temp || !self.has_conversation() {
            return;
        }
        self.current.touch();
        self.store.refresh_chats();
        self.store.chats.retain(|c| c.id != self.current.id);
        self.store.chats.insert(0, self.current.clone());
        let _ = self.store.save_chats();
    }

    /// Salva la configurazione e ricostruisce il client API (chiavi/endpoint aggiornati).
    pub fn save_config(&mut self) {
        let _ = self.store.save_config();
        self.api = Api::from_config(&self.store.config);
    }

    /// Chat salvate diverse da quella corrente, in ordine: fissate prima, poi più recenti.
    pub fn other_chats(&self) -> Vec<Chat> {
        let mut list: Vec<Chat> = self
            .store
            .chats
            .iter()
            .filter(|c| c.id != self.current.id && !c.temp)
            .cloned()
            .collect();
        list.sort_by(|a, b| {
            b.pinned
                .cmp(&a.pinned)
                .then_with(|| b.updated.cmp(&a.updated))
        });
        list
    }
}

/// Costruisce un `TurnCtx` coerente con la sessione.
pub fn make_ctx(
    session: &Session,
    cancel: Arc<AtomicBool>,
    cancel_notify: Arc<Notify>,
    approver: Arc<dyn Approver>,
    sink: EventSink,
) -> TurnCtx {
    TurnCtx {
        api: session.api.clone(),
        workspace: session.workspace.clone(),
        backups_dir: session.store.backups_dir(),
        output_dir: session.store.output_dir(),
        approvals: session.store.config.approvals,
        session_auto: session.session_auto.clone(),
        cancel,
        cancel_notify,
        approver,
        sink,
    }
}

fn clean_arg(s: &str) -> String {
    s.trim().trim_matches('"').trim_matches('\'').to_string()
}

fn split_once_ws(s: &str) -> (&str, &str) {
    let t = s.trim_start();
    match t.find(char::is_whitespace) {
        Some(i) => (&t[..i], t[i..].trim_start()),
        None => (t, ""),
    }
}

pub fn handle(session: &mut Session, input: &str) -> Action {
    let trimmed = input.trim();
    if !trimmed.starts_with('/') {
        return Action::NotCommand;
    }
    let (cmd_raw, rest) = split_once_ws(trimmed);
    let cmd = cmd_raw.to_ascii_lowercase();
    let rest = rest.trim_end();
    if matches!(
        cmd.as_str(),
        "/chats" | "/open" | "/del" | "/new" | "/temp" | "/clear"
    ) {
        session.store.refresh_chats();
    }
    if cmd == "/memory" {
        session.store.refresh_memory();
    }
    match cmd.as_str() {
        "/help" | "/?" => Action::Message(app::help_commands_text()),
        "/new" => {
            if session.current.temp {
                session.current = Chat::new("Nuova chat");
            } else {
                session.persist_current();
                session.current = Chat::new("Nuova chat");
            }
            Action::Message("Nuova chat avviata.".into())
        }
        "/temp" => {
            session.current.temp = !session.current.temp;
            if session.current.temp {
                session.store.chats.retain(|c| c.id != session.current.id);
                let _ = session.store.save_chats();
                Action::Message("Chat temporanea attiva: non verrà salvata su disco.".into())
            } else {
                session.persist_current();
                Action::Message("Chat temporanea disattivata: la conversazione verrà salvata.".into())
            }
        }
        "/chats" => {
            let list = session.other_chats();
            if list.is_empty() {
                return Action::Message("Nessun'altra chat salvata. Usa /new per iniziare.".into());
            }
            let mut s = String::from("### Chat salvate\n");
            for (i, c) in list.iter().enumerate() {
                let when = chrono::Local
                    .timestamp_opt(c.updated as i64, 0)
                    .single()
                    .map(|d| d.format("%d/%m %H:%M").to_string())
                    .unwrap_or_default();
                let pin = if c.pinned { "📌 " } else { "" };
                let n = c
                    .messages
                    .iter()
                    .filter(|m| m.role == "user" || m.role == "assistant")
                    .count();
                s.push_str(&format!(
                    "{}. {pin}**{}** — {n} messaggi · {when}\n",
                    i + 1,
                    c.title
                ));
            }
            s.push_str("\nUsa `/open <n>` per aprire una chat, `/del <n>` per eliminarla.");
            Action::Message(s)
        }
        "/open" => {
            let n: usize = match rest.trim().parse() {
                Ok(v) if v >= 1 => v,
                _ => return Action::Message("Uso: /open <numero> (vedi /chats).".into()),
            };
            if !session.current.temp {
                session.persist_current();
            }
            let list = session.other_chats();
            let Some(chosen) = list.get(n - 1).cloned() else {
                return Action::Message(format!(
                    "Chat non trovata: usa un numero da 1 a {}.",
                    list.len()
                ));
            };
            session.store.chats.retain(|c| c.id != chosen.id);
            let _ = session.store.save_chats();
            let title = chosen.title.clone();
            session.current = chosen;
            Action::Message(format!("Aperta chat: **{title}**."))
        }
        "/del" => {
            let n: usize = match rest.trim().parse() {
                Ok(v) if v >= 1 => v,
                _ => return Action::Message("Uso: /del <numero> (vedi /chats).".into()),
            };
            let list = session.other_chats();
            let Some(chosen) = list.get(n - 1) else {
                return Action::Message(format!(
                    "Chat non trovata: usa un numero da 1 a {}.",
                    list.len()
                ));
            };
            let title = chosen.title.clone();
            session.store.chats.retain(|c| c.id != chosen.id);
            let _ = session.store.save_chats();
            Action::Message(format!("Chat eliminata: **{title}**."))
        }
        "/export" => {
            let dir = session.store.output_dir();
            let _ = fs::create_dir_all(&dir);
            let name = format!("skola-qyal-chat-{}.txt", media::timestamp_slug());
            let path = media::unique_path(&dir, &name);
            let text = app::transcript_text(session.chat());
            match fs::write(&path, text) {
                Ok(_) => Action::Message(format!("Chat esportata in `{}`.", path.display())),
                Err(e) => Action::Message(format!("Esportazione fallita: {e}")),
            }
        }
        "/rename" => {
            let t = rest.trim();
            if t.is_empty() {
                return Action::Message("Uso: /rename <nuovo titolo>.".into());
            }
            session.current.title = net::truncate(t, 60);
            session.persist_current();
            Action::Message(format!("Chat rinominata in **{}**.", session.current.title))
        }
        "/pin" => {
            session.current.pinned = !session.current.pinned;
            session.persist_current();
            Action::Message(
                if session.current.pinned {
                    "Chat fissata in cima all'elenco."
                } else {
                    "Chat rimossa dai fissati."
                }
                .into(),
            )
        }
        "/model" => {
            let arg = rest.trim();
            if arg.is_empty() {
                let cur = session
                    .store
                    .config
                    .model
                    .clone()
                    .unwrap_or_else(|| "auto (scelto da Jyaq)".into());
                return Action::Message(format!(
                    "Modello attuale: **{cur}**. Modalità: **{}**. Uso: `/model <id>` oppure `/model auto` (vedi /models).",
                    session.media_mode.label()
                ));
            }
            if arg.eq_ignore_ascii_case("auto") {
                session.store.config.model = None;
                session.save_config();
                return Action::Message("Modello ripristinato su **auto** (Jyaq sceglie).".into());
            }
            if session.store.config.endpoint.is_none()
                && !crate::jyaq::allowed_for_mode(session.media_mode, arg)
            {
                return Action::Message(format!(
                    "Modello `{arg}` non disponibile in modalità **{}**. Usa `/models` per l'elenco dei modelli ammessi oppure `/mode testo` per tutti i modelli.",
                    session.media_mode.label()
                ));
            }
            session.store.config.model = Some(arg.to_string());
            session.save_config();
            let known = crate::jyaq::find_candidate(crate::jyaq::TEXT_CANDIDATES, arg).is_some();
            if known {
                Action::Message(format!("Modello forzato: **{arg}**."))
            } else {
                Action::Message(format!(
                    "Modello forzato: `{arg}` (non è nell'elenco Jyaq: verrà inviato così com'è)."
                ))
            }
        }
        "/models" => Action::Message(app::models_text(
            rest,
            session.store.config.model.as_deref(),
            session.media_mode,
        )),
        "/think" | "/thinking" => {
            let arg = rest.trim().to_ascii_lowercase();
            if arg.is_empty() {
                return Action::Message(format!(
                    "Livello thinking attuale: **{}**. Valori: auto, low, medium, high.",
                    session.store.config.thinking
                ));
            }
            if !matches!(arg.as_str(), "auto" | "low" | "medium" | "high") {
                return Action::Message("Valore non valido: usa auto, low, medium o high.".into());
            }
            session.store.config.thinking = arg.clone();
            session.save_config();
            Action::Message(format!("Thinking impostato su **{arg}**."))
        }
        "/search" => {
            let arg = rest.trim();
            if arg.is_empty() {
                let now = !session.store.config.web_search_enabled;
                session.store.config.web_search_enabled = now;
                session.save_config();
                return Action::Message(format!(
                    "Ricerca web nel prompt: **{}**.",
                    if now { "attiva" } else { "disattivata" }
                ));
            }
            if arg.eq_ignore_ascii_case("on") || arg.eq_ignore_ascii_case("off") {
                let now = arg.eq_ignore_ascii_case("on");
                session.store.config.web_search_enabled = now;
                session.save_config();
                return Action::Message(format!(
                    "Ricerca web nel prompt: **{}**.",
                    if now { "attiva" } else { "disattivata" }
                ));
            }
            Action::Search(arg.to_string())
        }
        "/image" => {
            if rest.trim().is_empty() {
                return Action::Message("Uso: /image <descrizione dell'immagine>.".into());
            }
            Action::Media {
                kind: MediaKind::Image,
                prompt: rest.trim().to_string(),
            }
        }
        "/video" => {
            if rest.trim().is_empty() {
                return Action::Message("Uso: /video <descrizione del video>.".into());
            }
            Action::Media {
                kind: MediaKind::Video,
                prompt: rest.trim().to_string(),
            }
        }
        "/music" => {
            if rest.trim().is_empty() {
                return Action::Message("Uso: /music <descrizione della melodia>.".into());
            }
            Action::Media {
                kind: MediaKind::Music,
                prompt: rest.trim().to_string(),
            }
        }
        "/tts" => {
            if rest.trim().is_empty() {
                return Action::Message("Uso: /tts <testo da leggere>.".into());
            }
            Action::Media {
                kind: MediaKind::Tts,
                prompt: rest.trim().to_string(),
            }
        }
        "/mode" => {
            let arg = rest.trim();
            if arg.is_empty() {
                let count = crate::jyaq::candidates_for_mode(session.media_mode).len();
                return Action::Message(format!(
                    "Modalità messaggi attuale: **{}** ({} modelli disponibili). Valori: testo, codice, avanzati, immagine, video, musica, tts.",
                    session.media_mode.label(),
                    count
                ));
            }
            match MediaMode::parse(arg) {
                Some(m) => {
                    let mut reset_model = None;
                    if m.is_model_restricted() && session.store.config.endpoint.is_none() {
                        let invalid = session
                            .store
                            .config
                            .model
                            .as_deref()
                            .map(|id| !crate::jyaq::allowed_for_mode(m, id))
                            .unwrap_or(false);
                        if invalid {
                            reset_model = session.store.config.model.take();
                            session.save_config();
                        }
                    }
                    session.media_mode = m;
                    let extra = if m == MediaMode::Text {
                        String::new()
                    } else if m == MediaMode::Tts {
                        " Ogni risposta di Jyaq verrà letta ad alta voce.".to_string()
                    } else if m.is_model_restricted() {
                        let count = crate::jyaq::candidates_for_mode(m).len();
                        format!(
                            " Disponibili {} modelli (vedi /models); /model accetta solo quelli ammessi.",
                            count
                        )
                    } else {
                        " Ogni messaggio genererà un contenuto multimediale.".to_string()
                    };
                    let reset_note = reset_model
                        .map(|id| format!(
                            " Il modello forzato `{id}` non è ammesso in questa modalità: ripristinato su auto."
                        ))
                        .unwrap_or_default();
                    Action::Message(format!(
                        "Modalità messaggi impostata su **{}**.{}{}",
                        m.label(),
                        extra,
                        reset_note
                    ))
                }
                None => Action::Message(
                    "Modalità non valida: usa testo, codice, avanzati, immagine, video, musica o tts."
                        .into(),
                ),
            }
        }
        "/attach" => {
            if session.pending.len() >= 5 {
                return Action::Message(
                    "Hai già 5 allegati in attesa: invia il messaggio o usa /attachments clear."
                        .into(),
                );
            }
            match app::read_attachment(rest, &session.workspace) {
                Ok(att) => {
                    let name = att.meta.name.clone();
                    let kind = att.meta.kind.clone();
                    session.pending.push(att);
                    Action::Message(format!(
                        "Allegato **{name}** ({kind}) pronto ({} di 5).",
                        session.pending.len()
                    ))
                }
                Err(e) => Action::Message(e),
            }
        }
        "/attachments" => {
            if rest.trim().eq_ignore_ascii_case("clear") {
                session.pending.clear();
                return Action::Message("Allegati in attesa rimossi.".into());
            }
            if session.pending.is_empty() {
                return Action::Message(
                    "Nessun allegato in attesa. Usa /attach <file> o /attachments clear.".into(),
                );
            }
            let mut s = String::from("### Allegati in attesa\n");
            for (i, a) in session.pending.iter().enumerate() {
                s.push_str(&format!("{}. **{}** — {}\n", i + 1, a.meta.name, a.meta.kind));
            }
            s.push_str("\nVerranno inclusi nel prossimo messaggio, oppure usa `/attachments clear`.");
            Action::Message(s)
        }
        "/memory" => handle_memory(session, rest),
        "/files" => Action::Message(app::list_output_text(&session.store, false)),
        "/media" => Action::Message(app::list_output_text(&session.store, true)),
        "/lang" | "/language" => {
            let arg = rest.trim().to_ascii_lowercase();
            if arg.is_empty() {
                return Action::Message(format!(
                    "Lingua attuale: **{}**. Valori: auto, it, en, es, fr, de, pt, ja.",
                    session.store.config.response_lang
                ));
            }
            if !matches!(arg.as_str(), "auto" | "it" | "en" | "es" | "fr" | "de" | "pt" | "ja") {
                return Action::Message(
                    "Lingua non supportata: usa auto, it, en, es, fr, de, pt o ja.".into(),
                );
            }
            session.store.config.response_lang = arg.clone();
            session.save_config();
            Action::Message(format!("Lingua risposte impostata su **{arg}**."))
        }
        "/system" => {
            let arg = rest.trim();
            if arg.is_empty() {
                let cur = if session.store.config.custom_instructions.trim().is_empty() {
                    "nessuna".to_string()
                } else {
                    format!("`{}`", session.store.config.custom_instructions.trim())
                };
                return Action::Message(format!(
                    "Istruzioni personalizzate: {cur}. Uso: `/system <testo>` oppure `/system clear`."
                ));
            }
            if arg.eq_ignore_ascii_case("clear") || arg.eq_ignore_ascii_case("reset") {
                session.store.config.custom_instructions.clear();
                session.save_config();
                return Action::Message("Istruzioni personalizzate rimosse.".into());
            }
            session.store.config.custom_instructions = arg.to_string();
            session.save_config();
            Action::Message("Istruzioni personalizzate aggiornate.".into())
        }
        "/theme" => {
            let arg = rest.trim().to_ascii_lowercase();
            if !matches!(arg.as_str(), "dark" | "light") {
                return Action::Message(format!(
                    "Tema attuale: **{}**. Uso: `/theme dark` o `/theme light`.",
                    session.store.config.theme
                ));
            }
            session.store.config.theme = arg.clone();
            session.save_config();
            Action::Message(format!("Tema impostato su **{arg}**."))
        }
        "/mascot" => {
            let arg = rest.trim().to_ascii_lowercase();
            let on = match arg.as_str() {
                "on" | "si" | "sì" => true,
                "off" | "no" => false,
                "" => !session.store.config.mascot,
                _ => return Action::Message("Uso: /mascot [on|off].".into()),
            };
            session.store.config.mascot = on;
            session.save_config();
            Action::Message(format!(
                "Kimih: **{}**.",
                if on { "visibile" } else { "nascosto" }
            ))
        }
        "/tools" => {
            let mut s = String::from("### Tool dell'agente\n");
            for (name, desc, ro) in tools::tool_names() {
                s.push_str(&format!(
                    "- **{name}** — {desc}{}\n",
                    if ro {
                        " · sola lettura"
                    } else {
                        " · richiede approvazione"
                    }
                ));
            }
            s.push_str("\nAttiva/disattiva con `/agent on|off`, politica con `/approvals ask|auto|readonly`.");
            Action::Message(s)
        }
        "/agent" => {
            let arg = rest.trim().to_ascii_lowercase();
            let on = match arg.as_str() {
                "on" | "si" | "sì" => true,
                "off" | "no" => false,
                "" => !session.store.config.agent,
                _ => return Action::Message("Uso: /agent [on|off].".into()),
            };
            session.store.config.agent = on;
            session.save_config();
            Action::Message(format!(
                "Modalità agente (tool): **{}**.",
                if on { "attiva" } else { "disattivata" }
            ))
        }
        "/approvals" => {
            let arg = rest.trim().to_ascii_lowercase();
            if arg.is_empty() {
                return Action::Message(format!(
                    "Approvazioni: **{}** — {}. Valori: ask, auto, readonly.",
                    session.store.config.approvals.label(),
                    session.store.config.approvals.description()
                ));
            }
            match Approvals::parse(&arg) {
                Some(p) => {
                    session.store.config.approvals = p;
                    match p {
                        Approvals::Ask => session.session_auto.store(false, Ordering::SeqCst),
                        Approvals::ReadOnly => session.session_auto.store(false, Ordering::SeqCst),
                        Approvals::Auto => {}
                    }
                    session.save_config();
                    Action::Message(format!(
                        "Approvazioni impostate su **{}** — {}.",
                        p.label(),
                        p.description()
                    ))
                }
                None => Action::Message("Valore non valido: usa ask, auto o readonly.".into()),
            }
        }
        "/read" => {
            let path = clean_arg(rest);
            if path.is_empty() {
                return Action::Message("Uso: /read <file>.".into());
            }
            Action::Tool(ToolCall::new("read_file", json!({ "path": path })))
        }
        "/write" => {
            let (path_raw, content_raw) = split_once_ws(rest);
            let path = clean_arg(path_raw);
            if path.is_empty() || content_raw.is_empty() {
                return Action::Message(
                    "Uso: /write <file> <testo> (usa \\n per andare a capo).".into(),
                );
            }
            let content = app::decode_escapes(content_raw);
            Action::Tool(ToolCall::new(
                "write_file",
                json!({ "path": path, "content": content }),
            ))
        }
        "/edit" => {
            let (path_raw, pair) = split_once_ws(rest);
            let path = clean_arg(path_raw);
            let (old, new) = match pair.find("=>") {
                Some(i) => (&pair[..i], &pair[i + 2..]),
                None => {
                    return Action::Message("Uso: /edit <file> <vecchio> => <nuovo>.".into());
                }
            };
            if path.is_empty() || old.is_empty() {
                return Action::Message("Uso: /edit <file> <vecchio> => <nuovo>.".into());
            }
            Action::Tool(ToolCall::new(
                "edit_file",
                json!({
                    "path": path,
                    "old_string": app::decode_escapes(old.trim()),
                    "new_string": app::decode_escapes(new.trim()),
                }),
            ))
        }
        "/ls" => {
            let path = if rest.trim().is_empty() {
                ".".to_string()
            } else {
                clean_arg(rest)
            };
            Action::Tool(ToolCall::new("list_dir", json!({ "path": path })))
        }
        "/tree" => {
            let path = if rest.trim().is_empty() {
                ".".to_string()
            } else {
                clean_arg(rest)
            };
            Action::Tree(path)
        }
        "/grep" => {
            let (pattern, dir) = split_once_ws(rest);
            if pattern.is_empty() {
                return Action::Message("Uso: /grep <regex> [cartella].".into());
            }
            let path = if dir.trim().is_empty() {
                ".".to_string()
            } else {
                clean_arg(dir)
            };
            Action::Tool(ToolCall::new(
                "search_code",
                json!({ "pattern": pattern, "path": path }),
            ))
        }
        "/find" => {
            let (pattern, dir) = split_once_ws(rest);
            if pattern.is_empty() {
                return Action::Message("Uso: /find <glob> [cartella].".into());
            }
            let path = if dir.trim().is_empty() {
                ".".to_string()
            } else {
                clean_arg(dir)
            };
            Action::Tool(ToolCall::new(
                "find_files",
                json!({ "pattern": pattern, "path": path }),
            ))
        }
        "/run" => {
            if rest.trim().is_empty() {
                return Action::Message("Uso: /run <comando>.".into());
            }
            Action::Tool(ToolCall::new(
                "run_command",
                json!({ "command": rest.trim() }),
            ))
        }
        "/git" => Action::Tool(ToolCall::new("git", json!({ "args": rest.trim() }))),
        "/code" => {
            if rest.trim().is_empty() {
                return Action::Message("Uso: /code <istruzione per il progetto>.".into());
            }
            Action::Code(rest.trim().to_string())
        }
        "/key" => handle_key(session, rest),
        "/endpoint" => handle_endpoint(session, rest),
        "/config" => Action::Message(app::config_summary(
            &session.store.config,
            &session.store,
            &session.workspace,
            &session.api,
        )),
        "/doctor" => Action::Doctor,
        "/tab" | "/tabs" => Action::Message(
            "Le tab multitasking sono disponibili nella TUI: usa Ctrl+T per una nuova tab, Ctrl+X per chiuderla, Alt+1…5, Ctrl+PgUp/PgDn, /tab <n> o un clic sulla tab per cambiare, Ctrl+G o il pulsante ▦ per il tiling."
                .into(),
        ),
        "/clear" => {
            session.current.messages.clear();
            session.current.title = "Nuova chat".into();
            session.store.chats.retain(|c| c.id != session.current.id);
            let _ = session.store.save_chats();
            Action::Message("Chat svuotata.".into())
        }
        "/quit" | "/exit" | "/q" => Action::Quit,
        _ => Action::Message(format!(
            "Comando sconosciuto: `{cmd_raw}`. Scrivi /help per l'elenco dei comandi."
        )),
    }
}

fn handle_memory(session: &mut Session, rest: &str) -> Action {
    let (sub, arg) = split_once_ws(rest);
    match sub.to_ascii_lowercase().as_str() {
        "" => {
            if session.store.memory.is_empty() {
                return Action::Message(
                    "La memoria è vuota. Jyaq può aggiungere ricordi con [MEMORY: ...] oppure usa /memory add <testo>."
                        .into(),
                );
            }
            let mut s = format!("### Memoria ({} voci)\n", session.store.memory.len());
            for (i, m) in session.store.memory.iter().enumerate() {
                s.push_str(&format!("{}. {}\n", i + 1, m.text));
            }
            s.push_str("\nUso: `/memory add <testo>`, `/memory del <n>`, `/memory clear`.");
            Action::Message(s)
        }
        "add" => {
            let text = arg.trim();
            if text.is_empty() {
                return Action::Message("Uso: /memory add <testo>.".into());
            }
            if session.store.add_memory(text) {
                let _ = session.store.save_memory();
                Action::Message(format!("Ricordo aggiunto: {text}"))
            } else {
                Action::Message("Questo ricordo è già presente (o troppo simile).".into())
            }
        }
        "del" | "delete" | "rm" => {
            let n: usize = match arg.trim().parse() {
                Ok(v) if v >= 1 => v,
                _ => return Action::Message("Uso: /memory del <numero> (vedi /memory).".into()),
            };
            if n > session.store.memory.len() {
                return Action::Message(format!(
                    "Voce non trovata: la memoria ha {} elementi.",
                    session.store.memory.len()
                ));
            }
            let removed = session.store.memory.remove(n - 1);
            let _ = session.store.save_memory();
            Action::Message(format!("Ricordo rimosso: {}", removed.text))
        }
        "clear" | "reset" => {
            session.store.memory.clear();
            let _ = session.store.save_memory();
            Action::Message("Memoria svuotata.".into())
        }
        _ => Action::Message("Uso: /memory [add <testo>|del <n>|clear].".into()),
    }
}

fn handle_key(session: &mut Session, rest: &str) -> Action {
    let (sub, arg) = split_once_ws(rest);
    match sub.to_ascii_lowercase().as_str() {
        "" => {
            let status = session.api.key_status();
            let gemini = if session.api.gemini_keys.is_empty() {
                "nessuna".to_string()
            } else {
                format!("{} configurata/e", session.api.gemini_keys.len())
            };
            Action::Message(format!(
                "Chiave Pollinations: {status}.\nChiavi Gemini: {gemini}.\nUso: `/key set <chiave>` oppure `/key clear`. La chiave viene salvata solo in locale (config.json)."
            ))
        }
        "set" => {
            let key = arg.trim();
            if key.is_empty() {
                return Action::Message("Uso: /key set <chiave>.".into());
            }
            if !net::is_valid_pollinations_key(key) {
                return Action::Message(
                    "Chiave non valida: le chiavi `pk_` sono pubbliche e non autenticano. Crea una chiave segreta su https://enter.pollinations.ai/keys."
                        .into(),
                );
            }
            session.store.config.api_key = Some(key.to_string());
            session.save_config();
            Action::Message("Chiave Pollinations salvata in locale (non verrà mostrata).".into())
        }
        "clear" | "remove" | "rm" => {
            session.store.config.api_key = None;
            session.save_config();
            Action::Message("Chiave Pollinations rimossa dalla configurazione.".into())
        }
        _ => Action::Message("Uso: /key [set <chiave>|clear].".into()),
    }
}

fn handle_endpoint(session: &mut Session, rest: &str) -> Action {
    let arg = rest.trim();
    if arg.is_empty() {
        let cur = session
            .store
            .config
            .endpoint
            .clone()
            .unwrap_or_else(|| "nessuno (cloud Jyaq)".into());
        let model = session
            .api
            .local_model(session.store.config.model.as_deref());
        return Action::Message(format!(
            "Endpoint personalizzato: `{cur}` · modello: `{model}`.\nUso: `/endpoint <url> [modello]` oppure `/endpoint off`."
        ));
    }
    if arg.eq_ignore_ascii_case("off") || arg.eq_ignore_ascii_case("none") {
        session.store.config.endpoint = None;
        session.save_config();
        return Action::Message("Endpoint personalizzato disattivato: torno al cloud Jyaq.".into());
    }
    let (url, model) = split_once_ws(arg);
    let url = url.trim();
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Action::Message(
            "URL non valido: deve iniziare con http:// o https:// (es. http://localhost:11434/v1)."
                .into(),
        );
    }
    session.store.config.endpoint = Some(url.to_string());
    if !model.trim().is_empty() {
        session.store.config.model = Some(model.trim().to_string());
    }
    session.save_config();
    Action::Message(format!(
        "Endpoint personalizzato impostato: `{}` · modello: `{}`. Nota: la variabile d'ambiente SKOLA_QYAL_ENDPOINT ha la precedenza.",
        session.api.endpoint.as_deref().unwrap_or(url),
        session.api.local_model(session.store.config.model.as_deref())
    ))
}

/// Costruisce un messaggio di sistema (nota) da mostrare nella chat.
pub fn system_notice(content: impl Into<String>) -> Message {
    app::system_message(content)
}

/// Nome del comando slash per un tipo di media (per mostrare la richiesta nella chat).
pub fn media_command(kind: MediaKind) -> &'static str {
    match kind {
        MediaKind::Image => "/image",
        MediaKind::Video => "/video",
        MediaKind::Music => "/music",
        MediaKind::Tts => "/tts",
    }
}

/// Etichetta breve per i tipi di media.
pub fn media_kind_label(kind: MediaKind) -> &'static str {
    match kind {
        MediaKind::Image => "immagine",
        MediaKind::Video => "video",
        MediaKind::Music => "musica",
        MediaKind::Tts => "voce",
    }
}

/// Messaggio di aiuto compatto per la modalità plain.
pub fn plain_banner(workspace: &std::path::Path) -> String {
    format!(
        "Skola Qyal {} — digita un messaggio oppure /help · workspace: {}",
        crate::VERSION,
        workspace.display()
    )
}

/// Converte un AttachmentMeta in un'etichetta leggibile.
pub fn attachment_label(meta: &AttachmentMeta) -> String {
    format!("{} ({})", meta.name, meta.kind)
}

/// Normalizza la stringa di stato per l'header quando la chat è temporanea.
pub fn temp_badge(chat: &Chat) -> &'static str {
    if chat.temp {
        "temp"
    } else {
        ""
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Config;

    fn test_session() -> Session {
        let mut data_dir = std::env::temp_dir();
        data_dir.push(format!("skola-qyal-test-{}", crate::store::now_ms()));
        let _ = fs::create_dir_all(&data_dir);
        let store = Store {
            config: Config::default(),
            chats: Vec::new(),
            memory: Vec::new(),
            data_dir,
            config_dir: std::env::temp_dir(),
        };
        Session::new(
            store,
            std::env::temp_dir(),
            Arc::new(AtomicBool::new(false)),
        )
    }

    #[test]
    fn non_command_is_passed_through() {
        let mut s = test_session();
        assert!(matches!(
            handle(&mut s, "ciao come stai"),
            Action::NotCommand
        ));
    }

    #[test]
    fn unknown_command_message() {
        let mut s = test_session();
        match handle(&mut s, "/boh") {
            Action::Message(m) => assert!(m.contains("sconosciuto")),
            _ => panic!("atteso messaggio"),
        }
    }

    #[test]
    fn mode_and_agent_toggle() {
        let mut s = test_session();
        handle(&mut s, "/mode image");
        assert_eq!(s.media_mode(), MediaMode::Image);
        handle(&mut s, "/mode testo");
        assert_eq!(s.media_mode(), MediaMode::Text);
        handle(&mut s, "/agent off");
        assert!(!s.store.config.agent);
        handle(&mut s, "/agent on");
        assert!(s.store.config.agent);
    }

    #[test]
    fn mode_code_and_advanced_restrict_models() {
        let mut s = test_session();
        match handle(&mut s, "/mode codice") {
            Action::Message(m) => assert!(m.contains("codice")),
            _ => panic!("atteso messaggio"),
        }
        assert_eq!(s.media_mode(), MediaMode::Code);
        match handle(&mut s, "/models") {
            Action::Message(m) => {
                assert!(m.contains("openai/gpt-5.3-codex"));
                assert!(!m.contains("openai/gpt-5.4-nano"));
            }
            _ => panic!("atteso elenco"),
        }
        match handle(&mut s, "/model openai/gpt-5.4-nano") {
            Action::Message(m) => assert!(m.contains("non disponibile")),
            _ => panic!("atteso rifiuto"),
        }
        assert!(s.store.config.model.is_none());
        handle(&mut s, "/model openai/gpt-5.3-codex");
        assert_eq!(
            s.store.config.model.as_deref(),
            Some("openai/gpt-5.3-codex")
        );

        // Un modello advanced resta valido passando a /mode avanzati.
        handle(&mut s, "/mode avanzati");
        assert_eq!(s.media_mode(), MediaMode::Advanced);
        assert_eq!(
            s.store.config.model.as_deref(),
            Some("openai/gpt-5.3-codex")
        );
        match handle(&mut s, "/models") {
            Action::Message(m) => {
                assert!(m.contains("anthropic/claude-opus-5.6"));
                assert!(!m.contains("qwen/qwen3-coder-next"));
            }
            _ => panic!("atteso elenco"),
        }
        match handle(&mut s, "/model qwen/qwen3-coder-next") {
            Action::Message(m) => assert!(m.contains("non disponibile")),
            _ => panic!("atteso rifiuto"),
        }
        // Un modello solo-code viene rimosso passando ad avanzati.
        handle(&mut s, "/mode codice");
        handle(&mut s, "/model qwen/qwen3-coder-next");
        assert_eq!(
            s.store.config.model.as_deref(),
            Some("qwen/qwen3-coder-next")
        );
        handle(&mut s, "/mode avanzati");
        assert_eq!(s.media_mode(), MediaMode::Advanced);
        assert!(s.store.config.model.is_none());
        handle(&mut s, "/model auto");
        handle(&mut s, "/mode testo");
        assert_eq!(s.media_mode(), MediaMode::Text);
        match handle(&mut s, "/models") {
            Action::Message(m) => assert!(m.contains("openai/gpt-5.4-nano")),
            _ => panic!("atteso elenco"),
        }
    }

    #[test]
    fn memory_add_and_delete() {
        let mut s = test_session();
        handle(&mut s, "/memory add Ama il tè verde");
        assert_eq!(s.store.memory.len(), 1);
        handle(&mut s, "/memory del 1");
        assert!(s.store.memory.is_empty());
    }

    #[test]
    fn direct_tool_commands() {
        let mut s = test_session();
        match handle(&mut s, "/read Cargo.toml") {
            Action::Tool(c) => {
                assert_eq!(c.tool, "read_file");
                assert_eq!(c.args["path"], "Cargo.toml");
            }
            _ => panic!("atteso tool"),
        }
        match handle(&mut s, "/write nota.txt ciao\\nmondo") {
            Action::Tool(c) => {
                assert_eq!(c.tool, "write_file");
                assert_eq!(c.args["content"], "ciao\nmondo");
            }
            _ => panic!("atteso tool"),
        }
        match handle(&mut s, "/edit a.txt vecchio => nuovo") {
            Action::Tool(c) => {
                assert_eq!(c.tool, "edit_file");
                assert_eq!(c.args["old_string"], "vecchio");
                assert_eq!(c.args["new_string"], "nuovo");
            }
            _ => panic!("atteso tool"),
        }
        match handle(&mut s, "/run cargo test") {
            Action::Tool(c) => assert_eq!(c.args["command"], "cargo test"),
            _ => panic!("atteso tool"),
        }
        assert!(
            matches!(handle(&mut s, "/code aggiungi test"), Action::Code(p) if p == "aggiungi test")
        );
        assert!(
            matches!(handle(&mut s, "/search meteo roma"), Action::Search(q) if q == "meteo roma")
        );
    }

    #[test]
    fn new_and_clear_reset_chat() {
        let mut s = test_session();
        s.current.messages.push(Message::user("ciao"));
        s.current.messages.push(Message::assistant("ehi"));
        let old_id = s.current.id.clone();
        handle(&mut s, "/new");
        assert_ne!(s.current.id, old_id);
        assert!(s.current.messages.is_empty());
        assert!(s.other_chats().iter().any(|c| c.id == old_id));
        s.current.messages.push(Message::user("x"));
        handle(&mut s, "/clear");
        assert!(s.current.messages.is_empty());
    }

    #[test]
    fn temp_chat_is_excluded_from_saved() {
        let mut s = test_session();
        handle(&mut s, "/temp");
        assert!(s.current.temp);
        s.current.messages.push(Message::user("ciao"));
        s.current.messages.push(Message::assistant("ehi"));
        s.persist_current();
        assert!(s.store.chats.iter().all(|c| c.id != s.current.id));
    }
}
