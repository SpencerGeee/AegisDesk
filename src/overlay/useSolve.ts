import { useCallback, useEffect, useRef, useState } from "react";

const MIN_CHARS = 40;
const MIN_WORDS = 8;
const MIN_SCORE = 3;
const COOLDOWN_MS = 6000;
const DEDUPE_MS = 90_000;
const SIMILARITY = 0.72;
/** Page-load settle: fire only after the OCR text stops changing for this long,
 *  so a still-loading problem page (spinner, half-rendered statement) does not
 *  burn the 90 s dedupe window on a partial read. */
const SETTLE_MS = 1800;

/** One auto-solve per problem page title for this long: OCR token overlap
 *  alone refired 6× on the same HackerRank problem (editor edits churn the
 *  token set), each costing a full vision round-trip. Manual refire via the
 *  vision hotkey bypasses this entirely. */
const TITLE_DEDUPE_MS = 300_000;
/** Listing/dashboard pages must never fire (observed: a junk stub answer from
 *  the prep-kit landing page). Problem pages carry a problem-name title. */
const LISTING_TITLE = /\b(dashboard|prep kit|home page|all challenges|challenge list|practice problems)\b/i;
/** A real problem page shows example/constraint/input-output furniture (or
 *  scores very high). Gates transitional/partial reads. */
const PROBLEM_MARKER = /example|constraint|input format|output format|sample input|sample output|problem statement|given an|given the/i;

export function screenTitle(v: unknown): string {
  if (!v || typeof v !== "object") return "";
  const o = v as Record<string, unknown>;
  for (const k of ["window_title", "windowTitle", "title"]) {
    if (typeof o[k] === "string") return (o[k] as string).trim();
  }
  return "";
}

/** Pure gate (unit-tested): may this screen auto-fire a solve? */
export function solveGate(title: string, text: string, score: number): boolean {
  if (LISTING_TITLE.test(title)) return false;
  if (score >= 6) return true;
  return PROBLEM_MARKER.test(text);
}

const CUE = /\b(what|why|how|which|when|where|who|explain|describe|define|write|implement|complete|solve|calculate|compute|given|select|choose|list|compare|difference|output|predict|prove|determine|identify|summari[sz]e)\b/gi;
const IMPERATIVE = /^(write|implement|create|build|add|fix|refactor|explain|describe|list|define|calculate|compute|solve|complete|select|choose|compare|summari[sz]e|convert|find|determine|identify)\b/i;
const CHOICE = /(^|\n)\s*[A-D][).]\s+\S/;
const CODE_HINT = /\b(function|class|method|return|const |let |var |def |SELECT|public |private )\b/;

/** Flatten the `screen:context` payload: it is `{ text }` on current builds, tolerate others. */
export function screenText(v: unknown): string {
  if (typeof v === "string") return v;
  if (!v || typeof v !== "object") return "";
  const o = v as Record<string, unknown>;
  for (const k of ["text", "ocr_text", "ocrText", "content"]) {
    if (typeof o[k] === "string") return o[k] as string;
  }
  return Object.values(o).filter((x) => typeof x === "string").join("\n");
}

function normalize(s: string): string {
  return s.replace(/\s+/g, " ").trim().toLowerCase();
}

export function questionScore(raw: string): number {
  const t = raw.trim();
  if (!t) return 0;
  let score = 0;
  if (t.endsWith("?")) score += 3;
  score += Math.min(3, new Set(t.match(CUE) ?? []).size);
  if (IMPERATIVE.test(t)) score += 2;
  if (CHOICE.test(t)) score += 2;
  if (CODE_HINT.test(t)) score += 1;
  if (t.includes("___")) score += 1;
  return score;
}

function overlap(a: Set<string>, b: Set<string>): number {
  if (!a.size || !b.size) return 0;
  let hit = 0;
  for (const w of a) if (b.has(w)) hit += 1;
  return hit / Math.min(a.size, b.size);
}

const words = (s: string) => new Set(normalize(s).split(/[^a-z0-9]+/).filter((w) => w.length > 2));

type Fired = { at: number; tokens: Set<string> };

export interface SolveOptions {
  enabled: boolean;
  onFire: (text: string) => void;
}

export function useSolve({ enabled, onFire }: SolveOptions) {
  const [lastScore, setLastScore] = useState(0);
  const [fires, setFires] = useState(0);
  const fired = useRef<Fired[]>([]);
  const firedTitles = useRef<{ title: string; at: number }[]>([]);
  const lastAt = useRef(0);
  const pending = useRef<{ text: string; title: string; tokens: Set<string>; timer: ReturnType<typeof setTimeout> } | null>(null);
  const cb = useRef(onFire);
  cb.current = onFire;

  const clearPending = useCallback(() => {
    if (pending.current) clearTimeout(pending.current.timer);
    pending.current = null;
  }, []);

  const reset = useCallback(() => {
    clearPending();
    fired.current = [];
    // firedTitles intentionally NOT cleared: preset churn (foreground window
    // flips code↔generic) toggles `enabled` and calls reset — clearing titles
    // there re-armed auto-solve on the same problem every window switch
    // (observed 6 fires, each ~25s). Titles expire by TITLE_DEDUPE_MS.
    lastAt.current = 0;
    setLastScore(0);
  }, [clearPending]);

  const titleSolved = useCallback((title: string, now: number) => {
    if (!title) return false;
    firedTitles.current = firedTitles.current.filter((f) => now - f.at < TITLE_DEDUPE_MS);
    return firedTitles.current.some((f) => f.title === title);
  }, []);

  const fireNow = useCallback(
    (text: string, title: string, tokens: Set<string>) => {
      const now = Date.now();
      if (now - lastAt.current < COOLDOWN_MS) return;
      if (titleSolved(title, now)) return;
      fired.current = fired.current.filter((f) => now - f.at < DEDUPE_MS);
      if (fired.current.some((f) => overlap(f.tokens, tokens) >= SIMILARITY)) return;
      fired.current.push({ at: now, tokens });
      if (title) firedTitles.current.push({ title, at: now });
      lastAt.current = now;
      setFires((n) => n + 1);
      cb.current(text);
    },
    [titleSolved],
  );

  const observe = useCallback(
    (payload: unknown) => {
      if (!enabled) return;
      const text = screenText(payload).trim();
      if (text.length < MIN_CHARS) return;
      if (text.split(/\s+/).length < MIN_WORDS) return;

      const score = questionScore(text);
      setLastScore(score);
      if (score < MIN_SCORE) return;

      const title = screenTitle(payload);
      if (!solveGate(title, text, score)) return;
      if (titleSolved(title, Date.now())) {
        clearPending();
        return;
      }

      // Settle debounce: (re)schedule the fire 1.8 s out; a materially new
      // text replaces the pending candidate, a similar one just extends the
      // settle with the fuller/latest read. Cooldown/dedupe re-checked at fire.
      const tokens = words(text);
      if (pending.current) clearTimeout(pending.current.timer);
      pending.current = {
        text,
        title,
        tokens,
        timer: setTimeout(() => {
          pending.current = null;
          fireNow(text, title, tokens);
        }, SETTLE_MS),
      };
    },
    [enabled, fireNow, titleSolved, clearPending],
  );

  // Disabling clears history so re-arming on the same question can fire again.
  useEffect(() => {
    if (!enabled) reset();
  }, [enabled, reset]);

  return { observe, reset, lastScore, fires };
}
