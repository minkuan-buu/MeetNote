pub mod llm;
pub mod local_whisper;
pub mod stt;

use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::time::Duration;

use crate::security::read_api_key_internal;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    OpenAiCompatible,
    Anthropic,
    Deepgram,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderConnectionResult {
    pub ok: bool,
    pub message: String,
}

pub fn default_base_url(provider_id: &str) -> &'static str {
    match provider_id {
        "gemini" => "https://generativelanguage.googleapis.com/v1beta/openai",
        "groq" => "https://api.groq.com/openai/v1",
        "openai" => "https://api.openai.com/v1",
        "openrouter" => "https://openrouter.ai/api/v1",
        "anthropic" => "https://api.anthropic.com/v1",
        "deepgram" => "https://api.deepgram.com/v1",
        _ => "https://api.openai.com/v1",
    }
}

pub fn default_stt_model(provider_id: &str) -> &'static str {
    match provider_id {
        "whisper_local" => "ggml-phowhisper-small-q5_0.bin",
        "groq" => "whisper-large-v3-turbo",
        "gemini" => "gemini-2.5-flash",
        "openai" => "whisper-1",
        "deepgram" => "nova-2",
        _ => "ggml-phowhisper-small-q5_0.bin",
    }
}

pub fn default_llm_model(provider_id: &str) -> &'static str {
    match provider_id {
        "gemini" => "gemini-2.5-flash",
        "groq" => "llama-3.3-70b-versatile",
        "openai" => "gpt-4o-mini",
        "anthropic" => "claude-3-5-sonnet-latest",
        "openrouter" => "google/gemini-2.5-flash",
        _ => "gpt-4o-mini",
    }
}

/// Validates connection using either a provided draft key or the saved key in Windows Credential Manager.
#[tauri::command]
pub async fn test_provider_connection(
    provider_id: String,
    kind: ProviderKind,
    base_url: Option<String>,
    draft_api_key: Option<String>,
) -> Result<ProviderConnectionResult, String> {
    let resolved_url = base_url
        .filter(|u| !u.trim().is_empty())
        .unwrap_or_else(|| default_base_url(&provider_id).to_string());
    let base = resolved_url.trim_end_matches('/');

    let api_key = match draft_api_key.filter(|k| !k.trim().is_empty()) {
        Some(k) => Some(k),
        None => read_api_key_internal(&provider_id)?,
    };

    let Some(key) = api_key else {
        return Ok(ProviderConnectionResult {
            ok: false,
            message: "Chưa tìm thấy API Key trong Windows Credential Manager.".to_string(),
        });
    };

    let client = Client::builder()
        .timeout(Duration::from_secs(12))
        .build()
        .map_err(|e| e.to_string())?;

    let req = match kind {
        ProviderKind::OpenAiCompatible => client.get(format!("{base}/models")).bearer_auth(key),
        ProviderKind::Anthropic => client
            .get(format!("{base}/models"))
            .header("x-api-key", key)
            .header("anthropic-version", "2023-06-01"),
        ProviderKind::Deepgram => client
            .get(format!("{base}/projects"))
            .header("Authorization", format!("Token {key}")),
    };

    match req.send().await {
        Ok(resp) if resp.status().is_success() => Ok(ProviderConnectionResult {
            ok: true,
            message: format!("Kết nối thành công ({})", resp.status()),
        }),
        Ok(resp) => Ok(ProviderConnectionResult {
            ok: false,
            message: format!("Máy chủ trả về mã lỗi {}", resp.status()),
        }),
        Err(err) => Ok(ProviderConnectionResult {
            ok: false,
            message: format!("Lỗi kết nối: {err}"),
        }),
    }
}
