use futures_util::StreamExt;
use reqwest::Client;
use serde::Serialize;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter};
use whisper_rs::{
    FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters, WhisperState,
};

pub const DEFAULT_LOCAL_MODEL: &str = "ggml-phowhisper-small-q5_0.bin";

struct ModelCatalogEntry {
    id: &'static str,
    name: &'static str,
    size_mb: u32,
    url: &'static str,
    description: &'static str,
}

const MODEL_CATALOG: &[ModelCatalogEntry] = &[
    ModelCatalogEntry {
        id: "ggml-phowhisper-small-q5_0.bin",
        name: "PhoWhisper Small (VinAI — Mặc định Tiếng Việt)",
        size_mb: 167,
        url: "https://huggingface.co/nhgpv11/PhoWhisper-ggml/resolve/main/ggml-phowhisper-small-q5_0.bin",
        description: "Mô hình của VinAI huấn luyện chuyên trên 84.000 giờ tiếng Việt (~167MB). Chuẩn dấu câu & giọng 3 miền.",
    },
    ModelCatalogEntry {
        id: "ggml-phowhisper-medium-q5_0.bin",
        name: "PhoWhisper Medium (VinAI — Độ chính xác Tiếng Việt cực cao)",
        size_mb: 514,
        url: "https://huggingface.co/nhgpv11/PhoWhisper-ggml/resolve/main/ggml-phowhisper-medium-q5_0.bin",
        description: "Bản nâng cao của VinAI (~514MB) cho hội thoại nhanh, nhiều tiếng ồn hoặc giọng địa phương khó nghe.",
    },
    ModelCatalogEntry {
        id: "ggml-large-v3-turbo-q5_0.bin",
        name: "Whisper Large-v3-Turbo (Đa ngôn ngữ Việt + Anh)",
        size_mb: 547,
        url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo-q5_0.bin",
        description: "Mô hình đa ngôn ngữ thế hệ mới của OpenAI (~547MB), phù hợp họp song ngữ Việt - Anh chuyên sâu.",
    },
    ModelCatalogEntry {
        id: "ggml-base-q5_1.bin",
        name: "Whisper Base (Siêu nhẹ dự phòng)",
        size_mb: 60,
        url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base-q5_1.bin",
        description: "Bản siêu nhẹ (~60MB) cho máy rất yếu, độ chính xác tiếng Việt ở mức cơ bản.",
    },
];

fn lookup_model_url(model_id: &str) -> (&'static str, &'static str) {
    for item in MODEL_CATALOG {
        if item.id == model_id {
            return (item.id, item.url);
        }
    }
    (MODEL_CATALOG[0].id, MODEL_CATALOG[0].url)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalWhisperModelInfo {
    pub id: String,
    pub name: String,
    pub size_mb: u32,
    pub description: String,
    pub downloaded: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WhisperDownloadProgress {
    pub model: String,
    pub percent: u8,
    pub downloaded_mb: f32,
    pub total_mb: f32,
    pub done: bool,
}

pub struct LocalWhisperEngine {
    pub models_dir: PathBuf,
    download_lock: tokio::sync::Mutex<()>,
    cached_session: Arc<Mutex<Option<(String, Arc<WhisperContext>, WhisperState)>>>,
}

#[cfg(target_os = "windows")]
fn set_current_thread_below_normal_priority() {
    unsafe extern "system" {
        fn GetCurrentThread() -> *mut std::ffi::c_void;
        fn SetThreadPriority(h_thread: *mut std::ffi::c_void, n_priority: i32) -> i32;
    }
    const THREAD_PRIORITY_BELOW_NORMAL: i32 = -1;
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
}

impl LocalWhisperEngine {
    pub fn new(app_data_dir: &Path) -> Result<Self, String> {
        whisper_rs::install_logging_hooks();
        let models_dir = app_data_dir.join("models");
        std::fs::create_dir_all(&models_dir)
            .map_err(|e| format!("Cannot create Whisper models dir: {e}"))?;

        Ok(Self {
            models_dir,
            download_lock: tokio::sync::Mutex::new(()),
            cached_session: Arc::new(Mutex::new(None)),
        })
    }

    pub fn catalog(&self) -> Vec<LocalWhisperModelInfo> {
        MODEL_CATALOG
            .iter()
            .map(|item| {
                let path = self.models_dir.join(item.id);
                let downloaded = std::fs::metadata(&path)
                    .map(|m| m.len() > 10 * 1024 * 1024)
                    .unwrap_or(false);
                LocalWhisperModelInfo {
                    id: item.id.to_string(),
                    name: item.name.to_string(),
                    size_mb: item.size_mb,
                    description: item.description.to_string(),
                    downloaded,
                }
            })
            .collect()
    }

    pub async fn ensure_model_downloaded(
        &self,
        app: &AppHandle,
        model_id: &str,
    ) -> Result<PathBuf, String> {
        let (clean_id, url) = lookup_model_url(model_id);
        let target_path = self.models_dir.join(clean_id);

        if std::fs::metadata(&target_path)
            .map(|m| m.len() > 10 * 1024 * 1024)
            .unwrap_or(false)
        {
            return Ok(target_path);
        }

        let _guard = self.download_lock.lock().await;
        if std::fs::metadata(&target_path)
            .map(|m| m.len() > 10 * 1024 * 1024)
            .unwrap_or(false)
        {
            return Ok(target_path);
        }

        let client = Client::builder().build().map_err(|e| e.to_string())?;
        let resp = client
            .get(url)
            .send()
            .await
            .map_err(|e| format!("Không thể tải model Offline ({clean_id}): {e}"))?;

        if !resp.status().is_success() {
            return Err(format!(
                "Máy chủ tải model trả về mã lỗi {}",
                resp.status()
            ));
        }

        let total_bytes = resp.content_length().unwrap_or(175 * 1024 * 1024);
        let total_mb = (total_bytes as f32) / (1024.0 * 1024.0);
        let part_path = self.models_dir.join(format!("{clean_id}.part"));

        let mut file = std::fs::File::create(&part_path)
            .map_err(|e| format!("Không thể tạo file tạm cho model: {e}"))?;

        let mut downloaded: u64 = 0;
        let mut last_percent: u8 = 0;
        let mut stream = resp.bytes_stream();

        let _ = app.emit(
            "whisper://download-progress",
            WhisperDownloadProgress {
                model: clean_id.to_string(),
                percent: 0,
                downloaded_mb: 0.0,
                total_mb,
                done: false,
            },
        );

        while let Some(chunk) = stream.next().await {
            let bytes = chunk.map_err(|e| format!("Lỗi khi tải dữ liệu model: {e}"))?;
            file.write_all(&bytes)
                .map_err(|e| format!("Lỗi ghi file model: {e}"))?;
            downloaded += bytes.len() as u64;

            let pct = ((downloaded as f64 / total_bytes.max(1) as f64) * 100.0)
                .clamp(0.0, 99.0) as u8;
            if pct >= last_percent + 2 || last_percent == 0 {
                last_percent = pct;
                let _ = app.emit(
                    "whisper://download-progress",
                    WhisperDownloadProgress {
                        model: clean_id.to_string(),
                        percent: pct,
                        downloaded_mb: (downloaded as f32) / (1024.0 * 1024.0),
                        total_mb,
                        done: false,
                    },
                );
            }
        }

        file.flush().map_err(|e| e.to_string())?;
        drop(file);

        std::fs::rename(&part_path, &target_path)
            .map_err(|e| format!("Không thể hoàn tất lưu model: {e}"))?;

        let _ = app.emit(
            "whisper://download-progress",
            WhisperDownloadProgress {
                model: clean_id.to_string(),
                percent: 100,
                downloaded_mb: total_mb,
                total_mb,
                done: true,
            },
        );

        Ok(target_path)
    }

    pub async fn transcribe_pcm_i16(
        &self,
        app: &AppHandle,
        model_id: &str,
        pcm_i16: Vec<i16>,
    ) -> Result<String, String> {
        let (effective_model, _) = lookup_model_url(model_id);
        let effective_model = effective_model.to_string();

        let model_path = self.ensure_model_downloaded(app, &effective_model).await?;
        let session_arc = self.cached_session.clone();

        tokio::task::spawn_blocking(move || {
            #[cfg(target_os = "windows")]
            set_current_thread_below_normal_priority();

            let mut session_guard = session_arc.lock().map_err(|e| e.to_string())?;

            // Load WhisperContext AND pre-allocated WhisperState ONCE, reusing across all chunks!
            let needs_reload = match session_guard.as_ref() {
                Some((loaded_id, _, _)) => loaded_id != &effective_model,
                None => true,
            };

            if needs_reload {
                let ctx_params = WhisperContextParameters::default();
                let ctx = Arc::new(
                    WhisperContext::new_with_params(&model_path, ctx_params)
                        .map_err(|e| format!("Không thể nạp model Whisper ({effective_model}): {e}"))?,
                );
                let state = ctx
                    .create_state()
                    .map_err(|e| format!("Whisper create_state error: {e}"))?;
                *session_guard = Some((effective_model.clone(), ctx, state));
            }

            let (_, ctx, state) = session_guard.as_mut().unwrap();

            let samples_f32: Vec<f32> = pcm_i16
                .into_iter()
                .map(|s| (s as f32) / 32768.0)
                .collect();

            // Reserve at least 2 physical cores on Windows so Chrome / Meet / Zoom video decoding never stutters!
            // On 12-thread (6-core) i5-12400F, 12 / 3 = 4 threads at BELOW_NORMAL priority -> 0% browser video lag!
            let threads = std::thread::available_parallelism()
                .map(|n| (n.get() / 3).clamp(2, 4) as i32)
                .unwrap_or(4);

            // Dynamic audio_ctx: scale encoder context to actual chunk length instead of padding to 30s (1500 frames)!
            let max_ctx = ctx.model_n_audio_ctx();
            let raw_frames = (samples_f32.len() / 320) as i32 + 64;
            let aligned_ctx = (((raw_frames + 63) / 64) * 64).clamp(128, max_ctx);

            let is_heavy_model =
                effective_model.contains("large") || effective_model.contains("medium");
            let strategy = if is_heavy_model {
                SamplingStrategy::Greedy { best_of: 1 }
            } else {
                SamplingStrategy::BeamSearch {
                    beam_size: 2,
                    patience: -1.0,
                }
            };

            let mut params = FullParams::new(strategy);
            params.set_n_threads(threads);
            params.set_audio_ctx(aligned_ctx);
            params.set_language(Some("vi"));
            params.set_translate(false);
            params.set_no_context(true);
            // Keep timestamp anchors ENABLED so Whisper cross-attention never loops/repeats words on mid-stream audio!
            params.set_single_segment(false);
            params.set_no_timestamps(false);
            params.set_max_initial_ts(1.0);
            params.set_entropy_thold(2.2);
            params.set_temperature(0.0);
            params.set_temperature_inc(0.2);
            params.set_print_special(false);
            params.set_print_progress(false);
            params.set_print_realtime(false);
            params.set_print_timestamps(false);
            params.set_suppress_blank(true);
            params.set_suppress_nst(true);

            state
                .full(params, &samples_f32)
                .map_err(|e| format!("Whisper full inference error: {e}"))?;

            let mut parts = Vec::new();
            for segment in state.as_iter() {
                if segment.no_speech_probability() > 0.78 {
                    continue;
                }
                if let Ok(text) = segment.to_str_lossy() {
                    let t = text.trim();
                    if !t.is_empty() && !is_common_hallucination(t) {
                        parts.push(t.to_string());
                    }
                }
            }

            Ok(collapse_repeated_phrases(&parts.join(" ")))
        })
        .await
        .map_err(|e| format!("Whisper worker join error: {e}"))?
    }
}

/// Removes accidental consecutive n-gram stutter loops (e.g. "cái này cái này cái này" -> "cái này")
fn collapse_repeated_phrases(input: &str) -> String {
    let words: Vec<&str> = input.split_whitespace().collect();
    if words.len() < 4 {
        return input.to_string();
    }

    let mut out: Vec<&str> = Vec::with_capacity(words.len());
    let mut i = 0usize;

    while i < words.len() {
        let mut skipped = false;
        // Check 1..=4 word immediate repetitions occurring >= 2 extra times (or >= 1 for 2..=4 word phrases)
        for n in (1..=4).rev() {
            if out.len() >= n && i + n <= words.len() {
                let prev_slice = &out[out.len() - n..];
                let next_slice = &words[i..i + n];
                let eq = prev_slice.iter().zip(next_slice.iter()).all(|(a, b)| {
                    a.trim_matches(|c: char| c.is_ascii_punctuation())
                        .eq_ignore_ascii_case(b.trim_matches(|c: char| c.is_ascii_punctuation()))
                        && a.to_lowercase() == b.to_lowercase()
                });

                if eq {
                    // For single word (n == 1), allow normal Vietnamese reduplication (e.g. "từ từ", "nhỏ nhỏ", "luôn luôn")
                    // Only collapse n == 1 if it repeats 3+ times in a row!
                    if n == 1 {
                        if out.len() >= 2
                            && out[out.len() - 2].to_lowercase() == words[i].to_lowercase()
                        {
                            i += 1;
                            skipped = true;
                            break;
                        }
                    } else {
                        i += n;
                        skipped = true;
                        break;
                    }
                }
            }
        }
        if !skipped {
            out.push(words[i]);
            i += 1;
        }
    }

    out.join(" ")
}

fn is_common_hallucination(text: &str) -> bool {
    let lower = text.to_lowercase();
    let junk = [
        "hãy subscribe cho kênh",
        "cảm ơn các bạn đã xem video",
        "cảm ơn các bạn đã theo dõi",
        "ghiền mì gõ",
        "la la school",
        "subtitles by",
        "amara.org",
    ];
    junk.iter().any(|p| lower.contains(p))
}

#[tauri::command]
pub fn list_local_whisper_models(
    engine: tauri::State<'_, LocalWhisperEngine>,
) -> Vec<LocalWhisperModelInfo> {
    engine.catalog()
}

#[tauri::command]
pub async fn download_local_whisper_model(
    app: AppHandle,
    engine: tauri::State<'_, LocalWhisperEngine>,
    model_id: String,
) -> Result<String, String> {
    let path = engine.ensure_model_downloaded(&app, &model_id).await?;
    Ok(path.to_string_lossy().to_string())
}
