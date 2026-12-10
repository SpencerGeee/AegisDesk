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

- Kernel-mode or hypervisor-level capture, hardware capture cards, a camera
  pointed at the monitor, or a second device.
- Screen readers / accessibility APIs that enumerate all top-level windows.
- A user or administrator inspecting the process, tray icon, or WebView2 data
  folder. The tray name can be overridden with `AEGISDESK_DISPLAY_NAME`, but
  this is not a security boundary.
- Detection of the application by endpoint agents that inspect process names,
  loaded modules, or window styles.

Legacy `BitBlt` / `StretchBlt` / `PrintWindow` and DXGI Desktop Duplication do
not reliably honour display affinity. The user-mode capture hook
([`docs/HOOK.md`](HOOK.md)) makes those captures show the HUD where the screen
shows it instead of a black hole, and the matrix below records that as the
expected result. It is not a driver and does not extend the boundary above.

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
| OBS Window/Display Capture | legacy DXGI | Overlay **present**, composited by the hook |
| ShareX screen capture | BitBlt | Overlay **present**, composited by the hook |
| `PrintWindow` harness | GDI | Overlay **present**, composited by the hook |
| Windows Game Bar recording | WGC | Overlay absent |

The three "present" rows require `aegisdesk_hook.dll` to be staged (see
[`docs/HOOK.md`](HOOK.md)). Without it they fall back to the previous
driver-dependent behaviour, and the HUD pill is amber. The WGC rows must stay
absent whether or not the hook is loaded; if one regresses, treat it as a stealth
failure, not a hook failure.

## What changed

### `stealth.rs`

- Tracks every installed top-level HWND instead of one cached overlay handle.
- Reconciles all tracked windows through `assert_all()`.
- Installs `SetWinEventHook` for `EVENT_SYSTEM_FOREGROUND`,
  `EVENT_SYSTEM_DESKTOPSWITCH`, and `EVENT_OBJECT_DESTROY`.
- Re-asserts from a coalesced worker thread, never from the UI thread or the
  WinEvent callback.
- 700 ms watchdog in `session.rs`; the hook handles the fast path.
- Subclasses the top-level `WndProc` and re-requests a reconcile on
  `WM_DWMCOMPOSITIONCHANGED`, `WM_DISPLAYCHANGE` and `WM_DPICHANGED`.
- A foreground change also re-asserts `HWND_TOPMOST` (1200 ms debounce), so a
  fullscreen test client or kiosk cannot bury the HUD. `bring_to_front()`
  bypasses the debounce for peek.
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

- `Ctrl+Shift+T`, `Ctrl+Shift+O`, `Ctrl+Shift+S`, `Ctrl+Shift+C`,
  `Ctrl+Shift+A`, `Ctrl+Shift+N` and `Alt+\`` fall back to `Ctrl+Alt+…` when a
  browser or other process already owns the primary combination.
- HUD-side keys (`Ctrl+Shift+C` copy, `Ctrl+Shift+A` auto-solve,
  `Ctrl+Shift+N` notices, `Alt+Shift+arrows` scroll/history) are emitted as
  `hud:command` events; they never go through the session dispatcher.
- OCR period is jittered across 2.7–3.3 s instead of a fixed 3.000 s pulse.

### Hold-to-peek (`peek.rs`)

- `Alt+\`` shows the HUD on key down and hides it on key up. Peek asserts
  capture exclusion, forces `HWND_TOPMOST`, shows with `SW_SHOWNOACTIVATE`,
  re-arms the capture page, and hides after an 8 s idle timeout if the release
  event is missed.
- Peek is a momentary surface, not a panic-hide toggle: it never cancels the
  in-flight answer and never leaves the HUD up.
- Copies from the HUD go through `clipboard.rs` (`CF_UNICODETEXT`), because
  `navigator.clipboard` rejects writes while the overlay is unfocused.

### Capture hook (`capture.rs`, `hud_capture.rs`, `inject.rs`, `capture-hook/`)

- `hud_capture.rs` renders the HUD with WebView2 `CapturePreview` (unaffected by
  display affinity), decodes the PNG and publishes straight-BGRA pixels into a
  double-buffered seqlock page (`Local\AegisDesk.Capture.v2`). The overlay keeps
  `WDA_EXCLUDEFROMCAPTURE` for its whole lifetime; affinity is never cleared.
- `capture.rs` publishes the overlay's physical client rect and the enable flag;
  the page exists before the first show and survives teardown, so DLLs already
  loaded in other processes never read a dead mapping.
- `inject.rs` sweeps every 2.4–3.6 s, injects `rh_capture.dll` into visible
  meeting/recorder clients by image name, and reports pids, elevation skips and faults.
  Browsers (Edge/Chrome/Firefox/…) and WebView2 hosts are hard-blocklisted: they are
  multi-process, capture happens in their GPU child processes, and detours in the browser
  process hang/crash the browser and persist in its background process after the window
  closes (the "only a reboot fixes Edge" failure). The blocklist wins over custom target
  lists and `RH_HOOK_ALL`. In the DLL, the hide detours now follow the session `enabled`
  flag instead of being live for the target process's whole lifetime.
- The DLL detours `BitBlt`, `StretchBlt`, `PrintWindow`, `DuplicateOutput` and
  `AcquireNextFrame`, then composites the published HUD into the captured frame
  (clipped and scaled), never onto a screen DC.
- Hooks stay installed and idle after close (`enabled = 0`); the HUD pill is
  green/amber/red from `hook` in `overlay_get_status`.
- Full design, build steps and limits: [`docs/HOOK.md`](HOOK.md).

## Kernel + C-hook layer (`driver/rhmon/`, `capture-hook/`, `src/stealth/`)

The redesign spec adds a second tier on top of the user-mode hook above. It is
**compile-verified but not runtime-verified**: the driver is unsigned, this
host has no WDK installed by default, and no checklist item that needs a
signed/test-signed boot was run here. Do not treat any of it as proven until
the checklist below passes on an HVCI-off and an HVCI-on machine.

- **`driver/rhmon/` (v2)** — replaces the old inline-hook driver (`Hooks.c`/
  `Obcb.c`/`Ldisasm.c`, deleted). DKOM unlink of the ActiveProcessLinks entry
  (`Hide.c`, calibrated offset), an NTFS directory filter for hidden names
  (`FsFilter.c`), an NSI filter for hidden pids (`Nsi.c`), a registry
  pre-enumerate callback that skips the `RhMon` service key (`Reg.c`), and a
  control device (`Driver.c`) exposing
  `IOCTL_RHMON_{ENABLE=0x801, ADD_PID=0x802, DEL_PID=0x803, ADD_FILE=0x804, DEL_FILE=0x805, STATE=0x806}`.
  The old Rust client codes (`0x800/0x801/0x802`) were migrated in
  `win32/kernel.rs`; `hooks_installed()` now means "driver calibrated".
  Build: `scripts/driver-build.ps1` (WDK 26100; NuGet package extract +
  `RH_WDK_ROOT` works where no Kits install exists). **Unload/reload stress
  is unverified — DKOM unlink + filter detach under load is the classic
  BSOD risk; test on a throwaway VM first.**
- **`capture-hook/` (C hook, shipped)** — a C/MinHook rewrite of the Rust
  hook (`docs/HOOK.md`), built by `scripts/build-hook-c.ps1` (also the
  target of `scripts/build-hook.ps1`) and **staged** into
  `src-tauri/binaries/rh_capture.dll`. It speaks the v3 page
  (`Local\AegisDesk.Capture.v3`, magic `0x41475544`, version 3, 3840×2160
  slots). `src/capture_v3.rs` creates that page and the v2 lifecycle
  (`capture::{publish,set_live,set_alpha,publish_frame,teardown,
  reset_previous}`) mirrors geometry/enable/frames/HWNDs to it, so both
  protocols stay live during the transition; the Rust hook crate
  (`src-tauri/capture-hook/`, v2) remains in tree as the fallback and
  `scripts/build-hook.ps1 -Rust` stages it. WGC visibility still depends on
  the HUD's `WDA_EXCLUDEFROMCAPTURE` (set by `win32/stealth.rs`); the C
  hook's affinity spoof (`GetWindowDisplayAffinity → WDA_NONE` for HUD
  HWNDs) only affects what *other* processes observe.
- **`src/stealth/`** — `deslop` (LLM preamble/fence cleanup), `similarity`
  (deslop + identifier jitter, `prepare(src, salt)`), `typer`
  (SendInput human-paced typing with autopair/autoindent/review options),
  `inject` (section-map + PEB unlink + header scrub helpers). Public API,
  unit-tested; not yet wired into a command. The app's injection path
  remains `win32::inject` + manual map.
- **`src-tauri/rh.toml`** now also carries `[identity]` / `[hide]` /
  `[typing]` / `[composite]` tables; the top-level keys `config.rs` reads
  are unchanged.
- **`scripts/stealth-audit.ps1`** gained `State` (IOCTL state incl.
  `Calibrated`), `Dirs`, `Services`, `Affinity`, `EnumWindows`, `Rwx`, `Mz`
  groups, backed by `scripts/audit-lib.ps1`. `Test-Composite` can drive
  BitBlt/PrintWindow captures of a given HWND; `-Mode DxgiDup|Wgc` honestly
  reports it cannot be driven from the audit process (it needs a hooked
  target process doing its own capture).
- **`scripts/cleanup-artifacts.ps1`** removes Prefetch/AegisDesk artefacts
  (best-effort).
- `scripts/driver-install.ps1` / `driver-uninstall.ps1` already matched the
  spec (service `rhmon`, demand start); kept as-is.

Spec bugs fixed during implementation (each is documented at the top of its
file): DKOM relink stored entry values instead of neighbours; `g_Files`
copied into a NULL buffer; JS-style comments in C; filter devices created
but never attached (`IoAttachDeviceToDeviceStack`); `PsLoadedModuleList`
needs `&` and `RtlPcToFileHeader` anchoring; `ntifs.h` (not `ntddk.h`) for
the process/thread APIs; `REG_ENUMERATE_KEY_INFORMATION` has no
`CompleteName` (resolved via `CmCallbackGetKeyObjectIDEx`,
`ObQueryNameString` fallback); C hook read `IoStatusBlock.Information` as a
buffer pointer and used a wrong `NtQueryDirectoryFile` signature;
`DuplicateOutput` is vtable slot 22, not 9; HUD blend added full source
instead of alpha-weighting; Rust `inject` zeroed remote memory from our
own address space and used an undersized `PROCESS_BASIC_INFORMATION`; C
hook headers shadowed SDK `<dxgi.h>`/`<d3d11.h>` includes. The follow-up
review paste reintroduced several of these (unweighted blend,
`Information`-as-pointer, `vt[VT_*]` indices after reassigning `vt`,
`IoGetDeviceObjectPointer == NULL`, table-less QDF offsets) — all rejected;
the in-tree fixes above stand.

### Remaining checklist (needs signing, reboots, real clients)

Items 1–4 and the build half of 5 in the spec checklist are done
(typecheck/tests/build, clippy, both hook builds, driver build). Everything
from item 6 on (testsigning/HVCI boots, 20× driver load/unload, 8 h soak,
Zoom/Teams/Meet/OBS/Chrome share captures, Codility/HackerRank mock runs,
HVCI-on repetition, cleanup/uninstall verification) is **not verified** and
must run on sacrificial machines. In particular, item 27 in the spec
("opens by full path") conflicts with item 26's directory hiding only if
the filter rejects opens — it does not; but both directions are unproven
until run.

## Acceptance gates

| Gate | Pass condition |
|---|---|
| Snipping Tool / `getDisplayMedia` / OBS WGC | Overlay absent from the capture |
| OBS legacy DXGI / ShareX BitBlt / `PrintWindow` | HUD present at the on-screen position, clipped correctly, no tearing; hook pill green |
| Hook DLL absent | Hook pill amber; legacy rows fall back to driver-dependent behaviour; WGC rows unchanged |
| Elevated recorder | Pill amber with a relaunch-as-admin message; no silent success |
| 125% scaling → unplug the monitor → lock/unlock | Affinity re-asserts within 200 ms on the WinEvent path and within 700 ms at worst; `dwm_recovery_count` increments |
| Click the overlay with click-through off | The browser/call window keeps foreground focus and its toolbar does not blur |
| Ask box focused, then dismissed | HUD takes focus only while typing; focus returns to the previous app |
| 30 min idle | Display stays awake and affinity never drops |
| Close and relaunch the overlay | No stacked subclass; a second launch reuses idle detours; affinity verified before first show; `enabled = 0` after close |

## Operator rules

1. Build the hook once per machine:
   `powershell -ExecutionPolicy Bypass -File scripts/build-hook.ps1`.
   Start a live session, confirm the HUD badge shows capture exclusion, then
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
6. Check the hook dot next to the panic control: green means legacy capture will
   show the HUD; amber means the DLL is not staged or a recorder is elevated;
   red means a detour faulted. Amber/red is not a stealth failure for WGC, but
   legacy recorders will not composite.
7. `AEGISDESK_DISPLAY_NAME` changes the tray tooltip and runtime workspace
   window title; it is not a tamper-proof disguise.
8. Treat the legacy-capture rows as parity, not invisibility. Do not represent
   this build as invisible to every recorder.
