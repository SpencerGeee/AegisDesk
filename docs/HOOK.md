# Capture hook — user-mode compositing for legacy capture paths

`aegisdesk_hook.dll` is the second half of the Mode B stealth layer. The app
already hides the HUD from DWM/WGC-backed capture with
`SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)`. Legacy paths — GDI `BitBlt`,
`StretchBlt`, `PrintWindow`, and DXGI Desktop Duplication — do not reliably
honour display affinity, so a recorder using them sees either the HUD or a black
hole where the HUD is. The hook makes that output **match the screen**: it paints
the HUD into the captured frame at the overlay's current position, scaled and
clipped to the captured region.

This is a parlor trick for capture parity, **not** an invisibility guarantee. It
does not defeat WGC, kernel capture, elevated recorders, or a camera pointed at
the monitor.

> **Scope of this branch.** The hook wiring shares `session.rs`, `lib.rs`,
> `Cargo.toml` and `types.ts` with the pending overlay-v2 pass, so this branch
> carries that pass as a prerequisite. The reviewable hook surface is
> `src-tauri/capture-hook/`, `win32/capture.rs`, `win32/inject.rs`, the docs and
> the scripts; the rest is the HUD rewrite the hook renders.

- No driver, no kernel component, no code-signing certificate.
- No process-memory patching outside the target's own `LoadLibraryW`.
- MinHook v1.3.3 (MIT) vendored in `src-tauri/capture-hook/vendor/minhook/`.
- Hooks are installed once per process and stay installed as passthrough
  (`enabled = 0`) after the session closes.

## Architecture

```
┌──────────────────────────┐        Local\AegisDesk.Capture.v1        ┌──────────────────────────┐
│ AegisDesk (Mode B)       │ ───────────────────────────────────────▶ │ injected process         │
│  capture.rs (publisher)  │   rect / hwnd / alpha / enabled          │  aegisdesk_hook.dll      │
│  inject.rs  (sweeper)    │                                          │   BitBlt   ─┐            │
└──────────┬───────────────┘        Local\AegisDesk.CaptureFaults.v1   │   StretchBlt ├─▶ blend  │
           │ CreateRemoteThread + LoadLibraryW                         │   PrintWindow│            │
           └──────────────────────────────────────────────────────────▶│   DXGI      ─┘            │
                                                                       └──────────────────────────┘
```

There is no IPC. The app creates two named shared-memory pages before the first
injection; the DLL maps the geometry page read-only and the fault page with one
writable counter. A seqlock (`seq` odd while writing) keeps the DLL from reading
a torn rect.

### Shared page ABI

`CaptureFrame`, 80 bytes, `#[repr(C)]`, mirrored in
`src-tauri/src/win32/capture.rs` and `src-tauri/capture-hook/src/shared.rs`:

| Offset | Field | Meaning |
|---|---|---|
| 0 | `magic: u32` | `"ADC1"` (`0x4144_4331`) |
| 4 | `seq: u32` | seqlock; odd while the app mutates |
| 8 | `enabled: u32` | 1 while the HUD is on screen and compositing should happen |
| 12 | `pid: u32` | app pid (diagnostics) |
| 16 | `hwnd: i64` | overlay top-level HWND (for `PrintWindow`) |
| 24 | `x, y, w, h: i32` | physical-pixel screen rect |
| 40 | `alpha: f32` | HUD opacity (0.2–1.0) |
| 44 | `reserved: [u32; 8]` | zero |

Both crates assert the size at compile time; `capture.rs` also has a runtime
test. `FaultPage` is a magic word plus an interlocked `faults` counter.

### Why the HUD is re-rendered instead of copied from the screen

`WDA_EXCLUDEFROMCAPTURE` also blanks `PrintWindow` on the overlay, so the DLL
temporarily flips the window to `WDA_NONE`, calls
`PrintWindow(PW_RENDERFULLCONTENT)` into a top-down 32-bit DIB, then restores the
affinity. A cross-process named mutex (`Local\AegisDesk.HudPrint.v1`) serializes
that window across every injected process, and the app's 700 ms watchdog
re-asserts affinity, so a crash between the two calls self-heals. Snapshots are
cached for 120 ms.

GDI/DWM drops the WebView2 alpha channel on `PrintWindow`, so the DLL
synthesizes a binary alpha mask (non-black ⇒ opaque) and pre-multiplies at blend
time. The glass panels therefore render solid, which is visually close and never
invisible.

### Detours

| Target | Why | Behaviour |
|---|---|---|
| `gdi32!BitBlt` | ShareX screen capture, older tools | run the real blit, then blend the mapped HUD into the destination |
| `gdi32!StretchBlt` | scaled previews/thumbnails | same, with the HUD scaled by the source→dest ratio |
| `user32!PrintWindow` | window-printing harnesses | compose after the real call, using the printed window's rect |
| `IDXGIOutput1::DuplicateOutput` | OBS Display Capture, DXGI tools | discover the vtable, hook `AcquireNextFrame` on the returned duplication |
| `IDXGIOutputDuplication::AcquireNextFrame` | every DXGI frame | copy the desktop texture to staging, blend HUD rows, upload into a replacement texture, hand that to the caller |

Only the **destination** of a blit is touched, and only when
`GetObjectType(dest) == OBJ_MEMDC`. Screen DCs are never painted, so the hook
cannot draw the HUD on the real desktop a second time. `GetDCOrgEx` supplies the
destination origin; the HUD rect is intersected with the captured source rect
before mapping, so a partially off-screen HUD is clipped rather than wrapped.

DXGI is replaced, not modified in place: the acquired resource is a read-only
desktop texture. The DLL keeps a staging texture and a
`BIND_SHADER_RESOURCE | BIND_RENDER_TARGET` output texture per process, copies
desktop → staging, blends, `UpdateSubresource`s into the output, releases the
original frame and writes the output's `IDXGIResource` into `*ppResource`. The
app receives a normal frame and never knows it was composited.

Vtable slots are derived with `offset_of!` against the generated
`IDXGIOutput1_Vtbl` / `IDXGIOutputDuplication_Vtbl` types and asserted in tests
(`DuplicateOutput` = 22, `AcquireNextFrame` = 8). Hard-coded numbers are the
classic way to break this; do not replace them.

### Injector (`src-tauri/src/win32/inject.rs`)

- Sweeps every 2.4–3.6 s (deterministic jitter, stop-responsive in 100 ms
  slices).
- Targets image names of browsers, meeting clients, recorders and remote-support
  tools. Override with `AEGISDESK_HOOK_TARGETS=foo.exe,bar.exe`; extend the deny
  list with `AEGISDESK_HOOK_BLOCKLIST`.
- Only processes that own a **visible top-level window** are touched, so
  renderer/GPU children are skipped.
- One `CreateRemoteThread` + `LoadLibraryW` per pid. The DLL claims a per-pid
  named mutex, so a second copy in the same process installs nothing.
- WOW64 targets are rejected: the DLL is x64 and a 32-bit build is out of scope.
- `OpenProcess` failure with `ERROR_ACCESS_DENIED` is reported as
  `skipped_elevated`, which turns the HUD pill amber instead of pretending
  success.
- `stop()` stops the sweep; detours remain installed and idle. Unhooking live
  code in another process is riskier than leaving a passthrough.

### Status surface

`overlay_get_status` returns `hook`:

```ts
{
  injected: number[];        // pids armed this session
  skipped_elevated: number[];// visible targets that need elevation
  needs_elevation: boolean;
  dll_present: boolean;      // binaries/aegisdesk_hook.dll found
  faults: number;            // detour panics / failed installs, all processes
}
```

The HUD control pill shows a dot: **green** (armed), **amber** (DLL missing or
elevated targets skipped), **red** (a detour faulted), **idle** (no matching app
running yet). Hover text names the count or the fix.

## Build

```powershell
# One-time: verify/restore the vendored MinHook sources.
powershell -ExecutionPolicy Bypass -File scripts/fetch-minhook.ps1

# Build, test, and stage the DLL into src-tauri/binaries/.
powershell -ExecutionPolicy Bypass -File scripts/build-hook.ps1
```

`src-tauri/capture-hook` is a standalone cargo workspace (static CRT, x64 MSVC
only). A normal `cargo check` in `src-tauri` does **not** compile it, so a
MinHook problem can never break the app build. The injector resolves the DLL in
this order: `AEGISDESK_HOOK_DLL`, the executable's directory, `binaries/` (cwd or
`src-tauri/`), then the crate's `target/release`.

## Verification

Automated (runs on every `scripts/build-hook.ps1`):

- `composite::map` clipping/scaling cases, including a HUD at the capture edge.
- `offset_of!` vtable slot assertions for `DuplicateOutput` and
  `AcquireNextFrame`.
- 80-byte shared-page ABI assertion on both sides; fault-page round trip.
- Injector target normalization and default-list tests.

Manual matrix (`bench/capture_matrix/README.md`): rows 8–10 now expect the HUD to
be **present and correctly positioned** instead of recording a known limitation.
For each row: HUD visible on screen, start the capture, move the overlay partly
off-screen and across a 100 %→125 % monitor boundary, confirm the composited HUD
tracks it without tearing or wrapping, then confirm the pill is green.

Not verifiable in CI: injection into real browsers/recorders, DWM compositing
timing, and per-GPU DXGI behaviour. Those rows must be recorded by hand.

## Known limits

- **WGC is not hooked.** OBS Game Capture, Snipping Tool, Game Bar and browser
  `getDisplayMedia()` use Windows.Graphics.Capture, which bypasses DXGI
  duplication. The HUD stays absent there — that is the stealth path working.
- **Protected Process Light** targets (some browsers with security features,
  anti-cheat clients) reject injection. They appear as skipped/failed, not green.
- **Elevated targets** need AegisDesk elevated too. The pill says so.
- **Smart App Control / AppLocker** may block an unsigned DLL from loading.
- **32-bit targets** are rejected by design.
- **HDR / FP16 desktops** and **rotated outputs** are skipped rather than
  composited at wrong coordinates.
- Capture clients that create their DXGI factory inside `D3D11CreateDevice`, or
  that use the newer `IDXGIOutput5/6` duplication entry points directly, can miss
  the `DuplicateOutput` hook. Their frames are left untouched.
- The DLL stays resident after AegisDesk exits, idle. A new session reuses it.

## Safety and consent

Injecting a DLL into another vendor's process can violate that vendor's terms
and may be flagged by anti-cheat or endpoint agents. The hook only ever runs
while a live session is active, only composites the user's own HUD, and never
reads or exfiltrates the captured content. Use it only where screen assistance is
permitted; this code does not make an impermissible use permissible.

## Rollback

1. Close the session: detours go idle (`enabled = 0`).
2. Delete `src-tauri/binaries/aegisdesk_hook.dll` (or unset
   `AEGISDESK_HOOK_DLL`): the injector reports `dll_present = false` and never
   injects again.
3. Reboot to unload the DLL from already-injected processes.
