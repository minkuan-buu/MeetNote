use chrono::Utc;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Mutex;

use crate::providers::{default_base_url, default_llm_model, default_stt_model};
use crate::security::read_api_key_internal;

pub struct DbState {
    pub conn: Mutex<Connection>,
    pub data_dir: PathBuf,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoleRouteConfig {
    pub role: String,
    pub provider_id: String,
    pub model: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioRoutingConfig {
    pub mic_device_id: String,      // "default" | "disabled" | WASAPI Endpoint ID
    pub loopback_device_id: String, // "default" | "disabled" | WASAPI Endpoint ID
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeetingMinutesItem {
    pub id: String,
    pub meeting_id: String,
    pub title: String,
    pub template: String,
    pub markdown: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeetingSummary {
    pub id: String,
    pub title: String,
    pub template: String,
    pub preview_text: String,
    pub minutes_count: usize,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeetingDetail {
    pub id: String,
    pub title: String,
    pub template: String,
    pub manual_notes: String,
    pub turns_json: String,
    pub cleaned_transcript: String,
    pub minutes_list: Vec<MeetingMinutesItem>,
    pub created_at: String,
    pub updated_at: String,
}

impl DbState {
    pub fn init(app_data_dir: PathBuf) -> Result<Self, String> {
        std::fs::create_dir_all(&app_data_dir)
            .map_err(|e| format!("Cannot create app data dir: {e}"))?;

        let db_path = app_data_dir.join("meetnote.sqlite3");
        let conn =
            Connection::open(&db_path).map_err(|e| format!("Cannot open SQLite DB: {e}"))?;

        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA foreign_keys = ON;

            CREATE TABLE IF NOT EXISTS meetings (
                id TEXT PRIMARY KEY,
                title TEXT NOT NULL,
                template TEXT NOT NULL DEFAULT 'general',
                manual_notes TEXT NOT NULL DEFAULT '',
                turns_json TEXT NOT NULL DEFAULT '[]',
                cleaned_transcript TEXT NOT NULL DEFAULT '',
                minutes_markdown TEXT NOT NULL DEFAULT '',
                markdown_path TEXT,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS meeting_minutes (
                id TEXT PRIMARY KEY,
                meeting_id TEXT NOT NULL,
                title TEXT NOT NULL,
                template TEXT NOT NULL DEFAULT 'general',
                markdown TEXT NOT NULL,
                created_at TEXT NOT NULL,
                FOREIGN KEY (meeting_id) REFERENCES meetings(id) ON DELETE CASCADE
            );

            CREATE TABLE IF NOT EXISTS provider_configs (
                provider_id TEXT PRIMARY KEY,
                base_url TEXT NOT NULL,
                default_model TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS role_routing (
                role TEXT PRIMARY KEY,
                provider_id TEXT NOT NULL,
                model TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS app_meta (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            ",
        )
        .map_err(|e| format!("SQLite schema migration failed: {e}"))?;

        // Safe column migration for existing DBs created before `turns_json` existed
        let has_turns_col: bool = conn
            .prepare("PRAGMA table_info(meetings)")
            .and_then(|mut s| {
                let names: Vec<String> = s
                    .query_map([], |r| r.get::<_, String>(1))?
                    .flatten()
                    .collect();
                Ok(names.iter().any(|n| n == "turns_json"))
            })
            .unwrap_or(true);

        if !has_turns_col {
            let _ = conn.execute(
                "ALTER TABLE meetings ADD COLUMN turns_json TEXT NOT NULL DEFAULT '[]'",
                [],
            );
        }

        // Backfill legacy `meetings.minutes_markdown` into `meeting_minutes` child table once
        let backfilled: bool = conn
            .query_row(
                "SELECT 1 FROM app_meta WHERE key = 'minutes_table_backfill_v1'",
                [],
                |_| Ok(true),
            )
            .unwrap_or(false);
        if !backfilled {
            if let Ok(mut stmt) = conn.prepare(
                "SELECT id, title, template, minutes_markdown, created_at FROM meetings WHERE minutes_markdown != ''",
            ) {
                let legacy_rows: Vec<(String, String, String, String, String)> = stmt
                    .query_map([], |r| {
                        Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
                    })
                    .map(|iter| iter.flatten().collect())
                    .unwrap_or_default();

                for (m_id, title, tpl, md, created) in legacy_rows {
                    let mm_id = uuid::Uuid::new_v4().to_string();
                    let _ = conn.execute(
                        "INSERT INTO meeting_minutes (id, meeting_id, title, template, markdown, created_at)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                        params![mm_id, m_id, title, tpl, md, created],
                    );
                }
            }
            let _ = conn.execute(
                "INSERT OR IGNORE INTO app_meta (key, value) VALUES ('minutes_table_backfill_v1', '1')",
                [],
            );
        }

        // One-time upgrade from tiny ggml-base to VinAI PhoWhisper Small
        let migrated: bool = conn
            .query_row(
                "SELECT 1 FROM app_meta WHERE key = 'phowhisper_default_v1'",
                [],
                |_| Ok(true),
            )
            .unwrap_or(false);
        if !migrated {
            let _ = conn.execute(
                "UPDATE role_routing SET model = 'ggml-phowhisper-small-q5_0.bin'
                 WHERE role = 'stt' AND provider_id = 'whisper_local' AND model = 'ggml-base-q5_1.bin'",
                [],
            );
            let _ = conn.execute(
                "INSERT OR IGNORE INTO app_meta (key, value) VALUES ('phowhisper_default_v1', '1')",
                [],
            );
        }

        Ok(Self {
            conn: Mutex::new(conn),
            data_dir: app_data_dir,
        })
    }

    pub fn get_audio_routing_internal(&self) -> AudioRoutingConfig {
        let mut mic_id = "default".to_string();
        let mut loop_id = "default".to_string();
        if let Ok(conn) = self.conn.lock() {
            if let Ok(v) = conn.query_row(
                "SELECT value FROM app_meta WHERE key = 'selected_mic_device_id'",
                [],
                |r| r.get::<_, String>(0),
            ) {
                if !v.trim().is_empty() {
                    mic_id = v;
                }
            }
            if let Ok(v) = conn.query_row(
                "SELECT value FROM app_meta WHERE key = 'selected_loopback_device_id'",
                [],
                |r| r.get::<_, String>(0),
            ) {
                if !v.trim().is_empty() {
                    loop_id = v;
                }
            }
        }
        AudioRoutingConfig {
            mic_device_id: mic_id,
            loopback_device_id: loop_id,
        }
    }

    pub fn get_role_or_auto(&self, role: &str) -> (Option<(String, String, String)>, Option<String>) {
        if let Ok(conn) = self.conn.lock() {
            if let Ok((provider_id, model)) = conn.query_row(
                "SELECT provider_id, model FROM role_routing WHERE role = ?1",
                params![role],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
            ) {
                if role == "stt" && provider_id == "whisper_local" {
                    return (
                        Some(("whisper_local".to_string(), model.clone(), "local".to_string())),
                        Some(model),
                    );
                }
                if read_api_key_internal(&provider_id).ok().flatten().is_some() {
                    let base = default_base_url(&provider_id).to_string();
                    return (Some((provider_id, model.clone(), base)), Some(model));
                }
            }
        }

        let candidates: &[&str] = if role == "stt" {
            &["groq", "gemini", "openai", "deepgram"]
        } else {
            &["gemini", "groq", "openai", "anthropic", "openrouter"]
        };

        for &pid in candidates {
            if read_api_key_internal(pid).ok().flatten().is_some() {
                let model = if role == "stt" {
                    default_stt_model(pid).to_string()
                } else {
                    default_llm_model(pid).to_string()
                };
                let base = default_base_url(pid).to_string();
                return (Some((pid.to_string(), model.clone(), base)), Some(model));
            }
        }

        if role == "stt" {
            let default_local = default_stt_model("whisper_local").to_string();
            return (
                Some((
                    "whisper_local".to_string(),
                    default_local.clone(),
                    "local".to_string(),
                )),
                Some(default_local),
            );
        }

        (None, None)
    }

    pub fn create_meeting_internal(&self, custom_title: Option<String>) -> Result<MeetingDetail, String> {
        let id = uuid::Uuid::new_v4().to_string();
        let now_utc = Utc::now().to_rfc3339();
        let default_title = format!(
            "Cuộc họp ngày {}",
            chrono::Local::now().format("%d/%m/%Y %H:%M")
        );
        let title = custom_title
            .filter(|t| !t.trim().is_empty())
            .unwrap_or(default_title);
        let default_notes = "- Mục tiêu cuộc họp:\n- Các điểm chính cần chốt:\n";

        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT INTO meetings (id, title, template, manual_notes, turns_json, cleaned_transcript, minutes_markdown, created_at, updated_at)
             VALUES (?1, ?2, 'general', ?3, '[]', '', '', ?4, ?5)",
            params![id, title, default_notes, now_utc, now_utc],
        )
        .map_err(|e| format!("Failed to create meeting: {e}"))?;

        Ok(MeetingDetail {
            id,
            title,
            template: "general".to_string(),
            manual_notes: default_notes.to_string(),
            turns_json: "[]".to_string(),
            cleaned_transcript: String::new(),
            minutes_list: Vec::new(),
            created_at: now_utc.clone(),
            updated_at: now_utc,
        })
    }

    pub fn add_generated_minutes_internal(
        &self,
        meeting_id: &str,
        generated_title: &str,
        template: &str,
        manual_notes: &str,
        effective_transcript: &str,
        markdown: &str,
    ) -> Result<MeetingMinutesItem, String> {
        let mm_id = uuid::Uuid::new_v4().to_string();
        let now = Utc::now().to_rfc3339();
        let conn = self.conn.lock().map_err(|e| e.to_string())?;

        // Ensure parent meeting exists; if empty/missing, create it first
        let existing_title: Option<String> = conn
            .query_row(
                "SELECT title FROM meetings WHERE id = ?1",
                params![meeting_id],
                |r| r.get(0),
            )
            .ok();

        if let Some(cur_title) = existing_title {
            // Auto-upgrade generic default title ("Cuộc họp ...") to AI's meaningful title!
            let updated_title = if cur_title.starts_with("Cuộc họp ")
                && !generated_title.starts_with("Biên bản cuộc họp")
                && !generated_title.trim().is_empty()
            {
                generated_title
            } else {
                cur_title.as_str()
            };

            conn.execute(
                "UPDATE meetings
                 SET title = ?1, template = ?2, manual_notes = ?3, cleaned_transcript = ?4, minutes_markdown = ?5, updated_at = ?6
                 WHERE id = ?7",
                params![
                    updated_title,
                    template,
                    manual_notes,
                    effective_transcript,
                    markdown,
                    now,
                    meeting_id
                ],
            )
            .map_err(|e| format!("Failed to update meeting metadata: {e}"))?;
        } else {
            conn.execute(
                "INSERT INTO meetings (id, title, template, manual_notes, turns_json, cleaned_transcript, minutes_markdown, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, '[]', ?5, ?6, ?7, ?8)",
                params![
                    meeting_id,
                    generated_title,
                    template,
                    manual_notes,
                    effective_transcript,
                    markdown,
                    now,
                    now
                ],
            )
            .map_err(|e| format!("Failed to insert parent meeting: {e}"))?;
        }

        conn.execute(
            "INSERT INTO meeting_minutes (id, meeting_id, title, template, markdown, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![mm_id, meeting_id, generated_title, template, markdown, now],
        )
        .map_err(|e| format!("Failed to save generated minutes: {e}"))?;

        Ok(MeetingMinutesItem {
            id: mm_id,
            meeting_id: meeting_id.to_string(),
            title: generated_title.to_string(),
            template: template.to_string(),
            markdown: markdown.to_string(),
            created_at: now,
        })
    }
}

fn extract_preview_from_turns_json(turns_json: &str, manual_notes: &str) -> String {
    if let Ok(arr) = serde_json::from_str::<Vec<serde_json::Value>>(turns_json) {
        for item in arr {
            if let Some(text) = item.get("text").and_then(|v| v.as_str()) {
                let t = text.trim();
                if !t.is_empty() {
                    return t.chars().take(90).collect();
                }
            }
        }
    }
    let notes = manual_notes.trim();
    if !notes.is_empty() {
        return notes.chars().take(90).collect();
    }
    "Chưa có nội dung hội thoại".to_string()
}

#[tauri::command]
pub fn get_role_routing(state: tauri::State<'_, DbState>) -> Result<Vec<RoleRouteConfig>, String> {
    let conn = state.conn.lock().map_err(|e| e.to_string())?;
    let mut stmt = conn
        .prepare("SELECT role, provider_id, model FROM role_routing")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |row| {
            Ok(RoleRouteConfig {
                role: row.get(0)?,
                provider_id: row.get(1)?,
                model: row.get(2)?,
            })
        })
        .map_err(|e| e.to_string())?;

    Ok(rows.flatten().collect())
}

#[tauri::command]
pub fn set_role_routing(
    state: tauri::State<'_, DbState>,
    role: String,
    provider_id: String,
    model: String,
) -> Result<(), String> {
    let conn = state.conn.lock().map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT INTO role_routing (role, provider_id, model) VALUES (?1, ?2, ?3)
         ON CONFLICT(role) DO UPDATE SET provider_id = excluded.provider_id, model = excluded.model",
        params![role, provider_id, model],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
pub fn create_meeting(
    state: tauri::State<'_, DbState>,
    title: Option<String>,
) -> Result<MeetingDetail, String> {
    state.create_meeting_internal(title)
}

#[tauri::command]
pub fn list_meetings(state: tauri::State<'_, DbState>) -> Result<Vec<MeetingSummary>, String> {
    let conn = state.conn.lock().map_err(|e| e.to_string())?;
    let mut stmt = conn
        .prepare(
            "SELECT m.id, m.title, m.template, m.turns_json, m.manual_notes, m.created_at, m.updated_at,
                    (SELECT COUNT(*) FROM meeting_minutes mm WHERE mm.meeting_id = m.id) AS minutes_cnt
             FROM meetings m
             ORDER BY m.updated_at DESC
             LIMIT 100",
        )
        .map_err(|e| e.to_string())?;

    let rows = stmt
        .query_map([], |row| {
            let turns_json: String = row.get(3)?;
            let manual_notes: String = row.get(4)?;
            let cnt: i64 = row.get(7)?;
            Ok(MeetingSummary {
                id: row.get(0)?,
                title: row.get(1)?,
                template: row.get(2)?,
                preview_text: extract_preview_from_turns_json(&turns_json, &manual_notes),
                minutes_count: cnt.max(0) as usize,
                created_at: row.get(5)?,
                updated_at: row.get(6)?,
            })
        })
        .map_err(|e| e.to_string())?;

    Ok(rows.flatten().collect())
}

#[tauri::command]
pub fn get_meeting(
    state: tauri::State<'_, DbState>,
    meeting_id: String,
) -> Result<MeetingDetail, String> {
    let conn = state.conn.lock().map_err(|e| e.to_string())?;

    let mut min_stmt = conn
        .prepare(
            "SELECT id, meeting_id, title, template, markdown, created_at
             FROM meeting_minutes
             WHERE meeting_id = ?1
             ORDER BY created_at DESC",
        )
        .map_err(|e| e.to_string())?;

    let minutes_list: Vec<MeetingMinutesItem> = min_stmt
        .query_map(params![meeting_id], |r| {
            Ok(MeetingMinutesItem {
                id: r.get(0)?,
                meeting_id: r.get(1)?,
                title: r.get(2)?,
                template: r.get(3)?,
                markdown: r.get(4)?,
                created_at: r.get(5)?,
            })
        })
        .map_err(|e| e.to_string())?
        .flatten()
        .collect();

    conn.query_row(
        "SELECT id, title, template, manual_notes, turns_json, cleaned_transcript, created_at, updated_at
         FROM meetings WHERE id = ?1",
        params![meeting_id],
        |row| {
            Ok(MeetingDetail {
                id: row.get(0)?,
                title: row.get(1)?,
                template: row.get(2)?,
                manual_notes: row.get(3)?,
                turns_json: row.get(4)?,
                cleaned_transcript: row.get(5)?,
                minutes_list,
                created_at: row.get(6)?,
                updated_at: row.get(7)?,
            })
        },
    )
    .map_err(|e| format!("Không tìm thấy cuộc họp: {e}"))
}

#[tauri::command]
pub fn update_meeting_session(
    state: tauri::State<'_, DbState>,
    meeting_id: String,
    title: String,
    template: String,
    manual_notes: String,
    turns_json: String,
) -> Result<(), String> {
    let now = Utc::now().to_rfc3339();
    let conn = state.conn.lock().map_err(|e| e.to_string())?;
    conn.execute(
        "UPDATE meetings
         SET title = ?1, template = ?2, manual_notes = ?3, turns_json = ?4, updated_at = ?5
         WHERE id = ?6",
        params![title, template, manual_notes, turns_json, now, meeting_id],
    )
    .map_err(|e| format!("Failed to save meeting session: {e}"))?;
    Ok(())
}

#[tauri::command]
pub fn delete_meeting(
    state: tauri::State<'_, DbState>,
    meeting_id: String,
) -> Result<(), String> {
    let conn = state.conn.lock().map_err(|e| e.to_string())?;
    conn.execute("DELETE FROM meeting_minutes WHERE meeting_id = ?1", params![meeting_id])
        .map_err(|e| e.to_string())?;
    conn.execute("DELETE FROM meetings WHERE id = ?1", params![meeting_id])
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
pub fn get_audio_routing(state: tauri::State<'_, DbState>) -> AudioRoutingConfig {
    state.get_audio_routing_internal()
}

#[tauri::command]
pub fn set_audio_routing(
    state: tauri::State<'_, DbState>,
    mic_device_id: String,
    loopback_device_id: String,
) -> Result<(), String> {
    let conn = state.conn.lock().map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT INTO app_meta (key, value) VALUES ('selected_mic_device_id', ?1)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![mic_device_id],
    )
    .map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT INTO app_meta (key, value) VALUES ('selected_loopback_device_id', ?1)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![loopback_device_id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}
