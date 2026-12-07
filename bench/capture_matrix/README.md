# Capture matrix — pass/fail protocol

This protocol verifies the Mode B overlay against the capture backends that
matter on Windows 10 2004+ / Windows 11. Record each result in the table below
and attach it to the stealth PR.

## Prerequisites

- A build from the `stealth/hardening` branch.
- Two monitors if possible (one for the overlay, one for the capture harness).
- Display scaling set to 125% on at least one monitor.
- OBS installed with both **Game Capture (Windows Graphics Capture)** and
  **Display Capture (DXGI)** available.
- ShareX installed, set to **Screen capture** (BitBlt), and `PrintWindow`
  enabled in its capture settings.
- A browser with `getDisplayMedia()` (Chrome or Edge).
- Windows Snipping Tool and Game Bar available.

## Test procedure

For every row:

1. Launch the overlay in standalone mode and confirm the stealth badge is green.
2. Put a distinctive visual on the overlay (the answer card is enough).
3. Start the capture harness on the other monitor.
4. Capture for at least 10 seconds.
5. Review the recording/frame. Mark **PASS** if the overlay is absent, **FAIL**
   if any part of the HUD is visible.
6. Stop the capture and close the overlay.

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
| 8 | OBS Display Capture | DXGI | Present | | known limitation |
| 9 | ShareX screen capture | BitBlt | Present | | known limitation |
| 10 | ShareX `PrintWindow` | GDI | Present | | known limitation |
| 11 | Game Bar recording | WGC | Absent | | |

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

## Recording the result

Copy this block into the PR or the test log:

```text
Build:
Windows version:
GPU / driver:
Displays and scaling:
WGC rows: PASS/FAIL
Legacy rows: PASS/FAIL (expected FAIL/Present)
Recovery rows: PASS/FAIL
Notes:
```
