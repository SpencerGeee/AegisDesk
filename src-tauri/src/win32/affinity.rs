//! Fail-closed display-affinity gate: pure HWND -> OS-verified exclusion checks.
//!
//! `win32::stealth` owns the tracked-window registry and the reconciler; this
//! module is the narrow, self-contained gate the 700 ms watchdog and the
//! `--require-green` first-show refusal call. True only when the OS confirms
//! exclusion via `GetWindowDisplayAffinity` — anything else is unsafe to show.

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowDisplayAffinity, GetWindowRect, IsWindowVisible, SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE,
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

/// Show-time gate (`--require-green`): returns true when every tracked window is
/// excluded. An empty list is NOT green — callers treat "nothing tracked" as unsafe.
/// Correct at show time, when the window is visible by definition; the watchdog
/// uses `verify_visible` instead (peek-only presets keep the HUD hidden most of
/// the time, and a hidden window reads affinity 0x0 with no DWM surface).
pub fn verify_all(hwnds: &[HWND]) -> bool {
    !hwnds.is_empty() && hwnds.iter().all(|&h| is_excluded(h))
}

/// A hidden window has no DWM surface and reads 0x0; its affinity is not
/// meaningful until it is shown again.
pub fn is_visible(hwnd: HWND) -> bool {
    unsafe { IsWindowVisible(hwnd).as_bool() }
}

/// Watchdog gate. Peek-only presets keep the HUD down most of a session, so a
/// hidden window must not read as degraded. True when nothing is visible.
pub fn verify_visible(hwnds: &[HWND]) -> bool {
    let shown: Vec<HWND> = hwnds.iter().copied().filter(|&h| is_visible(h)).collect();
    shown.is_empty() || shown.iter().all(|&h| is_excluded(h))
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

    #[test]
    fn nothing_visible_is_not_degraded() {
        assert!(verify_visible(&[]));
        // A null handle is not a visible window, so it cannot be degraded either.
        assert!(verify_visible(&[HWND::default()]));
        assert!(!is_visible(HWND::default()));
    }
}
