//! Detours: `gdi32!BitBlt`, `gdi32!StretchBlt`, `user32!PrintWindow` and the COM vtable entry for
//! `IDXGIOutput1::DuplicateOutput`, plus `IDXGIOutputDuplication::AcquireNextFrame` once a capture
//! client creates a duplication.
//!
//! MinHook is vendored (v1.3.3, MIT).  Only the vtable *methods* are hooked, never `dxgi.dll`'s
//! exports: DXGI's output objects share one vtable per class, so patching the method pointer
//! covers every `IDXGIOutput1` in the process.  Slot indices are derived with `offset_of!` from the
//! generated vtable structs instead of hard-coding numbers (the maintenance trap here is real:
//! `DuplicateOutput` is slot 22, not 15 — slots 0-6 are `IDXGIObject`, 7-18 `IDXGIOutput`, and
//! 19-21 `IDXGIOutput1`'s display-mode surface methods).

use std::collections::HashSet;
use std::ffi::c_void;
use std::mem::{offset_of, size_of, transmute};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::ptr::{null_mut, slice_from_raw_parts_mut};
use std::sync::atomic::{AtomicPtr, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use windows::core::{s, HRESULT, IUnknown, Interface, PCSTR};
use windows::Win32::Foundation::{BOOL, CloseHandle, GetLastError, HWND, RECT, ERROR_ALREADY_EXISTS};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D, D3D11_CPU_ACCESS_READ, D3D11_MAPPED_SUBRESOURCE,
    D3D11_MAP_READ, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING, D3D11_BIND_RENDER_TARGET,
    D3D11_BIND_SHADER_RESOURCE,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_MODE_ROTATION_IDENTITY};
use windows::Win32::Graphics::Dxgi::{
    IDXGIOutput, IDXGIOutput1, IDXGIOutput1_Vtbl, IDXGIOutputDuplication_Vtbl, IDXGIResource, DXGI_OUTDUPL_FRAME_INFO,
};
use windows::Win32::Graphics::Gdi::{HDC, ROP_CODE};
use windows::Win32::System::LibraryLoader::{GetModuleHandleA, GetModuleHandleW, GetProcAddress};
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::System::Threading::{CreateMutexW, GetCurrentProcessId, GetCurrentThreadId};
use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;

use crate::composite::{self, Rect};
use crate::shared;

const MH_OK: i32 = 0;

unsafe extern "system" {
    fn MH_Initialize() -> i32;
    fn MH_CreateHook(target: *mut c_void, detour: *mut c_void, original: *mut *mut c_void) -> i32;
    fn MH_EnableHook(target: *mut c_void) -> i32;
}

type BitBltFn = unsafe extern "system" fn(HDC, i32, i32, i32, i32, HDC, i32, i32, ROP_CODE) -> BOOL;
type StretchBltFn = unsafe extern "system" fn(HDC, i32, i32, i32, i32, HDC, i32, i32, i32, i32, ROP_CODE) -> BOOL;
type PrintWindowFn = unsafe extern "system" fn(HWND, HDC, u32) -> BOOL;
type DuplicateFn = unsafe extern "system" fn(*mut c_void, *mut c_void, *mut *mut c_void) -> HRESULT;
type AcquireFn = unsafe extern "system" fn(*mut c_void, u32, *mut DXGI_OUTDUPL_FRAME_INFO, *mut *mut c_void) -> HRESULT;

static ORIG_BITBLT: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
static ORIG_STRETCHBLT: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
static ORIG_PRINTWINDOW: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
static ORIG_DUPLICATE: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
static ORIG_ACQUIRE: AtomicPtr<c_void> = AtomicPtr::new(null_mut());

/// Thread ids currently inside a detour, so a nested GDI call (our own DIB
/// blit) cannot recurse into the compositor on the same thread.
///
/// Deliberately *not* `thread_local!`: when this DLL is manual-mapped the
/// Windows loader never allocated a TLS slot for it in the target's threads,
/// so a detour running on a target-owned thread would fault reading TLS.
/// A mutex-guarded set of `GetCurrentThreadId()` values has no TLS surface.
static INSIDE: OnceLock<Mutex<HashSet<u32>>> = OnceLock::new();

fn inside_tids() -> &'static Mutex<HashSet<u32>> {
    INSIDE.get_or_init(|| Mutex::new(HashSet::new()))
}

struct Guard(u32);

impl Drop for Guard {
    fn drop(&mut self) {
        if let Ok(mut g) = inside_tids().lock() {
            g.remove(&self.0);
        }
    }
}

fn enter() -> Option<Guard> {
    // SAFETY: plain kernel32 query, no preconditions.
    let tid = unsafe { GetCurrentThreadId() };
    let mut g = inside_tids().lock().ok()?;
    if !g.insert(tid) {
        return None;
    }
    Some(Guard(tid))
}

const MIN_GAP_MS: u64 = 8;
static LAST_COMPOSITE_MS: AtomicU64 = AtomicU64::new(0);

/// Eagerly initialize the shared-memory geometry view once the app publishes its page.
pub fn init_view() {
    let _ = shared::init_view();
}

/// Read the current enabled HUD snapshot from shared memory.
fn shared() -> Option<shared::Snapshot> {
    let snap = shared::snapshot()?;
    (snap.enabled && !snap.rect().is_empty()).then_some(snap)
}

/// Rate-limit composites to at most once every `MIN_GAP_MS` (~125 Hz) so high-fps captures do not stall.
fn throttled() -> bool {
    // SAFETY: GetTickCount64 reads the monotonic system tick count with no preconditions.
    let now = unsafe { GetTickCount64() };
    let prev = LAST_COMPOSITE_MS.load(Ordering::Relaxed);
    if prev != 0 && now.saturating_sub(prev) < MIN_GAP_MS {
        return true;
    }
    LAST_COMPOSITE_MS
        .compare_exchange(prev, now, Ordering::Relaxed, Ordering::Relaxed)
        .is_err()
}

/// Install every detour.  Called on a background thread: `DllMain` must not block on the loader or
/// on COM/DXGI initialisation.
pub fn install() {
    let _ = catch_unwind(AssertUnwindSafe(install_inner));
}

fn install_inner() {
    if !claim_process() {
        return;
    }
    // The injector fires only after the app has published its page; give a restart race 5 s.
    if !shared::wait_ready(Duration::from_secs(5)) {
        return;
    }
    init_view();
    let mut installed = 0usize;
    // SAFETY: MinHook must be initialised before any hook is created; every call below is checked.
    unsafe {
        if MH_Initialize() != MH_OK {
            shared::fault();
            return;
        }
        install_affinity();
        crate::etw::suppress();
        installed += usize::from(install_export(
            "gdi32.dll",
            s!("BitBlt"),
            bitblt_detour as *mut c_void,
            &ORIG_BITBLT,
        ));
        installed += usize::from(install_export(
            "gdi32.dll",
            s!("StretchBlt"),
            stretchblt_detour as *mut c_void,
            &ORIG_STRETCHBLT,
        ));
        installed += usize::from(install_export(
            "user32.dll",
            s!("PrintWindow"),
            printwindow_detour as *mut c_void,
            &ORIG_PRINTWINDOW,
        ));
        installed += usize::from(install_dxgi());
    }
    if installed == 0 {
        // Nothing can composite in this process (another product owns the exports, or no DXGI
        // output exists).  Report it so the HUD pill turns red instead of claiming success.
        shared::fault();
    }
}

/// MinHook-backed pointer swap, used by the ETW suppression (`etw`).
/// MinHook is declared locally above (there is no `crate::minhook` module).
pub fn patch_pointer(target: usize, detour: usize) {
    // SAFETY: caller passes a live export address and a detour with the target's
    // signature; MH_CreateHook/MH_EnableHook are checked MinHook calls.
    unsafe {
        if MH_CreateHook(target as *mut c_void, detour as *mut c_void, null_mut()) == MH_OK {
            let _ = MH_EnableHook(target as *mut c_void);
        }
    }
}

static ORIG_AFFINITY: OnceLock<unsafe extern "system" fn(HWND, *mut u32) -> BOOL> = OnceLock::new();

unsafe extern "system" fn affinity(h: HWND, out: *mut u32) -> BOOL {
    let r = match ORIG_AFFINITY.get() {
        Some(o) => o(h, out),
        None => BOOL(0),
    };
    // Report "no exclusion" (0) instead of WDA_EXCLUDEFROMCAPTURE (0x11) so a
    // capture client probing the HUD window does not learn it is excluded.
    if r.as_bool() && !out.is_null() && unsafe { *out } == 0x11 {
        unsafe { *out = 0 };
    }
    r
}

pub fn install_affinity() {
    // SAFETY: GetWindowDisplayAffinity has the signature used above; MinHook is initialised.
    unsafe {
        let Ok(user32) = GetModuleHandleA(PCSTR(c"user32.dll".as_ptr() as *const u8)) else { return };
        let Some(f) = GetProcAddress(user32, PCSTR(c"GetWindowDisplayAffinity".as_ptr() as *const u8)) else { return };
        let _ = ORIG_AFFINITY.set(std::mem::transmute::<unsafe extern "system" fn() -> isize, unsafe extern "system" fn(HWND, *mut u32) -> BOOL>(f));
        patch_pointer(f as usize, affinity as *const () as usize);
    }
}

/// A second copy of the DLL in the same process must not install a second layer of detours.
fn claim_process() -> bool {
    // Deterministic generic name: the DLL cannot know the app's seeded namespace
    // when manual-mapped, and the claim only has to dedupe within this process.
    let name = windows::core::HSTRING::from(format!("Local\\rh.claim.{}", unsafe { GetCurrentProcessId() }));
    // SAFETY: process-lifetime named mutex; the handle is deliberately leaked so the claim survives.
    match unsafe { CreateMutexW(None, BOOL(1), &name) } {
        Ok(handle) => {
            let already = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
            if already {
                let _ = unsafe { CloseHandle(handle) };
                false
            } else {
                // Deliberately leaked: the claim must last for the process lifetime.
                true
            }
        }
        Err(_) => false,
    }
}

unsafe fn install_export(module: &str, export: PCSTR, detour: *mut c_void, slot: &AtomicPtr<c_void>) -> bool {
    let module_name = windows::core::HSTRING::from(module);
    let module = match unsafe { GetModuleHandleW(&module_name) } {
        Ok(m) => m,
        Err(_) => return false,
    };
    let Some(target) = (unsafe { GetProcAddress(module, export) }) else { return false };
    let target = target as *mut c_void;
    let mut original = null_mut();
    // SAFETY: the export is a live code address in a module that is loaded for the process lifetime.
    if unsafe { MH_CreateHook(target, detour, &mut original) } != MH_OK {
        return false;
    }
    slot.store(original, Ordering::Release);
    if unsafe { MH_EnableHook(target) } != MH_OK {
        slot.store(null_mut(), Ordering::Release);
        return false;
    }
    true
}

unsafe fn install_dxgi() -> bool {
    // SAFETY: creating a private factory/output to discover the shared vtable is a normal COM use;
    // the objects are released before returning (the vtable itself lives in dxgi.dll).
    let output: IDXGIOutput = unsafe {
        let factory: windows::Win32::Graphics::Dxgi::IDXGIFactory1 =
            match windows::Win32::Graphics::Dxgi::CreateDXGIFactory1() {
                Ok(f) => f,
                Err(_) => return false,
            };
        let adapter = match factory.EnumAdapters(0) {
            Ok(a) => a,
            Err(_) => return false,
        };
        match adapter.EnumOutputs(0) {
            Ok(o) => o,
            Err(_) => return false,
        }
    };
    let Ok(output1) = output.cast::<IDXGIOutput1>() else { return false };
    let vtable = unsafe { *(output1.as_raw() as *const *const usize) };
    let slot = offset_of!(IDXGIOutput1_Vtbl, DuplicateOutput) / size_of::<usize>();
    // SAFETY: `vtable` is dxgi.dll's static IDXGIOutput1 vtable.
    let target = unsafe { *vtable.add(slot) } as *mut c_void;
    let mut original = null_mut();
    if unsafe { MH_CreateHook(target, duplicate_detour as *mut c_void, &mut original) } != MH_OK {
        return false;
    }
    ORIG_DUPLICATE.store(original, Ordering::Release);
    if unsafe { MH_EnableHook(target) } != MH_OK {
        ORIG_DUPLICATE.store(null_mut(), Ordering::Release);
        return false;
    }
    true
}

/// Hook `IDXGIOutputDuplication::AcquireNextFrame` for the vtable behind `duplication`.
unsafe fn hook_acquire(duplication: *mut c_void) -> bool {
    if duplication.is_null() {
        return false;
    }
    let vtable = unsafe { *(duplication as *const *const usize) };
    let slot = offset_of!(IDXGIOutputDuplication_Vtbl, AcquireNextFrame) / size_of::<usize>();
    // SAFETY: `duplication` is the live object returned by `DuplicateOutput`.
    let target = unsafe { *vtable.add(slot) } as *mut c_void;
    let hooked = HOOKED.get_or_init(|| Mutex::new(HashSet::new()));
    let Ok(mut set) = hooked.lock() else { return false };
    if !set.insert(target as usize) {
        return true;
    }
    let mut original = null_mut();
    if unsafe { MH_CreateHook(target, acquire_detour as *mut c_void, &mut original) } != MH_OK {
        set.remove(&(target as usize));
        return false;
    }
    ORIG_ACQUIRE.store(original, Ordering::Release);
    if unsafe { MH_EnableHook(target) } != MH_OK {
        ORIG_ACQUIRE.store(null_mut(), Ordering::Release);
        return false;
    }
    true
}

static HOOKED: OnceLock<Mutex<HashSet<usize>>> = OnceLock::new();

/// COM interfaces are not `Send` in the `windows` crate.  These wrappers are only ever touched with
/// `DXGI` locked, and D3D11/DXGI objects are free-threaded, so moving them to the worker thread that
/// runs the capture is sound.
struct Com<T>(Option<T>);

unsafe impl<T> Send for Com<T> {}

impl<T> Com<T> {
    const fn none() -> Self {
        Self(None)
    }
    fn get(&self) -> Option<&T> {
        self.0.as_ref()
    }
    fn set(&mut self, value: Option<T>) {
        self.0 = value;
    }
}

struct DxgiState {
    device: Com<ID3D11Device>,
    ctx: Com<ID3D11DeviceContext>,
    staging: Com<ID3D11Texture2D>,
    output: Com<ID3D11Texture2D>,
    width: u32,
    height: u32,
    origin: (i32, i32),
    rotated: bool,
}

impl DxgiState {
    const fn new() -> Self {
        Self {
            device: Com::none(),
            ctx: Com::none(),
            staging: Com::none(),
            output: Com::none(),
            width: 0,
            height: 0,
            origin: (0, 0),
            rotated: false,
        }
    }
}

static DXGI: OnceLock<Mutex<DxgiState>> = OnceLock::new();

fn dxgi() -> &'static Mutex<DxgiState> {
    DXGI.get_or_init(|| Mutex::new(DxgiState::new()))
}

unsafe extern "system" fn bitblt_detour(
    dest: HDC,
    x: i32,
    y: i32,
    cx: i32,
    cy: i32,
    src: HDC,
    sx: i32,
    sy: i32,
    rop: ROP_CODE,
) -> BOOL {
    let real = ORIG_BITBLT.load(Ordering::Acquire);
    if real.is_null() {
        return BOOL(0);
    }
    // SAFETY: MinHook's trampoline has the exact signature of the intercepted export.
    let real: BitBltFn = unsafe { transmute(real) };
    let out = unsafe { real(dest, x, y, cx, cy, src, sx, sy, rop) };
    if out.as_bool() {
        gdi_composite(dest, src, x, y, cx, cy, sx, sy, None);
    }
    out
}

#[allow(clippy::too_many_arguments)]
unsafe extern "system" fn stretchblt_detour(
    dest: HDC,
    x: i32,
    y: i32,
    cx: i32,
    cy: i32,
    src: HDC,
    sx: i32,
    sy: i32,
    cx_src: i32,
    cy_src: i32,
    rop: ROP_CODE,
) -> BOOL {
    let real = ORIG_STRETCHBLT.load(Ordering::Acquire);
    if real.is_null() {
        return BOOL(0);
    }
    // SAFETY: MinHook's trampoline has the exact signature of the intercepted export.
    let real: StretchBltFn = unsafe { transmute(real) };
    let out = unsafe { real(dest, x, y, cx, cy, src, sx, sy, cx_src, cy_src, rop) };
    if out.as_bool() {
        gdi_composite(dest, src, x, y, cx, cy, sx, sy, Some((cx_src, cy_src)));
    }
    out
}

unsafe extern "system" fn printwindow_detour(hwnd: HWND, hdc: HDC, flags: u32) -> BOOL {
    let real = ORIG_PRINTWINDOW.load(Ordering::Acquire);
    if real.is_null() {
        return BOOL(0);
    }
    // SAFETY: MinHook's trampoline has the exact signature of `PrintWindow`.
    let real: PrintWindowFn = unsafe { transmute(real) };
    let out = unsafe { real(hwnd, hdc, flags) };
    if out.as_bool() {
        printwindow_composite(hwnd, hdc);
    }
    out
}

/// Shared body of `BitBlt`/`StretchBlt`.  `stretch` is the source size when the two rectangles
/// differ; the HUD is scaled along with the captured image.
#[allow(clippy::too_many_arguments)]
fn gdi_composite(dest: HDC, src: HDC, x: i32, y: i32, cx: i32, cy: i32, sx: i32, sy: i32, stretch: Option<(i32, i32)>) {
    let Some(_guard) = enter() else { return };
    let result = catch_unwind(AssertUnwindSafe(|| {
        if cx <= 0 || cy <= 0 || !composite::is_memory_dc(dest) {
            return;
        }
        let Some(snap) = shared() else { return };
        if !throttled() {
            let Some(dest_origin) = composite::dc_origin(dest) else { return };
            let Some(src_origin) = composite::dc_origin(src) else { return };
            let dest_rect = Rect { x: dest_origin.x + x, y: dest_origin.y + y, w: cx, h: cy };
            let (src_w, src_h) = stretch.unwrap_or((cx, cy));
            let src_rect = Rect { x: src_origin.x + sx, y: src_origin.y + sy, w: src_w, h: src_h };
            let Some(mapping) = composite::map(snap.rect(), snap.frame_size(), src_rect, dest_rect) else { return };
            let Some(frame) = composite::hud() else { return };
            composite::paint_dc(dest, &mapping, &frame);
        }
    }));
    if result.is_err() {
        shared::fault();
    }
}

fn printwindow_composite(target: HWND, hdc: HDC) {
    let Some(_guard) = enter() else { return };
    let result = catch_unwind(AssertUnwindSafe(|| {
        if !composite::is_memory_dc(hdc) {
            return;
        }
        let Some(snap) = shared() else { return };
        if !throttled() {
            let mut window = RECT::default();
            // SAFETY: plain Win32 query on a window this process may capture (same user).
            if unsafe { GetWindowRect(target, &mut window) }.is_err() {
                return;
            }
            let w = window.right - window.left;
            let h = window.bottom - window.top;
            // `PrintWindow(overlay)` writes the window at (0,0) of the DC, so the HUD's screen rect has
            // to be re-based.  Foreign windows keep their screen coordinates.
            let screen = if snap.hwnd != 0 && target.0 as isize == snap.hwnd {
                Rect { x: 0, y: 0, w, h }
            } else {
                let origin = composite::dc_origin(hdc).unwrap_or_default();
                Rect { x: window.left + origin.x, y: window.top + origin.y, w, h }
            };
            let Some(mapping) = composite::map(snap.rect(), snap.frame_size(), screen, screen) else { return };
            let Some(frame) = composite::hud() else { return };
            composite::paint_dc(hdc, &mapping, &frame);
        }
    }));
    if result.is_err() {
        shared::fault();
    }
}

unsafe extern "system" fn duplicate_detour(this: *mut c_void, device: *mut c_void, out: *mut *mut c_void) -> HRESULT {
    let real = ORIG_DUPLICATE.load(Ordering::Acquire);
    if real.is_null() {
        return HRESULT(0x8000_4005u32 as i32); // E_FAIL
    }
    // SAFETY: MinHook's trampoline has the exact signature of `DuplicateOutput`.
    let real: DuplicateFn = unsafe { transmute(real) };
    let hr = unsafe { real(this, device, out) };
    if hr.is_err() || out.is_null() || unsafe { (*out).is_null() } {
        return hr;
    }
    let Some(_guard) = enter() else { return hr };
    let result = catch_unwind(AssertUnwindSafe(|| unsafe { on_duplicate(this, device, *out) }));
    if result.is_err() {
        shared::fault();
    }
    hr
}

unsafe fn on_duplicate(output: *mut c_void, device: *mut c_void, duplication: *mut c_void) {
    // SAFETY: borrowed COM pointers owned by the caller for the duration of the call.
    let Some(output1) = (unsafe { IDXGIOutput1::from_raw_borrowed(&output) }) else { return };
    let Ok(desc) = output1.cast::<IDXGIOutput>().and_then(|o| unsafe { o.GetDesc() }) else { return };
    let origin = (desc.DesktopCoordinates.left, desc.DesktopCoordinates.top);
    let rotated = desc.Rotation != DXGI_MODE_ROTATION_IDENTITY;
    let mut state = match dxgi().lock() {
        Ok(s) => s,
        Err(_) => return,
    };
    state.origin = origin;
    state.rotated = rotated;
    if let Some(unknown) = unsafe { IUnknown::from_raw_borrowed(&device) } {
        if let Ok(dev) = unknown.cast::<ID3D11Device>() {
            if let Ok(ctx) = unsafe { dev.GetImmediateContext() } {
                state.device.set(Some(dev));
                state.ctx.set(Some(ctx));
            }
        }
    }
    drop(state);
    if !unsafe { hook_acquire(duplication) } {
        shared::fault();
    }
}

unsafe extern "system" fn acquire_detour(
    duplication: *mut c_void,
    timeout: u32,
    info: *mut DXGI_OUTDUPL_FRAME_INFO,
    resource: *mut *mut c_void,
) -> HRESULT {
    let real = ORIG_ACQUIRE.load(Ordering::Acquire);
    if real.is_null() {
        return HRESULT(0x8000_4005u32 as i32);
    }
    // SAFETY: MinHook's trampoline has the exact signature of `AcquireNextFrame`.
    let real: AcquireFn = unsafe { transmute(real) };
    let hr = unsafe { real(duplication, timeout, info, resource) };
    if hr.is_err() || resource.is_null() || unsafe { (*resource).is_null() } {
        return hr;
    }
    let Some(_guard) = enter() else { return hr };
    let result = catch_unwind(AssertUnwindSafe(|| unsafe { composite_frame(info, resource) }));
    if result.is_err() {
        shared::fault();
    }
    hr
}

unsafe fn composite_frame(info: *mut DXGI_OUTDUPL_FRAME_INFO, resource: *mut *mut c_void) {
    // No new desktop content: the resource belongs to the previous frame and is already composited.
    if !info.is_null() && unsafe { (*info).LastPresentTime } == 0 && unsafe { (*info).AccumulatedFrames } == 0 {
        return;
    }
    let Some(snap) = shared() else { return };
    if throttled() {
        return;
    }
    let original = unsafe { *resource };
    let Some(res) = (unsafe { IDXGIResource::from_raw_borrowed(&original) }) else { return };
    let Ok(texture) = res.cast::<ID3D11Texture2D>() else { return };
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    // SAFETY: plain D3D11 query.
    unsafe { texture.GetDesc(&mut desc) };
    if desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM || desc.SampleDesc.Count != 1 {
        // HDR (FP16) and multisampled desktops are not byte-composable; leave the frame untouched.
        return;
    }
    let (ctx, staging, output, origin) = {
        let Ok(mut state) = dxgi().lock() else { return };
        if state.rotated {
            // Portrait/rotated outputs map the desktop image differently; skipping is safer than
            // compositing at the wrong coordinates.
            return;
        }
        if state.device.get().is_none() || state.ctx.get().is_none() {
            return;
        }
        if state.width != desc.Width || state.height != desc.Height || state.staging.get().is_none() || state.output.get().is_none() {
            let Some(device) = state.device.get() else { return };
            let staging = create_texture(device, &desc, D3D11_USAGE_STAGING, D3D11_CPU_ACCESS_READ.0 as u32, 0);
            let output = create_texture(
                device,
                &desc,
                D3D11_USAGE_DEFAULT,
                0,
                (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32,
            );
            let (Some(staging), Some(output)) = (staging, output) else { return };
            state.staging.set(Some(staging));
            state.output.set(Some(output));
            state.width = desc.Width;
            state.height = desc.Height;
        }
        let (Some(_device), Some(ctx), Some(staging), Some(output)) =
            (state.device.get(), state.ctx.get(), state.staging.get(), state.output.get())
        else {
            return;
        };
        (ctx.clone(), staging.clone(), output.clone(), state.origin)
    };
    // SAFETY: all objects belong to `device`; the staging copy matches the desktop texture exactly.
    unsafe {
        ctx.CopyResource(&staging, &texture);
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        if ctx.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped)).is_err() {
            return;
        }
        if !mapped.pData.is_null() && mapped.RowPitch >= desc.Width * 4 {
            let len = mapped.RowPitch as usize * desc.Height as usize;
            let dst = &mut *slice_from_raw_parts_mut(mapped.pData as *mut u8, len);
            let output_rect = Rect { x: origin.0, y: origin.1, w: desc.Width as i32, h: desc.Height as i32 };
            if let Some(mapping) = composite::map(snap.rect(), snap.frame_size(), output_rect, output_rect) {
                if let Some(frame) = composite::hud() {
                    composite::blend_buffer(dst, mapped.RowPitch as usize, desc.Height as i32, &mapping, &frame);
                }
            }
            // Upload the modified copy before unmapping: `mapped.pData` is invalid afterwards.
            ctx.UpdateSubresource(&output, 0, None, mapped.pData as *const c_void, mapped.RowPitch, 0);
        }
        ctx.Unmap(&staging, 0);
    }
    let Ok(ours) = output.cast::<IDXGIResource>() else { return };
    let raw = ours.as_raw();
    // Replace the acquired desktop image with the composited copy.  The ref held by `ours` is
    // transferred to the caller; the original frame's ref is released here.
    unsafe {
        *resource = raw;
        drop(IUnknown::from_raw(original));
        std::mem::forget(ours);
    }
}

unsafe fn create_texture(
    device: &ID3D11Device,
    desktop: &D3D11_TEXTURE2D_DESC,
    usage: windows::Win32::Graphics::Direct3D11::D3D11_USAGE,
    cpu: u32,
    bind: u32,
) -> Option<ID3D11Texture2D> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: desktop.Width,
        Height: desktop.Height,
        MipLevels: 1,
        ArraySize: 1,
        Format: desktop.Format,
        SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: usage,
        BindFlags: bind,
        CPUAccessFlags: cpu,
        MiscFlags: 0,
    };
    let mut texture: Option<ID3D11Texture2D> = None;
    // SAFETY: a plain texture creation on the live device.
    unsafe { device.CreateTexture2D(&desc, None, Some(&mut texture)).ok()? };
    texture
}

#[cfg(test)]
mod tests {
    #[test]
    fn duplicate_output_slot_is_twenty_two() {
        let slot = std::mem::offset_of!(windows::Win32::Graphics::Dxgi::IDXGIOutput1_Vtbl, DuplicateOutput)
            / std::mem::size_of::<usize>();
        assert_eq!(slot, 22);
    }

    #[test]
    fn acquire_next_frame_slot_is_eight() {
        let slot = std::mem::offset_of!(windows::Win32::Graphics::Dxgi::IDXGIOutputDuplication_Vtbl, AcquireNextFrame)
            / std::mem::size_of::<usize>();
        assert_eq!(slot, 8);
    }
}
