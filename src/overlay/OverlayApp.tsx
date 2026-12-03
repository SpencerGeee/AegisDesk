import { useEffect } from "react";
import { api, useEvent } from "../shared/ipc";
import { useLive } from "../shared/stores/live";
import AnswerStreamCard from "./components/AnswerStreamCard";
import LiveTranscriptStrip from "./components/LiveTranscriptStrip";
import ScreenContextPill from "./components/ScreenContextPill";
import StealthHeaderBar from "./components/StealthHeaderBar";

export default function OverlayApp() {
  const { stealth, setStealth, setStatus, onTranscript, setScreen, startAnswer, setSpan } = useLive();

  useEffect(() => {
    api.overlayStatus().then((s) => {
      setStealth(s.stealth);
      setStatus(s.live);
    });
  }, [setStealth, setStatus]);
  useEvent("stealth:status", setStealth);
  useEvent("session:status", setStatus);
  useEvent("stt:transcript", onTranscript);
  useEvent("screen:context", setScreen);
  useEvent("answer:start", (a) => startAnswer(a, a.handle_id));
  useEvent("telemetry:span", setSpan);

  return (
    <div
      className="flex h-full flex-col overflow-hidden rounded-[18px] border border-white/[0.1] text-ink shadow-[inset_0_1px_0_rgb(255_255_255/0.06)]"
      style={{
        ["--hud-opacity" as string]: String(stealth?.opacity ?? 0.88),
        background: "rgba(8, 8, 11, var(--hud-opacity))",
        backdropFilter: "blur(14px)",
      }}
    >
      <StealthHeaderBar />
      <LiveTranscriptStrip />
      <div className="flex min-h-0 flex-1 flex-col border-t border-white/10">
        <AnswerStreamCard />
      </div>
      <ScreenContextPill />
    </div>
  );
}
