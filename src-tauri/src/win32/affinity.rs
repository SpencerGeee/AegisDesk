//! Fail-closed display-affinity gate: pure HWND -> OS-verified exclusion checks.
//!
//! `win32::stealth` owns the tracked-window registry and the reconciler; this
//! module is the narrow, self-contained gate the 700 ms watchdog and the
//! `--require-green` first-show refusal call. True only when the OS confirms
//! exclusion via `GetWindowDisplayAffinity` — anything else is unsafe to show.

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowDisplayAffinity, GetWindowRect, SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE,
};

/// True only when the OS confirms exclusion. Anything else is unsafe to show.
pub fn is_excluded(hwnd: HWND) -> bool {
    let mut a = 0u32;
    unsafe { GetWindowDisplayAffinity(hwnd, &mut a) }.is_ok() && a == WDA_EXCLUDEFROMCAPTURE.0
}

/// Re-asserts affinity and reports every window that refused it.
pub fn assert_all(hwnds: &[HWND]) -> Vec<isize> {
    let mut bad = Vec::new();
    for &h in hwnds {
        unsafe {
            let _ = SetWindowDisplayAffinity(h, WDA_EXCLUDEFROMCAPTURE);
        }
        if !is_excluded(h) {
            bad.push(h.0 as isize);
        }
    }
    bad
}

/// Gate for the watchdog: returns true when every window is still excluded.
/// An empty list is NOT green — callers treat "nothing tracked" as unsafe.
pub fn verify_all(hwnds: &[HWND]) -> bool {
    !hwnds.is_empty() && hwnds.iter().all(|&h| is_excluded(h))
}

pub fn rect_of(hwnd: HWND) -> Option<RECT> {
    let mut r = RECT::default();
    unsafe { GetWindowRect(hwnd, &mut r) }.is_ok().then_some(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn null_handle_is_never_excluded() {
        assert!(!is_excluded(HWND::default()));
        assert_eq!(assert_all(&[HWND::default()]), vec![0]);
    }

    #[test]
    fn empty_list_is_not_green() {
        assert!(!verify_all(&[]));
    }

    #[test]
    fn rect_of_null_handle_is_none() {
        assert!(rect_of(HWND::default()).is_none());
    }
}
