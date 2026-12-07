import { useEffect, useState, type ReactNode } from "react";
import { Camera, EyeOff, Keyboard, Lock, LockOpen, MessageSquare, MoreHorizontal, MousePointerClick, Power, RotateCcw, ScanText, Sparkles, Zap } from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { api } from "../../shared/ipc";
import { useLive } from "../../shared/stores/live";

const ease = "transition-[background-color,color,filter,transform] duration-150 ease-[cubic-bezier(0.32,0.72,0,1)] active:scale-[0.96]";

function Btn({ title, onClick, children, accent, on }: { title: string; onClick: () => void; children: ReactNode; accent?: boolean; on?: boolean }) {
  return (
    <button
      title={title}
      aria-label={title}
      onClick={onClick}
      className={`inline-flex h-7 items-center gap-1.5 rounded-full px-2.5 text-[12px] font-medium ${ease} ${
        accent
          ? "bg-[linear-gradient(180deg,#3fdcf2,#0e9fbf)] font-semibold text-[#03161c] shadow-[0_2px_10px_rgb(34_211_238/0.25),inset_0_0.5px_0_rgb(255_255_255/0.55)] hover:brightness-110"
          : on
            ? "bg-white/[0.1] text-cyan"
            : "text-white/70 hover:bg-white/[0.08] hover:text-white"
      }`}
    >
      {children}
    </button>
  );
}

function Timer({ since }: { since: number | undefined }) {
  const [now, setNow] = useState(Date.now());
  useEffect(() => {
    const t = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(t);
  }, []);
  const s = since ? Math.max(0, Math.floor((now - since) / 1000)) : 0;
  return <span className="tnum font-mono text-[11.5px] text-white/60">{`${Math.floor(s / 60)}`.padStart(2, "0")}:{`${s % 60}`.padStart(2, "0")}</span>;
}

function Item({ icon, label, kbd, onClick, danger }: { icon: ReactNode; label: string; kbd?: string; onClick: () => void; danger?: boolean }) {
  return (
    <button onClick={onClick} className={`flex w-full items-center gap-2.5 rounded-[8px] px-2.5 py-1.5 text-left text-[12px] ${ease} ${danger ? "text-[#fca5a5] hover:bg-crimson/15" : "text-white/80 hover:bg-white/[0.07]"}`}>
      <span className="text-white/50">{icon}</span>
      <span className="flex-1">{label}</span>
      {kbd && <kbd className="font-sans text-[10.5px] text-white/35">{kbd}</kbd>}
    </button>
  );
}

/** Cluely-style floating control bar: live dot + timer, Ask, Answer, Auto, Hide, and a "more" menu. Drag anywhere on it. */
export default function ControlPill({ onAsk, onKeys }: { onAsk: () => void; onKeys: () => void }) {
  const { stealth, status, hook } = useLive(useShallow((s) => ({ stealth: s.stealth, status: s.status, hook: s.hook })));
  const [menu, setMenu] = useState(false);
  const locked = !!stealth?.excluded_from_capture;
  const answering = !!status?.answering;
  // Spec: injected non-empty = green, elevation skips = amber, any detour/installation fault = red.
  const hookTone = !hook
    ? "idle"
    : hook.faults > 0
      ? "red"
      : hook.needs_elevation
        ? "amber"
        : hook.injected.length > 0
          ? "green"
          : hook.dll_present
            ? "idle"
            : "amber";
  const hookTip = !hook
    ? "Capture hook: starting…"
    : hook.faults > 0
      ? `Capture hook fault (${hook.faults}) — see docs/HOOK.md`
      : hook.needs_elevation
        ? `Capture hook skipped ${hook.skipped_elevated.length} elevated app(s) — relaunch AegisDesk as administrator to arm them`
        : hook.injected.length > 0
          ? `Capture hook armed in ${hook.injected.length} app(s)`
          : hook.dll_present
            ? "Capture hook ready; no matching capture app is running"
            : "Capture hook DLL not built — run scripts/build-hook.ps1";
  const hookDot = {
    green: "bg-emerald shadow-[0_0_6px_rgb(52_211_153/0.7)]",
    amber: "bg-amber-400 shadow-[0_0_6px_rgb(251_191_36/0.7)]",
    red: "bg-crimson",
    idle: "bg-white/25",
  }[hookTone];
  const run = (f: () => unknown) => () => {
    setMenu(false);
    void f();
  };

  return (
    <div className="flex w-max flex-col">
      <div
        data-tauri-drag-region
        className="hud-surface flex h-11 cursor-move select-none items-center gap-1 rounded-full py-1.5 pl-3.5 pr-1.5"
      >
        <span data-tauri-drag-region className="flex items-center gap-2 pr-1.5" title={answering ? "Answering" : "Listening"}>
          <span className="relative flex size-2">
            <span className={`absolute inline-flex size-full rounded-full ${answering ? "animate-ping bg-cyan/70" : "animate-pulse bg-emerald/50"}`} />
            <span className={`relative inline-flex size-2 rounded-full ${answering ? "bg-cyan" : "bg-emerald"}`} />
          </span>
          <Timer since={status?.session?.started_at} />
        </span>
        <span className="mx-0.5 h-4 w-px bg-white/10" />
        <Btn title="Ask a question (Ctrl+Shift+Enter)" onClick={onAsk}>
          <MessageSquare size={13} /> Ask
        </Btn>
        <Btn accent title="Answer what was just said (Ctrl+Shift+Space)" onClick={() => api.triggerAnswer("manual_audio")}>
          <Sparkles size={13} /> Answer
        </Btn>
        <Btn title={`Auto-answer when they finish a question: ${status?.auto_answer ? "on" : "off"}`} on={!!status?.auto_answer} onClick={() => api.setAutoAnswer(!status?.auto_answer)}>
          <Zap size={13} /> Auto
        </Btn>
        <Btn title="Hide (Ctrl+Shift+H to bring back)" onClick={() => api.setStealth({ panicHide: true })}>
          <EyeOff size={13} />
        </Btn>
        <span className={`size-1.5 rounded-full ${hookDot}`} title={hookTip} aria-label={hookTip} />
        <span
          className={`grid size-7 place-items-center rounded-full ${locked ? "text-emerald" : "animate-pulse bg-crimson/20 text-[#fca5a5]"}`}
          title={locked ? "Hidden from screen capture (verified)" : "Visible to screen capture — open the menu to re-lock"}
        >
          {locked ? <Lock size={12} /> : <LockOpen size={12} />}
        </span>
        <Btn title="More" on={menu} onClick={() => setMenu((m) => !m)}>
          <MoreHorizontal size={14} />
        </Btn>
      </div>

      {menu && (
        <div className="hud-surface mt-1.5 w-60 self-end rounded-[14px] p-1.5">
          <Item icon={<Camera size={13} />} label="Answer from screenshot" kbd="Ctrl ⇧ S" onClick={run(() => api.triggerAnswer("vision_shot"))} />
          <Item icon={<ScanText size={13} />} label={`Read screen (OCR ${status?.ocr ?? "…"})`} kbd="Ctrl ⇧ O" onClick={run(() => api.forceOcr())} />
          <Item icon={<MousePointerClick size={13} />} label="Click-through" kbd="Ctrl ⇧ T" onClick={run(() => api.setStealth({ clickThrough: true }))} />
          {!locked && <Item icon={<Lock size={13} />} label="Re-lock capture exclusion" onClick={run(() => api.setStealth({ panicHide: false }))} />}
          <Item icon={<Keyboard size={13} />} label="Shortcuts" onClick={run(onKeys)} />
          <Item icon={<RotateCcw size={13} />} label="Reset conversation" kbd="Ctrl ⇧ R" onClick={run(() => api.resetSession())} />
          <label className="flex items-center gap-2.5 px-2.5 py-1.5 text-[12px] text-white/80">
            <span className="flex-1">Opacity</span>
            <input
              type="range"
              min={0.3}
              max={1}
              step={0.02}
              value={stealth?.opacity ?? 0.88}
              onChange={(e) => api.setStealth({ opacity: Number(e.target.value) })}
              className="w-24 accent-cyan-400"
              aria-label="HUD opacity"
            />
          </label>
          <div className="my-1 h-px bg-white/[0.07]" />
          <Item icon={<Power size={13} />} label="End session" danger onClick={run(() => api.closeOverlay())} />
        </div>
      )}
    </div>
  );
}
