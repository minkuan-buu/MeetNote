export type ProviderKind = "open_ai_compatible" | "anthropic" | "deepgram";

export interface AudioDeviceInfo {
  id: string;
  name: string;
  isDefault: boolean;
  kind: "input" | "output";
}

export interface AudioRoutingConfig {
  micDeviceId: string;
  loopbackDeviceId: string;
}

export interface SystemStatus {
  platform: string;
  arch: string;
  dataDir: string;
  audioBackend: string;
  vadEngine: string;
  keyStorage: string;
  activeSttProvider: string | null;
  activeLlmProvider: string | null;
}

export interface LocalWhisperModelInfo {
  id: string;
  name: string;
  sizeMb: number;
  description: string;
  downloaded: boolean;
}

export interface WhisperDownloadProgress {
  model: string;
  percent: number;
  downloadedMb: number;
  totalMb: number;
  done: boolean;
}

export interface SttProcessingPayload {
  pendingJobs: number;
}

export interface ProviderConnectionResult {
  ok: boolean;
  message: string;
}

export interface AudioLevelsPayload {
  micLevel: number;
  loopbackLevel: number;
  elapsedSecs: number;
  isRecording: boolean;
  micDevice: string | null;
  loopbackDevice: string | null;
}

export interface TranscriptSegment {
  id: string;
  speaker: "Tôi" | "Người tham gia" | string;
  timestamp: string;
  startSecs?: number;
  endSecs?: number;
  text: string;
}

export interface DialogueTurn {
  id: string;
  speaker: "Tôi" | "Người tham gia" | string;
  startTimestamp: string;
  endTimestamp: string;
  startSecs: number;
  endSecs: number;
  text: string;
}

export interface TranscriptStatusPayload {
  level: "info" | "warning" | "error";
  message: string;
}

export interface RoleRouteConfig {
  role: "stt" | "llm" | string;
  providerId: string;
  model: string;
}

export interface MeetingMinutesItem {
  id: string;
  meetingId: string;
  title: string;
  template: string;
  markdown: string;
  createdAt: string;
}

export interface MeetingSummary {
  id: string;
  title: string;
  template: string;
  previewText: string;
  minutesCount: number;
  createdAt: string;
  updatedAt: string;
}

export interface MeetingDetail {
  id: string;
  title: string;
  template: string;
  manualNotes: string;
  turnsJson: string;
  cleanedTranscript: string;
  minutesList: MeetingMinutesItem[];
  createdAt: string;
  updatedAt: string;
}

export type MeetingTemplateId =
  | "general"
  | "daily_standup"
  | "client_meeting"
  | "brainstorming"
  | "interview";

export const TEMPLATE_LABELS: Record<MeetingTemplateId, string> = {
  general: "Biên bản chung",
  daily_standup: "Daily Standup",
  client_meeting: "Họp Khách hàng",
  brainstorming: "Brainstorming",
  interview: "Phỏng vấn ứng viên",
};

export interface ProviderPreset {
  id: string;
  name: string;
  kind: ProviderKind;
  defaultBaseUrl: string;
  sttModel?: string;
  llmModel?: string;
  roles: ("stt" | "llm")[];
}

export const PROVIDER_PRESETS: ProviderPreset[] = [
  {
    id: "gemini",
    name: "Google Gemini",
    kind: "open_ai_compatible",
    defaultBaseUrl: "https://generativelanguage.googleapis.com/v1beta/openai",
    sttModel: "gemini-2.5-flash",
    llmModel: "gemini-2.5-flash",
    roles: ["stt", "llm"],
  },
  {
    id: "groq",
    name: "Groq Cloud (Whisper & Llama)",
    kind: "open_ai_compatible",
    defaultBaseUrl: "https://api.groq.com/openai/v1",
    sttModel: "whisper-large-v3-turbo",
    llmModel: "llama-3.3-70b-versatile",
    roles: ["stt", "llm"],
  },
  {
    id: "openai",
    name: "OpenAI",
    kind: "open_ai_compatible",
    defaultBaseUrl: "https://api.openai.com/v1",
    sttModel: "whisper-1",
    llmModel: "gpt-4o-mini",
    roles: ["stt", "llm"],
  },
  {
    id: "anthropic",
    name: "Anthropic Claude",
    kind: "anthropic",
    defaultBaseUrl: "https://api.anthropic.com/v1",
    llmModel: "claude-3-5-sonnet-latest",
    roles: ["llm"],
  },
  {
    id: "deepgram",
    name: "Deepgram Nova-2",
    kind: "deepgram",
    defaultBaseUrl: "https://api.deepgram.com/v1",
    sttModel: "nova-2",
    roles: ["stt"],
  },
  {
    id: "openrouter",
    name: "OpenRouter",
    kind: "open_ai_compatible",
    defaultBaseUrl: "https://openrouter.ai/api/v1",
    llmModel: "google/gemini-2.5-flash",
    roles: ["llm"],
  },
];
