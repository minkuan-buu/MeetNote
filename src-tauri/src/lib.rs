pub mod audio;
pub mod pipeline;
pub mod providers;
pub mod security;
pub mod storage;

use audio::RecorderState;
use providers::local_whisper::LocalWhisperEngine;
use storage::DbState;
use tauri::{
    menu::{Menu, MenuItem},
    tray::TrayIconBuilder,
    Manager,
};

#[tauri::command]
fn get_system_status(state: tauri::State<'_, DbState>) -> serde_json::Value {
    let (stt_auto, _) = state.get_role_or_auto("stt");
    let (llm_auto, _) = state.get_role_or_auto("llm");

    serde_json::json!({
        "platform": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "dataDir": state.data_dir.to_string_lossy(),
        "audioBackend": "Windows WASAPI (Mic + System Loopback)",
        "vadEngine": "Earshot Neural VAD (16kHz)",
        "keyStorage": "Windows Credential Manager",
        "activeSttProvider": stt_auto.map(|(p, m, _)| {
            if p == "whisper_local" {
                format!("Offline whisper-rs ({m})")
            } else {
                format!("{p} ({m})")
            }
        }),
        "activeLlmProvider": llm_auto
            .map(|(p, m, _)| format!("{p} ({m})"))
            .or_else(|| Some("Chế độ Biên bản Offline".to_string())),
    })
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "meetnote_lib=info".into()),
        )
        .init();

    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_fs::init())
        .setup(|app| {
            let app_data_dir = app
                .path()
                .app_data_dir()
                .map_err(|e| format!("Failed to resolve Windows AppData dir: {e}"))?;

            let whisper_engine = LocalWhisperEngine::new(&app_data_dir)?;
            let db_state = DbState::init(app_data_dir)?;
            app.manage(whisper_engine);
            app.manage(db_state);
            app.manage(RecorderState::default());

            // Windows System Tray setup (Section 6.2)
            let show_item = MenuItem::with_id(app, "show", "Mở MeetNote", true, None::<&str>)?;
            let quit_item = MenuItem::with_id(app, "quit", "Thoát", true, None::<&str>)?;
            let tray_menu = Menu::with_items(app, &[&show_item, &quit_item])?;

            if let Some(icon) = app.default_window_icon().cloned() {
                let _tray = TrayIconBuilder::new()
                    .icon(icon)
                    .tooltip("MeetNote — Sẵn sàng ghi chú cuộc họp")
                    .menu(&tray_menu)
                    .on_menu_event(|app, event| match event.id.as_ref() {
                        "show" => {
                            if let Some(window) = app.get_webview_window("main") {
                                let _ = window.show();
                                let _ = window.set_focus();
                            }
                        }
                        "quit" => app.exit(0),
                        _ => {}
                    })
                    .build(app)?;
            }

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_system_status,
            audio::list_audio_devices,
            audio::get_recording_state,
            audio::start_recording,
            audio::stop_recording,
            security::save_api_key,
            security::has_api_key,
            security::delete_api_key,
            providers::test_provider_connection,
            providers::local_whisper::list_local_whisper_models,
            providers::local_whisper::download_local_whisper_model,
            storage::get_role_routing,
            storage::set_role_routing,
            storage::get_audio_routing,
            storage::set_audio_routing,
            storage::create_meeting,
            storage::list_meetings,
            storage::get_meeting,
            storage::update_meeting_session,
            storage::delete_meeting,
            pipeline::clean_transcript,
            pipeline::generate_meeting_minutes,
        ])
        .run(tauri::generate_context!())
        .expect("error while running MeetNote Tauri application");
}
