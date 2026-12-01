use earshot::{segments, SegmenterOptions};
use serde::Serialize;
use std::io::Cursor;
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    mpsc, Arc, Mutex,
};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};
use wasapi::{
    AudioCaptureClient, AudioClient, DeviceEnumerator, Direction, SampleType, StreamMode,
    WaveFormat,
};

use crate::providers::local_whisper::LocalWhisperEngine;
use crate::providers::stt::transcribe_wav_bytes;
use crate::storage::DbState;

const TARGET_SAMPLE_RATE: u32 = 16_000;
const MIN_CHUNK_SAMPLES: usize = 16_000 * 5; // 5.0s minimum before checking for a natural phrase pause
const MAX_CHUNK_SAMPLES: usize = 16_000 * 11; // 11.0s max continuous speech -> split cleanly at quietest breath valley
const PAUSE_TAIL_SAMPLES: usize = 16_000 * 32 / 100; // 320ms pause tail
const SILENCE_PAD_SAMPLES: usize = 4_000; // 250ms clean silence pad before & after every Whisper chunk!

// 500ms ring buffer in 100ns units -> eliminates any possibility of WASAPI buffer overrun!
const WASAPI_BUFFER_DURATION_HNS: i64 = 5_000_000;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioDeviceInfo {
    pub id: String,
    pub name: String,
    pub is_default: bool,
    pub kind: String, // "input" | "output"
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioLevelsPayload {
    pub mic_level: f32,
    pub loopback_level: f32,
    pub elapsed_secs: u64,
    pub is_recording: bool,
    pub mic_device: Option<String>,
    pub loopback_device: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptSegmentPayload {
    pub id: String,
    pub speaker: String,
    pub timestamp: String,
    pub start_secs: u64,
    pub end_secs: u64,
    pub text: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptStatusPayload {
    pub level: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SttProcessingPayload {
    pub pending_jobs: usize,
}

pub struct RecorderState {
    stop_tx: Mutex<Option<mpsc::Sender<()>>>,
    is_recording: Arc<AtomicBool>,
}

impl Default for RecorderState {
    fn default() -> Self {
        Self {
            stop_tx: Mutex::new(None),
            is_recording: Arc::new(AtomicBool::new(false)),
        }
    }
}

/// Enumerates all active Windows WASAPI Input (Mic) and Output (Loopback) endpoints with stable Endpoint IDs.
#[tauri::command]
pub fn list_audio_devices() -> Result<Vec<AudioDeviceInfo>, String> {
    let _ = wasapi::initialize_mta();
    let enumerator =
        DeviceEnumerator::new().map_err(|e| format!("WASAPI DeviceEnumerator error: {e}"))?;

    let mut devices = Vec::new();

    let default_in_id = enumerator
        .get_default_device(Direction::Capture)
        .and_then(|d| d.get_id())
        .ok();
    let default_out_id = enumerator
        .get_default_device(Direction::Render)
        .and_then(|d| d.get_id())
        .ok();

    if let Ok(col) = enumerator.get_device_collection(Direction::Capture) {
        let count = col.get_nbr_devices().unwrap_or(0);
        for idx in 0..count {
            if let Ok(dev) = col.get_device_at_index(idx) {
                if let (Ok(id), Ok(name)) = (dev.get_id(), dev.get_friendlyname()) {
                    devices.push(AudioDeviceInfo {
                        is_default: default_in_id.as_deref() == Some(id.as_str()),
                        id,
                        name,
                        kind: "input".to_string(),
                    });
                }
            }
        }
    }

    if let Ok(col) = enumerator.get_device_collection(Direction::Render) {
        let count = col.get_nbr_devices().unwrap_or(0);
        for idx in 0..count {
            if let Ok(dev) = col.get_device_at_index(idx) {
                if let (Ok(id), Ok(name)) = (dev.get_id(), dev.get_friendlyname()) {
                    devices.push(AudioDeviceInfo {
                        is_default: default_out_id.as_deref() == Some(id.as_str()),
                        id,
                        name,
                        kind: "output".to_string(),
                    });
                }
            }
        }
    }

    Ok(devices)
}

#[tauri::command]
pub fn get_recording_state(recorder: tauri::State<'_, RecorderState>) -> bool {
    recorder.is_recording.load(Ordering::Relaxed)
}

#[tauri::command]
pub fn start_recording(
    app: AppHandle,
    recorder: tauri::State<'_, RecorderState>,
    db: tauri::State<'_, DbState>,
) -> Result<(), String> {
    if recorder.is_recording.load(Ordering::SeqCst) {
        return Ok(());
    }

    let routing = db.get_audio_routing_internal();
    if routing.mic_device_id == "disabled" && routing.loopback_device_id == "disabled" {
        return Err(
            "Bạn đang tắt cả hai kênh Microphone và Âm thanh Người tham gia. Hãy bật ít nhất 1 nguồn âm thanh.".to_string(),
        );
    }

    let (stop_tx, stop_rx) = mpsc::channel::<()>();
    {
        let mut guard = recorder.stop_tx.lock().map_err(|e| e.to_string())?;
        *guard = Some(stop_tx);
    }
    recorder.is_recording.store(true, Ordering::SeqCst);
    let is_recording_flag = recorder.is_recording.clone();

    std::thread::spawn(move || {
        run_wasapi_polling_thread(
            app,
            stop_rx,
            is_recording_flag,
            routing.mic_device_id,
            routing.loopback_device_id,
        );
    });

    Ok(())
}

#[tauri::command]
pub fn stop_recording(recorder: tauri::State<'_, RecorderState>) -> Result<(), String> {
    let mut guard = recorder.stop_tx.lock().map_err(|e| e.to_string())?;
    if let Some(tx) = guard.take() {
        let _ = tx.send(());
    }
    recorder.is_recording.store(false, Ordering::SeqCst);
    Ok(())
}

struct PollingEndpoint {
    name: String,
    audio_client: AudioClient,
    capture_client: AudioCaptureClient,
}

/// Opens either a user-selected Windows WASAPI Endpoint ID (independent of Windows Default!)
/// or the default endpoint in **PollingShared** mode, and flushes initial resampler warmup transients!
fn open_wasapi_polling_endpoint(
    enumerator: &DeviceEnumerator,
    endpoint_dir: Direction,
    requested_device_id: &str,
) -> Result<Option<PollingEndpoint>, String> {
    if requested_device_id == "disabled" {
        return Ok(None);
    }

    let device = if requested_device_id != "default" && !requested_device_id.trim().is_empty() {
        match enumerator.get_device(requested_device_id) {
            Ok(dev) => dev,
            Err(err) => {
                tracing::warn!(
                    "Requested device {requested_device_id} unavailable ({err}), falling back to default"
                );
                enumerator
                    .get_default_device(endpoint_dir)
                    .map_err(|e| format!("WASAPI get_default_device({endpoint_dir}) error: {e}"))?
            }
        }
    } else {
        enumerator
            .get_default_device(endpoint_dir)
            .map_err(|e| format!("WASAPI get_default_device({endpoint_dir}) error: {e}"))?
    };

    let name = device
        .get_friendlyname()
        .unwrap_or_else(|_| format!("Windows {endpoint_dir}"));

    let mut audio_client = device
        .get_iaudioclient()
        .map_err(|e| format!("WASAPI get_iaudioclient({name}) error: {e}"))?;

    let desired_format = WaveFormat::new(
        16,
        16,
        SampleType::Int,
        TARGET_SAMPLE_RATE as usize,
        1,
        None,
    );

    let mode = StreamMode::PollingShared {
        autoconvert: true,
        buffer_duration_hns: WASAPI_BUFFER_DURATION_HNS,
    };

    audio_client
        .initialize_client(&desired_format, Direction::Capture, mode, None)
        .map_err(|e| format!("WASAPI initialize_client({name}) error: {e}"))?;

    let capture_client = audio_client
        .get_audiocaptureclient()
        .map_err(|e| format!("WASAPI get_audiocaptureclient({name}) error: {e}"))?;

    audio_client
        .start_stream()
        .map_err(|e| format!("WASAPI start_stream({name}) error: {e}"))?;

    // Flush initial 30ms hardware/SRC transient packet when tapping into an already-playing audio stream!
    std::thread::sleep(Duration::from_millis(30));
    let mut discard = vec![0u8; 32_768];
    while let Ok(Some(frames)) = capture_client.get_next_packet_size() {
        if frames == 0 {
            break;
        }
        if capture_client.read_from_device(&mut discard).is_err() {
            break;
        }
    }

    Ok(Some(PollingEndpoint {
        name,
        audio_client,
        capture_client,
    }))
}

fn drain_endpoint_packets(
    endpoint: &PollingEndpoint,
    scratch_bytes: &mut [u8],
    dst_pcm: &mut Vec<i16>,
) -> Option<f32> {
    let mut sum_sq = 0.0f64;
    let mut total_samples = 0usize;

    loop {
        let next_frames = match endpoint.capture_client.get_next_packet_size() {
            Ok(Some(0)) | Ok(None) => break,
            Ok(Some(n)) => n,
            Err(_) => break,
        };

        let needed_bytes = (next_frames as usize) * 2;
        if needed_bytes > scratch_bytes.len() {
            let mut dyn_buf = vec![0u8; needed_bytes];
            let Ok((frames_read, info)) = endpoint.capture_client.read_from_device(&mut dyn_buf)
            else {
                break;
            };
            append_pcm16_bytes(
                &dyn_buf[..(frames_read as usize) * 2],
                info.flags.silent,
                dst_pcm,
                &mut sum_sq,
                &mut total_samples,
            );
        } else {
            let Ok((frames_read, info)) =
                endpoint.capture_client.read_from_device(scratch_bytes)
            else {
                break;
            };
            append_pcm16_bytes(
                &scratch_bytes[..(frames_read as usize) * 2],
                info.flags.silent,
                dst_pcm,
                &mut sum_sq,
                &mut total_samples,
            );
        }
    }

    if total_samples > 0 {
        let rms = (sum_sq / (total_samples as f64)).sqrt() as f32;
        Some((rms * 4.2).clamp(0.0, 1.0))
    } else {
        None
    }
}

#[inline]
fn append_pcm16_bytes(
    raw_bytes: &[u8],
    is_silent: bool,
    dst_pcm: &mut Vec<i16>,
    sum_sq: &mut f64,
    total_samples: &mut usize,
) {
    let sample_count = raw_bytes.len() / 2;
    if sample_count == 0 {
        return;
    }

    if is_silent {
        dst_pcm.resize(dst_pcm.len() + sample_count, 0);
        *total_samples += sample_count;
        return;
    }

    dst_pcm.reserve(sample_count);
    for pair in raw_bytes.chunks_exact(2) {
        let s = i16::from_le_bytes([pair[0], pair[1]]);
        let f = (s as f64) / 32768.0;
        *sum_sq += f * f;
        dst_pcm.push(s);
    }
    *total_samples += sample_count;
}

/// Finds the center sample index of the quietest `window`-sample micro-pause within `[search_start..samples.len()]`.
fn find_quietest_valley_custom(samples: &[i16], search_start: usize, window: usize, step: usize) -> usize {
    if samples.len() <= search_start + window {
        return samples.len();
    }

    let mut best_energy = f64::MAX;
    let mut best_cut = search_start;

    let mut pos = search_start;
    while pos + window <= samples.len() {
        let slice = &samples[pos..pos + window];
        let energy: f64 = slice
            .iter()
            .map(|&s| {
                let f = (s as f64) / 32768.0;
                f * f
            })
            .sum();
        if energy < best_energy {
            best_energy = energy;
            best_cut = pos + window / 2;
        }
        pos += step;
    }

    best_cut
}

fn compute_rms(slice: &[i16]) -> f64 {
    if slice.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = slice
        .iter()
        .map(|&s| {
            let f = (s as f64) / 32768.0;
            f * f
        })
        .sum();
    (sum_sq / (slice.len() as f64)).sqrt()
}

/// Adaptive sentence-pause & clean zero-overlap valley cutter:
/// - Detects natural pauses even when background music (BGM) is playing (`tail_rms < chunk_rms * 0.30`).
/// - Cuts cleanly at `cut_idx` WITHOUT chopped 120ms overlap stubs that cause word repetition!
fn try_pop_ready_vec(buf: &mut Vec<i16>, stt_busy: bool) -> Option<Vec<i16>> {
    let len = buf.len();
    let min_samples = if stt_busy {
        16_000 * 9
    } else {
        MIN_CHUNK_SAMPLES
    };
    let max_samples = if stt_busy {
        16_000 * 18
    } else {
        MAX_CHUNK_SAMPLES
    };

    if len < min_samples {
        return None;
    }

    let chunk_rms = compute_rms(buf);
    let tail_start = len.saturating_sub(PAUSE_TAIL_SAMPLES);
    let tail_rms = compute_rms(&buf[tail_start..]);

    // Adaptive pause check works both in quiet rooms (< 0.013) AND over background video music (< 30% of speech RMS)!
    if tail_rms < 0.013 || (chunk_rms > 0.025 && tail_rms < chunk_rms * 0.30) {
        return Some(std::mem::take(buf));
    }

    if len >= max_samples {
        let search_from = len.saturating_sub(48_000).max(min_samples);
        let search_limit = len.saturating_sub(3_200).max(search_from);
        let cut_idx = find_quietest_valley_custom(&buf[..search_limit], search_from, 1_600, 320);

        // Clean zero-overlap split right at the center of the quietest breath valley -> ZERO boundary word repetition!
        let remainder = buf.split_off(cut_idx.min(buf.len()));
        let popped = std::mem::replace(buf, remainder);
        return Some(popped);
    }

    None
}

/// Prepares voiced PCM for Whisper:
/// 1. If `is_first_chunk` started right in the middle of ongoing loud speech, trims the initial chopped half-syllable
///    up to the first micro-valley within the opening 400ms so Whisper never chokes on a broken half-word!
/// 2. Applies gentle 20ms fade-in & fade-out ramps + 250ms clean digital silence padding on both ends!
fn extract_voiced_pcm(samples: &[i16], is_first_chunk: bool) -> Option<Vec<i16>> {
    if samples.len() < 6_400 {
        return None;
    }

    // If recording started while speech was ALREADY playing loudly, align start to the first syllable dip in [0..400ms]
    let aligned_input = if is_first_chunk && samples.len() > 12_800 {
        let opening_rms = compute_rms(&samples[..1_600]); // first 100ms
        if opening_rms > 0.018 {
            let valley = find_quietest_valley_custom(&samples[..6_400], 0, 800, 160);
            &samples[valley..]
        } else {
            samples
        }
    } else {
        samples
    };

    let detected: Vec<_> = segments(aligned_input, &SegmenterOptions::default()).collect();
    if detected.is_empty() {
        return None;
    }

    let total_voiced_samples: usize = detected.iter().map(|s| s.duration_samples()).sum();
    if total_voiced_samples < 5_200 {
        return None;
    }

    let first_start = detected
        .first()?
        .as_sample_range()
        .start
        .saturating_sub(2_400);
    let last_end = (detected.last()?.as_sample_range().end + 3_200).min(aligned_input.len());

    let trimmed = &aligned_input[first_start..last_end];
    if trimmed.len() < 5_200 {
        return None;
    }

    let max_abs = trimmed
        .iter()
        .map(|&s| (s as i32).unsigned_abs())
        .max()
        .unwrap_or(1) as f32;
    let peak = max_abs / 32768.0;
    let target_gain = if peak > 0.01 && peak < 0.65 {
        (0.75 / peak).clamp(1.0, 5.0)
    } else {
        1.0
    };

    let fade_len = 320usize.min(trimmed.len() / 4); // 20ms smooth ramp
    let mut out = Vec::with_capacity(trimmed.len() + SILENCE_PAD_SAMPLES * 2);

    // 250ms leading clean silence so Whisper's mel conv1d & <|0.00|> anchor cleanly even on mid-stream audio!
    out.resize(SILENCE_PAD_SAMPLES, 0);

    for (i, &s) in trimmed.iter().enumerate() {
        let mut amp = (s as f32) * target_gain;
        if i < fade_len {
            amp *= (i as f32) / (fade_len as f32);
        } else if i >= trimmed.len() - fade_len {
            let rem = trimmed.len() - 1 - i;
            amp *= (rem as f32) / (fade_len as f32);
        }
        out.push(amp.clamp(-32767.0, 32767.0) as i16);
    }

    // 250ms trailing clean silence
    out.resize(out.len() + SILENCE_PAD_SAMPLES, 0);

    Some(out)
}

fn encode_pcm_to_wav(voiced_pcm: &[i16]) -> Option<Vec<u8>> {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: TARGET_SAMPLE_RATE,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };

    let mut cursor = Cursor::new(Vec::with_capacity(voiced_pcm.len() * 2 + 64));
    {
        let mut writer = hound::WavWriter::new(&mut cursor, spec).ok()?;
        for &sample in voiced_pcm {
            writer.write_sample(sample).ok()?;
        }
        writer.finalize().ok()?;
    }

    Some(cursor.into_inner())
}

fn format_mm_ss(secs: u64) -> String {
    format!("{:02}:{:02}", secs / 60, secs % 60)
}

fn dispatch_chunk_for_stt(
    app: AppHandle,
    samples: Vec<i16>,
    speaker: &'static str,
    chunk_start_secs: u64,
    chunk_end_secs: u64,
    is_first_chunk: bool,
    pending_jobs: Arc<AtomicUsize>,
) {
    let Some(voiced_pcm) = extract_voiced_pcm(&samples, is_first_chunk) else {
        return;
    };

    let current_pending = pending_jobs.fetch_add(1, Ordering::SeqCst) + 1;
    let _ = app.emit(
        "stt://processing",
        SttProcessingPayload {
            pending_jobs: current_pending,
        },
    );

    let timestamp_str = format_mm_ss(chunk_start_secs);
    tauri::async_runtime::spawn(async move {
        let (stt_provider, stt_model) = {
            let db = app.state::<DbState>();
            db.get_role_or_auto("stt")
        };

        if let Some((provider_id, model, base_url)) =
            stt_provider.map(|(p, m, b)| (p, stt_model.unwrap_or(m), b))
        {
            let stt_result = if provider_id == "whisper_local" {
                let engine = app.state::<LocalWhisperEngine>();
                engine.transcribe_pcm_i16(&app, &model, voiced_pcm).await
            } else {
                match encode_pcm_to_wav(&voiced_pcm) {
                    Some(wav_bytes) => {
                        transcribe_wav_bytes(&provider_id, &model, &base_url, wav_bytes).await
                    }
                    None => Err("Không thể đóng gói WAV".to_string()),
                }
            };

            match stt_result {
                Ok(text) => {
                    let cleaned = text.trim();
                    if !cleaned.is_empty() {
                        let _ = app.emit(
                            "transcript://segment",
                            TranscriptSegmentPayload {
                                id: uuid::Uuid::new_v4().to_string(),
                                speaker: speaker.to_string(),
                                timestamp: timestamp_str,
                                start_secs: chunk_start_secs,
                                end_secs: chunk_end_secs.max(chunk_start_secs + 1),
                                text: cleaned.to_string(),
                            },
                        );
                    }
                }
                Err(err) => {
                    let _ = app.emit(
                        "transcript://status",
                        TranscriptStatusPayload {
                            level: "error".to_string(),
                            message: format!("Lỗi STT ({provider_id}): {err}"),
                        },
                    );
                }
            }
        }

        let remaining = pending_jobs
            .fetch_sub(1, Ordering::SeqCst)
            .saturating_sub(1);
        let _ = app.emit(
            "stt://processing",
            SttProcessingPayload {
                pending_jobs: remaining,
            },
        );
    });
}

fn run_wasapi_polling_thread(
    app: AppHandle,
    stop_rx: mpsc::Receiver<()>,
    is_recording_flag: Arc<AtomicBool>,
    mic_device_id: String,
    loopback_device_id: String,
) {
    let _ = wasapi::initialize_mta();

    let enumerator = match DeviceEnumerator::new() {
        Ok(e) => e,
        Err(err) => {
            is_recording_flag.store(false, Ordering::SeqCst);
            let _ = app.emit(
                "transcript://status",
                TranscriptStatusPayload {
                    level: "error".to_string(),
                    message: format!("Không thể khởi tạo Windows WASAPI: {err}"),
                },
            );
            return;
        }
    };

    let mic_ep = open_wasapi_polling_endpoint(&enumerator, Direction::Capture, &mic_device_id)
        .ok()
        .flatten();
    let loop_ep =
        open_wasapi_polling_endpoint(&enumerator, Direction::Render, &loopback_device_id)
            .ok()
            .flatten();

    if mic_ep.is_none() && loop_ep.is_none() {
        is_recording_flag.store(false, Ordering::SeqCst);
        let _ = app.emit(
            "transcript://status",
            TranscriptStatusPayload {
                level: "error".to_string(),
                message: "Không mở được nguồn âm thanh nào đã chọn trên Windows.".to_string(),
            },
        );
        return;
    }

    let mic_name = mic_ep.as_ref().map(|e| e.name.clone());
    let loopback_name = loop_ep.as_ref().map(|e| e.name.clone());

    let _ = app.emit(
        "transcript://status",
        TranscriptStatusPayload {
            level: "info".to_string(),
            message: format!(
                "Đang thu âm — Mic: {} | Người tham gia: {}",
                mic_name.as_deref().unwrap_or("Đã tắt"),
                loopback_name.as_deref().unwrap_or("Đã tắt")
            ),
        },
    );

    let mut scratch = vec![0u8; 65_536];
    let mut mic_buf = Vec::<i16>::with_capacity(TARGET_SAMPLE_RATE as usize * 20);
    let mut loop_buf = Vec::<i16>::with_capacity(TARGET_SAMPLE_RATE as usize * 20);
    let mut mic_level = 0.0f32;
    let mut loop_level = 0.0f32;
    let mut is_first_mic_chunk = true;
    let mut is_first_loop_chunk = true;

    let started_at = Instant::now();
    let mut last_ui_emit = Instant::now();
    let mut mic_chunk_start_secs = 0u64;
    let mut loop_chunk_start_secs = 0u64;
    let pending_jobs = Arc::new(AtomicUsize::new(0));

    loop {
        if stop_rx.recv_timeout(Duration::from_millis(20)).is_ok()
            || !is_recording_flag.load(Ordering::Relaxed)
        {
            break;
        }

        if let Some(ref ep) = mic_ep {
            if let Some(lvl) = drain_endpoint_packets(ep, &mut scratch, &mut mic_buf) {
                mic_level = if lvl > mic_level {
                    lvl
                } else {
                    mic_level * 0.8 + lvl * 0.2
                };
            } else {
                mic_level *= 0.90;
            }
        }

        if let Some(ref ep) = loop_ep {
            if let Some(lvl) = drain_endpoint_packets(ep, &mut scratch, &mut loop_buf) {
                loop_level = if lvl > loop_level {
                    lvl
                } else {
                    loop_level * 0.8 + lvl * 0.2
                };
            } else {
                loop_level *= 0.90;
            }
        }

        if last_ui_emit.elapsed() >= Duration::from_millis(140) {
            let elapsed = started_at.elapsed().as_secs();
            let _ = app.emit(
                "audio://levels",
                AudioLevelsPayload {
                    mic_level,
                    loopback_level: loop_level,
                    elapsed_secs: elapsed,
                    is_recording: true,
                    mic_device: mic_name.clone(),
                    loopback_device: loopback_name.clone(),
                },
            );

            let stt_busy = pending_jobs.load(Ordering::Relaxed) > 0;

            if let Some(mic_samples) = try_pop_ready_vec(&mut mic_buf, stt_busy) {
                dispatch_chunk_for_stt(
                    app.clone(),
                    mic_samples,
                    "Tôi",
                    mic_chunk_start_secs,
                    elapsed,
                    is_first_mic_chunk,
                    pending_jobs.clone(),
                );
                is_first_mic_chunk = false;
                mic_chunk_start_secs = elapsed;
            }

            if let Some(loop_samples) = try_pop_ready_vec(&mut loop_buf, stt_busy) {
                dispatch_chunk_for_stt(
                    app.clone(),
                    loop_samples,
                    "Người tham gia",
                    loop_chunk_start_secs,
                    elapsed,
                    is_first_loop_chunk,
                    pending_jobs.clone(),
                );
                is_first_loop_chunk = false;
                loop_chunk_start_secs = elapsed;
            }

            last_ui_emit = Instant::now();
        }
    }

    if let Some(ref ep) = mic_ep {
        let _ = ep.audio_client.stop_stream();
    }
    if let Some(ref ep) = loop_ep {
        let _ = ep.audio_client.stop_stream();
    }

    let final_elapsed = started_at.elapsed().as_secs();
    if !mic_buf.is_empty() {
        dispatch_chunk_for_stt(
            app.clone(),
            mic_buf,
            "Tôi",
            mic_chunk_start_secs,
            final_elapsed,
            is_first_mic_chunk,
            pending_jobs.clone(),
        );
    }
    if !loop_buf.is_empty() {
        dispatch_chunk_for_stt(
            app.clone(),
            loop_buf,
            "Người tham gia",
            loop_chunk_start_secs,
            final_elapsed,
            is_first_loop_chunk,
            pending_jobs.clone(),
        );
    }

    is_recording_flag.store(false, Ordering::SeqCst);
    let _ = app.emit(
        "audio://levels",
        AudioLevelsPayload {
            mic_level: 0.0,
            loopback_level: 0.0,
            elapsed_secs: final_elapsed,
            is_recording: false,
            mic_device: mic_name,
            loopback_device: loopback_name,
        },
    );
    let _ = app.emit(
        "transcript://status",
        TranscriptStatusPayload {
            level: "info".to_string(),
            message: "Đã dừng thu âm.".to_string(),
        },
    );
}
