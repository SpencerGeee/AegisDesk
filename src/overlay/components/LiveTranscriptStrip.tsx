import { useEffect, useRef } from "react";
import { useLive } from "../../shared/stores/live";

const Tag = ({ s }: { s: string }) =>
  s === "interviewer" ? (
    <span className="mr-1.5 inline-block w-9 shrink-0 text-[10px] font-semibold uppercase tracking-[0.06em] text-amber">Them</span>
  ) : (
    <span className="mr-1.5 inline-block w-9 shrink-0 text-[10px] font-semibold uppercase tracking-[0.06em] text-cyan">Me</span>
  );

export default function LiveTranscriptStrip() {
  const { lines, partial } = useLive();
  const end = useRef<HTMLDivElement>(null);
  useEffect(() => {
    // braces matter: Chromium's scrollIntoView now returns a Promise, which React would treat as a cleanup fn
    end.current?.scrollIntoView({ block: "end" });
  }, [lines.length, partial.interviewer, partial.candidate]);
  const empty = lines.length === 0 && !partial.interviewer && !partial.candidate;
  return (
    <div
      className="max-h-32 overflow-y-auto scroll-thin px-3 py-2 text-[12px] leading-[1.45]"
      style={{ maskImage: "linear-gradient(to bottom, transparent 0, #000 14px)" }}
      aria-live="polite"
    >
      {lines.slice(-12).map((l, i) => (
        <div key={i} className="flex py-[1px] text-zinc-300">
          <Tag s={l.speaker} />
          <span className="min-w-0">{l.text}</span>
        </div>
      ))}
      {(["interviewer", "candidate"] as const).map((s) =>
        partial[s] ? (
          <div key={s} className="flex py-[1px] text-zinc-500">
            <Tag s={s} />
            <span className="min-w-0">{partial[s]}…</span>
          </div>
        ) : null,
      )}
      {empty && (
        <div className="flex items-center gap-2 py-1 text-zinc-500">
          <span className="relative flex size-2">
            <span className="absolute inline-flex size-full animate-ping rounded-full bg-cyan/60" />
            <span className="relative inline-flex size-2 rounded-full bg-cyan" />
          </span>
          Listening. System audio is them, your mic is you.
        </div>
      )}
      <div ref={end} />
    </div>
  );
}
