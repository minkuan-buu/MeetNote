import { create } from "zustand";
import type {
  DialogueTurn,
  MeetingDetail,
  MeetingMinutesItem,
  MeetingSummary,
  MeetingTemplateId,
  TranscriptSegment,
} from "../types/meeting";
import { appendSegmentToTurns, parseTurnsJson } from "../utils/transcriptMerger";

interface AppState {
  activeTab: "workspace" | "settings";
  rightPaneTab: "notes" | "minutes";
  sidebarOpen: boolean;
  isRecording: boolean;

  meetingsList: MeetingSummary[];
  currentMeetingId: string | null;
  meetingTitle: string;
  selectedTemplate: MeetingTemplateId;
  manualNotes: string;
  turns: DialogueTurn[];
  undoTurnsSnapshot: DialogueTurn[] | null;
  minutesList: MeetingMinutesItem[];
  activeMinutesId: string | null;

  setActiveTab: (tab: "workspace" | "settings") => void;
  setRightPaneTab: (tab: "notes" | "minutes") => void;
  setSidebarOpen: (open: boolean) => void;
  setIsRecording: (recording: boolean) => void;

  setMeetingsList: (list: MeetingSummary[]) => void;
  loadMeetingDetail: (detail: MeetingDetail) => void;
  resetToUnselectedDraft: () => void;
  bindCreatedMeetingId: (id: string, title: string) => void;
  setMeetingTitle: (title: string) => void;
  setSelectedTemplate: (template: MeetingTemplateId) => void;
  setManualNotes: (notes: string) => void;

  appendLiveSegment: (seg: TranscriptSegment) => void;
  updateTurnText: (turnId: string, text: string) => void;
  toggleTurnSpeaker: (turnId: string) => void;
  deleteTurn: (turnId: string) => void;
  addManualTurn: (speaker: "Tôi" | "Người tham gia") => void;
  replaceTurnsWithSnapshot: (newTurns: DialogueTurn[]) => void;
  undoCleanTurns: () => void;

  prependGeneratedMinutes: (item: MeetingMinutesItem) => void;
  setActiveMinutesId: (id: string | null) => void;
}

export const useAppStore = create<AppState>((set) => ({
  activeTab: "workspace",
  rightPaneTab: "notes",
  sidebarOpen: true,
  isRecording: false,

  meetingsList: [],
  currentMeetingId: null,
  meetingTitle: "",
  selectedTemplate: "general",
  manualNotes: "- Mục tiêu cuộc họp:\n- Các điểm chính cần chốt:\n",
  turns: [],
  undoTurnsSnapshot: null,
  minutesList: [],
  activeMinutesId: null,

  setActiveTab: (activeTab) => set({ activeTab }),
  setRightPaneTab: (rightPaneTab) => set({ rightPaneTab }),
  setSidebarOpen: (sidebarOpen) => set({ sidebarOpen }),
  setIsRecording: (isRecording) => set({ isRecording }),

  setMeetingsList: (meetingsList) => set({ meetingsList }),

  loadMeetingDetail: (detail) => {
    const parsedTurns = parseTurnsJson(detail.turnsJson);
    const tpl = (detail.template as MeetingTemplateId) || "general";
    const firstMinId = detail.minutesList[0]?.id ?? null;
    set({
      currentMeetingId: detail.id,
      meetingTitle: detail.title,
      selectedTemplate: tpl,
      manualNotes: detail.manualNotes,
      turns: parsedTurns,
      undoTurnsSnapshot: null,
      minutesList: detail.minutesList,
      activeMinutesId: firstMinId,
      rightPaneTab: detail.minutesList.length > 0 ? "minutes" : "notes",
    });
  },

  resetToUnselectedDraft: () =>
    set({
      currentMeetingId: null,
      meetingTitle: "",
      selectedTemplate: "general",
      manualNotes: "- Mục tiêu cuộc họp:\n- Các điểm chính cần chốt:\n",
      turns: [],
      undoTurnsSnapshot: null,
      minutesList: [],
      activeMinutesId: null,
      rightPaneTab: "notes",
    }),

  bindCreatedMeetingId: (id, title) =>
    set({
      currentMeetingId: id,
      meetingTitle: title,
    }),

  setMeetingTitle: (meetingTitle) => set({ meetingTitle }),
  setSelectedTemplate: (selectedTemplate) => set({ selectedTemplate }),
  setManualNotes: (manualNotes) => set({ manualNotes }),

  appendLiveSegment: (seg) =>
    set((state) => ({
      turns: appendSegmentToTurns(state.turns, seg),
    })),

  updateTurnText: (turnId, text) =>
    set((state) => ({
      turns: state.turns.map((t) => (t.id === turnId ? { ...t, text } : t)),
    })),

  toggleTurnSpeaker: (turnId) =>
    set((state) => ({
      turns: state.turns.map((t) =>
        t.id === turnId
          ? {
              ...t,
              speaker: t.speaker === "Tôi" ? "Người tham gia" : "Tôi",
            }
          : t
      ),
    })),

  deleteTurn: (turnId) =>
    set((state) => ({
      turns: state.turns.filter((t) => t.id !== turnId),
    })),

  addManualTurn: (speaker) =>
    set((state) => {
      const lastEnd =
        state.turns.length > 0
          ? state.turns[state.turns.length - 1].endTimestamp
          : "00:00";
      const lastSecs =
        state.turns.length > 0
          ? state.turns[state.turns.length - 1].endSecs
          : 0;
      return {
        turns: [
          ...state.turns,
          {
            id: crypto.randomUUID(),
            speaker,
            startTimestamp: lastEnd,
            endTimestamp: lastEnd,
            startSecs: lastSecs,
            endSecs: lastSecs,
            text: "",
          },
        ],
      };
    }),

  replaceTurnsWithSnapshot: (newTurns) =>
    set((state) => ({
      undoTurnsSnapshot: state.turns,
      turns: newTurns,
    })),

  undoCleanTurns: () =>
    set((state) =>
      state.undoTurnsSnapshot
        ? { turns: state.undoTurnsSnapshot, undoTurnsSnapshot: null }
        : {}
    ),

  prependGeneratedMinutes: (item) =>
    set((state) => {
      const shouldUpgradeTitle =
        state.meetingTitle.startsWith("Cuộc họp ") &&
        !item.title.startsWith("Biên bản cuộc họp") &&
        item.title.trim().length > 0;
      return {
        meetingTitle: shouldUpgradeTitle ? item.title : state.meetingTitle,
        minutesList: [item, ...state.minutesList],
        activeMinutesId: item.id,
        rightPaneTab: "minutes",
      };
    }),

  setActiveMinutesId: (activeMinutesId) => set({ activeMinutesId }),
}));
