//! Tauri command surface for human-paced synthetic typing.
//!
//! Ctrl+Shift+C = copy (paste, visible in the replay).
//! Ctrl+Shift+V = type (SendInput, invisible).

use super::{deslop, focus, typer};

fn style_from_config() -> typer::Style {
    let c = crate::config::typing();
    typer::Style {
        wpm: c.wpm,
        typo_rate: c.typo_rate,
        pause_punct: c.pause_punct,
        autopair: c.autopair,
        autoindent: c.autoindent,
        review: c.review,
        spaces_for_tab: c.spaces_for_tab,
        seed: 0,
    }
}

#[tauri::command]
pub async fn stealth_type(text: String, raw: Option<bool>) -> Result<typer::Report, String> {
    if typer::is_active() {
        return Err("already typing".into());
    }
    let c = crate::config::typing();
    let prepared = if raw.unwrap_or(false) {
        text
    } else {
        deslop::prepare_for_typing(&text, c.prefer_code, c.flatten_markdown)
    };
    if prepared.is_empty() {
        return Err("nothing to type".into());
    }
    // Truncate on a line boundary so a capped answer never ends mid-line.
    let cut: String = if prepared.chars().count() > c.max_chars {
        let mut s: String = prepared.chars().take(c.max_chars).collect();
        if let Some(i) = s.rfind('\n') {
            s.truncate(i);
        }
        s
    } else {
        prepared
    };

    tauri::async_runtime::spawn_blocking(move || {
        // Never type into our own HUD: hand focus back to the editor first and
        // fail loudly if we cannot, rather than typing into whatever has focus.
        focus::restore_previous()?;
        std::thread::sleep(std::time::Duration::from_millis(120));
        let target = unsafe {
            windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow()
        };
        typer::type_text_into(&cut, &style_from_config(), target)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn stealth_type_abort() {
    typer::abort();
}

#[tauri::command]
pub fn stealth_type_status() -> serde_json::Value {
    serde_json::json!({ "active": typer::is_active(), "sent": typer::progress() })
}

/// Composite toggle: `enabled = false` also hides the HUD from legacy
/// DXGI/BitBlt/OBS capture, not just the injected-hook path. The publisher keeps
/// running so the page always holds a current frame.
#[tauri::command]
pub fn stealth_set_composite(on: bool) {
    crate::win32::capture::set_live(on);
}
