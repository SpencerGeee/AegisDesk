import { invoke } from "@tauri-apps/api/core";
import type * as T from "./types";

export type AnswerTrigger = "manual_audio" | "vision_shot" | "ocr_only";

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

/** Solve mode lives in the webview; persist it so a reload keeps the operator's choice. */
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

/** Prompt prefix for silent, screen-only tests.  Code first, no preamble. */
export const SOLVE_PROMPT =
  "Solve what is on screen. Lead with the answer itself, then the reasoning in at most three bullets. " +
  "If it is a coding task, output only the complete runnable code, no prose before it. " +
  "If it is multiple choice, state the letter first, then one line why. Be terse.";
