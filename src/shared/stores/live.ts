import { create } from "zustand";
import type { AnswerStart, LiveStatus, ScreenContext, StealthStatus, TelemetryEvent, TranscriptDelta } from "../types";

export interface Line { speaker: TranscriptDelta["speaker"]; text: string; final: boolean; at: number; engine: string }

interface LiveStore {
  stealth: StealthStatus | null;
  status: LiveStatus | null;
  lines: Line[];
  partial: Record<string, string>;
  screen: ScreenContext | null;
  answer: AnswerStart | null;
  handleId: string | null;
  lastSpan: TelemetryEvent | null;
  setStealth: (s: StealthStatus) => void;
  setStatus: (s: LiveStatus) => void;
  onTranscript: (d: TranscriptDelta) => void;
  setScreen: (s: ScreenContext) => void;
  startAnswer: (a: AnswerStart, handleId: string | null) => void;
  setHandle: (h: string | null) => void;
  setSpan: (t: TelemetryEvent) => void;
}

const MAX_LINES = 60;

export const useLive = create<LiveStore>((set) => ({
  stealth: null,
  status: null,
  lines: [],
  partial: {},
  screen: null,
  answer: null,
  handleId: null,
  lastSpan: null,
  setStealth: (stealth) => set({ stealth }),
  setStatus: (status) => set(status.session ? { status } : { status, lines: [], partial: {}, answer: null, handleId: null }),
  onTranscript: (d) =>
    set((s) =>
      d.is_final
        ? {
            lines: [...s.lines, { speaker: d.speaker, text: d.text, final: true, at: d.timestamp_ms, engine: d.engine }].slice(-MAX_LINES),
            partial: { ...s.partial, [d.speaker]: "" },
          }
        : { partial: { ...s.partial, [d.speaker]: d.text } },
    ),
  setScreen: (screen) => set({ screen }),
  startAnswer: (answer, handleId) => set({ answer, handleId }),
  setHandle: (handleId) => set({ handleId }),
  setSpan: (lastSpan) => set({ lastSpan }),
}));
