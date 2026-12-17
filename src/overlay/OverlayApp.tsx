import { useCallback, useEffect, useRef, useState } from "react";
import { getCurrentWindow, LogicalSize } from "@tauri-apps/api/window";
import { AlertTriangle } from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { api, useEvent } from "../shared/ipc";
import { readSolve, setPeek, SOLVE_VISION_PROMPT, stylePrompt, triggerAnswer, writeSolve } from "../shared/live-actions";
import { useLive } from "../shared/stores/live";
import AnswerStreamCard, { KEYS } from "./components/AnswerStreamCard";
import AskBar from "./components/AskBar";
import ControlPill from "./components/ControlPill";
import LiveTranscriptStrip from "./components/LiveTranscriptStrip";
import { readStyle, writeStyle, type AnswerStyle, type Preset } from "./presets";
import { usePreset } from "./usePreset";
import { useSolve } from "./useSolve";

export const HUD_WIDTH = 560;

function Notices() {
  const { status, hook } = useLive(useShallow((s) => ({ status: s.status, hook: s.hook })));
  const local = Object.values(status?.stt_backend ?? {}).includes("whisper_sidecar");
  const elevated = !!hook?.app_elevated;
  const notes = [
    local && "Captions are running on local Whisper (slow on this PC). Add a Deepgram key in Settings → Keys for instant live captions.",
    status?.stt_error && `Speech: ${status.stt_error}`,
    status?.ocr === "unavailable" && "Screen reading needs a Windows OCR language pack.",
    hook && !hook.dll_present && "Capture hook DLL missing: GDI/DXGI capture will see the HUD.",
    hook && !elevated && hook.needs_elevation && "Capture hook skipped an elevated app — relaunch AegisDesk as administrator.",
    ...(status?.hotkey_errors ?? []).map((e) => `Hotkey unavailable: ${e}`),
  ].filter(Boolean) as string[];
  if (!notes.length) return null;
  return (
    <div className="flex flex-col gap-1 border-t border-white/[0.07] px-3.5 py-2 text-[11px] leading-snug text-warn/90">
      {notes.map((n) => (
        <div key={n} className="flex gap-1.5">
          <AlertTriangle size={11} className="mt-[2px] shrink-0" />
          <span>{n}</span>
        </div>
      ))}
    </div>
  );
}

export default function OverlayApp() {
  const { opacity, hasTalk, hasAnswer, projectName, micMuted } = useLive(
    useShallow((s) => ({
      opacity: s.stealth?.opacity ?? 0.88,
      hasTalk: s.lines.length > 0 || !!s.partial.interviewer || !!s.partial.candidate,
      hasAnswer: !!s.answer || s.past.length > 0,
      projectName: s.status?.project_name ?? null,
      micMuted: s.status?.mic_muted ?? false,
    })),
  );
  const { setStealth, setStatus, setHook, onTranscript, setScreen, startAnswer, setSpan } = useLive.getState();
  const [ask, setAsk] = useState(false);
  const [talk, setTalk] = useState(false);
  const [keys, setKeys] = useState(false);
  const [solve, setSolve] = useState(readSolve);
  const [notices, setNotices] = useState(true);
  const [style, setStyle] = useState<AnswerStyle>(readStyle);
  const [width, setWidth] = useState(HUD_WIDTH);
  const box = useRef<HTMLDivElement>(null);

  // Preset owns width, opacity, dock and notices; style/solve stay local so the operator can override.
  const onPresetApply = useCallback((p: Preset) => {
    setWidth(p.width);
    setNotices(p.notices);
    setStyle(p.style);
    setSolve(p.solve);
    writeSolve(p.solve);
    writeStyle(p.style);
  }, []);
  const { preset, choose, observe, locked } = usePreset(onPresetApply);

  // Show the HUD only for the duration of an answer when the preset says so.
  // setPeek(true) arms the backend idle timer (8s), which hides it again — see win32/peek.rs.
  const peekIfNeeded = useCallback(() => {
    if (preset.peekOnly) void setPeek(true);
  }, [preset.peekOnly]);

  const fire = useCallback(
    (text: string) => {
      peekIfNeeded();
      // Coding presets solve from the screenshot (vision), not a truncated OCR
      // slice: the old 1500-char OCR cut dropped constraints/examples below
      // the fold, which produced confidently wrong solutions.
      if (preset.style === "code") {
        void triggerAnswer("solve_vision", SOLVE_VISION_PROMPT);
      } else {
        void triggerAnswer("ocr_only", stylePrompt(style, text.slice(0, preset.maxChars)));
      }
    },
    [peekIfNeeded, style, preset.maxChars, preset.style],
  );
  const { observe: observeSolve } = useSolve({ enabled: solve, onFire: fire });

  const toggleSolve = useCallback(() => {
    setSolve((v) => {
      const next = !v;
      writeSolve(next);
      return next;
    });
  }, []);

  const cycleStyle = useCallback(() => {
    setStyle((s) => {
      const order: AnswerStyle[] = ["spoken", "code", "typed", "prose"];
      const next = order[(order.indexOf(s) + 1) % order.length];
      writeStyle(next);
      return next;
    });
  }, []);

  useEffect(() => {
    api.overlayStatus().then((s) => {
      setStealth(s.stealth);
      setStatus(s.live);
      setHook(s.hook);
    }).catch(() => {});
  }, [setStealth, setStatus, setHook]);

  // The injector sweeps every ~3 s on a worker thread; polling here keeps the pill honest without
  // adding an event per sweep.
  useEffect(() => {
    const t = setInterval(() => {
      api.overlayStatus().then((s) => setHook(s.hook)).catch(() => {});
    }, 5000);
    return () => clearInterval(t);
  }, [setHook]);

  // The window is exactly as tall as its content: transparent window area would still block clicks to apps below.
  useEffect(() => {
    const el = box.current;
    if (!el) return;
    const win = getCurrentWindow();
    let last = 0;
    const ro = new ResizeObserver(() => {
      const h = Math.ceil(el.getBoundingClientRect().height);
      if (Math.abs(h - last) > 1) {
        last = h;
        void win.setSize(new LogicalSize(width, Math.max(h, 52)));
      }
    });
    ro.observe(el);
    return () => ro.disconnect();
  }, [width]);

  const openAsk = () => {
    setAsk(true);
    api.setTyping(true).then(() => requestAnimationFrame(() => document.getElementById("hud-ask")?.focus()), () => {});
  };

  useEvent("stealth:status", setStealth);
  useEvent("hook:status", setHook);
  useEvent("session:status", (s) => {
    setStatus(s);
    if (!s.session) void setPeek(false);
  });
  useEvent("stt:transcript", onTranscript);
  useEvent("screen:context", (ctx) => {
    setScreen(ctx);
    observe(ctx);
    observeSolve(ctx);
  });
  useEvent("answer:start", (a) => {
    peekIfNeeded();
    startAnswer(a, a.handle_id);
  });
  useEvent("telemetry:span", setSpan);
  useEvent("hud:command", (cmd) => {
    switch (cmd) {
      case "focus_ask":
        openAsk();
        break;
      case "toggle_solve":
        toggleSolve();
        break;
      case "toggle_notices":
        setNotices((n) => !n);
        break;
      case "scroll_up":
      case "scroll_down":
        document.getElementById("hud-answer")?.scrollBy({ top: cmd === "scroll_up" ? -140 : 140, behavior: "smooth" });
        break;
      case "prev":
      case "next":
        useLive.getState().step(cmd === "prev" ? -1 : 1);
        break;
      case "reset":
        useLive.getState().reset();
        setAsk(false);
        break;
    }
  });

  const panel = hasTalk || hasAnswer || ask || keys;
  return (
    <div ref={box} className="flex w-full flex-col items-center gap-2 p-1.5 text-ink" style={{ ["--hud-opacity" as string]: String(opacity) }}>
      <ControlPill
        onAsk={openAsk}
        onKeys={() => setKeys((k) => !k)}
        solve={solve}
        onSolve={toggleSolve}
        notices={notices}
        onNotices={() => setNotices((n) => !n)}
        presetLabel={`${preset.label}${locked ? " (pinned)" : ""}`}
        projectName={projectName}
        micMuted={micMuted}
        onMuteToggle={() => void api.setMuted(!micMuted).catch(() => {})}
        onPreset={choose}
        style={style}
        onStyle={cycleStyle}
      />
      {panel && (
        <div className="hud-surface w-full overflow-hidden rounded-[18px]" style={{ contain: "content" }}>
          {(hasTalk || !hasAnswer) && <LiveTranscriptStrip open={talk} onToggle={() => setTalk((t) => !t)} />}
          {keys && (
            <div className="grid grid-cols-2 gap-x-4 gap-y-1.5 border-b border-white/[0.07] px-3.5 py-3 text-[11.5px]">
              {KEYS.map(([k, v]) => (
                <div key={k} className="flex items-center justify-between gap-2">
                  <span className="text-zinc-50/50">{v}</span>
                  <kbd className="rounded-[5px] border border-white/10 bg-white/[0.04] px-1.5 py-0.5 font-sans text-zinc-50/75">{k}</kbd>
                </div>
              ))}
            </div>
          )}
          <AnswerStreamCard cap={preset.maxChars} holdPeek={preset.peekOnly} />
          <AskBar onDone={() => !hasAnswer && setAsk(false)} />
          {notices && <Notices />}
        </div>
      )}
    </div>
  );
}
