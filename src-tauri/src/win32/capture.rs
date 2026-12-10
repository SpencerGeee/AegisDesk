//! Shared-memory contract between the overlay and the capture-hook DLL (`docs/HOOK.md`).
//!
//! The app is the only writer.  The DLL maps the same section read-only (header and frame slots) or
//! with a single writable counter (faults), so no IPC, window messages or pipes are involved:
//!
//! * `Local\<ns>.cap.v2` — seqlock-protected geometry plus two BGRA frame slots (`<ns>` from
//!   `identity`).  The app renders the HUD with WebView2 `CapturePreview` (which ignores display
//!   affinity) and publishes the pixels here; the DLL never calls `PrintWindow` on the excluded
//!   overlay itself.  The DLL discovers the section by enumerating `Local\` for `*.cap.v2` and
//!   validating `MAGIC` + `reserved[0]` (the namespace hash), since a manual-mapped DLL cannot
//!   know the seeded namespace a priori.
//! * `Local\<ns>.capfaults.v2` — one interlocked counter incremented by a detour that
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
    CreateFileMappingW, MapViewOfFile, OpenFileMappingW, UnmapViewOfFile, FILE_MAP_ALL_ACCESS,
    MEMORY_MAPPED_VIEW_ADDRESS, PAGE_READWRITE,
};
use windows::Win32::System::Threading::GetCurrentProcessId;

/// Geometry/frame page name.  `Local\` scopes it to the interactive session; the
/// namespace segment comes from `identity` (configurable, seeded per install).
pub fn page_name() -> String {
    crate::identity::object("cap")
}
/// Fault counter page name.
pub fn fault_page_name() -> String {
    crate::identity::object("capfaults")
}

/// FNV-1a of the geometry page name, recorded in `CaptureFrame.reserved[0]` so a
/// reader (the hook DLL, which discovers the section by enumerating `Local\`) can
/// confirm it found *this* namespace's page rather than a stale/foreign section.
fn namespace_hash() -> u32 {
    let mut h: u32 = 0x811C_9DC5;
    for b in page_name().as_bytes() {
        h ^= *b as u32;
        h = h.wrapping_mul(0x0100_0193);
    }
    h
}

static IMAGE_BASES: OnceLock<std::sync::Mutex<std::collections::HashMap<u32, usize>>> = OnceLock::new();

fn image_bases() -> &'static std::sync::Mutex<std::collections::HashMap<u32, usize>> {
    IMAGE_BASES.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

pub fn note_image_base(pid: u32, base: usize) {
    if let Ok(mut g) = image_bases().lock() {
        g.insert(pid, base);
    }
}

pub fn image_base(pid: u32) -> Option<usize> {
    image_bases().lock().ok().and_then(|g| g.get(&pid).copied())
}
/// "ADC2"
pub const MAGIC: u32 = 0x4144_4332;
const PAGE_BYTES_HEADER: usize = 4096;

/// Maximum frame the publisher accepts.  The overlay is a compact HUD (560 logical px wide), so
/// 3072 physical px covers 300 % scaling with room for a tall answer card.  Larger frames are
/// rejected rather than silently cropped.
pub const MAX_FRAME_W: u32 = 3072;
pub const MAX_FRAME_H: u32 = 3072;
pub const MAX_FRAME_BYTES: usize = (MAX_FRAME_W as usize) * (MAX_FRAME_H as usize) * 4;
/// Double buffered: the writer fills the inactive slot, then flips `frame_slot` under the seqlock.
pub const FRAME_SLOTS: usize = 2;
pub const FRAME_OFFSET: usize = PAGE_BYTES_HEADER;
pub const PAGE_BYTES: usize = FRAME_OFFSET + FRAME_SLOTS * MAX_FRAME_BYTES;

/// Mirror of the DLL-side `CaptureFrame`.  Keep `#[repr(C)]` and field order in sync with
/// `src-tauri/capture-hook/src/shared.rs`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct CaptureFrame {
    pub magic: u32,
    /// Seqlock: odd while the writer is mutating the header, even when stable.
    pub seq: u32,
    pub enabled: u32,
    pub pid: u32,
    /// Overlay top-level HWND.  Only used to re-base `PrintWindow` self-captures.
    pub hwnd: i64,
    /// Screen-space position and size of the HUD viewport in physical pixels.
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    /// HUD opacity metadata; the CSS opacity is already baked into the published pixels.
    pub alpha: f32,
    /// Increments for every published frame.
    pub frame_seq: u32,
    /// Pixel dimensions of the frame in slot `frame_slot`.
    pub frame_w: u32,
    pub frame_h: u32,
    /// Bytes per row (`frame_w * 4`).
    pub frame_stride: u32,
    /// Payload length (`frame_stride * frame_h`).
    pub frame_len: u32,
    pub frame_slot: u32,
    /// Bit 0: straight (non-premultiplied) BGRA.  Always set by this publisher.
    pub frame_flags: u32,
    pub reserved: [u32; 2],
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

fn open_page(name: &str, bytes: usize) -> Option<(HANDLE, MEMORY_MAPPED_VIEW_ADDRESS)> {
    let name = wide(name);
    // SAFETY: plain Win32 mapping creation.  The page stays alive until process exit.
    unsafe {
        let mapping = CreateFileMappingW(INVALID_HANDLE_VALUE, None, PAGE_READWRITE, 0, bytes as u32, &name).ok()?;
        let view = MapViewOfFile(mapping, FILE_MAP_ALL_ACCESS, 0, 0, bytes);
        if view.Value.is_null() {
            let _ = CloseHandle(mapping);
            return None;
        }
        Some((mapping, view))
    }
}

/// Create the pages on first use.  Called before the DLL is injected.
fn ensure_page() -> bool {
    let mut guard = match slot().lock() {
        Ok(g) => g,
        Err(_) => return false,
    };
    if guard.is_some() {
        return true;
    }
    let Some((mapping, view)) = open_page(&page_name(), PAGE_BYTES) else {
        tracing::warn!("capture: could not create geometry shared page");
        return false;
    };
    let Some((fault_mapping, faults)) = open_page(&fault_page_name(), PAGE_BYTES_HEADER) else {
        tracing::warn!("capture: could not create fault shared page");
        // SAFETY: the geometry mapping is still owned by this process.
        unsafe {
            let _ = UnmapViewOfFile(view);
            let _ = CloseHandle(mapping);
        }
        return false;
    };
    // SAFETY: both views are at least PAGE_BYTES_HEADER long.
    unsafe {
        let frame = view.Value as *mut CaptureFrame;
        std::ptr::write_bytes(frame as *mut u8, 0, std::mem::size_of::<CaptureFrame>());
        (*frame).magic = MAGIC;
        (*frame).pid = GetCurrentProcessId();
        (*frame).reserved[0] = namespace_hash();
        let fp = faults.Value as *mut FaultPage;
        std::ptr::write_bytes(fp as *mut u8, 0, std::mem::size_of::<FaultPage>());
        (*fp).magic = MAGIC;
    }
    *guard = Some(Page { _mapping: mapping, view, _fault_mapping: fault_mapping, faults });
    true
}

/// Mutate the header under the seqlock.  The DLL retries while `seq` is odd or changes.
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

/// Publish the HUD viewport's physical screen rect and opacity.  Called on window move/resize and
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
    // Mirror to the v3 page (C capture-hook). Opacity is 0..255 on the wire;
    // HUD pixels already carry CSS opacity, so this is a secondary multiplier.
    let opacity = (alpha.clamp(0.0, 1.0) * 255.0).round() as i32;
    super::capture_v3::set_geometry(x, y, w, h, opacity);
    super::capture_v3::set_hwnds(&[super::stealth::hwnd(hwnd)]);
}

/// Enable/disable compositing in every injected process.  The page itself is created here.
pub fn set_live(on: bool) {
    update(|f| f.enabled = u32::from(on));
    super::capture_v3::set_enabled(on);
    if on {
        super::capture_v3::set_hwnds(
            &super::stealth::tracked_hwnds()
                .iter()
                .map(|&r| super::stealth::hwnd(r))
                .collect::<Vec<_>>(),
        );
    }
}

pub fn is_live() -> bool {
    let guard = match slot().lock() {
        Ok(g) => g,
        Err(_) => return false,
    };
    match guard.as_ref() {
        // SAFETY: the header is alive for the lifetime of the page.
        Some(p) => unsafe { (*(p.view.Value as *const CaptureFrame)).enabled != 0 },
        None => false,
    }
}

pub fn set_alpha(alpha: f32) {
    update(|f| f.alpha = alpha.clamp(0.0, 1.0));
    super::capture_v3::set_alpha(alpha);
}

/// Publish one HUD frame as straight BGRA, top-down, tightly packed.  Writes the inactive slot and
/// only then flips `frame_slot` under the seqlock, so a DLL read never sees a half-written frame.
/// Returns false when the frame is empty, too large, or the page could not be created.
pub fn publish_frame(pixels: &[u8], w: u32, h: u32) -> bool {
    if w == 0 || h == 0 || w > MAX_FRAME_W || h > MAX_FRAME_H {
        return false;
    }
    let stride = match w.checked_mul(4) {
        Some(s) => s as usize,
        None => return false,
    };
    let len = match stride.checked_mul(h as usize) {
        Some(l) if l <= MAX_FRAME_BYTES => l,
        _ => return false,
    };
    if pixels.len() < len {
        return false;
    }
    if !ensure_page() {
        return false;
    }
    let guard = match slot().lock() {
        Ok(g) => g,
        Err(_) => return false,
    };
    let Some(page) = guard.as_ref() else { return false };
    // SAFETY: the mapping owns both slots and the app is the only writer.
    unsafe {
        let frame = &mut *(page.view.Value as *mut CaptureFrame);
        let next_slot = 1 - (frame.frame_slot as usize & 1);
        let base = (page.view.Value as *mut u8).add(FRAME_OFFSET + next_slot * MAX_FRAME_BYTES);
        std::ptr::copy_nonoverlapping(pixels.as_ptr(), base, len);
        // Publish the pixels before the header flip becomes visible to readers.
        std::sync::atomic::fence(Ordering::Release);
        let seq = frame.seq.wrapping_add(1);
        frame.seq = seq | 1;
        frame.frame_seq = frame.frame_seq.wrapping_add(1);
        frame.frame_w = w;
        frame.frame_h = h;
        frame.frame_stride = stride as u32;
        frame.frame_len = len as u32;
        frame.frame_slot = next_slot as u32;
        frame.frame_flags = 1;
        frame.seq = (seq | 1).wrapping_add(1);
    }
    // Dual-publish to the v3 page (C hook). The v3 slot is larger (3840×2160)
    // than the v2 limit (3072×3072 is a subset on width, not height), so guard
    // on the v3 limits here; oversize frames simply composite in v2 only.
    if w <= super::capture_v3::SLOT_W && h <= super::capture_v3::SLOT_H {
        super::capture_v3::publish_frame(pixels, w, h);
    }
    true
}

/// Count an app-side capture failure in the same counter the DLL uses for detour faults.
pub fn fault() {
    let guard = match slot().lock() {
        Ok(g) => g,
        Err(_) => return,
    };
    if let Some(p) = guard.as_ref() {
        // SAFETY: the fault view is alive for the lifetime of the page.
        unsafe { (*(p.faults.Value as *const FaultPage)).faults.fetch_add(1, Ordering::Relaxed) };
    }
}

/// Disable compositing on a page left behind by a previous process.  Opens the section only if it
/// already exists, so a workspace-only run does not allocate a 75 MB mapping.  Injected DLLs
/// outlive the app; without this, a crash while live would leave them painting a stale HUD.
pub fn reset_previous() {
    let name = HSTRING::from(page_name());
    // SAFETY: open-only; a missing section is a no-op.  Only the header is mapped and written, and
    // no publisher is running while the app is starting.
    unsafe {
        let Ok(mapping) = OpenFileMappingW(FILE_MAP_ALL_ACCESS.0, false, &name) else { return };
        let view = MapViewOfFile(mapping, FILE_MAP_ALL_ACCESS, 0, 0, PAGE_BYTES_HEADER);
        if !view.Value.is_null() {
            let frame = view.Value as *mut CaptureFrame;
            if (*frame).magic == MAGIC {
                // A crash inside `update` can leave `seq` odd, so every DLL snapshot spins out and
                // fails.  Clear the header inside a fresh seqlock cycle so readers see a consistent,
                // disabled page.
                let seq = (*frame).seq.wrapping_add(1);
                (*frame).seq = seq | 1;
                // Stop compositing before clearing the geometry the DLL would use.
                (*frame).enabled = 0;
                (*frame).frame_len = 0;
                (*frame).hwnd = 0;
                (*frame).x = 0;
                (*frame).y = 0;
                (*frame).w = 0;
                (*frame).h = 0;
                (*frame).seq = (seq | 1).wrapping_add(1);
            }
            let _ = UnmapViewOfFile(view);
        }
        let _ = CloseHandle(mapping);
    }
    super::capture_v3::reset_previous();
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
        f.frame_len = 0;
    });
    super::capture_v3::teardown();
}

/// Panics observed inside the injected detours plus app-side capture failures.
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

#[cfg(test)]
mod tests {
    use super::*;

    /// The v2 page is process-global mutable state: tests that publish to it,
    /// tear it down, or read its header back must not run concurrently, or a
    /// sibling test's publish/teardown lands between this test's publish and
    /// its assertions (observed flake: frame_len mismatch).
    static PAGE_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn page_lock() -> std::sync::MutexGuard<'static, ()> {
        PAGE_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    #[test]
    fn frame_is_stable_across_the_abi() {
        // The DLL asserts the same size at load time; keep this honest in CI.
        // magic + seq + enabled + pid + hwnd + rect + alpha + seven frame words + two reserved.
        assert_eq!(std::mem::size_of::<CaptureFrame>(), 80);
        assert!(std::mem::size_of::<CaptureFrame>() <= PAGE_BYTES_HEADER);
        assert_eq!(MAX_FRAME_BYTES, 3072 * 3072 * 4);
    }

    #[test]
    fn publish_frame_round_trips_the_active_slot() {
        let _g = page_lock();
        let pixels: Vec<u8> = (0..(4 * 4 * 4) as u8).collect();
        assert!(publish_frame(&pixels, 4, 4));
        let guard = slot().lock().unwrap();
        let page = guard.as_ref().expect("page created by publish_frame");
        // SAFETY: the page owns the header and both slots.
        unsafe {
            let frame = &*(page.view.Value as *const CaptureFrame);
            assert_eq!((frame.frame_w, frame.frame_h), (4, 4));
            assert_eq!(frame.frame_stride, 16);
            assert_eq!(frame.frame_len, 64);
            let slot = frame.frame_slot as usize;
            assert!(slot < FRAME_SLOTS);
            let base = (page.view.Value as *const u8).add(FRAME_OFFSET + slot * MAX_FRAME_BYTES);
            let stored = std::slice::from_raw_parts(base, 64);
            assert_eq!(stored, pixels.as_slice());
        }
    }

    #[test]
    fn publish_frame_rejects_oversize_and_short_input() {
        let _g = page_lock();
        assert!(!publish_frame(&[], 0, 1));
        assert!(!publish_frame(&[0; 4], MAX_FRAME_W + 1, 1));
        assert!(!publish_frame(&[0; 4], 2, 2));
    }

    #[test]
    fn teardown_without_a_page_is_harmless() {
        let _g = page_lock();
        teardown();
        let _ = faults();
    }
}
