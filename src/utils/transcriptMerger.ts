import type { DialogueTurn, TranscriptSegment } from "../types/meeting";

function normalizeWord(w: string): string {
  return w
    .toLowerCase()
    .replace(/^[.,!?;:"'“”‘’()[\]…\-]+|[.,!?;:"'“”‘’()[\]…\-]+$/g, "");
}

export function formatMmSs(secs: number): string {
  const m = Math.floor(secs / 60)
    .toString()
    .padStart(2, "0");
  const s = (secs % 60).toString().padStart(2, "0");
  return `${m}:${s}`;
}

export function stitchContinuation(prevText: string, nextText: string): string {
  const prev = prevText.trimEnd();
  const next = nextText.trim();
  if (!prev) return next;
  if (!next) return prev;

  // Only inspect the last paragraph of `prev` for word overlap
  const paragraphs = prev.split(/\n\n+/);
  const lastPara = paragraphs[paragraphs.length - 1].trim();

  if (lastPara.length >= 520 && /[.!?…]$/.test(lastPara)) {
    return `${prev}\n\n${next}`;
  }

  const prevWords = lastPara.split(/\s+/);
  const nextWords = next.split(/\s+/);

  const maxOverlap = Math.min(6, prevWords.length, nextWords.length);
  let overlapCount = 0;

  for (let k = maxOverlap; k >= 1; k--) {
    let match = true;
    for (let i = 0; i < k; i++) {
      const pw = normalizeWord(prevWords[prevWords.length - k + i]);
      const nw = normalizeWord(nextWords[i]);
      if (!pw || pw !== nw) {
        match = false;
        break;
      }
    }
    if (match && (k >= 2 || normalizeWord(nextWords[0]).length >= 3)) {
      overlapCount = k;
      break;
    }
  }

  const remainingNextWords = nextWords.slice(overlapCount);
  if (remainingNextWords.length === 0) {
    return prev;
  }

  let remainder = remainingNextWords.join(" ");
  const endsWithTerminalPunct = /[.!?…:;]$/.test(lastPara);

  let cleanedLastPara = lastPara;
  if (overlapCount > 0 && /[.!?…]$/.test(cleanedLastPara)) {
    cleanedLastPara = cleanedLastPara.replace(/[.!?…]+$/, "");
  }

  if (!endsWithTerminalPunct || overlapCount > 0) {
    if (
      remainder.length >= 2 &&
      remainder[0] === remainder[0].toUpperCase() &&
      remainder[0] !== remainder[0].toLowerCase() &&
      remainder[1] === remainder[1].toLowerCase()
    ) {
      remainder = remainder[0].toLowerCase() + remainder.slice(1);
    }
  }

  paragraphs[paragraphs.length - 1] = `${cleanedLastPara} ${remainder}`;
  return paragraphs.join("\n\n");
}

/**
 * Appends a live STT segment onto `turns` WITHOUT touching any earlier turns edited by the user!
 */
export function appendSegmentToTurns(
  turns: DialogueTurn[],
  seg: TranscriptSegment
): DialogueTurn[] {
  const normalizedSpeaker =
    seg.speaker === "Khách" ? "Người tham gia" : seg.speaker;
  const startSecs = seg.startSecs ?? 0;
  const endSecs = seg.endSecs ?? startSecs + 5;
  const MAX_SILENCE_GAP_SECS = 20;

  if (turns.length === 0) {
    return [
      {
        id: seg.id,
        speaker: normalizedSpeaker,
        startTimestamp: seg.timestamp || formatMmSs(startSecs),
        endTimestamp: formatMmSs(endSecs),
        startSecs,
        endSecs,
        text: seg.text.trim(),
      },
    ];
  }

  const lastIdx = turns.length - 1;
  const lastTurn = turns[lastIdx];
  const silenceGap = startSecs - lastTurn.endSecs;

  if (lastTurn.speaker === normalizedSpeaker && silenceGap <= MAX_SILENCE_GAP_SECS) {
    const updatedLast: DialogueTurn = {
      ...lastTurn,
      endSecs: Math.max(lastTurn.endSecs, endSecs),
      endTimestamp: formatMmSs(Math.max(lastTurn.endSecs, endSecs)),
      text: stitchContinuation(lastTurn.text, seg.text),
    };
    return [...turns.slice(0, lastIdx), updatedLast];
  }

  return [
    ...turns,
    {
      id: seg.id,
      speaker: normalizedSpeaker,
      startTimestamp: seg.timestamp || formatMmSs(startSecs),
      endTimestamp: formatMmSs(endSecs),
      startSecs,
      endSecs,
      text: seg.text.trim(),
    },
  ];
}

export function parseTurnsJson(turnsJson: string): DialogueTurn[] {
  try {
    const parsed = JSON.parse(turnsJson);
    if (!Array.isArray(parsed)) return [];
    return parsed.map((item) => {
      // Support legacy `paragraphs: string[]` if present
      const text =
        typeof item.text === "string"
          ? item.text
          : Array.isArray(item.paragraphs)
          ? item.paragraphs.join("\n\n")
          : "";
      const speaker =
        item.speaker === "Khách" ? "Người tham gia" : item.speaker || "Người tham gia";
      return {
        id: String(item.id || crypto.randomUUID()),
        speaker,
        startTimestamp: String(item.startTimestamp || "00:00"),
        endTimestamp: String(item.endTimestamp || item.startTimestamp || "00:00"),
        startSecs: Number(item.startSecs || 0),
        endSecs: Number(item.endSecs || 0),
        text,
      };
    });
  } catch {
    return [];
  }
}

/**
 * Formats the user's current (including manually edited!) DialogueTurns for LLM Cleaning & Minutes generation.
 */
export function formatTurnsForPipeline(turns: DialogueTurn[]): string {
  return turns
    .filter((t) => t.text.trim().length > 0)
    .map((t) => {
      const range =
        t.endTimestamp && t.endTimestamp !== t.startTimestamp
          ? `${t.startTimestamp} - ${t.endTimestamp}`
          : t.startTimestamp;
      return `[${range}] [${t.speaker}]: ${t.text.trim()}`;
    })
    .join("\n\n");
}

/**
 * Parses AI-cleaned transcript text back into editable DialogueTurn blocks so the user can keep editing!
 */
export function parseCleanedTextIntoTurns(
  cleanedText: string,
  prevTurns: DialogueTurn[]
): DialogueTurn[] {
  const blocks = cleanedText
    .split(/\n{2,}/)
    .map((b) => b.trim())
    .filter(Boolean);

  const lineRegex = /^\[([^\]]+)\]\s*\[([^\]]+)\]\s*:\s*([\s\S]+)$/;
  const parsed: DialogueTurn[] = [];

  for (let i = 0; i < blocks.length; i++) {
    const m = blocks[i].match(lineRegex);
    if (m) {
      const timePart = m[1].trim();
      const [startTs, endTs] = timePart.split(/\s*-\s*/);
      const rawSpeaker = m[2].trim();
      const speaker =
        rawSpeaker === "Khách" ? "Người tham gia" : rawSpeaker;
      const fallback = prevTurns[i];
      parsed.push({
        id: fallback?.id ?? crypto.randomUUID(),
        speaker,
        startTimestamp: startTs || fallback?.startTimestamp || "00:00",
        endTimestamp: endTs || startTs || fallback?.endTimestamp || "00:00",
        startSecs: fallback?.startSecs ?? 0,
        endSecs: fallback?.endSecs ?? 0,
        text: m[3].trim(),
      });
    } else if (parsed.length > 0) {
      parsed[parsed.length - 1].text += `\n\n${blocks[i]}`;
    } else {
      parsed.push({
        id: prevTurns[0]?.id ?? crypto.randomUUID(),
        speaker: prevTurns[0]?.speaker ?? "Người tham gia",
        startTimestamp: prevTurns[0]?.startTimestamp ?? "00:00",
        endTimestamp: prevTurns[0]?.endTimestamp ?? "00:00",
        startSecs: 0,
        endSecs: 0,
        text: blocks[i],
      });
    }
  }

  return parsed.length > 0 ? parsed : prevTurns;
}
