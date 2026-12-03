//! Capture-exclusion for the overlay HWND (FR-B1/B2, PRD §4.3).
//! Always targets the top-level window, verifies with GetWindowDisplayAffinity, and re-asserts on DWM/display changes.
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowDisplayAffinity, GetWindowLongPtrW, SetWindowDisplayAffinity, SetWindowLongPtrW, GWL_EXSTYLE, WDA_EXCLUDEFROMCAPTURE,
    WM_DISPLAYCHANGE, WM_DPICHANGED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};

const WM_DWMCOMPOSITIONCHANGED: u32 = 0x031E;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StealthStatus {
    pub excluded_from_capture: bool,
    pub click_through_enabled: bool,
    pub panic_hidden: bool,
    pub opacity: f32,
    pub last_verified_unix_ms: i64,
    pub dwm_recovery_count: u32,
}

/// Called from the subclass proc after a DWM/display event re-assert (arg: verified ok).
static ON_RECOVER: OnceLock<Box<dyn Fn(bool) + Send + Sync>> = OnceLock::new();

pub fn hwnd(raw: isize) -> HWND {
    HWND(raw as *mut _)
}

pub fn verify(raw: isize) -> bool {
    let mut out = 0u32;
    unsafe { GetWindowDisplayAffinity(hwnd(raw), &mut out).is_ok() && out == WDA_EXCLUDEFROMCAPTURE.0 }
}

/// SetWindowDisplayAffinity + verify, retry up to 3x with 50ms backoff.
pub fn assert_affinity(raw: isize) -> bool {
    for attempt in 0..3 {
        unsafe {
            let _ = SetWindowDisplayAffinity(hwnd(raw), WDA_EXCLUDEFROMCAPTURE);
        }
        if verify(raw) {
            return true;
        }
        if attempt < 2 {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
    false
}

/// Apply tool-window/no-activate styles and capture exclusion. Must run on the window's UI thread (subclassing).
pub fn install(raw: isize, on_recover: impl Fn(bool) + Send + Sync + 'static) -> bool {
    let _ = ON_RECOVER.set(Box::new(on_recover));
    unsafe {
        let h = hwnd(raw);
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
        SetWindowLongPtrW(h, GWL_EXSTYLE, ex | (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) as isize);
        let _ = SetWindowSubclass(h, Some(subclass_proc), 0xAE61, 0);
    }
    assert_affinity(raw)
}

unsafe extern "system" fn subclass_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _id: usize, _data: usize) -> LRESULT {
    if matches!(msg, WM_DWMCOMPOSITIONCHANGED | WM_DISPLAYCHANGE | WM_DPICHANGED) {
        let ok = assert_affinity(h.0 as isize);
        if let Some(cb) = ON_RECOVER.get() {
            cb(ok);
        }
    }
    DefSubclassProc(h, msg, wp, lp)
}
