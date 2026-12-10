//! Remember the foreground window before the HUD is involved, so the typer
//! can hand focus back to the editor it is about to type into.

use std::sync::Mutex;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, IsWindow, SetForegroundWindow};

static PREV: Mutex<Option<isize>> = Mutex::new(None);

pub fn remember() {
    let h = unsafe { GetForegroundWindow() };
    if let Ok(mut g) = PREV.lock() {
        *g = Some(h.0 as isize);
    }
}

pub fn restore_previous() {
    let Ok(g) = PREV.lock() else { return };
    let Some(raw) = *g else { return };
    let h = HWND(raw as *mut core::ffi::c_void);
    // windows 0.58: `IsWindow` takes HWND directly (Param), not Option<HWND>.
    if h.0.is_null() || !unsafe { IsWindow(h) }.as_bool() {
        return;
    }
    unsafe {
        let _ = SetForegroundWindow(h);
    }
}
