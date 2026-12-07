import { create } from "zustand";
import type { AnswerStart, HookStatus, LiveStatus, ScreenContext, StealthStatus, TelemetryEvent, TranscriptDelta, WebSource } from "../types";

export interface Line { speaker: TranscriptDelta["speaker"]; text: string; final: boolean; at: number; engine: string }
export interface PastAnswer { handleId: string; question: string; text: string; sources: WebSource[]; citations: string[] }

interface LiveStore {
  stealth: StealthStatus | null;
  status: LiveStatus | null;
  hook: HookStatus | null;
  lines: Line[];
  partial: Record<string, string>;
  screen: ScreenContext | null;
  answer: AnswerStart | null;
  handleId: string | null;
  lastSpan: TelemetryEvent | null;
  /** Finished answers this session, oldest first. */
  past: PastAnswer[];
  /** Index into `past` being viewed, or null for the live answer. */
  view: number | null;
  setStealth: (s: StealthStatus) => void;
  setStatus: (s: LiveStatus) => void;
  setHook: (h: HookStatus) => void;
  onTranscript: (d: TranscriptDelta) => void;
  setScreen: (s: ScreenContext) => void;
  startAnswer: (a: AnswerStart, handleId: string | null) => void;
  setHandle: (h: string | null) => void;
  setSpan: (t: TelemetryEvent) => void;
  archive: (a: PastAnswer) => void;
  step: (d: -1 | 1) => void;
  reset: () => void;
}

const MAX_LINES = 60;
const MAX_PAST = 30;
const CLEARED = { lines: [], partial: {}, answer: null, handleId: null, past: [], view: null };

export const useLive = create<LiveStore>((set) => ({
  stealth: null,
  status: null,
  hook: null,
  lines: [],
  partial: {},
  screen: null,
  answer: null,
  handleId: null,
  lastSpan: null,
  past: [],
  view: null,
  setStealth: (stealth) => set({ stealth }),
  setStatus: (status) => set(status.session ? { status } : { status, ...CLEARED }),
  setHook: (hook) => set({ hook }),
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
  // A new answer always snaps the view back to live.
  startAnswer: (answer, handleId) => set({ answer, handleId, view: null }),
  setHandle: (handleId) => set({ handleId }),
  setSpan: (lastSpan) => set({ lastSpan }),
  archive: (a) => set((s) => (s.past.some((p) => p.handleId === a.handleId) ? {} : { past: [...s.past, a].slice(-MAX_PAST) })),
  step: (d) =>
    set((s) => {
      // The live answer, once finished, is also past[last]; its slot means "live" (view = null).
      const live = s.past.length - (s.past.at(-1)?.handleId === s.handleId ? 1 : 0);
      const next = Math.min(live, Math.max(0, (s.view ?? live) + d));
      return { view: next === live ? null : next };
    }),
  reset: () => set(CLEARED),
}));
