//! Generazione e conversione di media: musica WAV, video, PDF, DOCX, ADXE, TTS e immagini.

use crate::net::{truncate, Api};
use crate::store::{FileBlock, GeneratedFile};
use chrono::{Local, Utc};
use serde_json::{json, Value};
use std::f64::consts::{PI, TAU};
use std::fs;
use std::path::{Path, PathBuf};

// ----------------------------------------------------------------------
// Utility file
// ----------------------------------------------------------------------
pub fn sanitize_filename(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let mut out = String::new();
    for ch in base.chars() {
        if ch.is_alphanumeric() || matches!(ch, '.' | '-' | '_' | ' ' | '(' | ')' | '+' | '&') {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    let trimmed = out.trim().trim_matches('.').trim();
    let cleaned = trimmed.replace(' ', "-");
    if cleaned.is_empty() {
        "file".into()
    } else {
        cleaned.chars().take(120).collect()
    }
}

pub fn ensure_ext(name: &str, ext: &str) -> String {
    let lower = name.to_ascii_lowercase();
    let suffix = format!(".{}", ext.to_ascii_lowercase());
    if lower.ends_with(&suffix) {
        name.to_string()
    } else {
        format!("{name}.{ext}")
    }
}

pub fn unique_path(dir: &Path, filename: &str) -> PathBuf {
    let _ = fs::create_dir_all(dir);
    let candidate = dir.join(filename);
    if !candidate.exists() {
        return candidate;
    }
    let path = Path::new(filename);
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("file");
    let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("");
    for i in 2..10_000 {
        let name = if ext.is_empty() {
            format!("{stem}-{i}")
        } else {
            format!("{stem}-{i}.{ext}")
        };
        let p = dir.join(name);
        if !p.exists() {
            return p;
        }
    }
    dir.join(format!("{stem}-{}", timestamp_slug()))
}

pub fn timestamp_slug() -> String {
    Local::now().format("%Y%m%d-%H%M%S").to_string()
}

pub fn image_url(prompt: &str, width: u32, height: u32, seed: u64) -> String {
    format!(
        "https://image.pollinations.ai/prompt/{}?model=flux&nologo=true&width={}&height={}&seed={}",
        crate::net::urlencode(prompt),
        width,
        height,
        seed
    )
}

pub fn detect_image_ext(bytes: &[u8], content_type: &str) -> &'static str {
    if bytes.starts_with(b"\x89PNG") {
        "png"
    } else if bytes.starts_with(&[0xFF, 0xD8]) {
        "jpg"
    } else if bytes.len() > 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        "webp"
    } else if bytes.starts_with(b"GIF8") {
        "gif"
    } else if content_type.contains("png") {
        "png"
    } else if content_type.contains("webp") {
        "webp"
    } else {
        "jpg"
    }
}

pub fn detect_audio_ext(bytes: &[u8], content_type: &str) -> &'static str {
    if bytes.starts_with(b"RIFF") {
        "wav"
    } else if bytes.starts_with(b"OggS") {
        "ogg"
    } else if bytes.starts_with(b"fLaC") {
        "flac"
    } else if content_type.contains("wav") {
        "wav"
    } else {
        "mp3"
    }
}

// ----------------------------------------------------------------------
// Musica: sintetizzatore WAV (porta di synthesizeMusicWav del sito)
// ----------------------------------------------------------------------
#[derive(Clone, Debug)]
pub struct MusicNote {
    pub freq: f64,
    pub start: f64,
    pub dur: f64,
    pub wave: String,
}

#[derive(Clone, Debug)]
pub struct MusicSpec {
    pub title: Option<String>,
    pub bpm: f64,
    pub notes: Vec<MusicNote>,
}

impl Default for MusicSpec {
    fn default() -> Self {
        Self {
            title: None,
            bpm: 110.0,
            notes: vec![
                MusicNote {
                    freq: 261.63,
                    start: 0.0,
                    dur: 1.0,
                    wave: "sine".into(),
                },
                MusicNote {
                    freq: 329.63,
                    start: 1.0,
                    dur: 1.0,
                    wave: "sine".into(),
                },
                MusicNote {
                    freq: 392.00,
                    start: 2.0,
                    dur: 1.0,
                    wave: "sine".into(),
                },
                MusicNote {
                    freq: 523.25,
                    start: 3.0,
                    dur: 1.0,
                    wave: "sine".into(),
                },
                MusicNote {
                    freq: 440.00,
                    start: 4.0,
                    dur: 1.0,
                    wave: "sine".into(),
                },
                MusicNote {
                    freq: 392.00,
                    start: 5.0,
                    dur: 1.0,
                    wave: "sine".into(),
                },
                MusicNote {
                    freq: 329.63,
                    start: 6.0,
                    dur: 1.0,
                    wave: "sine".into(),
                },
                MusicNote {
                    freq: 261.63,
                    start: 7.0,
                    dur: 1.5,
                    wave: "sine".into(),
                },
            ],
        }
    }
}

fn json_f64(v: Option<&Value>, default: f64) -> f64 {
    match v {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(default),
        Some(Value::String(s)) => s.trim().parse::<f64>().unwrap_or(default),
        _ => default,
    }
}

pub fn parse_music_spec(text: &str) -> MusicSpec {
    let mut fallback = MusicSpec::default();
    let cleaned = text
        .trim()
        .trim_start_matches("```json")
        .trim_start_matches("```")
        .trim_end_matches("```")
        .trim();
    let start = cleaned.find('{');
    let end = cleaned.rfind('}');
    let json_text = match (start, end) {
        (Some(s), Some(e)) if e > s => &cleaned[s..=e],
        _ => return fallback,
    };
    let Ok(val) = serde_json::from_str::<Value>(json_text) else {
        return fallback;
    };
    if let Some(title) = val.get("title").and_then(Value::as_str) {
        let t = title.trim();
        if !t.is_empty() {
            fallback.title = Some(truncate(t, 80));
        }
    }
    fallback.bpm = json_f64(val.get("bpm"), 110.0).clamp(60.0, 180.0);
    if let Some(arr) = val.get("notes").and_then(Value::as_array) {
        let mut notes = Vec::new();
        for item in arr.iter().take(64) {
            let freq = json_f64(item.get("freq"), 440.0).clamp(55.0, 2000.0);
            let start = json_f64(item.get("start"), 0.0).max(0.0).min(64.0);
            let dur = json_f64(item.get("dur"), 0.5).max(0.1).min(16.0);
            let wave = item
                .get("wave")
                .and_then(Value::as_str)
                .unwrap_or("sine")
                .to_ascii_lowercase();
            let wave = match wave.as_str() {
                "triangle" | "sawtooth" | "square" => wave,
                _ => "sine".into(),
            };
            notes.push(MusicNote {
                freq,
                start,
                dur,
                wave,
            });
        }
        if !notes.is_empty() {
            fallback.notes = notes;
        }
    }
    fallback
}

fn wave_sample(wave: &str, phase: f64) -> f64 {
    match wave {
        "triangle" => (2.0 / PI) * phase.sin().asin(),
        "sawtooth" => 2.0 * ((phase / TAU).rem_euclid(1.0)) - 1.0,
        "square" => {
            if phase.sin() >= 0.0 {
                1.0
            } else {
                -1.0
            }
        }
        _ => phase.sin(),
    }
}

/// Sintetizza una traccia mono 16-bit a 22050 Hz e restituisce un file WAV completo.
pub fn synthesize_music_wav(spec: &MusicSpec) -> Vec<u8> {
    let bpm = spec.bpm.clamp(60.0, 180.0);
    let beat_dur = 60.0 / bpm;
    let notes: Vec<MusicNote> = if spec.notes.is_empty() {
        MusicSpec::default().notes
    } else {
        spec.notes.clone()
    };
    let max_end = notes
        .iter()
        .map(|n| (n.start + n.dur) * beat_dur)
        .fold(0.0_f64, f64::max)
        .max(4.0);
    let total_sec = (max_end + 0.5).ceil().clamp(4.0, 16.0);
    let sr: u32 = 22050;
    let total_samples = (total_sec * sr as f64).round() as usize;
    let mut buf = vec![0.0_f64; total_samples];

    for note in &notes {
        let t0 = (note.start * beat_dur).max(0.0);
        if t0 >= total_sec {
            continue;
        }
        let dur = (note.dur * beat_dur).max(0.1);
        let freq = note.freq.clamp(55.0, 2000.0);
        let start_i = (t0 * sr as f64).floor() as usize;
        let end_t = (t0 + dur).min(total_sec);
        let end_i = ((end_t * sr as f64).ceil() as usize).min(total_samples);
        let attack_end = t0 + 0.03_f64.min(dur);
        let decay_span = ((t0 + dur) - attack_end).max(1e-6);
        for i in start_i..end_i {
            let t = i as f64 / sr as f64;
            if t < t0 || t >= end_t {
                continue;
            }
            let gain = if t < attack_end {
                0.001 * (0.18_f64 / 0.001).powf((t - t0) / 0.03_f64.min(dur))
            } else {
                0.18 * (0.001_f64 / 0.18).powf(((t - attack_end) / decay_span).min(1.0))
            };
            let phase = TAU * freq * (t - t0);
            buf[i] += wave_sample(&note.wave, phase) * gain;
        }
    }

    let pcm_len = total_samples * 2;
    let mut wav = Vec::with_capacity(44 + pcm_len);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&((36 + pcm_len) as u32).to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&sr.to_le_bytes());
    wav.extend_from_slice(&(sr * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&(pcm_len as u32).to_le_bytes());
    for sample in buf {
        let s = sample.clamp(-1.0, 1.0);
        let v = if s < 0.0 {
            (s * 32768.0) as i16
        } else {
            (s * 32767.0) as i16
        };
        wav.extend_from_slice(&v.to_le_bytes());
    }
    wav
}

// ----------------------------------------------------------------------
// TTS
// ----------------------------------------------------------------------
pub fn clean_tts_text(text: &str) -> String {
    let stripped: String = text
        .chars()
        .map(|c| if "*_`#>[]()".contains(c) { ' ' } else { c })
        .collect();
    stripped.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn build_tts_chunks(text: &str, max_len: usize) -> Vec<String> {
    let clean = clean_tts_text(text);
    if clean.is_empty() {
        return Vec::new();
    }
    let mut chunks = Vec::new();
    let mut cur = String::new();
    for word in clean.split(' ') {
        let candidate_len = if cur.is_empty() {
            word.chars().count()
        } else {
            cur.chars().count() + 1 + word.chars().count()
        };
        if candidate_len > max_len {
            if !cur.is_empty() {
                chunks.push(cur.trim().to_string());
            }
            cur = word.chars().take(max_len).collect();
        } else {
            if !cur.is_empty() {
                cur.push(' ');
            }
            cur.push_str(word);
        }
    }
    if !cur.trim().is_empty() {
        chunks.push(cur.trim().to_string());
    }
    chunks
}

/// Codice lingua per i motori TTS (auto -> italiano, come sul sito).
pub fn tts_lang_code(setting: &str, sample: &str) -> String {
    match setting.trim().to_ascii_lowercase().as_str() {
        "it" | "en" | "es" | "fr" | "de" | "pt" | "ja" => setting.trim().to_ascii_lowercase(),
        _ => {
            let lower = format!(" {} ", sample.to_lowercase());
            if lower.contains(" the ") || lower.contains(" and ") || lower.contains(" you ") {
                "en".into()
            } else if lower.contains(" el ") || lower.contains(" los ") || lower.contains(" que ") {
                "es".into()
            } else {
                "it".into()
            }
        }
    }
}

/// Sintetizza voce: prova Pollinations (con chiave) e ripiega su Google Translate TTS.
pub async fn synthesize_speech(
    api: &Api,
    model: &str,
    voice: &str,
    text: &str,
    lang_setting: &str,
) -> Result<(Vec<u8>, String, String), String> {
    let clean = truncate(&clean_tts_text(text), 1800);
    if clean.is_empty() {
        return Err("Nessun testo da sintetizzare".into());
    }
    let mut errors: Vec<String> = Vec::new();
    if api.has_pollinations_key() {
        match api.tts_pollinations(model, voice, &clean).await {
            Ok(bytes) => {
                let ext = detect_audio_ext(&bytes, "audio/mpeg").to_string();
                return Ok((bytes, ext, format!("Pollinations · {model}")));
            }
            Err(err) => errors.push(err),
        }
        // Fallback GET legacy di gen.pollinations.ai
        if let Some(key) = api.auth_bearer() {
            let url = format!(
                "{}?model={}&voice={}",
                format!(
                    "{}{}",
                    crate::net::POLLINATIONS_AUDIO_LEGACY,
                    crate::net::urlencode(&clean.chars().take(1000).collect::<String>())
                ),
                crate::net::urlencode(model),
                crate::net::urlencode(voice)
            );
            if let Ok(resp) = api.http.get(&url).bearer_auth(key).send().await {
                let status = resp.status();
                let ctype = resp
                    .headers()
                    .get("content-type")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("")
                    .to_string();
                if status.is_success() && ctype.contains("audio") {
                    if let Ok(bytes) = resp.bytes().await {
                        let bytes = bytes.to_vec();
                        let ext = detect_audio_ext(&bytes, &ctype).to_string();
                        return Ok((bytes, ext, format!("Pollinations · {model}")));
                    }
                }
            }
        }
    }
    let lang = tts_lang_code(lang_setting, &clean);
    let chunks = build_tts_chunks(&clean, 180);
    match api.tts_google(&lang, &chunks).await {
        Ok(bytes) => {
            let ext = detect_audio_ext(&bytes, "audio/mpeg").to_string();
            Ok((bytes, ext, "Google Translate TTS".into()))
        }
        Err(err) => {
            errors.push(err);
            Err(format!("TTS non riuscito: {}", errors.join("; ")))
        }
    }
}

// ----------------------------------------------------------------------
// Video: frame + ffmpeg (fallback slideshow HTML)
// ----------------------------------------------------------------------
pub fn slideshow_html(frames: &[String], prompt: &str) -> String {
    let escaped = html_escape(prompt);
    let mut imgs = String::new();
    for (i, src) in frames.iter().enumerate() {
        imgs.push_str(&format!(
            r#"<img class="slide s{i}" src="{}" alt="frame {}">"#,
            html_escape(src),
            i + 1
        ));
    }
    let n = frames.len().max(1);
    let step = 100.0 / n as f64;
    let mut css = String::new();
    for i in 0..frames.len() {
        css.push_str(&format!(
            "@keyframes k{i}{{0%,{pct}%{{opacity:1;transform:scale(1.06)}}{next}%,100%{{opacity:0;transform:scale(1)}}}}.s{i}{{animation:k{i} {total}s infinite;}}\n",
            i = i,
            pct = step as i32,
            next = (step.ceil().min(100.0)) as i32,
            total = frames.len() as f64 * 2.4
        ));
    }
    format!(
        r#"<!DOCTYPE html>
<html lang="it"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>Skola Qyal · video</title>
<style>
body{{margin:0;background:#0b080d;color:#f2edf4;font-family:system-ui,sans-serif;display:grid;place-items:center;min-height:100vh}}
.stage{{position:relative;width:min(92vw,960px);aspect-ratio:16/9;border-radius:28px;overflow:hidden;background:#1b151f;box-shadow:0 30px 90px rgba(0,0,0,.55)}}
.slide{{position:absolute;inset:0;width:100%;height:100%;object-fit:cover;opacity:0}}
.cap{{position:fixed;bottom:22px;left:0;right:0;text-align:center;color:#d0c5d3;font-size:14px;padding:0 16px}}
{css}
</style></head><body>
<div class="stage">{imgs}</div>
<div class="cap">{escaped}</div>
</body></html>"#,
        css = css,
        imgs = imgs,
        escaped = escaped
    )
}

pub fn html_escape(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Unisce i frame in un MP4 con ffmpeg; se ffmpeg manca o fallisce crea uno slideshow HTML.
pub async fn build_video(
    frame_paths: &[PathBuf],
    out_dir: &Path,
    base_name: &str,
    prompt: &str,
) -> Result<(PathBuf, String), String> {
    if frame_paths.is_empty() {
        return Err("Nessun frame disponibile per il video".into());
    }
    let mp4_path = out_dir.join(format!("{base_name}.mp4"));
    let ffmpeg_ok = match which("ffmpeg") {
        Some(_) => {
            let mut cmd = tokio::process::Command::new("ffmpeg");
            cmd.arg("-y")
                .arg("-hide_banner")
                .arg("-loglevel")
                .arg("error");
            for f in frame_paths {
                cmd.arg("-loop")
                    .arg("1")
                    .arg("-t")
                    .arg("2.4")
                    .arg("-i")
                    .arg(f);
            }
            let n = frame_paths.len();
            let mut filter = String::new();
            for i in 0..n {
                filter.push_str(&format!(
                    "[{i}:v]scale=1280:720:force_original_aspect_ratio=decrease,pad=1280:720:(ow-iw)/2:(oh-ih)/2:color=0x0b080d,format=yuv420p[v{i}];"
                ));
            }
            for i in 0..n {
                filter.push_str(&format!("[v{i}]"));
            }
            filter.push_str(&format!("concat=n={n}:v=1:a=0[v]"));
            cmd.arg("-filter_complex").arg(filter);
            cmd.arg("-map").arg("[v]").arg("-r").arg("24");
            cmd.arg("-c:v")
                .arg("libx264")
                .arg("-preset")
                .arg("veryfast")
                .arg("-crf")
                .arg("23");
            cmd.arg("-pix_fmt")
                .arg("yuv420p")
                .arg("-movflags")
                .arg("+faststart")
                .arg("-an");
            cmd.arg(&mp4_path);
            cmd.kill_on_drop(true);
            match tokio::time::timeout(std::time::Duration::from_secs(120), cmd.output()).await {
                Ok(Ok(out)) if out.status.success() && mp4_path.exists() => true,
                _ => false,
            }
        }
        None => false,
    };

    if ffmpeg_ok {
        return Ok((mp4_path, "ffmpeg · MP4".into()));
    }
    let _ = fs::remove_file(&mp4_path);
    let names: Vec<String> = frame_paths
        .iter()
        .filter_map(|p| p.file_name().and_then(|s| s.to_str()).map(str::to_string))
        .collect();
    let html_path = out_dir.join(format!("{base_name}.html"));
    let html = slideshow_html(&names, prompt);
    fs::write(&html_path, html).map_err(|e| format!("salvo slideshow: {e}"))?;
    Ok((
        html_path,
        "slideshow HTML (ffmpeg non disponibile o non riuscito)".into(),
    ))
}

/// Cerca un eseguibile nel PATH.
pub fn which(bin: &str) -> Option<PathBuf> {
    let paths = std::env::var_os("PATH")?;
    let exts: Vec<String> = if cfg!(windows) {
        std::env::var("PATHEXT")
            .unwrap_or_else(|_| ".EXE;.CMD;.BAT".into())
            .split(';')
            .map(str::to_string)
            .collect()
    } else {
        vec![String::new()]
    };
    for dir in std::env::split_paths(&paths) {
        let direct = dir.join(bin);
        if direct.is_file() {
            return Some(direct);
        }
        if cfg!(windows) {
            for ext in &exts {
                let p = dir.join(format!("{bin}{ext}"));
                if p.is_file() {
                    return Some(p);
                }
            }
        }
    }
    None
}

// ----------------------------------------------------------------------
// PDF (generatore minimale senza dipendenze esterne)
// ----------------------------------------------------------------------
fn pdf_escape(input: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for ch in input.chars() {
        let mapped: Option<u8> = match ch {
            '\\' => {
                out.extend_from_slice(b"\\\\");
                continue;
            }
            '(' => {
                out.extend_from_slice(b"\\(");
                continue;
            }
            ')' => {
                out.extend_from_slice(b"\\)");
                continue;
            }
            '€' => Some(0x80),
            '’' => Some(0x92),
            '‘' => Some(0x91),
            '“' => Some(0x93),
            '”' => Some(0x94),
            '–' => Some(0x96),
            '—' => Some(0x97),
            '…' => Some(0x85),
            c if (c as u32) >= 32 && (c as u32) <= 126 => Some(c as u8),
            c if (c as u32) >= 160 && (c as u32) <= 255 => Some(c as u8),
            _ => Some(b'?'),
        };
        if let Some(b) = mapped {
            out.push(b);
        } else {
            out.extend_from_slice(b"?");
        }
    }
    out
}

fn strip_md_line(line: &str) -> String {
    let mut s = line.trim_end().to_string();
    while s.starts_with('#') {
        s.remove(0);
    }
    let s = s.trim_start().to_string();
    let s = s.replace("**", "").replace("__", "").replace('`', "");
    if let Some(rest) = s.strip_prefix("- ").or_else(|| s.strip_prefix("* ")) {
        return format!("• {}", rest);
    }
    s
}

fn wrap_text(line: &str, width: usize) -> Vec<String> {
    if line.trim().is_empty() {
        return vec![String::new()];
    }
    let mut out = Vec::new();
    let mut cur = String::new();
    for word in line.split_whitespace() {
        let wlen = word.chars().count();
        let add = if cur.is_empty() { wlen } else { wlen + 1 };
        if cur.chars().count() + add > width && !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
            if wlen > width {
                let mut rest: Vec<char> = word.chars().collect();
                while rest.len() > width {
                    out.push(rest.drain(..width).collect());
                }
                cur = rest.into_iter().collect();
            } else {
                cur.push_str(word);
            }
        } else {
            if !cur.is_empty() {
                cur.push(' ');
            }
            cur.push_str(word);
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    if out.is_empty() {
        out.push(String::new());
    }
    out
}

/// Genera un PDF A4 valido con titolo e testo (Helvetica, più pagine).
pub fn generate_pdf(title: &str, content: &str) -> Vec<u8> {
    const WIDTH: usize = 90;
    const PAGE_HEIGHT: f64 = 842.0;
    const TOP: f64 = 792.0;
    const BOTTOM: f64 = 56.0;
    const LINE_H: f64 = 15.0;

    #[derive(Clone)]
    struct PdfLine {
        y: f64,
        font: &'static str,
        size: f64,
        text: String,
    }
    let mut pages: Vec<Vec<PdfLine>> = Vec::new();
    let mut current: Vec<PdfLine> = Vec::new();
    let mut y = TOP;

    let title_clean = strip_md_line(title);
    if !title_clean.trim().is_empty() {
        for tl in wrap_text(&title_clean, 58).into_iter().take(3) {
            current.push(PdfLine {
                y,
                font: "F2",
                size: 18.0,
                text: tl,
            });
            y -= 24.0;
        }
        y -= 10.0;
    }
    for raw_line in content.lines() {
        let clean = strip_md_line(raw_line);
        for wrapped in wrap_text(&clean, WIDTH) {
            if y < BOTTOM {
                pages.push(std::mem::take(&mut current));
                y = TOP;
            }
            current.push(PdfLine {
                y,
                font: "F1",
                size: 11.0,
                text: wrapped,
            });
            y -= LINE_H;
        }
    }
    if !current.is_empty() || pages.is_empty() {
        pages.push(current);
    }

    let page_count = pages.len();
    // Oggetti: 1 Catalog, 2 Pages, 3 Font F1, 4 Font F2, poi coppie Page/Content.
    let mut objects: Vec<Vec<u8>> = Vec::new();
    objects.push(b"<< /Type /Catalog /Pages 2 0 R >>".to_vec());
    let kids: Vec<String> = (0..page_count)
        .map(|i| format!("{} 0 R", 5 + i * 2))
        .collect();
    objects.push(
        format!(
            "<< /Type /Pages /Kids [{}] /Count {} >>",
            kids.join(" "),
            page_count
        )
        .into_bytes(),
    );
    objects.push(
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>"
            .to_vec(),
    );
    objects.push(
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold /Encoding /WinAnsiEncoding >>"
            .to_vec(),
    );

    for (i, lines) in pages.iter().enumerate() {
        let page_obj_num = 5 + i * 2;
        let content_obj_num = page_obj_num + 1;
        let page = format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 {}] /Resources << /Font << /F1 3 0 R /F2 4 0 R >> >> /Contents {} 0 R >>",
            PAGE_HEIGHT, content_obj_num
        );
        objects.push(page.into_bytes());
        let mut stream: Vec<u8> = Vec::new();
        stream.extend_from_slice(b"BT\n");
        for line in lines {
            stream.extend_from_slice(
                format!(
                    "/{} {} Tf\n1 0 0 1 48 {:.2} Tm\n(",
                    line.font, line.size, line.y
                )
                .as_bytes(),
            );
            stream.extend_from_slice(&pdf_escape(&line.text));
            stream.extend_from_slice(b") Tj\n");
        }
        if lines.is_empty() {
            stream.extend_from_slice(b"/F1 11 Tf\n1 0 0 1 48 792 Tm\n() Tj\n");
        }
        stream.extend_from_slice(b"ET\n");
        let mut content_obj = format!("<< /Length {} >>\nstream\n", stream.len()).into_bytes();
        content_obj.extend_from_slice(&stream);
        content_obj.extend_from_slice(b"endstream");
        objects.push(content_obj);
    }

    let mut pdf: Vec<u8> = Vec::new();
    pdf.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");
    let mut offsets: Vec<usize> = Vec::new();
    for (i, obj) in objects.iter().enumerate() {
        offsets.push(pdf.len());
        pdf.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
        pdf.extend_from_slice(obj);
        pdf.extend_from_slice(b"\nendobj\n");
    }
    let xref_pos = pdf.len();
    pdf.extend_from_slice(format!("xref\n0 {}\n", objects.len() + 1).as_bytes());
    pdf.extend_from_slice(b"0000000000 65535 f \n");
    for off in &offsets {
        pdf.extend_from_slice(format!("{:010} 00000 n \n", off).as_bytes());
    }
    pdf.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{}\n%%EOF\n",
            objects.len() + 1,
            xref_pos
        )
        .as_bytes(),
    );
    pdf
}

// ----------------------------------------------------------------------
// DOCX (ZIP minimale con OOXML)
// ----------------------------------------------------------------------
fn crc32(data: &[u8]) -> u32 {
    let mut table = [0u32; 256];
    for (i, slot) in table.iter_mut().enumerate() {
        let mut c = i as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 {
                0xEDB8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
        }
        *slot = c;
    }
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc = table[((crc ^ b as u32) & 0xFF) as usize] ^ (crc >> 8);
    }
    crc ^ 0xFFFF_FFFF
}

fn xml_escape(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// Crea un archivio ZIP (metodo stored) con le entry indicate.
pub fn make_stored_zip(entries: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::new();
    let mut central: Vec<u8> = Vec::new();
    let (dos_time, dos_date) = (0u16, 0x2D21u16); // data fissa valida (2022-09-01)
    for (name, data) in entries {
        let offset = out.len() as u32;
        let crc = crc32(data);
        let name_bytes = name.as_bytes();
        let size = data.len() as u32;
        // Local file header
        out.extend_from_slice(&0x0403_4B50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0x0800u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&dos_time.to_le_bytes());
        out.extend_from_slice(&dos_date.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(data);
        // Central directory header
        central.extend_from_slice(&0x0201_4B50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0x0800u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&dos_time.to_le_bytes());
        central.extend_from_slice(&dos_date.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name_bytes);
    }
    let central_offset = out.len() as u32;
    let central_size = central.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4B50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&central_size.to_le_bytes());
    out.extend_from_slice(&central_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

/// Genera un DOCX valido (Word/OOXML) con titolo e paragrafi.
pub fn generate_docx(title: &str, content: &str) -> Vec<u8> {
    let mut document = String::new();
    document.push_str(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#);
    document.push_str(r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>"#);
    let t = strip_md_line(title);
    if !t.trim().is_empty() {
        document.push_str(&format!(
            r#"<w:p><w:pPr><w:spacing w:after="240"/></w:pPr><w:r><w:rPr><w:b/><w:sz w:val="36"/></w:rPr><w:t xml:space="preserve">{}</w:t></w:r></w:p>"#,
            xml_escape(&t)
        ));
    }
    for raw in content.lines() {
        let line = strip_md_line(raw);
        if line.trim().is_empty() {
            document.push_str("<w:p/>");
            continue;
        }
        document.push_str(&format!(
            r#"<w:p><w:r><w:rPr><w:sz w:val="22"/></w:rPr><w:t xml:space="preserve">{}</w:t></w:r></w:p>"#,
            xml_escape(&line)
        ));
    }
    document.push_str(r#"<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1134" w:right="1134" w:bottom="1134" w:left="1134"/></w:sectPr></w:body></w:document>"#);

    let content_types = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/docProps/core.xml" ContentType="application/vnd.openxmlformats-package.core-properties+xml"/><Override PartName="/docProps/app.xml" ContentType="application/vnd.openxmlformats-officedocument.extended-properties+xml"/></Types>"#;
    let rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/><Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/extended-properties" Target="docProps/app.xml"/></Relationships>"#;
    let doc_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"></Relationships>"#;
    let now = Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
    let core = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:dcterms="http://purl.org/dc/terms/" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"><dc:title>{}</dc:title><dc:creator>Skola Qyal</dc:creator><cp:lastModifiedBy>Skola Qyal</cp:lastModifiedBy><dcterms:created xsi:type="dcterms:W3CDTF">{}</dcterms:created><dcterms:modified xsi:type="dcterms:W3CDTF">{}</dcterms:modified></cp:coreProperties>"#,
        xml_escape(&t),
        now,
        now
    );
    let app = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/extended-properties"><Application>Skola Qyal</Application></Properties>"#;

    make_stored_zip(&[
        ("[Content_Types].xml", content_types.as_bytes().to_vec()),
        ("_rels/.rels", rels.as_bytes().to_vec()),
        ("word/document.xml", document.into_bytes()),
        ("word/_rels/document.xml.rels", doc_rels.as_bytes().to_vec()),
        ("docProps/core.xml", core.into_bytes()),
        ("docProps/app.xml", app.as_bytes().to_vec()),
    ])
}

/// Payload .adxe compatibile con Aura Docs (come sul sito).
pub fn build_adxe_payload(filename: &str, content: &str) -> Value {
    let title = filename.trim_end_matches(".adxe");
    let blocks: Vec<Value> = content
        .lines()
        .map(|line| {
            let line = line.trim();
            if line.is_empty() {
                json!({ "type": "blank" })
            } else {
                json!({ "type": "paragraph", "text": line, "inline": [{ "t": "text", "text": line }] })
            }
        })
        .collect();
    json!({
        "adx_format": "adxe",
        "adx_version": 1,
        "meta": {
            "title": title,
            "exported_at": Utc::now().to_rfc3339(),
            "exported_by": "skola-qyal",
            "font_family": "Poppins",
            "font_size": "16px",
            "app": "Aura Docs",
            "app_url": "https://docs.aurastudioitalia.it"
        },
        "content_md": content,
        "content_blocks": blocks
    })
}

/// Salva un blocco [FILE:ext:nome] nella cartella output, convertendo pdf/docx/adxe.
pub fn save_file_block(block: &FileBlock, out_dir: &Path) -> Result<GeneratedFile, String> {
    fs::create_dir_all(out_dir).map_err(|e| format!("creo {}: {e}", out_dir.display()))?;
    let ext = if block.ext.is_empty() {
        "txt".to_string()
    } else {
        block.ext.to_ascii_lowercase()
    };
    let desired = sanitize_filename(&ensure_ext(&block.filename, &ext));
    let path = unique_path(out_dir, &desired);
    let final_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(&desired)
        .to_string();
    let title = block
        .filename
        .rsplit_once('.')
        .map(|(t, _)| t.to_string())
        .unwrap_or_else(|| block.filename.clone());
    let bytes: Vec<u8> = match ext.as_str() {
        "txt" | "md" | "csv" | "json" | "html" | "css" | "js" | "ts" | "rs" | "py" | "toml"
        | "yaml" | "yml" | "xml" | "sh" | "sql" | "log" => block.content.as_bytes().to_vec(),
        "pdf" => generate_pdf(&title, &block.content),
        "docx" => generate_docx(&title, &block.content),
        "adxe" => serde_json::to_vec_pretty(&build_adxe_payload(&final_name, &block.content))
            .map_err(|e| e.to_string())?,
        _ => block.content.as_bytes().to_vec(),
    };
    fs::write(&path, bytes).map_err(|e| format!("scrivo {}: {e}", path.display()))?;
    Ok(GeneratedFile {
        name: final_name,
        ext,
        path: path.display().to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_is_valid_and_not_silent() {
        let spec = parse_music_spec(
            r#"{"title":"Test","bpm":120,"notes":[{"freq":440,"start":0,"dur":1,"wave":"triangle"},{"freq":523.25,"start":1,"dur":1,"wave":"square"}]}"#,
        );
        assert_eq!(spec.title.as_deref(), Some("Test"));
        let wav = synthesize_music_wav(&spec);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        let data_len = u32::from_le_bytes([wav[40], wav[41], wav[42], wav[43]]) as usize;
        assert!(data_len > 44);
        let samples: Vec<i16> = wav[44..]
            .chunks_exact(2)
            .map(|c| i16::from_le_bytes([c[0], c[1]]))
            .collect();
        assert!(
            samples.iter().any(|s| s.unsigned_abs() > 1000),
            "audio silenzioso"
        );
    }

    #[test]
    fn tts_chunks_respect_limit() {
        let text = "parola ".repeat(80);
        let chunks = build_tts_chunks(&text, 100);
        assert!(chunks.len() > 1);
        assert!(chunks.iter().all(|c| c.chars().count() <= 100));
    }

    #[test]
    fn pdf_has_structure() {
        let pdf = generate_pdf(
            "Titolo di prova",
            "# Sezione\n\nCiao àèìòù mondo.\n- punto uno\n- punto due",
        );
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.starts_with("%PDF-1.4"));
        assert!(text.contains("trailer"));
        assert!(text.contains("%%EOF"));
        assert!(text.contains("xref"));
    }

    #[test]
    fn docx_zip_magic_and_crc() {
        let docx = generate_docx("Titolo", "Ciao & <mondo>");
        assert_eq!(&docx[0..4], b"PK\x03\x04");
        // Deve contenere la fine del central directory
        assert!(docx.windows(4).any(|w| w == b"PK\x05\x06"));
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn sanitize_names() {
        assert_eq!(sanitize_filename("../../etc/passwd"), "passwd");
        assert_eq!(ensure_ext("report", "pdf"), "report.pdf");
        assert_eq!(ensure_ext("report.PDF", "pdf"), "report.PDF");
    }
}
