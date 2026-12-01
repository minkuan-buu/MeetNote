use serde::{Deserialize, Serialize};

use crate::providers::llm::generate_chat_completion;
use crate::storage::{DbState, MeetingMinutesItem};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscussionTopic {
    pub topic: String,
    #[serde(default)]
    pub points: Vec<String>,
    #[serde(default)]
    pub unresolved_questions: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActionItem {
    pub task: String,
    #[serde(default = "default_unknown")]
    pub assignee: String,
    #[serde(default = "default_unknown")]
    pub deadline: String,
    #[serde(default = "default_priority")]
    pub priority: String,
}

fn default_unknown() -> String {
    "Chưa xác định".to_string()
}

fn default_priority() -> String {
    "Medium".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MeetingMinutes {
    pub meeting_title: String,
    pub executive_summary: String,
    #[serde(default)]
    pub key_discussions: Vec<DiscussionTopic>,
    #[serde(default)]
    pub decisions_made: Vec<String>,
    #[serde(default)]
    pub action_items: Vec<ActionItem>,
}

fn template_instructions(template: &str) -> &'static str {
    match template {
        "daily_standup" => "Tập trung cấu trúc theo Daily Standup: Đã hoàn thành gì, Kế hoạch tiếp theo làm gì, và Vướng mắc (Blockers).",
        "client_meeting" => "Tập trung cấu trúc Họp Khách hàng / Đối tác: Yêu cầu nghiệp vụ mới, Cam kết bàn giao, Chi phí/Thời gian, và Rủi ro cần lưu ý.",
        "brainstorming" => "Tập trung cấu trúc Brainstorming: Các ý tưởng đề xuất, Phân tích Ưu/Nhược điểm từng phương án, và Phương án chốt.",
        "interview" => "Tập trung cấu trúc Phỏng vấn ứng viên: Kinh nghiệm nổi bật, Điểm mạnh/Điểm cần cải thiện, và Đánh giá mức độ phù hợp.",
        _ => "Tập trung cấu trúc Biên bản cuộc họp chuyên nghiệp: Tóm tắt điều hành, Các chủ đề thảo luận chính, Quyết định đã chốt, và Danh sách hành động.",
    }
}

fn strip_code_fences(raw: &str) -> &str {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("```json") {
        rest.trim_end_matches("```").trim()
    } else if let Some(rest) = trimmed.strip_prefix("```") {
        rest.trim_end_matches("```").trim()
    } else {
        trimmed
    }
}

fn render_minutes_to_markdown(m: &MeetingMinutes) -> String {
    let mut md = String::new();
    md.push_str(&format!("# {}\n\n", m.meeting_title));
    md.push_str("## 1. Tóm tắt tổng quan\n");
    md.push_str(&format!("{}\n\n", m.executive_summary));

    if !m.key_discussions.is_empty() {
        md.push_str("## 2. Nội dung thảo luận chính\n");
        for (idx, d) in m.key_discussions.iter().enumerate() {
            md.push_str(&format!("### 2.{}. {}\n", idx + 1, d.topic));
            for p in &d.points {
                md.push_str(&format!("- {p}\n"));
            }
            if !d.unresolved_questions.is_empty() {
                md.push_str("- **Câu hỏi / Vấn đề còn bỏ ngỏ:**\n");
                for q in &d.unresolved_questions {
                    md.push_str(&format!("  - [ ] {q}\n"));
                }
            }
            md.push('\n');
        }
    }

    md.push_str("## 3. Quyết định đã chốt\n");
    if m.decisions_made.is_empty() {
        md.push_str("- Chưa có quyết định chính thức nào được chốt trong phiên này.\n\n");
    } else {
        for dec in &m.decisions_made {
            md.push_str(&format!("- **{dec}**\n"));
        }
        md.push('\n');
    }

    md.push_str("## 4. Công việc cần thực hiện (Action Items)\n");
    if m.action_items.is_empty() {
        md.push_str("- Không có công việc phát sinh.\n");
    } else {
        md.push_str("| Công việc | Người phụ trách | Thời hạn | Ưu tiên |\n");
        md.push_str("| :--- | :--- | :--- | :--- |\n");
        for item in &m.action_items {
            md.push_str(&format!(
                "| {} | {} | {} | {} |\n",
                item.task, item.assignee, item.deadline, item.priority
            ));
        }
    }

    md
}

fn clean_filler_words_offline(raw: &str) -> String {
    let fillers = [
        " à ", " ừm ", " ờ ", " kiểu như là ", " kiểu như ", " thì là ", " nói chung là ",
    ];
    let mut out = Vec::new();
    for line in raw.lines() {
        let mut s = format!(" {line} ");
        for f in fillers {
            s = s.replace(f, " ");
        }
        let normalized = s.split_whitespace().collect::<Vec<_>>().join(" ");
        if !normalized.is_empty() {
            out.push(normalized);
        }
    }
    out.join("\n")
}

fn build_offline_minutes_markdown(transcript: &str, manual_notes: &str, template: &str) -> (String, String) {
    let title = format!(
        "Biên bản cuộc họp Offline ({})",
        chrono::Local::now().format("%d/%m/%Y %H:%M")
    );
    let mut md = String::new();
    md.push_str(&format!("# {title}\n\n"));
    md.push_str(&format!(
        "> *Chế độ Offline (Mẫu: `{template}`): Văn bản giọng nói được bóc băng trực tiếp trên máy bằng `whisper-rs` (`whisper.cpp`). Để AI tự động phân tích sâu và rút trích Action Items thông minh, bạn có thể thêm API Key Cloud (Gemini / Groq / OpenAI / Claude) bất cứ lúc nào.*\n\n"
    ));

    md.push_str("## 1. Ghi chú trọng tâm của bạn\n");
    if manual_notes.trim().is_empty() {
        md.push_str("- *(Chưa có ghi chú tay)*\n\n");
    } else {
        md.push_str(manual_notes.trim());
        md.push_str("\n\n");
    }

    md.push_str("## 2. Nội dung hội thoại đã bóc băng (Offline Whisper)\n");
    if transcript.trim().is_empty() {
        md.push_str("- *(Chưa có nội dung hội thoại thu âm)*\n");
    } else {
        for line in transcript.lines() {
            let trimmed = line.trim();
            if !trimmed.is_empty() {
                md.push_str(&format!("- {trimmed}\n"));
            }
        }
    }

    (title, md)
}

/// Step 1: Rolling-Window / Transcript Paraphrase & Clean (with Offline fallback when no Cloud LLM Key)
#[tauri::command]
pub async fn clean_transcript(
    state: tauri::State<'_, DbState>,
    raw_transcript: String,
) -> Result<String, String> {
    if raw_transcript.trim().is_empty() {
        return Err("Chưa có nội dung hội thoại để làm sạch.".to_string());
    }

    let (llm_route, _) = state.get_role_or_auto("llm");
    let Some((provider_id, model, base_url)) = llm_route else {
        return Ok(clean_filler_words_offline(&raw_transcript));
    };

    let system_prompt = "Bạn là biên tập viên hội thoại chuyên nghiệp. Nhiệm vụ của bạn là viết lại (paraphrase) đoạn transcript thô sang văn phong súc tích, rõ ý, giữ nguyên nhãn người nói ([Tôi], [Người tham gia]) và mốc thời gian:\n\
        1. Loại bỏ từ đệm tiếng Việt (à, ừm, kiểu như, thì là, nói chung là).\n\
        2. Chuẩn hóa thuật ngữ chuyên ngành tiếng Anh bị phiên âm sai (ví dụ: đốt nét -> .NET, rì-át -> React, tây-ri -> Tauri).\n\
        3. Không tóm tắt làm mất ý hay số liệu quan trọng; chỉ trả về nội dung hội thoại đã làm sạch.";

    generate_chat_completion(
        &provider_id,
        &model,
        &base_url,
        system_prompt,
        &raw_transcript,
        false,
    )
    .await
}

/// Steps 2, 3 & 4: Context Merging + Map-Reduce + Structured Output -> Markdown (with Offline fallback)
#[tauri::command]
pub async fn generate_meeting_minutes(
    state: tauri::State<'_, DbState>,
    meeting_id: String,
    transcript: String,
    manual_notes: String,
    template: String,
) -> Result<MeetingMinutesItem, String> {
    if transcript.trim().is_empty() && manual_notes.trim().is_empty() {
        return Err(
            "Cần có ít nhất nội dung Mạch hội thoại hoặc Ghi chú thủ công để tạo biên bản.".to_string(),
        );
    }

    let (llm_route, _) = state.get_role_or_auto("llm");
    let Some((provider_id, model, base_url)) = llm_route else {
        let cleaned = clean_filler_words_offline(&transcript);
        let (title, markdown) = build_offline_minutes_markdown(&cleaned, &manual_notes, &template);
        return state.add_generated_minutes_internal(
            &meeting_id,
            &title,
            &template,
            &manual_notes,
            &cleaned,
            &markdown,
        );
    };

    // Step 3: Map-Reduce summarization if transcript exceeds 16,000 chars
    let effective_transcript = if transcript.chars().count() > 16_000 {
        let chars: Vec<char> = transcript.chars().collect();
        let mut chunk_summaries = Vec::new();
        let step = 14_000usize;
        let mut start = 0usize;
        while start < chars.len() {
            let end = (start + 15_000).min(chars.len());
            let slice: String = chars[start..end].iter().collect();
            let map_sys = "Trích xuất đầy đủ các luận điểm chính, số liệu, quyết định và đầu việc phát sinh trong phân đoạn cuộc họp sau bằng tiếng Việt.";
            let part = generate_chat_completion(&provider_id, &model, &base_url, map_sys, &slice, false).await?;
            chunk_summaries.push(part);
            if end == chars.len() {
                break;
            }
            start += step;
        }
        chunk_summaries.join("\n\n---\n\n")
    } else {
        transcript.clone()
    };

    let tpl_guide = template_instructions(&template);
    let system_prompt = format!(
        "Bạn là Thư ký cuộc họp AI cao cấp. Hãy tổng hợp Biên bản cuộc họp tiếng Việt dựa trên 2 nguồn:\n\
        - `User_Manual_Notes`: Ghi chú tay của người dùng (TRỌNG TÂM ƯU TIÊN CAO NHẤT — dùng Transcript để đắp chi tiết, số liệu, nguyên nhân cho các ý này).\n\
        - `Transcript`: Nội dung hội thoại thu âm từ cuộc họp.\n\n\
        Định hướng mẫu biên bản: {tpl_guide}\n\
        QUY TẮC CHỐNG BỊA ĐẶT: Tuyệt đối KHÔNG tự suy diễn tên người phụ trách hay hạn chót nếu không được nhắc tới — bắt buộc điền \"Chưa xác định\".\n\n\
        BẮT BUỘC trả về DUY NHẤT một chuỗi JSON hợp lệ theo đúng cấu trúc sau (không bọc markdown):\n\
        {{\n\
          \"meeting_title\": \"Tên cuộc họp ngắn gọn sát nội dung\",\n\
          \"executive_summary\": \"Tóm tắt tổng quan 3-5 câu\",\n\
          \"key_discussions\": [\n\
            {{\n\
              \"topic\": \"Chủ đề\",\n\
              \"points\": [\"Luận điểm chi tiết 1\", \"Luận điểm 2\"],\n\
              \"unresolved_questions\": [\"Câu hỏi bỏ ngỏ nếu có\"]\n\
            }}\n\
          ],\n\
          \"decisions_made\": [\"Quyết định chốt\"],\n\
          \"action_items\": [\n\
            {{\n\
              \"task\": \"Đầu việc cụ thể\",\n\
              \"assignee\": \"Chưa xác định\",\n\
              \"deadline\": \"Chưa xác định\",\n\
              \"priority\": \"High | Medium | Low\"\n\
            }}\n\
          ]\n\
        }}"
    );

    let user_prompt = format!(
        "=== USER_MANUAL_NOTES (ƯU TIÊN CAO NHẤT) ===\n{}\n\n=== TRANSCRIPT CUỘC HỌP ===\n{}",
        if manual_notes.trim().is_empty() {
            "(Người dùng không nhập ghi chú tay)"
        } else {
            manual_notes.trim()
        },
        if effective_transcript.trim().is_empty() {
            "(Chưa có bản ghi âm hội thoại)"
        } else {
            effective_transcript.trim()
        }
    );

    let raw_output = generate_chat_completion(
        &provider_id,
        &model,
        &base_url,
        &system_prompt,
        &user_prompt,
        true,
    )
    .await?;

    let cleaned_json = strip_code_fences(&raw_output);
    let (title, markdown) = match serde_json::from_str::<MeetingMinutes>(cleaned_json) {
        Ok(parsed) => {
            let md = render_minutes_to_markdown(&parsed);
            (parsed.meeting_title, md)
        }
        Err(_) => {
            // Graceful fallback if provider returned plain Markdown instead of JSON
            ("Biên bản cuộc họp".to_string(), raw_output)
        }
    };

    state.add_generated_minutes_internal(
        &meeting_id,
        &title,
        &template,
        &manual_notes,
        &effective_transcript,
        &markdown,
    )
}
