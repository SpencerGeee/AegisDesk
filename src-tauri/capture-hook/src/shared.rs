//! Read-only view of the pages published by `src-tauri/src/win32/capture.rs`.
//!
//! The geometry page is opened read-only and maps the whole section: a small header followed by two
//! BGRA frame slots.  The fault page is the one writable word the DLL owns.  Nothing here allocates
//! on the render path until a composite actually needs pixels, and that copy happens at most once
//! per published frame because callers cache by `frame_seq`.

use std::ptr;
use std::sync::atomic::{fence, AtomicU32, Ordering};
use std::sync::OnceLock;

use windows::core::HSTRING;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Memory::{
    MapViewOfFile, OpenFileMappingW, FILE_MAP, FILE_MAP_READ, FILE_MAP_WRITE, MEMORY_MAPPED_VIEW_ADDRESS,
};

/// Must match `capture::MAGIC` in the app.
pub const MAGIC: u32 = 0x4144_4332;

const GEOMETRY_NAME: &str = "Local\\AegisDesk.Capture.v2";
const FAULT_NAME: &str = "Local\\AegisDesk.CaptureFaults.v2";

const FRAME_OFFSET: usize = 4096;
const MAX_FRAME_W: u32 = 3072;
const MAX_FRAME_H: u32 = 3072;
const MAX_FRAME_BYTES: usize = (MAX_FRAME_W as usize) * (MAX_FRAME_H as usize) * 4;
const FRAME_SLOTS: usize = 2;

/// Mirror of `capture::CaptureFrame`.  Field order and size are asserted below.
#[repr(C)]
struct CaptureFrame {
    magic: u32,
    seq: u32,
    enabled: u32,
    pid: u32,
    hwnd: i64,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    alpha: f32,
    frame_seq: u32,
    frame_w: u32,
    frame_h: u32,
    frame_stride: u32,
    frame_len: u32,
    frame_slot: u32,
    frame_flags: u32,
    reserved: [u32; 2],
}

/// Mirror of `capture::FaultPage`.  `faults` lives at offset 4 and is 4-byte aligned.
#[repr(C)]
struct FaultPage {
    magic: u32,
    faults: u32,
    reserved: [u32; 6],
}

const _: () = assert!(std::mem::size_of::<CaptureFrame>() == 80);
const _: () = assert!(std::mem::size_of::<FaultPage>() == 32);

#[derive(Debug, Clone, Copy)]
pub struct Snapshot {
    pub enabled: bool,
    pub hwnd: isize,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub frame_seq: u32,
    pub frame_w: u32,
    pub frame_h: u32,
    pub frame_stride: u32,
    pub frame_len: u32,
    pub frame_slot: u32,
    pub frame_flags: u32,
    /// Seqlock value this snapshot was taken at; used to detect a racing publish.
    seq: u32,
}

impl Snapshot {
    pub fn rect(&self) -> crate::composite::Rect {
        crate::composite::Rect { x: self.x, y: self.y, w: self.w, h: self.h }
    }

    pub fn frame_size(&self) -> (i32, i32) {
        (self.frame_w as i32, self.frame_h as i32)
    }

    pub fn has_frame(&self) -> bool {
        self.enabled
            && self.frame_len > 0
            && self.frame_w > 0
            && self.frame_h > 0
            && self.frame_w <= MAX_FRAME_W
            && self.frame_h <= MAX_FRAME_H
            && self.frame_stride >= self.frame_w * 4
            && self.frame_len as usize <= MAX_FRAME_BYTES
            && (self.frame_slot as usize) < FRAME_SLOTS
    }
}

/// A copied, tightly packed straight-BGRA frame.
pub struct FrameData {
    pub seq: u32,
    pub w: i32,
    pub h: i32,
    pub pixels: Vec<u8>,
}

struct Mapping {
    _mapping: HANDLE,
    view: MEMORY_MAPPED_VIEW_ADDRESS,
}

// Raw views are process-owned and only read after initialization.
unsafe impl Send for Mapping {}
unsafe impl Sync for Mapping {}

static GEOMETRY: OnceLock<Option<Mapping>> = OnceLock::new();
static FAULTS: OnceLock<Option<Mapping>> = OnceLock::new();

fn open(name: &str, access: FILE_MAP, bytes: usize) -> Option<Mapping> {
    let name = HSTRING::from(name);
    // SAFETY: plain Win32 mapping calls; the view is kept alive for the process lifetime.
    unsafe {
        let mapping = OpenFileMappingW(access.0, false, &name).ok()?;
        // A zero size maps the whole section, including both frame slots.
        let view = MapViewOfFile(mapping, access, 0, 0, bytes);
        if view.Value.is_null() {
            let _ = windows::Win32::Foundation::CloseHandle(mapping);
            return None;
        }
        Some(Mapping { _mapping: mapping, view })
    }
}

fn geometry() -> Option<&'static CaptureFrame> {
    let mapping = GEOMETRY.get_or_init(|| open(GEOMETRY_NAME, FILE_MAP_READ, 0)).as_ref()?;
    // SAFETY: the page is at least `size_of::<CaptureFrame>()` bytes and the magic is written by the app.
    let frame = unsafe { &*(mapping.view.Value as *const CaptureFrame) };
    if unsafe { ptr::read_volatile(&frame.magic) } != MAGIC {
        return None;
    }
    Some(frame)
}

/// Eagerly map the shared geometry view so detour paths never block on initial OpenFileMappingW.
pub fn init_view() -> bool {
    geometry().is_some()
}

/// Seqlock read of the header.  The writer flips `seq` odd while mutating, so a stable even value
/// means the fields are consistent.  Bounded retries: a capture call must never spin on a dead writer.
pub fn snapshot() -> Option<Snapshot> {
    let frame = geometry()?;
    for _ in 0..64 {
        // SAFETY: `frame` points at a live page owned by the app.
        unsafe {
            let s1 = ptr::read_volatile(&frame.seq);
            if s1 & 1 != 0 {
                std::hint::spin_loop();
                continue;
            }
            let enabled = ptr::read_volatile(&frame.enabled);
            let hwnd = ptr::read_volatile(&frame.hwnd);
            let x = ptr::read_volatile(&frame.x);
            let y = ptr::read_volatile(&frame.y);
            let w = ptr::read_volatile(&frame.w);
            let h = ptr::read_volatile(&frame.h);
            let frame_seq = ptr::read_volatile(&frame.frame_seq);
            let frame_w = ptr::read_volatile(&frame.frame_w);
            let frame_h = ptr::read_volatile(&frame.frame_h);
            let frame_stride = ptr::read_volatile(&frame.frame_stride);
            let frame_len = ptr::read_volatile(&frame.frame_len);
            let frame_slot = ptr::read_volatile(&frame.frame_slot);
            let frame_flags = ptr::read_volatile(&frame.frame_flags);
            fence(Ordering::Acquire);
            let s2 = ptr::read_volatile(&frame.seq);
            if s1 == s2 {
                return Some(Snapshot {
                    enabled: enabled != 0,
                    hwnd: hwnd as isize,
                    x,
                    y,
                    w,
                    h,
                    frame_seq,
                    frame_w,
                    frame_h,
                    frame_stride,
                    frame_len,
                    frame_slot,
                    frame_flags,
                    seq: s1,
                });
            }
        }
    }
    None
}

/// Validated header read with no pixel copy.  The compositor compares `frame_seq` against its cache
/// so a 60 fps capture path only pays for a copy when the HUD actually changed.
pub fn peek() -> Option<Snapshot> {
    let snap = snapshot()?;
    (snap.has_frame() && snap.frame_flags & 1 != 0).then_some(snap)
}

fn copy_frame(snap: &Snapshot) -> Option<FrameData> {
    let mapping = GEOMETRY.get()?.as_ref()?;
    let w = snap.frame_w as usize;
    let h = snap.frame_h as usize;
    let stride = snap.frame_stride as usize;
    let len = stride.checked_mul(h)?;
    if len > MAX_FRAME_BYTES || w == 0 || h == 0 || stride < w * 4 {
        return None;
    }
    let offset = FRAME_OFFSET + (snap.frame_slot as usize) * MAX_FRAME_BYTES;
    // SAFETY: validated slot/length; the view covers the whole section.
    let src = unsafe { std::slice::from_raw_parts((mapping.view.Value as *const u8).add(offset), len) };
    let mut pixels = Vec::with_capacity(w * h * 4);
    if stride == w * 4 {
        pixels.extend_from_slice(&src[..len]);
    } else {
        for row in src.chunks_exact(stride).take(h) {
            pixels.extend_from_slice(&row[..w * 4]);
        }
    }
    Some(FrameData { seq: snap.frame_seq, w: w as i32, h: h as i32, pixels })
}

/// Copy the newest complete frame, retrying when a publish raced the copy.
pub fn frame() -> Option<FrameData> {
    for _ in 0..8 {
        let before = snapshot()?;
        if !before.has_frame() || before.frame_flags & 1 == 0 {
            return None;
        }
        let data = copy_frame(&before)?;
        fence(Ordering::Acquire);
        let after = snapshot()?;
        if after.seq == before.seq && after.frame_seq == before.frame_seq {
            return Some(data);
        }
    }
    None
}

fn faults() -> Option<&'static AtomicU32> {
    let mapping = FAULTS.get_or_init(|| open(FAULT_NAME, FILE_MAP(FILE_MAP_READ.0 | FILE_MAP_WRITE.0), 4096)).as_ref()?;
    let page = mapping.view.Value as *const FaultPage;
    // SAFETY: aligned u32 at offset 4 of a page the app mapped PAGE_READWRITE.
    if unsafe { ptr::read_volatile(&(*page).magic) } != MAGIC {
        return None;
    }
    Some(unsafe { &*(ptr::addr_of!((*page).faults) as *const AtomicU32) })
}

/// Count a detour panic or a hook that could not be installed.  Best effort: a missing page means
/// the app is not running and there is nothing to report to.
pub fn fault() {
    if let Some(counter) = faults() {
        counter.fetch_add(1, Ordering::Relaxed);
    }
}

/// Blocks until the app has published its page.  The injector only fires after `set_live(true)`,
/// so this normally succeeds on the first attempt; the retry covers a restart race.
pub fn wait_ready(timeout: std::time::Duration) -> bool {
    let deadline = std::time::Instant::now() + timeout;
    while std::time::Instant::now() < deadline {
        if geometry().is_some() {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    geometry().is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_layout_matches_the_app() {
        assert_eq!(std::mem::size_of::<CaptureFrame>(), 80);
        assert_eq!(std::mem::size_of::<FaultPage>(), 32);
        assert_eq!(FRAME_SLOTS, 2);
        assert_eq!(FRAME_OFFSET % 8, 0);
    }

    #[test]
    fn snapshot_validation_rejects_bad_geometry() {
        let mut s = Snapshot {
            enabled: true,
            hwnd: 0,
            x: 0,
            y: 0,
            w: 10,
            h: 10,
            frame_seq: 1,
            frame_w: 10,
            frame_h: 10,
            frame_stride: 40,
            frame_len: 400,
            frame_slot: 0,
            frame_flags: 1,
            seq: 2,
        };
        assert!(s.has_frame());
        s.frame_slot = 2;
        assert!(!s.has_frame());
        s.frame_slot = 0;
        s.frame_stride = 4;
        assert!(!s.has_frame());
    }
}
