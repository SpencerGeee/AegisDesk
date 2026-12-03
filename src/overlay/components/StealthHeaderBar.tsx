import type { ReactNode } from "react";
import { Camera, EyeOff, Lock, LockOpen, MousePointerClick, Power, Sparkles, Zap } from "lucide-react";
import { api } from "../../shared/ipc";
import { useLive } from "../../shared/stores/live";

const pill = "inline-flex h-[22px] items-center gap-1.5 rounded-full border px-2 text-[11px] font-medium leading-none";
const engineName = (b: string) => (b === "whisper_sidecar" ? "Local Whisper" : b.startsWith("deepgram") ? "Deepgram" : b.startsWith("groq") ? "Groq" : b);

function Tool({ title, onClick, active, children, accent }: { title: string; onClick: () => void; active?: boolean; accent?: boolean; children: ReactNode }) {
  return (
    <button
      title={title}
      aria-label={title}
      onClick={onClick}
      className={`inline-flex h-7 items-center gap-1.5 rounded-[8px] border px-2 text-[11.5px] font-medium transition-[background-color,border-color,color,transform] duration-150 ease-[cubic-bezier(0.32,0.72,0,1)] active:scale-95 ${
        accent ? "border-cyan/40 bg-cyan/[0.12] text-cyan hover:bg-cyan/20" : active ? "border-cyan/35 bg-cyan/[0.08] text-cyan" : "border-white/10 bg-white/[0.04] text-zinc-300 hover:border-white/20 hover:bg-white/[0.08] hover:text-white"
      }`}
    >
      {children}
    </button>
  );
}

export default function StealthHeaderBar() {
  const { stealth, status } = useLive();
  const locked = !!stealth?.excluded_from_capture;
  const ct = !!stealth?.click_through_enabled;
  const backends = Object.entries(status?.stt_backend ?? {});
  const local = backends.some(([, b]) => b === "whisper_sidecar");
  return (
    <div data-tauri-drag-region className="flex cursor-move select-none flex-col gap-2 border-b border-white/[0.08] px-3 pb-2.5 pt-2.5">
      <div data-tauri-drag-region className="flex items-center gap-1.5">
        <span
          className={`${pill} ${locked ? "border-emerald/35 bg-emerald/[0.1] text-emerald" : "animate-pulse border-crimson/60 bg-crimson/20 text-[#fca5a5]"}`}
          title={`Capture exclusion ${locked ? "verified" : "NOT active"} · DWM recoveries: ${stealth?.dwm_recovery_count ?? 0}`}
        >
          {locked ? <Lock size={11} /> : <LockOpen size={11} />} {locked ? "Hidden from capture" : "Visible to capture"}
        </span>
        {ct && <span className={`${pill} border-amber/40 bg-amber/10 text-amber`}><MousePointerClick size={11} /> Click-through</span>}
        <span className={`${pill} ${local ? "border-amber/40 bg-amber/10 text-amber" : "border-white/12 bg-white/[0.03] text-zinc-300"}`} title="Speech-to-text engine per channel">
          {backends.length
            ? backends.map(([c, b]) => (
                <span key={c} className="inline-flex items-center gap-1">
                  <span className={c === "interviewer" ? "text-amber" : "text-cyan"}>{c === "interviewer" ? "Them" : "Me"}</span>
                  {engineName(b)}
                </span>
              ))
            : "Speech starting…"}
        </span>
        <div className="ml-auto flex items-center gap-1">
          {!locked && (
            <button className={`${pill} border-crimson/60 bg-crimson/15 text-[#fca5a5] hover:bg-crimson/25`} onClick={() => api.setStealth({ panicHide: false })} title="Re-apply capture exclusion">
              Re-lock
            </button>
          )}
          <button
            title="End session and export transcript"
            aria-label="End session"
            className="grid size-7 place-items-center rounded-[8px] text-zinc-400 transition-colors hover:bg-crimson/15 hover:text-[#f87171]"
            onClick={() => api.closeOverlay()}
          >
            <Power size={14} />
          </button>
        </div>
      </div>
      <div className="flex items-center gap-1.5">
        <Tool accent title="Answer now (Ctrl+Shift+Space)" onClick={() => api.triggerAnswer("manual_audio")}>
          <Sparkles size={13} /> Answer
        </Tool>
        <Tool title="Answer from a screenshot (Ctrl+Shift+S)" onClick={() => api.triggerAnswer("vision_shot")}>
          <Camera size={13} /> Vision
        </Tool>
        <Tool title="Auto-answer detected questions" active={!!status?.auto_answer} onClick={() => api.setAutoAnswer(!status?.auto_answer)}>
          <Zap size={13} /> Auto {status?.auto_answer ? "on" : "off"}
        </Tool>
        <span className="mx-0.5 h-4 w-px bg-white/10" />
        <Tool title="Click-through (Ctrl+Shift+T to toggle back)" onClick={() => api.setStealth({ clickThrough: true })}>
          <MousePointerClick size={13} />
        </Tool>
        <Tool title="Hide HUD (Ctrl+Shift+H)" onClick={() => api.setStealth({ panicHide: true })}>
          <EyeOff size={13} />
        </Tool>
        <label className="ml-auto flex items-center gap-2" title="HUD opacity">
          <input
            type="range"
            min={0.3}
            max={1}
            step={0.02}
            value={stealth?.opacity ?? 0.88}
            onChange={(e) => api.setStealth({ opacity: Number(e.target.value) })}
            className="w-20 accent-cyan-400"
            aria-label="HUD opacity"
          />
          <span className="tnum w-8 text-right font-mono text-[10.5px] text-zinc-500">{Math.round((stealth?.opacity ?? 0.88) * 100)}%</span>
        </label>
      </div>
    </div>
  );
}
