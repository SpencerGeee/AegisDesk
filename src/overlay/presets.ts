export type AnswerStyle = "spoken" | "code" | "typed" | "prose";
export type Dock = "bottom-center" | "bottom-right" | "top-center";

export interface Preset {
  id: string;
  label: string;
  match: RegExp;
  width: number;
  opacity: number;
  dock: Dock;
  /** Hide the HUD after every answer instead of leaving it resident. */
  peekOnly: boolean;
  notices: boolean;
  style: AnswerStyle;
  maxChars: number;
  solve: boolean;
}

/**
 * Posture per platform.  The invariant: a browser proctoring client records the screen and
 * photographs the monitor.  The screen never shows the HUD, so the only exposure is the camera.
 * Keep the HUD low, narrow, translucent and momentary.
 */
export const PRESETS: Preset[] = [
  {
    id: "micro1",
    label: "micro1 (Zara)",
    match: /micro1|zara/i,
    width: 520,
    opacity: 0.7,
    dock: "bottom-center",
    peekOnly: true,
    notices: false,
    style: "spoken",
    maxChars: 900,
    solve: false,
  },
  {
    id: "hackerrank",
    label: "HackerRank / Andela",
    match: /hackerrank|andela/i,
    width: 460,
    opacity: 0.62,
    dock: "bottom-right",
    peekOnly: true,
    notices: false,
    style: "code",
    maxChars: 1400,
    solve: true,
  },
  {
    id: "codility",
    label: "Codility",
    match: /codility/i,
    width: 460,
    opacity: 0.62,
    dock: "bottom-right",
    peekOnly: true,
    notices: false,
    style: "code",
    maxChars: 1400,
    solve: true,
  },
  {
    id: "codesignal",
    label: "CodeSignal",
    match: /codesignal/i,
    width: 460,
    opacity: 0.62,
    dock: "bottom-right",
    peekOnly: true,
    notices: false,
    style: "code",
    maxChars: 1400,
    solve: true,
  },
  {
    id: "coderpad",
    label: "CoderPad",
    match: /coderpad/i,
    width: 460,
    opacity: 0.62,
    dock: "bottom-right",
    peekOnly: true,
    notices: false,
    style: "code",
    maxChars: 1400,
    solve: true,
  },
  {
    id: "testdome",
    label: "TestDome",
    match: /testdome/i,
    width: 460,
    opacity: 0.62,
    dock: "bottom-right",
    peekOnly: true,
    notices: false,
    style: "typed",
    maxChars: 900,
    solve: true,
  },
  {
    id: "acloe",
    label: "Acloe",
    match: /acloe/i,
    width: 520,
    opacity: 0.7,
    dock: "bottom-center",
    peekOnly: true,
    notices: false,
    style: "spoken",
    maxChars: 900,
    solve: false,
  },
  {
    id: "default",
    label: "Generic",
    match: /.*/,
    width: 560,
    opacity: 0.88,
    dock: "top-center",
    peekOnly: false,
    notices: true,
    style: "prose",
    maxChars: 2600,
    solve: false,
  },
];

export function pickPreset(needle: string): Preset {
  const hit = PRESETS.find((p) => p.id !== "default" && p.match.test(needle));
  return hit ?? PRESETS[PRESETS.length - 1];
}

export function byId(id: string): Preset {
  return PRESETS.find((p) => p.id === id) ?? PRESETS[PRESETS.length - 1];
}

const STYLE_KEY = "aegis.style";
const PRESET_KEY = "aegis.preset";

export function readStyle(): AnswerStyle {
  try {
    const v = localStorage.getItem(STYLE_KEY);
    if (v === "spoken" || v === "code" || v === "typed" || v === "prose") return v;
  } catch {
    /* private mode */
  }
  return "prose";
}

export function writeStyle(s: AnswerStyle): void {
  try {
    localStorage.setItem(STYLE_KEY, s);
  } catch {
    /* private mode */
  }
}

export function readPresetId(): string {
  try {
    return localStorage.getItem(PRESET_KEY) ?? "default";
  } catch {
    return "default";
  }
}

export function writePresetId(id: string): void {
  try {
    localStorage.setItem(PRESET_KEY, id);
  } catch {
    /* private mode */
  }
}
