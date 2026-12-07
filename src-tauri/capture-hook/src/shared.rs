//! Read-only view of the pages published by `src-tauri/src/win32/capture.rs`.
//!
//! The geometry page is opened read-only; the fault page is the one writable word the DLL owns.
//! Nothing here allocates on the render path.

use std::ptr;
use std::sync::atomic::{fence, AtomicU32, Ordering};
use std::sync::OnceLock;

use windows::core::HSTRING;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Memory::{
    MapViewOfFile, OpenFileMappingW, FILE_MAP, FILE_MAP_READ, FILE_MAP_WRITE, MEMORY_MAPPED_VIEW_ADDRESS,
};

/// Must match `capture::MAGIC` in the app.
pub const MAGIC: u32 = 0x4144_4331;

const GEOMETRY_NAME: &str = "Local\\AegisDesk.Capture.v1";
const FAULT_NAME: &str = "Local\\AegisDesk.CaptureFaults.v1";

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
    reserved: [u32; 8],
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
    pub alpha: f32,
}

impl Snapshot {
    pub fn rect(&self) -> crate::composite::Rect {
        crate::composite::Rect { x: self.x, y: self.y, w: self.w, h: self.h }
    }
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
        let view = MapViewOfFile(mapping, access, 0, 0, bytes);
        if view.Value.is_null() {
            let _ = windows::Win32::Foundation::CloseHandle(mapping);
            return None;
        }
        Some(Mapping { _mapping: mapping, view })
    }
}

fn geometry() -> Option<&'static CaptureFrame> {
    let mapping = GEOMETRY
        .get_or_init(|| open(GEOMETRY_NAME, FILE_MAP_READ, std::mem::size_of::<CaptureFrame>()))
        .as_ref()?;
    let frame = mapping.view.Value as *const CaptureFrame;
    // SAFETY: the page is at least `size_of::<CaptureFrame>()` bytes and the magic is written by the app.
    if unsafe { ptr::read_volatile(&(*frame).magic) } != MAGIC {
        return None;
    }
    Some(unsafe { &*frame })
}

/// Seqlock read.  The writer flips `seq` odd while mutating, so a stable even value means the
/// fields are consistent.  Bounded retries: a capture call must never spin on a dead writer.
pub fn snapshot() -> Option<Snapshot> {
    let frame = geometry()?;
    for _ in 0..64 {
        // SAFETY: `frame` points at a live page owned by the app.
        unsafe {
            let s1 = ptr::read_volatile(&(*frame).seq);
            if s1 & 1 != 0 {
                std::hint::spin_loop();
                continue;
            }
            let enabled = ptr::read_volatile(&(*frame).enabled);
            let hwnd = ptr::read_volatile(&(*frame).hwnd);
            let x = ptr::read_volatile(&(*frame).x);
            let y = ptr::read_volatile(&(*frame).y);
            let w = ptr::read_volatile(&(*frame).w);
            let h = ptr::read_volatile(&(*frame).h);
            let alpha = ptr::read_volatile(&(*frame).alpha);
            fence(Ordering::Acquire);
            let s2 = ptr::read_volatile(&(*frame).seq);
            if s1 == s2 {
                return Some(Snapshot { enabled: enabled != 0, hwnd: hwnd as isize, x, y, w, h, alpha: alpha.clamp(0.0, 1.0) });
            }
        }
    }
    None
}

fn faults() -> Option<&'static AtomicU32> {
    let mapping = FAULTS
        .get_or_init(|| open(FAULT_NAME, FILE_MAP(FILE_MAP_READ.0 | FILE_MAP_WRITE.0), std::mem::size_of::<FaultPage>()))
        .as_ref()?;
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
