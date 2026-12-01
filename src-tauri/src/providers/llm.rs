use reqwest::Client;
use std::time::Duration;

use crate::security::read_api_key_internal;

/// Unified Cloud LLM completion client (OpenAI-Compatible for Gemini/Groq/OpenAI/OpenRouter + Anthropic Claude).
pub async fn generate_chat_completion(
    provider_id: &str,
    model: &str,
    base_url: &str,
    system_prompt: &str,
    user_prompt: &str,
    json_mode: bool,
) -> Result<String, String> {
    let api_key = read_api_key_internal(provider_id)?
        .ok_or_else(|| format!("Chưa lưu API Key cho {provider_id}"))?;

    let client = Client::builder()
        .timeout(Duration::from_secs(90))
        .build()
        .map_err(|e| e.to_string())?;

    let base = base_url.trim_end_matches('/');

    if provider_id == "anthropic" {
        let url = format!("{base}/messages");
        let payload = serde_json::json!({
            "model": model,
            "max_tokens": 4096,
            "temperature": 0.2,
            "system": system_prompt,
            "messages": [
                { "role": "user", "content": user_prompt }
            ]
        });

        let resp = client
            .post(&url)
            .header("x-api-key", api_key)
            .header("anthropic-version", "2023-06-01")
            .json(&payload)
            .send()
            .await
            .map_err(|e| e.to_string())?;

        if !resp.status().is_success() {
            let status = resp.status();
            let body = resp.text().await.unwrap_or_default();
            return Err(format!("Anthropic {status}: {body}"));
        }

        let json: serde_json::Value = resp.json().await.map_err(|e| e.to_string())?;
        let text = json["content"][0]["text"]
            .as_str()
            .unwrap_or("")
            .to_string();
        return Ok(text);
    }

    // OpenAI-Compatible (Google Gemini, Groq, OpenAI, OpenRouter)
    let url = format!("{base}/chat/completions");
    let mut payload = serde_json::json!({
        "model": model,
        "temperature": 0.2,
        "messages": [
            { "role": "system", "content": system_prompt },
            { "role": "user", "content": user_prompt }
        ]
    });

    if json_mode && provider_id != "openrouter" {
        payload["response_format"] = serde_json::json!({ "type": "json_object" });
    }

    let resp = client
        .post(&url)
        .bearer_auth(&api_key)
        .json(&payload)
        .send()
        .await
        .map_err(|e| e.to_string())?;

    if !resp.status().is_success() {
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        return Err(format!("{provider_id} LLM {status}: {body}"));
    }

    let json: serde_json::Value = resp.json().await.map_err(|e| e.to_string())?;
    let text = json["choices"][0]["message"]["content"]
        .as_str()
        .unwrap_or("")
        .to_string();
    Ok(text)
}
