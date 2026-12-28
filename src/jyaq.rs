//! Jyaq: il router fusion di Skola. Sceglie il modello e il livello di ragionamento
//! per ogni richiesta, come fa il sito, con un router locale e uno LLM opzionale.

use crate::net::{Api, ChatRequest, LlmMessage};
use crate::store::{Config, MemoryEntry};
use serde::Deserialize;
use std::path::Path;
use std::time::Duration;

#[derive(Clone, Copy, Debug)]
pub struct Candidate {
    pub id: &'static str,
    pub label: &'static str,
    pub provider: &'static str,
    pub voice: &'static str,
}

pub const TEXT_CANDIDATES: &[Candidate] = &[
    Candidate {
        id: "openai/gpt-6-luna",
        label: "GPT 6 Luna",
        provider: "openai.com",
        voice: "",
    },
    Candidate {
        id: "openai/gpt-5.4-nano",
        label: "GPT 5.4 Nano",
        provider: "openai.com",
        voice: "",
    },
    Candidate {
        id: "openai/gpt-5.4-mini",
        label: "GPT 5.4 Mini",
        provider: "openai.com",
        voice: "",
    },
    Candidate {
        id: "openai/gpt-6.3-astra",
        label: "GPT 6.3 Astra",
        provider: "openai.com",
        voice: "",
    },
    Candidate {
        id: "openai/gpt-6.2-sol",
        label: "GPT 6.2 Sol",
        provider: "openai.com",
        voice: "",
    },
    Candidate {
        id: "openai/gpt-5.3-codex",
        label: "GPT 5.3 Codex",
        provider: "openai.com",
        voice: "",
    },
    Candidate {
        id: "openai/gpt-oss-20b",
        label: "GPT-OSS 20B",
        provider: "openai.com",
        voice: "",
    },
    Candidate {
        id: "anthropic/claude-sonnet-5.6",
        label: "Claude Sonnet 5.6",
        provider: "anthropic.com",
        voice: "",
    },
    Candidate {
        id: "anthropic/claude-opus-5.6",
        label: "Claude Opus 5.6",
        provider: "anthropic.com",
        voice: "",
    },
    Candidate {
        id: "anthropic/claude-haiku-5.5",
        label: "Claude Haiku 5.5",
        provider: "anthropic.com",
        voice: "",
    },
    Candidate {
        id: "anthropic/claude-sonnet-5.5",
        label: "Claude Sonnet 5.5",
        provider: "anthropic.com",
        voice: "",
    },
    Candidate {
        id: "community/AkshayCoder48/claude-sonnet-5",
        label: "Claude Sonnet 5 (Free)",
        provider: "anthropic.com",
        voice: "",
    },
    Candidate {
        id: "community/AkshayCoder48/claude-opus-5",
        label: "Claude Opus 5 (Free)",
        provider: "anthropic.com",
        voice: "",
    },
    Candidate {
        id: "deepseek/deepseek-v4.1-flash-1017",
        label: "DeepSeek V4.1 Flash",
        provider: "deepseek.com",
        voice: "",
    },
    Candidate {
        id: "deepseek/deepseek-v4.1-flash-1214",
        label: "DeepSeek V4.1 Flash 1214",
        provider: "deepseek.com",
        voice: "",
    },
    Candidate {
        id: "deepseek/deepseek-v4-flash-vision-exp",
        label: "DeepSeek V4 Flash Vision Exp",
        provider: "deepseek.com",
        voice: "",
    },
    Candidate {
        id: "deepseek/deepseek-v4-pro",
        label: "DeepSeek V4 Pro 0813",
        provider: "deepseek.com",
        voice: "",
    },
    Candidate {
        id: "mistralai/mistral-large-4",
        label: "Mistral Large 4",
        provider: "mistral.ai",
        voice: "",
    },
    Candidate {
        id: "mistralai/mistral-large-3",
        label: "Mistral Large 3",
        provider: "mistral.ai",
        voice: "",
    },
    Candidate {
        id: "mistralai/mistral-small-4",
        label: "Mistral Small 4",
        provider: "mistral.ai",
        voice: "",
    },
    Candidate {
        id: "mistralai/mistral-small-3.2",
        label: "Mistral Small 3.2",
        provider: "mistral.ai",
        voice: "",
    },
    Candidate {
        id: "mistralai/mistral-5-flash",
        label: "Mistral 5 Flash",
        provider: "mistral.ai",
        voice: "",
    },
    Candidate {
        id: "mistralai/mistral-5-nano",
        label: "Mistral 5 Nano",
        provider: "mistral.ai",
        voice: "",
    },
    Candidate {
        id: "x-ai/grok-4.7",
        label: "Grok 4.7",
        provider: "x.ai",
        voice: "",
    },
    Candidate {
        id: "x-ai/grok-4.6",
        label: "Grok 4.6",
        provider: "x.ai",
        voice: "",
    },
    Candidate {
        id: "x-ai/grok-4.20",
        label: "Grok 4.20",
        provider: "x.ai",
        voice: "",
    },
    Candidate {
        id: "x-ai/grok-4.3",
        label: "Grok 4.3",
        provider: "x.ai",
        voice: "",
    },
    Candidate {
        id: "moonshotai/kimi-k3.1-pro",
        label: "Kimi K3.1 Pro",
        provider: "moonshot.ai",
        voice: "",
    },
    Candidate {
        id: "moonshotai/kimi-k3.1-pro-highspeed",
        label: "Kimi K3.1 Pro Highspeed",
        provider: "moonshot.ai",
        voice: "",
    },
    Candidate {
        id: "moonshotai/kimi-k3",
        label: "Kimi K3",
        provider: "moonshot.ai",
        voice: "",
    },
    Candidate {
        id: "moonshotai/kimi-k2.7-code",
        label: "Kimi K2.7 Code",
        provider: "moonshot.ai",
        voice: "",
    },
    Candidate {
        id: "moonshotai/kimi-k2.6",
        label: "Kimi K2.6",
        provider: "moonshot.ai",
        voice: "",
    },
    Candidate {
        id: "meta/llama-4-maverick",
        label: "Llama 4 Maverick",
        provider: "meta.com",
        voice: "",
    },
    Candidate {
        id: "meta/llama-4-scout",
        label: "Llama 4 Scout",
        provider: "meta.com",
        voice: "",
    },
    Candidate {
        id: "meta/llama-3.3-70b-instruct",
        label: "Llama 3.3 70B",
        provider: "meta.com",
        voice: "",
    },
    Candidate {
        id: "meta/muse-ember-1.1",
        label: "Muse Ember 1.1",
        provider: "meta.com",
        voice: "",
    },
    Candidate {
        id: "meta/muse-ember",
        label: "Muse Ember",
        provider: "meta.com",
        voice: "",
    },
    Candidate {
        id: "meta/muse-spark-1.3",
        label: "Muse Spark 1.3",
        provider: "meta.com",
        voice: "",
    },
    Candidate {
        id: "meta/muse-spark-1.2",
        label: "Muse Spark 1.2",
        provider: "meta.com",
        voice: "",
    },
    Candidate {
        id: "meta/muse-spark-open",
        label: "Muse Spark Open",
        provider: "meta.com",
        voice: "",
    },
    Candidate {
        id: "meta/muse-wonder-1.0",
        label: "Muse Wonder 1.0",
        provider: "meta.com",
        voice: "",
    },
    Candidate {
        id: "meta/muse-glimmer-30b",
        label: "Muse Glimmer 30B",
        provider: "meta.com",
        voice: "",
    },
    Candidate {
        id: "z-ai/glm-5.3-flash",
        label: "GLM 5.3 Flash",
        provider: "z.ai",
        voice: "",
    },
    Candidate {
        id: "z-ai/glm-5.4",
        label: "GLM 5.4",
        provider: "z.ai",
        voice: "",
    },
    Candidate {
        id: "z-ai/glm-5.3",
        label: "GLM 5.3",
        provider: "z.ai",
        voice: "",
    },
    Candidate {
        id: "z-ai/glm-5.3-flashx",
        label: "GLM 5.3 FlashX",
        provider: "z.ai",
        voice: "",
    },
    Candidate {
        id: "z-ai/glm-5.2",
        label: "GLM 5.2",
        provider: "z.ai",
        voice: "",
    },
    Candidate {
        id: "nvidia/nemotron-3-ultra",
        label: "Nemotron 3 Ultra",
        provider: "nvidia.com",
        voice: "",
    },
    Candidate {
        id: "nvidia/nemotron-3.5-lightning",
        label: "Nemotron 3.5 Lightning",
        provider: "nvidia.com",
        voice: "",
    },
    Candidate {
        id: "nvidia/nemotron-3.5-super-vl",
        label: "Nemotron 3.5 Super VL",
        provider: "nvidia.com",
        voice: "",
    },
    Candidate {
        id: "tencent/hy4-flash",
        label: "Hunyuan 4 Flash",
        provider: "tencent.com",
        voice: "",
    },
    Candidate {
        id: "tencent/hy4",
        label: "Hy4",
        provider: "tencent.com",
        voice: "",
    },
    Candidate {
        id: "google/gemma-4-31b-it:turbo",
        label: "Gemma 4 31B Turbo",
        provider: "google.com",
        voice: "",
    },
    Candidate {
        id: "google/gemma-4-31b-it",
        label: "Gemma 4 31B",
        provider: "google.com",
        voice: "",
    },
    Candidate {
        id: "google/gemma-4-26b-a4b-it",
        label: "Gemma 4 26B A4B",
        provider: "google.com",
        voice: "",
    },
    Candidate {
        id: "minimax/minimax-m4",
        label: "MiniMax M4",
        provider: "minimax.io",
        voice: "",
    },
    Candidate {
        id: "minimax/minimax-m3.1-flash",
        label: "MiniMax M3.1 Flash",
        provider: "minimax.io",
        voice: "",
    },
    Candidate {
        id: "minimax/minimax-m3",
        label: "MiniMax M3",
        provider: "minimax.io",
        voice: "",
    },
    Candidate {
        id: "minimax/minimax-m2.7",
        label: "MiniMax M2.7",
        provider: "minimax.io",
        voice: "",
    },
    Candidate {
        id: "pollinations/midijourney",
        label: "MidiJourney",
        provider: "pollinations.ai",
        voice: "",
    },
    Candidate {
        id: "pollinations/midijourney-large",
        label: "MidiJourney Large",
        provider: "pollinations.ai",
        voice: "",
    },
    Candidate {
        id: "amazon/nova-2-lite-v1",
        label: "Nova 2 Lite",
        provider: "amazon.com",
        voice: "",
    },
    Candidate {
        id: "amazon/nova-micro-v1",
        label: "Nova Micro",
        provider: "amazon.com",
        voice: "",
    },
    Candidate {
        id: "perplexity/sonar",
        label: "Sonar Fast Search",
        provider: "perplexity.ai",
        voice: "",
    },
    Candidate {
        id: "qwen/qwen4-35b-a3b",
        label: "Qwen 4 35B A3B",
        provider: "qwen.ai",
        voice: "",
    },
    Candidate {
        id: "qwen/qwen4-max",
        label: "Qwen 4 Max",
        provider: "qwen.ai",
        voice: "",
    },
    Candidate {
        id: "qwen/qwen3.8-max",
        label: "Qwen3.8 Max",
        provider: "qwen.ai",
        voice: "",
    },
    Candidate {
        id: "qwen/qwen3.8-max-0902",
        label: "Qwen3.8 Max 0902",
        provider: "qwen.ai",
        voice: "",
    },
    Candidate {
        id: "qwen/qwen3.8-27b",
        label: "Qwen3.8 27B",
        provider: "qwen.ai",
        voice: "",
    },
    Candidate {
        id: "qwen/qwen3.8-2.4t-a95b",
        label: "Qwen3.8 2.4T A95B",
        provider: "qwen.ai",
        voice: "",
    },
    Candidate {
        id: "qwen/qwen3.8-flash",
        label: "Qwen3.8 Flash",
        provider: "qwen.ai",
        voice: "",
    },
    Candidate {
        id: "qwen/qwen3.7-max",
        label: "Qwen3.7 Max",
        provider: "qwen.ai",
        voice: "",
    },
    Candidate {
        id: "qwen/qwen3.7-plus",
        label: "Qwen3.7 Plus",
        provider: "qwen.ai",
        voice: "",
    },
    Candidate {
        id: "qwen/qwen3.7-flash",
        label: "Qwen3.7 Flash",
        provider: "qwen.ai",
        voice: "",
    },
    Candidate {
        id: "qwen/qwen3-coder-next",
        label: "Qwen3 Coder Next",
        provider: "qwen.ai",
        voice: "",
    },
    Candidate {
        id: "qwen/qwen3-coder-30b-a3b-instruct",
        label: "Qwen3 Coder 30B",
        provider: "qwen.ai",
        voice: "",
    },
    Candidate {
        id: "qwen/qwen3-vl-30b-a3b-instruct",
        label: "Qwen3 VL 30B A3B Instruct",
        provider: "qwen.ai",
        voice: "",
    },
    Candidate {
        id: "inclusionai/lingsante-3.1-air-vl",
        label: "LingSante 3.1 Air VL",
        provider: "inclusionai.org",
        voice: "",
    },
    Candidate {
        id: "upstage/solar-mini-4-5",
        label: "Solar Mini 4.5",
        provider: "upstage.ai",
        voice: "",
    },
    Candidate {
        id: "subquadratic/subq-savant-1.4",
        label: "SubQ Savant 1.4",
        provider: "subquadratic.ai",
        voice: "",
    },
    Candidate {
        id: "thinkingmachines/inkling-2-small",
        label: "Inkling 2 Small",
        provider: "thinkingmachines.ai",
        voice: "",
    },
    Candidate {
        id: "thinkingmachines/inkling-2-mini",
        label: "Inkling 2 Mini",
        provider: "thinkingmachines.ai",
        voice: "",
    },
    Candidate {
        id: "thinkingmachines/inkling-small",
        label: "Inkling Small",
        provider: "thinkingmachines.ai",
        voice: "",
    },
    Candidate {
        id: "inclusionai/ling-3.2-air",
        label: "Ling 3.2 Air",
        provider: "inclusionai.org",
        voice: "",
    },
    Candidate {
        id: "inclusionai/ling-3.2-flash",
        label: "Ling 3.2 Flash",
        provider: "inclusionai.org",
        voice: "",
    },
    Candidate {
        id: "inclusionai/ling-3.1-flash",
        label: "Ling 3.1 Flash",
        provider: "inclusionai.org",
        voice: "",
    },
    Candidate {
        id: "inclusionai/ling-3.0-flash-vl",
        label: "Ling 3.0 Flash VL",
        provider: "inclusionai.org",
        voice: "",
    },
    Candidate {
        id: "inferenceport-ai/ipai-3-ultra",
        label: "IPAI-3 Ultra",
        provider: "inferenceport.ai",
        voice: "",
    },
    Candidate {
        id: "inferenceport-ai/ipai-3-max",
        label: "IPAI-3 Max",
        provider: "inferenceport.ai",
        voice: "",
    },
    Candidate {
        id: "inferenceport-ai/ipai-3-pro",
        label: "IPAI-3 Pro",
        provider: "inferenceport.ai",
        voice: "",
    },
    Candidate {
        id: "inferenceport-ai/ipai-3-flash",
        label: "IPAI-3 Flash",
        provider: "inferenceport.ai",
        voice: "",
    },
    Candidate {
        id: "xiaomi/mimo-v2.6-pro",
        label: "MiMo V2.6 Pro",
        provider: "xiaomi.com",
        voice: "",
    },
    Candidate {
        id: "xiaomi/mimo-v2.6-flash",
        label: "MiMo V2.6 Flash",
        provider: "xiaomi.com",
        voice: "",
    },
    Candidate {
        id: "stepfun/step-5",
        label: "Step 5",
        provider: "stepfun.com",
        voice: "",
    },
    Candidate {
        id: "stepfun/step-3.7-flash",
        label: "Step 3.7 Flash",
        provider: "stepfun.com",
        voice: "",
    },
];

/// Modelli orientati al codice, ammessi in `/mode codice`.
pub const CODE_MODEL_IDS: &[&str] = &[
    "openai/gpt-5.3-codex",
    "openai/gpt-6.2-sol",
    "anthropic/claude-opus-5.6",
    "anthropic/claude-sonnet-5.6",
    "anthropic/claude-sonnet-5.5",
    "anthropic/claude-haiku-5.5",
    "community/AkshayCoder48/claude-sonnet-5",
    "community/AkshayCoder48/claude-opus-5",
    "deepseek/deepseek-v4.1-flash-1017",
    "deepseek/deepseek-v4.1-flash-1214",
    "deepseek/deepseek-v4-flash-vision-exp",
    "deepseek/deepseek-v4-pro",
    "mistralai/mistral-large-4",
    "x-ai/grok-4.7",
    "x-ai/grok-4.6",
    "moonshotai/kimi-k3.1-pro",
    "moonshotai/kimi-k3.1-pro-highspeed",
    "moonshotai/kimi-k3",
    "moonshotai/kimi-k2.7-code",
    "meta/muse-ember-1.1",
    "meta/muse-ember",
    "meta/muse-spark-1.3",
    "meta/muse-spark-1.2",
    "meta/muse-spark-open",
    "meta/muse-wonder-1.0",
    "z-ai/glm-5.4",
    "z-ai/glm-5.3",
    "nvidia/nemotron-3-ultra",
    "tencent/hy4-flash",
    "tencent/hy4",
    "minimax/minimax-m4",
    "minimax/minimax-m3.1-flash",
    "minimax/minimax-m3",
    "minimax/minimax-m2.7",
    "qwen/qwen4-35b-a3b",
    "qwen/qwen4-max",
    "qwen/qwen3.8-max",
    "qwen/qwen3.8-max-0902",
    "qwen/qwen3.8-27b",
    "qwen/qwen3.8-2.4t-a95b",
    "qwen/qwen3.8-flash",
    "qwen/qwen3.7-max",
    "qwen/qwen3.7-plus",
    "qwen/qwen3-coder-next",
    "qwen/qwen3-coder-30b-a3b-instruct",
    "upstage/solar-mini-4-5",
    "subquadratic/subq-savant-1.4",
    "thinkingmachines/inkling-2-small",
    "thinkingmachines/inkling-2-mini",
    "thinkingmachines/inkling-small",
    "inferenceport-ai/ipai-3-ultra",
    "inferenceport-ai/ipai-3-max",
    "xiaomi/mimo-v2.6-pro",
    "xiaomi/mimo-v2.6-flash",
    "stepfun/step-5",
];

/// Modelli di fascia avanzata/frontier, ammessi in `/mode avanzati` (e in `/mode codice`).
pub const ADVANCED_MODEL_IDS: &[&str] = &[
    "openai/gpt-6.3-astra",
    "openai/gpt-6.2-sol",
    "openai/gpt-5.3-codex",
    "anthropic/claude-opus-5.6",
    "anthropic/claude-sonnet-5.6",
    "community/AkshayCoder48/claude-opus-5",
    "community/AkshayCoder48/claude-sonnet-5",
    "deepseek/deepseek-v4-pro",
    "mistralai/mistral-large-4",
    "x-ai/grok-4.7",
    "moonshotai/kimi-k3.1-pro",
    "moonshotai/kimi-k3.1-pro-highspeed",
    "moonshotai/kimi-k3",
    "meta/muse-spark-1.3",
    "meta/muse-spark-open",
    "meta/muse-wonder-1.0",
    "z-ai/glm-5.4",
    "nvidia/nemotron-3-ultra",
    "minimax/minimax-m4",
    "qwen/qwen4-max",
    "qwen/qwen3.8-max",
    "qwen/qwen3.8-max-0902",
    "qwen/qwen3.8-2.4t-a95b",
    "inferenceport-ai/ipai-3-ultra",
    "inferenceport-ai/ipai-3-max",
    "subquadratic/subq-savant-1.4",
    "thinkingmachines/inkling-2-small",
    "xiaomi/mimo-v2.6-pro",
    "stepfun/step-5",
];

pub fn is_code_model(id: &str) -> bool {
    let id = id.trim();
    CODE_MODEL_IDS.iter().any(|x| x.eq_ignore_ascii_case(id))
}

pub fn is_advanced_model(id: &str) -> bool {
    let id = id.trim();
    ADVANCED_MODEL_IDS
        .iter()
        .any(|x| x.eq_ignore_ascii_case(id))
}

/// Restringe i modelli Jyaq in base a `/mode codice` o `/mode avanzati`.
pub fn allowed_for_mode(mode: crate::agent::MediaMode, id: &str) -> bool {
    use crate::agent::MediaMode;
    match mode {
        MediaMode::Code => is_code_model(id) || is_advanced_model(id),
        MediaMode::Advanced => is_advanced_model(id),
        _ => true,
    }
}

pub fn candidates_for_mode(mode: crate::agent::MediaMode) -> Vec<&'static Candidate> {
    TEXT_CANDIDATES
        .iter()
        .filter(|c| allowed_for_mode(mode, c.id))
        .collect()
}

pub const TTS_CANDIDATES: &[Candidate] = &[
    Candidate {
        id: "openai/tts-1",
        label: "OpenAI TTS-1",
        provider: "openai.com",
        voice: "nova",
    },
    Candidate {
        id: "openai/tts-1-hd",
        label: "OpenAI TTS-1 HD",
        provider: "openai.com",
        voice: "shimmer",
    },
    Candidate {
        id: "microsoft/mai-voice-2.1",
        label: "MAI Voice 2.1",
        provider: "microsoft.com",
        voice: "it-IT-Luca",
    },
    Candidate {
        id: "microsoft/mai-voice-2.1-flash",
        label: "MAI Voice 2.1 Flash",
        provider: "microsoft.com",
        voice: "it-IT-Rosa",
    },
    Candidate {
        id: "zyphra/zonos3-mini",
        label: "Zyphra Zonos 3 Mini",
        provider: "zyphra.com",
        voice: "alloy",
    },
    Candidate {
        id: "community/fcfngor-ui/multilingual-tts",
        label: "Multilingual TTS",
        provider: "pollinations.ai",
        voice: "alloy",
    },
];

pub const IMAGE_CANDIDATES: &[Candidate] = &[
    Candidate {
        id: "black-forest-labs/flux.1.1-pro",
        label: "Flux 1.1 Pro",
        provider: "blackforestlabs.ai",
        voice: "",
    },
    Candidate {
        id: "black-forest-labs/flux.1-schnell",
        label: "Flux 1 Schnell",
        provider: "blackforestlabs.ai",
        voice: "",
    },
    Candidate {
        id: "black-forest-labs/flux.2-flex",
        label: "Flux 2 Flex",
        provider: "blackforestlabs.ai",
        voice: "",
    },
    Candidate {
        id: "tongyi-mai/z-image-turbo",
        label: "Z-Image Turbo",
        provider: "qwen.ai",
        voice: "",
    },
    Candidate {
        id: "openmoss/moss-image",
        label: "Moss Image",
        provider: "pollinations.ai",
        voice: "",
    },
    Candidate {
        id: "microsoft/mai-image-2.7",
        label: "MAI Image 2.7",
        provider: "microsoft.com",
        voice: "",
    },
    Candidate {
        id: "sana",
        label: "Sana",
        provider: "pollinations.ai",
        voice: "",
    },
];

pub const VIDEO_CANDIDATES: &[Candidate] = &[
    Candidate {
        id: "lightricks/ltx-2.5-fast",
        label: "LTX 2.5 Fast",
        provider: "lightricks.com",
        voice: "",
    },
    Candidate {
        id: "bytedance/seedance-2.6-flash",
        label: "Seedance 2.6 Flash",
        provider: "bytedance.com",
        voice: "",
    },
    Candidate {
        id: "google/veo-3.1-fast",
        label: "Veo 3.1 Fast",
        provider: "gemini.google.com",
        voice: "",
    },
    Candidate {
        id: "alibaba/wan-3.0",
        label: "Wan 3.0",
        provider: "alibabacloud.com",
        voice: "",
    },
];

pub const MUSIC_CANDIDATES: &[Candidate] = &[
    Candidate {
        id: "pollinations/midijourney",
        label: "MidiJourney",
        provider: "pollinations.ai",
        voice: "",
    },
    Candidate {
        id: "pollinations/midijourney-large",
        label: "MidiJourney Large",
        provider: "pollinations.ai",
        voice: "",
    },
    Candidate {
        id: "elevenlabs/music-v2",
        label: "ElevenLabs Music v2",
        provider: "elevenlabs.io",
        voice: "",
    },
];

#[derive(Clone, Debug)]
pub struct RouteDecision {
    pub model: String,
    pub label: String,
    pub provider: String,
    pub thinking: String,
    pub reason: String,
    /// "llm" se deciso dal router LLM, "locale" se euristica, "manuale" se forzato.
    pub routed_by: &'static str,
}

impl RouteDecision {
    pub fn attribution(&self) -> String {
        format!(
            "Jyaq selected **{}** for the task, thinking level: **{}**",
            self.label, self.thinking
        )
    }

    pub fn note(&self) -> String {
        format!(
            "✦ Jyaq → {} · thinking {} ({}, {})",
            self.label, self.thinking, self.reason, self.routed_by
        )
    }
}

pub fn find_candidate<'a>(list: &'a [Candidate], id: &str) -> Option<&'a Candidate> {
    let id = id.trim();
    list.iter().find(|c| c.id.eq_ignore_ascii_case(id))
}

fn clean_thinking(value: &str) -> Option<String> {
    match value.trim().to_ascii_lowercase().as_str() {
        "low" | "bassa" => Some("low".into()),
        "medium" | "media" => Some("medium".into()),
        "high" | "alta" => Some("high".into()),
        _ => None,
    }
}

#[derive(Deserialize)]
struct RawRoute {
    model: Option<String>,
    thinking: Option<String>,
    reason: Option<String>,
}

fn parse_route_json(raw: &str) -> Option<RawRoute> {
    let trimmed = raw
        .trim()
        .trim_start_matches("```json")
        .trim_start_matches("```")
        .trim_end_matches("```")
        .trim();
    let start = trimmed.find('{')?;
    let end = trimmed.rfind('}')?;
    if end <= start {
        return None;
    }
    serde_json::from_str::<RawRoute>(&trimmed[start..=end]).ok()
}

/// Euristica locale di Jyaq: sceglie modello e thinking in base alla richiesta.
/// Usata quando non c'è una chiave Pollinations (per non consumare quota) o se il router LLM fallisce.
pub fn local_route(
    prompt: &str,
    has_images: bool,
    wants_tools: bool,
    mode: crate::agent::MediaMode,
) -> RouteDecision {
    use crate::agent::MediaMode;
    let lower = prompt.to_lowercase();
    let words = prompt.split_whitespace().count();
    let chars = prompt.chars().count();
    let has_any = |keys: &[&str]| keys.iter().any(|k| lower.contains(k));
    let pick = |preferred: &[&str]| -> &'static Candidate {
        for id in preferred {
            if allowed_for_mode(mode, id) {
                if let Some(c) = find_candidate(TEXT_CANDIDATES, id) {
                    return c;
                }
            }
        }
        TEXT_CANDIDATES
            .iter()
            .find(|c| allowed_for_mode(mode, c.id))
            .unwrap_or(&TEXT_CANDIDATES[0])
    };

    let code = wants_tools
        || has_any(&[
            "codice",
            "code",
            "programma",
            "script",
            "funzione",
            "function",
            "bug",
            "debug",
            "errore",
            "error",
            "compila",
            "compile",
            "cargo",
            "rust",
            "python",
            "javascript",
            "typescript",
            "java",
            "c++",
            "golang",
            "html",
            "css",
            "sql",
            "regex",
            "refactor",
            "test",
            "git",
            "file",
            "implementa",
            "classe",
            "api",
            "terminale",
            "bash",
            "shell",
            "package",
            "json",
            "yaml",
            "docker",
            "linux",
            "algoritmo",
            "leggi",
            "modifica",
            "crea un",
            "progetto",
            "repository",
            "commit",
            "funziona",
        ]);
    let vision = has_images
        || has_any(&[
            "immagine",
            "foto",
            "screenshot",
            "figura",
            "grafico",
            "guarda questo",
            "cosa c'è nel",
        ]);
    let reasoning = has_any(&[
        "architettura",
        "progetta",
        "piano",
        "dimostra",
        "teorema",
        "analizza a fondo",
        "confronta",
        "strategia",
        "ottimizza",
        "perché",
        "perche",
        "spiega in dettaglio",
        "passo dopo passo",
        "ragiona",
        "matematica",
        "equazione",
        "business plan",
        "ricerca completa",
        "approfondita",
    ]) || chars > 900;
    let writing = has_any(&[
        "scrivi",
        "saggio",
        "articolo",
        "storia",
        "racconto",
        "poesia",
        "email",
        "traduci",
        "riassumi",
        "analizza",
        "recensione",
        "documento",
        "tesi",
        "relazione",
        "copy",
        "marketing",
    ]);
    let simple = matches!(
        lower.trim().trim_end_matches(['?', '!', '.']),
        "ciao"
            | "hey"
            | "hi"
            | "hello"
            | "salve"
            | "buongiorno"
            | "buonasera"
            | "grazie"
            | "ok"
            | "si"
            | "no"
    ) || (words <= 4 && chars <= 28 && !code);

    if matches!(mode, MediaMode::Code | MediaMode::Advanced) {
        let reason = if mode == MediaMode::Advanced {
            "modalità avanzati"
        } else {
            "modalità codice"
        };
        if code || reasoning || chars > 700 {
            let c = pick(&[
                "anthropic/claude-opus-5.6",
                "openai/gpt-6.3-astra",
                "openai/gpt-5.3-codex",
                "qwen/qwen4-max",
            ]);
            let thinking = if reasoning || chars > 700 {
                "high"
            } else {
                "medium"
            };
            return decision(c, thinking, reason);
        }
        let c = pick(&[
            "openai/gpt-5.3-codex",
            "openai/gpt-6.2-sol",
            "anthropic/claude-sonnet-5.6",
            "qwen/qwen3-coder-next",
        ]);
        return decision(c, "medium", reason);
    }

    if simple {
        let c = pick(&["openai/gpt-5.4-nano", "openai/gpt-5.4-mini"]);
        return decision(c, "low", "richiesta semplice e breve");
    }
    if code {
        let (c, thinking, reason) = if reasoning || chars > 700 {
            (
                pick(&["anthropic/claude-opus-5.6", "openai/gpt-5.3-codex"]),
                "high",
                "coding complesso",
            )
        } else {
            (
                pick(&["openai/gpt-5.3-codex", "openai/gpt-6.2-sol"]),
                "medium",
                "coding e strumenti",
            )
        };
        return decision(c, thinking, reason);
    }
    if vision {
        let c = pick(&["openai/gpt-6-luna", "openai/gpt-5.4-mini"]);
        return decision(c, "medium", "comprensione di immagini");
    }
    if reasoning {
        let c = pick(&["anthropic/claude-opus-5.6", "anthropic/claude-sonnet-5.6"]);
        return decision(c, "high", "ragionamento approfondito");
    }
    if writing {
        let c = pick(&["anthropic/claude-sonnet-5.6", "openai/gpt-6-luna"]);
        return decision(c, "medium", "scrittura e analisi");
    }
    let (c, thinking, reason) = if chars > 400 {
        (
            pick(&["openai/gpt-6-luna", "openai/gpt-5.4-mini"]),
            "medium",
            "richiesta articolata",
        )
    } else {
        (
            pick(&["openai/gpt-5.4-nano", "openai/gpt-5.4-mini"]),
            "low",
            "richiesta generica",
        )
    };
    decision(c, thinking, reason)
}

fn decision(c: &Candidate, thinking: &str, reason: &str) -> RouteDecision {
    RouteDecision {
        model: c.id.to_string(),
        label: c.label.to_string(),
        provider: c.provider.to_string(),
        thinking: thinking.to_string(),
        reason: reason.to_string(),
        routed_by: "locale",
    }
}

/// Sceglie il modello: override manuale, altrimenti router LLM (se c'è una chiave
/// Pollinations valida), altrimenti euristica locale. In `/mode codice` e `/mode avanzati`
/// il risultato resta sempre tra i modelli ammessi.
pub async fn route(
    api: &Api,
    config: &Config,
    prompt: &str,
    has_images: bool,
    wants_tools: bool,
    mode: crate::agent::MediaMode,
) -> RouteDecision {
    // Modello forzato dall'utente (/model o --model), solo se ammesso dalla modalità.
    if let Some(forced) = config
        .model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if api.endpoint.is_none() && allowed_for_mode(mode, forced) {
            let c = find_candidate(TEXT_CANDIDATES, forced);
            let thinking = clean_thinking(&config.thinking).unwrap_or_else(|| "medium".to_string());
            return RouteDecision {
                model: forced.to_string(),
                label: c
                    .map(|x| x.label.to_string())
                    .unwrap_or_else(|| forced.to_string()),
                provider: c.map(|x| x.provider.to_string()).unwrap_or_default(),
                thinking,
                reason: "modello scelto manualmente".into(),
                routed_by: "manuale",
            };
        }
    }

    let mut decision = if api.can_llm_route() {
        match llm_route(api, config, prompt, mode).await {
            Some(d) => d,
            None => local_route(prompt, has_images, wants_tools, mode),
        }
    } else {
        local_route(prompt, has_images, wants_tools, mode)
    };
    if !allowed_for_mode(mode, &decision.model) {
        decision = local_route(prompt, has_images, wants_tools, mode);
    }

    // Livello di ragionamento forzato manualmente (/think low|medium|high).
    if let Some(t) = clean_thinking(&config.thinking) {
        decision.thinking = t;
        decision.routed_by = "manuale";
    }
    decision
}

async fn llm_route(
    api: &Api,
    config: &Config,
    prompt: &str,
    mode: crate::agent::MediaMode,
) -> Option<RouteDecision> {
    let router_model = config
        .router_model
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| crate::net::DEFAULT_ROUTER_MODEL.to_string());
    let ids: Vec<&str> = candidates_for_mode(mode).iter().map(|c| c.id).collect();
    let system = format!(
        "Sei il router di Skola Jyaq. Scegli il modello migliore per la richiesta dell'utente usando SOLO uno degli ID ammessi e scegli un livello di ragionamento low, medium oppure high. Scegli coding per codice, un modello multimodale per immagini, uno forte in scrittura/analisi per testo articolato e un modello veloce per richieste semplici. Rispondi solo JSON: {{\"model\":\"ID\",\"thinking\":\"low|medium|high\",\"reason\":\"breve motivo\"}}. Modelli: {}.",
        ids.join(", ")
    );
    let req = ChatRequest {
        model: router_model,
        messages: vec![
            LlmMessage::text("system", system),
            LlmMessage::text("user", prompt.chars().take(1800).collect::<String>()),
        ],
        temperature: 0.0,
    };
    let res = tokio::time::timeout(Duration::from_secs(30), api.complete(req))
        .await
        .ok()?
        .ok()?;
    let parsed = parse_route_json(&res.text)?;
    let id = parsed.model?;
    let c = find_candidate(TEXT_CANDIDATES, &id)?;
    if !allowed_for_mode(mode, c.id) {
        return None;
    }
    let thinking = clean_thinking(parsed.thinking.as_deref().unwrap_or("medium"))
        .unwrap_or_else(|| "medium".into());
    // Il router a volte restituisce il thinking effettivo con un nome diverso dal modello scelto.
    let reason = parsed
        .reason
        .map(|r| crate::net::truncate(r.trim(), 60))
        .filter(|r| !r.is_empty())
        .unwrap_or_else(|| "scelta del router".into());
    Some(RouteDecision {
        model: c.id.to_string(),
        label: c.label.to_string(),
        provider: c.provider.to_string(),
        thinking,
        reason,
        routed_by: "llm",
    })
}

/// Rileva la lingua di un testo (italiano vs inglese, con altre lingue comuni).
pub fn detect_lang(text: &str) -> &'static str {
    let lower = format!(" {} ", text.to_lowercase());
    let has = |w: &str| lower.contains(&format!(" {w} "));
    let it_score = [
        "il",
        "lo",
        "la",
        "gli",
        "che",
        "per",
        "come",
        "sono",
        "cosa",
        "fare",
        "puoi",
        "aiutami",
        "ciao",
        "grazie",
        "della",
        "questo",
        "questa",
        "sono",
        "molto",
        "anche",
        "perché",
        "perche",
        "buongiorno",
    ]
    .iter()
    .filter(|w| has(w))
    .count()
        + text
            .chars()
            .filter(|c| "àèéìòù".contains(*c))
            .count()
            .min(3);
    let en_score = [
        "the", "and", "you", "how", "what", "can", "please", "hello", "thanks", "this", "that",
        "with", "for", "are", "is",
    ]
    .iter()
    .filter(|w| has(w))
    .count();
    let es_score = [
        "el", "los", "las", "que", "como", "por", "para", "hola", "gracias", "puedes",
    ]
    .iter()
    .filter(|w| has(w))
    .count();
    let fr_score = [
        "le", "les", "des", "que", "pour", "bonjour", "merci", "avec", "vous",
    ]
    .iter()
    .filter(|w| has(w))
    .count();
    let de_score = [
        "der", "die", "das", "und", "ich", "nicht", "hallo", "danke", "wie",
    ]
    .iter()
    .filter(|w| has(w))
    .count();
    let ja_score = text
        .chars()
        .filter(|c| ('\u{3040}'..='\u{30ff}').contains(c))
        .count();
    let scores = [
        ("it", it_score),
        ("en", en_score),
        ("es", es_score),
        ("fr", fr_score),
        ("de", de_score),
        ("ja", ja_score * 3),
    ];
    let best = scores
        .iter()
        .max_by_key(|(_, s)| *s)
        .copied()
        .unwrap_or(("it", 0));
    if best.1 == 0 {
        "it"
    } else {
        best.0
    }
}

/// Risolve la lingua di risposta effettiva ("auto" segue la lingua scritta dall'utente).
pub fn resolve_lang(setting: &str, text: &str) -> &'static str {
    match setting.trim().to_ascii_lowercase().as_str() {
        "it" | "italiano" => "it",
        "en" | "english" | "inglese" => "en",
        "es" | "español" | "spagnolo" => "es",
        "fr" | "français" | "francese" => "fr",
        "de" | "deutsch" | "tedesco" => "de",
        "pt" | "português" => "pt",
        "ja" | "日本語" => "ja",
        _ => detect_lang(text),
    }
}

pub fn lang_name(code: &str) -> &'static str {
    match code {
        "en" => "English",
        "es" => "español",
        "fr" => "français",
        "de" => "Deutsch",
        "pt" => "português",
        "ja" => "日本語",
        _ => "italiano",
    }
}

/// Saluto iniziale, nella lingua dell'utente (come sul sito).
pub fn greeting(name: Option<&str>, lang: &str) -> String {
    match lang {
        "en" => match name {
            Some(n) if !n.trim().is_empty() => {
                format!("Hi, {}, how can I help you today?", n.trim())
            }
            _ => "Hi, how can I help you today?".into(),
        },
        "es" => match name {
            Some(n) if !n.trim().is_empty() => {
                format!("Hola, {}, ¿cómo puedo ayudarte hoy?", n.trim())
            }
            _ => "Hola, ¿cómo puedo ayudarte hoy?".into(),
        },
        "fr" => match name {
            Some(n) if !n.trim().is_empty() => format!(
                "Bonjour {}, comment puis-je vous aider aujourd'hui ?",
                n.trim()
            ),
            _ => "Bonjour, comment puis-je vous aider aujourd'hui ?".into(),
        },
        "de" => match name {
            Some(n) if !n.trim().is_empty() => {
                format!("Hallo {}, wie kann ich dir heute helfen?", n.trim())
            }
            _ => "Hallo, wie kann ich dir heute helfen?".into(),
        },
        _ => match name {
            Some(n) if !n.trim().is_empty() => {
                format!("Ciao, {}, come posso aiutarti oggi?", n.trim())
            }
            _ => "Ciao, come posso aiutarti oggi?".into(),
        },
    }
}

pub fn language_instruction(lang: &str) -> String {
    format!(
        "Rispondi sempre in {} (lingua rilevata: {}). Mantieni i termini tecnici, i comandi e il codice nella loro forma originale.",
        lang_name(lang),
        lang
    )
}

/// Costruisce il system prompt completo (persona, lingua, memoria, tool, istruzioni utente).
pub fn build_system_prompt(
    config: &Config,
    memory: &[MemoryEntry],
    lang: &str,
    workspace: &Path,
    agent: bool,
    mode_note: Option<&str>,
) -> String {
    let mut out = String::new();
    out.push_str(
        "Sei Skola Qyal, l'agente di coding e assistente AI da terminale di Skola, instradato da Jyaq (il router fusion di Skola). \
Sei diretto, competente, amichevole e concreto. Il tuo compagno animato è Kimih, il gatto di Skola: non serve interpretarlo, ma puoi citarlo con simpatia se l'utente lo chiede. \
Non inventare capacità o fonti: se non sai qualcosa, dillo e proponi come verificarlo.",
    );
    out.push_str(&format!("\n\n{}", language_instruction(lang)));
    if let Some(ws) = workspace.file_name().and_then(|s| s.to_str()) {
        out.push_str(&format!(
            "\nWorkspace corrente: {} (cartella: {}).",
            workspace.display(),
            ws
        ));
    } else {
        out.push_str(&format!("\nWorkspace corrente: {}.", workspace.display()));
    }
    if agent {
        out.push_str(
            "\n\nMODALITÀ AGENTE ATTIVA: puoi usare i tool per leggere, cercare, scrivere e modificare file nel workspace ed eseguire comandi.\n\
Per chiamare un tool, emetti un blocco come questo (nessun altro testo dentro il blocco):\n\
```tool\n{\"tool\":\"read_file\",\"args\":{\"path\":\"src/main.rs\"}}\n```\n\
Tool disponibili:\n\
- read_file {path, start_line?, end_line?}: legge un file con numeri di riga.\n\
- write_file {path, content}: crea o sovrascrive un file (chiede approvazione).\n\
- edit_file {path, old_string, new_string, replace_all?}: sostituisce testo esatto in un file (chiede approvazione).\n\
- list_dir {path?, depth?}: elenca file e cartelle.\n\
- search_code {pattern, path?, glob?, case_sensitive?}: cerca con regex nei file.\n\
- find_files {pattern, path?}: trova file per nome/glob.\n\
- run_command {command, timeout_secs?}: esegue un comando nella cartella del workspace (chiede approvazione).\n\
- git {args}: esegue git (status/diff/log/add/commit/...).\n\
- fetch_url {url}: scarica una pagina web come testo.\n\
- web_search {query}: cerca sul web e restituisce titoli, URL e estratti.\n\
Regole: usa i tool quando servono fatti dal workspace; prima di modificare un file rileggilo; preferisci edit_file a write_file per file esistenti; dopo le modifiche verifica con test o comandi; non incollare segreti; i percorsi sono sempre relativi al workspace. \
Dopo i risultati dei tool, prosegui fino a dare una risposta finale chiara, senza blocchi tool pendenti.",
        );
    } else {
        out.push_str(
            "\n\nModalità solo testo: non hai accesso a tool o file. Se serve un'operazione sul workspace, spiega all'utente di attivare la modalità agente con /agent on.",
        );
    }
    if let Some(note) = mode_note {
        out.push_str(&format!("\n{note}"));
    }
    if !config.custom_instructions.trim().is_empty() {
        out.push_str(&format!(
            "\n\nIstruzioni personalizzate dell'utente:\n{}",
            config.custom_instructions.trim()
        ));
    }
    if !memory.is_empty() {
        out.push_str("\n\nMemoria sull'utente (usala con naturalezza, non elencarla):");
        for m in memory {
            out.push_str(&format!("\n- {}", m.text));
        }
    }
    out.push_str(
        "\n\nQuando scopri un dettaglio stabile e utile sull'utente (nome, preferenze durature, contesto di progetto), puoi aggiungere in coda alla risposta un tag [MEMORY: fatto breve]. Non usare il tag per informazioni temporanee.",
    );
    if config.web_search_enabled {
        out.push_str("\nSe servono informazioni aggiornate e hai risultati di ricerca forniti nel messaggio, citali con le fonti (URL).");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_route_code() {
        let d = local_route(
            "Scrivi una funzione Rust che legge un file e gestisce gli errori",
            false,
            true,
            crate::agent::MediaMode::Text,
        );
        assert_eq!(d.model, "openai/gpt-5.3-codex");
        assert_eq!(d.thinking, "medium");
    }

    #[test]
    fn local_route_simple() {
        let d = local_route("ciao", false, false, crate::agent::MediaMode::Text);
        assert_eq!(d.model, "openai/gpt-5.4-nano");
        assert_eq!(d.thinking, "low");
    }

    #[test]
    fn local_route_reasoning() {
        let d = local_route(
            "Progetta l'architettura di un sistema distribuito e analizza a fondo i tradeoff",
            false,
            false,
            crate::agent::MediaMode::Text,
        );
        assert_eq!(d.model, "anthropic/claude-opus-5.6");
        assert_eq!(d.thinking, "high");
    }

    #[test]
    fn mode_lists_only_allowed_models() {
        use crate::agent::MediaMode;
        assert!(is_code_model("openai/gpt-5.3-codex"));
        assert!(is_advanced_model("anthropic/claude-opus-5.6"));
        assert!(allowed_for_mode(MediaMode::Code, "openai/gpt-5.3-codex"));
        assert!(allowed_for_mode(
            MediaMode::Code,
            "anthropic/claude-opus-5.6"
        ));
        assert!(!allowed_for_mode(MediaMode::Code, "openai/gpt-5.4-nano"));
        assert!(!allowed_for_mode(
            MediaMode::Advanced,
            "openai/gpt-5.4-nano"
        ));
        assert!(!allowed_for_mode(
            MediaMode::Advanced,
            "qwen/qwen3-coder-next"
        ));
        assert!(candidates_for_mode(MediaMode::Code)
            .iter()
            .all(|c| allowed_for_mode(MediaMode::Code, c.id)));
        assert!(candidates_for_mode(MediaMode::Advanced)
            .iter()
            .all(|c| allowed_for_mode(MediaMode::Advanced, c.id)));
        assert!(CODE_MODEL_IDS
            .iter()
            .all(|id| find_candidate(TEXT_CANDIDATES, id).is_some()));
        assert!(ADVANCED_MODEL_IDS
            .iter()
            .all(|id| find_candidate(TEXT_CANDIDATES, id).is_some()));
    }

    #[test]
    fn local_route_code_and_advanced_modes_stay_in_list() {
        use crate::agent::MediaMode;
        let d = local_route("ciao", false, false, MediaMode::Code);
        assert!(allowed_for_mode(MediaMode::Code, &d.model));
        let d = local_route("Scrivi una funzione Rust", false, true, MediaMode::Advanced);
        assert!(allowed_for_mode(MediaMode::Advanced, &d.model));
        assert_eq!(d.model, "anthropic/claude-opus-5.6");
    }

    #[test]
    fn parse_router_json_variants() {
        let r = parse_route_json("```json\n{\"model\":\"openai/gpt-5.3-codex\",\"thinking\":\"high\",\"reason\":\"codice\"}\n```").unwrap();
        assert_eq!(r.model.as_deref(), Some("openai/gpt-5.3-codex"));
        assert_eq!(r.thinking.as_deref(), Some("high"));
    }

    #[test]
    fn language_detection() {
        assert_eq!(
            detect_lang("Come posso aiutarti oggi con questo progetto?"),
            "it"
        );
        assert_eq!(
            detect_lang("How can I help you with this project today?"),
            "en"
        );
        assert_eq!(resolve_lang("auto", "Scrivi una poesia"), "it");
        assert_eq!(resolve_lang("en", "Ciao"), "en");
        assert!(greeting(Some("Tommy"), "it").contains("Ciao, Tommy"));
        assert!(greeting(Some("Tommy"), "en").contains("Hi, Tommy"));
    }

    #[test]
    fn candidates_are_found() {
        assert!(find_candidate(TEXT_CANDIDATES, "openai/gpt-6-luna").is_some());
        assert_eq!(TEXT_CANDIDATES.len(), 95);
        assert!(find_candidate(TEXT_CANDIDATES, "google/gemma-4-31b-it").is_some());
        assert!(find_candidate(TEXT_CANDIDATES, "inclusionai/lingsante-3.1-air-vl").is_some());
        assert!(find_candidate(TEXT_CANDIDATES, "subquadratic/subq-savant-1.4").is_some());
        assert!(find_candidate(TEXT_CANDIDATES, "xiaomi/mimo-v2.6-pro").is_some());
        assert!(find_candidate(TEXT_CANDIDATES, "stepfun/step-5").is_some());
        assert!(find_candidate(TTS_CANDIDATES, "openai/tts-1").is_some());
    }
}
