import { useEffect, useRef } from "react";
import { ChevronDown } from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { useLive } from "../../shared/stores/live";

const Tag = ({ s }: { s: string }) => (
  <span className={`mr-1.5 inline-block w-9 shrink-0 text-[10px] font-semibold uppercase tracking-[0.06em] ${s === "interviewer" ? "text-warn" : "text-accent"}`}>
    {s === "interviewer" ? "Them" : "Me"}
  </span>
);

/** Live captions. Collapsed: one ticker line (what's being said right now). Expanded: the recent conversation. */
export default function LiveTranscriptStrip({ open, onToggle }: { open: boolean; onToggle: () => void }) {
  const { lines, partial } = useLive(useShallow((s) => ({ lines: s.lines, partial: s.partial })));
  const end = useRef<HTMLDivElement>(null);
  useEffect(() => {
    // braces matter: Chromium's scrollIntoView returns a Promise, which React would treat as a cleanup fn
    if (open) end.current?.scrollIntoView({ block: "end" });
  }, [open, lines.length, partial.interviewer, partial.candidate]);

  const live = partial.interviewer ? { speaker: "interviewer", text: partial.interviewer, partial: true } : partial.candidate ? { speaker: "candidate", text: partial.candidate, partial: true } : lines.at(-1) ? { ...lines.at(-1)!, partial: false } : null;

  return (
    <div className="border-b border-white/[0.07]">
      <button onClick={onToggle} aria-expanded={open} className="flex w-full items-center gap-1 px-3.5 py-2 text-left text-[12px] leading-[1.45] hover:bg-white/[0.03]">
        {live ? (
          <span className={`flex min-w-0 flex-1 ${live.partial ? "text-zinc-50/55" : "text-zinc-50/80"}`}>
            <Tag s={live.speaker} />
            <span className="truncate">{live.text}</span>
          </span>
        ) : (
          <span className="flex flex-1 items-center gap-2 text-zinc-50/45">
            <span className="relative flex size-1.5">
              <span className="absolute inline-flex size-full animate-ping rounded-full bg-accent/60" />
              <span className="relative inline-flex size-1.5 rounded-full bg-accent" />
            </span>
            Listening — system audio is them, your mic is you.
          </span>
        )}
        <ChevronDown size={13} className={`shrink-0 text-zinc-50/40 transition-transform duration-200 ${open ? "rotate-180" : ""}`} />
      </button>
      {open && (
        <div className="max-h-40 overflow-y-auto scroll-thin px-3.5 pb-2 text-[12px] leading-[1.45]" aria-live="polite">
          {lines.slice(-20).map((l, i) => (
            <div key={`${l.at}-${i}`} className="flex py-[1px] text-zinc-50/75">
              <Tag s={l.speaker} />
              <span className="min-w-0">{l.text}</span>
            </div>
          ))}
          {(["interviewer", "candidate"] as const).map((s) =>
            partial[s] ? (
              <div key={s} className="flex py-[1px] text-zinc-50/45">
                <Tag s={s} />
                <span className="min-w-0">{partial[s]}…</span>
              </div>
            ) : null,
          )}
          <div ref={end} />
        </div>
      )}
    </div>
  );
}
