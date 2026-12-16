import { useEffect, useState, type ReactNode } from "react";
import {
  BellOff,
  Camera,
  Eye,
  EyeOff,
  Keyboard,
  Lock,
  LockOpen,
  Mic,
  MicOff,
  MessageSquare,
  MoreHorizontal,
  MousePointerClick,
  Power,
  RotateCcw,
  ScanText,
  Sparkles,
  Wand2,
  Zap,
} from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { api } from "../../shared/ipc";
import { PRESETS, type AnswerStyle } from "../presets";
import { setPeek } from "../../shared/live-actions";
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
          ? "bg-accent font-semibold text-on-accent hover:bg-accent-hover"
          : on
            ? "bg-white/[0.1] text-accent"
            : "text-zinc-50/70 hover:bg-white/[0.08] hover:text-zinc-50"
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
  return (
    <span className="tnum font-mono text-[11.5px] text-zinc-50/60">
      {`${Math.floor(s / 60)}`.padStart(2, "0")}:{`${s % 60}`.padStart(2, "0")}
    </span>
  );
}

function Item({ icon, label, kbd, onClick, danger }: { icon: ReactNode; label: string; kbd?: string; onClick: () => void; danger?: boolean }) {
  return (
    <button
      onClick={onClick}
      className={`flex w-full items-center gap-2.5 rounded-[8px] px-2.5 py-1.5 text-left text-[12px] ${ease} ${
        danger ? "text-err-soft hover:bg-err/15" : "text-zinc-50/80 hover:bg-white/[0.07]"
      }`}
    >
      <span className="text-zinc-50/50">{icon}</span>
      <span className="flex-1">{label}</span>
      {kbd && <kbd className="font-sans text-[10.5px] text-zinc-50/35">{kbd}</kbd>}
    </button>
  );
}

export default function ControlPill({
  onAsk,
  onKeys,
  solve,
  onSolve,
  micMuted,
  onMuteToggle,
  notices,
  onNotices,
  presetLabel,
  projectName,
  onPreset,
  style,
  onStyle,
}: {
  onAsk: () => void;
  onKeys: () => void;
  solve: boolean;
  onSolve: () => void;
  notices: boolean;
  onNotices: () => void;
  presetLabel: string;
  projectName?: string | null;
  micMuted?: boolean;
  onMuteToggle?: () => void;
  onPreset: (id: string) => void;
  style: AnswerStyle;
  onStyle: () => void;
}) {
  const { stealth, status, hook } = useLive(useShallow((s) => ({ stealth: s.stealth, status: s.status, hook: s.hook })));
  const [menu, setMenu] = useState(false);
  const [peeking, setPeeking] = useState(false);
  const locked = !!stealth?.excluded_from_capture;
  const answering = !!status?.answering;
  const elevated = !!hook?.app_elevated;
  // Spec: injected non-empty = green, elevation skips = warn, any detour/installation fault = red.
  const hookTone = !hook
    ? "idle"
    : hook.faults > 0
      ? "red"
      : hook.needs_elevation
        ? "warn"
        : hook.injected.length > 0
          ? "green"
          : hook.dll_present
            ? "idle"
            : "warn";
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
  const hookDot = { green: "bg-ok", warn: "bg-warn", red: "bg-err", idle: "bg-white/25" }[hookTone];
  const run = (f: () => unknown) => () => {
    setMenu(false);
    void f();
  };

  const peek = async () => {
    const next = !peeking;
    setPeeking(next);
    try {
      await setPeek(next);
    } catch {
      setPeeking(false);
    }
  };

  return (
    <div className="flex w-max flex-col">
      <div
        data-tauri-drag-region
        className="hud-surface flex h-11 cursor-move select-none items-center gap-1 rounded-full py-1.5 pl-3.5 pr-1.5"
      >
        <span data-tauri-drag-region className="flex items-center gap-2 pr-1.5" title={answering ? "Answering" : "Listening"}>
          <span className="relative flex size-2">
            <span className={`absolute inline-flex size-full rounded-full ${answering ? "animate-ping bg-accent/70" : "animate-pulse bg-ok/50"}`} />
            <span className={`relative inline-flex size-2 rounded-full ${answering ? "bg-accent" : "bg-ok"}`} />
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
        <Btn
          title={`Auto-answer when they finish a question: ${status?.auto_answer ? "on" : "off"}`}
          on={!!status?.auto_answer}
          onClick={() => api.setAutoAnswer(!status?.auto_answer)}
        >
          <Zap size={13} /> Auto
        </Btn>
        <Btn title={`Auto-solve from screen text (silent tests): ${solve ? "on" : "off"} (Ctrl+Shift+A)`} on={solve} onClick={onSolve}>
          <Wand2 size={13} /> Solve
        </Btn>
        <Btn
          title={micMuted ? "You are muted — click or Ctrl+Shift+M to unmute" : "Mute your mic (Ctrl+Shift+M)"}
          on={!!micMuted}
          onClick={() => onMuteToggle?.()}
        >
          {micMuted ? <MicOff size={13} /> : <Mic size={13} />} {micMuted ? "Muted" : "Mic"}
        </Btn>
        <Btn title="Peek: show only while held (Alt+`)" on={peeking} onClick={peek}>
          {peeking ? <Eye size={13} /> : <EyeOff size={13} />}
        </Btn>
        <span className={`size-1.5 rounded-full ${hookDot}`} title={hookTip} aria-label={hookTip} />
        <span
          className={`grid size-7 place-items-center rounded-full ${locked ? "text-ok" : "animate-pulse bg-err/20 text-err-soft"}`}
          title={locked ? "Hidden from screen capture (verified)" : "Visible to screen capture — open the menu to re-lock"}
        >
          {locked ? <Lock size={12} /> : <LockOpen size={12} />}
        </span>
        {projectName && (
          <span
            className="max-w-[130px] truncate rounded-full border border-ai-violet/30 bg-ai-violet/10 px-2 py-0.5 text-[11px] font-medium text-zinc-50/85"
            title={`Bound project: ${projectName} — answers use this repo's context`}
          >
            {projectName}
          </span>
        )}
        <Btn title="More" on={menu} onClick={() => setMenu((m) => !m)}>
          <MoreHorizontal size={14} />
        </Btn>
      </div>

      {menu && (
        <div className="hud-surface mt-1.5 w-60 self-end rounded-[14px] p-1.5">
          <Item icon={<Camera size={13} />} label="Answer from screenshot" kbd="Ctrl ⇧ S" onClick={run(() => api.triggerAnswer("vision_shot"))} />
          <Item icon={<ScanText size={13} />} label={`Read screen (OCR ${status?.ocr ?? "…"})`} kbd="Ctrl ⇧ O" onClick={run(() => api.forceOcr())} />
          <Item icon={<MousePointerClick size={13} />} label="Click-through" kbd="Ctrl ⇧ T" onClick={run(() => api.setStealth({ clickThrough: true }))} />
          <Item icon={<BellOff size={13} />} label={`Notices: ${notices ? "shown" : "hidden"}`} kbd="Ctrl ⇧ N" onClick={run(onNotices)} />
          {!locked && <Item icon={<Lock size={13} />} label="Re-lock capture exclusion" onClick={run(() => api.setStealth({ panicHide: false }))} />}
          <Item icon={<Keyboard size={13} />} label="Shortcuts" onClick={run(onKeys)} />
          <Item icon={<RotateCcw size={13} />} label="Reset conversation" kbd="Ctrl ⇧ R" onClick={run(() => api.resetSession())} />
          <div className="px-2.5 pb-1 pt-1.5 text-[10.5px] uppercase tracking-wide text-zinc-50/40">Platform</div>
          <div className="scroll-thin flex max-h-[168px] flex-wrap gap-1 overflow-y-auto px-2 pb-1.5">
            {PRESETS.map((p) => (
              <button
                key={p.id}
                onClick={run(() => onPreset(p.id))}
                className={`rounded-full border px-2 py-0.5 text-[10.5px] ${
                  presetLabel.startsWith(p.label) ? "border-accent/40 bg-accent/15 text-accent" : "border-white/10 text-zinc-50/60 hover:bg-white/[0.07]"
                }`}
              >
                {p.label}
              </button>
            ))}
          </div>
          <Item icon={<Wand2 size={13} />} label={`Answer style: ${style}`} onClick={run(onStyle)} />
          <label className="flex items-center gap-2.5 px-2.5 py-1.5 text-[12px] text-zinc-50/80">
            <span className="flex-1">Opacity</span>
            <input
              type="range"
              min={0.3}
              max={1}
              step={0.02}
              value={stealth?.opacity ?? 0.88}
              onChange={(e) => api.setStealth({ opacity: Number(e.target.value) })}
              className="w-24 accent-accent"
              aria-label="HUD opacity"
            />
          </label>
          {elevated ? (
            <div className="px-2.5 py-1 text-[10.5px] text-ok/80">Running elevated — elevated clients can be armed.</div>
          ) : (
            <div className="px-2.5 py-1 text-[10.5px] text-warn/80">Not elevated — elevated clients will be skipped.</div>
          )}
          <div className="my-1 h-px bg-white/[0.07]" />
          <Item icon={<Power size={13} />} label="End session" danger onClick={run(() => api.closeOverlay())} />
        </div>
      )}
    </div>
  );
}
