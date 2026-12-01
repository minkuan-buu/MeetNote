use reqwest::multipart::{Form, Part};
use reqwest::Client;
use std::time::Duration;

use crate::security::read_api_key_internal;

fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;

        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

/// Sends a 16kHz mono WAV buffer to the selected Cloud STT Provider (Groq, Gemini, OpenAI, or Deepgram).
pub async fn transcribe_wav_bytes(
    provider_id: &str,
    model: &str,
    base_url: &str,
    wav_bytes: Vec<u8>,
) -> Result<String, String> {
    let api_key = read_api_key_internal(provider_id)?
        .ok_or_else(|| format!("Chưa lưu API Key cho {provider_id}"))?;

    let client = Client::builder()
        .timeout(Duration::from_secs(45))
        .build()
        .map_err(|e| e.to_string())?;

    let base = base_url.trim_end_matches('/');

    match provider_id {
        "deepgram" => {
            let url = format!(
                "{base}/listen?model={model}&smart_format=true&detect_language=true"
            );
            let resp = client
                .post(&url)
                .header("Authorization", format!("Token {api_key}"))
                .header("Content-Type", "audio/wav")
                .body(wav_bytes)
                .send()
                .await
                .map_err(|e| e.to_string())?;

            if !resp.status().is_success() {
                let status = resp.status();
                let body = resp.text().await.unwrap_or_default();
                return Err(format!("Deepgram {status}: {body}"));
            }

            let json: serde_json::Value = resp.json().await.map_err(|e| e.to_string())?;
            let text = json["results"]["channels"][0]["alternatives"][0]["transcript"]
                .as_str()
                .unwrap_or("")
                .to_string();
            Ok(text)
        }
        "gemini" => {
            let gemini_model = if model.starts_with("gemini") {
                model
            } else {
                "gemini-2.5-flash"
            };
            let url = format!(
                "https://generativelanguage.googleapis.com/v1beta/models/{gemini_model}:generateContent"
            );
            let b64 = encode_base64(&wav_bytes);
            let payload = serde_json::json!({
                "contents": [{
                    "parts": [
                        {
                            "text": "Chép lời chính xác đoạn âm thanh hội thoại sau sang văn bản (giữ nguyên tiếng Việt và thuật ngữ tiếng Anh chuyên ngành, KHÔNG thêm bất kỳ lời giải thích hay tiêu đề nào, nếu chỉ có im lặng hoặc tiếng ồn không rõ lời nói thì trả về chuỗi rỗng)."
                        },
                        {
                            "inline_data": {
                                "mime_type": "audio/wav",
                                "data": b64
                            }
                        }
                    ]
                }],
                "generationConfig": {
                    "temperature": 0.1
                }
            });

            let resp = client
                .post(&url)
                .header("x-goog-api-key", api_key)
                .json(&payload)
                .send()
                .await
                .map_err(|e| e.to_string())?;

            if !resp.status().is_success() {
                let status = resp.status();
                let body = resp.text().await.unwrap_or_default();
                return Err(format!("Gemini STT {status}: {body}"));
            }

            let json: serde_json::Value = resp.json().await.map_err(|e| e.to_string())?;
            let text = json["candidates"][0]["content"]["parts"][0]["text"]
                .as_str()
                .unwrap_or("")
                .to_string();
            Ok(text)
        }
        // Groq & OpenAI Whisper-compatible multipart endpoint
        _ => {
            let url = format!("{base}/audio/transcriptions");
            let stt_model = if model.contains("whisper") || model.contains("transcribe") {
                model.to_string()
            } else if provider_id == "groq" {
                "whisper-large-v3-turbo".to_string()
            } else {
                "whisper-1".to_string()
            };

            let file_part = Part::bytes(wav_bytes)
                .file_name("speech.wav")
                .mime_str("audio/wav")
                .map_err(|e| e.to_string())?;

            let form = Form::new()
                .part("file", file_part)
                .text("model", stt_model)
                .text("response_format", "json")
                .text("temperature", "0")
                .text(
                    "prompt",
                    "Cuộc họp công việc tiếng Việt có pha thuật ngữ công nghệ tiếng Anh.",
                );

            let resp = client
                .post(&url)
                .bearer_auth(api_key)
                .multipart(form)
                .send()
                .await
                .map_err(|e| e.to_string())?;

            if !resp.status().is_success() {
                let status = resp.status();
                let body = resp.text().await.unwrap_or_default();
                return Err(format!("{provider_id} STT {status}: {body}"));
            }

            let json: serde_json::Value = resp.json().await.map_err(|e| e.to_string())?;
            let text = json["text"].as_str().unwrap_or("").to_string();
            Ok(text)
        }
    }
}
