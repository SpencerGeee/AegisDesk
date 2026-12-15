//! Capture-exclusion for the overlay and its owned top-level HWNDs (FR-B1/B2, PRD §4.3).
//!
//! The overlay is deliberately not a normal window: it is never activated by a click, it is excluded
//! from DWM-backed capture, and it must stay that way across desktop switches, DWM restarts, display
//! topology changes and lock/unlock.  This module owns a small reconciler instead of trusting a single
//! successful `SetWindowDisplayAffinity` call:
//!
//! * every installed top-level HWND is tracked;
//! * a WinEvent hook asks for a re-assert on foreground / desktop switch / destroy;
//! * a 700 ms watchdog in `session.rs` re-asserts even if the hook is missed;
//! * a foreground change also re-asserts `HWND_TOPMOST` (debounced) so fullscreen test clients,
//!   proctoring kiosks and other always-on-top windows cannot bury the HUD;
//! * re-asserts run on a worker thread, never on the WebView2 UI thread;
//! * `WM_MOUSEACTIVATE` returns `MA_NOACTIVATE` unless the HUD is in interactive typing mode.
//!
//! Legacy BitBlt/PrintWindow capture is intentionally out of scope; see `docs/STEALTH.md`.

use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use windows::Win32::Foundation::{HMODULE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowDisplayAffinity, GetWindowLongPtrW, HWND_TOPMOST, IsWindow, SetForegroundWindow, SetWindowDisplayAffinity,
    SetWindowLongPtrW, SetWindowPos, SetWindowTextW, EVENT_OBJECT_DESTROY, EVENT_SYSTEM_DESKTOPSWITCH, EVENT_SYSTEM_FOREGROUND, GWL_EXSTYLE, MA_ACTIVATE, MA_NOACTIVATE,
    SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER, WDA_EXCLUDEFROMCAPTURE, WINEVENT_OUTOFCONTEXT,
    WM_DISPLAYCHANGE, WM_DPICHANGED, WM_MOUSEACTIVATE, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};

const WM_DWMCOMPOSITIONCHANGED: u32 = 0x031E;
const SUBCLASS_ID: usize = 0xAE61;
/// A foreground change can fire many times in a burst (alt-tab storms, app switches inside a
/// kiosk).  Re-asserting `HWND_TOPMOST` costs a z-order pass per window, so coalesce.
const TOPMOST_DEBOUNCE_MS: u64 = 1200;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StealthStatus {
    pub excluded_from_capture: bool,
    pub click_through_enabled: bool,
    pub panic_hidden: bool,
    pub opacity: f32,
    pub last_verified_unix_ms: i64,
    pub dwm_recovery_count: u32,
}

type RecoverFn = Arc<dyn Fn(bool) + Send + Sync>;

static REGISTRY: OnceLock<Mutex<Vec<isize>>> = OnceLock::new();
static HOOKS: OnceLock<Mutex<Vec<isize>>> = OnceLock::new();
static RECOVER: OnceLock<Mutex<Option<RecoverFn>>> = OnceLock::new();
/// The HUD is interactive only while the ask box is focused.  In every other state a click must not
/// steal focus from the call / browser window.
static INTERACTIVE: AtomicBool = AtomicBool::new(false);
static REASSERTING: AtomicBool = AtomicBool::new(false);
static PREV_FG: AtomicIsize = AtomicIsize::new(0);
static LAST_TOPMOST: AtomicU64 = AtomicU64::new(0);

fn registry() -> &'static Mutex<Vec<isize>> {
    REGISTRY.get_or_init(|| Mutex::new(Vec::new()))
}

fn hooks() -> &'static Mutex<Vec<isize>> {
    HOOKS.get_or_init(|| Mutex::new(Vec::new()))
}

fn recover_slot() -> &'static Mutex<Option<RecoverFn>> {
    RECOVER.get_or_init(|| Mutex::new(None))
}

fn targets() -> Vec<isize> {
    registry().lock().map(|g| g.clone()).unwrap_or_default()
}

/// Read-only snapshot of the tracked top-level HWNDs (for the v3 capture
/// page's `hwnds[]`, which the C hook uses to spoof EnumWindows etc.).
pub fn tracked_hwnds() -> Vec<isize> {
    targets()
}

fn notify(ok: bool) {
    let cb = recover_slot().lock().ok().and_then(|g| g.clone());
    if let Some(cb) = cb {
        cb(ok);
    }
}

pub fn hwnd(raw: isize) -> HWND {
    HWND(raw as *mut _)
}

fn is_window(raw: isize) -> bool {
    raw != 0 && unsafe { IsWindow(hwnd(raw)).as_bool() }
}

pub fn verify(raw: isize) -> bool {
    let mut out = 0u32;
    unsafe { GetWindowDisplayAffinity(hwnd(raw), &mut out).is_ok() && out == WDA_EXCLUDEFROMCAPTURE.0 }
}

/// Apply tool-window and activation styles for the current interactive mode.  A style change needs a
/// frame-change so DWM/WebView2 sees the new non-client state immediately.
fn apply_styles(h: HWND) {
    let interactive = INTERACTIVE.load(Ordering::Relaxed);
    let ex = unsafe { GetWindowLongPtrW(h, GWL_EXSTYLE) };
    let mut wanted = ex | (WS_EX_TOOLWINDOW.0 as isize);
    if interactive {
        wanted &= !(WS_EX_NOACTIVATE.0 as isize);
    } else {
        wanted |= WS_EX_NOACTIVATE.0 as isize;
    }
    if wanted != ex {
        unsafe {
            SetWindowLongPtrW(h, GWL_EXSTYLE, wanted);
            let _ = SetWindowPos(h, HWND::default(), 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }
}

/// Set + verify one top-level HWND.  Called from worker threads only.
fn assert_one(raw: isize) -> bool {
    if !is_window(raw) {
        return false;
    }
    let h = hwnd(raw);
    apply_styles(h);
    for attempt in 0..3 {
        unsafe {
            let _ = SetWindowDisplayAffinity(h, WDA_EXCLUDEFROMCAPTURE);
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

/// Reconcile every tracked top-level window, dropping handles that Windows has destroyed.
/// Returns the number of windows that currently have `WDA_EXCLUDEFROMCAPTURE`.
pub fn assert_all() -> usize {
    let mut ok = 0usize;
    let mut dead = Vec::new();
    for raw in targets() {
        if assert_one(raw) {
            ok += 1;
        } else if !is_window(raw) {
            dead.push(raw);
        }
    }
    if !dead.is_empty() {
        if let Ok(mut g) = registry().lock() {
            g.retain(|raw| !dead.contains(raw));
        }
    }
    ok
}

/// Set + verify one HWND without tracking it.  Kept for call sites that only have a raw handle.
pub fn assert_affinity(raw: isize) -> bool {
    assert_one(raw)
}

/// Re-assert `HWND_TOPMOST` on every tracked window.  Debounced: a foreground burst collapses into
/// one z-order pass.  Without this, a fullscreen or topmost client (proctoring kiosks, LockDown
/// Browser, exclusive test players) can sit above the HUD after it takes foreground.
fn reassert_topmost() {
    let now = unsafe { GetTickCount64() };
    let last = LAST_TOPMOST.load(Ordering::Relaxed);
    if now.saturating_sub(last) < TOPMOST_DEBOUNCE_MS {
        return;
    }
    LAST_TOPMOST.store(now, Ordering::Relaxed);
    for raw in targets() {
        if is_window(raw) {
            unsafe {
                let _ = SetWindowPos(hwnd(raw), HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
            }
        }
    }
}

/// Force the HUD back to the top of the z-order immediately, ignoring the debounce.  Used by the
/// peek path right before it paints, so the HUD is visible the instant the key goes down.
pub fn bring_to_front() {
    LAST_TOPMOST.store(0, Ordering::Relaxed);
    reassert_topmost();
}

/// Re-assert on a dedicated worker.  The WinEvent callback and the UI thread must never block on
/// `SetWindowDisplayAffinity` retries.
fn request_reassert() {
    if targets().is_empty() || REASSERTING.swap(true, Ordering::SeqCst) {
        return;
    }
    let _ = std::thread::Builder::new().name("stealth-reassert".into()).spawn(|| {
        assert_all();
        // Hidden windows have no DWM surface and read 0x0; judge only what is on
        // screen, or the badge flips to "unlocked" every time a peek-only preset
        // hides the HUD.
        let tracked: Vec<HWND> = targets().iter().map(|&r| hwnd(r)).collect();
        let ok = crate::win32::affinity::verify_visible(&tracked);
        REASSERTING.store(false, Ordering::SeqCst);
        notify(ok);
    });
}

/// Install styles, capture exclusion and the subclass on a top-level HWND.  Must run on the window's
/// UI thread.  The caller should follow with `assert_all()` on a worker to allow retries.
pub fn install(raw: isize, on_recover: impl Fn(bool) + Send + Sync + 'static) -> bool {
    if !is_window(raw) {
        return false;
    }
    if let Ok(mut slot) = recover_slot().lock() {
        *slot = Some(Arc::new(on_recover));
    }
    if let Ok(mut g) = registry().lock() {
        if !g.contains(&raw) {
            g.push(raw);
        }
    }
    start_hooks();
    let h = hwnd(raw);
    unsafe {
        // Re-installing after a close must not stack subclasses.
        let _ = RemoveWindowSubclass(h, Some(subclass_proc), SUBCLASS_ID);
        let _ = SetWindowSubclass(h, Some(subclass_proc), SUBCLASS_ID, 0);
    }
    apply_styles(h);
    let _ = unsafe { SetWindowDisplayAffinity(h, WDA_EXCLUDEFROMCAPTURE) };
    LAST_TOPMOST.store(0, Ordering::Relaxed);
    reassert_topmost();
    start_title_rotation(raw);
    verify(raw)
}

/// Rotate the HUD title among the configured decoys every ~4 minutes (jittered), so a
/// long-running session does not keep one static, fingerprintable caption.
pub fn start_title_rotation(raw: isize) {
    let _ = std::thread::Builder::new().name("hud-title".into()).spawn(move || loop {
        let jitter = (std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_millis() as u64)
            .unwrap_or(0)) % 300_000;
        std::thread::sleep(std::time::Duration::from_millis(240_000 + jitter));
        if !is_window(raw) {
            return;
        }
        let mut wide: Vec<u16> = crate::identity::next_title().encode_utf16().collect();
        wide.push(0);
        unsafe {
            let _ = SetWindowTextW(hwnd(raw), windows::core::PCWSTR(wide.as_ptr()));
        }
    });
}

/// Interactive typing mode: the HUD may take keyboard focus and a click may activate it.  Outside
/// this mode `WM_MOUSEACTIVATE` answers `MA_NOACTIVATE`, preserving the foreground app.
pub fn set_interactive(on: bool) {
    INTERACTIVE.store(on, Ordering::SeqCst);
    for raw in targets() {
        if is_window(raw) {
            apply_styles(hwnd(raw));
        }
    }
}

/// Typing mode for the HUD ask box.  Remembers the window the user was in; leaving typing restores
/// `WS_EX_NOACTIVATE` and hands focus back only if the HUD still owns it.
/// Returns true when the HUD should call `set_focus` (entering).
pub fn set_typing(raw: isize, on: bool) -> bool {
    let h = hwnd(raw);
    if on {
        unsafe {
            let fg = GetForegroundWindow();
            if fg != h && !fg.0.is_null() {
                PREV_FG.store(fg.0 as isize, Ordering::Relaxed);
            }
        }
        set_interactive(true);
        true
    } else {
        set_interactive(false);
        let prev = hwnd(PREV_FG.swap(0, Ordering::Relaxed));
        unsafe {
            if GetForegroundWindow() == h && !prev.0.is_null() && IsWindow(prev).as_bool() {
                let _ = SetForegroundWindow(prev);
            }
        }
        false
    }
}

/// Remove hooks and the tracked-window list.  The subclass is intentionally left on the HWND: it is
/// cheap, owned by this process, and `install` replaces it on the next launch.  Removing it from the
/// async close path would violate comctl32's owning-thread rule.
pub fn teardown() {
    if let Ok(mut g) = hooks().lock() {
        for raw in g.drain(..) {
            unsafe {
                let _ = UnhookWinEvent(HWINEVENTHOOK(raw as *mut _));
            }
        }
    }
    if let Ok(mut g) = registry().lock() {
        g.clear();
    }
    if let Ok(mut slot) = recover_slot().lock() {
        *slot = None;
    }
    PREV_FG.store(0, Ordering::Relaxed);
    INTERACTIVE.store(false, Ordering::SeqCst);
    LAST_TOPMOST.store(0, Ordering::Relaxed);
}

fn start_hooks() {
    let mut g = match hooks().lock() {
        Ok(g) => g,
        Err(_) => return,
    };
    if !g.is_empty() {
        return;
    }
    for event in [EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_DESKTOPSWITCH, EVENT_OBJECT_DESTROY] {
        let h = unsafe { SetWinEventHook(event, event, HMODULE::default(), Some(win_event_proc), 0, 0, WINEVENT_OUTOFCONTEXT) };
        if !h.0.is_null() {
            g.push(h.0 as isize);
        }
    }
}

unsafe extern "system" fn win_event_proc(_hook: HWINEVENTHOOK, event: u32, h: HWND, _object: i32, _child: i32, _thread: u32, _time: u32) {
    if event == EVENT_OBJECT_DESTROY {
        let raw = h.0 as isize;
        let known = registry().lock().map(|g| g.contains(&raw)).unwrap_or(false);
        if !known {
            return;
        }
        if let Ok(mut g) = registry().lock() {
            g.retain(|x| *x != raw);
        }
    }
    if event == EVENT_SYSTEM_FOREGROUND {
        // The typer needs the window the user came from. Record every non-HUD
        // foreground here: the hotkey-time `remember()` is a no-op whenever the
        // HUD itself is foreground, which is the normal "read then type" flow.
        let raw = h.0 as isize;
        if raw != 0 && !targets().contains(&raw) {
            crate::stealth::focus::remember_raw(raw);
        }
        // Cheap, no Win32 calls on the blocked path: reads two atomics and returns.
        reassert_topmost();
    }
    request_reassert();
}

unsafe extern "system" fn subclass_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _id: usize, _data: usize) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => {
            // A click on the HUD must not blur the interviewer's window unless the ask box owns
            // interaction.  Returning MA_NOACTIVATE also keeps WebView2 from treating the click as
            // an activation and throttling the renderer.
            if INTERACTIVE.load(Ordering::Relaxed) {
                return LRESULT(MA_ACTIVATE as isize);
            }
            return LRESULT(MA_NOACTIVATE as isize);
        }
        WM_DWMCOMPOSITIONCHANGED | WM_DISPLAYCHANGE | WM_DPICHANGED => {
            // Do not call SetWindowDisplayAffinity here: this is the UI thread.  Coalesce and
            // reconcile on a worker instead.
            request_reassert();
        }
        _ => {}
    }
    DefSubclassProc(h, msg, wp, lp)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// These tests share process-wide state (registry, debounce stamp), so serialize them.
    static SERIAL: Mutex<()> = Mutex::new(());

    #[test]
    fn invalid_handle_is_not_a_target() {
        assert!(!assert_affinity(0));
    }

    #[test]
    fn teardown_is_idempotent() {
        let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        teardown();
        teardown();
        assert!(targets().is_empty());
    }

    #[test]
    fn topmost_debounce_is_armed() {
        let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        LAST_TOPMOST.store(0, Ordering::Relaxed);
        reassert_topmost();
        assert!(LAST_TOPMOST.load(Ordering::Relaxed) > 0);
    }
}
