import { useCallback, useEffect, useRef, useState } from "react";
import { currentMonitor, getCurrentWindow, LogicalPosition } from "@tauri-apps/api/window";
import { api } from "../shared/ipc";
import { byId, pickPreset, readPresetId, writePresetId, type Preset } from "./presets";
import { screenText } from "./useSolve";

/** Leave room for a taskbar without measuring it. */
const EDGE = 8;

/**
 * Dock on the monitor the HUD is currently on, not the primary one. `window.screen`
 * is always the primary, which yanks the HUD back off a second monitor every time
 * a preset applies.
 *
 * Uses the monitor's workArea (excludes taskbars/docks) rather than its full size,
 * so a bottom dock sits above the taskbar instead of under it.
 */
async function dock(preset: Preset): Promise<void> {
  const win = getCurrentWindow();
  for (const delay of [80, 320]) {
    await new Promise((r) => setTimeout(r, delay));
    try {
      const scale = await win.scaleFactor();
      const size = await win.outerSize();
      const w = size.width / scale;
      const h = size.height / scale;

      const mon = await currentMonitor();
      const area = mon
        ? {
            x: mon.workArea.position.x / mon.scaleFactor,
            y: mon.workArea.position.y / mon.scaleFactor,
            w: mon.workArea.size.width / mon.scaleFactor,
            h: mon.workArea.size.height / mon.scaleFactor,
          }
        : {
            x: 0,
            y: 0,
            w: window.screen.availWidth,
            h: window.screen.availHeight,
          };

      const x =
        preset.dock === "bottom-right"
          ? area.x + Math.max(0, area.w - w - 24)
          : area.x + Math.round((area.w - w) / 2);
      const y =
        preset.dock === "top-center"
          ? area.y + 12
          : area.y + Math.max(0, area.h - h - EDGE);
      await win.setPosition(new LogicalPosition(Math.round(x), Math.round(y)));
    } catch {
      return;
    }
  }
}

/**
 * Apply a preset: width, opacity, dock position, notices.  Answer style and solve are returned so
 * the caller owns those toggles.  `locked` stops auto-detection from fighting a manual choice.
 */
export function usePreset(onApply: (p: Preset) => void) {
  const [preset, setPreset] = useState<Preset>(() => byId(readPresetId()));
  const [locked, setLocked] = useState(() => readPresetId() !== "default");
  const lastId = useRef(preset.id);
  const onApplyRef = useRef(onApply);
  onApplyRef.current = onApply;

  const apply = useCallback(async (p: Preset) => {
    lastId.current = p.id;
    setPreset(p);
    onApplyRef.current(p);
    try {
      await api.setStealth({ opacity: p.opacity });
    } catch {
      /* stealth command unavailable */
    }
    void dock(p);
  }, []);

  /** Manual pick from the menu; also pins the choice. */
  const choose = useCallback(
    (id: string) => {
      writePresetId(id);
      setLocked(id !== "default");
      void apply(byId(id));
    },
    [apply],
  );

  /** Feed the foreground title / screen text; switches only when the platform changes. */
  const observe = useCallback(
    (payload: unknown) => {
      if (locked) return;
      // The window title (browser tab) names the platform; OCR text may not mention it at all.
      // Score the channels separately (title 3 / url 2 / ocr 1, needs >= 2) so a stray
      // platform name in OCR alone cannot flip the posture: it only ever scores 1.
      const o = payload && typeof payload === "object" ? (payload as Record<string, unknown>) : {};
      const title = typeof o.window_title === "string" ? o.window_title.slice(0, 200) : "";
      const url = typeof o.url === "string" ? o.url.slice(0, 400) : "";
      const ocr = screenText(payload).slice(0, 400);
      if (!title && !url && !ocr) return;
      const next = pickPreset(title, url, ocr);
      if (next.id === lastId.current) return;
      void apply(next);
    },
    [apply, locked],
  );

  // First application on mount so the dock position is right before anything is shown.
  useEffect(() => {
    void apply(preset);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  return { preset, choose, observe, locked };
}
