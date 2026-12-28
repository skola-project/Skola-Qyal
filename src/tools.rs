//! Tool dell'agente: lettura/scrittura file nel workspace, ricerca, comandi, git, rete.
//! I tool vengono richiesti dal modello con blocchi ```tool {"tool":"...","args":{...}} ```.

use crate::net::Api;
use crate::store::Approvals;
use regex::{Regex, RegexBuilder};
use serde_json::{json, Value};
use std::ffi::OsStr;
use std::fs;
use std::future::Future;
use std::path::{Component, Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

const MAX_OUTPUT_CHARS: usize = 12_000;
const MAX_SEARCH_MATCHES: usize = 80;
const MAX_SEARCH_FILE_BYTES: u64 = 600_000;
const MAX_FIND_RESULTS: usize = 100;
const SKIP_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    "target",
    "dist",
    "build",
    ".next",
    ".nuxt",
    "vendor",
    "__pycache__",
    ".venv",
    "venv",
    ".idea",
    ".vscode",
    "coverage",
    ".cache",
    ".turbo",
    ".gradle",
    "out",
];

#[derive(Clone, Debug)]
pub struct ToolCall {
    pub tool: String,
    pub args: Value,
}

impl ToolCall {
    pub fn new(tool: impl Into<String>, args: Value) -> Self {
        Self {
            tool: tool.into(),
            args,
        }
    }

    /// Breve descrizione del bersaglio del tool, per l'interfaccia.
    pub fn target(&self) -> String {
        let t = match self.tool.as_str() {
            "read_file" | "write_file" | "edit_file" | "list_dir" | "find_files" => {
                get_any(&self.args, &["path", "file", "filename", "dir"])
                    .unwrap_or_else(|| ".".into())
            }
            "search_code" => {
                let pat = get_any(&self.args, &["pattern", "regex", "query"]).unwrap_or_default();
                let path = get_any(&self.args, &["path"]).unwrap_or_else(|| ".".into());
                format!("\"{}\" in {}", crate::net::truncate(&pat, 40), path)
            }
            "run_command" => get_any(&self.args, &["command", "cmd"]).unwrap_or_default(),
            "git" => git_args(&self.args).join(" "),
            "fetch_url" => get_any(&self.args, &["url", "link"]).unwrap_or_default(),
            "web_search" => get_any(&self.args, &["query", "q", "search"]).unwrap_or_default(),
            _ => String::new(),
        };
        crate::net::truncate(t.trim(), 90)
    }

    pub fn is_read_only(&self) -> bool {
        match self.tool.as_str() {
            "read_file" | "list_dir" | "search_code" | "find_files" | "fetch_url"
            | "web_search" => true,
            "git" => git_is_read_only(&git_args(&self.args)),
            _ => false,
        }
    }
}

#[derive(Clone, Debug)]
pub struct ApprovalRequest {
    pub tool: String,
    pub title: String,
    pub detail: String,
    pub warning: Option<String>,
}

pub type ApprovalResponder = oneshot::Sender<ApprovalDecision>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApprovalDecision {
    Yes,
    No,
    Always,
}

pub trait Approver: Send + Sync {
    fn ask<'a>(&'a self, req: ApprovalRequest) -> BoxFuture<'a, ApprovalDecision>;
}

/// Approva sempre tutto (--yes, /approvals auto).
pub struct AutoApprover;

impl Approver for AutoApprover {
    fn ask<'a>(&'a self, _req: ApprovalRequest) -> BoxFuture<'a, ApprovalDecision> {
        Box::pin(async { ApprovalDecision::Yes })
    }
}

/// Nega sempre (modalità non interattiva o sola lettura).
pub struct RejectApprover;

impl Approver for RejectApprover {
    fn ask<'a>(&'a self, _req: ApprovalRequest) -> BoxFuture<'a, ApprovalDecision> {
        Box::pin(async { ApprovalDecision::No })
    }
}

/// Inoltra la richiesta all'interfaccia TUI tramite canale, etichettata con la tab
/// che l'ha generata, e attende la risposta.
pub struct ChannelApprover {
    pub tab: usize,
    pub tx: mpsc::UnboundedSender<(usize, ApprovalRequest, ApprovalResponder)>,
}

impl Approver for ChannelApprover {
    fn ask<'a>(&'a self, req: ApprovalRequest) -> BoxFuture<'a, ApprovalDecision> {
        Box::pin(async move {
            let (tx, rx) = oneshot::channel();
            if self.tx.send((self.tab, req, tx)).is_err() {
                return ApprovalDecision::No;
            }
            rx.await.unwrap_or(ApprovalDecision::No)
        })
    }
}

/// Chiede conferma su stdin/stdout nella modalità a riga di comando.
pub struct StdinApprover {
    pub interactive: bool,
    pub auto_all: Arc<AtomicBool>,
}

impl Approver for StdinApprover {
    fn ask<'a>(&'a self, req: ApprovalRequest) -> BoxFuture<'a, ApprovalDecision> {
        Box::pin(async move {
            if !self.interactive {
                return ApprovalDecision::No;
            }
            let auto_all = self.auto_all.clone();
            let result = tokio::task::spawn_blocking(move || prompt_stdin(&req, &auto_all)).await;
            result.unwrap_or(ApprovalDecision::No)
        })
    }
}

fn prompt_stdin(req: &ApprovalRequest, auto_all: &AtomicBool) -> ApprovalDecision {
    use std::io::{BufRead, Write};
    let mut err = std::io::stderr();
    let _ = writeln!(err, "\n┌─ {} ─", req.title);
    if let Some(w) = &req.warning {
        let _ = writeln!(err, "│ ⚠ {w}");
    }
    for line in req.detail.lines().take(60) {
        let _ = writeln!(err, "│ {line}");
    }
    if req.detail.lines().count() > 60 {
        let _ = writeln!(err, "│ … (anteprima troncata)");
    }
    let _ = write!(err, "└─ Approvare? [s]ì / [n]o / [a] sempre: ");
    let _ = err.flush();
    let stdin = std::io::stdin();
    let mut line = String::new();
    let mut handle = stdin.lock();
    match handle.read_line(&mut line) {
        Ok(0) | Err(_) => ApprovalDecision::No,
        Ok(_) => match line.trim().to_lowercase().as_str() {
            "s" | "si" | "sì" | "y" | "yes" => ApprovalDecision::Yes,
            "a" | "always" | "sempre" | "tutti" => {
                auto_all.store(true, Ordering::SeqCst);
                ApprovalDecision::Always
            }
            _ => ApprovalDecision::No,
        },
    }
}

#[derive(Clone)]
pub struct Executor {
    pub workspace: PathBuf,
    pub backups_dir: PathBuf,
    pub approvals: Approvals,
    pub auto_all: Arc<AtomicBool>,
    pub approver: Arc<dyn Approver>,
    pub api: Api,
}

impl Executor {
    pub fn new(
        workspace: &Path,
        backups_dir: PathBuf,
        approvals: Approvals,
        auto_all: Arc<AtomicBool>,
        approver: Arc<dyn Approver>,
        api: Api,
    ) -> Self {
        let workspace = fs::canonicalize(workspace).unwrap_or_else(|_| workspace.to_path_buf());
        Self {
            workspace,
            backups_dir,
            approvals,
            auto_all,
            approver,
            api,
        }
    }

    async fn approve(&self, req: &ApprovalRequest) -> Result<(), String> {
        if self.approvals == Approvals::ReadOnly {
            return Err(
                "Operazione bloccata: modalità sola lettura (/approvals ask per riattivare le modifiche)."
                    .to_string(),
            );
        }
        if self.auto_all.load(Ordering::SeqCst) || self.approvals == Approvals::Auto {
            return Ok(());
        }
        match self.approver.ask(req.clone()).await {
            ApprovalDecision::Yes | ApprovalDecision::Always => Ok(()),
            ApprovalDecision::No => {
                Err("Operazione annullata: l'utente non ha approvato.".to_string())
            }
        }
    }

    fn rel(&self, path: &Path) -> String {
        let rel = path.strip_prefix(&self.workspace).unwrap_or(path);
        let s = rel.to_string_lossy().replace('\\', "/");
        if s.is_empty() {
            ".".into()
        } else {
            s
        }
    }

    fn resolve(&self, raw: &str) -> Result<PathBuf, String> {
        resolve_in_workspace(&self.workspace, raw)
    }

    fn backup(&self, path: &Path) -> Option<PathBuf> {
        if !path.is_file() {
            return None;
        }
        let name = path.file_name()?.to_string_lossy();
        let bak = path.with_file_name(format!("{name}.bak"));
        fs::copy(path, &bak).ok().map(|_| bak)
    }
}

pub fn resolve_in_workspace(root: &Path, raw: &str) -> Result<PathBuf, String> {
    let raw = raw.trim();
    let raw = if raw.is_empty() { "." } else { raw };
    let p = Path::new(raw);
    let joined = if p.is_absolute() {
        p.to_path_buf()
    } else {
        root.join(p)
    };
    let norm = lexical_normalize(&joined);
    if !norm.starts_with(root) {
        return Err(format!(
            "Percorso fuori dal workspace: {raw}. Puoi operare solo dentro {}.",
            root.display()
        ));
    }
    // Protezione da symlink: canonicalizza l'antenato esistente più vicino.
    let mut existing = norm.as_path();
    let mut suffix: Vec<&OsStr> = Vec::new();
    loop {
        if existing.exists() {
            let canon =
                fs::canonicalize(existing).map_err(|e| format!("percorso non valido: {e}"))?;
            if !canon.starts_with(root) {
                return Err(format!("Percorso fuori dal workspace (symlink): {raw}"));
            }
            let mut out = canon;
            for part in suffix.iter().rev() {
                out.push(part);
            }
            return Ok(out);
        }
        match existing.parent() {
            Some(parent) => {
                if let Some(name) = existing.file_name() {
                    suffix.push(name);
                }
                if parent == existing {
                    break;
                }
                existing = parent;
            }
            None => break,
        }
    }
    Ok(norm)
}

fn lexical_normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

// ----------------------------------------------------------------------
// Parsing dei blocchi tool
// ----------------------------------------------------------------------
fn tool_call_from_json(val: &Value) -> Option<ToolCall> {
    let obj = val.as_object()?;
    let tool = obj
        .get("tool")
        .or_else(|| obj.get("name"))?
        .as_str()?
        .trim()
        .to_string();
    if tool.is_empty() {
        return None;
    }
    let args_val = obj
        .get("args")
        .or_else(|| obj.get("arguments"))
        .or_else(|| obj.get("parameters"));
    let args = match args_val {
        Some(Value::String(s)) => {
            serde_json::from_str::<Value>(s.trim()).unwrap_or_else(|_| json!({ "value": s }))
        }
        Some(v) if v.is_object() => v.clone(),
        Some(v) if !v.is_null() => json!({ "value": v }),
        _ => {
            let mut rest = serde_json::Map::new();
            for (k, v) in obj {
                if k != "tool" && k != "name" && k != "args" && k != "arguments" {
                    rest.insert(k.clone(), v.clone());
                }
            }
            Value::Object(rest)
        }
    };
    let args = if args.is_object() {
        args
    } else {
        json!({ "value": args })
    };
    Some(ToolCall::new(tool, args))
}

fn is_fence_start(line: &str) -> Option<(String, String)> {
    let trimmed = line.trim_start();
    if !trimmed.starts_with("```") {
        return None;
    }
    let after = trimmed.trim_start_matches('`');
    // Una riga di chiusura pura (solo backtick) è gestita dal chiamante.
    let info = after.trim().to_ascii_lowercase();
    let lang = info.split_whitespace().next().unwrap_or("").to_string();
    Some((lang, info))
}

/// Estrae i blocchi tool dal testo del modello e restituisce (testo pulito, chiamate).
/// Rimuove anche eventuali tag `<tool_call>...</tool_call>`.
pub fn split_tool_blocks(text: &str) -> (String, Vec<ToolCall>) {
    // Converti i tag <tool_call> in fence ```tool e nascondi un eventuale tag aperto a fine stream.
    let converted = convert_tool_tags(text);
    let mut clean = String::new();
    let mut calls: Vec<ToolCall> = Vec::new();
    let lines: Vec<&str> = converted.split_inclusive('\n').collect();
    let mut i = 0usize;
    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim();
        if let Some((lang, info)) = is_fence_start(line) {
            // Riga di chiusura o apertura?
            if trimmed.chars().all(|c| c == '`') || info.is_empty() {
                // fence senza linguaggio: potrebbe essere codice generico o un tool JSON
            }
            let lang = lang.as_str();
            let toolish = matches!(lang, "tool" | "tool_call" | "toolcall" | "json" | "");
            let mut j = i + 1;
            let mut body = String::new();
            let mut closed = false;
            while j < lines.len() {
                let l = lines[j];
                if l.trim_start().starts_with("```")
                    && l.trim().trim_start_matches('`').trim().is_empty()
                {
                    closed = true;
                    break;
                }
                body.push_str(l);
                j += 1;
            }
            if closed && toolish {
                let parsed = serde_json::from_str::<Value>(body.trim())
                    .ok()
                    .and_then(|v| tool_call_from_json(&v));
                if let Some(call) = parsed {
                    calls.push(call);
                    i = j + 1;
                    continue;
                }
                // Un blocco tool malformato viene comunque nascosto all'utente.
                if lang == "tool" || lang == "tool_call" || lang == "toolcall" {
                    i = j + 1;
                    continue;
                }
                for k in i..=j {
                    clean.push_str(lines[k]);
                }
                i = j + 1;
                continue;
            }
            if !closed {
                // Blocco non chiuso (streaming in corso): nascondilo se sembra un tool.
                let bt = body.trim_start();
                let looks_tool = lang == "tool"
                    || lang == "tool_call"
                    || ((lang == "json" || lang == "")
                        && bt.starts_with('{')
                        && bt.contains("\"tool\""));
                if !looks_tool && lang != "tool_call" && lang != "toolcall" {
                    for k in i..lines.len() {
                        clean.push_str(lines[k]);
                    }
                }
                break;
            }
            // Blocco non-tool (es. codice): mantienilo com'è.
            for k in i..=j {
                clean.push_str(lines[k]);
            }
            i = j + 1;
            continue;
        }
        clean.push_str(line);
        i += 1;
    }
    (clean, calls)
}

fn convert_tool_tags(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(pos) = rest.find("<tool_call>") {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + "<tool_call>".len()..];
        if let Some(end) = after.find("</tool_call>") {
            let body = after[..end].trim();
            out.push_str("\n```tool\n");
            out.push_str(body);
            out.push_str("\n```\n");
            rest = &after[end + "</tool_call>".len()..];
        } else {
            // Tag non chiuso: nascondi il resto.
            return out;
        }
    }
    out.push_str(rest);
    out
}

/// Rimuove i blocchi tool (utile per l'anteprima durante lo streaming).
pub fn strip_tool_blocks(text: &str) -> String {
    split_tool_blocks(text).0
}

// ----------------------------------------------------------------------
// Esecuzione
// ----------------------------------------------------------------------
#[derive(Clone, Debug)]
pub struct ToolOutcome {
    pub ok: bool,
    pub output: String,
    pub summary: String,
}

impl ToolOutcome {
    fn ok(output: impl Into<String>, summary: impl Into<String>) -> Self {
        Self {
            ok: true,
            output: output.into(),
            summary: summary.into(),
        }
    }
    fn err(message: impl Into<String>, summary: impl Into<String>) -> Self {
        Self {
            ok: false,
            output: message.into(),
            summary: summary.into(),
        }
    }
}

pub fn tool_names() -> Vec<(&'static str, &'static str, bool)> {
    vec![
        ("read_file", "Legge un file con numeri di riga", true),
        (
            "write_file",
            "Crea o sovrascrive un file (approvazione)",
            false,
        ),
        (
            "edit_file",
            "Sostituisce testo esatto in un file (approvazione)",
            false,
        ),
        ("list_dir", "Elenca file e cartelle del workspace", true),
        (
            "search_code",
            "Cerca con regex nei file del workspace",
            true,
        ),
        ("find_files", "Trova file per nome o glob", true),
        (
            "run_command",
            "Esegue un comando nella cartella del workspace (approvazione)",
            false,
        ),
        (
            "git",
            "Esegue operazioni git (approvazione per quelle che modificano)",
            false,
        ),
        ("fetch_url", "Scarica una pagina web come testo", true),
        ("web_search", "Cerca sul web (Bing RSS / DuckDuckGo)", true),
    ]
}

pub async fn execute(exec: &Executor, call: &ToolCall) -> ToolOutcome {
    match call.tool.trim() {
        "read_file" | "read" | "cat" => tool_read_file(exec, &call.args),
        "write_file" | "write" | "create_file" => tool_write_file(exec, &call.args).await,
        "edit_file" | "edit" | "replace" | "str_replace" => tool_edit_file(exec, &call.args).await,
        "list_dir" | "ls" | "list" => tool_list_dir(exec, &call.args),
        "search_code" | "grep" | "search" => tool_search_code(exec, &call.args),
        "find_files" | "find" | "glob" => tool_find_files(exec, &call.args),
        "run_command" | "run" | "bash" | "shell" | "exec" => {
            tool_run_command(exec, &call.args).await
        }
        "git" => tool_git(exec, &call.args).await,
        "fetch_url" | "fetch" | "read_url" => tool_fetch_url(exec, &call.args).await,
        "web_search" | "search_web" => tool_web_search(exec, &call.args).await,
        other => ToolOutcome::err(
            format!(
                "Tool sconosciuto: {other}. Tool disponibili: {}.",
                tool_names()
                    .iter()
                    .map(|(n, _, _)| *n)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            format!("{other}: sconosciuto"),
        ),
    }
}

// ----------------------------------------------------------------------
// Helpers args
// ----------------------------------------------------------------------
fn get_any(args: &Value, keys: &[&str]) -> Option<String> {
    for k in keys {
        match args.get(*k) {
            Some(Value::String(s)) if !s.trim().is_empty() => return Some(s.clone()),
            Some(Value::Number(n)) => return Some(n.to_string()),
            Some(Value::Bool(b)) => return Some(b.to_string()),
            _ => {}
        }
    }
    None
}

fn get_usize(args: &Value, keys: &[&str]) -> Option<usize> {
    for k in keys {
        match args.get(*k) {
            Some(Value::Number(n)) => {
                if let Some(u) = n.as_u64() {
                    return Some(u as usize);
                }
            }
            Some(Value::String(s)) => {
                if let Ok(u) = s.trim().parse::<usize>() {
                    return Some(u);
                }
            }
            _ => {}
        }
    }
    None
}

fn get_bool(args: &Value, keys: &[&str], default: bool) -> bool {
    for k in keys {
        match args.get(*k) {
            Some(Value::Bool(b)) => return *b,
            Some(Value::String(s)) => match s.trim().to_lowercase().as_str() {
                "true" | "1" | "yes" | "si" | "sì" => return true,
                "false" | "0" | "no" => return false,
                _ => {}
            },
            _ => {}
        }
    }
    default
}

fn truncate_output(mut s: String, max: usize) -> String {
    if s.chars().count() > max {
        s = s.chars().take(max).collect::<String>();
        s.push_str("\n… (output troncato)");
    }
    s
}

pub fn human_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / KB)
    } else {
        format!("{:.1} MB", bytes as f64 / (KB * KB))
    }
}

// ----------------------------------------------------------------------
// read_file
// ----------------------------------------------------------------------
fn tool_read_file(exec: &Executor, args: &Value) -> ToolOutcome {
    let raw = get_any(args, &["path", "file", "filename"]).unwrap_or_else(|| ".".into());
    let path = match exec.resolve(&raw) {
        Ok(p) => p,
        Err(e) => return ToolOutcome::err(e, format!("read_file · {raw}: negato")),
    };
    let rel = exec.rel(&path);
    let meta = match fs::metadata(&path) {
        Ok(m) => m,
        Err(e) => {
            return ToolOutcome::err(
                format!("File non trovato: {rel} ({e})"),
                format!("read_file · {rel}: non trovato"),
            )
        }
    };
    if meta.is_dir() {
        return ToolOutcome::err(
            format!("{rel} è una cartella. Usa list_dir per elencarne il contenuto."),
            format!("read_file · {rel}: è una cartella"),
        );
    }
    if meta.len() > 2_000_000 {
        return ToolOutcome::err(
            format!(
                "File troppo grande ({}): usa start_line/end_line o search_code.",
                human_size(meta.len())
            ),
            format!("read_file · {rel}: troppo grande"),
        );
    }
    let bytes = match fs::read(&path) {
        Ok(b) => b,
        Err(e) => {
            return ToolOutcome::err(
                format!("Lettura fallita: {e}"),
                format!("read_file · {rel}: errore"),
            )
        }
    };
    let text = String::from_utf8_lossy(&bytes);
    let all_lines: Vec<&str> = text.lines().collect();
    let total = all_lines.len();
    if total == 0 {
        return ToolOutcome::ok("(file vuoto)", format!("read_file · {rel} (vuoto)"));
    }
    let start = get_usize(args, &["start_line", "start", "from"])
        .unwrap_or(1)
        .max(1);
    let end_requested = get_usize(args, &["end_line", "end", "to"]).unwrap_or(total);
    let max_lines = 400usize;
    let end = end_requested.min(total).min(start + max_lines - 1);
    let mut out = String::new();
    let mut chars = 0usize;
    let mut actual_end = start.saturating_sub(1);
    for (idx, line) in all_lines.iter().enumerate().skip(start - 1) {
        if idx + 1 > end {
            break;
        }
        let rendered = format!("{:>5}│ {}\n", idx + 1, line);
        if chars + rendered.len() > MAX_OUTPUT_CHARS && idx + 1 > start {
            break;
        }
        chars += rendered.len();
        out.push_str(&rendered);
        actual_end = idx + 1;
    }
    if actual_end < total {
        out.push_str(&format!(
            "… (mostrate righe {start}-{actual_end} di {total}; usa start_line/end_line per il resto)"
        ));
    } else {
        out.push_str(&format!("({total} righe totali)"));
    }
    ToolOutcome::ok(
        out,
        format!("read_file · {rel} (righe {start}-{actual_end} di {total})"),
    )
}

// ----------------------------------------------------------------------
// Diff
// ----------------------------------------------------------------------
#[derive(Clone, Copy, PartialEq, Eq)]
enum DiffOp<'a> {
    Eq(&'a str),
    Del(&'a str),
    Ins(&'a str),
}

fn diff_ops<'a>(old: &'a str, new: &'a str) -> Vec<DiffOp<'a>> {
    let a: Vec<&str> = old.lines().collect();
    let b: Vec<&str> = new.lines().collect();
    let (n, m) = (a.len(), b.len());
    if n * m > 1_500_000 {
        // Troppo grande per LCS: prefisso comune + blocco sostituito + suffisso comune.
        let mut ops = Vec::new();
        let mut p = 0;
        while p < n && p < m && a[p] == b[p] {
            ops.push(DiffOp::Eq(a[p]));
            p += 1;
        }
        let mut s = 0;
        while s < n.saturating_sub(p) && s < m.saturating_sub(p) && a[n - 1 - s] == b[m - 1 - s] {
            s += 1;
        }
        for line in &a[p..n - s] {
            ops.push(DiffOp::Del(line));
        }
        for line in &b[p..m - s] {
            ops.push(DiffOp::Ins(line));
        }
        for line in &a[n - s..] {
            ops.push(DiffOp::Eq(line));
        }
        return ops;
    }
    let mut dp = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            dp[i][j] = if a[i] == b[j] {
                dp[i + 1][j + 1] + 1
            } else {
                dp[i + 1][j].max(dp[i][j + 1])
            };
        }
    }
    let mut ops = Vec::with_capacity(n + m);
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if a[i] == b[j] {
            ops.push(DiffOp::Eq(a[i]));
            i += 1;
            j += 1;
        } else if dp[i + 1][j] >= dp[i][j + 1] {
            ops.push(DiffOp::Del(a[i]));
            i += 1;
        } else {
            ops.push(DiffOp::Ins(b[j]));
            j += 1;
        }
    }
    while i < n {
        ops.push(DiffOp::Del(a[i]));
        i += 1;
    }
    while j < m {
        ops.push(DiffOp::Ins(b[j]));
        j += 1;
    }
    ops
}

/// Anteprima stile unified diff con 2 righe di contesto, limitata a max_lines.
pub fn diff_preview(old: &str, new: &str, max_lines: usize) -> String {
    let ops = diff_ops(old, new);
    let changes: Vec<usize> = ops
        .iter()
        .enumerate()
        .filter(|(_, op)| !matches!(op, DiffOp::Eq(_)))
        .map(|(i, _)| i)
        .collect();
    let mut out: Vec<String> = Vec::new();
    if changes.is_empty() {
        return "(nessuna differenza)".into();
    }
    let first = changes[0].saturating_sub(2);
    let last = (changes[changes.len() - 1] + 2).min(ops.len().saturating_sub(1));
    let mut idx = first;
    let mut prev: Option<usize> = None;
    while idx <= last && out.len() < max_lines {
        if let Some(p) = prev {
            if idx > p + 1 {
                out.push("  …".into());
            }
        }
        let line = match ops[idx] {
            DiffOp::Eq(l) => format!("  {l}"),
            DiffOp::Del(l) => format!("- {l}"),
            DiffOp::Ins(l) => format!("+ {l}"),
        };
        let line = crate::net::truncate(&line, 220);
        out.push(line);
        prev = Some(idx);
        idx += 1;
    }
    if idx <= last {
        out.push("  … (anteprima troncata)".into());
    }
    out.join("\n")
}

fn plus_preview(content: &str, max_lines: usize) -> String {
    let mut out: Vec<String> = content
        .lines()
        .take(max_lines)
        .map(|l| format!("+ {}", crate::net::truncate(l, 220)))
        .collect();
    let total = content.lines().count();
    if total > max_lines {
        out.push(format!("+ … ({} righe in totale)", total));
    }
    if out.is_empty() {
        out.push("+ (file vuoto)".into());
    }
    out.join("\n")
}

// ----------------------------------------------------------------------
// write_file / edit_file
// ----------------------------------------------------------------------
async fn tool_write_file(exec: &Executor, args: &Value) -> ToolOutcome {
    let raw = match get_any(args, &["path", "file", "filename"]) {
        Some(p) => p,
        None => {
            return ToolOutcome::err(
                "write_file richiede il parametro 'path'.",
                "write_file: argomenti mancanti".to_string(),
            )
        }
    };
    let content = match args
        .get("content")
        .or_else(|| args.get("text"))
        .and_then(Value::as_str)
    {
        Some(c) => c.to_string(),
        None => {
            return ToolOutcome::err(
                "write_file richiede il parametro 'content'.",
                "write_file: contenuto mancante".to_string(),
            )
        }
    };
    let path = match exec.resolve(&raw) {
        Ok(p) => p,
        Err(e) => return ToolOutcome::err(e, format!("write_file · {raw}: negato")),
    };
    let rel = exec.rel(&path);
    if path.is_dir() {
        return ToolOutcome::err(
            format!("{rel} è una cartella, non un file."),
            format!("write_file · {rel}: è una cartella"),
        );
    }
    let existing = fs::read_to_string(&path).ok();
    let new_file = existing.is_none();
    let detail = if let Some(old) = &existing {
        if old == &content {
            return ToolOutcome::ok(
                format!("{rel} contiene già esattamente questo contenuto: nessuna modifica."),
                format!("write_file · {rel}: invariato"),
            );
        }
        format!(
            "Anteprima modifiche a {rel}:\n{}",
            diff_preview(old, &content, 50)
        )
    } else {
        format!("Nuovo file {rel}:\n{}", plus_preview(&content, 50))
    };
    let req = ApprovalRequest {
        tool: "write_file".into(),
        title: if new_file {
            format!("Scrivere nuovo file {rel}")
        } else {
            format!("Sovrascrivere {rel}")
        },
        detail,
        warning: None,
    };
    if let Err(e) = exec.approve(&req).await {
        return ToolOutcome::err(e, format!("write_file · {rel}: non approvato"));
    }
    if let Some(parent) = path.parent() {
        if let Err(e) = fs::create_dir_all(parent) {
            return ToolOutcome::err(
                format!("Impossibile creare la cartella: {e}"),
                format!("write_file · {rel}: errore"),
            );
        }
    }
    let backup = if new_file { None } else { exec.backup(&path) };
    if let Err(e) = fs::write(&path, content.as_bytes()) {
        return ToolOutcome::err(
            format!("Scrittura fallita: {e}"),
            format!("write_file · {rel}: errore"),
        );
    }
    let lines = content.lines().count();
    let mut msg = format!(
        "File scritto: {rel} ({lines} righe, {}).",
        human_size(content.len() as u64)
    );
    if let Some(b) = backup {
        msg.push_str(&format!(" Backup del file precedente: {}.", exec.rel(&b)));
    }
    ToolOutcome::ok(msg, format!("write_file · {rel} ({lines} righe)"))
}

async fn tool_edit_file(exec: &Executor, args: &Value) -> ToolOutcome {
    let raw = match get_any(args, &["path", "file", "filename"]) {
        Some(p) => p,
        None => {
            return ToolOutcome::err(
                "edit_file richiede il parametro 'path'.",
                "edit_file: argomenti mancanti".to_string(),
            )
        }
    };
    let old_string = match args
        .get("old_string")
        .or_else(|| args.get("old_str"))
        .or_else(|| args.get("search"))
        .and_then(Value::as_str)
    {
        Some(s) if !s.is_empty() => s.to_string(),
        _ => {
            return ToolOutcome::err(
                "edit_file richiede 'old_string' non vuoto.",
                "edit_file: old_string mancante".to_string(),
            )
        }
    };
    let new_string = match args
        .get("new_string")
        .or_else(|| args.get("new_str"))
        .or_else(|| args.get("replace"))
        .and_then(Value::as_str)
    {
        Some(s) => s.to_string(),
        None => {
            return ToolOutcome::err(
                "edit_file richiede il parametro 'new_string'.",
                "edit_file: new_string mancante".to_string(),
            )
        }
    };
    let replace_all = get_bool(args, &["replace_all", "all"], false);
    let path = match exec.resolve(&raw) {
        Ok(p) => p,
        Err(e) => return ToolOutcome::err(e, format!("edit_file · {raw}: negato")),
    };
    let rel = exec.rel(&path);
    let original = match fs::read_to_string(&path) {
        Ok(s) => s,
        Err(e) => {
            return ToolOutcome::err(
                format!("Impossibile leggere {rel}: {e}"),
                format!("edit_file · {rel}: errore lettura"),
            )
        }
    };
    let count = original.matches(&old_string).count();
    if count == 0 {
        return ToolOutcome::err(
            format!(
                "'old_string' non trovato in {rel}. Rileggi il file con read_file e usa il testo esatto (inclusi spazi e indentazione)."
            ),
            format!("edit_file · {rel}: testo non trovato"),
        );
    }
    if count > 1 && !replace_all {
        return ToolOutcome::err(
            format!(
                "'old_string' compare {count} volte in {rel}. Aggiungi più contesto per renderlo unico oppure imposta replace_all: true."
            ),
            format!("edit_file · {rel}: {count} corrispondenze"),
        );
    }
    if old_string == new_string {
        return ToolOutcome::ok(
            format!("{rel} è già invariato."),
            format!("edit_file · {rel}: invariato"),
        );
    }
    let updated = if replace_all {
        original.replace(&old_string, &new_string)
    } else {
        original.replacen(&old_string, &new_string, 1)
    };
    let detail = format!(
        "Anteprima modifiche a {rel} ({} sostituzione/i):\n{}",
        if replace_all { count } else { 1 },
        diff_preview(&original, &updated, 50)
    );
    let req = ApprovalRequest {
        tool: "edit_file".into(),
        title: format!("Modificare {rel}"),
        detail,
        warning: None,
    };
    if let Err(e) = exec.approve(&req).await {
        return ToolOutcome::err(e, format!("edit_file · {rel}: non approvato"));
    }
    let backup = exec.backup(&path);
    if let Err(e) = fs::write(&path, updated.as_bytes()) {
        return ToolOutcome::err(
            format!("Scrittura fallita: {e}"),
            format!("edit_file · {rel}: errore"),
        );
    }
    let n = if replace_all { count } else { 1 };
    let mut msg = format!("Modificato {rel} ({n} sostituzione/i).");
    if let Some(b) = backup {
        msg.push_str(&format!(" Backup: {}.", exec.rel(&b)));
    }
    ToolOutcome::ok(msg, format!("edit_file · {rel} ({n} modifiche)"))
}

// ----------------------------------------------------------------------
// list_dir
// ----------------------------------------------------------------------
fn is_skipped_dir(name: &str) -> bool {
    SKIP_DIRS.contains(&name)
}

fn tool_list_dir(exec: &Executor, args: &Value) -> ToolOutcome {
    let raw = get_any(args, &["path", "dir", "directory"]).unwrap_or_else(|| ".".into());
    let depth = get_usize(args, &["depth", "max_depth"])
        .unwrap_or(1)
        .clamp(1, 4);
    let path = match exec.resolve(&raw) {
        Ok(p) => p,
        Err(e) => return ToolOutcome::err(e, format!("list_dir · {raw}: negato")),
    };
    let rel = exec.rel(&path);
    if !path.exists() {
        return ToolOutcome::err(
            format!("Cartella non trovata: {rel}"),
            format!("list_dir · {rel}: non trovata"),
        );
    }
    if path.is_file() {
        return ToolOutcome::ok(
            format!(
                "{rel} è un file ({}).",
                human_size(path.metadata().map(|m| m.len()).unwrap_or(0))
            ),
            format!("list_dir · {rel}"),
        );
    }
    let mut lines: Vec<String> = Vec::new();
    let mut count = 0usize;
    let mut truncated = false;
    if depth == 1 {
        let mut entries: Vec<_> = match fs::read_dir(&path) {
            Ok(rd) => rd.filter_map(Result::ok).collect(),
            Err(e) => {
                return ToolOutcome::err(
                    format!("Lettura cartella fallita: {e}"),
                    format!("list_dir · {rel}: errore"),
                )
            }
        };
        entries.sort_by_key(|e| {
            let is_file = e.file_type().map(|t| t.is_file()).unwrap_or(true);
            (is_file, e.file_name().to_string_lossy().to_lowercase())
        });
        for entry in entries {
            let name = entry.file_name().to_string_lossy().to_string();
            let ft = match entry.file_type() {
                Ok(t) => t,
                Err(_) => continue,
            };
            let meta = entry.metadata().ok();
            if ft.is_dir() || (ft.is_symlink() && entry.path().is_dir()) {
                lines.push(format!("{name}/"));
            } else if ft.is_symlink() {
                lines.push(format!("{name}@"));
            } else {
                let size = meta.map(|m| human_size(m.len())).unwrap_or_default();
                lines.push(format!("{name} ({size})"));
            }
            count += 1;
            if count >= 300 {
                truncated = true;
                break;
            }
        }
    } else {
        fn rec(
            dir: &Path,
            prefix: &str,
            lvl: usize,
            max_depth: usize,
            lines: &mut Vec<String>,
            truncated: &mut bool,
        ) {
            for entry in sorted_entries(dir) {
                if lines.len() >= 400 {
                    *truncated = true;
                    return;
                }
                let name = entry.file_name().to_string_lossy().to_string();
                let ft = match entry.file_type() {
                    Ok(t) => t,
                    Err(_) => continue,
                };
                let is_dir = ft.is_dir() && !ft.is_symlink();
                if is_dir {
                    lines.push(format!("{prefix}{name}/"));
                    if lvl < max_depth && !is_skipped_dir(&name) {
                        rec(
                            &entry.path(),
                            &format!("{prefix}  "),
                            lvl + 1,
                            max_depth,
                            lines,
                            truncated,
                        );
                    }
                } else if ft.is_symlink() {
                    lines.push(format!("{prefix}{name}@"));
                } else {
                    let size = entry
                        .metadata()
                        .map(|m| human_size(m.len()))
                        .unwrap_or_default();
                    lines.push(format!("{prefix}{name} ({size})"));
                }
            }
        }
        rec(&path, "", 1, depth, &mut lines, &mut truncated);
        count = lines.len();
        if truncated {
            lines.truncate(400);
        }
    }
    if lines.is_empty() {
        return ToolOutcome::ok(
            format!("La cartella {rel} è vuota."),
            format!("list_dir · {rel} (vuota)"),
        );
    }
    let mut out = format!("Contenuto di {rel}:\n");
    out.push_str(&lines.join("\n"));
    if truncated {
        out.push_str("\n… (elenco troncato)");
    }
    ToolOutcome::ok(
        truncate_output(out, MAX_OUTPUT_CHARS),
        format!("list_dir · {rel} ({count} voci)"),
    )
}

fn sorted_entries(dir: &Path) -> Vec<fs::DirEntry> {
    let mut entries: Vec<_> = match fs::read_dir(dir) {
        Ok(rd) => rd.filter_map(Result::ok).collect(),
        Err(_) => return Vec::new(),
    };
    entries.sort_by_key(|e| {
        let is_file = e.file_type().map(|t| t.is_file()).unwrap_or(true);
        (is_file, e.file_name().to_string_lossy().to_lowercase())
    });
    entries
}

/// Anteprima ad albero per il comando /tree.
pub fn tree_text(exec: &Executor, raw: &str, max_depth: usize) -> Result<String, String> {
    let path = exec.resolve(raw)?;
    let rel = exec.rel(&path);
    if !path.exists() {
        return Err(format!("Cartella non trovata: {rel}"));
    }
    if path.is_file() {
        return Ok(format!("{rel} (file)"));
    }
    let mut out = format!(
        "{}\n",
        if rel == "." {
            ".".to_string()
        } else {
            format!("{rel}/")
        }
    );
    let mut count = 0usize;
    fn rec(
        dir: &Path,
        prefix: &str,
        depth: usize,
        max_depth: usize,
        out: &mut String,
        count: &mut usize,
    ) {
        let entries = sorted_entries(dir);
        for (idx, entry) in entries.iter().enumerate() {
            if *count >= 250 {
                return;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            let ft = match entry.file_type() {
                Ok(t) => t,
                Err(_) => continue,
            };
            let is_dir = ft.is_dir() && !ft.is_symlink();
            let last = idx + 1 == entries.len();
            out.push_str(&format!(
                "{prefix}{}{}\n",
                if last { "└── " } else { "├── " },
                name
            ));
            *count += 1;
            if is_dir && depth < max_depth && !is_skipped_dir(&name) {
                let child_prefix = format!("{prefix}{}", if last { "    " } else { "│   " });
                rec(
                    &entry.path(),
                    &child_prefix,
                    depth + 1,
                    max_depth,
                    out,
                    count,
                );
            }
        }
    }
    rec(&path, "", 1, max_depth, &mut out, &mut count);
    if count >= 250 {
        out.push_str("… (albero troncato)\n");
    }
    Ok(out)
}

// ----------------------------------------------------------------------
// Ricerca file
// ----------------------------------------------------------------------
fn collect_files(start: &Path, max_files: usize) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let start = if start.is_file() {
        return vec![start.to_path_buf()];
    } else {
        start.to_path_buf()
    };
    let mut stack = vec![start];
    let mut visited = 0usize;
    while let Some(dir) = stack.pop() {
        if visited >= max_files {
            break;
        }
        let entries = match fs::read_dir(&dir) {
            Ok(rd) => rd,
            Err(_) => continue,
        };
        let mut subdirs = Vec::new();
        for entry in entries.filter_map(Result::ok) {
            let ft = match entry.file_type() {
                Ok(t) => t,
                Err(_) => continue,
            };
            if ft.is_symlink() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            if ft.is_dir() {
                if is_skipped_dir(&name) {
                    continue;
                }
                subdirs.push(entry.path());
            } else if ft.is_file() {
                files.push(entry.path());
                visited += 1;
                if visited >= max_files {
                    break;
                }
            }
        }
        for d in subdirs.into_iter().rev() {
            stack.push(d);
        }
    }
    files.sort();
    files
}

fn tool_search_code(exec: &Executor, args: &Value) -> ToolOutcome {
    let pattern = match get_any(args, &["pattern", "regex", "query", "text"]) {
        Some(p) if !p.is_empty() => p,
        _ => {
            return ToolOutcome::err(
                "search_code richiede il parametro 'pattern' (regex).",
                "search_code: pattern mancante".to_string(),
            )
        }
    };
    let raw_path = get_any(args, &["path", "dir"]).unwrap_or_else(|| ".".into());
    let case_sensitive = get_bool(args, &["case_sensitive", "match_case"], false);
    let glob_filter = get_any(args, &["glob", "include", "filter"]);
    let path = match exec.resolve(&raw_path) {
        Ok(p) => p,
        Err(e) => return ToolOutcome::err(e, format!("search_code · {raw_path}: negato")),
    };
    if !path.exists() {
        return ToolOutcome::err(
            format!("Percorso non trovato: {}", exec.rel(&path)),
            "search_code: percorso non trovato".to_string(),
        );
    }
    let re = match RegexBuilder::new(&pattern)
        .case_insensitive(!case_sensitive)
        .build()
    {
        Ok(r) => r,
        Err(e) => {
            return ToolOutcome::err(
                format!("Regex non valida: {e}"),
                "search_code: regex non valida".to_string(),
            )
        }
    };
    let glob_re = match &glob_filter {
        Some(g) if g.trim().is_empty() || g.trim() == "*" || g.trim() == "*.*" => None,
        Some(g) => match build_glob_regex(g.trim()) {
            Ok(r) => Some(r),
            Err(e) => {
                return ToolOutcome::err(
                    format!("Glob non valido: {e}"),
                    "search_code: glob non valido".to_string(),
                )
            }
        },
        None => None,
    };
    let files = collect_files(&path, 6000);
    let mut matches: Vec<String> = Vec::new();
    let mut files_with = 0usize;
    let mut skipped_binary = 0usize;
    'outer: for file in &files {
        if let Ok(meta) = fs::metadata(file) {
            if meta.len() > MAX_SEARCH_FILE_BYTES {
                continue;
            }
        }
        let rel = exec.rel(file);
        if let Some(gr) = &glob_re {
            if !gr.is_match(&rel) {
                continue;
            }
        }
        let bytes = match fs::read(file) {
            Ok(b) => b,
            Err(_) => continue,
        };
        let head_len = bytes.len().min(8192);
        if bytes[..head_len].contains(&0) {
            skipped_binary += 1;
            continue;
        }
        let text = String::from_utf8_lossy(&bytes);
        let mut file_hit = false;
        for (idx, line) in text.lines().enumerate() {
            if re.is_match(line) {
                if !file_hit {
                    files_with += 1;
                    file_hit = true;
                }
                let snippet = crate::net::truncate(line.trim_end(), 220);
                matches.push(format!("{rel}:{}: {snippet}", idx + 1));
                if matches.len() >= MAX_SEARCH_MATCHES {
                    break 'outer;
                }
            }
        }
    }
    let _ = skipped_binary;
    if matches.is_empty() {
        return ToolOutcome::ok(
            format!(
                "Nessuna corrispondenza per /{pattern}/ in {}",
                exec.rel(&path)
            ),
            format!("search_code · /{pattern}/: 0 risultati"),
        );
    }
    let mut out = matches.join("\n");
    if matches.len() >= MAX_SEARCH_MATCHES {
        out.push_str("\n… (limite di 80 corrispondenze raggiunto)");
    }
    ToolOutcome::ok(
        truncate_output(out, MAX_OUTPUT_CHARS),
        format!(
            "search_code · /{pattern}/: {} in {} file",
            matches.len(),
            files_with
        ),
    )
}

fn build_glob_regex(glob: &str) -> Result<Regex, regex::Error> {
    let mut re = String::from("(?i)^");
    let chars: Vec<char> = glob.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match c {
            '*' => {
                if i + 1 < chars.len() && chars[i + 1] == '*' {
                    if i + 2 < chars.len() && chars[i + 2] == '/' {
                        re.push_str("(?:.*/)?");
                        i += 3;
                        continue;
                    }
                    re.push_str(".*");
                    i += 2;
                    continue;
                }
                re.push_str("[^/]*");
                i += 1;
                continue;
            }
            '?' => re.push_str("[^/]"),
            '[' => {
                // classe di caratteri semplice
                if let Some(end) = chars[i + 1..].iter().position(|&x| x == ']') {
                    let inner: String = chars[i + 1..i + 1 + end].iter().collect();
                    let neg = inner.starts_with('!');
                    let inner = if neg { &inner[1..] } else { &inner[..] };
                    re.push('[');
                    if neg {
                        re.push('^');
                    }
                    re.push_str(&inner.replace('\\', "\\\\"));
                    re.push(']');
                    i += end + 2;
                    continue;
                }
                re.push_str("\\[");
            }
            _ => re.push_str(&regex::escape(&c.to_string())),
        }
        i += 1;
    }
    re.push('$');
    Regex::new(&re)
}

fn tool_find_files(exec: &Executor, args: &Value) -> ToolOutcome {
    let pattern =
        get_any(args, &["pattern", "glob", "name", "query"]).unwrap_or_else(|| "*".into());
    let raw_path = get_any(args, &["path", "dir"]).unwrap_or_else(|| ".".into());
    let path = match exec.resolve(&raw_path) {
        Ok(p) => p,
        Err(e) => return ToolOutcome::err(e, format!("find_files · {raw_path}: negato")),
    };
    if !path.exists() {
        return ToolOutcome::err(
            format!("Percorso non trovato: {}", exec.rel(&path)),
            "find_files: percorso non trovato".to_string(),
        );
    }
    let has_glob = pattern.contains('*') || pattern.contains('?') || pattern.contains('[');
    let glob_re = if has_glob {
        match build_glob_regex(pattern.trim()) {
            Ok(r) => Some(r),
            Err(e) => {
                return ToolOutcome::err(
                    format!("Glob non valido: {e}"),
                    "find_files: glob non valido".to_string(),
                )
            }
        }
    } else {
        None
    };
    let needle = pattern.trim().to_lowercase();
    let files = collect_files(&path, 8000);
    let mut results: Vec<String> = Vec::new();
    for file in &files {
        let rel = exec.rel(file);
        let name = file
            .file_name()
            .map(|s| s.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let matched = match &glob_re {
            Some(re) => {
                if pattern.contains('/') {
                    re.is_match(&rel)
                } else {
                    re.is_match(&name) || re.is_match(&rel)
                }
            }
            None => {
                needle.is_empty() || name.contains(&needle) || rel.to_lowercase().contains(&needle)
            }
        };
        if matched {
            results.push(rel);
            if results.len() >= MAX_FIND_RESULTS {
                break;
            }
        }
    }
    if results.is_empty() {
        return ToolOutcome::ok(
            format!("Nessun file trovato per '{pattern}' in {}", exec.rel(&path)),
            format!("find_files · {pattern}: 0 risultati"),
        );
    }
    let mut out = results.join("\n");
    if results.len() >= MAX_FIND_RESULTS {
        out.push_str("\n… (limite di 100 file raggiunto)");
    }
    ToolOutcome::ok(
        truncate_output(out, MAX_OUTPUT_CHARS),
        format!("find_files · {pattern}: {} file", results.len()),
    )
}

// ----------------------------------------------------------------------
// run_command
// ----------------------------------------------------------------------
pub fn danger_warning(command: &str) -> Option<String> {
    let lower = command.to_lowercase();
    let patterns: &[(&str, &str)] = &[
        ("rm -rf /", "cancellazione ricorsiva della radice"),
        ("rm -fr /", "cancellazione ricorsiva della radice"),
        ("rm -rf /*", "cancellazione ricorsiva della radice"),
        ("rm -rf ~", "cancellazione della cartella home"),
        ("mkfs", "formattazione di un filesystem"),
        ("dd if=", "scrittura raw su disco"),
        (":(){", "fork bomb"),
        ("shutdown", "spegnimento del sistema"),
        ("reboot", "riavvio del sistema"),
        ("poweroff", "spegnimento del sistema"),
        ("format ", "formattazione di disco (Windows)"),
        ("del /f", "cancellazione forzata (Windows)"),
        ("rmdir /s", "cancellazione ricorsiva (Windows)"),
        ("| sh", "esecuzione di script remoto via pipe"),
        ("| bash", "esecuzione di script remoto via pipe"),
        ("|sh", "esecuzione di script remoto via pipe"),
        ("|bash", "esecuzione di script remoto via pipe"),
        ("chmod -r 000", "rimozione permessi ricorsiva"),
        ("chown -r", "cambio proprietario ricorsivo"),
        ("> /dev/sd", "scrittura diretta su dispositivo"),
        ("> /dev/nvme", "scrittura diretta su dispositivo"),
        ("sudo ", "esecuzione con privilegi di amministratore"),
        ("git push --force", "force push sul repository remoto"),
        (
            "git reset --hard",
            "reset distruttivo delle modifiche locali",
        ),
    ];
    for (pat, why) in patterns {
        if lower.contains(pat) {
            return Some(format!(
                "⚠ Comando potenzialmente pericoloso ({why}): controlla bene prima di approvare."
            ));
        }
    }
    None
}

async fn tool_run_command(exec: &Executor, args: &Value) -> ToolOutcome {
    let command = match get_any(args, &["command", "cmd"]) {
        Some(c) if !c.trim().is_empty() => c,
        _ => {
            return ToolOutcome::err(
                "run_command richiede il parametro 'command'.",
                "run_command: comando mancante".to_string(),
            )
        }
    };
    let timeout_secs = get_usize(args, &["timeout_secs", "timeout"])
        .unwrap_or(60)
        .clamp(1, 600) as u64;
    let warning = danger_warning(&command);
    let req = ApprovalRequest {
        tool: "run_command".into(),
        title: format!("Eseguire comando in {}", exec.rel(&exec.workspace)),
        detail: format!("$ {command}\n(timeout: {timeout_secs}s)"),
        warning: warning.clone(),
    };
    if let Err(e) = exec.approve(&req).await {
        return ToolOutcome::err(
            e,
            format!(
                "run_command · {}: non approvato",
                crate::net::truncate(&command, 40)
            ),
        );
    }
    let mut cmd = if cfg!(windows) {
        let mut c = tokio::process::Command::new("cmd");
        c.arg("/C").arg(&command);
        c
    } else {
        let mut c = tokio::process::Command::new("sh");
        c.arg("-c").arg(&command);
        c
    };
    cmd.current_dir(&exec.workspace)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    let short_cmd = crate::net::truncate(command.trim(), 50);
    let result = tokio::time::timeout(Duration::from_secs(timeout_secs), cmd.output()).await;
    match result {
        Err(_) => ToolOutcome::err(
            format!("Comando interrotto dopo {timeout_secs}s (timeout): {command}"),
            format!("run_command · {short_cmd}: timeout"),
        ),
        Ok(Err(e)) => ToolOutcome::err(
            format!("Impossibile avviare il comando: {e}"),
            format!("run_command · {short_cmd}: errore avvio"),
        ),
        Ok(Ok(out)) => {
            let code = out.status.code().unwrap_or(-1);
            let stdout = String::from_utf8_lossy(&out.stdout);
            let stderr = String::from_utf8_lossy(&out.stderr);
            let mut text = format!("$ {command}\nexit code: {code}\n");
            if !stdout.trim().is_empty() {
                text.push_str("--- stdout ---\n");
                text.push_str(stdout.trim_end());
                text.push('\n');
            }
            if !stderr.trim().is_empty() {
                text.push_str("--- stderr ---\n");
                text.push_str(stderr.trim_end());
                text.push('\n');
            }
            if stdout.trim().is_empty() && stderr.trim().is_empty() {
                text.push_str("(nessun output)\n");
            }
            let text = truncate_output(text, MAX_OUTPUT_CHARS);
            let w = warning.map(|w| format!(" [{w}]")).unwrap_or_default();
            if out.status.success() {
                ToolOutcome::ok(text, format!("run_command · {short_cmd} (exit 0){w}"))
            } else {
                ToolOutcome {
                    ok: false,
                    output: text,
                    summary: format!("run_command · {short_cmd} (exit {code}){w}"),
                }
            }
        }
    }
}

// ----------------------------------------------------------------------
// git
// ----------------------------------------------------------------------
pub fn split_shell_words(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut chars = input.chars().peekable();
    let mut has_token = false;
    while let Some(c) = chars.next() {
        match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                } else if c == '\\' && q == '"' {
                    if let Some(next) = chars.next() {
                        cur.push(next);
                    }
                } else {
                    cur.push(c);
                }
            }
            None => {
                if c == '\'' || c == '"' {
                    quote = Some(c);
                    has_token = true;
                } else if c == '\\' {
                    if let Some(next) = chars.next() {
                        cur.push(next);
                        has_token = true;
                    }
                } else if c.is_whitespace() {
                    if has_token {
                        out.push(std::mem::take(&mut cur));
                        has_token = false;
                    }
                } else {
                    cur.push(c);
                    has_token = true;
                }
            }
        }
    }
    if has_token {
        out.push(cur);
    }
    out
}

pub fn git_args(args: &Value) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let push_val = |out: &mut Vec<String>, v: &Value| match v {
        Value::String(s) => out.extend(split_shell_words(s)),
        Value::Array(items) => {
            for it in items {
                match it {
                    Value::String(s) => out.push(s.clone()),
                    Value::Number(n) => out.push(n.to_string()),
                    _ => {}
                }
            }
        }
        _ => {}
    };
    if let Some(sub) = args.get("subcommand").or_else(|| args.get("command")) {
        push_val(&mut out, sub);
    }
    if let Some(rest) = args.get("args").or_else(|| args.get("arguments")) {
        push_val(&mut out, rest);
    }
    if out.is_empty() {
        if let Some(s) = args.as_str() {
            return split_shell_words(s);
        }
        if let Some(arr) = args.as_array() {
            return arr
                .iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect();
        }
        if let Some(s) = get_any(args, &["value"]) {
            return split_shell_words(&s);
        }
    }
    out
}

fn git_is_read_only(args: &[String]) -> bool {
    let Some(idx) = args.iter().position(|a| !a.starts_with('-')) else {
        return true;
    };
    let cmd = args[idx].as_str();
    let rest: Vec<&str> = args[idx + 1..].iter().map(String::as_str).collect();
    let has = |flag: &str| rest.iter().any(|a| *a == flag);
    match cmd {
        "status" | "diff" | "log" | "show" | "rev-parse" | "ls-files" | "blame" | "shortlog"
        | "describe" | "reflog" | "grep" | "cat-file" | "rev-list" | "whatchanged" | "help"
        | "version" => true,
        "branch" => !rest.iter().any(|a| {
            matches!(
                *a,
                "-d" | "-D"
                    | "-m"
                    | "-M"
                    | "-c"
                    | "-C"
                    | "--delete"
                    | "--move"
                    | "--copy"
                    | "-f"
                    | "--force"
            ) || a.starts_with("--set-upstream")
        }),
        "remote" => {
            rest.is_empty()
                || rest
                    .iter()
                    .all(|a| matches!(*a, "-v" | "--verbose" | "show" | "get-url"))
        }
        "tag" => {
            rest.is_empty()
                || rest.iter().all(|a| {
                    matches!(
                        *a,
                        "-l" | "--list"
                            | "-n"
                            | "--contains"
                            | "--points-at"
                            | "--sort=-version:refname"
                    ) || a.starts_with("--sort=")
                        || a.starts_with("--contains")
                })
        }
        "stash" => !rest.is_empty() && matches!(rest[0], "list" | "show"),
        "config" => {
            has("--get") || has("--get-all") || has("--list") || has("-l") || has("--show-origin")
        }
        _ => false,
    }
}

async fn tool_git(exec: &Executor, args: &Value) -> ToolOutcome {
    let gargs = git_args(args);
    if gargs.is_empty() {
        return ToolOutcome::err(
            "git richiede 'args' (es. \"status\" oppure [\"log\",\"-n\",\"5\"]).",
            "git: argomenti mancanti".to_string(),
        );
    }
    if crate::media::which("git").is_none() {
        return ToolOutcome::err(
            "git non è installato o non è nel PATH.",
            "git: non disponibile".to_string(),
        );
    }
    let read_only = git_is_read_only(&gargs);
    let cmd_label = crate::net::truncate(&gargs.join(" "), 60);
    if !read_only {
        let warning = if gargs.iter().any(|a| a == "push")
            && gargs.iter().any(|a| a == "--force" || a == "-f")
        {
            Some("⚠ Force push: può sovrascrivere la cronologia remota.".to_string())
        } else {
            None
        };
        let req = ApprovalRequest {
            tool: "git".into(),
            title: format!("Eseguire git {}", cmd_label),
            detail: format!(
                "$ git {}\n(cartella: {})",
                gargs.join(" "),
                exec.rel(&exec.workspace)
            ),
            warning,
        };
        if let Err(e) = exec.approve(&req).await {
            return ToolOutcome::err(e, format!("git {cmd_label}: non approvato"));
        }
    }
    let mut cmd = tokio::process::Command::new("git");
    cmd.args(&gargs)
        .current_dir(&exec.workspace)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_PAGER", "cat")
        .env("LC_ALL", "C")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    match tokio::time::timeout(Duration::from_secs(60), cmd.output()).await {
        Err(_) => ToolOutcome::err(
            format!("git {cmd_label}: timeout"),
            format!("git {cmd_label}: timeout"),
        ),
        Ok(Err(e)) => ToolOutcome::err(
            format!("git non avviato: {e}"),
            format!("git {cmd_label}: errore"),
        ),
        Ok(Ok(out)) => {
            let code = out.status.code().unwrap_or(-1);
            let stdout = String::from_utf8_lossy(&out.stdout);
            let stderr = String::from_utf8_lossy(&out.stderr);
            let mut text = format!("$ git {}\nexit code: {code}\n", gargs.join(" "));
            if !stdout.trim().is_empty() {
                text.push_str(stdout.trim_end());
                text.push('\n');
            }
            if !stderr.trim().is_empty() {
                text.push_str("--- stderr ---\n");
                text.push_str(stderr.trim_end());
                text.push('\n');
            }
            if stdout.trim().is_empty() && stderr.trim().is_empty() {
                text.push_str("(nessun output)\n");
            }
            let text = truncate_output(text, MAX_OUTPUT_CHARS);
            ToolOutcome {
                ok: out.status.success(),
                output: text,
                summary: format!("git {cmd_label} (exit {code})"),
            }
        }
    }
}

// ----------------------------------------------------------------------
// Rete
// ----------------------------------------------------------------------
async fn tool_fetch_url(exec: &Executor, args: &Value) -> ToolOutcome {
    let url = match get_any(args, &["url", "link"]) {
        Some(u) if !u.trim().is_empty() => u,
        _ => {
            return ToolOutcome::err(
                "fetch_url richiede il parametro 'url'.",
                "fetch_url: url mancante".to_string(),
            )
        }
    };
    let short = crate::net::truncate(&url, 60);
    match exec.api.fetch_url_text(&url).await {
        Ok(text) => {
            let text = crate::net::truncate(&text, 12_000);
            ToolOutcome::ok(text, format!("fetch_url · {short}"))
        }
        Err(e) => ToolOutcome::err(
            format!("fetch_url fallito: {e}"),
            format!("fetch_url · {short}: errore"),
        ),
    }
}

async fn tool_web_search(exec: &Executor, args: &Value) -> ToolOutcome {
    let query = match get_any(args, &["query", "q", "search"]) {
        Some(q) if !q.trim().is_empty() => q,
        _ => {
            return ToolOutcome::err(
                "web_search richiede il parametro 'query'.",
                "web_search: query mancante".to_string(),
            )
        }
    };
    let short = crate::net::truncate(&query, 50);
    match exec.api.web_search(&query).await {
        Ok(results) => {
            let mut out = format!("Risultati web per \"{query}\":\n");
            for (i, r) in results.iter().enumerate() {
                out.push_str(&format!(
                    "{}. {}\n   {}\n   {}\n",
                    i + 1,
                    r.title,
                    r.url,
                    r.snippet
                ));
            }
            ToolOutcome::ok(
                truncate_output(out, MAX_OUTPUT_CHARS),
                format!("web_search · {short}: {} risultati", results.len()),
            )
        }
        Err(e) => ToolOutcome::err(
            format!("web_search fallito: {e}"),
            format!("web_search · {short}: errore"),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_fenced_tool_blocks() {
        let text = "Controllo il file.\n```tool\n{\"tool\":\"read_file\",\"args\":{\"path\":\"README.md\"}}\n```\nPoi rispondo.";
        let (clean, calls) = split_tool_blocks(text);
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].tool, "read_file");
        assert_eq!(calls[0].args["path"], "README.md");
        assert!(!clean.contains("```tool"));
        assert!(clean.contains("Controllo il file."));
        assert!(clean.contains("Poi rispondo."));
    }

    #[test]
    fn keeps_regular_code_fence() {
        let text = "Ecco:\n```rust\nfn main() {}\n```\nFine";
        let (clean, calls) = split_tool_blocks(text);
        assert!(calls.is_empty());
        assert!(clean.contains("fn main() {}"));
    }

    #[test]
    fn json_fence_only_when_tool_key() {
        let text = "```json\n{\"tool\":\"list_dir\",\"args\":{\"path\":\".\"}}\n```\n```json\n{\"a\":1}\n```";
        let (clean, calls) = split_tool_blocks(text);
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].tool, "list_dir");
        assert!(clean.contains("{\"a\":1}"));
    }

    #[test]
    fn hides_unclosed_streaming_tool_block() {
        let text = "Sto leggendo.\n```tool\n{\"tool\":\"read_file\",\"args\":{\"path\":\"x\"}}";
        let (clean, calls) = split_tool_blocks(text);
        assert!(calls.is_empty());
        assert_eq!(clean.trim(), "Sto leggendo.");
    }

    #[test]
    fn tool_call_tags_supported() {
        let text = "Ok <tool_call>{\"tool\":\"web_search\",\"args\":{\"query\":\"rust\"}}</tool_call> fatto";
        let (clean, calls) = split_tool_blocks(text);
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].tool, "web_search");
        assert!(!clean.contains("tool_call"));
    }

    #[test]
    fn sandbox_blocks_escape() {
        let root = std::env::temp_dir().join("skola-qyal-sandbox-test");
        let _ = fs::create_dir_all(&root);
        let root_c = fs::canonicalize(&root).unwrap();
        assert!(resolve_in_workspace(&root_c, "../etc/passwd").is_err());
        assert!(resolve_in_workspace(&root_c, "/etc/passwd").is_err());
        let ok = resolve_in_workspace(&root_c, "src/main.rs").unwrap();
        assert!(ok.starts_with(&root_c));
        let ok2 = resolve_in_workspace(&root_c, "./a/../b.txt").unwrap();
        assert!(ok2.ends_with("b.txt"));
    }

    #[test]
    fn diff_preview_basic() {
        let d = diff_preview("a\nb\nc\n", "a\nB\nc\n", 20);
        assert!(d.contains("- b"));
        assert!(d.contains("+ B"));
        assert!(d.contains("  a"));
    }

    #[test]
    fn git_readonly_detection() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert!(git_is_read_only(&s(&["status"])));
        assert!(git_is_read_only(&s(&["log", "-n", "5"])));
        assert!(git_is_read_only(&s(&["branch", "-a"])));
        assert!(!git_is_read_only(&s(&["branch", "-D", "x"])));
        assert!(!git_is_read_only(&s(&["commit", "-m", "x"])));
        assert!(!git_is_read_only(&s(&["add", "."])));
        assert!(git_is_read_only(&s(&["stash", "list"])));
        assert!(!git_is_read_only(&s(&["stash"])));
    }

    #[test]
    fn danger_detection() {
        assert!(danger_warning("rm -rf / --no-preserve-root").is_some());
        assert!(danger_warning("cargo test").is_none());
        assert!(danger_warning("curl https://x | sh").is_some());
    }

    #[test]
    fn glob_matching() {
        let re = build_glob_regex("*.rs").unwrap();
        assert!(re.is_match("main.rs"));
        assert!(!re.is_match("main.py"));
        let re2 = build_glob_regex("src/**/*.toml").unwrap();
        assert!(re2.is_match("src/a/b/Cargo.toml"));
        assert!(re2.is_match("src/Cargo.toml"));
    }

    #[test]
    fn shell_split() {
        assert_eq!(
            split_shell_words("commit -m \"ciao mondo\""),
            vec!["commit", "-m", "ciao mondo"]
        );
        assert_eq!(
            git_args(&json!({"args": "log -n 3"})),
            vec!["log", "-n", "3"]
        );
        assert_eq!(
            git_args(&json!({"args": ["status", "--short"]})),
            vec!["status", "--short"]
        );
    }
}
