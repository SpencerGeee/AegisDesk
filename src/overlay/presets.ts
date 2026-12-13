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
 *
 * `maxChars` caps BOTH what is rendered and what Ctrl+Shift+V types, so the operator never types
 * text they cannot see.
 */
const code = (id: string, label: string, match: RegExp): Preset => ({
  id,
  label,
  match,
  width: 470,
  opacity: 0.78,
  dock: "bottom-right",
  peekOnly: true,
  notices: false,
  style: "code",
  maxChars: 1500,
  solve: true,
});

const form = (id: string, label: string, match: RegExp): Preset => ({
  id,
  label,
  match,
  width: 500,
  opacity: 0.76,
  dock: "bottom-right",
  peekOnly: true,
  notices: false,
  style: "typed",
  maxChars: 1200,
  solve: false,
});

const spoken = (id: string, label: string, match: RegExp): Preset => ({
  id,
  label,
  match,
  width: 520,
  opacity: 0.72,
  dock: "bottom-center",
  peekOnly: true,
  notices: false,
  style: "spoken",
  maxChars: 900,
  solve: false,
});

export const PRESETS: Preset[] = [
  spoken("micro1", "micro1 (Zara)", /micro1|zara/i),
  code("hackerrank", "HackerRank / Andela", /hackerrank|andela/i),
  code("codility", "Codility", /codility/i),
  code("codesignal", "CodeSignal", /codesignal/i),
  code("coderpad", "CoderPad", /coderpad/i),
  code("testdome", "TestDome", /testdome/i),
  code("leetcode", "LeetCode", /leetcode/i),
  code("exercism", "Exercism", /exercism/i),
  code("hackerearth", "HackerEarth", /hackerearth/i),
  code("karat", "Karat", /karat\.com|karat interview/i),
  code("devskiller", "DevSkiller", /devskiller/i),
  code("qualified", "Qualified", /qualified\.io/i),
  spoken("acloe", "Acloe", /acloe/i),
  spoken("interviewing", "interviewing.io", /interviewing\.io/i),
  spoken("hirevue", "HireVue", /hirevue/i),
  spoken("willo", "Willo", /willo/i),
  spoken("sparkhire", "Spark Hire", /sparkhire/i),
  form("greenhouse", "Greenhouse", /greenhouse\.io|boards\.greenhouse/i),
  form("lever", "Lever", /lever\.co|jobs\.lever/i),
  form("workable", "Workable", /workable\.com|apply\.workable/i),
  form("ashby", "Ashby", /ashbyhq\.com|jobs\.ashby/i),
  form("teamtailor", "Teamtailor", /teamtailor\.com/i),
  form("testgorilla", "TestGorilla", /testgorilla/i),
  form("breezy", "Breezy", /breezy\.hr/i),
  form("recruitee", "Recruitee", /recruitee\.com/i),
  form("personio", "Personio", /personio\.(com|de)/i),
  form("smartrecruiters", "SmartRecruiters", /smartrecruiters\.com/i),
  form("workday", "Workday", /myworkdayjobs\.com|workday/i),
  form("icims", "iCIMS", /icims\.com/i),
  form("taleo", "Taleo", /taleo\.net/i),
  form("bamboohr", "BambooHR", /bamboohr\.com/i),
  {
    id: "googledocs",
    label: "Google Docs",
    match: /google docs|docs\.google/i,
    width: 520,
    opacity: 0.76,
    dock: "bottom-right",
    peekOnly: true,
    notices: false,
    style: "prose",
    maxChars: 1600,
    solve: false,
  },
  {
    id: "notion",
    label: "Notion",
    match: /notion\.so|notion/i,
    width: 520,
    opacity: 0.76,
    dock: "bottom-right",
    peekOnly: true,
    notices: false,
    style: "prose",
    maxChars: 1600,
    solve: false,
  },
  {
    id: "default",
    label: "Generic",
    match: /.*/,
    width: 540,
    opacity: 0.84,
    dock: "top-center",
    peekOnly: true,
    notices: true,
    style: "prose",
    maxChars: 1800,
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
