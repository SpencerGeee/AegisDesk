import { ScanText } from "lucide-react";
import { api } from "../../shared/ipc";
import { useLive } from "../../shared/stores/live";

export default function ScreenContextPill() {
  const { screen, status } = useLive();
  const ocr = status?.ocr ?? "starting";
  const tone = ocr === "active" ? "text-cyan border-cyan/30 bg-cyan/[0.06]" : ocr === "unavailable" ? "text-amber border-amber/40 bg-amber/[0.08]" : "text-zinc-400 border-white/12";
  return (
    <div className="flex items-center gap-2 border-t border-white/[0.08] px-3 py-2 text-[11px]">
      <button
        onClick={() => api.forceOcr()}
        className={`inline-flex h-[22px] shrink-0 items-center gap-1.5 rounded-full border px-2 font-medium transition-colors hover:bg-white/[0.06] ${tone}`}
        title="Read the screen now (Ctrl+Shift+O)"
      >
        <ScanText size={11} /> OCR {ocr}
      </button>
      {ocr === "unavailable" ? (
        <span className="truncate text-amber/90" title="Settings → Time & language → Language & region → add a language with OCR">
          Add a Windows OCR language pack to read the screen.
        </span>
      ) : (
        screen && (
          <span className="tnum min-w-0 truncate text-zinc-500" title={screen.text.slice(0, 600)}>
            <span className="text-zinc-300">{screen.window_title || "Screen"}</span> · {screen.text.length.toLocaleString()} chars · {Math.round(screen.ocr_ms)} ms
          </span>
        )
      )}
      <span className="ml-auto shrink-0 font-mono text-[10.5px] text-zinc-600">VAD {status?.vad || "…"}</span>
      {status && status.dropped_frames > 0 && <span className="tnum shrink-0 font-mono text-[10.5px] text-[#f87171]">{status.dropped_frames} drops</span>}
    </div>
  );
}
