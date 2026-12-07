import { useEffect } from "react";
import { ChevronLeft, ChevronRight } from "lucide-react";
import StreamMarkdown from "../../shared/StreamMarkdown";
import { useLlmStream } from "../../shared/ipc";
import { extractCitations, ms, usd } from "../../shared/format";
import { useShallow } from "zustand/react/shallow";
import { useLive } from "../../shared/stores/live";

export const KEYS: [string, string][] = [
  ["Ctrl ⇧ Space", "Answer"],
  ["Ctrl ⇧ Enter", "Ask (type)"],
  ["Ctrl ⇧ S", "Vision"],
  ["Ctrl ⇧ O", "Read screen"],
  ["Ctrl ⇧ H", "Hide"],
  ["Ctrl ⇧ T", "Click-through"],
  ["Ctrl ⇧ Arrows", "Move"],
  ["Alt ⇧ ↑ ↓", "Scroll answer"],
  ["Alt ⇧ ← →", "Prev / next"],
  ["Ctrl ⇧ R", "Reset session"],
  ["Ctrl ⇧ Q", "Restore tray"],
  ["Esc", "Stop answer"],
];

const navBtn = "grid size-5 place-items-center rounded-full text-zinc-400 transition-colors hover:bg-white/10 hover:text-white disabled:opacity-30 disabled:hover:bg-transparent";

export default function AnswerStreamCard() {
  const { answer, handleId, lastSpan, past, view } = useLive(
    useShallow((s) => ({ answer: s.answer, handleId: s.handleId, lastSpan: s.lastSpan, past: s.past, view: s.view })),
  );
  const s = useLlmStream(handleId);

  // Archive the live answer once it finishes so it can be revisited after the next one replaces it.
  useEffect(() => {
    if (s.done && !s.error && handleId && answer && s.text) {
      useLive.getState().archive({ handleId, question: answer.question, text: s.text, sources: s.sources, citations: answer.citations });
    }
  }, [s.done, s.error, s.text, s.sources, handleId, answer]);

  if (!answer && !past.length) return null;

  const old = view !== null ? past[view] : null;
  const question = old?.question ?? answer?.question ?? "";
  const text = old ? old.text : s.text;
  const sources = old ? old.sources : s.sources;
  const cites = [...new Set([...extractCitations(text), ...(old?.citations ?? answer?.citations ?? []).slice(0, 4)])];
  const streaming = !old && !s.done && !s.error;
  const liveSlot = past.length - (past.at(-1)?.handleId === handleId ? 1 : 0);
  const pos = view ?? liveSlot;
  const total = Math.max(liveSlot + (answer ? 1 : 0), past.length);
  const { step } = useLive.getState();

  return (
    <div className="flex flex-col px-3.5 py-2.5">
      <div className="mb-2 flex items-start gap-2 text-[12px] leading-snug text-amber/90">
        <span className="mt-px shrink-0 text-[10px] font-semibold uppercase tracking-[0.06em] text-amber">Q</span>
        <span className="line-clamp-2 flex-1">{question}</span>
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
      <div
        id="hud-answer"
        className={`prose-hud max-h-[340px] overflow-y-auto scroll-thin text-[14px] leading-[1.55] text-ink ${streaming && text ? "caret-blink" : ""}`}
        style={{ contain: "content" }}
      >
        {text ? (
          <StreamMarkdown text={text} />
        ) : (
          !s.error && (
            <div className="flex flex-col gap-2 pt-1" aria-busy="true">
              <div className="skeleton h-3 w-[88%]" />
              <div className="skeleton h-3 w-[72%]" />
              <div className="skeleton h-3 w-[80%]" />
            </div>
          )
        )}
        {!old && s.error && <div className="rounded-[8px] border border-crimson/30 bg-crimson/10 px-2.5 py-1.5 text-[12px] text-[#fca5a5]">{s.error}</div>}
      </div>
      {cites.length > 0 && (
        <div className="mt-2 flex flex-wrap gap-1">
          {cites.map((c) => (
            <span key={c} className="max-w-full truncate rounded-[5px] border border-cyan/25 bg-cyan/[0.08] px-1.5 py-px font-mono text-[10px] text-cyan">{c}</span>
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
          <span>TTFT <span className={(lastSpan.end_to_end_ttft_ms ?? Infinity) < 1000 ? "text-emerald" : "text-amber"}>{ms(lastSpan.end_to_end_ttft_ms)}</span></span>
          <span>LLM {ms(lastSpan.llm_ttft_ms)}</span>
          <span>{s.provider}</span>
          <span>{lastSpan.cached_tokens}/{lastSpan.input_tokens} cached</span>
          <span>{usd(lastSpan.estimated_cost_usd)}</span>
        </div>
      )}
    </div>
  );
}
