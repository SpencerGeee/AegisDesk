import { useCallback, useEffect, useRef, useState } from "react";

const MIN_CHARS = 40;
const MIN_WORDS = 8;
const MIN_SCORE = 3;
const COOLDOWN_MS = 6000;
const DEDUPE_MS = 90_000;
const SIMILARITY = 0.72;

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
  const lastAt = useRef(0);
  const cb = useRef(onFire);
  cb.current = onFire;

  const reset = useCallback(() => {
    fired.current = [];
    lastAt.current = 0;
    setLastScore(0);
  }, []);

  const observe = useCallback(
    (payload: unknown) => {
      if (!enabled) return;
      const text = screenText(payload).trim();
      if (text.length < MIN_CHARS) return;
      if (text.split(/\s+/).length < MIN_WORDS) return;

      const score = questionScore(text);
      setLastScore(score);
      if (score < MIN_SCORE) return;

      const now = Date.now();
      if (now - lastAt.current < COOLDOWN_MS) return;

      const tokens = words(text);
      fired.current = fired.current.filter((f) => now - f.at < DEDUPE_MS);
      if (fired.current.some((f) => overlap(f.tokens, tokens) >= SIMILARITY)) return;

      fired.current.push({ at: now, tokens });
      lastAt.current = now;
      setFires((n) => n + 1);
      cb.current(text);
    },
    [enabled],
  );

  // Disabling clears history so re-arming on the same question can fire again.
  useEffect(() => {
    if (!enabled) reset();
  }, [enabled, reset]);

  return { observe, reset, lastScore, fires };
}
