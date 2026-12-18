//! Windows OS integrations. AegisDesk targets Windows 10 2004+ / Windows 11 only.
pub mod affinity;
pub mod bootstrap;
pub mod capture;
pub mod capture_v3;
pub mod clipboard;
pub mod cred_vault;
pub mod hotkeys;
pub mod hotkeys_bindings;
pub mod hud_capture;
pub mod inject;
pub mod job;
pub mod kernel;
pub mod manual_map;
pub mod page_dom;
pub mod peek;
pub mod peb_unlink;
pub mod screen_ocr;
pub mod stealth;
pub mod wasapi;

/// Above-normal process priority while the overlay is live, so a loaded or memory-starved PC can't starve
/// audio capture, STT or the answer stream. Restored on close. Failure is harmless (stays normal).
pub fn set_live_priority(live: bool) {
    use windows::Win32::System::Threading::{GetCurrentProcess, SetPriorityClass, ABOVE_NORMAL_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS};
    // SAFETY: GetCurrentProcess returns a pseudo-handle valid for the process lifetime; no ownership transfer.
    unsafe {
        let _ = SetPriorityClass(GetCurrentProcess(), if live { ABOVE_NORMAL_PRIORITY_CLASS } else { NORMAL_PRIORITY_CLASS });
    }
}
