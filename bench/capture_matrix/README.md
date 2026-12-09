# Capture matrix — pass/fail protocol

This protocol verifies the Mode B overlay against the capture backends that
matter on Windows 10 2004+ / Windows 11. Record each result in the table below
and attach it to the stealth PR.

## Prerequisites

- A build from the branch under test.
- The capture hook staged:
  `powershell -ExecutionPolicy Bypass -File scripts/build-hook.ps1`
  (design and limits: [`docs/HOOK.md`](../../docs/HOOK.md)).
- Two monitors if possible (one for the overlay, one for the capture harness).
- Display scaling set to 125% on at least one monitor.
- OBS installed with both **Game Capture (Windows Graphics Capture)** and
  **Display Capture (DXGI)** available.
- ShareX installed, set to **Screen capture** (BitBlt), and `PrintWindow`
  enabled in its capture settings.
- A browser with `getDisplayMedia()` (Chrome or Edge).
- Windows Snipping Tool and Game Bar available.

## Hook verification (run before the matrix)

1. Build and stage the hook:
   `powershell -ExecutionPolicy Bypass -File scripts/build-hook.ps1`.
2. Confirm `aegisdesk_hook.dll` exists in `src-tauri/binaries/` (or beside `aegisdesk.exe`).
3. Launch the overlay and open a browser. `overlay_get_status` must report `hook.dll_present`
   true, `hook.injected` non-empty, and `hook.faults` at `0` (green hook dot on the pill).
4. If `hook.needs_elevation` is true, relaunch AegisDesk elevated and repeat.
5. Only then run rows 1–11.

## Test procedure

For every row:

1. Launch the overlay in standalone mode and confirm the stealth badge is green.
2. Confirm the hook dot is green (legacy rows) or idle/green (WGC rows); hover it
   to see the armed process count.
3. Put a distinctive visual on the overlay (the answer card is enough).
4. Start the capture harness on the other monitor.
5. Capture for at least 10 seconds. Move the HUD halfway across the monitor
   boundary during the capture.
6. Review the recording/frame. For WGC rows mark **PASS** if the overlay is
   absent. For legacy rows mark **PASS** only if the HUD is present, at the
   on-screen position, clipped rather than wrapped, and without tearing; mark
   **FAIL** if it is missing, offset, or duplicated.
7. Stop the capture and close the overlay.

### Matrix

| # | Harness | Backend | Expected | Result | Notes |
|---|---|---|---|---|---|
| 1 | Snipping Tool | WGC/DWM | Absent | | |
| 2 | Chrome `getDisplayMedia()` | WGC | Absent | | |
| 3 | Edge `getDisplayMedia()` | WGC | Absent | | |
| 4 | Zoom screen share | WGC | Absent | | |
| 5 | Teams screen share | WGC | Absent | | |
| 6 | Google Meet screen share | WGC | Absent | | |
| 7 | OBS Game Capture | WGC | Absent | | |
| 8 | OBS Display Capture | DXGI | Present, composited | | requires hook |
| 9 | ShareX screen capture | BitBlt | Present, composited | | requires hook |
| 10 | ShareX `PrintWindow` | GDI | Present, composited | | requires hook |
| 11 | Game Bar recording | WGC | Absent | | |
| 12 | `chrome://conflicts` with hook armed | none | No `rh_capture.dll` listed | | |
| 13 | `stealth-audit.ps1 -Check Modules` | none | No injected module | | |
| 14 | `stealth-audit.ps1 -Check Process` | none | No product-named process | | |
| 15 | `stealth-audit.ps1 -Check Objects` | none | No namespaced object | | |
| 16 | `stealth-audit.ps1 -Check Tcp` | none | Loopback peers only | | |
| 17 | LockDown Browser launched with app running | none | No close-apps prompt | | |
| 18 | `stealth-audit.ps1 -Check Hidden` | driver | App absent from `Get-Process` and WMI | | |
| 19 | `stealth-audit.ps1 -Check Driver` | driver | Service running, module hidden | | |

Rows 8–10 pass only with the hook staged and the pill green. Their pass criterion
is fidelity to the screen, not absence. A black rectangle where the HUD should
be is a failure. If the DLL is absent, record the row as `SKIP (no hook)` rather
than FAIL, and note the pill colour. On a perfectly static desktop a DXGI
recorder may keep showing its last acquired frame; nudge the mouse over the
captured window once before judging a missing HUD.

## Recovery tests

Run these with the HUD visible and a capture harness or a second monitor
showing the desktop.

| # | Action | Pass condition |
|---|---|---|
| R1 | Switch virtual desktop away and back | Badge stays green; `dwm_recovery_count` increments at most once per event |
| R2 | Change scaling 100% → 125% while live | HUD remains excluded and does not clip |
| R3 | Unplug the secondary monitor | Affinity re-asserts within 700 ms; HUD stays on a valid monitor |
| R4 | `Win+L`, wait, unlock | Affinity re-asserts; HUD is not visible in a capture taken immediately after unlock |
| R5 | Click the HUD with click-through off | Focus stays in the browser/call; the call toolbar does not blur |
| R6 | Focus the ask box, type, press Escape | HUD takes focus only while typing; previous window regains focus |
| R7 | Leave the session idle for 30 minutes | Display stays awake; affinity never drops |
| R8 | Close and relaunch the overlay | No duplicate hooks/subclass; affinity verified before first show |
| R9 | Close the session while a recorder is running | Hook goes idle; the next capture shows neither HUD nor a stale ghost |
| R10 | Start the overlay while Chrome/OBS is already running | Hook pill reaches green within ~5 s; first legacy capture includes the HUD |
| R11 | Relaunch AegisDesk, reuse an already-injected browser | Per-pid claim mutex prevents a second detour layer; pill green; no duplicated HUD |

## Recording the result

Copy this block into the PR or the test log:

```text
Build:
Windows version:
GPU / driver:
Displays and scaling:
Hook: present / absent, pill green / amber / red, injected pids
WGC rows: PASS/FAIL
Legacy rows: PASS/FAIL/SKIP (HUD present, correctly clipped)
Recovery rows: PASS/FAIL
Notes:
```
