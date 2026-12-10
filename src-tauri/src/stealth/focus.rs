//! Remember the foreground window before the HUD is involved, so the typer can
//! hand focus back to the editor it is about to type into.
//!
//! Rules:
//! * a window owned by our own process (the HUD, the settings window) is never
//!   remembered — otherwise "restore" restores the HUD and typing goes nowhere;
//! * restore verifies, retries, un-minimises, and borrows the foreground queue
//!   with `AttachThreadInput` before giving up;
//! * a failed restore is an error, not a silent no-op.

use std::sync::Mutex;
use std::thread::sleep;
use std::time::Duration;
use windows::Win32::Foundation::{BOOL, HWND};
use windows::Win32::System::Threading::{
    AttachThreadInput, GetCurrentProcessId, GetCurrentThreadId,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowThreadProcessId, IsIconic, IsWindow, SetForegroundWindow,
    ShowWindow, SW_RESTORE,
};

static PREV: Mutex<Option<isize>> = Mutex::new(None);

fn is_own_process(h: HWND) -> bool {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    pid != 0 && pid == unsafe { GetCurrentProcessId() }
}

pub fn remember() {
    let h = unsafe { GetForegroundWindow() };
    if h.0.is_null() || is_own_process(h) {
        return;
    }
    if let Ok(mut g) = PREV.lock() {
        *g = Some(h.0 as isize);
    }
}

/// Store a handle the caller already knows is not ours (WinEvent foreground path).
pub fn remember_raw(raw: isize) {
    if raw == 0 {
        return;
    }
    if is_own_process(HWND(raw as *mut core::ffi::c_void)) {
        return;
    }
    if let Ok(mut g) = PREV.lock() {
        *g = Some(raw);
    }
}

pub fn forget() {
    if let Ok(mut g) = PREV.lock() {
        *g = None;
    }
}

fn poll_foreground(h: HWND, budget_ms: u64) -> bool {
    let mut waited = 0u64;
    while waited < budget_ms {
        if unsafe { GetForegroundWindow() } == h {
            return true;
        }
        sleep(Duration::from_millis(20));
        waited += 20;
    }
    (unsafe { GetForegroundWindow() }) == h
}

pub fn restore_previous() -> Result<(), String> {
    let raw = (*PREV
        .lock()
        .map_err(|_| "focus lock poisoned")?)
    .ok_or("no previous window")?;
    let h = HWND(raw as *mut core::ffi::c_void);
    if h.0.is_null() || !unsafe { IsWindow(h) }.as_bool() {
        return Err("target window is gone".into());
    }
    if unsafe { IsIconic(h) }.as_bool() {
        unsafe {
            let _ = ShowWindow(h, SW_RESTORE);
        }
    }
    if unsafe { GetForegroundWindow() } == h {
        return Ok(());
    }

    for attempt in 0..3 {
        unsafe {
            let _ = SetForegroundWindow(h);
        }
        if poll_foreground(h, 200) {
            return Ok(());
        }
        if attempt == 0 {
            let fg = unsafe { GetForegroundWindow() };
            let mut pid = 0u32;
            let fg_tid = unsafe { GetWindowThreadProcessId(fg, Some(&mut pid)) };
            let me = unsafe { GetCurrentThreadId() };
            if fg_tid != 0 && fg_tid != me {
                unsafe {
                    let _ = AttachThreadInput(me, fg_tid, BOOL(1));
                }
                unsafe {
                    let _ = SetForegroundWindow(h);
                }
                let ok = poll_foreground(h, 200);
                unsafe {
                    let _ = AttachThreadInput(me, fg_tid, BOOL(0));
                }
                if ok {
                    return Ok(());
                }
            }
        }
    }
    Err("could not restore focus to the editor".into())
}
