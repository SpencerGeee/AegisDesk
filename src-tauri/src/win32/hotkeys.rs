//! Global stealth hotkeys (FR-B3). Registered only while Mode B is live, so Mode A never holds global hooks.
//! ponytail: uses tauri-plugin-global-shortcut (RegisterHotKey underneath); no raw Win32 fallback until a conflict shows up.
use tauri::AppHandle;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Action {
    PanicHide,
    ToggleClickThrough,
    ManualAnswer,
    VisionShot,
    OcrNow,
    Nudge(i32, i32),
    Cancel,
}

const BINDINGS: &[(&str, Action)] = &[
    ("Ctrl+Shift+H", Action::PanicHide),
    ("Ctrl+Shift+T", Action::ToggleClickThrough),
    ("Ctrl+Shift+Space", Action::ManualAnswer),
    ("Ctrl+Shift+S", Action::VisionShot),
    ("Ctrl+Shift+O", Action::OcrNow),
    ("Ctrl+Shift+ArrowLeft", Action::Nudge(-24, 0)),
    ("Ctrl+Shift+ArrowRight", Action::Nudge(24, 0)),
    ("Ctrl+Shift+ArrowUp", Action::Nudge(0, -24)),
    ("Ctrl+Shift+ArrowDown", Action::Nudge(0, 24)),
];

fn bind(app: &AppHandle, key: &str, action: Action) -> anyhow::Result<()> {
    app.global_shortcut().on_shortcut(key, move |app, _s, ev| {
        if ev.state() == ShortcutState::Pressed {
            crate::session::on_hotkey(app.clone(), action);
        }
    })?;
    Ok(())
}

pub fn register(app: &AppHandle) -> Vec<String> {
    BINDINGS
        .iter()
        .filter_map(|(k, a)| bind(app, k, *a).err().map(|e| format!("{k}: {e}")))
        .collect()
}

pub fn unregister(app: &AppHandle) {
    let _ = app.global_shortcut().unregister_all();
}

/// Esc is claimed globally only while an answer is streaming.
pub fn set_escape(app: &AppHandle, on: bool) {
    let gs = app.global_shortcut();
    if on {
        if !gs.is_registered("Escape") {
            let _ = bind(app, "Escape", Action::Cancel);
        }
    } else if gs.is_registered("Escape") {
        let _ = gs.unregister("Escape");
    }
}
