//! Livello di rete di Skola Qyal: backend AI (Pollinations, Gemini, endpoint locale),
//! streaming SSE, ricerca web e download di media.

use crate::store::{read_legacy_pollinations_key, Config};
use futures_util::StreamExt;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::env;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

pub const POLLINATIONS_GEN: &str = "https://gen.pollinations.ai/v1/chat/completions";
pub const POLLINATIONS_CLASSIC: &str = "https://text.pollinations.ai/openai";
pub const POLLINATIONS_TEXT_ROOT: &str = "https://text.pollinations.ai/";
pub const POLLINATIONS_AUDIO: &str = "https://gen.pollinations.ai/v1/audio/speech";
pub const POLLINATIONS_AUDIO_LEGACY: &str = "https://gen.pollinations.ai/audio/";
pub const POLLINATIONS_IMAGE: &str = "https://image.pollinations.ai/prompt/";
pub const GEMINI_BASE: &str = "https://generativelanguage.googleapis.com/v1beta/models";
pub const USER_AGENT: &str =
    "Mozilla/5.0 (compatible; Skola-Qyal/1.0; +https://chatbot.skola-app.org)";
pub const DEFAULT_LOCAL_MODEL: &str = "qwen2.5-coder:7b";
pub const DEFAULT_ROUTER_MODEL: &str = "openai/gpt-5.4-nano";
pub const DEFAULT_CLASSIC_MODEL: &str = "openai";
pub const GEMINI_MODELS: &[&str] = &["gemini-2.5-flash", "gemini-2.0-flash"];

#[derive(Clone, Debug)]
pub struct LlmMessage {
    pub role: String,
    pub content: String,
    pub images: Vec<String>,
}

impl LlmMessage {
    pub fn text(role: &str, content: impl Into<String>) -> Self {
        Self {
            role: role.to_string(),
            content: content.into(),
            images: Vec::new(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct ChatRequest {
    /// Modello preferito (ID del catalogo Jyaq per Pollinations, o nome modello per endpoint locale).
    pub model: String,
    pub messages: Vec<LlmMessage>,
    pub temperature: f64,
}

#[derive(Clone, Debug)]
pub struct GenResult {
    pub text: String,
    pub model_used: Option<String>,
    pub backend: String,
    pub streamed: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SearchResult {
    pub title: String,
    pub url: String,
    pub snippet: String,
}

/// Una chiave `pk_` è pubblica e non può autenticare le richieste a gen.pollinations.ai.
pub fn is_valid_pollinations_key(key: &str) -> bool {
    let k = key.trim();
    !k.is_empty() && !k.starts_with("pk_")
}

fn env_nonempty(name: &str) -> Option<String> {
    env::var(name)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

#[derive(Clone)]
pub struct Api {
    pub http: reqwest::Client,
    pub endpoint: Option<String>,
    pub endpoint_model: Option<String>,
    pub pollinations_key: Option<String>,
    pub key_note: Option<String>,
    pub gemini_keys: Vec<String>,
    pub router_model: Option<String>,
    pub timeout_secs: u64,
}

impl Api {
    pub fn from_config(config: &Config) -> Self {
        let endpoint = env_nonempty("SKOLA_QYAL_ENDPOINT").or_else(|| {
            config
                .endpoint
                .clone()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        });

        let endpoint_model = env_nonempty("SKOLA_QYAL_MODEL").or_else(|| {
            config
                .model
                .clone()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        });

        let mut raw_key = env_nonempty("POLLINATIONS_API_KEY")
            .or_else(|| env_nonempty("SKOLA_QYAL_API_KEY"))
            .or_else(|| env_nonempty("SKOLA_CODE_API_KEY"))
            .or_else(|| {
                config
                    .api_key
                    .clone()
                    .map(|v| v.trim().to_string())
                    .filter(|v| !v.is_empty())
            })
            .or_else(read_legacy_pollinations_key);
        let mut key_note = None;
        let mut pollinations_key = None;
        if let Some(key) = raw_key.take() {
            if is_valid_pollinations_key(&key) {
                pollinations_key = Some(key);
            } else if key.starts_with("pk_") {
                key_note = Some(
                    "La chiave Pollinations pk_ è pubblica e non autentica le richieste: crea una chiave segreta su https://enter.pollinations.ai/keys"
                        .to_string(),
                );
            }
        }

        let mut gemini_keys: Vec<String> = Vec::new();
        for var in ["GEMINI_API_KEYS", "GEMINI_API_KEY"] {
            if let Ok(val) = env::var(var) {
                for part in val.split(',') {
                    let k = part.trim().to_string();
                    if !k.is_empty() && !gemini_keys.contains(&k) {
                        gemini_keys.push(k);
                    }
                }
            }
        }
        for k in &config.gemini_api_keys {
            let k = k.trim().to_string();
            if !k.is_empty() && !gemini_keys.contains(&k) {
                gemini_keys.push(k);
            }
        }

        let router_model =
            env_nonempty("SKOLA_QYAL_ROUTER_MODEL").or_else(|| config.router_model.clone());

        let timeout_secs: u64 = env_nonempty("SKOLA_QYAL_TIMEOUT")
            .and_then(|v| v.parse().ok())
            .filter(|v: &u64| (15..=600).contains(v))
            .unwrap_or(180);

        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(timeout_secs))
            .user_agent(USER_AGENT)
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());

        Self {
            http,
            endpoint,
            endpoint_model,
            pollinations_key,
            key_note,
            gemini_keys,
            router_model,
            timeout_secs,
        }
    }

    pub fn has_custom(&self) -> bool {
        self.endpoint.is_some()
    }

    pub fn has_pollinations_key(&self) -> bool {
        self.pollinations_key.is_some()
    }

    pub fn has_gemini(&self) -> bool {
        !self.gemini_keys.is_empty()
    }

    /// Il router LLM di Jyaq viene usato solo quando c'è una chiave Pollinations valida
    /// (nessun consumo extra di quota nei backend gratuiti o locali).
    pub fn can_llm_route(&self) -> bool {
        self.endpoint.is_none() && self.has_pollinations_key()
    }

    /// Modello da passare al backend per un endpoint personalizzato.
    pub fn local_model(&self, override_model: Option<&str>) -> String {
        override_model
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| self.endpoint_model.clone())
            .unwrap_or_else(|| DEFAULT_LOCAL_MODEL.to_string())
    }

    /// Descrizione leggibile del motore che verrà probabilmente usato.
    pub fn engine_label(&self) -> String {
        if self.endpoint.is_some() {
            format!("endpoint personalizzato · {}", self.local_model(None))
        } else if let Some(key) = &self.pollinations_key {
            let _ = key;
            "Pollinations (chiave configurata)".to_string()
        } else if self.has_gemini() {
            "Gemini (chiave configurata) + Pollinations gratuito".to_string()
        } else {
            "Pollinations gratuito (1 risposta ogni 45s senza chiave)".to_string()
        }
    }

    pub fn key_status(&self) -> String {
        if let Some(note) = &self.key_note {
            return note.clone();
        }
        if self.pollinations_key.is_some() {
            "chiave Pollinations configurata (segreta)".into()
        } else {
            "nessuna chiave Pollinations".into()
        }
    }

    pub fn auth_bearer(&self) -> Option<&str> {
        self.pollinations_key.as_deref()
    }

    // ------------------------------------------------------------------
    // Generazione testo
    // ------------------------------------------------------------------
    pub async fn generate<F: FnMut(&str) + Send>(
        &self,
        req: ChatRequest,
        mut on_delta: F,
    ) -> Result<GenResult, String> {
        if self.endpoint.is_some() {
            // Un endpoint personalizzato non deve mai inviare dati al cloud.
            return self.call_custom(req, &mut on_delta).await;
        }

        let mut errors: Vec<String> = Vec::new();

        if self.pollinations_key.is_some() {
            match self.call_gen(req.clone(), &mut on_delta).await {
                Ok(res) => return Ok(res),
                Err(err) => errors.push(err),
            }
            // Se il modello scelto non è disponibile con la chiave, riprova con "openai".
            if req.model != DEFAULT_CLASSIC_MODEL {
                let mut fallback = req.clone();
                fallback.model = DEFAULT_CLASSIC_MODEL.to_string();
                match self.call_gen(fallback, &mut on_delta).await {
                    Ok(res) => return Ok(res),
                    Err(err) => push_unique(&mut errors, err),
                }
            }
        }

        if self.has_gemini() {
            match self.call_gemini(&req, &mut on_delta).await {
                Ok(res) => return Ok(res),
                Err(err) => push_unique(&mut errors, err),
            }
        }

        match self.call_classic(&req, &mut on_delta).await {
            Ok(res) => return Ok(res),
            Err(err) => push_unique(&mut errors, err),
        }

        if self.pollinations_key.is_none() && !self.has_gemini() {
            match self.call_gen_anonymous(req.clone(), &mut on_delta).await {
                Ok(res) => return Ok(res),
                Err(err) => push_unique(&mut errors, err),
            }
        }

        if errors.is_empty() {
            Err("Nessun backend AI disponibile.".into())
        } else {
            Err(errors.join("\n"))
        }
    }

    /// Chiamata non-streaming utile per il router di Jyaq e per la composizione musica.
    pub async fn complete(&self, req: ChatRequest) -> Result<GenResult, String> {
        self.generate(req, |_| {}).await
    }

    async fn call_custom<F: FnMut(&str) + Send>(
        &self,
        req: ChatRequest,
        on_delta: &mut F,
    ) -> Result<GenResult, String> {
        let endpoint = self.endpoint.as_deref().unwrap_or_default();
        let mut body = json!({
            "model": req.model,
            "messages": openai_messages(&req.messages),
            "temperature": req.temperature,
            "stream": true,
        });
        if let Some(obj) = body.as_object_mut() {
            obj.insert("stream_options".into(), Value::Null);
            obj.remove("stream_options");
        }
        match self
            .post_chat(
                endpoint,
                self.auth_bearer(),
                &body,
                "endpoint personalizzato",
                on_delta,
            )
            .await
        {
            Ok(res) => Ok(res),
            Err(err) if err.contains("HTTP 400") || err.contains("HTTP 422") => {
                // Alcuni server locali non gestiscono immagini o stream: riprova senza immagini.
                let mut simple = req.clone();
                for msg in &mut simple.messages {
                    if !msg.images.is_empty() {
                        msg.content = format!(
                            "{}\n\n[Immagini allegate non inviate: il server non le supporta]",
                            msg.content
                        );
                        msg.images.clear();
                    }
                }
                let body = json!({
                    "model": simple.model,
                    "messages": openai_messages(&simple.messages),
                    "temperature": simple.temperature,
                    "stream": true,
                });
                self.post_chat(
                    endpoint,
                    self.auth_bearer(),
                    &body,
                    "endpoint personalizzato",
                    on_delta,
                )
                .await
                .map_err(|e2| format!("{err}; riprovando senza immagini: {e2}"))
            }
            Err(err) => Err(err),
        }
    }

    async fn call_gen<F: FnMut(&str) + Send>(
        &self,
        req: ChatRequest,
        on_delta: &mut F,
    ) -> Result<GenResult, String> {
        let body = json!({
            "model": req.model,
            "messages": openai_messages(&req.messages),
            "temperature": req.temperature,
            "stream": true,
        });
        let res = self
            .post_chat(
                POLLINATIONS_GEN,
                self.auth_bearer(),
                &body,
                "Pollinations",
                on_delta,
            )
            .await?;
        Ok(GenResult {
            backend: format!(
                "Pollinations · {}",
                res.model_used.clone().unwrap_or_else(|| req.model.clone())
            ),
            ..res
        })
    }

    async fn call_gen_anonymous<F: FnMut(&str) + Send>(
        &self,
        req: ChatRequest,
        on_delta: &mut F,
    ) -> Result<GenResult, String> {
        // Prova una volta senza chiave: a volte il gateway concede una risposta gratuita.
        let mut body = json!({
            "model": DEFAULT_CLASSIC_MODEL,
            "messages": openai_messages(&req.messages),
            "temperature": req.temperature,
            "stream": true,
        });
        if let Some(obj) = body.as_object_mut() {
            obj.insert("referrer".into(), json!("skola-qyal"));
        }
        let res = self
            .post_chat(
                POLLINATIONS_GEN,
                None,
                &body,
                "Pollinations (senza chiave)",
                on_delta,
            )
            .await?;
        Ok(GenResult {
            backend: format!(
                "Pollinations · {}",
                res.model_used.clone().unwrap_or_else(|| "openai".into())
            ),
            ..res
        })
    }

    async fn call_classic<F: FnMut(&str) + Send>(
        &self,
        req: &ChatRequest,
        on_delta: &mut F,
    ) -> Result<GenResult, String> {
        let classic_model = if req.model == "openai-fast" {
            "openai-fast"
        } else {
            DEFAULT_CLASSIC_MODEL
        };
        let body = json!({
            "model": classic_model,
            "messages": openai_messages(&req.messages),
            "temperature": req.temperature,
            "stream": true,
        });
        let res = self
            .post_chat(
                POLLINATIONS_CLASSIC,
                self.auth_bearer(),
                &body,
                "Pollinations Classic",
                on_delta,
            )
            .await?;
        Ok(GenResult {
            backend: format!(
                "Pollinations Classic · {}",
                res.model_used
                    .clone()
                    .unwrap_or_else(|| classic_model.into())
            ),
            ..res
        })
    }

    async fn call_gemini<F: FnMut(&str) + Send>(
        &self,
        req: &ChatRequest,
        on_delta: &mut F,
    ) -> Result<GenResult, String> {
        let (system, contents) = gemini_payload(&req.messages);
        let mut last_err = String::from("Gemini non configurato");
        for key in &self.gemini_keys {
            for model in GEMINI_MODELS {
                let url = format!(
                    "{}/{}:streamGenerateContent?alt=sse&key={}",
                    GEMINI_BASE, model, key
                );
                let mut body = json!({
                    "contents": contents,
                    "generationConfig": { "temperature": req.temperature },
                });
                if let Some(sys) = &system {
                    body["system_instruction"] = json!({ "parts": [{ "text": sys }] });
                }
                match self.gemini_stream(&url, &body, model, on_delta).await {
                    Ok(res) => return Ok(res),
                    Err(err) => last_err = err,
                }
            }
        }
        Err(last_err)
    }

    async fn gemini_stream<F: FnMut(&str) + Send>(
        &self,
        url: &str,
        body: &Value,
        model: &str,
        on_delta: &mut F,
    ) -> Result<GenResult, String> {
        let resp = self
            .http
            .post(url)
            .header("Content-Type", "application/json")
            .header("Accept", "text/event-stream")
            .json(body)
            .send()
            .await
            .map_err(|e| format!("Gemini: connessione fallita: {}", friendly_reqwest(&e)))?;
        let status = resp.status();
        let content_type = resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        if !status.is_success() {
            let raw = resp.text().await.unwrap_or_default();
            return Err(format!(
                "Gemini HTTP {}: {}",
                status.as_u16(),
                friendly_error_body(&raw, status.as_u16())
            ));
        }
        if !content_type.contains("text/event-stream") {
            let raw = resp.text().await.unwrap_or_default();
            // Può essere un array JSON di chunk o una risposta singola.
            let mut text = String::new();
            if let Ok(Value::Array(items)) = serde_json::from_str::<Value>(&raw) {
                for item in &items {
                    if let Some(piece) = gemini_piece(item) {
                        on_delta(&piece);
                        text.push_str(&piece);
                    }
                }
            } else if let Ok(val) = serde_json::from_str::<Value>(&raw) {
                if let Some(err) = json_error_message(&val) {
                    return Err(format!("Gemini: {err}"));
                }
                if let Some(piece) = gemini_piece(&val) {
                    on_delta(&piece);
                    text.push_str(&piece);
                }
            } else if !raw.trim().is_empty() {
                text = raw;
                on_delta(&text);
            }
            if text.trim().is_empty() {
                return Err("Gemini: risposta vuota".into());
            }
            return Ok(GenResult {
                text,
                model_used: Some(model.to_string()),
                backend: format!("Gemini · {model}"),
                streamed: false,
            });
        }

        let mut buf = SseLineBuffer::default();
        let mut text = String::new();
        let mut stream = resp.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk
                .map_err(|e| format!("Gemini: stream interrotto: {}", friendly_reqwest(&e)))?;
            for data in buf.push(&chunk) {
                if data == "[DONE]" {
                    continue;
                }
                if let Ok(val) = serde_json::from_str::<Value>(&data) {
                    if let Some(err) = json_error_message(&val) {
                        return Err(format!("Gemini: {err}"));
                    }
                    if let Some(piece) = gemini_piece(&val) {
                        on_delta(&piece);
                        text.push_str(&piece);
                    }
                }
            }
        }
        for data in buf.finish() {
            if let Ok(val) = serde_json::from_str::<Value>(&data) {
                if let Some(piece) = gemini_piece(&val) {
                    on_delta(&piece);
                    text.push_str(&piece);
                }
            }
        }
        if text.trim().is_empty() {
            return Err("Gemini: risposta vuota".into());
        }
        Ok(GenResult {
            text,
            model_used: Some(model.to_string()),
            backend: format!("Gemini · {model}"),
            streamed: true,
        })
    }

    /// POST verso un endpoint chat OpenAI-compatibile con streaming SSE o JSON.
    async fn post_chat<F: FnMut(&str) + Send>(
        &self,
        url: &str,
        bearer: Option<&str>,
        body: &Value,
        label: &str,
        on_delta: &mut F,
    ) -> Result<GenResult, String> {
        let mut builder = self
            .http
            .post(url)
            .header("Content-Type", "application/json")
            .header("Accept", "text/event-stream, application/json");
        if let Some(token) = bearer {
            builder = builder.bearer_auth(token);
        }
        let resp = builder
            .json(body)
            .send()
            .await
            .map_err(|e| format!("{label}: connessione fallita: {}", friendly_reqwest(&e)))?;
        let status = resp.status();
        let status_code = status.as_u16();
        let content_type = resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        if !status.is_success() {
            let raw = resp.text().await.unwrap_or_default();
            return Err(format!(
                "{label} HTTP {status_code}: {}",
                friendly_error_body(&raw, status_code)
            ));
        }

        if content_type.contains("text/event-stream") {
            let mut buf = SseLineBuffer::default();
            let mut text = String::new();
            let mut model_used: Option<String> = None;
            let mut stream = resp.bytes_stream();
            while let Some(chunk) = stream.next().await {
                let chunk = chunk
                    .map_err(|e| format!("{label}: stream interrotto: {}", friendly_reqwest(&e)))?;
                for data in buf.push(&chunk) {
                    if data == "[DONE]" {
                        continue;
                    }
                    if let Ok(val) = serde_json::from_str::<Value>(&data) {
                        if let Some(err) = json_error_message(&val) {
                            return Err(format!("{label}: {err}"));
                        }
                        if model_used.is_none() {
                            model_used =
                                val.get("model").and_then(Value::as_str).map(str::to_string);
                        }
                        if let Some(piece) = openai_piece(&val) {
                            if !piece.is_empty() {
                                on_delta(&piece);
                                text.push_str(&piece);
                            }
                        }
                    }
                }
            }
            for data in buf.finish() {
                if data == "[DONE]" {
                    continue;
                }
                if let Ok(val) = serde_json::from_str::<Value>(&data) {
                    if let Some(piece) = openai_piece(&val) {
                        on_delta(&piece);
                        text.push_str(&piece);
                    }
                }
            }
            if text.trim().is_empty() {
                return Err(format!("{label}: risposta vuota"));
            }
            return Ok(GenResult {
                text,
                model_used,
                backend: label.to_string(),
                streamed: true,
            });
        }

        let raw = resp
            .text()
            .await
            .map_err(|e| format!("{label}: lettura risposta fallita: {e}"))?;
        if let Ok(val) = serde_json::from_str::<Value>(&raw) {
            if let Some(err) = json_error_message(&val) {
                return Err(format!("{label}: {err}"));
            }
            let model_used = val.get("model").and_then(Value::as_str).map(str::to_string);
            if let Some(text) = openai_message_text(&val) {
                if !text.trim().is_empty() {
                    on_delta(&text);
                    return Ok(GenResult {
                        text,
                        model_used,
                        backend: label.to_string(),
                        streamed: false,
                    });
                }
            }
        }
        if raw.trim().is_empty() || raw.trim_start().starts_with("{\"error") {
            return Err(format!(
                "{label}: {}",
                friendly_error_body(&raw, status_code)
            ));
        }
        on_delta(&raw);
        Ok(GenResult {
            text: raw,
            model_used: None,
            backend: label.to_string(),
            streamed: false,
        })
    }

    // ------------------------------------------------------------------
    // Media: TTS
    // ------------------------------------------------------------------
    pub async fn tts_pollinations(
        &self,
        model: &str,
        voice: &str,
        text: &str,
    ) -> Result<Vec<u8>, String> {
        let key = self
            .pollinations_key
            .as_deref()
            .ok_or_else(|| "nessuna chiave Pollinations valida".to_string())?;
        let resp = self
            .http
            .post(POLLINATIONS_AUDIO)
            .bearer_auth(key)
            .json(&json!({ "model": model, "input": text, "voice": voice }))
            .send()
            .await
            .map_err(|e| format!("TTS Pollinations: {}", friendly_reqwest(&e)))?;
        let status = resp.status();
        let ctype = resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        if status.is_success() && ctype.contains("audio") {
            let bytes = resp.bytes().await.map_err(|e| e.to_string())?;
            return Ok(bytes.to_vec());
        }
        let raw = resp.text().await.unwrap_or_default();
        if ctype.contains("audio") && !raw.is_empty() {
            return Ok(raw.into_bytes());
        }
        Err(format!(
            "TTS Pollinations HTTP {}: {}",
            status.as_u16(),
            friendly_error_body(&raw, status.as_u16())
        ))
    }

    pub async fn tts_google(&self, lang: &str, chunks: &[String]) -> Result<Vec<u8>, String> {
        let mut out: Vec<u8> = Vec::new();
        for chunk in chunks {
            let url = format!(
                "https://translate.google.com/translate_tts?ie=UTF-8&client=tw-ob&tl={}&q={}",
                urlencode(lang),
                urlencode(chunk)
            );
            let resp = self
                .http
                .get(&url)
                .header(
                    "User-Agent",
                    "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 Chrome/124 Safari/537.36",
                )
                .send()
                .await
                .map_err(|e| format!("TTS Google: {}", friendly_reqwest(&e)))?;
            if !resp.status().is_success() {
                return Err(format!("TTS Google HTTP {}", resp.status().as_u16()));
            }
            let bytes = resp.bytes().await.map_err(|e| format!("TTS Google: {e}"))?;
            if out.is_empty() && bytes.len() < 512 {
                return Err("TTS Google: risposta audio non valida".into());
            }
            out.extend_from_slice(&bytes);
        }
        if out.is_empty() {
            return Err("TTS: nessun testo da sintetizzare".into());
        }
        Ok(out)
    }

    // ------------------------------------------------------------------
    // Download generico (immagini, frame video, ecc.)
    // ------------------------------------------------------------------
    pub async fn download(&self, url: &str) -> Result<(Vec<u8>, String), String> {
        let resp = self
            .http
            .get(url)
            .send()
            .await
            .map_err(|e| format!("Download fallito: {}", friendly_reqwest(&e)))?;
        let status = resp.status();
        let ctype = resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        if !status.is_success() {
            let raw = resp.text().await.unwrap_or_default();
            return Err(format!(
                "Download HTTP {}: {}",
                status.as_u16(),
                friendly_error_body(&raw, status.as_u16())
            ));
        }
        if ctype.contains("application/json") || ctype.contains("text/html") {
            let raw = resp.text().await.unwrap_or_default();
            return Err(format!(
                "Download: il server ha restituito {}: {}",
                ctype,
                truncate(&raw, 200)
            ));
        }
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| format!("Download: lettura fallita: {e}"))?;
        Ok((bytes.to_vec(), ctype))
    }

    // ------------------------------------------------------------------
    // Ricerca web (Bing RSS + DuckDuckGo Instant Answer)
    // ------------------------------------------------------------------
    pub async fn web_search(&self, query: &str) -> Result<Vec<SearchResult>, String> {
        let query = query.trim();
        if query.is_empty() {
            return Err("Query di ricerca vuota".into());
        }
        let mut results = self.bing_rss(query).await.unwrap_or_default();
        if results.is_empty() {
            results = self.duckduckgo_api(query).await.unwrap_or_default();
        }
        if results.is_empty() {
            return Err("Nessun risultato web trovato".into());
        }
        Ok(results)
    }

    async fn bing_rss(&self, query: &str) -> Result<Vec<SearchResult>, String> {
        let url = format!(
            "https://www.bing.com/search?q={}&format=rss&setlang=it&cc=IT&count=6",
            urlencode(query)
        );
        let resp = self
            .http
            .get(&url)
            .header("Accept", "application/rss+xml, application/xml, text/xml")
            .send()
            .await
            .map_err(|e| format!("Bing: {}", friendly_reqwest(&e)))?;
        if !resp.status().is_success() {
            return Err(format!("Bing HTTP {}", resp.status().as_u16()));
        }
        let body = resp.text().await.map_err(|e| e.to_string())?;
        Ok(parse_bing_rss(&body))
    }

    async fn duckduckgo_api(&self, query: &str) -> Result<Vec<SearchResult>, String> {
        let url = format!(
            "https://api.duckduckgo.com/?q={}&format=json&no_html=1&skip_disambig=1",
            urlencode(query)
        );
        let resp = self
            .http
            .get(&url)
            .send()
            .await
            .map_err(|e| format!("DuckDuckGo: {}", friendly_reqwest(&e)))?;
        if !resp.status().is_success() {
            return Err(format!("DuckDuckGo HTTP {}", resp.status().as_u16()));
        }
        let raw = resp.text().await.map_err(|e| e.to_string())?;
        let val: Value = serde_json::from_str(&raw).map_err(|e| format!("DuckDuckGo JSON: {e}"))?;
        let mut out = Vec::new();
        let heading = val.get("Heading").and_then(Value::as_str).unwrap_or(query);
        let abstract_text = val
            .get("AbstractText")
            .and_then(Value::as_str)
            .unwrap_or("");
        let abstract_url = val.get("AbstractURL").and_then(Value::as_str).unwrap_or("");
        if !abstract_text.is_empty() && !abstract_url.is_empty() {
            out.push(SearchResult {
                title: heading.to_string(),
                url: abstract_url.to_string(),
                snippet: abstract_text.to_string(),
            });
        }
        if let Some(items) = val.get("RelatedTopics").and_then(Value::as_array) {
            for item in items {
                if out.len() >= 6 {
                    break;
                }
                let text = item.get("Text").and_then(Value::as_str);
                let url = item.get("FirstURL").and_then(Value::as_str);
                if let (Some(text), Some(url)) = (text, url) {
                    let (title, snippet) = match text.split_once(" - ") {
                        Some((t, s)) => (t.to_string(), s.to_string()),
                        None => (text.chars().take(70).collect(), text.to_string()),
                    };
                    out.push(SearchResult {
                        title,
                        url: url.to_string(),
                        snippet,
                    });
                }
            }
        }
        Ok(out)
    }

    /// Scarica una pagina e ne estrae il testo leggibile.
    pub async fn fetch_url_text(&self, url: &str) -> Result<String, String> {
        let parsed = reqwest::Url::parse(url).map_err(|e| format!("URL non valido: {e}"))?;
        match parsed.scheme() {
            "http" | "https" => {}
            _ => return Err("Sono ammessi solo URL http/https".into()),
        }
        let resp = self
            .http
            .get(parsed)
            .send()
            .await
            .map_err(|e| friendly_reqwest(&e))?;
        if !resp.status().is_success() {
            return Err(format!("HTTP {}", resp.status().as_u16()));
        }
        let ctype = resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        let bytes = resp.bytes().await.map_err(|e| e.to_string())?;
        let limited = &bytes[..bytes.len().min(900_000)];
        let raw = String::from_utf8_lossy(limited);
        if ctype.contains("html") || raw.trim_start().starts_with('<') {
            Ok(html_to_text(&raw, 20_000))
        } else {
            Ok(truncate(raw.trim(), 20_000))
        }
    }
}

fn push_unique(errors: &mut Vec<String>, err: String) {
    if !errors.iter().any(|e| e == &err) {
        errors.push(err);
    }
}

pub fn truncate(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max_chars).collect();
    out.push('…');
    out
}

fn friendly_reqwest(e: &reqwest::Error) -> String {
    if e.is_timeout() {
        "timeout della richiesta".into()
    } else if e.is_connect() {
        "impossibile connettersi al server".into()
    } else if e.is_body() || e.is_decode() {
        "risposta non valida dal server".into()
    } else {
        e.to_string()
    }
}

/// Estrae un messaggio d'errore leggibile dal body di una risposta.
pub fn friendly_error_body(raw: &str, status: u16) -> String {
    if let Ok(val) = serde_json::from_str::<Value>(raw.trim()) {
        let code = val
            .pointer("/error/code")
            .or_else(|| val.get("code"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let message = json_error_message(&val).unwrap_or_else(|| truncate(raw.trim(), 240));
        if code == "FREE_LIMIT" || message.contains("Free limit") {
            return format!(
                "{message}\nSuggerimento: imposta una chiave Pollinations (https://enter.pollinations.ai/keys), una GEMINI_API_KEY oppure un endpoint locale con /endpoint."
            );
        }
        if code == "UNAUTHORIZED" || status == 401 {
            return format!(
                "{message}\nSuggerimento: verifica la chiave (POLLINATIONS_API_KEY) o configura un endpoint locale con /endpoint."
            );
        }
        return message;
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        format!("HTTP {status} senza dettagli")
    } else {
        truncate(trimmed, 260)
    }
}

fn json_error_message(val: &Value) -> Option<String> {
    if let Some(err) = val.get("error") {
        if let Some(msg) = err.get("message").and_then(Value::as_str) {
            return Some(msg.to_string());
        }
        if let Some(msg) = err.as_str() {
            return Some(msg.to_string());
        }
    }
    if let Some(msg) = val.get("message").and_then(Value::as_str) {
        return Some(msg.to_string());
    }
    if val.get("success").and_then(Value::as_bool) == Some(false) && val.get("error").is_none() {
        return Some(truncate(&val.to_string(), 240));
    }
    None
}

// ----------------------------------------------------------------------
// Payload OpenAI / Gemini
// ----------------------------------------------------------------------
fn data_url_parts(url: &str) -> Option<(String, String)> {
    let rest = url.strip_prefix("data:")?;
    let (meta, data) = rest.split_once(',')?;
    let mime = meta.split(';').next().unwrap_or("image/png").to_string();
    Some((mime, data.to_string()))
}

pub fn openai_messages(messages: &[LlmMessage]) -> Vec<Value> {
    messages
        .iter()
        .map(|m| {
            if m.images.is_empty() {
                json!({ "role": m.role, "content": m.content })
            } else {
                let mut parts = vec![json!({ "type": "text", "text": m.content })];
                for img in &m.images {
                    parts.push(json!({ "type": "image_url", "image_url": { "url": img } }));
                }
                json!({ "role": m.role, "content": parts })
            }
        })
        .collect()
}

fn gemini_payload(messages: &[LlmMessage]) -> (Option<String>, Vec<Value>) {
    let mut system_parts: Vec<String> = Vec::new();
    let mut contents: Vec<Value> = Vec::new();
    for m in messages {
        if m.role == "system" {
            system_parts.push(m.content.clone());
            continue;
        }
        let role = if m.role == "assistant" {
            "model"
        } else {
            "user"
        };
        let mut parts: Vec<Value> = vec![json!({ "text": m.content })];
        for img in &m.images {
            if let Some((mime, data)) = data_url_parts(img) {
                parts.push(json!({ "inline_data": { "mime_type": mime, "data": data } }));
            }
        }
        // Gemini preferisce ruoli alternati: unisce messaggi consecutivi dello stesso ruolo.
        if let Some(last) = contents.last_mut() {
            if last.get("role").and_then(Value::as_str) == Some(role) {
                if let Some(existing) = last.get_mut("parts").and_then(Value::as_array_mut) {
                    existing.extend(parts);
                    continue;
                }
            }
        }
        contents.push(json!({ "role": role, "parts": parts }));
    }
    let system = if system_parts.is_empty() {
        None
    } else {
        Some(system_parts.join("\n\n"))
    };
    (system, contents)
}

fn openai_piece(val: &Value) -> Option<String> {
    if let Some(choices) = val.get("choices").and_then(Value::as_array) {
        if let Some(first) = choices.first() {
            if let Some(delta) = first.get("delta") {
                if let Some(text) = delta.get("content").and_then(Value::as_str) {
                    return Some(text.to_string());
                }
            }
            if let Some(text) = first.pointer("/message/content").and_then(Value::as_str) {
                return Some(text.to_string());
            }
            if let Some(text) = first.get("text").and_then(Value::as_str) {
                return Some(text.to_string());
            }
        }
    }
    None
}

fn openai_message_text(val: &Value) -> Option<String> {
    if let Some(text) = val
        .pointer("/choices/0/message/content")
        .and_then(Value::as_str)
    {
        return Some(text.to_string());
    }
    if let Some(text) = val.get("content").and_then(Value::as_str) {
        return Some(text.to_string());
    }
    None
}

fn gemini_piece(val: &Value) -> Option<String> {
    let parts = val.pointer("/candidates/0/content/parts")?.as_array()?;
    let mut out = String::new();
    for part in parts {
        if part.get("thought").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        if let Some(text) = part.get("text").and_then(Value::as_str) {
            out.push_str(text);
        }
    }
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

/// Buffer SSE a livello di byte: estrae le righe complete e restituisce i payload `data:`.
#[derive(Default)]
pub struct SseLineBuffer {
    buf: Vec<u8>,
}

impl SseLineBuffer {
    pub fn push(&mut self, chunk: &[u8]) -> Vec<String> {
        self.buf.extend_from_slice(chunk);
        let mut out = Vec::new();
        loop {
            let Some(pos) = self.buf.iter().position(|b| *b == b'\n') else {
                break;
            };
            let line: Vec<u8> = self.buf.drain(..=pos).collect();
            if let Some(data) = parse_sse_line(&line) {
                out.push(data);
            }
        }
        out
    }

    pub fn finish(&mut self) -> Vec<String> {
        let mut out = Vec::new();
        if !self.buf.is_empty() {
            let line = std::mem::take(&mut self.buf);
            if let Some(data) = parse_sse_line(&line) {
                out.push(data);
            }
        }
        out
    }
}

fn parse_sse_line(line: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(line);
    let text = text.trim_end_matches(['\r', '\n']);
    let data = text.strip_prefix("data:")?;
    let data = data.trim();
    if data.is_empty() {
        None
    } else {
        Some(data.to_string())
    }
}

// ----------------------------------------------------------------------
// Ricerca web: parsing
// ----------------------------------------------------------------------
pub fn parse_bing_rss(xml: &str) -> Vec<SearchResult> {
    static ITEM_RE: OnceLock<Regex> = OnceLock::new();
    let item_re = ITEM_RE.get_or_init(|| Regex::new(r"(?is)<item>(.*?)</item>").unwrap());
    let mut results = Vec::new();
    for cap in item_re.captures_iter(xml) {
        if results.len() >= 6 {
            break;
        }
        let item = &cap[1];
        let title = xml_tag(item, "title").unwrap_or_default();
        let link = xml_tag(item, "link").unwrap_or_default();
        let desc = xml_tag(item, "description").unwrap_or_default();
        if title.is_empty() || link.is_empty() {
            continue;
        }
        results.push(SearchResult {
            title: strip_html(&title),
            url: link,
            snippet: truncate(&strip_html(&desc), 260),
        });
    }
    results
}

fn xml_tag(xml: &str, tag: &str) -> Option<String> {
    let re = Regex::new(&format!(
        r"(?is)<{}[^>]*>(.*?)</{}>",
        regex::escape(tag),
        regex::escape(tag)
    ))
    .ok()?;
    let cap = re.captures(xml)?;
    let raw = cap[1].trim();
    let cdata = raw
        .strip_prefix("<![CDATA[")
        .and_then(|s| s.strip_suffix("]]>"))
        .unwrap_or(raw);
    Some(decode_entities(cdata))
}

pub fn decode_entities(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        let after = &rest[pos..];
        if let Some(semi) = after.find(';') {
            let entity = &after[1..semi];
            let decoded = match entity {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" | "#39" | "#x27" => Some('\''),
                "nbsp" => Some(' '),
                _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                    u32::from_str_radix(&entity[2..], 16)
                        .ok()
                        .and_then(char::from_u32)
                }
                _ if entity.starts_with('#') => {
                    entity[1..].parse::<u32>().ok().and_then(char::from_u32)
                }
                _ => None,
            };
            if let Some(ch) = decoded {
                out.push(ch);
                rest = &after[semi + 1..];
                continue;
            }
        }
        out.push('&');
        rest = &after[1..];
    }
    out.push_str(rest);
    out
}

fn strip_html(input: &str) -> String {
    static TAG_RE: OnceLock<Regex> = OnceLock::new();
    let tag_re = TAG_RE.get_or_init(|| Regex::new(r"(?s)<[^>]+>").unwrap());
    let plain = tag_re.replace_all(input, " ");
    decode_entities(&plain)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Converte una pagina HTML in testo semplice.
pub fn html_to_text(html: &str, max_chars: usize) -> String {
    static SCRIPT_RE: OnceLock<Regex> = OnceLock::new();
    static STYLE_RE: OnceLock<Regex> = OnceLock::new();
    static TAG_RE: OnceLock<Regex> = OnceLock::new();
    let script_re =
        SCRIPT_RE.get_or_init(|| Regex::new(r"(?is)<script[^>]*>.*?</script>").unwrap());
    let style_re = STYLE_RE.get_or_init(|| Regex::new(r"(?is)<style[^>]*>.*?</style>").unwrap());
    let tag_re = TAG_RE.get_or_init(|| Regex::new(r"(?s)<[^>]+>").unwrap());
    let no_script = script_re.replace_all(html, " ");
    let no_style = style_re.replace_all(&no_script, " ");
    let text = tag_re.replace_all(&no_style, "\n");
    let text = decode_entities(&text);
    let mut lines: Vec<String> = Vec::new();
    let mut blank = 0;
    for line in text.lines() {
        let clean = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if clean.is_empty() {
            blank += 1;
            if blank > 1 || lines.is_empty() {
                continue;
            }
            lines.push(String::new());
        } else {
            blank = 0;
            lines.push(clean);
        }
    }
    truncate(&lines.join("\n"), max_chars)
}

/// Percent-encoding compatibile con URL (spazi come %20).
pub fn urlencode(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 3);
    for b in input.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char)
            }
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

/// Misura la latenza e verifica il backend chat.
pub async fn probe_chat(api: &Api) -> (bool, String, String, u128) {
    let started = Instant::now();
    let req = ChatRequest {
        model: if api.endpoint.is_some() {
            api.local_model(None)
        } else {
            "openai".into()
        },
        messages: vec![LlmMessage::text("user", "Rispondi solo con: OK")],
        temperature: 0.0,
    };
    match api.complete(req).await {
        Ok(res) => (
            true,
            format!(
                "{} — risposta: {:?}",
                res.backend,
                truncate(res.text.trim(), 40)
            ),
            res.backend,
            started.elapsed().as_millis(),
        ),
        Err(err) => (
            false,
            truncate(&err.replace('\n', " "), 220),
            String::new(),
            started.elapsed().as_millis(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urlencode_basic() {
        assert_eq!(urlencode("ciao mondo!"), "ciao%20mondo%21");
    }

    #[test]
    fn sse_buffer_handles_split_chunks() {
        let mut buf = SseLineBuffer::default();
        let mut got = buf.push(b"data: {\"a\":1}\n\ndata: {\"b\"");
        assert_eq!(got, vec!["{\"a\":1}".to_string()]);
        got = buf.push(b":2}\n");
        assert_eq!(got, vec!["{\"b\":2}".to_string()]);
        assert!(buf.finish().is_empty());
    }

    #[test]
    fn bing_parsing() {
        let xml = r#"<rss><channel><item><title>Rust &amp; Cargo</title><link>https://rust-lang.org/</link><description>Test &lt;b&gt;bello&lt;/b&gt;</description></item></channel></rss>"#;
        let res = parse_bing_rss(xml);
        assert_eq!(res.len(), 1);
        assert_eq!(res[0].title, "Rust & Cargo");
        assert_eq!(res[0].snippet, "Test bello");
    }

    #[test]
    fn html_text_extraction() {
        let html = "<html><head><style>p{color:red}</style><script>alert(1)</script></head><body><h1>Titolo</h1><p>Ciao &amp; benvenuto</p></body></html>";
        let text = html_to_text(html, 1000);
        assert!(text.contains("Titolo"));
        assert!(text.contains("Ciao & benvenuto"));
        assert!(!text.contains("alert"));
    }

    #[test]
    fn openai_chunks_extraction() {
        let v: Value =
            serde_json::from_str(r#"{"choices":[{"delta":{"content":"ciao"}}]}"#).unwrap();
        assert_eq!(openai_piece(&v).as_deref(), Some("ciao"));
        let g: Value = serde_json::from_str(
            r#"{"candidates":[{"content":{"parts":[{"text":"uno "},{"text":"due"}]}}]}"#,
        )
        .unwrap();
        assert_eq!(gemini_piece(&g).as_deref(), Some("uno due"));
    }

    #[test]
    fn pk_keys_are_not_valid() {
        assert!(!is_valid_pollinations_key("pk_abc"));
        assert!(is_valid_pollinations_key("sk_abc"));
        assert!(!is_valid_pollinations_key(""));
    }
}
