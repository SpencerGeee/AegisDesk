//! Read-only view of the pages published by `src-tauri/src/win32/capture.rs`.
//!
//! The geometry page is opened read-only and maps the whole section: a small header followed by two
//! BGRA frame slots.  The fault page is the one writable word the DLL owns.  Nothing here allocates
//! on the render path until a composite actually needs pixels, and that copy happens at most once
//! per published frame because callers cache by `frame_seq`.

use std::ptr;
use std::sync::atomic::{fence, AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};
use std::ffi::c_void;

use windows::core::HSTRING;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Memory::{
    MapViewOfFile, OpenFileMappingW, UnmapViewOfFile, FILE_MAP, FILE_MAP_READ, FILE_MAP_WRITE, MEMORY_MAPPED_VIEW_ADDRESS,
};
use windows::Win32::System::Threading::{GetCurrentProcessId, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};

/// Must match `capture::MAGIC` in the app.
pub const MAGIC: u32 = 0x4144_4332;

const GEOMETRY_SUFFIX: &str = ".cap.v2";
const FAULT_SUFFIX: &str = ".capfaults.v2";

fn explicit_names(suffix: &str, legacy: &str) -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(ns) = std::env::var("RH_NS") {
        let ns = ns.trim();
        if !ns.is_empty() {
            out.push(format!("Local\\{ns}{suffix}"));
        }
    }
    out.push(format!("Local\\rh{suffix}"));
    out.push(legacy.to_string());
    out
}

#[repr(C)]
struct UnicodeStr {
    len: u16,
    max_len: u16,
    buffer: *const u16,
}

#[repr(C)]
struct ObjDirInfo {
    name: UnicodeStr,
    type_name: UnicodeStr,
}

#[repr(C)]
struct ObjAttr {
    length: u32,
    root: *mut c_void,
    object_name: *const UnicodeStr,
    attributes: u32,
    security_descriptor: *mut c_void,
    security_quality: *mut c_void,
}

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtOpenDirectoryObject(handle: *mut HANDLE, access: u32, oa: *const ObjAttr) -> i32;
    fn NtQueryDirectoryObject(
        handle: HANDLE,
        buffer: *mut c_void,
        length: u32,
        single: bool,
        restart: bool,
        context: *mut u32,
        ret_len: *mut u32,
    ) -> i32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn ProcessIdToSessionId(pid: u32, session: *mut u32) -> i32;
}

fn current_session() -> Option<u32> {
    let mut s = 0u32;
    let ok = unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut s) };
    (ok != 0).then_some(s)
}

/// Leaf names of Section objects in this session's `Local\` directory.
/// The seeded namespace (`rh<seed>`) is unknowable to a manual-mapped DLL, so
/// discovery enumerates `*.cap.v2` / `*.capfaults.v2` sections instead.
fn enumerate_local_sections() -> Vec<String> {
    let mut dirs: Vec<String> = Vec::new();
    if let Some(s) = current_session() {
        dirs.push(format!("\\Sessions\\{s}\\BaseNamedObjects\\Local"));
    }
    dirs.push("\\BaseNamedObjects\\Local".to_string());
    let mut out: Vec<String> = Vec::new();
    for dir in &dirs {
        for leaf in enumerate_dir(dir) {
            if !out.contains(&leaf) {
                out.push(leaf);
            }
        }
    }
    out
}

fn enumerate_dir(path: &str) -> Vec<String> {
    let mut path_wide: Vec<u16> = path.encode_utf16().collect();
    let name = UnicodeStr {
        len: (path_wide.len() * 2) as u16,
        max_len: (path_wide.len() * 2) as u16,
        buffer: path_wide.as_mut_ptr(),
    };
    let oa = ObjAttr {
        length: std::mem::size_of::<ObjAttr>() as u32,
        root: std::ptr::null_mut(),
        object_name: &name,
        attributes: 0x40, // OBJ_CASE_INSENSITIVE
        security_descriptor: std::ptr::null_mut(),
        security_quality: std::ptr::null_mut(),
    };
    let mut dir = HANDLE::default();
    let st = unsafe { NtOpenDirectoryObject(&mut dir, 0x0001, &oa) }; // DIRECTORY_QUERY
    if st != 0 || dir.0.is_null() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut ctx: u32 = 0;
    let mut buf_len: usize = 4096;
    let mut grew = false;
    for _ in 0..8192 {
        let mut buf = vec![0u8; buf_len];
        let mut ret: u32 = 0;
        let st = unsafe {
            NtQueryDirectoryObject(dir, buf.as_mut_ptr() as *mut c_void, buf_len as u32, true, false, &mut ctx, &mut ret)
        };
        if st == 0x8000_0005u32 as i32 {
            // STATUS_BUFFER_OVERFLOW: one entry did not fit; grow once and retry same context.
            if !grew && buf_len < 65536 {
                buf_len *= 4;
                grew = true;
                continue;
            }
            break;
        }
        if st != 0 {
            break;
        }
        grew = false;
        // SAFETY: NtQueryDirectoryObject wrote one OBJECT_DIRECTORY_INFORMATION into `buf`.
        let entry = unsafe { &*(buf.as_ptr() as *const ObjDirInfo) };
        let read_str = |u: &UnicodeStr| -> String {
            let n = (u.len / 2) as usize;
            if u.buffer.is_null() || n == 0 || n > 4096 {
                return String::new();
            }
            // SAFETY: the name buffer points into `buf` (or caller-owned pool) and is
            // `len` bytes for the duration of this call; copied out immediately.
            String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(u.buffer, n) })
        };
        let type_name = read_str(&entry.type_name);
        let leaf = read_str(&entry.name);
        if type_name.eq_ignore_ascii_case("Section") && !leaf.is_empty() {
            out.push(leaf);
        }
    }
    unsafe {
        let _ = CloseHandle(dir);
    }
    out
}

fn pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    match unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) } {
        Ok(h) => {
            unsafe {
                let _ = CloseHandle(h);
            }
            true
        }
        Err(_) => false,
    }
}

fn close_mapping(m: Mapping) {
    unsafe {
        let _ = UnmapViewOfFile(m.view);
        let _ = CloseHandle(m._mapping);
    }
}

/// Header quality of a candidate geometry mapping: magic, then namespace hash, then
/// a live publisher pid (a crashed predecessor's section can linger while zombie
/// loaders hold it; the current app's page has all three).
fn geometry_score(m: &Mapping) -> (bool, bool, bool) {
    // SAFETY: candidate mappings are at least one page (checked by `open` callers via MapViewOfFile on a real section).
    unsafe {
        let f = &*(m.view.Value as *const CaptureFrame);
        let magic = ptr::read_volatile(&f.magic) == MAGIC;
        let hash = ptr::read_volatile(&f.reserved[0]) != 0;
        let pid = ptr::read_volatile(&f.pid);
        (magic, hash, pid_alive(pid))
    }
}

fn discover_geometry() -> Option<Mapping> {
    let mut candidates = explicit_names(GEOMETRY_SUFFIX, "Local\\AegisDesk.Capture.v2");
    for leaf in enumerate_local_sections() {
        if leaf.to_ascii_lowercase().ends_with(GEOMETRY_SUFFIX) {
            let full = format!("Local\\{leaf}");
            if !candidates.contains(&full) {
                candidates.push(full);
            }
        }
    }
    let mut best: Option<(Mapping, (bool, bool, bool))> = None;
    for name in candidates {
        let Some(m) = open(&name, FILE_MAP_READ, 0) else { continue };
        let score = geometry_score(&m);
        if !score.0 {
            close_mapping(m);
            continue;
        }
        match &best {
            Some((_, bs)) if *bs >= score => close_mapping(m),
            _ => {
                if let Some((old, _)) = best.take() {
                    close_mapping(old);
                }
                best = Some((m, score));
            }
        }
        if score == (true, true, true) {
            break;
        }
    }
    best.map(|(m, _)| m)
}

fn discover_faults() -> Option<Mapping> {
    let mut candidates = explicit_names(FAULT_SUFFIX, "Local\\AegisDesk.CaptureFaults.v2");
    for leaf in enumerate_local_sections() {
        if leaf.to_ascii_lowercase().ends_with(FAULT_SUFFIX) {
            let full = format!("Local\\{leaf}");
            if !candidates.contains(&full) {
                candidates.push(full);
            }
        }
    }
    for name in candidates {
        if let Some(m) = open(&name, FILE_MAP(FILE_MAP_READ.0 | FILE_MAP_WRITE.0), 4096) {
            // SAFETY: fault page is a real one-page section; magic lives in the first word.
            let magic = unsafe { ptr::read_volatile(m.view.Value as *const u32) };
            if magic == MAGIC {
                return Some(m);
            }
            close_mapping(m);
        }
    }
    None
}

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

static GEOMETRY: Mutex<Option<Mapping>> = Mutex::new(None);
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

fn geometry_view() -> Option<usize> {
    let mut guard = GEOMETRY.lock().ok()?;
    if guard.is_none() {
        *guard = discover_geometry();
    }
    guard.as_ref().map(|m| m.view.Value as usize)
}

fn geometry() -> Option<&'static CaptureFrame> {
    let base = geometry_view()?;
    // SAFETY: the mapping is kept alive in the static `GEOMETRY` slot for the process
    // lifetime; the page is at least `size_of::<CaptureFrame>()` bytes.
    let frame = unsafe { &*(base as *const CaptureFrame) };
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
    let view_base = geometry_view()?;
    let w = snap.frame_w as usize;
    let h = snap.frame_h as usize;
    let stride = snap.frame_stride as usize;
    let len = stride.checked_mul(h)?;
    if len > MAX_FRAME_BYTES || w == 0 || h == 0 || stride < w * 4 {
        return None;
    }
    let offset = FRAME_OFFSET + (snap.frame_slot as usize) * MAX_FRAME_BYTES;
    // SAFETY: validated slot/length; the view covers the whole section.
    let src = unsafe { std::slice::from_raw_parts((view_base as *const u8).add(offset), len) };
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
    let mapping = FAULTS.get_or_init(discover_faults).as_ref()?;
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
