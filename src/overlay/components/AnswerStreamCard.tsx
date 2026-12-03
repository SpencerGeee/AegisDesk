import ReactMarkdown from "react-markdown";
import { useLlmStream } from "../../shared/ipc";
import { extractCitations, ms, usd } from "../../shared/format";
import { useLive } from "../../shared/stores/live";

const KEYS: [string, string][] = [
  ["Ctrl ⇧ Space", "Answer"],
  ["Ctrl ⇧ S", "Vision"],
  ["Ctrl ⇧ O", "Read screen"],
  ["Ctrl ⇧ H", "Hide"],
  ["Ctrl ⇧ T", "Click-through"],
  ["Ctrl ⇧ Arrows", "Move"],
  ["Esc", "Stop answer"],
];

export default function AnswerStreamCard() {
  const { answer, handleId, lastSpan } = useLive();
  const s = useLlmStream(handleId);
  if (!answer) {
    return (
      <div className="grid grid-cols-2 gap-x-4 gap-y-1.5 px-3 py-3 text-[11.5px]">
        {KEYS.map(([k, v]) => (
          <div key={k} className="flex items-center justify-between gap-2">
            <span className="text-zinc-500">{v}</span>
            <kbd className="rounded-[5px] border border-white/10 bg-white/[0.04] px-1.5 py-0.5 text-zinc-300">{k}</kbd>
          </div>
        ))}
      </div>
    );
  }
  const cites = [...new Set([...extractCitations(s.text), ...answer.citations.slice(0, 4)])];
  const streaming = !s.done && !s.error;
  return (
    <div className="flex min-h-0 flex-1 flex-col px-3 py-2.5">
      <div className="mb-2 flex gap-2 text-[12px] leading-snug text-amber/90">
        <span className="mt-px shrink-0 text-[10px] font-semibold uppercase tracking-[0.06em] text-amber">Q</span>
        <span className="line-clamp-2">{answer.question}</span>
      </div>
      <div className={`prose-hud min-h-0 flex-1 overflow-y-auto scroll-thin text-[14px] leading-[1.55] text-ink ${streaming && s.text ? "caret-blink" : ""}`} style={{ contain: "content" }}>
        {s.text ? (
          <ReactMarkdown>{s.text}</ReactMarkdown>
        ) : (
          !s.error && (
            <div className="flex flex-col gap-2 pt-1" aria-busy="true">
              <div className="skeleton h-3 w-[88%]" />
              <div className="skeleton h-3 w-[72%]" />
              <div className="skeleton h-3 w-[80%]" />
            </div>
          )
        )}
        {s.error && <div className="rounded-[8px] border border-crimson/30 bg-crimson/10 px-2.5 py-1.5 text-[12px] text-[#fca5a5]">{s.error}</div>}
      </div>
      {cites.length > 0 && (
        <div className="mt-2 flex flex-wrap gap-1">
          {cites.map((c) => (
            <span key={c} className="max-w-full truncate rounded-[5px] border border-cyan/25 bg-cyan/[0.08] px-1.5 py-px font-mono text-[10px] text-cyan">{c}</span>
          ))}
        </div>
      )}
      {s.done && lastSpan && (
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
