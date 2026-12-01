import { invoke } from "@tauri-apps/api/core";
import { save } from "@tauri-apps/plugin-dialog";
import { writeTextFile } from "@tauri-apps/plugin-fs";
import type {
  AudioDeviceInfo,
  AudioRoutingConfig,
  LocalWhisperModelInfo,
  MeetingDetail,
  MeetingMinutesItem,
  MeetingSummary,
  ProviderConnectionResult,
  ProviderKind,
  RoleRouteConfig,
  SystemStatus,
} from "../types/meeting";

export const tauriBridge = {
  getSystemStatus: () => invoke<SystemStatus>("get_system_status"),

  listAudioDevices: () => invoke<AudioDeviceInfo[]>("list_audio_devices"),

  getRecordingState: () => invoke<boolean>("get_recording_state"),

  startRecording: () => invoke<void>("start_recording"),

  stopRecording: () => invoke<void>("stop_recording"),

  saveApiKey: (providerId: string, apiKey: string) =>
    invoke<void>("save_api_key", { providerId, apiKey }),

  hasApiKey: (providerId: string) =>
    invoke<boolean>("has_api_key", { providerId }),

  deleteApiKey: (providerId: string) =>
    invoke<void>("delete_api_key", { providerId }),

  testProviderConnection: (params: {
    providerId: string;
    kind: ProviderKind;
    baseUrl?: string;
    draftApiKey?: string;
  }) => invoke<ProviderConnectionResult>("test_provider_connection", params),

  listLocalWhisperModels: () =>
    invoke<LocalWhisperModelInfo[]>("list_local_whisper_models"),

  downloadLocalWhisperModel: (modelId: string) =>
    invoke<string>("download_local_whisper_model", { modelId }),

  getRoleRouting: () => invoke<RoleRouteConfig[]>("get_role_routing"),

  setRoleRouting: (role: "stt" | "llm", providerId: string, model: string) =>
    invoke<void>("set_role_routing", { role, providerId, model }),

  getAudioRouting: () => invoke<AudioRoutingConfig>("get_audio_routing"),

  setAudioRouting: (micDeviceId: string, loopbackDeviceId: string) =>
    invoke<void>("set_audio_routing", { micDeviceId, loopbackDeviceId }),

  createMeeting: (title?: string) =>
    invoke<MeetingDetail>("create_meeting", { title }),

  listMeetings: () => invoke<MeetingSummary[]>("list_meetings"),

  getMeeting: (meetingId: string) =>
    invoke<MeetingDetail>("get_meeting", { meetingId }),

  updateMeetingSession: (params: {
    meetingId: string;
    title: string;
    template: string;
    manualNotes: string;
    turnsJson: string;
  }) => invoke<void>("update_meeting_session", params),

  deleteMeeting: (meetingId: string) =>
    invoke<void>("delete_meeting", { meetingId }),

  cleanTranscript: (rawTranscript: string) =>
    invoke<string>("clean_transcript", { rawTranscript }),

  generateMeetingMinutes: (params: {
    meetingId: string;
    transcript: string;
    manualNotes: string;
    template: string;
  }) => invoke<MeetingMinutesItem>("generate_meeting_minutes", params),

  exportMarkdownFile: async (defaultTitle: string, markdownContent: string) => {
    const safeName =
      defaultTitle
        .replace(/[<>:"/\\|?*]+/g, "-")
        .trim()
        .slice(0, 80) || "bien-ban-cuoc-hop";

    const filePath = await save({
      defaultPath: `${safeName}.md`,
      filters: [{ name: "Markdown", extensions: ["md"] }],
    });

    if (!filePath) return null;
    await writeTextFile(filePath, markdownContent);
    return filePath;
  },
};
