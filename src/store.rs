//! Persistenza locale di Skola Qyal: configurazione, chat, memoria e file generati.
//! Tutto viene salvato in JSON nella cartella dati dell'utente, senza servizi esterni.

use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

pub const MEMORY_LIMIT: usize = 30;
pub const CHAT_MAX_AGE_SECS: u64 = 90 * 24 * 60 * 60;

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn now_secs() -> u64 {
    now_ms() / 1000
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Approvals {
    Ask,
    Auto,
    ReadOnly,
}

impl Approvals {
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "ask" | "chiedi" => Some(Self::Ask),
            "auto" | "yes" | "always" => Some(Self::Auto),
            "readonly" | "read-only" | "sola-lettura" => Some(Self::ReadOnly),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Ask => "ask",
            Self::Auto => "auto",
            Self::ReadOnly => "readonly",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Ask => "chiedi conferma prima di modifiche e comandi",
            Self::Auto => "approva automaticamente i tool (come --yes)",
            Self::ReadOnly => "consenti solo tool di lettura, nessuna modifica",
        }
    }
}

impl Default for Approvals {
    fn default() -> Self {
        Self::Ask
    }
}

fn default_true() -> bool {
    true
}

fn default_lang() -> String {
    "auto".into()
}

fn default_search() -> String {
    "auto".into()
}

fn default_theme() -> String {
    "dark".into()
}

fn default_temp() -> f64 {
    0.7
}

fn default_thinking() -> String {
    "auto".into()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub user_name: Option<String>,
    #[serde(default = "default_lang")]
    pub response_lang: String,
    #[serde(default = "default_search")]
    pub search_mode: String,
    #[serde(default = "default_theme")]
    pub theme: String,
    #[serde(default = "default_true")]
    pub mascot: bool,
    #[serde(default = "default_temp")]
    pub temperature: f64,
    #[serde(default)]
    pub custom_instructions: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gemini_api_keys: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default = "default_thinking")]
    pub thinking: String,
    #[serde(default = "default_true")]
    pub agent: bool,
    #[serde(default)]
    pub approvals: Approvals,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_dir: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub router_model: Option<String>,
    #[serde(default = "default_true")]
    pub web_search_enabled: bool,
    #[serde(default = "default_true")]
    pub attachments_enabled: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            user_name: None,
            response_lang: default_lang(),
            search_mode: default_search(),
            theme: default_theme(),
            mascot: true,
            temperature: default_temp(),
            custom_instructions: String::new(),
            api_key: None,
            gemini_api_keys: Vec::new(),
            endpoint: None,
            model: None,
            thinking: default_thinking(),
            agent: true,
            approvals: Approvals::default(),
            output_dir: None,
            router_model: None,
            web_search_enabled: true,
            attachments_enabled: true,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MemoryEntry {
    pub id: String,
    pub text: String,
    #[serde(default)]
    pub ts: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct MediaItem {
    pub kind: String,
    pub path: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub prompt: String,
    #[serde(default)]
    pub ts: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct GeneratedFile {
    pub name: String,
    pub ext: String,
    pub path: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct AttachmentMeta {
    pub name: String,
    pub kind: String,
    #[serde(default)]
    pub path: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Message {
    pub role: String,
    pub content: String,
    #[serde(default)]
    pub ts: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<AttachmentMeta>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub media: Vec<MediaItem>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<GeneratedFile>,
}

impl Message {
    pub fn user(content: impl Into<String>) -> Self {
        Self {
            role: "user".into(),
            content: content.into(),
            ts: now_secs(),
            model: None,
            thinking: None,
            notes: Vec::new(),
            attachments: Vec::new(),
            media: Vec::new(),
            files: Vec::new(),
        }
    }

    pub fn assistant(content: impl Into<String>) -> Self {
        Self {
            role: "assistant".into(),
            content: content.into(),
            ts: now_secs(),
            model: None,
            thinking: None,
            notes: Vec::new(),
            attachments: Vec::new(),
            media: Vec::new(),
            files: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Chat {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub created: u64,
    #[serde(default)]
    pub updated: u64,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub messages: Vec<Message>,
    /// Chat temporanea: non viene salvata su disco e non salva memorie.
    #[serde(skip)]
    pub temp: bool,
}

static CHAT_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

impl Chat {
    pub fn new(title: impl Into<String>) -> Self {
        let ts = now_secs();
        let seq = CHAT_SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Self {
            id: format!("c{}{}{}", ts, now_ms() % 1000, seq % 1000),
            title: title.into(),
            created: ts,
            updated: ts,
            pinned: false,
            messages: Vec::new(),
            temp: false,
        }
    }

    pub fn touch(&mut self) {
        self.updated = now_secs();
    }
}

/// Genera un titolo di al massimo 5 parole dalla prima domanda (come sul sito).
pub fn generate_title(text: &str) -> String {
    let cleaned: String = text
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c.is_whitespace() {
                c
            } else {
                ' '
            }
        })
        .collect();
    let words: Vec<&str> = cleaned.split_whitespace().take(5).collect();
    if words.is_empty() {
        "Nuova chat".into()
    } else {
        words.join(" ")
    }
}

fn data_dir_default() -> PathBuf {
    if let Some(home) = env::var_os("SKOLA_QYAL_HOME") {
        let p = PathBuf::from(home);
        if !p.as_os_str().is_empty() {
            return p;
        }
    }
    #[cfg(target_os = "windows")]
    {
        if let Some(appdata) = env::var_os("APPDATA") {
            return PathBuf::from(appdata).join("skola-qyal");
        }
        if let Some(profile) = env::var_os("USERPROFILE") {
            return PathBuf::from(profile).join(".skola-qyal");
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(home) = env::var_os("HOME") {
            return PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join("skola-qyal");
        }
    }
    if let Some(xdg) = env::var_os("XDG_DATA_HOME") {
        let p = PathBuf::from(xdg);
        if !p.as_os_str().is_empty() {
            return p.join("skola-qyal");
        }
    }
    if let Some(home) = env::var_os("HOME") {
        return PathBuf::from(home)
            .join(".local")
            .join("share")
            .join("skola-qyal");
    }
    env::temp_dir().join("skola-qyal")
}

fn config_dir_default() -> PathBuf {
    if let Some(xdg) = env::var_os("XDG_CONFIG_HOME") {
        let p = PathBuf::from(xdg);
        if !p.as_os_str().is_empty() {
            return p.join("skola-qyal");
        }
    }
    if let Some(home) = env::var_os("HOME") {
        return PathBuf::from(home).join(".config").join("skola-qyal");
    }
    data_dir_default().join("config")
}

pub fn default_output_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("output")
}

fn read_json<T: for<'de> Deserialize<'de>>(path: &Path) -> Option<T> {
    let raw = fs::read_to_string(path).ok()?;
    match serde_json::from_str::<T>(&raw) {
        Ok(v) => Some(v),
        Err(err) => {
            eprintln!(
                "skola-qyal: file {} non valido ({err}); lo ignoro e riparto dai valori predefiniti.",
                path.display()
            );
            let backup = path.with_extension(format!("corrupt-{}", now_secs()));
            let _ = fs::rename(path, backup);
            None
        }
    }
}

fn write_private(path: &Path, data: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("creo {}: {e}", parent.display()))?;
    }
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, data).map_err(|e| format!("scrivo {}: {e}", tmp.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
    }
    fs::rename(&tmp, path).map_err(|e| format!("salvo {}: {e}", path.display()))
}

/// Legge la vecchia chiave Pollinations salvata da versioni precedenti del CLI.
pub fn read_legacy_pollinations_key() -> Option<String> {
    let mut dirs = vec![config_dir_default()];
    if let Some(home) = env::var_os("HOME") {
        let p = PathBuf::from(home).join(".config").join("skola-qyal");
        if !dirs.contains(&p) {
            dirs.push(p);
        }
    }
    for dir in dirs {
        if let Ok(value) = fs::read_to_string(dir.join("pollinations_api_key")) {
            let value = value.trim().to_string();
            if !value.is_empty() {
                return Some(value);
            }
        }
    }
    None
}

#[derive(Clone)]
pub struct Store {
    pub config: Config,
    pub chats: Vec<Chat>,
    pub memory: Vec<MemoryEntry>,
    pub data_dir: PathBuf,
    pub config_dir: PathBuf,
}

impl Store {
    pub fn load() -> Self {
        let data_dir = data_dir_default();
        let config_dir = data_dir.clone();
        let _ = fs::create_dir_all(&data_dir);
        let _ = fs::create_dir_all(default_output_dir(&data_dir));
        let config: Config = read_json(&data_dir.join("config.json")).unwrap_or_default();
        let mut chats: Vec<Chat> = read_json(&data_dir.join("chats.json")).unwrap_or_default();
        let memory: Vec<MemoryEntry> = read_json(&data_dir.join("memory.json")).unwrap_or_default();
        let cutoff = now_secs().saturating_sub(CHAT_MAX_AGE_SECS);
        let before = chats.len();
        chats.retain(|c| c.temp || c.pinned || c.updated >= cutoff);
        let store = Self {
            config,
            chats,
            memory,
            data_dir,
            config_dir,
        };
        if store.chats.len() != before {
            let _ = store.save_chats();
        }
        store
    }

    pub fn config_path(&self) -> PathBuf {
        self.data_dir.join("config.json")
    }

    pub fn output_dir(&self) -> PathBuf {
        match self
            .config
            .output_dir
            .as_ref()
            .filter(|s| !s.trim().is_empty())
        {
            Some(dir) => {
                let expanded = expand_tilde(dir.trim());
                PathBuf::from(expanded)
            }
            None => default_output_dir(&self.data_dir),
        }
    }

    pub fn backups_dir(&self) -> PathBuf {
        self.data_dir.join("backups")
    }

    pub fn save_config(&self) -> Result<(), String> {
        let data = serde_json::to_string_pretty(&self.config).map_err(|e| e.to_string())?;
        write_private(&self.config_path(), &data)
    }

    pub fn save_chats(&self) -> Result<(), String> {
        let persistent: Vec<&Chat> = self.chats.iter().filter(|c| !c.temp).collect();
        let data = serde_json::to_string(&persistent).map_err(|e| e.to_string())?;
        write_private(&self.data_dir.join("chats.json"), &data)
    }

    /// Ricarica le chat salvate su disco, così più tab non si sovrascrivono a vicenda.
    pub fn refresh_chats(&mut self) {
        let mut chats: Vec<Chat> = read_json(&self.data_dir.join("chats.json")).unwrap_or_default();
        let cutoff = now_secs().saturating_sub(CHAT_MAX_AGE_SECS);
        chats.retain(|c| c.temp || c.pinned || c.updated >= cutoff);
        self.chats = chats;
    }

    /// Ricarica la memoria salvata su disco, così più tab non si sovrascrivono a vicenda.
    pub fn refresh_memory(&mut self) {
        if let Some(memory) = read_json::<Vec<MemoryEntry>>(&self.data_dir.join("memory.json")) {
            self.memory = memory;
        }
    }

    pub fn save_memory(&self) -> Result<(), String> {
        let data = serde_json::to_string(&self.memory).map_err(|e| e.to_string())?;
        write_private(&self.data_dir.join("memory.json"), &data)
    }

    // ------------------------------------------------------------------
    // Memoria (porta la logica del sito: deduplica, limite 30, similarità)
    // ------------------------------------------------------------------
    pub fn memory_is_duplicate(&self, text: &str) -> bool {
        let norm = normalize_mem_text(text);
        if norm.is_empty() {
            return true;
        }
        self.memory.iter().any(|m| {
            let mn = normalize_mem_text(&m.text);
            if mn == norm {
                return true;
            }
            if mn.len() > 8 && (mn.contains(&norm) || norm.contains(&mn)) {
                return true;
            }
            text_similarity(&m.text, text) >= 0.6
        })
    }

    pub fn add_memory(&mut self, text: &str) -> bool {
        let text = text.trim();
        if text.is_empty() || self.memory_is_duplicate(text) {
            return false;
        }
        if self.memory.len() >= MEMORY_LIMIT {
            self.memory.pop();
        }
        self.memory.insert(
            0,
            MemoryEntry {
                id: format!("m{}{}", now_ms(), self.memory.len()),
                text: text.to_string(),
                ts: now_secs(),
            },
        );
        true
    }
}

pub fn expand_tilde(path: &str) -> String {
    if path == "~" {
        return env::var("HOME").unwrap_or_else(|_| path.to_string());
    }
    if let Some(rest) = path.strip_prefix("~/") {
        if let Ok(home) = env::var("HOME") {
            return format!("{}/{}", home.trim_end_matches('/'), rest);
        }
    }
    path.to_string()
}

pub fn normalize_mem_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.to_lowercase().chars() {
        let base = match ch {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => 'a',
            'è' | 'é' | 'ê' | 'ë' => 'e',
            'ì' | 'í' | 'î' | 'ï' => 'i',
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' => 'o',
            'ù' | 'ú' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            'ñ' => 'n',
            c if c.is_alphanumeric() => c,
            _ => ' ',
        };
        out.push(base);
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn text_similarity(a: &str, b: &str) -> f64 {
    let wa: HashSet<String> = normalize_mem_text(a)
        .split(' ')
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect();
    let wb: HashSet<String> = normalize_mem_text(b)
        .split(' ')
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect();
    if wa.is_empty() || wb.is_empty() {
        return 0.0;
    }
    let inter = wa.intersection(&wb).count() as f64;
    let union = (wa.len() + wb.len()) as f64 - inter;
    if union > 0.0 {
        inter / union
    } else {
        0.0
    }
}

pub fn extract_memory_suggestions(text: &str) -> Vec<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"(?i)\[MEMORY:\s*(.+?)\]").unwrap());
    let mut uniq: Vec<String> = Vec::new();
    for cap in re.captures_iter(text) {
        let val = cap[1].trim().to_string();
        if val.is_empty() {
            continue;
        }
        if !uniq.iter().any(|u| text_similarity(u, &val) >= 0.6) {
            uniq.push(val);
        }
    }
    uniq
}

pub fn clean_memory_tags(text: &str) -> String {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"(?i)\[MEMORY:\s*.+?\]").unwrap());
    let cleaned = re.replace_all(text, "");
    tidy_blank_lines(&cleaned)
}

#[derive(Clone, Debug)]
pub struct FileBlock {
    pub ext: String,
    pub filename: String,
    pub content: String,
}

pub fn extract_file_blocks(text: &str) -> Vec<FileBlock> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re =
        RE.get_or_init(|| Regex::new(r"(?is)\[FILE:(\w+):([^\]\n]+)\](.*?)\[/FILE\]").unwrap());
    let mut found = Vec::new();
    for cap in re.captures_iter(text) {
        found.push(FileBlock {
            ext: cap[1].trim().to_ascii_lowercase(),
            filename: cap[2].trim().to_string(),
            content: cap[3].trim().to_string(),
        });
    }
    found
}

pub fn clean_file_tags(text: &str) -> String {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"(?is)\[FILE:\w+:[^\]\n]+\].*?\[/FILE\]").unwrap());
    let cleaned = re.replace_all(text, "");
    tidy_blank_lines(&cleaned)
}

pub fn tidy_blank_lines(text: &str) -> String {
    let mut out = String::new();
    let mut blank_run = 0;
    for line in text.lines() {
        if line.trim().is_empty() {
            blank_run += 1;
            if blank_run > 2 {
                continue;
            }
        } else {
            blank_run = 0;
        }
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_limits_to_five_words() {
        assert_eq!(
            generate_title("Ciao, come stai oggi? Bene grazie"),
            "Ciao come stai oggi Bene"
        );
        assert_eq!(generate_title("   "), "Nuova chat");
    }

    #[test]
    fn memory_tags_roundtrip() {
        let text = "Certo! [MEMORY: l'utente usa Rust] Ecco fatto.";
        let found = extract_memory_suggestions(text);
        assert_eq!(found, vec!["l'utente usa Rust".to_string()]);
        assert_eq!(clean_memory_tags(text), "Certo!  Ecco fatto.");
    }

    #[test]
    fn file_tags_roundtrip() {
        let text = "Ecco il file:\n[FILE:md:note.md]# Titolo\ncorpo[/FILE]\nFine";
        let blocks = extract_file_blocks(text);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].filename, "note.md");
        assert_eq!(blocks[0].content, "# Titolo\ncorpo");
        assert!(!clean_file_tags(text).contains("[FILE:"));
    }

    #[test]
    fn similarity_dedup() {
        assert!(text_similarity("l'utente ama Rust", "l utente ama rust") > 0.99);
        assert!(text_similarity("gatto", "cane") < 0.1);
    }
}
