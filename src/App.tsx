import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import {
  Mic,
  Volume2,
  Settings,
  FileText,
  KeyRound,
  CheckCircle2,
  AlertCircle,
  Sparkles,
  Square,
  CircleDot,
  Wand2,
  Download,
  Copy,
  Trash2,
  Loader2,
  Cpu,
  Plus,
  PanelLeftClose,
  PanelLeftOpen,
  MessageSquareText,
  Undo2,
  PencilLine,
  RefreshCw,
} from "lucide-react";
import "./App.css";
import { useAppStore } from "./store/useAppStore";
import { tauriBridge } from "./services/tauriBridge";
import {
  formatTurnsForPipeline,
  parseCleanedTextIntoTurns,
} from "./utils/transcriptMerger";
import {
  PROVIDER_PRESETS,
  TEMPLATE_LABELS,
  type AudioDeviceInfo,
  type AudioLevelsPayload,
  type LocalWhisperModelInfo,
  type MeetingTemplateId,
  type SttProcessingPayload,
  type SystemStatus,
  type TranscriptSegment,
  type TranscriptStatusPayload,
  type WhisperDownloadProgress,
} from "./types/meeting";

function formatClock(totalSecs: number): string {
  const m = Math.floor(totalSecs / 60)
    .toString()
    .padStart(2, "0");
  const s = (totalSecs % 60).toString().padStart(2, "0");
  return `${m}:${s}`;
}

function formatShortDate(iso: string): string {
  try {
    const d = new Date(iso);
    return d.toLocaleString("vi-VN", {
      hour: "2-digit",
      minute: "2-digit",
      day: "2-digit",
      month: "2-digit",
    });
  } catch {
    return "";
  }
}

/**
 * Seamless auto-growing textarea so Vietnamese IME (Unikey/EVKey) works natively without cursor jumps!
 */
function AutoResizeTurnInput({
  value,
  onChange,
  onFocusChange,
}: {
  value: string;
  onChange: (val: string) => void;
  onFocusChange?: (focused: boolean) => void;
}) {
  const ref = useRef<HTMLTextAreaElement | null>(null);

  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    el.style.height = "0px";
    el.style.height = `${Math.max(32, el.scrollHeight)}px`;
  }, [value]);

  return (
    <textarea
      ref={ref}
      rows={1}
      value={value}
      onChange={(e) => onChange(e.target.value)}
      onFocus={() => onFocusChange?.(true)}
      onBlur={() => onFocusChange?.(false)}
      placeholder="Nhập hoặc sửa nội dung đoạn hội thoại..."
      className="w-full resize-none overflow-hidden rounded-lg border border-transparent bg-transparent px-2.5 py-1 text-[14.5px] leading-7 text-slate-100 outline-none transition hover:border-slate-800 focus:border-indigo-500/70 focus:bg-slate-900/70 select-text"
    />
  );
}

export default function App() {
  const {
    activeTab,
    setActiveTab,
    rightPaneTab,
    setRightPaneTab,
    sidebarOpen,
    setSidebarOpen,
    isRecording,
    setIsRecording,
    meetingsList,
    setMeetingsList,
    currentMeetingId,
    loadMeetingDetail,
    resetToUnselectedDraft,
    bindCreatedMeetingId,
    meetingTitle,
    setMeetingTitle,
    selectedTemplate,
    setSelectedTemplate,
    manualNotes,
    setManualNotes,
    turns,
    undoTurnsSnapshot,
    appendLiveSegment,
    updateTurnText,
    toggleTurnSpeaker,
    deleteTurn,
    addManualTurn,
    replaceTurnsWithSnapshot,
    undoCleanTurns,
    minutesList,
    activeMinutesId,
    prependGeneratedMinutes,
    setActiveMinutesId,
  } = useAppStore();

  const transcriptContainerRef = useRef<HTMLDivElement | null>(null);
  const shouldAutoScrollRef = useRef<boolean>(true);
  const isEditingTurnRef = useRef<boolean>(false);
  const initialLoadedRef = useRef<boolean>(false);

  const [systemStatus, setSystemStatus] = useState<SystemStatus | null>(null);
  const [devices, setDevices] = useState<AudioDeviceInfo[]>([]);
  const [localModels, setLocalModels] = useState<LocalWhisperModelInfo[]>([]);
  const [downloadProgress, setDownloadProgress] =
    useState<WhisperDownloadProgress | null>(null);
  const [downloadingModelId, setDownloadingModelId] = useState<string | null>(
    null
  );

  const [savedKeys, setSavedKeys] = useState<Record<string, boolean>>({});
  const [keyInputs, setKeyInputs] = useState<Record<string, string>>({});
  const [testResults, setTestResults] = useState<
    Record<string, { ok: boolean; message: string } | null>
  >({});

  const [levels, setLevels] = useState<AudioLevelsPayload>({
    micLevel: 0,
    loopbackLevel: 0,
    elapsedSecs: 0,
    isRecording: false,
    micDevice: null,
    loopbackDevice: null,
  });
  const [statusBanner, setStatusBanner] =
    useState<TranscriptStatusPayload | null>(null);
  const [isCleaning, setIsCleaning] = useState(false);
  const [isGenerating, setIsGenerating] = useState(false);
  const [pendingSttJobs, setPendingSttJobs] = useState(0);
  const [saveIndicator, setSaveIndicator] = useState<"saved" | "saving">(
    "saved"
  );
  const [copyDone, setCopyDone] = useState(false);

  const [sttProviderId, setSttProviderId] = useState<string>("whisper_local");
  const [localModelId, setLocalModelId] = useState<string>(
    "ggml-phowhisper-small-q5_0.bin"
  );
  const [llmProviderId, setLlmProviderId] = useState<string>("gemini");
  const [selectedMicId, setSelectedMicId] = useState<string>("default");
  const [selectedLoopbackId, setSelectedLoopbackId] =
    useState<string>("default");

  const refreshSystemStatusAndModels = async () => {
    try {
      const [sys, devList, recState, routes, audioRoute, whisperCatalog] =
        await Promise.all([
          tauriBridge.getSystemStatus(),
          tauriBridge.listAudioDevices(),
          tauriBridge.getRecordingState(),
          tauriBridge.getRoleRouting(),
          tauriBridge.getAudioRouting(),
          tauriBridge.listLocalWhisperModels(),
        ]);
      setSystemStatus(sys);
      setDevices(devList);
      setIsRecording(recState);
      setLocalModels(whisperCatalog);
      setSelectedMicId(audioRoute.micDeviceId);
      setSelectedLoopbackId(audioRoute.loopbackDeviceId);

      const sttRoute = routes.find((r) => r.role === "stt");
      if (sttRoute) {
        setSttProviderId(sttRoute.providerId);
        if (sttRoute.providerId === "whisper_local") {
          setLocalModelId(sttRoute.model);
        }
      }
      const llmRoute = routes.find((r) => r.role === "llm");
      if (llmRoute) setLlmProviderId(llmRoute.providerId);

      const keyEntries = await Promise.all(
        PROVIDER_PRESETS.map(async (p) => [
          p.id,
          await tauriBridge.hasApiKey(p.id).catch(() => false),
        ])
      );
      setSavedKeys(Object.fromEntries(keyEntries));
    } catch (err) {
      console.error(err);
    }
  };

  const refreshMeetingsSidebar = async () => {
    const list = await tauriBridge.listMeetings();
    setMeetingsList(list);
    return list;
  };

  // Initial boot: load saved meetings list into Sidebar, starting in clean unselected state
  useEffect(() => {
    const boot = async () => {
      await refreshSystemStatusAndModels();
      await refreshMeetingsSidebar();
      initialLoadedRef.current = true;
    };
    boot().catch(console.error);

    const unlistenLevels = listen<AudioLevelsPayload>(
      "audio://levels",
      (event) => {
        setLevels(event.payload);
        setIsRecording(event.payload.isRecording);
      }
    );

    const unlistenSegment = listen<TranscriptSegment>(
      "transcript://segment",
      (event) => {
        appendLiveSegment(event.payload);
      }
    );

    const unlistenStatus = listen<TranscriptStatusPayload>(
      "transcript://status",
      (event) => {
        setStatusBanner(event.payload);
      }
    );

    const unlistenDownload = listen<WhisperDownloadProgress>(
      "whisper://download-progress",
      (event) => {
        if (event.payload.done) {
          setDownloadProgress(null);
          setDownloadingModelId(null);
          tauriBridge
            .listLocalWhisperModels()
            .then(setLocalModels)
            .catch(console.error);
        } else {
          setDownloadProgress(event.payload);
        }
      }
    );

    const unlistenSttProcessing = listen<SttProcessingPayload>(
      "stt://processing",
      (event) => {
        setPendingSttJobs(event.payload.pendingJobs);
      }
    );

    return () => {
      unlistenLevels.then((fn) => fn());
      unlistenSegment.then((fn) => fn());
      unlistenStatus.then((fn) => fn());
      unlistenDownload.then((fn) => fn());
      unlistenSttProcessing.then((fn) => fn());
    };
  }, [appendLiveSegment, loadMeetingDetail, setIsRecording]);

  // Debounced auto-save of current meeting's edited turns, title, template, and manual notes into SQLite!
  useEffect(() => {
    if (!initialLoadedRef.current || !currentMeetingId) return;
    setSaveIndicator("saving");
    const timer = setTimeout(async () => {
      try {
        await tauriBridge.updateMeetingSession({
          meetingId: currentMeetingId,
          title: meetingTitle.trim() || "Cuộc họp không tên",
          template: selectedTemplate,
          manualNotes,
          turnsJson: JSON.stringify(turns),
        });
        await refreshMeetingsSidebar();
        setSaveIndicator("saved");
      } catch (err) {
        console.error("Auto-save failed:", err);
      }
    }, 450);

    return () => clearTimeout(timer);
  }, [currentMeetingId, meetingTitle, selectedTemplate, manualNotes, turns]);

  // Smooth auto-scroll when live audio appends, paused while user edits a turn or scrolls up
  useEffect(() => {
    if (!isRecording || isEditingTurnRef.current) return;
    const el = transcriptContainerRef.current;
    if (!el || !shouldAutoScrollRef.current) return;
    el.scrollTo({ top: el.scrollHeight, behavior: "smooth" });
  }, [turns, isRecording]);

  const handleTranscriptScroll = () => {
    const el = transcriptContainerRef.current;
    if (!el) return;
    const distanceFromBottom = el.scrollHeight - el.scrollTop - el.clientHeight;
    shouldAutoScrollRef.current = distanceFromBottom < 120;
  };

  // Full transcript always reflects 100% of user's typo corrections & edits!
  const fullEditedTranscript = useMemo(
    () => formatTurnsForPipeline(turns),
    [turns]
  );

  const activeMinutesItem = useMemo(
    () =>
      minutesList.find((m) => m.id === activeMinutesId) ??
      minutesList[0] ??
      null,
    [minutesList, activeMinutesId]
  );

  const flushCurrentSessionNow = async () => {
    if (!currentMeetingId) return;
    await tauriBridge.updateMeetingSession({
      meetingId: currentMeetingId,
      title: meetingTitle.trim() || "Cuộc họp không tên",
      template: selectedTemplate,
      manualNotes,
      turnsJson: JSON.stringify(turns),
    });
  };

  const ensureActiveMeetingSession = async (): Promise<string> => {
    if (currentMeetingId) return currentMeetingId;

    const nowStr = new Date().toLocaleString("vi-VN", {
      day: "2-digit",
      month: "2-digit",
      year: "numeric",
      hour: "2-digit",
      minute: "2-digit",
    });
    const autoTitle = meetingTitle.trim() || `Cuộc họp ngày ${nowStr}`;
    const created = await tauriBridge.createMeeting(autoTitle);

    // Persist any draft notes or turns the user typed before hitting Start Recording / Generate Minutes
    await tauriBridge.updateMeetingSession({
      meetingId: created.id,
      title: created.title,
      template: selectedTemplate,
      manualNotes,
      turnsJson: JSON.stringify(turns),
    });

    bindCreatedMeetingId(created.id, created.title);
    await refreshMeetingsSidebar();
    return created.id;
  };

  const handleCreateNewMeeting = async () => {
    if (isRecording) {
      await tauriBridge.stopRecording();
      setIsRecording(false);
    }
    await flushCurrentSessionNow();
    resetToUnselectedDraft();
  };

  const handleSelectMeeting = async (id: string) => {
    if (isRecording) {
      setStatusBanner({
        level: "warning",
        message: "Hãy dừng thu âm hiện tại trước khi chuyển đổi cuộc họp.",
      });
      return;
    }
    if (id === currentMeetingId) {
      // Clicking the already-selected meeting deselects it back to unselected state
      await flushCurrentSessionNow();
      resetToUnselectedDraft();
      return;
    }
    await flushCurrentSessionNow();
    const detail = await tauriBridge.getMeeting(id);
    loadMeetingDetail(detail);
  };

  const handleDeleteMeeting = async (
    e: React.MouseEvent,
    targetId: string
  ) => {
    e.stopPropagation();
    if (isRecording && targetId === currentMeetingId) {
      setStatusBanner({
        level: "warning",
        message: "Không thể xóa cuộc họp đang thu âm.",
      });
      return;
    }
    await tauriBridge.deleteMeeting(targetId);
    await refreshMeetingsSidebar();
    if (targetId === currentMeetingId) {
      resetToUnselectedDraft();
    }
  };

  const handleToggleRecording = async () => {
    try {
      if (isRecording) {
        await tauriBridge.stopRecording();
        setIsRecording(false);
      } else {
        await ensureActiveMeetingSession();
        setStatusBanner(null);
        shouldAutoScrollRef.current = true;
        await tauriBridge.startRecording();
        setIsRecording(true);
      }
    } catch (err) {
      setStatusBanner({
        level: "error",
        message: `Không thể điều khiển thu âm: ${String(err)}`,
      });
    }
  };

  const handleCleanTranscript = async () => {
    if (!fullEditedTranscript.trim()) return;
    setIsCleaning(true);
    setStatusBanner(null);
    try {
      const cleanedText = await tauriBridge.cleanTranscript(
        fullEditedTranscript
      );
      const updatedTurns = parseCleanedTextIntoTurns(cleanedText, turns);
      replaceTurnsWithSnapshot(updatedTurns);
      setStatusBanner({
        level: "info",
        message:
          "Đã làm sạch câu chữ (bạn vẫn có thể sửa tiếp hoặc bấm Hoàn tác nếu muốn).",
      });
    } catch (err) {
      setStatusBanner({
        level: "error",
        message: String(err),
      });
    } finally {
      setIsCleaning(false);
    }
  };

  const handleGenerateMinutes = async () => {
    setIsGenerating(true);
    setStatusBanner(null);
    try {
      const activeId = await ensureActiveMeetingSession();
      await tauriBridge.updateMeetingSession({
        meetingId: activeId,
        title:
          useAppStore.getState().meetingTitle.trim() || "Cuộc họp không tên",
        template: selectedTemplate,
        manualNotes,
        turnsJson: JSON.stringify(turns),
      });
      const item = await tauriBridge.generateMeetingMinutes({
        meetingId: activeId,
        transcript: fullEditedTranscript,
        manualNotes,
        template: selectedTemplate,
      });
      prependGeneratedMinutes(item);
      await refreshMeetingsSidebar();
      setStatusBanner({
        level: "info",
        message: `Đã tạo và lưu biên bản: "${item.title}"`,
      });
    } catch (err) {
      setStatusBanner({
        level: "error",
        message: String(err),
      });
    } finally {
      setIsGenerating(false);
    }
  };

  const handleCopyMarkdown = async () => {
    if (!activeMinutesItem?.markdown) return;
    await navigator.clipboard.writeText(activeMinutesItem.markdown);
    setCopyDone(true);
    setTimeout(() => setCopyDone(false), 2000);
  };

  const handleExportMarkdown = async () => {
    if (!activeMinutesItem?.markdown) return;
    const savedPath = await tauriBridge.exportMarkdownFile(
      activeMinutesItem.title,
      activeMinutesItem.markdown
    );
    if (savedPath) {
      setStatusBanner({
        level: "info",
        message: `Đã xuất file Markdown tại: ${savedPath}`,
      });
    }
  };

  const handleSaveKey = async (providerId: string) => {
    const val = keyInputs[providerId]?.trim();
    if (!val) return;
    await tauriBridge.saveApiKey(providerId, val);
    setKeyInputs((prev) => ({ ...prev, [providerId]: "" }));
    setSavedKeys((prev) => ({ ...prev, [providerId]: true }));
    await refreshSystemStatusAndModels();
  };

  const handleDeleteKey = async (providerId: string) => {
    await tauriBridge.deleteApiKey(providerId);
    setSavedKeys((prev) => ({ ...prev, [providerId]: false }));
    await refreshSystemStatusAndModels();
  };

  const handleChangeSttRole = async (
    providerId: string,
    customModel?: string
  ) => {
    let model = customModel ?? localModelId;
    if (providerId !== "whisper_local") {
      const preset = PROVIDER_PRESETS.find((p) => p.id === providerId);
      model = preset?.sttModel || "whisper-1";
    }
    await tauriBridge.setRoleRouting("stt", providerId, model);
    setSttProviderId(providerId);
    if (providerId === "whisper_local") setLocalModelId(model);
    await refreshSystemStatusAndModels();
  };

  const handleChangeLlmRole = async (providerId: string) => {
    const preset = PROVIDER_PRESETS.find((p) => p.id === providerId);
    if (!preset) return;
    const model = preset.llmModel || "gemini-2.5-flash";
    await tauriBridge.setRoleRouting("llm", providerId, model);
    setLlmProviderId(providerId);
    await refreshSystemStatusAndModels();
  };

  const handleActivateLocalModel = async (modelId: string) => {
    setDownloadingModelId(modelId);
    try {
      await tauriBridge.downloadLocalWhisperModel(modelId);
      await handleChangeSttRole("whisper_local", modelId);
      setStatusBanner({
        level: "info",
        message: `Đã kích hoạt model Offline: ${modelId}`,
      });
    } catch (err) {
      setStatusBanner({
        level: "error",
        message: String(err),
      });
    } finally {
      setDownloadingModelId(null);
    }
  };

  const handleChangeAudioRouting = async (
    newMicId: string,
    newLoopbackId: string
  ) => {
    setSelectedMicId(newMicId);
    setSelectedLoopbackId(newLoopbackId);
    await tauriBridge.setAudioRouting(newMicId, newLoopbackId);
  };

  const handleTestProvider = async (
    providerId: string,
    kind: (typeof PROVIDER_PRESETS)[number]["kind"],
    baseUrl: string
  ) => {
    const res = await tauriBridge.testProviderConnection({
      providerId,
      kind,
      baseUrl,
      draftApiKey: keyInputs[providerId] || undefined,
    });
    setTestResults((prev) => ({ ...prev, [providerId]: res }));
  };

  const inputs = devices.filter((d) => d.kind === "input");
  const outputs = devices.filter((d) => d.kind === "output");
  const isUsingLocalWhisper = systemStatus?.activeSttProvider?.startsWith(
    "Offline whisper-rs"
  );
  const activeOfflineBadgeLabel = useMemo(() => {
    if (!isUsingLocalWhisper) return null;
    if (localModelId.includes("large-v3-turbo")) {
      return "Whisper Large-v3-Turbo (Offline)";
    }
    if (localModelId.includes("phowhisper-medium")) {
      return "PhoWhisper Medium (Offline)";
    }
    if (localModelId.includes("phowhisper-small")) {
      return "PhoWhisper Small (Offline)";
    }
    if (localModelId.includes("base")) {
      return "Whisper Base (Offline)";
    }
    return `Offline (${localModelId})`;
  }, [isUsingLocalWhisper, localModelId]);
  const activeVoiceDetected =
    isRecording && (levels.micLevel > 0.04 || levels.loopbackLevel > 0.04);

  return (
    <div className="flex h-screen w-screen flex-col bg-slate-950 text-slate-100">
      {/* Top Bar */}
      <header className="flex items-center justify-between border-b border-slate-800 bg-slate-900/90 px-4 py-2.5">
        <div className="flex items-center gap-2.5">
          {activeTab === "workspace" && (
            <button
              onClick={() => setSidebarOpen(!sidebarOpen)}
              title={sidebarOpen ? "Thu gọn danh sách cuộc họp" : "Mở danh sách cuộc họp"}
              className="rounded-lg p-1.5 text-slate-400 hover:bg-slate-800 hover:text-slate-100 cursor-pointer"
            >
              {sidebarOpen ? (
                <PanelLeftClose className="h-4 w-4" />
              ) : (
                <PanelLeftOpen className="h-4 w-4" />
              )}
            </button>
          )}
          <div className="flex h-8 w-8 items-center justify-center rounded-lg bg-indigo-600 font-bold text-white shadow">
            M
          </div>
          <div>
            <div className="flex items-center gap-2">
              <h1 className="text-sm font-semibold tracking-tight">
                MeetNote for Windows
              </h1>
              {isRecording && (
                <span className="flex items-center gap-1.5 rounded-full bg-rose-950/90 border border-rose-700 px-2.5 py-0.5 text-[11px] font-mono text-rose-300">
                  <span className="h-2 w-2 rounded-full bg-rose-500 animate-pulse" />
                  REC {formatClock(levels.elapsedSecs)}
                </span>
              )}
              <span className="text-[11px] text-slate-500">
                {!currentMeetingId
                  ? "• Chưa chọn phiên (Bấm ghi chú để tự tạo mới)"
                  : saveIndicator === "saving"
                  ? "• Đang lưu..."
                  : "• Đã lưu DB"}
              </span>
            </div>
            <p className="text-[11px] text-slate-400">
              STT: {systemStatus?.activeSttProvider ?? "Offline whisper-rs"} •
              LLM: {systemStatus?.activeLlmProvider ?? "Chế độ Biên bản Offline"}
            </p>
          </div>
        </div>

        {/* Live Audio Meters while Recording OR Quick Audio Source Selectors when Idle */}
        {isRecording ? (
          <div className="flex items-center gap-4 rounded-lg border border-slate-800 bg-slate-950 px-3.5 py-1.5 text-[11px]">
            <div className="flex items-center gap-2">
              <Mic className="h-3.5 w-3.5 text-indigo-400" />
              <span className="text-slate-400">Tôi:</span>
              <div className="h-2 w-16 overflow-hidden rounded-full bg-slate-800">
                <div
                  className="h-full bg-indigo-500 transition-all duration-100"
                  style={{ width: `${Math.round(levels.micLevel * 100)}%` }}
                />
              </div>
            </div>
            <div className="flex items-center gap-2">
              <Volume2 className="h-3.5 w-3.5 text-emerald-400" />
              <span className="text-slate-400">Người tham gia:</span>
              <div className="h-2 w-16 overflow-hidden rounded-full bg-slate-800">
                <div
                  className="h-full bg-emerald-500 transition-all duration-100"
                  style={{
                    width: `${Math.round(levels.loopbackLevel * 100)}%`,
                  }}
                />
              </div>
            </div>
          </div>
        ) : (
          <div className="hidden xl:flex items-center gap-2 rounded-lg border border-slate-800 bg-slate-950 px-2.5 py-1 text-[11px]">
            <div className="flex items-center gap-1.5">
              <Mic className="h-3.5 w-3.5 shrink-0 text-indigo-400" />
              <select
                value={selectedMicId}
                onChange={(e) =>
                  handleChangeAudioRouting(e.target.value, selectedLoopbackId)
                }
                title="Chọn Microphone thu giọng của bạn (độc lập với Default Windows)"
                className="max-w-[140px] truncate bg-transparent text-slate-200 outline-none cursor-pointer"
              >
                <option value="default" className="bg-slate-900">
                  Mic: Mặc định Windows
                </option>
                <option value="disabled" className="bg-slate-900">
                  Mic: Tắt (Không thu)
                </option>
                {inputs.map((d) => (
                  <option key={d.id} value={d.id} className="bg-slate-900">
                    {d.isDefault ? "★ " : ""}
                    {d.name}
                  </option>
                ))}
              </select>
            </div>
            <span className="text-slate-700">|</span>
            <div className="flex items-center gap-1.5">
              <Volume2 className="h-3.5 w-3.5 shrink-0 text-emerald-400" />
              <select
                value={selectedLoopbackId}
                onChange={(e) =>
                  handleChangeAudioRouting(selectedMicId, e.target.value)
                }
                title="Chọn Loa / Tai nghe phát âm thanh cuộc họp (độc lập với Default Windows)"
                className="max-w-[165px] truncate bg-transparent text-slate-200 outline-none cursor-pointer"
              >
                <option value="default" className="bg-slate-900">
                  Nguồn phát: Mặc định Windows
                </option>
                <option value="disabled" className="bg-slate-900">
                  Nguồn phát: Tắt (Không thu)
                </option>
                {outputs.map((d) => (
                  <option key={d.id} value={d.id} className="bg-slate-900">
                    {d.isDefault ? "★ " : ""}
                    {d.name}
                  </option>
                ))}
              </select>
            </div>
          </div>
        )}

        <div className="flex shrink-0 items-center gap-2">
          <button
            onClick={handleToggleRecording}
            className={`flex shrink-0 whitespace-nowrap items-center gap-2 rounded-lg px-3.5 py-1.5 text-xs font-medium transition cursor-pointer ${
              isRecording
                ? "bg-rose-600 text-white hover:bg-rose-500"
                : "bg-emerald-600 text-white hover:bg-emerald-500"
            }`}
          >
            {isRecording ? (
              <>
                <Square className="h-3.5 w-3.5 shrink-0 fill-current" /> Dừng thu âm
              </>
            ) : (
              <>
                <CircleDot className="h-3.5 w-3.5 shrink-0" /> Bắt đầu ghi chú
              </>
            )}
          </button>

          <nav className="ml-1 flex shrink-0 rounded-lg border border-slate-800 bg-slate-950 p-0.5">
            <button
              onClick={() => setActiveTab("workspace")}
              className={`flex whitespace-nowrap items-center gap-1.5 rounded-md px-3 py-1.5 text-xs font-medium transition cursor-pointer ${
                activeTab === "workspace"
                  ? "bg-slate-800 text-white"
                  : "text-slate-400 hover:text-slate-200"
              }`}
            >
              <FileText className="h-3.5 w-3.5 shrink-0" /> Phòng họp
            </button>
            <button
              onClick={() => setActiveTab("settings")}
              className={`flex whitespace-nowrap items-center gap-1.5 rounded-md px-3 py-1.5 text-xs font-medium transition cursor-pointer ${
                activeTab === "settings"
                  ? "bg-slate-800 text-white"
                  : "text-slate-400 hover:text-slate-200"
              }`}
            >
              <Settings className="h-3.5 w-3.5 shrink-0" /> AI Providers & Audio
            </button>
          </nav>
        </div>
      </header>

      {/* Whisper Model Live Download Progress Bar */}
      {downloadProgress && (
        <div className="flex items-center justify-between gap-4 border-b border-indigo-800/70 bg-indigo-950/70 px-5 py-2 text-xs text-indigo-200">
          <div className="flex items-center gap-2">
            <Loader2 className="h-3.5 w-3.5 animate-spin text-indigo-400" />
            <span>
              Đang tải mô hình Offline lần đầu ({downloadProgress.model}):{" "}
              {downloadProgress.downloadedMb.toFixed(1)} /{" "}
              {downloadProgress.totalMb.toFixed(1)} MB (
              {downloadProgress.percent}%)
            </span>
          </div>
          <div className="h-2 w-48 overflow-hidden rounded-full bg-slate-800">
            <div
              className="h-full bg-indigo-500 transition-all duration-200"
              style={{ width: `${downloadProgress.percent}%` }}
            />
          </div>
        </div>
      )}

      {/* Status Banner */}
      {statusBanner && (
        <div
          className={`flex items-center justify-between px-5 py-2 text-xs border-b ${
            statusBanner.level === "error"
              ? "bg-rose-950/70 border-rose-800 text-rose-200"
              : statusBanner.level === "warning"
              ? "bg-amber-950/70 border-amber-800 text-amber-200"
              : "bg-indigo-950/60 border-indigo-800/70 text-indigo-200"
          }`}
        >
          <div className="flex items-center gap-2">
            <AlertCircle className="h-3.5 w-3.5 shrink-0" />
            <span>{statusBanner.message}</span>
          </div>
          <button
            onClick={() => setStatusBanner(null)}
            className="text-slate-400 hover:text-white cursor-pointer"
          >
            ✕
          </button>
        </div>
      )}

      {/* Main Content */}
      {activeTab === "workspace" ? (
        <main className="flex flex-1 gap-3 overflow-hidden p-3">
          {/* COLUMN 1: Left Sidebar — Meetings / Conversations Explorer (Chat-style) */}
          {sidebarOpen && (
            <aside className="flex w-64 shrink-0 flex-col rounded-xl border border-slate-800 bg-slate-900/60 overflow-hidden">
              <div className="flex items-center justify-between border-b border-slate-800 px-3.5 py-2.5">
                <span className="text-xs font-semibold uppercase tracking-wider text-slate-300">
                  Các Cuộc Họp ({meetingsList.length})
                </span>
                <button
                  onClick={handleCreateNewMeeting}
                  className="flex items-center gap-1 rounded-md bg-indigo-600 px-2.5 py-1 text-xs font-medium text-white hover:bg-indigo-500 cursor-pointer"
                >
                  <Plus className="h-3.5 w-3.5" /> Mới
                </button>
              </div>

              <div className="flex-1 overflow-y-auto p-2 space-y-1.5">
                {meetingsList.map((m) => {
                  const isActive = m.id === currentMeetingId;
                  return (
                    <div
                      key={m.id}
                      onClick={() => handleSelectMeeting(m.id)}
                      className={`group relative flex flex-col gap-1 rounded-lg border p-2.5 transition cursor-pointer ${
                        isActive
                          ? "border-indigo-500/70 bg-indigo-950/40 text-white"
                          : "border-transparent bg-slate-950/50 text-slate-300 hover:border-slate-800 hover:bg-slate-900"
                      }`}
                    >
                      <div className="flex items-start justify-between gap-2">
                        <div className="flex items-center gap-1.5 min-w-0">
                          <MessageSquareText
                            className={`h-3.5 w-3.5 shrink-0 ${
                              isActive ? "text-indigo-400" : "text-slate-500"
                            }`}
                          />
                          <span className="truncate text-xs font-semibold">
                            {m.title}
                          </span>
                        </div>
                        <button
                          onClick={(e) => handleDeleteMeeting(e, m.id)}
                          title="Xóa cuộc họp này"
                          className="opacity-0 group-hover:opacity-100 rounded p-0.5 text-slate-500 hover:bg-rose-950 hover:text-rose-400 transition cursor-pointer"
                        >
                          <Trash2 className="h-3 w-3" />
                        </button>
                      </div>

                      <p className="line-clamp-2 text-[11px] leading-relaxed text-slate-400">
                        {m.previewText}
                      </p>

                      <div className="mt-0.5 flex items-center justify-between text-[10px] text-slate-500">
                        <span>{formatShortDate(m.updatedAt)}</span>
                        {m.minutesCount > 0 && (
                          <span className="rounded bg-emerald-950/90 border border-emerald-800/70 px-1.5 py-0.5 text-emerald-300">
                            {m.minutesCount} biên bản
                          </span>
                        )}
                      </div>
                    </div>
                  );
                })}
              </div>
            </aside>
          )}

          {/* COLUMN 2: Center — Editable Cohesive Dialogue Flow */}
          <section className="flex min-w-0 flex-1 flex-col rounded-xl border border-slate-800 bg-slate-900/50 overflow-hidden">
            {/* Editable Meeting Title Bar */}
            <div className="flex items-center gap-2 border-b border-slate-800/80 bg-slate-950/40 px-4 py-2">
              <PencilLine className="h-3.5 w-3.5 shrink-0 text-slate-500" />
              <input
                type="text"
                value={meetingTitle}
                onChange={(e) => setMeetingTitle(e.target.value)}
                placeholder="Chưa chọn cuộc họp — Bấm 'Bắt đầu ghi chú' sẽ tự tạo 'Cuộc họp ngày ...'"
                className="w-full bg-transparent text-xs font-semibold text-slate-100 outline-none placeholder:text-slate-500 focus:text-indigo-300 select-text"
              />
            </div>

            {/* Transcript Toolbar */}
            <div className="flex items-center justify-between gap-2 border-b border-slate-800 px-4 py-2">
              <div className="flex items-center gap-2 min-w-0">
                <span className="shrink-0 whitespace-nowrap text-xs font-semibold uppercase tracking-wider text-slate-300">
                  Mạch Hội Thoại
                </span>
                {activeOfflineBadgeLabel && (
                  <span className="flex items-center gap-1 rounded-full bg-emerald-950 border border-emerald-800 px-2 py-0.5 text-[10px] text-emerald-300 truncate">
                    <Cpu className="h-3 w-3 shrink-0" /> {activeOfflineBadgeLabel}
                  </span>
                )}
                {!isRecording && pendingSttJobs > 0 && (
                  <span className="flex items-center gap-1 rounded-full bg-indigo-950 border border-indigo-700 px-2 py-0.5 text-[10px] text-indigo-300">
                    <Loader2 className="h-2.5 w-2.5 animate-spin" />
                    Đang hoàn tất...
                  </span>
                )}
              </div>

              <div className="flex items-center gap-1.5 shrink-0">
                <button
                  onClick={() => addManualTurn("Người tham gia")}
                  title="Thêm đoạn hội thoại thủ công"
                  className="flex items-center gap-1 rounded-md border border-slate-800 bg-slate-950 px-2 py-1 text-[11px] text-slate-300 hover:bg-slate-800 cursor-pointer"
                >
                  <Plus className="h-3 w-3" /> Thêm lời
                </button>

                {undoTurnsSnapshot && (
                  <button
                    onClick={undoCleanTurns}
                    title="Khôi phục bản trước khi làm sạch"
                    className="flex items-center gap-1 rounded-md border border-slate-700 bg-slate-900 px-2 py-1 text-[11px] text-amber-300 hover:bg-slate-800 cursor-pointer"
                  >
                    <Undo2 className="h-3 w-3" /> Hoàn tác
                  </button>
                )}

                <button
                  onClick={handleCleanTranscript}
                  disabled={isCleaning || turns.length === 0}
                  className="flex items-center gap-1 rounded-md border border-slate-700 bg-slate-900 px-2.5 py-1 text-[11px] text-slate-200 hover:bg-slate-800 disabled:opacity-40 cursor-pointer"
                >
                  {isCleaning ? (
                    <Loader2 className="h-3 w-3 animate-spin" />
                  ) : (
                    <Wand2 className="h-3 w-3 text-indigo-400" />
                  )}
                  Làm sạch câu chữ
                </button>
              </div>
            </div>

            {/* Editable Turns Stream */}
            <div
              ref={transcriptContainerRef}
              onScroll={handleTranscriptScroll}
              className="flex-1 overflow-y-auto px-4 py-4 select-text"
            >
              {turns.length > 0 ? (
                <div className="space-y-4">
                  <p className="text-[11px] text-slate-500">
                    Mẹo: Nhấp trực tiếp vào chữ bất kỳ để sửa chính tả (bấm vào nhãn tên để đổi người nói). Mọi chỉnh sửa tự động lưu và được dùng để Tạo Biên Bản.
                  </p>

                  {turns.map((turn) => {
                    const isMe = turn.speaker === "Tôi";
                    return (
                      <article
                        key={turn.id}
                        className={`group border-l-2 pl-3 transition-all ${
                          isMe
                            ? "border-indigo-500/80"
                            : "border-emerald-500/80"
                        }`}
                      >
                        <div className="mb-0.5 flex items-center justify-between px-2.5 text-xs">
                          <div className="flex items-center gap-2">
                            <button
                              onClick={() => toggleTurnSpeaker(turn.id)}
                              title="Nhấn để đổi vai người nói (Tôi / Người tham gia)"
                              className={`font-semibold hover:underline cursor-pointer ${
                                isMe ? "text-indigo-300" : "text-emerald-300"
                              }`}
                            >
                              {turn.speaker}
                            </button>
                            <span className="font-mono text-[11px] text-slate-500">
                              {turn.startTimestamp}
                              {turn.endTimestamp !== turn.startTimestamp
                                ? ` – ${turn.endTimestamp}`
                                : ""}
                            </span>
                          </div>

                          <button
                            onClick={() => deleteTurn(turn.id)}
                            title="Xóa đoạn này"
                            className="opacity-0 group-hover:opacity-100 rounded p-0.5 text-slate-500 hover:text-rose-400 transition cursor-pointer"
                          >
                            <Trash2 className="h-3 w-3" />
                          </button>
                        </div>

                        <AutoResizeTurnInput
                          value={turn.text}
                          onChange={(val) => updateTurnText(turn.id, val)}
                          onFocusChange={(focused) => {
                            isEditingTurnRef.current = focused;
                          }}
                        />
                      </article>
                    );
                  })}

                  {isRecording && (
                    <div className="flex items-center gap-2 pt-1 pl-4 text-xs text-slate-400">
                      <span
                        className={`h-2 w-2 rounded-full ${
                          activeVoiceDetected
                            ? "bg-emerald-400 animate-ping"
                            : "bg-slate-600"
                        }`}
                      />
                      <span>
                        {activeVoiceDetected
                          ? "Đang bắt giọng nói và nối trực tiếp vào mạch hội thoại..."
                          : "Đang lắng nghe nhịp hội thoại..."}
                      </span>
                    </div>
                  )}
                </div>
              ) : (
                <div className="flex h-full flex-col items-center justify-center p-6 text-center text-sm text-slate-500 space-y-2">
                  <p>
                    {isRecording
                      ? "Đang lắng nghe câu nói đầu tiên... Các câu tiếp theo của cùng một người sẽ tự động nối liền mạch."
                      : "Nhấn \"Bắt đầu ghi chú\" để thu âm cuộc họp, hoặc bấm \"+ Thêm lời\" ở góc trên để tự gõ/dán nội dung hội thoại."}
                  </p>
                </div>
              )}
            </div>
          </section>

          {/* COLUMN 3: Right — Manual Notes & Saved Generated Minutes Versions */}
          <section className="flex min-w-0 flex-1 flex-col rounded-xl border border-slate-800 bg-slate-900/50 overflow-hidden">
            <div className="flex items-center justify-between gap-2 border-b border-slate-800 px-3 py-2">
              <div className="flex items-center gap-1 rounded-lg bg-slate-950 p-0.5 border border-slate-800 shrink-0">
                <button
                  onClick={() => setRightPaneTab("notes")}
                  className={`rounded-md px-2.5 py-1 text-xs font-medium cursor-pointer ${
                    rightPaneTab === "notes"
                      ? "bg-slate-800 text-white"
                      : "text-slate-400 hover:text-slate-200"
                  }`}
                >
                  Ghi chú tay
                </button>
                <button
                  onClick={() => setRightPaneTab("minutes")}
                  className={`rounded-md px-2.5 py-1 text-xs font-medium cursor-pointer ${
                    rightPaneTab === "minutes"
                      ? "bg-slate-800 text-white"
                      : "text-slate-400 hover:text-slate-200"
                  }`}
                >
                  Biên bản ({minutesList.length})
                </button>
              </div>

              <div className="flex items-center gap-1.5 min-w-0">
                <select
                  value={selectedTemplate}
                  onChange={(e) =>
                    setSelectedTemplate(e.target.value as MeetingTemplateId)
                  }
                  className="max-w-[145px] truncate rounded-md border border-slate-700 bg-slate-950 px-2 py-1 text-xs text-slate-200 outline-none"
                >
                  <option value="general">Mẫu: Biên bản chung</option>
                  <option value="daily_standup">Mẫu: Daily Standup</option>
                  <option value="client_meeting">Mẫu: Họp Khách hàng</option>
                  <option value="brainstorming">Mẫu: Brainstorming</option>
                  <option value="interview">Mẫu: Phỏng vấn</option>
                </select>
                <button
                  onClick={handleGenerateMinutes}
                  disabled={isGenerating}
                  className="flex shrink-0 items-center gap-1.5 rounded-md bg-indigo-600 px-3 py-1 text-xs font-medium text-white hover:bg-indigo-500 disabled:opacity-50 cursor-pointer"
                >
                  {isGenerating ? (
                    <>
                      <Loader2 className="h-3.5 w-3.5 animate-spin" /> Đang tạo...
                    </>
                  ) : (
                    <>
                      <Sparkles className="h-3.5 w-3.5" /> Tạo Biên Bản
                    </>
                  )}
                </button>
              </div>
            </div>

            {rightPaneTab === "notes" ? (
              <textarea
                value={manualNotes}
                onChange={(e) => setManualNotes(e.target.value)}
                placeholder="Ghi nhanh các ý quan trọng của cuộc họp này... Khi bấm 'Tạo Biên Bản', toàn bộ Mạch Hội Thoại (đã sửa chính tả) ở cột giữa sẽ được kết hợp cùng Ghi chú tay của bạn."
                className="flex-1 resize-none bg-transparent p-4 font-mono text-sm leading-relaxed text-slate-200 outline-none select-text"
              />
            ) : (
              <div className="flex flex-1 flex-col overflow-hidden">
                {minutesList.length > 0 && activeMinutesItem ? (
                  <>
                    {/* Version Switcher if multiple minutes were generated for this meeting */}
                    {minutesList.length > 1 && (
                      <div className="flex items-center gap-1.5 overflow-x-auto border-b border-slate-800/80 bg-slate-950/70 px-3 py-1.5">
                        {minutesList.map((ver, idx) => {
                          const selected = ver.id === activeMinutesItem.id;
                          const tplLabel =
                            TEMPLATE_LABELS[
                              ver.template as MeetingTemplateId
                            ] ?? ver.template;
                          return (
                            <button
                              key={ver.id}
                              onClick={() => setActiveMinutesId(ver.id)}
                              className={`shrink-0 rounded-md px-2.5 py-1 text-[11px] transition cursor-pointer ${
                                selected
                                  ? "bg-indigo-600 text-white font-medium"
                                  : "bg-slate-900 text-slate-400 hover:text-slate-200"
                              }`}
                            >
                              Bản #{minutesList.length - idx} ({tplLabel} •{" "}
                              {formatShortDate(ver.createdAt)})
                            </button>
                          );
                        })}
                      </div>
                    )}

                    <div className="flex items-center justify-between border-b border-slate-800/80 bg-slate-950/40 px-4 py-2">
                      <span className="truncate text-xs font-medium text-slate-300">
                        {activeMinutesItem.title}
                      </span>
                      <div className="flex items-center gap-2 shrink-0">
                        <button
                          onClick={handleCopyMarkdown}
                          className="flex items-center gap-1 rounded border border-slate-700 bg-slate-900 px-2.5 py-1 text-[11px] text-slate-200 hover:bg-slate-800 cursor-pointer"
                        >
                          <Copy className="h-3 w-3" />
                          {copyDone ? "Đã copy!" : "Copy MD"}
                        </button>
                        <button
                          onClick={handleExportMarkdown}
                          className="flex items-center gap-1 rounded bg-emerald-600 px-2.5 py-1 text-[11px] font-medium text-white hover:bg-emerald-500 cursor-pointer"
                        >
                          <Download className="h-3 w-3" /> Xuất file .md
                        </button>
                      </div>
                    </div>

                    <div className="minutes-markdown flex-1 overflow-y-auto p-5 select-text">
                      <ReactMarkdown remarkPlugins={[remarkGfm]}>
                        {activeMinutesItem.markdown}
                      </ReactMarkdown>
                    </div>
                  </>
                ) : (
                  <div className="flex flex-1 items-center justify-center p-6 text-center text-sm text-slate-500">
                    Cuộc họp này chưa có biên bản nào. Bạn có thể sửa lỗi chính tả ngay bên khung Mạch Hội Thoại rồi nhấn &ldquo;Tạo Biên Bản&rdquo; ở góc trên.
                  </div>
                )}
              </div>
            )}
          </section>
        </main>
      ) : (
        <main className="flex-1 overflow-y-auto p-6 space-y-6">
          {/* Offline Whisper Models Section */}
          <section className="rounded-xl border border-emerald-800/50 bg-slate-900/60 p-5">
            <div className="mb-4 flex items-center justify-between">
              <div>
                <h2 className="flex items-center gap-2 text-sm font-semibold text-white">
                  <Cpu className="h-4 w-4 text-emerald-400" />
                  Speech-to-Text Offline trên máy (`PhoWhisper` & `whisper-rs` — Không cần API Key)
                </h2>
                <p className="text-xs text-slate-400">
                  Chạy trực tiếp bằng CPU Windows, miễn phí 100%, tự động được dùng khi bạn không nhập API Key Cloud.
                </p>
              </div>
            </div>

            <div className="grid grid-cols-2 gap-3">
              {localModels.map((m) => {
                const isSelected =
                  sttProviderId === "whisper_local" && localModelId === m.id;
                const isDownloadingThis = downloadingModelId === m.id;
                return (
                  <div
                    key={m.id}
                    className={`flex flex-col justify-between rounded-lg border p-3.5 space-y-3 ${
                      isSelected
                        ? "border-emerald-600 bg-emerald-950/20"
                        : "border-slate-800 bg-slate-950"
                    }`}
                  >
                    <div>
                      <div className="flex items-center justify-between gap-2">
                        <h3 className="text-xs font-semibold text-slate-100">
                          {m.name}
                        </h3>
                        <span className="shrink-0 rounded bg-slate-800 px-1.5 py-0.5 text-[10px] text-slate-300">
                          ~{m.sizeMb} MB
                        </span>
                      </div>
                      <p className="mt-1.5 text-[11px] leading-relaxed text-slate-400">
                        {m.description}
                      </p>
                    </div>

                    <button
                      onClick={() => handleActivateLocalModel(m.id)}
                      disabled={isDownloadingThis}
                      className={`w-full rounded-md px-3 py-1.5 text-xs font-medium transition cursor-pointer ${
                        isSelected && m.downloaded
                          ? "bg-emerald-700 text-white"
                          : "bg-indigo-600 text-white hover:bg-indigo-500 disabled:opacity-50"
                      }`}
                    >
                      {isDownloadingThis
                        ? "Đang tải về..."
                        : m.downloaded
                        ? isSelected
                          ? "✓ Đang sử dụng Offline"
                          : "Chọn dùng model này"
                        : `Tải về & Dùng (~${m.sizeMb}MB)`}
                    </button>
                  </div>
                );
              })}
            </div>
          </section>

          {/* Role Routing Section */}
          <section className="rounded-xl border border-slate-800 bg-slate-900/60 p-5">
            <h2 className="mb-1 text-sm font-semibold text-white">
              Phân vai trò STT & LLM (Role Routing)
            </h2>
            <p className="mb-4 text-xs text-slate-400">
              Linh hoạt kết hợp STT Offline miễn phí hoặc Cloud tốc độ cao.
            </p>
            <div className="grid grid-cols-2 gap-4 text-xs">
              <div className="rounded-lg border border-slate-800 bg-slate-950 p-3.5 space-y-2">
                <label className="block font-medium text-indigo-300">
                  Speech-to-Text (Bóc băng giọng nói)
                </label>
                <select
                  value={sttProviderId}
                  onChange={(e) => handleChangeSttRole(e.target.value)}
                  className="w-full rounded-md border border-slate-700 bg-slate-900 px-3 py-1.5 text-slate-100 outline-none"
                >
                  <option value="whisper_local">
                    Offline whisper-rs ({localModelId}) — Miễn phí, không cần Key
                  </option>
                  {PROVIDER_PRESETS.filter((p) => p.roles.includes("stt")).map(
                    (p) => (
                      <option key={p.id} value={p.id}>
                        {p.name} — {p.sttModel}{" "}
                        {savedKeys[p.id] ? "(Đã lưu Key)" : "(Chưa có Key)"}
                      </option>
                    )
                  )}
                </select>
              </div>

              <div className="rounded-lg border border-slate-800 bg-slate-950 p-3.5 space-y-2">
                <label className="block font-medium text-emerald-300">
                  LLM Summarizer (Tóm tắt & Biên bản AI nâng cao — Tùy chọn)
                </label>
                <select
                  value={llmProviderId}
                  onChange={(e) => handleChangeLlmRole(e.target.value)}
                  className="w-full rounded-md border border-slate-700 bg-slate-900 px-3 py-1.5 text-slate-100 outline-none"
                >
                  {PROVIDER_PRESETS.filter((p) => p.roles.includes("llm")).map(
                    (p) => (
                      <option key={p.id} value={p.id}>
                        {p.name} — {p.llmModel}{" "}
                        {savedKeys[p.id] ? "(Đã lưu Key)" : "(Chưa có Key)"}
                      </option>
                    )
                  )}
                </select>
              </div>
            </div>
          </section>

          {/* BYOK Cloud Providers */}
          <section className="rounded-xl border border-slate-800 bg-slate-900/60 p-5">
            <div className="mb-4">
              <h2 className="text-sm font-semibold text-white">
                AI Cloud Providers & Keys (Tùy chọn — Lưu trong Windows Credential Manager)
              </h2>
              <p className="text-xs text-slate-400">
                Không bắt buộc cho nhận diện giọng nói. Nhập thêm khi bạn muốn dùng Cloud STT hoặc AI tóm tắt chuyên sâu.
              </p>
            </div>

            <div className="grid grid-cols-2 gap-4">
              {PROVIDER_PRESETS.map((provider) => {
                const isSaved = savedKeys[provider.id];
                const testRes = testResults[provider.id];
                return (
                  <div
                    key={provider.id}
                    className="rounded-lg border border-slate-800 bg-slate-950 p-4 space-y-3"
                  >
                    <div className="flex items-center justify-between">
                      <div>
                        <h3 className="text-sm font-medium text-slate-100">
                          {provider.name}
                        </h3>
                        <p className="text-[11px] text-slate-500">
                          Hỗ trợ: {provider.roles.join(" + ").toUpperCase()}
                        </p>
                      </div>
                      <span
                        className={`flex items-center gap-1 rounded-full px-2 py-0.5 text-[11px] ${
                          isSaved
                            ? "bg-emerald-950 text-emerald-400 border border-emerald-800"
                            : "bg-slate-900 text-slate-400 border border-slate-800"
                        }`}
                      >
                        <KeyRound className="h-3 w-3" />
                        {isSaved ? "Đã lưu Keychain" : "Chưa lưu Key"}
                      </span>
                    </div>

                    <div className="flex gap-2">
                      <input
                        type="password"
                        value={keyInputs[provider.id] || ""}
                        onChange={(e) =>
                          setKeyInputs((prev) => ({
                            ...prev,
                            [provider.id]: e.target.value,
                          }))
                        }
                        placeholder="Dán API Key vào đây..."
                        className="flex-1 rounded-md border border-slate-800 bg-slate-900 px-3 py-1.5 text-xs text-slate-100 outline-none focus:border-indigo-500 select-text"
                      />
                      <button
                        onClick={() => handleSaveKey(provider.id)}
                        className="rounded-md bg-indigo-600 px-3 py-1.5 text-xs font-medium text-white hover:bg-indigo-500 cursor-pointer"
                      >
                        Lưu
                      </button>
                      <button
                        onClick={() =>
                          handleTestProvider(
                            provider.id,
                            provider.kind,
                            provider.defaultBaseUrl
                          )
                        }
                        className="rounded-md border border-slate-700 bg-slate-900 px-3 py-1.5 text-xs font-medium text-slate-200 hover:bg-slate-800 cursor-pointer"
                      >
                        Test
                      </button>
                      {isSaved && (
                        <button
                          onClick={() => handleDeleteKey(provider.id)}
                          title="Xóa API Key khỏi Windows Credential Manager"
                          className="rounded-md border border-slate-800 bg-slate-900 px-2 py-1.5 text-xs text-rose-400 hover:bg-rose-950 cursor-pointer"
                        >
                          Xóa
                        </button>
                      )}
                    </div>

                    {testRes && (
                      <div
                        className={`flex items-center gap-1.5 text-xs ${
                          testRes.ok ? "text-emerald-400" : "text-amber-400"
                        }`}
                      >
                        {testRes.ok ? (
                          <CheckCircle2 className="h-3.5 w-3.5 shrink-0" />
                        ) : (
                          <AlertCircle className="h-3.5 w-3.5 shrink-0" />
                        )}
                        <span className="truncate">{testRes.message}</span>
                      </div>
                    )}
                  </div>
                );
              })}
            </div>
          </section>

          {/* Audio Devices Selection (Independent of Windows Default!) */}
          <section className="rounded-xl border border-slate-800 bg-slate-900/60 p-5">
            <div className="mb-3 flex items-center justify-between">
              <div>
                <h2 className="text-sm font-semibold text-white">
                  Chọn Nguồn Âm Thanh (Độc lập với Default trên Windows)
                </h2>
                <p className="text-xs text-slate-400">
                  Bạn có thể chỉ định cố định bất kỳ Microphone hoặc Tai nghe / Loa nào làm nguồn thu, kể cả khi Windows đang để thiết bị khác làm mặc định.
                </p>
              </div>
              <button
                onClick={refreshSystemStatusAndModels}
                className="flex items-center gap-1.5 rounded-md border border-slate-700 bg-slate-950 px-3 py-1.5 text-xs text-slate-200 hover:bg-slate-800 cursor-pointer"
              >
                <RefreshCw className="h-3.5 w-3.5" /> Làm mới thiết bị
              </button>
            </div>

            <div className="grid grid-cols-2 gap-4 text-xs">
              <div className="rounded-lg border border-slate-800 bg-slate-950 p-4 space-y-2.5">
                <div className="flex items-center gap-2 font-medium text-indigo-400">
                  <Mic className="h-4 w-4" /> Kênh 0 — Microphone (Tôi)
                </div>
                <select
                  value={selectedMicId}
                  disabled={isRecording}
                  onChange={(e) =>
                    handleChangeAudioRouting(e.target.value, selectedLoopbackId)
                  }
                  className="w-full rounded-md border border-slate-700 bg-slate-900 px-3 py-2 text-slate-100 outline-none disabled:opacity-50"
                >
                  <option value="default">
                    Theo thiết bị Mặc định hiện tại của Windows
                  </option>
                  <option value="disabled">
                    Tắt kênh Microphone (Chỉ thu âm thanh Người tham gia)
                  </option>
                  {inputs.map((d) => (
                    <option key={d.id} value={d.id}>
                      {d.isDefault ? "★ [Default Windows] " : ""}
                      {d.name}
                    </option>
                  ))}
                </select>
              </div>

              <div className="rounded-lg border border-slate-800 bg-slate-950 p-4 space-y-2.5">
                <div className="flex items-center gap-2 font-medium text-emerald-400">
                  <Volume2 className="h-4 w-4" /> Kênh 1 — Nguồn phát Loopback (Người tham gia)
                </div>
                <select
                  value={selectedLoopbackId}
                  disabled={isRecording}
                  onChange={(e) =>
                    handleChangeAudioRouting(selectedMicId, e.target.value)
                  }
                  className="w-full rounded-md border border-slate-700 bg-slate-900 px-3 py-2 text-slate-100 outline-none disabled:opacity-50"
                >
                  <option value="default">
                    Theo thiết bị Mặc định hiện tại của Windows
                  </option>
                  <option value="disabled">
                    Tắt kênh Người tham gia (Chỉ thu Microphone của bạn)
                  </option>
                  {outputs.map((d) => (
                    <option key={d.id} value={d.id}>
                      {d.isDefault ? "★ [Default Windows] " : ""}
                      {d.name}
                    </option>
                  ))}
                </select>
              </div>
            </div>
          </section>
        </main>
      )}
    </div>
  );
}
