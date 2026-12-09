//! Process-wide Windows bootstrap that must happen before Tauri creates a window.
//!
//! Three things in this file are deliberate:
//! * per-monitor-v2 DPI awareness is set before WebView2 computes its scale;
//! * WebView2 is told not to throttle timers/renderers for an occluded, non-activating window;
//! * the webview user-data folder is stable across launches so the app does not look like a new
//!   profile every time (and so clearing app data is an explicit operator action).
//!
//! It also owns the live-session keep-awake request.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::Duration;
use windows::Win32::System::Power::{SetThreadExecutionState, ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED};
use windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};

static INIT: OnceLock<()> = OnceLock::new();
static KEEP_AWAKE: AtomicBool = AtomicBool::new(false);
static KEEP_AWAKE_STARTED: AtomicBool = AtomicBool::new(false);

/// Run before any window is created (ideally before the tracing subscriber and Tauri builder).
pub fn init(cfg: &crate::config::Config) {
    INIT.get_or_init(|| {
        crate::identity::init(cfg);
        set_dpi_awareness();
        configure_webview2();
    });
}

/// Tray tooltip / user-visible name.  `AEGISDESK_DISPLAY_NAME` lets an operator use a neutral label
/// without recompiling; the default is the configured identity title.
pub fn display_name() -> &'static str {
    static NAME: OnceLock<String> = OnceLock::new();
    NAME.get_or_init(|| {
        std::env::var("AEGISDESK_DISPLAY_NAME").ok().filter(|s| !s.trim().is_empty())
            .unwrap_or_else(crate::identity::static_title)
    }).as_str()
}

fn set_dpi_awareness() {
    // The manifest may already declare awareness.  A failure here is expected in that case; it must
    // never stop the app from starting.
    // SAFETY: plain process-wide Win32 call.
    let r = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    if let Err(e) = r {
        tracing::debug!("DPI awareness already set or unavailable: {e}");
    }
}

fn configure_webview2() {
    // WebView2 pauses timers and lowers render priority when its window is occluded or never
    // activated.  The HUD is both, by design, so keep the renderer and timers at normal cadence.
    const FLAGS: &[&str] = &[
        "--disable-background-timer-throttling",
        "--disable-backgrounding-occluded-windows",
        "--disable-renderer-backgrounding",
        "--disable-features=CalculateNativeWinOcclusion",
        // Keep HUD colours identical across monitors/profiles so captured composites match the
        // screen, and stop WebView2 from writing crash dumps for a transparent child window it
        // considers occluded.
        "--force-color-profile=srgb",
        "--disable-crash-reporter",
    ];
    let mut args = std::env::var("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS").unwrap_or_default();
    for flag in FLAGS {
        if !args.split_whitespace().any(|a| a == *flag) {
            if !args.is_empty() {
                args.push(' ');
            }
            args.push_str(flag);
        }
    }
    // SAFETY: called before any WebView2 environment exists.
    unsafe {
        std::env::set_var("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS", args);
    }

    // Fixed per-user data folder.  A changing temp profile is both a startup cost and an obvious
    // "fresh browser profile every launch" signal in the WebView2 cache.
    if std::env::var_os("WEBVIEW2_USER_DATA_FOLDER").is_none() {
        let dir = user_data_dir();
        if let Err(e) = std::fs::create_dir_all(&dir) {
            tracing::warn!("could not create WebView2 data folder {}: {e}", dir.display());
        } else {
            // SAFETY: called before any WebView2 environment exists.
            unsafe {
                std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", &dir);
            }
        }
    }
}

fn user_data_dir() -> PathBuf {
    std::env::var_os("RH_WEBVIEW2_DATA")
        .or_else(|| std::env::var_os("AEGISDESK_WEBVIEW2_DATA"))
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join(crate::identity::app_dir_name()).join("WebView2")))
        .unwrap_or_else(|| std::env::temp_dir().join(crate::identity::app_dir_name()).join("WebView2"))
}

/// Hold the display and system awake while a live session is running.  The state is thread-scoped in
/// Win32, so a dedicated worker owns it and releases it when the session closes.
pub fn keep_awake(on: bool) {
    if on {
        KEEP_AWAKE.store(true, Ordering::SeqCst);
        if KEEP_AWAKE_STARTED.swap(true, Ordering::SeqCst) {
            return;
        }
        let _ = std::thread::Builder::new().name("keep-awake".into()).spawn(|| {
            // SAFETY: plain Win32 call owned by this worker thread.
            unsafe {
                SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED);
            }
            while KEEP_AWAKE.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_secs(30));
            }
            // SAFETY: release the same worker's execution-state request.
            unsafe {
                SetThreadExecutionState(ES_CONTINUOUS);
            }
            KEEP_AWAKE_STARTED.store(false, Ordering::SeqCst);
        });
    } else {
        KEEP_AWAKE.store(false, Ordering::SeqCst);
    }
}
