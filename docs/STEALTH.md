# Stealth hardening

This branch makes the Mode B overlay survive the events that normally break
`SetWindowDisplayAffinity`: DWM restarts, desktop switches, monitor/DPI changes,
lock/unlock, and a WebView2 renderer that Windows has classified as occluded or
non-activating. It also stops a click on the HUD from stealing focus from the
interview call unless the ask box is actually being used.

## Threat model

**Protected against**

- Window/screen capture through DWM-backed APIs: Windows Snipping Tool,
  `getDisplayMedia()` in browsers, Zoom/Teams/Meet screen share, OBS Game
  Capture (Windows Graphics Capture), and the Windows Game Bar.
- Accidental focus theft: clicking the HUD must not blur the meeting window or
  hide its toolbar.
- Capture affinity loss caused by DWM composition changes, display topology
  changes, lock/unlock, and desktop switches.
- Renderer throttling when the HUD is occluded or never activated.
- Fixed-interval CPU fingerprints from the OCR loop.

**Not protected against**

- Legacy `BitBlt` / `PrintWindow` capture (ShareX in BitBlt mode, older OBS
  DXGI capture, some remote-support tools). DWM does not honour display
  affinity for these paths. A hook DLL would be required; that is not in this
  PR and the matrix below records the expected visible result.
- Kernel-mode or hypervisor-level capture, hardware capture cards, a camera
  pointed at the monitor, or a second device.
- Screen readers / accessibility APIs that enumerate all top-level windows.
- A user or administrator inspecting the process, tray icon, or WebView2 data
  folder. The tray name can be overridden with `AEGISDESK_DISPLAY_NAME`, but
  this is not a security boundary.
- Detection of the application by endpoint agents that inspect process names,
  loaded modules, or window styles.

Capture exclusion is privacy hardening for a local HUD, not a promise of
invisibility. Use the overlay only where the meeting/interview rules permit
assistance; this code does not make an impermissible use permissible.

## Capture matrix

Run the protocol in [`bench/capture_matrix/README.md`](../bench/capture_matrix/README.md)
and record the result for each row.

| Capture harness | Backend | Expected |
|---|---|---|
| Snipping Tool (Windows 11) | WGC / DWM | Overlay absent |
| Browser `getDisplayMedia()` (Chrome/Edge) | WGC | Overlay absent |
| Zoom screen share | WGC | Overlay absent |
| Microsoft Teams screen share | WGC | Overlay absent |
| Google Meet screen share | WGC | Overlay absent |
| OBS Game Capture | WGC | Overlay absent |
| OBS Window/Display Capture | legacy DXGI | Overlay **present** (known limitation) |
| ShareX screen capture | BitBlt | Overlay **present** (known limitation) |
| `PrintWindow` harness | GDI | Overlay **present** (known limitation) |
| Windows Game Bar recording | WGC | Overlay absent |

The three "present" rows are the acceptance boundary for this PR. Do not mark
the branch failed for those unless the WGC rows regress.

## What changed

### `stealth.rs`

- Tracks every installed top-level HWND instead of one cached overlay handle.
- Reconciles all tracked windows through `assert_all()`.
- Installs `SetWinEventHook` for `EVENT_SYSTEM_FOREGROUND`,
  `EVENT_SYSTEM_DESKTOPSWITCH`, and `EVENT_OBJECT_DESTROY`.
- Re-asserts from a coalesced worker thread, never from the UI thread or the
  WinEvent callback.
- 700 ms watchdog in `session.rs`; the hook handles the fast path.
- Uses `SWP_FRAMECHANGED` when `WS_EX_TOOLWINDOW` / `WS_EX_NOACTIVATE` changes.
- Returns `MA_NOACTIVATE` from `WM_MOUSEACTIVATE` unless interactive typing mode
  is on; interactive mode is entered only by the ask box.
- `teardown()` releases WinEvent hooks and tracked handles on close.

### `bootstrap.rs`

- Sets per-monitor-v2 DPI awareness before any window exists.
- Adds WebView2 flags that disable background/occluded timer throttling and
  native-occlusion calculation.
- Pins WebView2 to `%LOCALAPPDATA%\AegisDesk\WebView2` (override with
  `AEGISDESK_WEBVIEW2_DATA`).
- Holds `ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED` on a dedicated worker while
  the session is live, then releases it on close.

### Hotkeys and OCR

- `Ctrl+Shift+T`, `Ctrl+Shift+O`, and `Ctrl+Shift+S` fall back to
  `Ctrl+Alt+T/O/S` when a browser or other process already owns the primary
  combination.
- OCR period is jittered across 2.7–3.3 s instead of a fixed 3.000 s pulse.

## Acceptance gates

| Gate | Pass condition |
|---|---|
| Snipping Tool / `getDisplayMedia` / OBS WGC | Overlay absent from the capture |
| OBS legacy DXGI / ShareX BitBlt / `PrintWindow` | Overlay visible; recorded as known limitation |
| 125% scaling → unplug the monitor → lock/unlock | Affinity re-asserts within 200 ms on the WinEvent path and within 700 ms at worst; `dwm_recovery_count` increments |
| Click the overlay with click-through off | The browser/call window keeps foreground focus and its toolbar does not blur |
| Ask box focused, then dismissed | HUD takes focus only while typing; focus returns to the previous app |
| 30 min idle | Display stays awake and affinity never drops |
| Close and relaunch the overlay | No stacked subclass, hooks are re-installed, affinity verified before first show |

## Operator rules

1. Start a live session, confirm the HUD badge shows capture exclusion, then
   join/share. Do not share before the badge is green.
2. `Ctrl+Shift+H` is the panic hide. Re-showing re-verifies affinity before the
   HUD is painted; if verification fails and `safety_autohide` is on, the HUD
   stays hidden.
3. Click-through is on by default. Turn it off only to use the ask box or a HUD
   control; the app restores focus when you leave typing mode.
4. If the badge turns red, stop the share or close the overlay. Do not assume
   the watchdog can recover from every DWM state.
5. On a multi-monitor or docking change, give the HUD a moment and confirm the
   badge. The reconciler usually recovers in under a second.
6. `AEGISDESK_DISPLAY_NAME` changes only the tray tooltip; it is not a
   tamper-proof disguise.
7. Treat the legacy-capture rows as a known gap. Do not represent this build as
   invisible to every recorder.
