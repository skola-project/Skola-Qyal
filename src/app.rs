//! Avvio di Skola Qyal: parsing argomenti, modalità one-shot, diagnostica e helper condivisi.

use crate::agent::{self, ChatTurnInput, EventSink, MediaKind, MediaMode, TurnCtx, TurnOutput};
use crate::jyaq;
use crate::net::{Api, LlmMessage};
use crate::store::{self, AttachmentMeta, Chat, Config, Message, Store};
use crate::tools::{Approver, AutoApprover, RejectApprover, StdinApprover};
use base64::Engine as _;
use serde_json::json;
use std::fs;
use std::io::{IsTerminal, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use tokio::sync::Notify;

pub const COMMANDS: &[(&str, &str)] = &[
    ("/help", "Mostra i comandi disponibili"),
    ("/new", "Inizia una nuova chat"),
    ("/temp", "Attiva/disattiva chat temporanea (non salvata)"),
    ("/chats", "Elenca le chat salvate"),
    ("/open", "/open <n> apre una chat salvata"),
    ("/del", "/del <n> elimina una chat salvata"),
    ("/export", "Esporta la chat corrente in un file .txt"),
    ("/rename", "/rename <titolo> rinomina la chat"),
    ("/pin", "Fissa/rimuove la chat corrente"),
    ("/model", "/model [id|auto] forza o ripristina il modello"),
    ("/models", "/models [filtro] elenca i modelli Jyaq"),
    (
        "/think",
        "/think [low|medium|high|auto] livello di ragionamento",
    ),
    (
        "/search",
        "/search [on|off|<query>] cerca sul web o risponde con fonti",
    ),
    ("/image", "/image <prompt> genera un'immagine"),
    ("/video", "/video <prompt> genera un video"),
    ("/music", "/music <prompt> compone una melodia WAV"),
    ("/tts", "/tts <testo> sintetizza la voce"),
    (
        "/mode",
        "/mode [testo|codice|avanzati|immagine|video|musica|tts] modalità e modelli ammessi",
    ),
    ("/attach", "/attach <file> allega un file (max 5)"),
    ("/attachments", "Elenca o svuota gli allegati in attesa"),
    (
        "/memory",
        "/memory [add <testo>|del <n>|clear] gestisce la memoria",
    ),
    ("/files", "Elenca i file generati nella cartella output"),
    ("/media", "Elenca i media generati"),
    ("/lang", "/lang [auto|it|en|es|fr|de|pt|ja] lingua risposte"),
    ("/system", "/system [testo|clear] istruzioni personalizzate"),
    ("/theme", "/theme [dark|light] tema dell'interfaccia"),
    ("/mascot", "/mascot [on|off] mostra/nascondi Kimih"),
    ("/tools", "Elenca i tool dell'agente"),
    ("/agent", "/agent [on|off] attiva/disattiva i tool"),
    (
        "/approvals",
        "/approvals [ask|auto|readonly] politica di approvazione",
    ),
    ("/read", "/read <file> legge un file del workspace"),
    (
        "/write",
        "/write <file> <testo> scrive un file (\\n per andare a capo)",
    ),
    (
        "/edit",
        "/edit <file> <vecchio> => <nuovo> modifica un file",
    ),
    ("/ls", "/ls [cartella] elenca i file"),
    ("/tree", "/tree [cartella] albero del progetto"),
    ("/grep", "/grep <regex> [cartella] cerca nel codice"),
    ("/find", "/find <glob> [cartella] trova file"),
    ("/run", "/run <comando> esegue un comando nel workspace"),
    ("/git", "/git <args> esegue git nel workspace"),
    (
        "/code",
        "/code <istruzione> avvia un turno di coding con i tool",
    ),
    (
        "/key",
        "/key [set <chiave>|clear] gestisce la chiave Pollinations",
    ),
    (
        "/endpoint",
        "/endpoint <url> [modello] | off usa un endpoint custom",
    ),
    ("/config", "Mostra la configurazione effettiva"),
    ("/doctor", "Controlla backend, chiavi e strumenti"),
    ("/clear", "Svuota la chat corrente"),
    (
        "/tab",
        "/tab [new|close|next|prev|<n>|tile] gestisce le tab multitasking",
    ),
    ("/quit", "Esci da Skola Qyal"),
];

#[derive(Clone, Debug, Default)]
pub struct CliOptions {
    pub prompt: Option<String>,
    pub agent: Option<bool>,
    pub yes: bool,
    pub model: Option<String>,
    pub endpoint: Option<String>,
    pub workspace: Option<PathBuf>,
    pub no_mascot: bool,
    pub plain: bool,
    pub lang: Option<String>,
    pub search: Option<String>,
    pub image: Option<String>,
    pub video: Option<String>,
    pub music: Option<String>,
    pub tts: Option<String>,
    pub json: bool,
    pub doctor: bool,
    pub show_help: bool,
    pub show_version: bool,
    pub shell_init: Option<String>,
    pub shell_ask: Option<String>,
}

pub struct PendingAttachment {
    pub meta: AttachmentMeta,
    pub data_url: Option<String>,
    pub injected_text: Option<String>,
}

pub fn parse_args(args: Vec<String>) -> Result<CliOptions, String> {
    let mut o = CliOptions::default();
    if let Some(first) = args.first() {
        match first.to_ascii_lowercase().as_str() {
            "shell-init" => {
                if args.len() != 2 {
                    return Err("Uso: skola-qyal shell-init <bash|fish>".into());
                }
                o.shell_init = Some(args[1].to_ascii_lowercase());
                return Ok(o);
            }
            "shell-ask" => {
                let mut rest = &args[1..];
                if rest.first().map(|s| s == "--").unwrap_or(false) {
                    rest = &rest[1..];
                }
                let question = rest.join(" ");
                if question.trim().is_empty() {
                    return Err("Uso: skola-qyal shell-ask -- <domanda>".into());
                }
                o.shell_ask = Some(question);
                return Ok(o);
            }
            _ => {}
        }
    }
    let mut i = 0usize;
    let mut positionals: Vec<String> = Vec::new();
    while i < args.len() {
        let raw = args[i].clone();
        let (flag, inline): (String, Option<String>) = if raw.starts_with("--") {
            if let Some(pos) = raw.find('=') {
                (raw[..pos].to_string(), Some(raw[pos + 1..].to_string()))
            } else {
                (raw.clone(), None)
            }
        } else if raw.starts_with("-p") && raw.len() > 2 {
            (
                "-p".to_string(),
                Some(raw[2..].trim_start_matches('=').to_string()),
            )
        } else {
            (raw.clone(), None)
        };
        let next_val = |i: &mut usize| -> Result<String, String> {
            if let Some(v) = inline.clone() {
                Ok(v)
            } else if *i + 1 < args.len() {
                *i += 1;
                Ok(args[*i].clone())
            } else {
                Err(format!("opzione {flag} senza valore (usa --help)"))
            }
        };
        match flag.as_str() {
            "-h" | "--help" => o.show_help = true,
            "-V" | "--version" => o.show_version = true,
            "-p" | "--prompt" => o.prompt = Some(next_val(&mut i)?),
            "--agent" => o.agent = Some(true),
            "--no-agent" => o.agent = Some(false),
            "-y" | "--yes" => o.yes = true,
            "--model" => o.model = Some(next_val(&mut i)?),
            "--endpoint" => o.endpoint = Some(next_val(&mut i)?),
            "-C" | "--workspace" | "--cwd" => o.workspace = Some(PathBuf::from(next_val(&mut i)?)),
            "--no-mascot" => o.no_mascot = true,
            "--plain" => o.plain = true,
            "--lang" => o.lang = Some(next_val(&mut i)?),
            "--search" => o.search = Some(next_val(&mut i)?),
            "--image" => o.image = Some(next_val(&mut i)?),
            "--video" => o.video = Some(next_val(&mut i)?),
            "--music" => o.music = Some(next_val(&mut i)?),
            "--tts" => o.tts = Some(next_val(&mut i)?),
            "--json" => o.json = true,
            "--" => {
                for r in &args[i + 1..] {
                    positionals.push(r.clone());
                }
                break;
            }
            other if other.starts_with('-') && other != "-" => {
                return Err(format!("opzione sconosciuta: {other} (usa --help)"));
            }
            _ => positionals.push(raw),
        }
        i += 1;
    }
    if !positionals.is_empty() {
        if o.prompt.is_none()
            && !o.doctor
            && positionals.len() == 1
            && positionals[0].eq_ignore_ascii_case("doctor")
        {
            o.doctor = true;
        } else {
            let joined = positionals.join(" ");
            match &mut o.prompt {
                Some(p) => {
                    p.push(' ');
                    p.push_str(&joined);
                }
                None => o.prompt = Some(joined),
            }
        }
    }
    Ok(o)
}

pub fn help_text() -> String {
    let cmds = COMMANDS
        .iter()
        .map(|(n, _)| *n)
        .collect::<Vec<_>>()
        .join(" ");
    format!(
        r#"Skola Qyal {version} — agente di coding da terminale con Jyaq e Kimih

USO:
  skola-qyal [opzioni] [prompt...]
  skola-qyal doctor
  skola-qyal shell-init <bash|fish>
  skola-qyal --search <testo> [--json]
  skola-qyal --image|--video|--music|--tts <prompt> [--json]

INTEGRAZIONE SHELL:
  skola-qyal shell-init bash   Stampa l'integrazione per Bash (eval "$(skola-qyal shell-init bash)")
  skola-qyal shell-init fish   Stampa l'integrazione per Fish (skola-qyal shell-init fish | source)
  Attiva i comandi `ai <domanda>` e `? <domanda>` con directory, ultimo comando e pipe.

OPZIONI:
  -p, --prompt <testo>    Prompt singolo (usa "-" per leggere da stdin) e stampa la risposta
  --plain                 Avvia la modalità a riga di comando (senza TUI)
  --agent / --no-agent    Attiva/disattiva i tool del workspace per questa sessione
  -y, --yes               Approva automaticamente modifiche e comandi
  --model <id>            Forza il modello Jyaq (es. openai/gpt-5.3-codex)
  --endpoint <url>        Usa un endpoint OpenAI-compatibile locale o personale
  -C, --workspace <dir>   Cartella di lavoro per i tool
  --lang <codice>         Lingua risposte (it, en, es, fr, de, pt, ja, auto)
  --no-mascot             Nasconde Kimih
  --search <testo>        Cerca sul web e stampa i risultati
  --image <prompt>        Genera un'immagine
  --video <prompt>        Genera un video (frame + ffmpeg)
  --music <prompt>        Genera una melodia WAV
  --tts <testo>           Sintetizza la voce in un file audio
  --json                  Output JSON per --search e i comandi media
  doctor                  Controlla configurazione, backend e strumenti
  -h, --help              Mostra questo aiuto
  -V, --version           Mostra la versione

COMANDI NELLA CHAT (TUI e --plain):
  {commands}

AMBIENTE: POLLINATIONS_API_KEY, GEMINI_API_KEY (o GEMINI_API_KEYS), SKOLA_QYAL_ENDPOINT,
SKOLA_QYAL_MODEL, SKOLA_QYAL_HOME, SKOLA_QYAL_TIMEOUT.
I dati restano in ~/.local/share/skola-qyal (Linux) e vengono inviati solo ai backend AI scelti."#,
        version = crate::VERSION,
        commands = cmds
    )
}

fn apply_cli_overrides(store: &mut Store, opts: &CliOptions) {
    if let Some(m) = &opts.model {
        store.config.model = Some(m.clone());
    }
    if let Some(e) = &opts.endpoint {
        store.config.endpoint = Some(e.clone());
    }
    if let Some(l) = &opts.lang {
        store.config.response_lang = l.clone();
    }
    if let Some(a) = opts.agent {
        store.config.agent = a;
    }
}

pub fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let opts = parse_args(args)?;
    if opts.show_help {
        println!("{}", help_text());
        return Ok(());
    }
    if opts.show_version {
        println!("skola-qyal {}", crate::VERSION);
        return Ok(());
    }
    if let Some(shell) = &opts.shell_init {
        print!("{}", crate::shell::init_script(shell)?);
        return Ok(());
    }
    let mut store = Store::load();
    apply_cli_overrides(&mut store, &opts);
    let cwd = match &opts.workspace {
        Some(p) => PathBuf::from(store::expand_tilde(&p.to_string_lossy())),
        None => std::env::current_dir().map_err(|e| format!("cartella corrente: {e}"))?,
    };
    if !cwd.exists() {
        return Err(format!(
            "La cartella workspace non esiste: {}",
            cwd.display()
        ));
    }
    let workspace =
        fs::canonicalize(&cwd).map_err(|e| format!("workspace {}: {e}", cwd.display()))?;
    if !workspace.is_dir() {
        return Err(format!(
            "Il workspace non è una cartella: {}",
            workspace.display()
        ));
    }
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("runtime tokio: {e}"))?;
    rt.block_on(async_main(opts, store, workspace))
}

async fn async_main(opts: CliOptions, store: Store, workspace: PathBuf) -> Result<(), String> {
    let api = Api::from_config(&store.config);
    if let Some(question) = opts.shell_ask.clone() {
        let mut context = String::new();
        if !std::io::stdin().is_terminal() {
            std::io::stdin()
                .read_to_string(&mut context)
                .map_err(|e| format!("lettura contesto shell: {e}"))?;
        }
        let prompt = crate::shell::build_ask_prompt(&question, &context);
        let mut shell_store = store.clone();
        shell_store.config.agent = false;
        let mut shell_opts = opts.clone();
        shell_opts.agent = Some(false);
        return run_prompt_once(&shell_opts, &shell_store, &workspace, &api, &prompt).await;
    }
    if opts.doctor {
        let chats = store.chats.iter().filter(|c| !c.temp).count();
        let report = doctor_report(
            &api,
            &store.config,
            &store.data_dir,
            &store.config_dir,
            &store.output_dir(),
            &store.backups_dir(),
            &workspace,
            store.memory.len(),
            chats,
        )
        .await;
        println!("{report}");
        return Ok(());
    }
    if let Some(p) = opts.image.clone() {
        return run_media_once(&opts, &store, &workspace, &api, MediaKind::Image, &p).await;
    }
    if let Some(p) = opts.video.clone() {
        return run_media_once(&opts, &store, &workspace, &api, MediaKind::Video, &p).await;
    }
    if let Some(p) = opts.music.clone() {
        return run_media_once(&opts, &store, &workspace, &api, MediaKind::Music, &p).await;
    }
    if let Some(p) = opts.tts.clone() {
        return run_media_once(&opts, &store, &workspace, &api, MediaKind::Tts, &p).await;
    }
    if let Some(q) = opts.search.clone() {
        return run_search_once(&opts, &api, &q).await;
    }
    if let Some(p) = opts.prompt.clone() {
        let prompt = if p.trim() == "-" {
            let mut s = String::new();
            std::io::stdin()
                .read_to_string(&mut s)
                .map_err(|e| format!("lettura stdin: {e}"))?;
            s
        } else {
            p
        };
        if prompt.trim().is_empty() {
            return Err("prompt vuoto".into());
        }
        return run_prompt_once(&opts, &store, &workspace, &api, prompt.trim()).await;
    }
    let stdin_tty = std::io::stdin().is_terminal();
    let stdout_tty = std::io::stdout().is_terminal();
    if !stdin_tty {
        let mut s = String::new();
        let _ = std::io::stdin().read_to_string(&mut s);
        if !s.trim().is_empty() {
            return run_prompt_once(&opts, &store, &workspace, &api, s.trim()).await;
        }
        return Err("Nessun prompt fornito (stdin vuoto). Usa --help per le opzioni.".into());
    }
    if opts.plain || !stdout_tty {
        return crate::plain::run_plain_repl(&opts, store, workspace).await;
    }
    crate::tui::run_tui(opts, store, workspace).await
}

pub fn color_stdout() -> bool {
    std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none()
}

pub fn color_stderr() -> bool {
    std::io::stderr().is_terminal() && std::env::var_os("NO_COLOR").is_none()
}

fn plain_approver(session_auto: Arc<AtomicBool>) -> Arc<dyn Approver> {
    if std::io::stdin().is_terminal() {
        Arc::new(StdinApprover {
            interactive: true,
            auto_all: session_auto,
        })
    } else {
        Arc::new(RejectApprover)
    }
}

async fn run_prompt_once(
    opts: &CliOptions,
    store: &Store,
    workspace: &Path,
    api: &Api,
    prompt: &str,
) -> Result<(), String> {
    let session_auto = Arc::new(AtomicBool::new(opts.yes));
    let ctx = TurnCtx {
        api: api.clone(),
        workspace: workspace.to_path_buf(),
        backups_dir: store.backups_dir(),
        output_dir: store.output_dir(),
        approvals: store.config.approvals,
        session_auto: session_auto.clone(),
        cancel: Arc::new(AtomicBool::new(false)),
        cancel_notify: Arc::new(Notify::new()),
        approver: plain_approver(session_auto),
        sink: EventSink::plain(color_stderr()),
    };
    let lang = jyaq::resolve_lang(&store.config.response_lang, prompt).to_string();
    let input = ChatTurnInput {
        prompt: prompt.to_string(),
        history: Vec::new(),
        images: Vec::new(),
        attachment_text: String::new(),
        config: store.config.clone(),
        memory: store.memory.clone(),
        agent: store.config.agent,
        lang,
        mode: MediaMode::Text,
        mode_note: None,
        search_results: None,
        speak_reply: false,
    };
    // Sia l'approvatore sia Executor condividono lo stesso flag "sì a tutto".
    let out = agent::run_agent_turn(ctx, input).await;
    print_turn_artifacts(&out);
    if let Some(err) = &out.error {
        return Err(err.clone());
    }
    Ok(())
}

pub fn print_turn_artifacts(out: &TurnOutput) {
    for m in &out.media {
        println!("{} {} → {}", agent::media_icon(&m.kind), m.label, m.path);
    }
    for f in &out.files {
        println!("📄 {} → {}", f.name, f.path);
    }
    for n in &out.notes {
        if n.starts_with("⚠") {
            eprintln!("{n}");
        }
    }
}

async fn run_search_once(opts: &CliOptions, api: &Api, query: &str) -> Result<(), String> {
    if query.trim().is_empty() {
        return Err("--search richiede un testo da cercare".into());
    }
    let results = api.web_search(query.trim()).await?;
    if opts.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&results).map_err(|e| e.to_string())?
        );
    } else if results.is_empty() {
        println!("Nessun risultato per \"{}\".", query.trim());
    } else {
        for (i, r) in results.iter().enumerate() {
            println!("{}. {}\n   {}\n   {}\n", i + 1, r.title, r.url, r.snippet);
        }
    }
    Ok(())
}

async fn run_media_once(
    opts: &CliOptions,
    store: &Store,
    workspace: &Path,
    api: &Api,
    kind: MediaKind,
    prompt: &str,
) -> Result<(), String> {
    let ctx = TurnCtx {
        api: api.clone(),
        workspace: workspace.to_path_buf(),
        backups_dir: store.backups_dir(),
        output_dir: store.output_dir(),
        approvals: store.config.approvals,
        session_auto: Arc::new(AtomicBool::new(true)),
        cancel: Arc::new(AtomicBool::new(false)),
        cancel_notify: Arc::new(Notify::new()),
        approver: Arc::new(AutoApprover),
        sink: EventSink::plain(color_stderr()),
    };
    let out = agent::run_media_task(
        ctx,
        kind,
        prompt.to_string(),
        store.config.response_lang.clone(),
    )
    .await;
    if let Some(err) = out.error {
        if opts.json {
            println!("{}", json!({ "ok": false, "error": err }));
        }
        return Err(err);
    }
    if opts.json {
        println!(
            "{}",
            serde_json::to_string_pretty(
                &json!({ "ok": true, "media": out.media, "notes": out.notes })
            )
            .map_err(|e| e.to_string())?
        );
    } else {
        for m in &out.media {
            println!("{}", m.path);
        }
    }
    Ok(())
}

pub async fn doctor_report(
    api: &Api,
    config: &Config,
    data_dir: &Path,
    config_dir: &Path,
    output_dir: &Path,
    backups_dir: &Path,
    workspace: &Path,
    memory_count: usize,
    chats_count: usize,
) -> String {
    let (ok, detail, backend, ms) = crate::net::probe_chat(api).await;
    let files_count = fs::read_dir(output_dir).map(|rd| rd.count()).unwrap_or(0);
    let ffmpeg = crate::media::which("ffmpeg")
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "non trovato".into());
    let git = crate::media::which("git")
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "non trovato".into());
    let key_note = api.key_status();
    let mut s = String::new();
    s.push_str("### 🩺 Diagnostica Skola Qyal\n");
    s.push_str(&format!("- Versione: **{}**\n", crate::VERSION));
    s.push_str(&format!("- Workspace: `{}`\n", workspace.display()));
    s.push_str(&format!("- Cartella dati: `{}`\n", data_dir.display()));
    s.push_str(&format!(
        "- Configurazione: `{}`\n",
        config_dir.join("config.json").display()
    ));
    s.push_str(&format!("- Output: `{}`\n", output_dir.display()));
    s.push_str(&format!("- Backup: `{}`\n", backups_dir.display()));
    s.push_str(&format!("- Backend: {}\n", api.engine_label()));
    s.push_str(&format!("- Chiave Pollinations: {key_note}\n"));
    s.push_str(&format!(
        "- Chiavi Gemini: {}\n",
        if api.gemini_keys.is_empty() {
            "nessuna".to_string()
        } else {
            format!("{} configurata/e", api.gemini_keys.len())
        }
    ));
    s.push_str(&format!(
        "- Endpoint personalizzato: {}\n",
        api.endpoint.as_deref().unwrap_or("nessuno")
    ));
    s.push_str(&format!(
        "- Modello: {}\n",
        config.model.as_deref().unwrap_or("auto (scelto da Jyaq)")
    ));
    s.push_str(&format!("- Thinking: {}\n", config.thinking));
    s.push_str(&format!("- Lingua: {}\n", config.response_lang));
    s.push_str(&format!("- Tema: {}\n", config.theme));
    s.push_str(&format!(
        "- Kimih: {}\n",
        if config.mascot { "attivo" } else { "nascosto" }
    ));
    s.push_str(&format!(
        "- Agente/tool: {}\n",
        if config.agent {
            "attivo"
        } else {
            "disattivato"
        }
    ));
    s.push_str(&format!(
        "- Approvazioni: {} — {}\n",
        config.approvals.label(),
        config.approvals.description()
    ));
    s.push_str(&format!(
        "- Web search: {}\n",
        if config.web_search_enabled {
            "attivo"
        } else {
            "disattivato"
        }
    ));
    s.push_str(&format!(
        "- Memoria: {memory_count} voci · Chat salvate: {chats_count}\n"
    ));
    s.push_str(&format!("- File in output: {files_count}\n"));
    s.push_str(&format!("- ffmpeg: `{ffmpeg}`\n"));
    s.push_str(&format!("- git: `{git}`\n"));
    s.push_str("\n### Test backend\n");
    if ok {
        s.push_str(&format!(
            "- ✅ Chat: {detail} · backend `{backend}` · {ms} ms\n"
        ));
    } else {
        s.push_str(&format!(
            "- ❌ Chat non raggiungibile: {detail} ({ms} ms)\n"
        ));
    }
    s
}

pub fn help_commands_text() -> String {
    let mut s = String::from("### Comandi Skola Qyal\n");
    for (name, desc) in COMMANDS {
        s.push_str(&format!("- **{name}** — {desc}\n"));
    }
    s.push_str("\nScorciatoie: **Invio** invia · **Tab** completa · **Esc** annulla · **PgUp/PgDn** o rotellina scorrono · **Ctrl+C** interrompe o esce.\n");
    s.push_str("**Tab**: **Ctrl+T** nuova · **Ctrl+X** chiude · **Alt+←/→**, **Alt+1…5**, **Ctrl+←/→**, **Ctrl+PgUp/PgDn** o **Ctrl+N/P** cambia · **Ctrl+G** attiva/disattiva tiling (fino a 5 tab, layout doppio con 2).\n");
    s.push_str("**Mouse**: clic su tab, pannelli, pulsanti **+ / ▦ Tiling / ×**, voci di autocompletamento, cursore input e **Sì / No / Sempre**; rotellina scorre il pannello sotto il puntatore.");
    s
}

pub fn config_summary(config: &Config, store: &Store, workspace: &Path, api: &Api) -> String {
    let mut s = String::from("### Configurazione Skola Qyal\n");
    s.push_str(&format!("- Versione: **{}**\n", crate::VERSION));
    s.push_str(&format!("- Workspace: `{}`\n", workspace.display()));
    s.push_str(&format!(
        "- Cartella dati: `{}`\n",
        store.data_dir.display()
    ));
    s.push_str(&format!(
        "- File config: `{}`\n",
        store.config_path().display()
    ));
    s.push_str(&format!("- Output: `{}`\n", store.output_dir().display()));
    s.push_str(&format!("- Backend: {}\n", api.engine_label()));
    s.push_str(&format!("- Chiave Pollinations: {}\n", api.key_status()));
    s.push_str(&format!(
        "- Chiavi Gemini: {}\n",
        if api.gemini_keys.is_empty() {
            "nessuna".to_string()
        } else {
            format!("{} configurata/e", api.gemini_keys.len())
        }
    ));
    s.push_str(&format!(
        "- Endpoint: {}\n",
        config.endpoint.as_deref().unwrap_or("nessuno (cloud Jyaq)")
    ));
    s.push_str(&format!(
        "- Modello: {}\n",
        config.model.as_deref().unwrap_or("auto (Jyaq)")
    ));
    s.push_str(&format!("- Thinking: {}\n", config.thinking));
    s.push_str(&format!("- Lingua: {}\n", config.response_lang));
    s.push_str(&format!("- Tema: {}\n", config.theme));
    s.push_str(&format!(
        "- Kimih: {}\n",
        if config.mascot { "attivo" } else { "nascosto" }
    ));
    s.push_str(&format!(
        "- Agente/tool: {}\n",
        if config.agent {
            "attivo"
        } else {
            "disattivato"
        }
    ));
    s.push_str(&format!(
        "- Approvazioni: **{}** — {}\n",
        config.approvals.label(),
        config.approvals.description()
    ));
    s.push_str(&format!(
        "- Web search: {}\n",
        if config.web_search_enabled {
            "attivo"
        } else {
            "disattivato"
        }
    ));
    s.push_str(&format!(
        "- Istruzioni personalizzate: {}\n",
        if config.custom_instructions.trim().is_empty() {
            "nessuna".to_string()
        } else {
            crate::net::truncate(config.custom_instructions.trim(), 120)
        }
    ));
    s.push_str(&format!(
        "- Memoria: {} voci · Chat salvate: {}\n",
        store.memory.len(),
        store.chats.iter().filter(|c| !c.temp).count()
    ));
    s
}

pub fn models_text(filter: &str, active: Option<&str>, mode: MediaMode) -> String {
    let f = filter.trim().to_lowercase();
    let mut s = if mode.is_model_restricted() {
        format!(
            "### Modelli Jyaq — modalità **{}** (solo modelli ammessi)\n",
            mode.label()
        )
    } else {
        String::from("### Modelli Jyaq (testo)\n")
    };
    let mut count = 0usize;
    for c in jyaq::candidates_for_mode(mode) {
        if !f.is_empty()
            && !c.id.to_lowercase().contains(&f)
            && !c.label.to_lowercase().contains(&f)
            && !c.provider.to_lowercase().contains(&f)
        {
            continue;
        }
        let mark = if active == Some(c.id) { "● " } else { "◦ " };
        s.push_str(&format!(
            "- {mark}**{}** — `{}` ({})\n",
            c.label, c.id, c.provider
        ));
        count += 1;
    }
    if count == 0 {
        s.push_str("- Nessun modello corrisponde al filtro.\n");
    }
    s.push_str("\nUsa `/model <id>` per forzare un modello oppure `/model auto` per lasciare scegliere Jyaq.");
    if mode.is_model_restricted() {
        s.push_str(&format!(
            "\nIn modalità **{}** sono disponibili solo i modelli ammessi; `/mode testo` ripristina tutti i modelli.",
            mode.label()
        ));
    }
    s
}

pub fn decode_escapes(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('r') => out.push('\r'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

pub fn list_output_text(store: &Store, media_only: bool) -> String {
    let dir = store.output_dir();
    let media_exts = [
        "png", "jpg", "jpeg", "webp", "gif", "mp3", "wav", "ogg", "mp4", "html",
    ];
    let mut entries: Vec<(u64, String, u64)> = Vec::new();
    if let Ok(rd) = fs::read_dir(&dir) {
        for e in rd.filter_map(Result::ok) {
            let path = e.path();
            let meta = match e.metadata() {
                Ok(m) if m.is_file() => m,
                _ => continue,
            };
            let name = e.file_name().to_string_lossy().to_string();
            let ext = path
                .extension()
                .and_then(|x| x.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if media_only && !media_exts.contains(&ext.as_str()) {
                continue;
            }
            let modified = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);
            entries.push((modified, name, meta.len()));
        }
    }
    entries.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    let title = if media_only {
        "Media generati"
    } else {
        "File generati"
    };
    if entries.is_empty() {
        return format!("Nessun file in `{}`.", dir.display());
    }
    let mut s = format!("### {title} (`{}`)\n", dir.display());
    for (_, name, size) in entries.into_iter().take(40) {
        s.push_str(&format!(
            "- `{name}` — {}\n",
            crate::tools::human_size(size)
        ));
    }
    s.trim_end().to_string()
}

pub fn transcript_text(chat: &Chat) -> String {
    let mut s = String::new();
    s.push_str(&format!("Skola Qyal — {}\n", chat.title));
    s.push_str(&format!(
        "Esportata il {}\n",
        chrono::Local::now().format("%Y-%m-%d %H:%M")
    ));
    s.push_str("============================================================\n\n");
    for m in &chat.messages {
        let who = match m.role.as_str() {
            "user" => "Tu".to_string(),
            "assistant" => match (&m.model, &m.thinking) {
                (Some(model), Some(th)) => format!("Jyaq · {model} · thinking {th}"),
                (Some(model), None) => format!("Jyaq · {model}"),
                _ => "Jyaq".to_string(),
            },
            _ => "Skola Qyal".to_string(),
        };
        s.push_str(&format!("[{who}]\n"));
        for n in &m.notes {
            s.push_str(&format!("  {n}\n"));
        }
        if !m.content.is_empty() {
            s.push_str(&m.content);
            s.push('\n');
        }
        for a in &m.attachments {
            s.push_str(&format!("  📎 Allegato: {} ({})\n", a.name, a.kind));
        }
        for med in &m.media {
            s.push_str(&format!(
                "  {} {} → {}\n",
                agent::media_icon(&med.kind),
                med.label,
                med.path
            ));
        }
        for f in &m.files {
            s.push_str(&format!("  📄 {} → {}\n", f.name, f.path));
        }
        s.push('\n');
    }
    s
}

pub fn system_message(content: impl Into<String>) -> Message {
    let mut m = Message::assistant(content);
    m.role = "system".into();
    m
}

pub fn history_for_llm(chat: &Chat) -> Vec<LlmMessage> {
    let mut msgs: Vec<LlmMessage> = chat
        .messages
        .iter()
        .filter(|m| (m.role == "user" || m.role == "assistant") && !m.content.trim().is_empty())
        .map(|m| LlmMessage::text(&m.role, m.content.clone()))
        .collect();
    if msgs.len() > 30 {
        msgs = msgs.split_off(msgs.len() - 30);
    }
    msgs
}

/// Carica un allegato (immagine come data URL, testo iniettato nel prompt).
pub fn read_attachment(arg: &str, workspace: &Path) -> Result<PendingAttachment, String> {
    let raw = arg.trim().trim_matches('"').trim_matches('\'');
    if raw.is_empty() {
        return Err("Specifica un file da allegare: /attach <percorso>".into());
    }
    let expanded = store::expand_tilde(raw);
    let p = PathBuf::from(&expanded);
    let path = if p.is_absolute() {
        p
    } else {
        workspace.join(p)
    };
    let meta = fs::metadata(&path).map_err(|e| format!("File non trovato: {raw} ({e})"))?;
    if meta.is_dir() {
        return Err(format!("{raw} è una cartella: allega un singolo file."));
    }
    let name = path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| raw.to_string());
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let is_image = matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif");
    if is_image {
        if meta.len() > 8 * 1024 * 1024 {
            return Err(format!(
                "Immagine troppo grande ({}): massimo 8 MB.",
                crate::tools::human_size(meta.len())
            ));
        }
        let bytes = fs::read(&path).map_err(|e| format!("Lettura fallita: {e}"))?;
        let mime = match ext.as_str() {
            "png" => "image/png",
            "webp" => "image/webp",
            "gif" => "image/gif",
            _ => "image/jpeg",
        };
        let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
        return Ok(PendingAttachment {
            meta: AttachmentMeta {
                name,
                kind: "image".into(),
                path: path.display().to_string(),
            },
            data_url: Some(format!("data:{mime};base64,{b64}")),
            injected_text: None,
        });
    }
    if matches!(
        ext.as_str(),
        "pdf" | "docx" | "zip" | "gz" | "tar" | "mp3" | "wav" | "mp4" | "exe" | "bin"
    ) {
        return Err(format!(
            "Formato .{ext} non supportato come allegato: usa file di testo o immagini."
        ));
    }
    if meta.len() > 1_500_000 {
        return Err(format!(
            "File troppo grande ({}): massimo 1,5 MB per il testo.",
            crate::tools::human_size(meta.len())
        ));
    }
    let bytes = fs::read(&path).map_err(|e| format!("Lettura fallita: {e}"))?;
    let text = String::from_utf8_lossy(&bytes);
    let total_chars = text.chars().count();
    let truncated = crate::net::truncate(text.trim(), 12_000);
    let note = if total_chars > 12_000 {
        format!("File allegato: {name} (troncato a 12000 caratteri su {total_chars})\n--- inizio ---\n{truncated}\n--- fine ---")
    } else {
        format!("File allegato: {name}\n--- inizio ---\n{truncated}\n--- fine ---")
    };
    Ok(PendingAttachment {
        meta: AttachmentMeta {
            name,
            kind: "text".into(),
            path: path.display().to_string(),
        },
        data_url: None,
        injected_text: Some(note),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_flags_and_prompt() {
        let o = parse_args(vec![
            "--no-mascot".into(),
            "--agent".into(),
            "-y".into(),
            "--model=openai/gpt-5.4-nano".into(),
            "-p".into(),
            "-".into(),
        ])
        .unwrap();
        assert!(o.no_mascot);
        assert_eq!(o.agent, Some(true));
        assert!(o.yes);
        assert_eq!(o.model.as_deref(), Some("openai/gpt-5.4-nano"));
        assert_eq!(o.prompt.as_deref(), Some("-"));
    }

    #[test]
    fn positional_join_and_doctor() {
        let o = parse_args(vec!["ciao".into(), "mondo".into()]).unwrap();
        assert_eq!(o.prompt.as_deref(), Some("ciao mondo"));
        let d = parse_args(vec!["doctor".into()]).unwrap();
        assert!(d.doctor);
        assert!(d.prompt.is_none());
    }

    #[test]
    fn unknown_flag_errors() {
        assert!(parse_args(vec!["--boh".into()]).is_err());
        assert!(parse_args(vec!["--model".into()]).is_err());
    }

    #[test]
    fn decodes_escapes() {
        assert_eq!(decode_escapes("a\\nb\\t\\\\c"), "a\nb\t\\c");
    }

    #[test]
    fn shell_init_and_ask_subcommands() {
        let si = parse_args(vec!["shell-init".into(), "fish".into()]).unwrap();
        assert_eq!(si.shell_init.as_deref(), Some("fish"));
        let sa = parse_args(vec!["shell-ask".into(), "--".into(), "-domanda".into()]).unwrap();
        assert_eq!(sa.shell_ask.as_deref(), Some("-domanda"));
        let sa2 = parse_args(vec!["shell-ask".into(), "ciao".into(), "mondo".into()]).unwrap();
        assert_eq!(sa2.shell_ask.as_deref(), Some("ciao mondo"));
        assert!(parse_args(vec!["shell-init".into()]).is_err());
        assert!(parse_args(vec!["shell-ask".into(), "--".into()]).is_err());
    }

    #[test]
    fn help_mentions_commands() {
        let h = help_commands_text();
        assert!(h.contains("/model"));
        assert!(h.contains("/code"));
        let ht = help_text();
        assert!(ht.contains("--workspace"));
        assert!(ht.contains("shell-init bash"));
    }
}
