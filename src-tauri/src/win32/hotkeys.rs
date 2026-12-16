//! Global stealth hotkeys (FR-B3). Registered only while Mode B is live, so Mode A never holds global hooks.
//! ponytail: uses tauri-plugin-global-shortcut (RegisterHotKey underneath); no raw Win32 fallback until a conflict shows up.
use tauri::AppHandle;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

use crate::win32::peek;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Action {
    PanicHide,
    ToggleClickThrough,
    ManualAnswer,
    VisionShot,
    OcrNow,
    Nudge(i32, i32),
    Cancel,
    Restore,
    /// HUD-side actions, forwarded to the overlay as a `hud:command` event.
    Hud(&'static str),
    /// Type the last answer into the foreground editor (Ctrl+Shift+V).
    /// C = copy/paste (visible), V = type (invisible SendInput).
    TypeAnswer,
    /// Toggle self-mute (candidate mic drained before VAD/STT).
    ToggleMute,
    /// End the live session and land in the workspace (Mode A).
    ExitToWorkspace,
    Reset,
    /// Held down: show the HUD until release.  Routed directly to `peek`, not through the session.
    Peek,
}

const BINDINGS: &[(&str, Action)] = &[
    ("Ctrl+Shift+H", Action::PanicHide),
    ("Ctrl+Shift+T", Action::ToggleClickThrough),
    ("Ctrl+Shift+Space", Action::ManualAnswer),
    ("Ctrl+Shift+S", Action::VisionShot),
    ("Ctrl+Shift+O", Action::OcrNow),
    ("Ctrl+Shift+Q", Action::Restore),
    ("Ctrl+Shift+ArrowLeft", Action::Nudge(-24, 0)),
    ("Ctrl+Shift+ArrowRight", Action::Nudge(24, 0)),
    ("Ctrl+Shift+ArrowUp", Action::Nudge(0, -24)),
    ("Ctrl+Shift+ArrowDown", Action::Nudge(0, 24)),
    ("Ctrl+Shift+Enter", Action::Hud("focus_ask")),
    ("Ctrl+Shift+C", Action::Hud("copy_answer")),
    ("Ctrl+Shift+V", Action::TypeAnswer),
    ("Ctrl+Shift+M", Action::ToggleMute),
    ("Ctrl+Shift+W", Action::ExitToWorkspace),
    ("Ctrl+Shift+A", Action::Hud("toggle_solve")),
    ("Ctrl+Shift+N", Action::Hud("toggle_notices")),
    ("Alt+Shift+ArrowUp", Action::Hud("scroll_up")),
    ("Alt+Shift+ArrowDown", Action::Hud("scroll_down")),
    ("Alt+Shift+ArrowLeft", Action::Hud("prev")),
    ("Alt+Shift+ArrowRight", Action::Hud("next")),
    ("Ctrl+Shift+R", Action::Reset),
    ("Alt+`", Action::Peek),
];

/// Tried in order when the primary combo is already claimed by another process.
/// Every primary has a fallback: a dead combo with no fallback lands in the tray
/// tooltip as "hotkeys unavailable" and is undiscoverable mid-interview.
const FALLBACKS: &[(&str, &str)] = &[
    ("Ctrl+Shift+H", "Ctrl+Alt+H"),
    ("Ctrl+Shift+T", "Ctrl+Alt+T"),
    ("Ctrl+Shift+Space", "Ctrl+Alt+Space"),
    ("Ctrl+Shift+S", "Ctrl+Alt+S"),
    ("Ctrl+Shift+O", "Ctrl+Alt+O"),
    ("Ctrl+Shift+Q", "Ctrl+Alt+Q"),
    ("Ctrl+Shift+ArrowLeft", "Ctrl+Alt+ArrowLeft"),
    ("Ctrl+Shift+ArrowRight", "Ctrl+Alt+ArrowRight"),
    ("Ctrl+Shift+ArrowUp", "Ctrl+Alt+ArrowUp"),
    ("Ctrl+Shift+ArrowDown", "Ctrl+Alt+ArrowDown"),
    ("Ctrl+Shift+Enter", "Ctrl+Alt+Enter"),
    ("Ctrl+Shift+C", "Ctrl+Alt+C"),
    ("Ctrl+Shift+V", "Ctrl+Alt+V"),
    ("Ctrl+Shift+M", "Ctrl+Alt+M"),
    ("Ctrl+Shift+W", "Ctrl+Alt+W"),
    ("Ctrl+Shift+A", "Ctrl+Alt+A"),
    ("Ctrl+Shift+N", "Ctrl+Alt+N"),
    ("Alt+Shift+ArrowUp", "Ctrl+Alt+Shift+ArrowUp"),
    ("Alt+Shift+ArrowDown", "Ctrl+Alt+Shift+ArrowDown"),
    ("Alt+Shift+ArrowLeft", "Ctrl+Alt+Shift+ArrowLeft"),
    ("Alt+Shift+ArrowRight", "Ctrl+Alt+Shift+ArrowRight"),
    ("Ctrl+Shift+R", "Ctrl+Alt+R"),
    ("Alt+`", "Ctrl+Alt+P"),
];

fn bind(app: &AppHandle, key: &str, action: Action) -> anyhow::Result<()> {
    let app = app.clone();
    app.global_shortcut().on_shortcut(key, move |handle, _s, ev| match action {
        // Peek is the only hold-sensitive binding: press shows, release hides.
        Action::Peek => peek::set(ev.state() == ShortcutState::Pressed),
        _ => {
            if ev.state() == ShortcutState::Pressed {
                crate::session::on_hotkey(handle.clone(), action);
            }
        }
    })?;
    Ok(())
}

/// Action name in `bindings.toml` for the actions that table overrides.
/// Everything else keeps its built-in primary/fallback list.
fn table_action(a: Action) -> Option<&'static str> {
    match a {
        Action::Peek => Some("peek"),
        Action::PanicHide => Some("hide"),
        Action::Hud("copy_answer") => Some("copy"),
        Action::Hud("toggle_solve") => Some("solve"),
        Action::Hud("toggle_notices") => Some("notices"),
        Action::ToggleMute => Some("mute"),
        Action::ExitToWorkspace => Some("exit"),
        _ => None,
    }
}

/// Candidate combos for one action, in probe order: the `bindings.toml`
/// entry when one exists, else the built-in primary plus its fallback.
fn candidates(a: Action, k: &str, table: &std::collections::HashMap<String, crate::win32::hotkeys_bindings::BindingDef>) -> Vec<String> {
    if let Some(name) = table_action(a) {
        if let Some(def) = table.get(name) {
            return def.candidates();
        }
    }
    let mut v = vec![k.to_string()];
    if let Some((_, alt)) = FALLBACKS.iter().find(|(primary, _)| *primary == k) {
        v.push(alt.to_string());
    }
    v
}

pub fn register(app: &AppHandle) -> Vec<String> {
    peek::init(app.clone());
    let table = crate::win32::hotkeys_bindings::builtin_table();
    let mut errors = Vec::new();
    for (k, a) in BINDINGS {
        // Conflict-probed: a combo only counts when RegisterHotKey accepts it.
        let mut bound = false;
        let mut last_err = String::new();
        for cand in candidates(*a, k, &table) {
            match bind(app, &cand, *a) {
                Ok(()) => {
                    if cand != *k {
                        tracing::warn!("{k} taken; bound fallback {cand}");
                    }
                    bound = true;
                    break;
                }
                Err(e) => last_err = format!("{cand}: {e}"),
            }
        }
        if !bound {
            errors.push(last_err);
        }
    }
    errors
}

pub fn unregister(app: &AppHandle) {
    peek::set(false);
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
