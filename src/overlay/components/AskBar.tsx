import { useState } from "react";
import { CornerDownLeft } from "lucide-react";
import { api, errText } from "../../shared/ipc";

/**
 * Typed follow-up box. The HUD is WS_EX_NOACTIVATE so it never steals focus; focusing this box flips it to
 * activatable (setTyping), and Enter/Esc hands focus straight back to the app you were in.
 */
export default function AskBar({ onDone }: { onDone?: () => void }) {
  const [q, setQ] = useState("");
  const [err, setErr] = useState<string | null>(null);

  const send = () => {
    const text = q.trim();
    if (!text) return;
    setQ("");
    setErr(null);
    api.triggerAnswer("typed", text).catch((e) => setErr(errText(e)));
    onDone?.();
    (document.activeElement as HTMLElement | null)?.blur();
  };

  return (
    <div className="border-t border-white/[0.07] px-2.5 py-2">
      <div className="flex h-8 items-center gap-2 rounded-full bg-[linear-gradient(180deg,#24262d,#1d1f25)] pl-3 pr-1 shadow-[inset_0_1px_2px_rgb(0_0_0/0.45),inset_0_-0.5px_0_rgb(255_255_255/0.06)] focus-within:ring-1 focus-within:ring-cyan/40">
        <input
          id="hud-ask"
          value={q}
          onChange={(e) => setQ(e.target.value)}
          onPointerDown={() => void api.setTyping(true).catch(() => {})}
          onFocus={() => void api.setTyping(true).catch(() => {})}
          onBlur={() => void api.setTyping(false).catch(() => {})}
          onKeyDown={(e) => {
            if (e.key === "Enter") {
              e.preventDefault();
              send();
            } else if (e.key === "Escape") {
              e.currentTarget.blur();
            }
          }}
          placeholder="Ask about the call, the screen or anything…  Ctrl ⇧ Enter"
          aria-label="Ask a question"
          spellCheck={false}
          autoComplete="off"
          className="min-w-0 flex-1 bg-transparent text-[12.5px] text-ink outline-none placeholder:text-zinc-500"
        />
        <button
          aria-label="Send question"
          disabled={!q.trim()}
          onMouseDown={(e) => e.preventDefault()}
          onClick={send}
          className="grid size-6 place-items-center rounded-full bg-[linear-gradient(180deg,#3fdcf2,#0e9fbf)] text-[#03161c] transition-[filter,opacity,transform] duration-150 ease-[cubic-bezier(0.32,0.72,0,1)] hover:brightness-110 active:scale-[0.94] disabled:opacity-30"
        >
          <CornerDownLeft size={12} strokeWidth={2.25} />
        </button>
      </div>
      {err && <div className="mt-1 px-3 text-[11px] text-[#fca5a5]">{err}</div>}
    </div>
  );
}
