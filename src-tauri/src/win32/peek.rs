//! Hold-to-peek: a momentary, camera-safe way to surface the HUD.
//!
//! Panic-hide is a binary state and cancels the in-flight answer; that is too coarse for a proctored
//! room where the HUD should only exist for the second you read it.  Peek shows the overlay, verifies
//! capture exclusion before it is painted, forces it to the top of the z-order, re-arms the capture
//! page, and hides it again on key release or after an idle timeout.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use tauri::{AppHandle, Manager};
use windows::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_SHOWNOACTIVATE};

use crate::win32::{capture, stealth};

/// How long the HUD stays up if the key release event is missed.
const IDLE_HIDE_MS: u64 = 8_000;

static APP: OnceLock<Mutex<Option<AppHandle>>> = OnceLock::new();
static VISIBLE: AtomicBool = AtomicBool::new(false);
static GENERATION: AtomicU64 = AtomicU64::new(0);

fn app_slot() -> &'static Mutex<Option<AppHandle>> {
    APP.get_or_init(|| Mutex::new(None))
}

pub fn init(app: AppHandle) {
    if let Ok(mut slot) = app_slot().lock() {
        *slot = Some(app);
    }
}

fn window() -> Option<tauri::WebviewWindow> {
    let app = app_slot().lock().ok().and_then(|g| g.clone())?;
    app.get_webview_window("overlay")
}

/// Show the HUD for as long as `on` stays true, or `IDLE_HIDE_MS`, whichever ends first.
/// Idempotent: repeated `true` from a key repeat just re-arms the idle timer.
pub fn set(on: bool) {
    if on {
        // No live session (after close/exit): never resurrect the overlay. The
        // frontend peek re-arm (answer card, every 4s) would otherwise re-show a
        // closed session's HUD within seconds of exiting to the workspace.
        let live = app_slot()
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .map(|app| {
                app.state::<crate::state::AppState>()
                    .live
                    .try_lock()
                    .map(|g| g.is_some())
                    .unwrap_or(true)
            })
            .unwrap_or(false);
        if !live {
            return;
        }
        if VISIBLE.load(Ordering::SeqCst) {
            arm_idle();
            return;
        }
        VISIBLE.store(true, Ordering::SeqCst);
        show();
    } else {
        if !VISIBLE.swap(false, Ordering::SeqCst) {
            return;
        }
        hide();
    }
}

pub fn is_visible() -> bool {
    VISIBLE.load(Ordering::SeqCst)
}

fn show() {
    let Some(win) = window() else { return };
    // Never paint an unverified window: assert affinity first, then show without activation.
    let raw = win.hwnd().map(|h| h.0 as isize).unwrap_or(0);
    if raw != 0 {
        stealth::assert_all();
        let _ = win.set_always_on_top(true);
        // SAFETY: SW_SHOWNOACTIVATE keeps the foreground app (the test client) focused.
        unsafe {
            let _ = ShowWindow(stealth::hwnd(raw), SW_SHOWNOACTIVATE);
        }
        stealth::bring_to_front();
    } else {
        let _ = win.show();
    }
    capture::set_live(true);
    arm_idle();
}

fn hide() {
    if let Some(win) = window() {
        let _ = win.hide();
    }
    // Stop compositing so a legacy recorder cannot keep a stale ghost of a hidden HUD.
    capture::set_live(false);
}

fn arm_idle() {
    // A monotonic stamp is ABA-proof: two quick re-arms can never leave an older timer believing
    // it still owns the current generation.
    let generation = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    let _ = std::thread::Builder::new().name("peek-idle".into()).spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(IDLE_HIDE_MS));
        if GENERATION.load(Ordering::SeqCst) != generation {
            return;
        }
        if VISIBLE.swap(false, Ordering::SeqCst) {
            hide();
        }
    });
}

/// Re-arm the idle timer without toggling visibility (used when the answer card resizes).
pub fn touch() {
    if VISIBLE.load(Ordering::SeqCst) {
        arm_idle();
    }
}

/// `true` on key press, `false` on release.
#[tauri::command]
pub fn overlay_peek(on: bool) -> bool {
    set(on);
    is_visible()
}
