//! Shared-memory contract between the overlay and the capture-hook DLL (`docs/HOOK.md`).
//!
//! The app is the only writer.  The DLL maps the same pages read-only (geometry) or with a single
//! writable counter (faults), so no IPC, window messages or pipes are involved:
//!
//! * `Local\AegisDesk.Capture.v1` — seqlock-protected overlay rect, alpha and enable flag.
//! * `Local\AegisDesk.CaptureFaults.v1` — one interlocked counter incremented by a detour that
//!   panicked inside the injected process.
//!
//! The pages stay mapped for the lifetime of the app. `teardown()` only disables compositing: the
//! DLL may still be loaded in browser/recorder processes and must keep reading a valid page after a
//! session closes.  Re-creating the mapping on the next launch would leave those DLLs pointing at a
//! dead section.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};
use windows::core::HSTRING;
use windows::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows::Win32::System::Memory::{
    CreateFileMappingW, MapViewOfFile, UnmapViewOfFile, FILE_MAP_ALL_ACCESS, MEMORY_MAPPED_VIEW_ADDRESS, PAGE_READWRITE,
};
use windows::Win32::System::Threading::GetCurrentProcessId;

/// Geometry page name.  `Local\` scopes it to the interactive session.
pub const GEOMETRY_NAME: &str = "Local\\AegisDesk.Capture.v1";
/// Fault counter page name.
pub const FAULT_NAME: &str = "Local\\AegisDesk.CaptureFaults.v1";
/// "ADC1"
pub const MAGIC: u32 = 0x4144_4331;
const PAGE_BYTES: usize = 4096;

/// Mirror of the DLL-side `Shared` struct.  Keep `#[repr(C)]` and field order in sync with
/// `src-tauri/capture-hook/src/shared.rs`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct CaptureFrame {
    pub magic: u32,
    /// Seqlock: odd while the writer is mutating, even when stable.
    pub seq: u32,
    pub enabled: u32,
    pub pid: u32,
    /// Screen-space position and size in physical pixels.
    pub hwnd: i64,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub alpha: f32,
    pub reserved: [u32; 8],
}

#[repr(C)]
struct FaultPage {
    magic: u32,
    faults: AtomicU32,
}

impl FaultPage {
    fn faults(&self) -> u32 {
        self.faults.load(Ordering::Relaxed)
    }
}

struct Page {
    _mapping: HANDLE,
    view: MEMORY_MAPPED_VIEW_ADDRESS,
    _fault_mapping: HANDLE,
    faults: MEMORY_MAPPED_VIEW_ADDRESS,
}

// The raw pointers are process-owned mappings; access is serialized by PAGE's mutex.
unsafe impl Send for Page {}

static PAGE: OnceLock<Mutex<Option<Page>>> = OnceLock::new();

fn slot() -> &'static Mutex<Option<Page>> {
    PAGE.get_or_init(|| Mutex::new(None))
}

fn wide(name: &str) -> HSTRING {
    HSTRING::from(name)
}

fn open_page(name: &str) -> Option<(HANDLE, MEMORY_MAPPED_VIEW_ADDRESS)> {
    let name = wide(name);
    // SAFETY: plain Win32 mapping creation.  The page stays alive until process exit.
    unsafe {
        let mapping = CreateFileMappingW(INVALID_HANDLE_VALUE, None, PAGE_READWRITE, 0, PAGE_BYTES as u32, &name).ok()?;
        let view = MapViewOfFile(mapping, FILE_MAP_ALL_ACCESS, 0, 0, PAGE_BYTES);
        if view.Value.is_null() {
            let _ = CloseHandle(mapping);
            return None;
        }
        Some((mapping, view))
    }
}

/// Create the pages on first use.  Called from `set_live(true)` before the DLL is injected.
fn ensure_page() -> bool {
    let mut guard = match slot().lock() {
        Ok(g) => g,
        Err(_) => return false,
    };
    if guard.is_some() {
        return true;
    }
    let Some((mapping, view)) = open_page(GEOMETRY_NAME) else {
        tracing::warn!("capture: could not create geometry shared page");
        return false;
    };
    let Some((fault_mapping, faults)) = open_page(FAULT_NAME) else {
        tracing::warn!("capture: could not create fault shared page");
        // SAFETY: the geometry mapping is still owned by this process.
        unsafe {
            let _ = UnmapViewOfFile(view);
            let _ = CloseHandle(mapping);
        }
        return false;
    };
    // SAFETY: both views are at least PAGE_BYTES long.
    unsafe {
        let frame = view.Value as *mut CaptureFrame;
        std::ptr::write_bytes(frame as *mut u8, 0, std::mem::size_of::<CaptureFrame>());
        (*frame).magic = MAGIC;
        (*frame).pid = GetCurrentProcessId();
        let fp = faults.Value as *mut FaultPage;
        std::ptr::write_bytes(fp as *mut u8, 0, std::mem::size_of::<FaultPage>());
        (*fp).magic = MAGIC;
    }
    *guard = Some(Page { _mapping: mapping, view, _fault_mapping: fault_mapping, faults });
    true
}

/// Mutate the frame under the seqlock.  The DLL retries while `seq` is odd or changes.
fn update(f: impl FnOnce(&mut CaptureFrame)) {
    if !ensure_page() {
        return;
    }
    let guard = match slot().lock() {
        Ok(g) => g,
        Err(_) => return,
    };
    let Some(page) = guard.as_ref() else { return };
    // SAFETY: the mapping is alive and exclusively written by the app.
    unsafe {
        let frame = &mut *(page.view.Value as *mut CaptureFrame);
        let seq = frame.seq.wrapping_add(1);
        frame.seq = seq | 1;
        f(frame);
        frame.seq = (seq | 1).wrapping_add(1);
    }
}

/// Publish the overlay's physical screen rect, HWND and opacity.  Called on window move/resize and
/// after opacity changes; cheap enough for the window-event thread.
pub fn publish(hwnd: isize, x: i32, y: i32, w: i32, h: i32, alpha: f32) {
    update(|f| {
        f.hwnd = hwnd as i64;
        f.x = x;
        f.y = y;
        f.w = w.max(0);
        f.h = h.max(0);
        f.alpha = alpha.clamp(0.0, 1.0);
    });
}

/// Enable/disable compositing in every injected process.  The page itself is created here.
pub fn set_live(on: bool) {
    update(|f| f.enabled = u32::from(on));
}

pub fn set_alpha(alpha: f32) {
    update(|f| f.alpha = alpha.clamp(0.0, 1.0));
}

/// Stop compositing without unmapping: injected DLLs keep reading the same page across sessions.
pub fn teardown() {
    update(|f| {
        f.enabled = 0;
        f.hwnd = 0;
        f.x = 0;
        f.y = 0;
        f.w = 0;
        f.h = 0;
    });
}

/// Panics observed inside the injected detours.
pub fn faults() -> u32 {
    let guard = match slot().lock() {
        Ok(g) => g,
        Err(_) => return 0,
    };
    match guard.as_ref() {
        // SAFETY: the fault view is alive for the lifetime of the page.
        Some(p) => unsafe { (*(p.faults.Value as *const FaultPage)).faults() },
        None => 0,
    }
}

/// True when the geometry page exists (used to gate `dll_present` reporting).
pub fn is_initialized() -> bool {
    slot().lock().map(|g| g.is_some()).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_is_stable_across_the_abi() {
        // The DLL asserts the same size at load time; keep this honest in CI.
        // 4 u32s + i64 + 4 i32s + f32 + 8 u32s, rounded to the i64 alignment.
        assert_eq!(std::mem::size_of::<CaptureFrame>(), 80);
        assert!(std::mem::size_of::<CaptureFrame>() <= PAGE_BYTES);
    }

    #[test]
    fn teardown_without_a_page_is_harmless() {
        teardown();
        assert_eq!(faults(), 0);
    }
}
