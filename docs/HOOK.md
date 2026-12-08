# Capture hook — user-mode compositing for legacy capture paths

`aegisdesk_hook.dll` is the second half of the Mode B stealth layer. The app
already hides the HUD from DWM/WGC-backed capture with
`SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)`. Legacy paths — GDI `BitBlt`,
`StretchBlt`, `PrintWindow`, and DXGI Desktop Duplication — do not reliably
honour display affinity, so a recorder using them sees either the HUD or a black
hole where the HUD is. The hook makes that output **match the screen**: it paints
the HUD into the captured frame at the overlay's current position, scaled and
clipped to the captured region.

This is capture parity, **not** an invisibility guarantee. It does not defeat
WGC, kernel capture, elevated recorders, or a camera pointed at the monitor.

- No driver, no kernel component, no code-signing certificate.
- No process-memory patching outside the target's own `LoadLibraryW`.
- MinHook v1.3.3 (MIT) vendored in `src-tauri/capture-hook/vendor/minhook/`.
- Hooks are installed once per process and stay installed as passthrough
  (`enabled = 0`) after the session closes.
- Display affinity is **never** cleared, not even briefly: WGC-based tools must
  keep seeing an empty screen while the hook runs.

## Architecture

```
 AegisDesk (Mode B)                    shared pages                  injected process
 ------------------                    ------------                  ----------------
 WebView2 CapturePreview  --PNG-->  Local\AegisDesk.Capture.v2   -->  aegisdesk_hook.dll
   (renderer-level, ignores           header + 2 BGRA slots          BitBlt / StretchBlt
    display affinity)                 seqlock-protected              PrintWindow
                                                                     DXGI DuplicateOutput
 capture.rs publisher  ----------->                                    AcquireNextFrame
 inject.rs sweeper     --CreateRemoteThread + LoadLibraryW-------->   composite + passthrough
```

There is no IPC. The app creates two named shared-memory pages before the first
injection; the DLL maps the frame page read-only and the fault page with one
writable counter. A seqlock (`seq` odd while writing) keeps readers from seeing a
torn header or a half-written frame. On startup the app opens any existing page,
finishes a stale seqlock cycle and clears `enabled` (creating the page is deferred
until a live session), so injected DLLs that survived a crash cannot keep
compositing a stale HUD while no session is running.

### Why the app publishes pixels

The overlay is excluded from display capture, and Windows blanks `PrintWindow` on
an excluded window **even for its owner**. A foreign process cannot clear the
affinity (`SetWindowDisplayAffinity` returns `ERROR_ACCESS_DENIED`), and
temporarily clearing it from the app would leak the HUD into WGC captures — the
exact thing this layer exists to prevent.

WebView2's `ICoreWebView2::CapturePreview` renders the web content inside the
renderer, before DWM applies display affinity, and preserves the transparent
background. A probe with a transparent, excluded WebView2 returned a PNG whose
corner alpha was `[0, 0, 0, 0]` and whose HUD pixels were intact. The app
therefore owns pixel publication:

- `src-tauri/src/win32/hud_capture.rs` asks the overlay webview for a PNG every
  ~140 ms while a session is live, decodes it on a worker thread, converts RGBA
  to straight BGRA (no premultiplication), and calls `capture::publish_frame`.
- The DLL only ever reads those pixels. It never calls `PrintWindow` on the
  overlay and never changes its affinity.

### Shared page ABI

`CaptureFrame`, 80 bytes, `#[repr(C)]`, mirrored in
`src-tauri/src/win32/capture.rs` and `src-tauri/capture-hook/src/shared.rs`:

| Offset | Field | Meaning |
|---|---|---|
| 0 | `magic: u32` | `"ADC2"` (`0x4144_4332`) |
| 4 | `seq: u32` | seqlock; odd while the app mutates the header |
| 8 | `enabled: u32` | 1 while compositing should happen |
| 12 | `pid: u32` | app pid (diagnostics) |
| 16 | `hwnd: i64` | overlay top-level HWND (`PrintWindow` self-capture only) |
| 24 | `x, y, w, h: i32` | HUD client rect in physical screen pixels |
| 40 | `alpha: f32` | HUD opacity metadata (pixels already carry CSS alpha) |
| 44 | `frame_seq: u32` | increments once per published frame |
| 48 | `frame_w`, `frame_h`, `frame_stride`, `frame_len`: `u32` | published image geometry |
| 64 | `frame_slot: u32` | 0 or 1; double-buffered payload |
| 68 | `frame_flags: u32` | bit 0 = straight (non-premultiplied) BGRA |
| 72 | `reserved: [u32; 2]` | zero |

The payload follows the 4 KiB header as two `3072 x 3072 x 4` slots. The writer
fills the inactive slot and only then flips `frame_slot` under the seqlock; the
reader copies the active slot and re-checks `frame_seq`, retrying if a publish
raced the copy. Both crates assert the header size at compile time, and
`capture.rs` re-asserts it in a test.

Why 3072 px: the overlay is a 480–560 logical-px HUD, so 3072 covers 300 %
scaling with a tall answer card. Larger frames are rejected rather than cropped.

### Compositor

`composite::map` intersects the HUD's screen rect with the captured source rect,
then maps the intersection into the destination rect. Source coordinates are
scaled independently (`hud_px / hud_rect`), so DPI rounding cannot shear the
image; destination coordinates scale with `StretchBlt`'s source→destination
ratio. A HUD that is halfway off the capture is clipped, never wrapped.

`paint_dc` copies the mapped region into a top-down 32-bit DIB with
premultiplied alpha (pixel alpha already includes the CSS glass opacity) and
calls `AlphaBlend` into the destination memory DC. The scratch DIB is cached per
thread and resized only when the on-screen size changes; a 60 fps capture path
does not allocate a multi-megabyte bitmap per frame.

`blend_buffer` does the same lerp directly into the mapped DXGI staging texture,
because D3D has no GDI `AlphaBlend`.

Frames are cached by `frame_seq`: the DLL re-copies pixels only when the app
publishes a new PNG, not for every desktop frame.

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
before mapping.

`PrintWindow` needs one extra case: when the target is the overlay itself, the
printed DC is window-local, so the HUD rect is re-based to `(0,0,w,h)` instead of
its screen position. Foreign windows keep screen coordinates.

DXGI is replaced, not modified in place: the acquired resource is a read-only
desktop texture. The DLL keeps a staging texture and a
`BIND_SHADER_RESOURCE | BIND_RENDER_TARGET` output texture per process, copies
desktop → staging, blends, `UpdateSubresource`s into the output, releases the
original frame and writes the output's `IDXGIResource` into `*ppResource`. The
capture client receives a normal frame and never knows it was composited.

Vtable slots are derived with `offset_of!` against the generated
`IDXGIOutput1_Vtbl` / `IDXGIOutputDuplication_Vtbl` types and asserted in tests
(`DuplicateOutput` = 22, `AcquireNextFrame` = 8). Hard-coded numbers are the
classic way to break this; do not replace them.

### Injector (`src-tauri/src/win32/inject.rs`)

- Sweeps every 2.4–3.6 s (deterministic jitter, stop-responsive in 100 ms
  slices).
- Targets image names of browsers, meeting clients, recorders, remote-support
  tools and proctoring / assessment clients (LockDown Browser, Respondus,
  ProctorU, Honorlock, CodeSignal, HackerRank, CoderPad, …). Override with
  `AEGISDESK_HOOK_TARGETS=foo.exe,bar.exe`; extend the deny list with
  `AEGISDESK_HOOK_BLOCKLIST`. `AEGISDESK_HOOK_ALL=1` arms every visible,
  non-blocklisted process for a client whose image name is not listed.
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
  injected: number[];         // pids armed this session
  skipped_elevated: number[]; // visible targets that need elevation
  needs_elevation: boolean;
  app_elevated: boolean;      // this process is running as administrator
  dll_present: boolean;       // binaries/aegisdesk_hook.dll found
  faults: number;             // detour panics / failed installs, all processes
}
```

`app_elevated` lets the HUD say "relaunch as administrator" before a session
instead of only after a target was skipped.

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
- 80-byte shared-page ABI assertion on both sides; frame round-trip through the
  double buffer; rejection of oversize/short frames.
- RGBA→BGRA conversion used by the publisher.
- Injector target normalization and default-list tests.

In-process smoke test (manual, not committed): with the staged DLL loaded into a
test process, publishing a 50 %-alpha magenta frame made `BitBlt` from a known
green memory DC produce the exact expected blend `[128, 127, 128]` inside the HUD
rect and leave the rest of the destination untouched; a second blit with the same
`frame_seq` produced the same pixels (cache path); with `enabled = 0` the blit was
a plain passthrough. This validates the page, the detour, premultiplied alpha and
the enable gate without a browser or recorder.

Manual matrix (`bench/capture_matrix/README.md`): rows 8–10 expect the HUD to be
**present and correctly positioned**. For each row: HUD visible on screen, start
the capture, move the overlay partly off-screen and across a 100 %→125 % monitor
boundary, confirm the composited HUD tracks it without tearing or wrapping, then
confirm the pill is green.

Not verifiable in CI: injection into real browsers/recorders, DWM compositing
timing, per-GPU DXGI behaviour, and WebView2 `CapturePreview` under every
renderer configuration. Those rows must be recorded by hand.

## Known limits

- **WGC is not hooked.** OBS Game Capture, Snipping Tool, Game Bar and browser
  `getDisplayMedia()` use Windows.Graphics.Capture, which bypasses DXGI
  duplication. The HUD stays absent there — that is the stealth path working.
  Never “fix” this by clearing affinity.
- **Static desktops can freeze the composited HUD.** A capture client only gets
  a new frame when the desktop changes or when it re-encodes its last frame. On a
  perfectly static desktop, a recorder may keep showing the HUD as of its last
  acquired frame until any desktop update (moving the mouse over a window is
  enough). The HUD itself is excluded, so its own text updates do not wake DXGI.
- **CapturePreview cost.** PNG encoding and decoding run at ~7 fps while live.
  On a heavily loaded machine the publisher backs off (four failures trigger a
  500 ms cooldown and one fault count) rather than stalling the UI.
- **Protected Process Light** targets (some browsers with security features,
  anti-cheat clients) reject injection. They appear as skipped/failed, not green.
- **Elevated targets** need AegisDesk elevated too. The pill says so.
- **Smart App Control / AppLocker** may block an unsigned DLL from loading.
- **32-bit targets** are rejected by design.
- **HDR / FP16 desktops** and **rotated outputs** are skipped rather than
  composited at wrong coordinates.
- **Frames above 3072×3072** are rejected rather than cropped; this only matters
  above 300 % scaling on a very tall HUD.
- Capture clients that create their DXGI factory inside `D3D11CreateDevice`, or
  that use the newer `IDXGIOutput5/6` duplication entry points directly, can miss
  the `DuplicateOutput` hook. Their frames are left untouched.
- The DLL stays resident after AegisDesk exits, idle. A new session reuses it.

## Safety and consent

Injecting a DLL into another vendor's process can violate that vendor's terms
and may be flagged by anti-cheat or endpoint agents. The hook only runs while a
live session is active, only composites the user's own HUD, and never reads or
exfiltrates the captured content. Use it only where screen assistance is
permitted; this code does not make an impermissible use permissible.

## Rollback

1. Close the session: compositing stops (`enabled = 0`), detours go idle.
2. Delete `src-tauri/binaries/aegisdesk_hook.dll` (or unset
   `AEGISDESK_HOOK_DLL`): the injector reports `dll_present = false` and never
   injects again.
3. Reboot to unload the DLL from already-injected processes.

## Performance

Composites are rate-limited to one per 8 ms (`MIN_GAP_MS`, checked via `GetTickCount64` in
`hooks.rs`) so high-refresh captures or rapid multi-rect blits do not stall the capture thread.
At 60 fps (~16.7 ms per frame) every frame composites normally, and at 120 fps the HUD remains
smooth.

## Detection surface while live

- The tray icon is **hidden** for the duration of a session — it lives on the desktop, not in the
  overlay window, so capture exclusion never covered it. `Ctrl+Shift+Q` restores the tray icon and
  brings back the workspace window, and closing the session restores the tray icon automatically.
- The workspace window is hidden on every launch (bound and standalone) for the same reason:
  taskbar button and window title. At setup its runtime title uses `bootstrap::display_name()`
  (respecting `AEGISDESK_DISPLAY_NAME`).
- The overlay carries no taskbar button (`skipTaskbar`) and no Alt-Tab entry (`WS_EX_TOOLWINDOW`).
- Uncovered targets (see `## Known limits` above): 32-bit targets, Protected Process Light (PPL)
  processes, and elevated targets (unless AegisDesk is also elevated, surfaced via
  `hook.needs_elevation`).
