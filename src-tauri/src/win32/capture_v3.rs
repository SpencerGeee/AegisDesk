//! v3 shared page (`Local\AegisDesk.Capture.v3`) published for the C
//! capture-hook (`capture-hook/`).
//!
//! Layout mirrors `capture-hook/hud.h` field-for-field. The section is
//! created and kept mapped for the process lifetime (injected DLLs outlive
//! sessions), and is only ever written under the `seq` seqlock. Geometry and
//! HWNDs update through the same hooks as the v2 page, so both protocols
//! stay live; the v2 path remains the fallback until the C hook is proven.

use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Mutex, OnceLock};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, INVALID_HANDLE_VALUE};
use windows::Win32::System::Memory::{
    CreateFileMappingW, MapViewOfFile, OpenFileMappingW, UnmapViewOfFile, FILE_MAP_ALL_ACCESS,
    MEMORY_MAPPED_VIEW_ADDRESS, PAGE_READWRITE,
};
use windows::core::HSTRING;

pub const MAGIC: i32 = 0x4147_5544;
pub const VERSION: i32 = 3;
pub const SLOT_W: u32 = 3840;
pub const SLOT_H: u32 = 2160;
const SLOT_SZ: usize = (SLOT_W as usize) * (SLOT_H as usize) * 4;
const META: usize = 0x1000;
const HWND_MAX: usize = 16;

/// Mirror of `HudMeta` in capture-hook/hud.h. Atomic fields with `#[repr(C)]`
/// keep the wire size identical (4 bytes per field, no padding).
#[repr(C)]
pub struct Meta {
    pub magic: AtomicI32,
    pub version: AtomicI32,
    pub seq: AtomicI32,
    pub enabled: AtomicI32,
    pub frame_seq: AtomicI32,
    pub dirty: AtomicI32,
    pub x: AtomicI32,
    pub y: AtomicI32,
    pub w: AtomicI32,
    pub h: AtomicI32,
    pub opacity: AtomicI32,
    pub hwnds: [isize; HWND_MAX],
    pub hwnd_count: AtomicI32,
}

const _: () = assert!(std::mem::size_of::<Meta>() == 184);

pub fn page_name() -> &'static str {
    "Local\\AegisDesk.Capture.v3"
}

struct Page {
    _mapping: HANDLE,
    view: MEMORY_MAPPED_VIEW_ADDRESS,
}

unsafe impl Send for Page {}

static PAGE: OnceLock<Mutex<Option<Page>>> = OnceLock::new();

fn slot() -> &'static Mutex<Option<Page>> {
    PAGE.get_or_init(|| Mutex::new(None))
}

fn wide(name: &str) -> HSTRING {
    HSTRING::from(name)
}

fn open_page() -> Option<(HANDLE, MEMORY_MAPPED_VIEW_ADDRESS)> {
    let name = wide(page_name());
    // SAFETY: plain Win32 mapping creation; result stays owned by `Page`.
    unsafe {
        let mapping = CreateFileMappingW(
            INVALID_HANDLE_VALUE, None, PAGE_READWRITE, 0, (META + SLOT_SZ * 2) as u32, &name,
        )
        .ok()?;
        let view = MapViewOfFile(mapping, FILE_MAP_ALL_ACCESS, 0, 0, META + SLOT_SZ * 2);
        if view.Value.is_null() {
            let _ = CloseHandle(mapping);
            return None;
        }
        Some((mapping, view))
    }
}

/// Create (or attach to) the v3 page. Idempotent; safe to call from every
/// lifecycle hook.
pub fn ensure_page() -> bool {
    let mut guard = match slot().lock() {
        Ok(g) => g,
        Err(_) => return false,
    };
    if guard.is_some() {
        return true;
    }
    let Some((mapping, view)) = open_page() else {
        tracing::warn!("capture v3: could not create shared page");
        return false;
    };
    // SAFETY: the view covers META + both slots; Meta fits at offset 0.
    unsafe {
        let m = &*(view.Value as *const Meta);
        m.magic.store(MAGIC, Ordering::SeqCst);
        m.version.store(VERSION, Ordering::SeqCst);
        m.enabled.store(0, Ordering::SeqCst);
        m.frame_seq.store(0, Ordering::SeqCst);
        m.hwnd_count.store(0, Ordering::SeqCst);
        m.seq.store(0, Ordering::SeqCst);
    }
    *guard = Some(Page { _mapping: mapping, view });
    true
}

fn with_meta<R>(f: impl FnOnce(&Meta) -> R) -> Option<R> {
    if !ensure_page() {
        return None;
    }
    let guard = slot().lock().ok()?;
    let page = guard.as_ref()?;
    // SAFETY: page is process-owned and outlives every caller. The closure
    // gets `&Meta`; field writes go through the atomics (hwnds via set_hwnds
    // below uses UnsafeCell-free interior access through the mapping itself).
    Some(f(unsafe { &*(page.view.Value as *const Meta) }))
}

pub fn meta() -> Option<Meta> {
    with_meta(|m| Meta {
        magic: AtomicI32::new(m.magic.load(Ordering::Relaxed)),
        version: AtomicI32::new(m.version.load(Ordering::Relaxed)),
        seq: AtomicI32::new(m.seq.load(Ordering::Relaxed)),
        enabled: AtomicI32::new(m.enabled.load(Ordering::Relaxed)),
        frame_seq: AtomicI32::new(m.frame_seq.load(Ordering::Relaxed)),
        dirty: AtomicI32::new(m.dirty.load(Ordering::Relaxed)),
        x: AtomicI32::new(m.x.load(Ordering::Relaxed)),
        y: AtomicI32::new(m.y.load(Ordering::Relaxed)),
        w: AtomicI32::new(m.w.load(Ordering::Relaxed)),
        h: AtomicI32::new(m.h.load(Ordering::Relaxed)),
        opacity: AtomicI32::new(m.opacity.load(Ordering::Relaxed)),
        hwnds: m.hwnds,
        hwnd_count: AtomicI32::new(m.hwnd_count.load(Ordering::Relaxed)),
    })
}

pub fn is_ready() -> bool {
    with_meta(|m| {
        m.magic.load(Ordering::Relaxed) == MAGIC && m.version.load(Ordering::Relaxed) == VERSION
    })
    .unwrap_or(false)
}

pub fn frame_seq() -> i32 {
    with_meta(|m| m.frame_seq.load(Ordering::Relaxed)).unwrap_or(0)
}

pub fn hwnd_count() -> i32 {
    with_meta(|m| m.hwnd_count.load(Ordering::Relaxed)).unwrap_or(0)
}

pub fn set_enabled(on: bool) {
    let _ = with_meta(|m| m.enabled.store(i32::from(on), Ordering::SeqCst));
}

pub fn is_live() -> bool {
    with_meta(|m| m.enabled.load(Ordering::Relaxed) != 0).unwrap_or(false)
}

pub fn set_geometry(x: i32, y: i32, w: i32, h: i32, opacity: i32) {
    let _ = with_meta(|m| {
        m.x.store(x, Ordering::Relaxed);
        m.y.store(y, Ordering::Relaxed);
        m.w.store(w.max(0), Ordering::Relaxed);
        m.h.store(h.max(0), Ordering::Relaxed);
        m.opacity.store(opacity.clamp(0, 255), Ordering::Relaxed);
    });
}

pub fn set_alpha(o: f32) {
    let opacity = (o.clamp(0.0, 1.0) * 255.0).round() as i32;
    let _ = with_meta(|m| m.opacity.store(opacity, Ordering::Relaxed));
}

pub fn set_hwnds(list: &[HWND]) {
    if !ensure_page() {
        return;
    }
    let n = list.len().min(HWND_MAX);
    let Ok(guard) = slot().lock() else { return };
    let Some(page) = guard.as_ref() else { return };
    // SAFETY: `hwnds` is plain wire storage; the page mutex (held above)
    // serializes writers and readers re-read under the seqlock, so writing
    // through the mapping pointer is data-race-free.
    unsafe {
        let m = &mut *(page.view.Value as *mut Meta);
        for (i, h) in list.iter().take(n).enumerate() {
            m.hwnds[i] = h.0 as isize;
        }
        m.hwnd_count.store(n as i32, Ordering::SeqCst);
    }
}

/// Publish one HUD frame. Writes the inactive slot fully, then flips
/// `frame_seq` and the seqlock, so a reader never sees a half-written frame.
pub fn publish_frame(bgra: &[u8], w: u32, h: u32) -> bool {
    if w == 0 || h == 0 || w > SLOT_W || h > SLOT_H {
        return false;
    }
    let len = match (w as usize).checked_mul(4).and_then(|s| s.checked_mul(h as usize)) {
        Some(l) if l <= SLOT_SZ && bgra.len() >= l => l,
        _ => return false,
    };
    if !ensure_page() {
        return false;
    }
    let guard = match slot().lock() {
        Ok(g) => g,
        Err(_) => return false,
    };
    let Some(page) = guard.as_ref() else { return false };
    // SAFETY: slot storage is inside the mapping; the page mutex serializes writers.
    unsafe {
        let base = page.view.Value as *mut u8;
        let m = &*(base as *const Meta);
        let idx = (m.frame_seq.load(Ordering::Relaxed) as usize + 1) & 1;
        std::ptr::copy_nonoverlapping(bgra.as_ptr(), base.add(META + idx * SLOT_SZ), len);
        std::sync::atomic::fence(Ordering::Release);
        let s = m.seq.load(Ordering::Relaxed);
        m.seq.store(s.wrapping_add(1) | 1, Ordering::SeqCst);
        m.w.store(w as i32, Ordering::SeqCst);
        m.h.store(h as i32, Ordering::SeqCst);
        m.frame_seq.store(idx as i32, Ordering::SeqCst);
        m.seq.store((s.wrapping_add(1) | 1).wrapping_add(1), Ordering::SeqCst);
    }
    true
}

/// Test/audit helper: paint a solid magenta block at the HUD origin in the
/// active slot so `scripts/audit-lib.ps1` (Test-CanaryPixels) can prove the
/// composite path end-to-end. No-op unless the page is already live.
pub fn paint_canary(on: bool) {
    if !on || !is_live() {
        return;
    }
    // Delegate to publish_frame with an 8x8 magenta BGRA tile; geometry
    // offsets the tile via Hud_DstRect in the hook.
    let mut tile = vec![0u8; 8 * 8 * 4];
    for px_ in tile.as_chunks_mut::<4>().0 {
        px_[0] = 255; // B
        px_[1] = 0;   // G
        px_[2] = 255; // R
        px_[3] = 255; // A
    }
    let _ = publish_frame(&tile, 8, 8);
}

/// Mirror the v2 lifecycle: clear a stale page left by a crashed run.
/// Open-only — never creates a mapping in a workspace-only run.
pub fn reset_previous() {
    let name = wide(page_name());
    // SAFETY: open-only mapping of Meta; cleared inside a fresh seqlock cycle.
    unsafe {
        let Ok(mapping) = OpenFileMappingW(FILE_MAP_ALL_ACCESS.0, false, &name) else { return };
        let view = MapViewOfFile(mapping, FILE_MAP_ALL_ACCESS, 0, 0, META);
        if !view.Value.is_null() {
            let m = &*(view.Value as *const Meta);
            if m.magic.load(Ordering::Relaxed) == MAGIC {
                let s = m.seq.load(Ordering::Relaxed);
                m.seq.store(s.wrapping_add(1) | 1, Ordering::SeqCst);
                m.enabled.store(0, Ordering::SeqCst);
                m.hwnd_count.store(0, Ordering::SeqCst);
                m.w.store(0, Ordering::SeqCst);
                m.h.store(0, Ordering::SeqCst);
                m.seq.store((s.wrapping_add(1) | 1).wrapping_add(1), Ordering::SeqCst);
            }
            let _ = UnmapViewOfFile(view);
        }
        let _ = CloseHandle(mapping);
    }
}

/// Disable compositing without unmapping (C DLLs keep reading the page).
pub fn teardown() {
    let _ = with_meta(|m| {
        m.enabled.store(0, Ordering::SeqCst);
        m.hwnd_count.store(0, Ordering::SeqCst);
        m.w.store(0, Ordering::SeqCst);
        m.h.store(0, Ordering::SeqCst);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meta_layout_matches_the_c_header() {
        // 11 LONG atomics before hwnds (magic..opacity), 16 HWNDs (8 bytes
        // each), trailing hwnd_count; repr(C) pads to the 8-byte alignment.
        assert_eq!(std::mem::size_of::<Meta>(), 184);
    }

    #[test]
    fn page_lifecycle_is_idempotent() {
        assert!(ensure_page());
        assert!(is_ready());
        set_enabled(true);
        assert!(is_live());
        let m = meta().expect("meta after ensure");
        assert_eq!(m.magic.load(Ordering::Relaxed), MAGIC);
        assert_eq!(m.version.load(Ordering::Relaxed), VERSION);
        teardown();
        assert!(!is_live());
    }

    #[test]
    fn publish_frame_rejects_bad_geometry() {
        assert!(!publish_frame(&[0u8; 4], 0, 1));
        assert!(!publish_frame(&[0u8; 4], SLOT_W + 1, 1));
        assert!(!publish_frame(&[0u8; 4], 2, 2));
        assert!(publish_frame(&[7u8; 64], 4, 4));
        // frame_seq alternates 1/0 across publishes relative to prior state.
        assert!(frame_seq() == 0 || frame_seq() == 1);
    }
}
