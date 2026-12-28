//! Modalità a riga di comando (--plain o stdout non TTY): REPL con streaming,
//! stessi comandi della TUI e approvazioni su stdin.

use crate::agent::{self, ChatTurnInput, EventSink, MediaKind, MediaMode, TurnOutput, UiEvent};
use crate::app::{self, CliOptions, PendingAttachment};
use crate::commands::{self, Action, Session};
use crate::jyaq;
use crate::store::{self, AttachmentMeta, Message, Store};
use crate::tools::{self, Approver, RejectApprover, StdinApprover, ToolCall};
use std::io::{self, IsTerminal, Write};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use tokio::sync::Notify;

fn take_pending(session: &mut Session) -> (Vec<String>, String, Vec<AttachmentMeta>) {
    let drained: Vec<PendingAttachment> = session.pending.drain(..).collect();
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

fn push_user(
    session: &mut Session,
    display: String,
    title_src: &str,
    attachments: Vec<AttachmentMeta>,
) {
    let mut m = Message::user(display);
    m.attachments = attachments;
    if session.current.title.trim().is_empty() || session.current.title == "Nuova chat" {
        let t = store::generate_title(title_src);
        if !t.trim().is_empty() {
            session.current.title = t;
        }
    }
    session.current.messages.push(m);
}

fn make_ctx(
    session: &Session,
    approver: &Arc<dyn Approver>,
    cancel: &Arc<AtomicBool>,
    notify: &Arc<Notify>,
) -> crate::agent::TurnCtx {
    commands::make_ctx(
        session,
        cancel.clone(),
        notify.clone(),
        approver.clone(),
        EventSink::plain(app::color_stderr()),
    )
}

fn commit_plain(session: &mut Session, out: &TurnOutput) {
    let temp = session.current.temp;
    let mut notes = out.notes.clone();
    if !temp && !out.memories.is_empty() {
        let mut saved_any = false;
        for mem in &out.memories {
            if session.store.add_memory(mem) {
                saved_any = true;
                notes.push(format!("🧠 Memoria salvata: {mem}"));
            }
        }
        if saved_any {
            let _ = session.store.save_memory();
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
        session.current.messages.push(m);
    }
    if let Some(err) = &out.error {
        if !notes.iter().any(|n| n.contains(err)) {
            session
                .current
                .messages
                .push(commands::system_notice(format!("⚠ {err}")));
        }
    }
    session.persist_current();
}

fn report(out: &TurnOutput) {
    app::print_turn_artifacts(out);
    if let Some(err) = &out.error {
        let color = app::color_stderr();
        let (red, reset) = if color {
            ("\x1b[31m", "\x1b[0m")
        } else {
            ("", "")
        };
        eprintln!("{red}⚠ {err}{reset}");
    }
    println!();
    let _ = io::stdout().flush();
}

#[allow(clippy::too_many_arguments)]
async fn plain_agent_turn(
    session: &mut Session,
    approver: &Arc<dyn Approver>,
    cancel: &Arc<AtomicBool>,
    notify: &Arc<Notify>,
    prompt: String,
    force_agent: bool,
    speak_reply: bool,
    search: Option<String>,
    display: String,
    take_attachments: bool,
) {
    let history = app::history_for_llm(session.chat());
    let (images, attachment_text, metas) = if take_attachments {
        take_pending(session)
    } else {
        (Vec::new(), String::new(), Vec::new())
    };
    push_user(session, display, &prompt, metas);
    let config = session.store.config.clone();
    let memory = session.store.memory.clone();
    let lang = jyaq::resolve_lang(&config.response_lang, &prompt).to_string();
    let agent_on = force_agent || config.agent;
    let mode_note = if speak_reply {
        Some("Modalità voce attiva: la risposta verrà letta ad alta voce.".to_string())
    } else {
        None
    };
    let input = ChatTurnInput {
        prompt,
        history,
        images,
        attachment_text,
        config,
        memory,
        agent: agent_on,
        lang,
        mode: session.media_mode,
        mode_note,
        search_results: None,
        speak_reply,
    };
    let ctx = make_ctx(session, approver, cancel, notify);
    let out = match search {
        Some(q) => agent::run_search_turn(ctx, input, q).await,
        None => agent::run_agent_turn(ctx, input).await,
    };
    commit_plain(session, &out);
    report(&out);
}

async fn plain_media(
    session: &mut Session,
    approver: &Arc<dyn Approver>,
    cancel: &Arc<AtomicBool>,
    notify: &Arc<Notify>,
    kind: MediaKind,
    prompt: String,
    display: String,
) {
    push_user(session, display, &prompt, Vec::new());
    let ctx = make_ctx(session, approver, cancel, notify);
    let lang = session.store.config.response_lang.clone();
    let out = agent::run_media_task(ctx, kind, prompt, lang).await;
    commit_plain(session, &out);
    report(&out);
}

async fn plain_direct_tool(
    session: &mut Session,
    approver: &Arc<dyn Approver>,
    cancel: &Arc<AtomicBool>,
    notify: &Arc<Notify>,
    call: ToolCall,
    display: String,
) {
    let title_src = call.target();
    push_user(session, display, &title_src, Vec::new());
    let ctx = make_ctx(session, approver, cancel, notify);
    let out = agent::run_direct_tool(ctx, call).await;
    if !out.content.trim().is_empty() {
        println!("{}\n", out.content);
        let _ = io::stdout().flush();
    }
    commit_plain(session, &out);
    report(&out);
}

async fn plain_tree(
    session: &mut Session,
    approver: &Arc<dyn Approver>,
    cancel: &Arc<AtomicBool>,
    notify: &Arc<Notify>,
    path: String,
    display: String,
) {
    push_user(session, display, &path, Vec::new());
    let ctx = make_ctx(session, approver, cancel, notify);
    let exec = ctx.executor();
    let out = match tools::tree_text(&exec, &path, 4) {
        Ok(tree) => {
            let content = format!("```\n{}\n```", tree.trim_end());
            println!("{content}\n");
            let _ = io::stdout().flush();
            TurnOutput {
                content,
                notes: vec![format!("⚙ tree · {path}")],
                ..Default::default()
            }
        }
        Err(e) => TurnOutput {
            error: Some(e),
            ..Default::default()
        },
    };
    commit_plain(session, &out);
    if out.error.is_some() {
        report(&out);
    }
}

async fn plain_doctor(session: &mut Session) {
    push_user(session, "/doctor".into(), "doctor", Vec::new());
    let _ = writeln!(io::stderr(), "🩺 Controllo backend e strumenti…");
    let report = app::doctor_report(
        &session.api,
        &session.store.config,
        &session.store.data_dir,
        &session.store.config_dir,
        &session.store.output_dir(),
        &session.store.backups_dir(),
        &session.workspace,
        session.store.memory.len(),
        session.store.chats.iter().filter(|c| !c.temp).count(),
    )
    .await;
    println!("{report}\n");
    let _ = io::stdout().flush();
    let out = TurnOutput {
        content: report,
        notes: vec!["🩺 Diagnostica completata".into()],
        ..Default::default()
    };
    commit_plain(session, &out);
}

/// Avvia il REPL in modalità plain.
pub async fn run_plain_repl(
    opts: &CliOptions,
    store: Store,
    workspace: PathBuf,
) -> Result<(), String> {
    let session_auto = Arc::new(AtomicBool::new(opts.yes));
    let mut session = Session::new(store, workspace, session_auto.clone());
    let interactive = io::stdin().is_terminal();
    let approver: Arc<dyn Approver> = if interactive {
        Arc::new(StdinApprover {
            interactive: true,
            auto_all: session_auto,
        })
    } else {
        Arc::new(RejectApprover)
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let notify = Arc::new(Notify::new());

    if app::color_stderr() {
        println!(
            "\x1b[1m{}\x1b[0m\n",
            commands::plain_banner(&session.workspace)
        );
    } else {
        println!("{}\n", commands::plain_banner(&session.workspace));
    }
    let _ = io::stdout().flush();

    loop {
        print!("Tu › ");
        let _ = io::stdout().flush();
        let mut buf = String::new();
        match io::stdin().read_line(&mut buf) {
            Ok(0) | Err(_) => {
                println!();
                break;
            }
            Ok(_) => {}
        }
        let line = buf.trim().to_string();
        if line.is_empty() {
            continue;
        }
        let action = commands::handle(&mut session, &line);
        match action {
            Action::NotCommand => match session.media_mode {
                MediaMode::Image => {
                    let display = format!("/image {line}");
                    plain_media(
                        &mut session,
                        &approver,
                        &cancel,
                        &notify,
                        MediaKind::Image,
                        line.clone(),
                        display,
                    )
                    .await;
                }
                MediaMode::Video => {
                    let display = format!("/video {line}");
                    plain_media(
                        &mut session,
                        &approver,
                        &cancel,
                        &notify,
                        MediaKind::Video,
                        line.clone(),
                        display,
                    )
                    .await;
                }
                MediaMode::Music => {
                    let display = format!("/music {line}");
                    plain_media(
                        &mut session,
                        &approver,
                        &cancel,
                        &notify,
                        MediaKind::Music,
                        line.clone(),
                        display,
                    )
                    .await;
                }
                MediaMode::Tts => {
                    plain_agent_turn(
                        &mut session,
                        &approver,
                        &cancel,
                        &notify,
                        line.clone(),
                        false,
                        true,
                        None,
                        line.clone(),
                        true,
                    )
                    .await;
                }
                MediaMode::Text | MediaMode::Code | MediaMode::Advanced => {
                    plain_agent_turn(
                        &mut session,
                        &approver,
                        &cancel,
                        &notify,
                        line.clone(),
                        false,
                        false,
                        None,
                        line.clone(),
                        true,
                    )
                    .await;
                }
            },
            Action::Handled => {
                session.persist_current();
            }
            Action::Message(m) => {
                println!("{m}\n");
                let _ = io::stdout().flush();
                session.current.messages.push(app::system_message(m));
                session.persist_current();
            }
            Action::Quit => {
                session.persist_current();
                break;
            }
            Action::Media { kind, prompt } => {
                let display = format!("{} {prompt}", commands::media_command(kind));
                plain_media(
                    &mut session,
                    &approver,
                    &cancel,
                    &notify,
                    kind,
                    prompt,
                    display,
                )
                .await;
            }
            Action::Tool(call) => {
                plain_direct_tool(&mut session, &approver, &cancel, &notify, call, line).await;
            }
            Action::Tree(path) => {
                plain_tree(&mut session, &approver, &cancel, &notify, path, line).await;
            }
            Action::Search(q) => {
                plain_agent_turn(
                    &mut session,
                    &approver,
                    &cancel,
                    &notify,
                    q.clone(),
                    false,
                    false,
                    Some(q),
                    line,
                    true,
                )
                .await;
            }
            Action::Code(p) => {
                plain_agent_turn(
                    &mut session,
                    &approver,
                    &cancel,
                    &notify,
                    p.clone(),
                    true,
                    false,
                    None,
                    p,
                    true,
                )
                .await;
            }
            Action::Doctor => {
                plain_doctor(&mut session).await;
            }
        }
    }
    session.persist_current();
    Ok(())
}

#[allow(dead_code)]
fn _unused_ui_event(_: UiEvent) {}
