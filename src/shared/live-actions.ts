import { invoke } from "@tauri-apps/api/core";
import type * as T from "./types";

export type AnswerTrigger = "manual_audio" | "vision_shot" | "solve_vision" | "ocr_only";
export type AnswerStyle = "spoken" | "code" | "typed" | "prose";

/**
 * Fire an answer.  Newer builds accept a prompt override; older ones ignore the extra field, so a
 * rejected call is retried without it instead of failing the trigger.
 */
export async function triggerAnswer(trigger: AnswerTrigger, promptOverride?: string): Promise<void> {
  if (promptOverride) {
    try {
      await invoke("overlay_trigger_answer", { trigger, promptOverride });
      return;
    } catch {
      /* fall through to the no-override form */
    }
  }
  await invoke("overlay_trigger_answer", { trigger });
}

export const copyText = (text: string) => invoke<number>("overlay_copy", { text });

/** Editor kind hint for `stealth_type`: explicit overrides the backend's
 *  per-target profile heuristic (a browser class can't tell Docs from CoderPad). */
export type EditorKindHint = "plain" | "code" | "rich";

/** Type `text` into the foreground editor via SendInput (Ctrl+Shift+V). The backend
 *  deslops/prepares unless `raw`, restores the remembered foreground window, and
 *  aborts on focus change — see `stealth::typing`. `resumeFrom` is a character
 *  offset into the prepared text from a previous aborted report's `chars`. */
export const typeAnswerText = (
  text: string,
  raw = false,
  opts?: { resumeFrom?: number; editor?: EditorKindHint },
) =>
  invoke<T.StealthTypeReport>("stealth_type", {
    text,
    raw,
    resumeFrom: opts?.resumeFrom ?? 0,
    editor: opts?.editor ?? null,
  });

export const setPeek = (on: boolean) => invoke<boolean>("overlay_peek", { on });

const SOLVE_KEY = "aegis.solve";

export function readSolve(): boolean {
  try {
    return localStorage.getItem(SOLVE_KEY) === "1";
  } catch {
    return false;
  }
}

export function writeSolve(on: boolean): void {
  try {
    localStorage.setItem(SOLVE_KEY, on ? "1" : "0");
  } catch {
    /* private mode */
  }
}

/**
 * Prompt per answer style.  A proctor photographs the monitor and a human may read the photo, so
 * `spoken` must be sayable out loud and `code` must be pasteable without cleanup.
 */
export const STYLE_PROMPT: Record<AnswerStyle, string> = {
  spoken:
    "Answer as the candidate, out loud. First person, natural, 2-4 short sentences, no bullets, no " +
    "preamble, no headings. Lead with the direct answer, then one concrete detail that proves it. " +
    "Sound like an engineer talking, not a document.",
  code:
    "Solve it in code. Output only the complete runnable solution, no prose before it. " +
    "If it is multiple choice, give the letter first then one line why.",
  typed:
    "Answer in the shortest form that is still correct. Lead with the answer, then at most two short " +
    "bullets of reasoning. No preamble, no restating the question.",
  prose:
    "Solve what is on screen. Lead with the answer, then the reasoning in at most three bullets. Be terse.",
};

export function stylePrompt(style: AnswerStyle, screen: string): string {
  return `${STYLE_PROMPT[style]}\n\nScreen text:\n${screen.slice(0, 2500)}`;
}

/** Vision-first solve instruction (coding presets): the screenshot is the problem source of truth. */
export const SOLVE_VISION_PROMPT =
  "Solve the coding problem shown in the screenshot. Read the full statement, constraints, examples and stub signature in the image; use the OCR text only as a supplement. Output only the complete runnable solution in the stub's language.";

/** Legacy single-prompt solve text, kept for any caller still importing it. */
export const SOLVE_PROMPT =
  "Solve what is on screen. Lead with the answer itself, then the reasoning in at most three bullets. " +
  "If it is a coding task, output only the complete runnable code, no prose before it. " +
  "If it is multiple choice, state the letter first, then one line why. Be terse.";
