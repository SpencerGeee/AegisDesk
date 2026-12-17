import { useEffect, useRef, useState } from "react";
import { Check, ChevronLeft, ChevronRight, Copy } from "lucide-react";
import StreamMarkdown from "../../shared/StreamMarkdown";
import { useEvent, useLlmStream } from "../../shared/ipc";
import { extractCitations, ms, usd } from "../../shared/format";
import { copyText, setPeek, typeAnswerText } from "../../shared/live-actions";
import { useShallow } from "zustand/react/shallow";
import { useLive } from "../../shared/stores/live";

export const KEYS: [string, string][] = [
  ["Ctrl ⇧ Space", "Answer"],
  ["Ctrl ⇧ Enter", "Ask (type)"],
  ["Ctrl ⇧ C", "Copy answer"],
  ["Ctrl ⇧ V", "Type answer"],
  ["Ctrl ⇧ M", "Mute mic"],
  ["Ctrl ⇧ W", "Exit to workspace"],
  ["Ctrl ⇧ A", "Auto-solve"],
  ["Alt `", "Peek (hold)"],
  ["Ctrl ⇧ S", "Vision"],
  ["Ctrl ⇧ O", "Read screen"],
  ["Ctrl ⇧ H", "Hide"],
  ["Ctrl ⇧ T", "Click-through"],
  ["Ctrl ⇧ Arrows", "Move"],
  ["Alt ⇧ ↑ ↓", "Scroll answer"],
  ["Alt ⇧ ← →", "Prev / next"],
  ["Ctrl ⇧ N", "Show/hide notices"],
  ["Ctrl ⇧ R", "Reset session"],
  ["Ctrl ⇧ Q", "Restore tray"],
  ["Esc", "Stop answer"],
];

const navBtn =
  "grid size-5 place-items-center rounded-full text-zinc-400 transition-colors hover:bg-white/10 hover:text-zinc-50 disabled:opacity-30 disabled:hover:bg-transparent";

/** How long a settled answer stays readable before the HUD releases. */
const GRACE_MS = 30_000;

/** Answers are glanceable, not documents.  Clip what is rendered (per-preset `cap`) and keep the rest copyable. */
export default function AnswerStreamCard({ cap = 2600, holdPeek = false }: { cap?: number; holdPeek?: boolean }) {
  const { answer, handleId, lastSpan, past, view, panicHidden } = useLive(
    useShallow((s) => ({
      answer: s.answer,
      handleId: s.handleId,
      lastSpan: s.lastSpan,
      past: s.past,
      view: s.view,
      // Panic-hide lives on stealth, not on the live `status` object.
      panicHidden: s.stealth?.panic_hidden ?? false,
    })),
  );
  const s = useLlmStream(handleId);
  const [copied, setCopied] = useState(false);
  const [typing, setTyping] = useState(false);
  const [grace, setGrace] = useState(false);
  // Char offset of an aborted type run for the answer text it belongs to, so
  // pressing V again resumes where the caret stopped instead of retyping.
  const resumeRef = useRef<{ text: string; chars: number }>({ text: "", chars: 0 });
  const sRef = useRef(s);
  sRef.current = s;

  // Archive the live answer once it finishes so it can be revisited after the next one replaces it.
  useEffect(() => {
    if (s.done && !s.error && handleId && answer && s.text) {
      useLive.getState().archive({ handleId, question: answer.question, text: s.text, sources: s.sources, citations: answer.citations });
    }
  }, [s.done, s.error, s.text, s.sources, handleId, answer]);

  const old = view !== null ? past[view] : null;

  // Persistence: a new stream resets to empty until its first token (which can
  // be seconds away). Keep the last finished/on-screen answer rendered until
  // the new stream produces text, so speaking never blanks the card.
  const heldRef = useRef<{ handleId: string | null; question: string; text: string; sources: typeof s.sources }>({ handleId: null, question: "", text: "", sources: [] });
  useEffect(() => {
    if (!old && s.text) heldRef.current = { handleId, question: answer?.question ?? "", text: s.text, sources: s.sources };
  }, [s.text, s.sources, handleId, answer, old]);
  const held = !old && !s.text && !s.done && !s.error && heldRef.current.text && heldRef.current.handleId !== handleId ? heldRef.current : null;

  const full = old ? old.text : s.text || held?.text || "";

  // Grace window after an answer settles, so a spoken answer stays readable while you say it.
  // Keyed on `typing` too: a long type run that outlasts the window restarts it, so the HUD
  // releases 30s after typing ends rather than the moment it ends.
  useEffect(() => {
    if (!s.done || typing) {
      setGrace(true);
      return;
    }
    const id = setTimeout(() => setGrace(false), GRACE_MS);
    return () => clearTimeout(id);
  }, [s.done, typing]);

  // peekOnly presets hide the HUD after 8s (peek.rs IDLE_HIDE_MS). Re-arm while the answer is
  // live, being typed, or inside the grace window, and release when it settles. Skipped while
  // panic-hidden: peeking would resurrect a HUD the operator just panic-hid.
  useEffect(() => {
    if (!holdPeek || !answer) return;
    if (panicHidden) return;
    const live = !!old || grace || typing;
    if (!live) {
      void setPeek(false);
      return;
    }
    void setPeek(true);
    const id = setInterval(() => void setPeek(true), 4000);
    return () => clearInterval(id);
  }, [holdPeek, answer, old, grace, typing, panicHidden]);

  const doCopy = async () => {
    if (!full) return;
    try {
      await copyText(full);
      setCopied(true);
      setTimeout(() => setCopied(false), 1500);
    } catch {
      try {
        await navigator.clipboard.writeText(full);
        setCopied(true);
        setTimeout(() => setCopied(false), 1500);
      } catch {
        /* nothing else to try */
      }
    }
  };

  // C = paste (clipboard copy above, visible in the replay); V = type (SendInput).
  const doType = async () => {
    // No text yet is fine while streaming (long TTFT): the wait below covers it.
    if (!full && !answer) return;
    // Never type a half-streamed answer — but don't drop the keypress either:
    // with slow providers the stream can run tens of seconds, and a silently
    // ignored Ctrl+Shift+V reads as "typing is broken". Wait for completion
    // (bounded), then type the finished text. Archived answers are complete.
    if (!old && !sRef.current.done) {
      const deadline = Date.now() + 120_000;
      while (!sRef.current.done && !sRef.current.error && Date.now() < deadline) {
        await new Promise((r) => setTimeout(r, 250));
      }
      if (sRef.current.error) {
        console.warn("answer failed to stream:", sRef.current.error);
        return;
      }
    }
    // Type exactly what is on screen: the display is capped per preset and the
    // operator cannot proofread what they cannot see. Re-read the live text after
    // any wait above — `full` here is the render-time snapshot.
    const sourceText = old ? full : sRef.current.text || full;
    const target = sourceText.length > cap ? sourceText.slice(0, cap) : sourceText;
    if (resumeRef.current.text !== target) resumeRef.current = { text: target, chars: 0 };
    setTyping(true);
    try {
      const report = await typeAnswerText(target, false, { resumeFrom: resumeRef.current.chars });
      resumeRef.current.chars = report.aborted ? report.chars : 0;
      if (report.aborted) console.warn("typing stopped:", report.reason);
    } catch (e) {
      console.warn("typing stopped:", e);
    } finally {
      setTyping(false);
    }
  };

  // Global hotkeys land here rather than in the parent so copy/type never need prop drilling.
  // The backend `remember()`s the foreground editor before emitting `type_answer`, and the
  // WinEvent foreground hook keeps the last non-HUD window remembered for the read-then-type flow.
  useEvent("hud:command", (cmd) => {
    if (cmd === "copy_answer") void doCopy();
    if (cmd === "type_answer") void doType();
  });

  if (!answer && !past.length) return null;

  const question = old?.question ?? (held ? held.question : answer?.question ?? "");
  const sources = old ? old.sources : s.sources.length ? s.sources : held?.sources ?? [];
  const cites = [...new Set([...extractCitations(full), ...(old?.citations ?? (held ? [] : answer?.citations ?? [])).slice(0, 4)])];
  const streaming = !old && !s.done && !s.error && !held;
  const liveSlot = past.length - (past.at(-1)?.handleId === handleId ? 1 : 0);
  const pos = view ?? liveSlot;
  const total = Math.max(liveSlot + (answer ? 1 : 0), past.length);
  const { step } = useLive.getState();
  const shown = full.length > cap ? `${full.slice(0, cap)}…` : full;

  return (
    <div className="flex flex-col px-3.5 py-2.5">
      <div className="mb-2 flex items-start gap-2 text-[12px] leading-snug text-warn/90">
        <span className="mt-px shrink-0 text-[10px] font-semibold uppercase tracking-[0.06em] text-warn">Q</span>
        <span className="line-clamp-2 flex-1">{question}</span>
        {full && (
          <button className={navBtn} aria-label="Copy answer" title="Copy answer (Ctrl+Shift+C)" onClick={doCopy}>
            {copied ? <Check size={12} className="text-ok" /> : <Copy size={12} />}
          </button>
        )}
        {total > 1 && (
          <span className="flex shrink-0 items-center gap-0.5 text-zinc-500" title="Answer history (Alt+Shift+Left/Right)">
            <button className={navBtn} aria-label="Previous answer" disabled={pos === 0} onClick={() => step(-1)}>
              <ChevronLeft size={13} />
            </button>
            <span className="tnum font-mono text-[10px]">
              {pos + 1}/{total}
            </span>
            <button className={navBtn} aria-label="Next answer" disabled={view === null} onClick={() => step(1)}>
              <ChevronRight size={13} />
            </button>
          </span>
        )}
      </div>
      {held && <div className="mb-1.5 text-[10px] font-medium uppercase tracking-[0.08em] text-zinc-500">Previous answer · new one loading…</div>}
      <div
        id="hud-answer"
        className={`prose-hud max-h-[340px] overflow-y-auto scroll-thin text-[14px] leading-[1.55] text-ink ${streaming && full ? "caret-blink" : ""}`}
        style={{ contain: "content" }}
      >
        {shown ? (
          <StreamMarkdown text={shown} />
        ) : (
          !s.error && (
            <div className="flex flex-col gap-2 pt-1" aria-busy="true">
              <div className="skeleton h-3 w-[88%]" />
              <div className="skeleton h-3 w-[72%]" />
              <div className="skeleton h-3 w-[80%]" />
            </div>
          )
        )}
        {!old && s.error && <div className="rounded-[8px] border border-err/30 bg-err/10 px-2.5 py-1.5 text-[12px] text-err-soft">{s.error}</div>}
      </div>
      {cites.length > 0 && (
        <div className="mt-2 flex flex-wrap gap-1">
          {cites.map((c) => (
            <span key={c} className="max-w-full truncate rounded-[5px] border border-accent/25 bg-accent/[0.08] px-1.5 py-px font-mono text-[10px] text-accent">
              {c}
            </span>
          ))}
        </div>
      )}
      {sources.length > 0 && (
        <div className="mt-1.5 flex flex-wrap gap-1">
          {sources.slice(0, 4).map((w) => (
            <span key={w.url} title={w.url} className="max-w-[48%] truncate rounded-[5px] border border-white/10 bg-white/[0.04] px-1.5 py-px text-[10px] text-zinc-400">
              ↗ {w.title}
            </span>
          ))}
        </div>
      )}
      {!old && s.done && lastSpan && (
        <div className="tnum mt-2 flex flex-wrap gap-x-3 font-mono text-[10px] text-zinc-500">
          <span>
            TTFT{" "}
            <span className={(lastSpan.end_to_end_ttft_ms ?? Infinity) < 1000 ? "text-ok" : "text-warn"}>{ms(lastSpan.end_to_end_ttft_ms)}</span>
          </span>
          <span>LLM {ms(lastSpan.llm_ttft_ms)}</span>
          <span>{s.provider}</span>
          <span>
            {lastSpan.cached_tokens}/{lastSpan.input_tokens} cached
          </span>
          <span>{usd(lastSpan.estimated_cost_usd)}</span>
        </div>
      )}
    </div>
  );
}
