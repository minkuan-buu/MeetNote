# Kế Hoạch Triển Khai: Personal AI Meeting Notetaker (Desktop App)

## 1. Tổng Quan Kiến Trúc (Architecture Overview)

Ứng dụng hoạt động theo mô hình **Local-first / Hybrid**: toàn bộ quá trình bắt âm thanh hệ thống, lưu trữ dữ liệu cuộc họp và mã hóa API Key diễn ra ngay trên máy tính cá nhân của người dùng. Phần xử lý Speech-to-Text (STT) và tóm tắt nội dung (LLM) được thiết kế theo mô hình **Provider-Agnostic** (không phụ thuộc nhà cung cấp), cho phép người dùng linh hoạt chuyển đổi giữa nhiều dịch vụ Cloud (OpenAI, Google Gemini, Anthropic Claude, Groq, OpenRouter) hoặc chạy mô hình Local (Ollama, Whisper.cpp).

```
[ Microphone (Bạn) ] ───────┐
                            ├──> [ Audio Capture Engine ] ──> [ Audio Chunks (WAV/PCM) ]
[ System Loopback (Khách) ] ┘                                            │
                                                                         ▼
[ Secure Keychain (OS) ] ───> [ Multi-Provider Gateway ] <── [ STT Engine (Cloud/Local) ]
                                         │                               │
                                         ▼                               ▼
[ User Manual Notes ] ──────> [ LLM Processing Pipeline ] <── [ Raw Diarized Transcript ]
                                 ├─ 1. Paraphrase & Clean
                                 ├─ 2. Context Merging
                                 └─ 3. Structured Minutes (JSON -> MD)
                                         │
                                         ▼
                        [ Local SQLite / Markdown Storage ]
```

## 2. Tech Stack Đề Xuất

| Thành phần | Công nghệ gợi ý | Lý do lựa chọn | 
| ----- | ----- | ----- | 
| **Desktop Framework** | **Tauri v2** (Rust + React/TypeScript) | Nhẹ hơn Electron rất nhiều (~10–20MB RAM), khởi động tức thì, truy cập sâu vào API hệ điều hành để thu âm và lưu trữ bảo mật. | 
| **Audio Capture** | **Rust (`cpal` + OS Native APIs)** | Hỗ trợ thu đồng thời 2 luồng độc lập: **WASAPI** (Windows), **ScreenCaptureKit / CoreAudio** (macOS), **PipeWire** (Linux). | 
| **Speech-to-Text (STT)** | **Hybrid:** `whisper-rs` (Local) + Cloud APIs (Deepgram, OpenAI Whisper, Groq) | Cho phép người dùng chọn chạy offline miễn phí hoặc dùng API tốc độ cao cho tiếng Việt. | 
| **LLM Abstraction** | **Vercel AI SDK** hoặc tự viết Adapter Layer (TypeScript/Rust) | Chuẩn hóa giao tiếp với OpenAI, Gemini, Anthropic, Groq và các endpoint chuẩn OpenAI-compatible (Ollama, LM Studio). | 
| **Lưu trữ dữ liệu** | **SQLite** (metadata, lịch sử) + **File `.md`** (nội dung note) | Dễ dàng đồng bộ với Obsidian, Notion hoặc sao lưu cục bộ. | 
| **Bảo mật API Key** | **OS Keyring (`keyring` crate trong Rust)** | Lưu API Key vào Windows Credential Manager, macOS Keychain hoặc Linux Secret Service thay vì lưu plain-text. | 

## 3. Giải Pháp Cho Người Dùng Nhập Nhiều API Key (BYOK - Bring Your Own Key)

Để người dùng có thể nhập và chuyển đổi linh hoạt giữa nhiều nền tảng (OpenAI, Gemini, Claude, Deepgram, OpenRouter, Ollama...), hệ thống cần thiết kế theo **3 lớp**:

### 3.1. Lớp Giao Diện Quản Lý Cấu Hình (Settings UI)

Thiết kế trang **AI Providers & Keys** theo dạng danh sách các thẻ (Cards) hoặc Tabs theo từng nhà cung cấp:

* **Thông tin mỗi Provider gồm:**
  * `Provider Name`: OpenAI, Google Gemini, Anthropic, Groq, OpenRouter, Custom (OpenAI-Compatible).
  * `API Key Input`: Ô nhập dạng password (ẩn ký tự, có nút hiện/ẩn).
  * `Base URL (Tùy chọn)`: Mặc định điền sẵn endpoint chính thức, cho phép sửa nếu dùng proxy hoặc Ollama (`http://localhost:11434/v1`).
  * `Default Model`: Dropdown chọn model tương ứng (ví dụ: `gemini-2.5-flash`, `gpt-4o-mini`, `claude-3-5-sonnet`, `whisper-large-v3`).
  * `Nút "Test Connection"`: Gửi một request siêu nhẹ (ví dụ: `max_tokens: 1` hoặc gọi endpoint `/models`) để xác thực key hợp lệ ngay khi người dùng nhập.

* **Phân tách vai trò (Role Routing):** Cho phép người dùng chọn nhà cung cấp riêng cho từng tác vụ:
  * *STT Provider:* Ví dụ dùng **Groq (Whisper-large-v3)** hoặc **Deepgram** để bóc băng siêu nhanh.
  * *LLM Summarizer Provider:* Ví dụ dùng **Google Gemini** hoặc **Claude** để tóm tắt và phân tích sâu.

### 3.2. Lớp Lưu Trữ Bảo Mật (Secure Storage)

* **Tuyệt đối không** lưu API Key trực tiếp trong file JSON cấu hình hay `localStorage` của giao diện web.
* Khi người dùng nhấn "Save", Frontend gửi key xuống Backend (Rust) qua IPC Command. Backend lưu key vào **OS Keychain** với định danh `service: "my-meeting-notetaker"`, `account: "openai_api_key"`.
* Khi gọi API, Backend tự đọc key từ Keychain và đính kèm vào Header, Frontend không bao giờ cần giữ key trong bộ nhớ sau khi đã lưu.

### 3.3. Lớp Chuẩn Hóa Giao Tiếp (Provider Adapter Pattern)

Tạo một interface thống nhất ở tầng xử lý để phần logic tóm tắt cuộc họp không cần biết bên dưới đang dùng API của hãng nào:

```typescript
// Định nghĩa chuẩn chung cho mọi LLM Provider
export interface LLMMessage {
  role: 'system' | 'user' | 'assistant';
  content: string;
}

export interface LLMProviderAdapter {
  id: string;
  name: string;
  validateKey(apiKey: string, baseUrl?: string): Promise<boolean>;
  generateSummary(params: {
    apiKey: string;
    model: string;
    messages: LLMMessage[];
    responseSchema?: Record<string, unknown>; // Hỗ trợ Structured Output
    temperature?: number;
  }): Promise<string>;
}
```

**Mẹo tối ưu hóa code:** Hầu hết các nền tảng hiện nay (OpenAI, Groq, OpenRouter, DeepSeek, Ollama, và cả Google Gemini thông qua OpenAI-compatible endpoint) đều hỗ trợ **chuẩn định dạng API của OpenAI**. Bạn chỉ cần viết:
1. **1 Adapter chuẩn OpenAI-Compatible** (dùng được cho OpenAI, Groq, OpenRouter, Ollama, Gemini).
2. **1 Adapter riêng cho Anthropic Claude** (do format header `x-api-key` và cấu trúc JSON của Claude hơi khác).

## 4. Kiến Trúc LLM Pipeline: Paraphrase & Tạo Biên Bản Cuộc Họp

Để khắc phục nhược điểm của Speech-to-Text (văn nói lủng củng, nhiều từ đệm, lặp ý) và biến dữ liệu thô thành **Biên bản cuộc họp (Meeting Minutes)** chuyên nghiệp, hệ thống áp dụng quy trình xử lý 4 bước sau:

### 4.1. Bước 1: Làm sạch & Paraphrase theo Cửa sổ trượt (Rolling Window)
* **Cơ chế:** Cứ mỗi 3–5 phút hội thoại, gửi đoạn transcript mới nhất kèm theo ngữ cảnh tóm tắt của 5 phút trước đó cho LLM.
* **Mục tiêu:** Không tóm tắt quá ngắn làm mất ý, mà **viết lại (paraphrase)** theo văn phong viết súc tích:
  * Loại bỏ từ đệm (*à, ừm, kiểu như, thì là*).
  * Chuẩn hóa thuật ngữ chuyên ngành tiếng Anh pha tiếng Việt bị STT nhận diện sai (ví dụ: *"đốt nét"* $\rightarrow$ *".NET"*, *"rì-át"* $\rightarrow$ *"React"*).
  * Gom các câu nói rời rạc thành từng luận điểm mạch lạc.

### 4.2. Bước 2: Trộn Ngữ Cảnh Ghi Chú Thủ Công (Context Merging)
Cho phép người dùng mở khung soạn thảo Markdown song song để tự gõ nhanh các ý chính (Take Note) trong lúc họp. Khi nhấn **"Tạo Biên Bản"**, LLM nhận đồng thời 2 nguồn dữ liệu:
* `User_Manual_Notes`: Các gạch đầu dòng do người dùng tự gõ (được đánh dấu là **trọng tâm ưu tiên cao nhất**).
* `Cleaned_Transcript`: Nội dung toàn bộ cuộc họp đã làm sạch ở Bước 1.
* **Cách xử lý:** LLM dùng transcript để **"đắp thịt"** (bổ sung chi tiết, nguyên nhân, người phụ trách, số liệu) cho những gạch đầu dòng ngắn gọn của người dùng, đồng thời bổ sung các quyết định quan trọng khác mà người dùng chưa kịp ghi chép.

### 4.3. Bước 3: Xử lý Cuộc Họp Dài (Map-Reduce Summarization)
Đối với các cuộc họp kéo dài 1–3 tiếng (tránh hiện tượng *Lost in the Middle* hoặc tràn Context Window):
1. **Chunking:** Cắt transcript đã làm sạch thành từng phân đoạn 15–20 phút (có gối đầu 1–2 phút để giữ mạch ngữ cảnh).
2. **Map (Chạy song song):** Gọi LLM trích xuất các ý chính, quyết định và công việc phát sinh trong từng phân đoạn.
3. **Reduce (Tổng hợp):** Hợp nhất kết quả từ các phân đoạn, loại bỏ trùng lặp và chuẩn hóa văn phong trước khi xuất bản.

### 4.4. Bước 4: Xuất Biên Bản Có Cấu Trúc (Structured Output & Templates)
Sử dụng tính năng **Structured Outputs (JSON Schema)** của các LLM để ép kết quả trả về đúng định dạng chuẩn, sau đó render thành file Markdown đẹp mắt:

```json
{
  "meeting_title": "Tên cuộc họp tự động đặt dựa trên nội dung",
  "executive_summary": "Tóm tắt tổng quan 3-5 câu về mục đích và kết quả cuộc họp",
  "key_discussions": [
    {
      "topic": "Chủ đề thảo luận 1",
      "points": ["Luận điểm chính A (đã paraphrase)", "Luận điểm chính B"],
      "unresolved_questions": ["Vấn đề còn bỏ ngỏ cần làm rõ"]
    }
  ],
  "decisions_made": [
    "Chốt phương án X với ngân sách Y"
  ],
  "action_items": [
    {
      "task": "Nội dung công việc cụ thể",
      "assignee": "Người phụ trách (hoặc 'Chưa xác định')",
      "deadline": "Thời hạn (nếu có)",
      "priority": "High | Medium | Low"
    }
  ]
}
```

* **Hệ thống Template đa dạng:** Người dùng có thể chọn mẫu biên bản trước hoặc sau cuộc họp (thay đổi System Prompt tương ứng):
  * *Daily Standup:* Đã làm gì – Hôm nay làm gì – Vướng mắc (Blockers).
  * *Họp Khách hàng / Đối tác:* Yêu cầu mới – Cam kết bàn giao – Chi phí/Thời gian – Rủi ro.
  * *Brainstorming:* Ý tưởng đề xuất – Ưu/Nhược điểm – Phương án chốt.
  * *Phỏng vấn ứng viên:* Kinh nghiệm nổi bật – Điểm mạnh/yếu – Đánh giá mức độ phù hợp.
* **Chống AI bịa đặt (Hallucination Guardrail):** Luôn quy định giá trị mặc định là `"Chưa xác định"` cho `assignee` và `deadline` nếu trong cuộc họp không nhắc tới, tránh việc LLM tự suy diễn tên người tham gia.

## 5. Lộ Trình Phát Triển Chi Tiết (6 Tuần)

### Giai đoạn 1: Core Audio Capture (Tuần 1 – 2)
* **Mục tiêu:** Ghi âm được đồng thời giọng nói của bạn và âm thanh từ cuộc họp (Google Meet/Teams/Zoom) mà không bị vọng tiếng (echo).
* **Công việc:**
  * Khởi tạo dự án Tauri + React + TailwindCSS.
  * Viết module Rust thu âm từ thiết bị Input mặc định (Mic) $\rightarrow$ Kênh Trái (Channel 0).
  * Viết module Rust thu âm từ thiết bị Output Loopback (System Audio) $\rightarrow$ Kênh Phải (Channel 1).
  * Đồng bộ tần số lấy mẫu (resample về `16kHz`) và xuất ra file `.wav` tạm thời theo từng phân đoạn 30 giây.

### Giai đoạn 2: Tích Hợp STT & Phân Tách Người Nói (Tuần 3)
* **Mục tiêu:** Chuyển file âm thanh thành văn bản có phân biệt `[Tôi]` và `[Người tham gia]`.
* **Công việc:**
  * Tách file audio 2 kênh thành 2 luồng riêng biệt trước khi gửi đi nhận diện giọng nói.
  * Tích hợp **Voice Activity Detection (VAD)** (dùng `silero-vad`) để cắt bỏ các đoạn im lặng, giúp tiết kiệm 40–60% chi phí gọi API STT và tránh lỗi ảo giác (hallucination) của Whisper.
  * Kết hợp kết quả từ 2 kênh theo mốc thời gian (`timestamp`) để tạo thành đoạn hội thoại thô.

### Giai đoạn 3: Hệ Thống Multi-Provider API & LLM Pipeline (Tuần 4 – 5)
* **Mục tiêu:** Hoàn thiện trang cài đặt API Key, giao diện Take Note song song và bộ xử lý Paraphrase + Biên bản cuộc họp.
* **Công việc:**
  * Xây dựng UI Settings cho phép nhập, lưu (vào OS Keychain), xóa và test API Key của nhiều nền tảng.
  * Xây dựng màn hình họp với 2 cột: Cột trái hiển thị **Live Cleaned Transcript (đã paraphrase)**, cột phải là **Khung Take Note Markdown** cho người dùng gõ tay.
  * Cài đặt thuật toán **Context Merging**, **Map-Reduce** và bộ **Prompt Templates** xuất biên bản JSON $\rightarrow$ Markdown.

### Giai đoạn 4: Trải Nghiệm Người Dùng & Hoàn Thiện (Tuần 6)
* **Mục tiêu:** Biến công cụ thành ứng dụng mượt mà, tiện dụng hằng ngày.
* **Công việc:**
  * **Auto-detect cuộc họp:** Theo dõi tiến trình hệ điều hành (khi micro được kích hoạt bởi Chrome/Teams/Zoom) để hiện thông báo nhỏ góc màn hình: *"Phát hiện cuộc họp đang diễn ra. Bạn có muốn bắt đầu ghi chú?"*.
  * **Chỉnh sửa & Tái tạo biên bản (Regenerate):** Cho phép người dùng đổi Template biên bản (ví dụ từ *General* sang *Client Meeting*) chỉ với 1 cú nhấp chuột sau khi họp xong.
  * **Export & Tích hợp:** Xuất file `.md` vào thư mục Obsidian hoặc copy nhanh định dạng Markdown/Rich Text để gửi qua Slack/Teams/Email.

## 6. Lưu Ý Quan Trọng Khi Triển Khai

1. **Quyền truy cập hệ điều hành (Permissions):**
   * Trên **macOS**, để thu được âm thanh hệ thống qua `ScreenCaptureKit`, ứng dụng bắt buộc phải xin quyền **Screen & System Audio Recording** trong *System Settings > Privacy & Security*.
   * Trên **Windows**, WASAPI Loopback hoạt động trực tiếp mà không cần cài đặt thêm driver ảo (như VB-Cable).
2. **Bảo mật & Quyền riêng tư:**
   * Hiển thị biểu tượng nhỏ (tray icon) hoặc đèn báo trạng thái đang thu âm rõ ràng để người dùng luôn kiểm soát được khi nào micro và loa đang được ghi lại.
3. **Xử lý lỗi API (Fallback):**
   * Cho phép người dùng thiết lập **Fallback Provider** (ví dụ: ưu tiên dùng Gemini Flash, nếu lỗi mạng hoặc hết quota thì tự động chuyển sang OpenAI GPT-4o-mini hoặc model chạy local qua Ollama) để không bao giờ bị mất dữ liệu biên bản sau cuộc họp.