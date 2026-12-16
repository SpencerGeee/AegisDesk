//! Tauri command surface for human-paced synthetic typing.
//!
//! Ctrl+Shift+C = copy (paste, visible in the replay).
//! Ctrl+Shift+V = type (SendInput, invisible).

use super::{deslop, focus, profile, typer};
use windows::core::PWSTR;
use windows::Win32::Foundation::{CloseHandle, HWND};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetWindowTextW};

fn style_from_config() -> typer::Style {
    let c = crate::config::typing();
    typer::Style {
        wpm: c.wpm,
        wpm_jitter: c.wpm_jitter,
        typo_rate: c.typo_rate,
        typo_jitter: c.typo_jitter,
        pause_punct: c.pause_punct,
        autopair: c.autopair,
        autoindent: c.autoindent,
        review: c.review,
        spaces_for_tab: c.spaces_for_tab,
        caret_to_end: c.caret_to_end,
        mouse_glide: c.mouse_glide,
        // Placeholder: `profile::apply` overwrites this from the matched
        // target profile, and an explicit HUD `editor` hint wins over that.
        editor: typer::EditorKind::Plain,
        seed: 0,
    }
}

fn pid_of(h: HWND) -> u32 {
    let mut pid = 0u32;
    unsafe { windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(h, Some(&mut pid)) };
    pid
}

/// Image file name of the process owning `h` (e.g. `CoderPad.exe`), or empty
/// when it cannot be read. Only used to match a typing profile.
fn image_name_of(h: HWND) -> String {
    let pid = pid_of(h);
    if pid == 0 {
        return String::new();
    }
    let Ok(proc) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }) else {
        return String::new();
    };
    let mut buf = vec![0u16; 512];
    let mut len = buf.len() as u32;
    let ok = unsafe {
        QueryFullProcessImageNameW(proc, PROCESS_NAME_FORMAT(0), PWSTR(buf.as_mut_ptr()), &mut len)
    };
    let _ = unsafe { CloseHandle(proc) };
    if ok.is_err() {
        return String::new();
    }
    let path = String::from_utf16_lossy(&buf[..(len as usize).min(buf.len())]);
    path.rsplit(['\\', '/']).next().unwrap_or(&path).to_string()
}

/// Window class name of `h`, or empty when it cannot be read.
fn class_name_of(h: HWND) -> String {
    let mut buf = vec![0u16; 512];
    let n = unsafe { GetClassNameW(h, &mut buf) };
    if n <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..(n as usize).min(buf.len())])
}

/// Window title of `h`, or empty when it cannot be read.
fn window_title_of(h: HWND) -> String {
    let mut buf = vec![0u16; 512];
    let n = unsafe { GetWindowTextW(h, &mut buf) };
    if n <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..(n as usize).min(buf.len())])
}

#[tauri::command]
pub async fn stealth_type(
    text: String,
    raw: Option<bool>,
    resume_from: Option<usize>,
    editor: Option<String>,
) -> Result<typer::Report, String> {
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
    // An explicit HUD hint beats the profile heuristic: a browser window
    // class cannot distinguish a Docs essay from a CoderPad pane.
    let hint = match editor.as_deref() {
        Some("code") => Some(typer::EditorKind::Code),
        Some("rich") => Some(typer::EditorKind::Rich),
        Some("plain") => Some(typer::EditorKind::Plain),
        _ => None,
    };

    let joined = tauri::async_runtime::spawn_blocking(move || {
        // Never type into our own HUD: hand focus back to the editor first and
        // fail loudly if we cannot, rather than typing into whatever has focus.
        // Bounded poll: a slow foreground restore must not fail the run, and
        // the deadline must bound the null case too (parenthesise the `||`).
        focus::restore_previous()?;
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(800);
        let mut target = unsafe {
            windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow()
        };
        while (target.0.is_null() || std::process::id() == pid_of(target))
            && std::time::Instant::now() < deadline
        {
            std::thread::sleep(std::time::Duration::from_millis(15));
            target = unsafe {
                windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow()
            };
        }
        if target.0.is_null() || std::process::id() == pid_of(target) {
            return Err("no foreground window to type into".into());
        }

        let prof = profile::for_target(
            &image_name_of(target),
            &class_name_of(target),
            &window_title_of(target),
        );
        // Browser editors (Monaco/Docs) only receive SendInput when an editable
        // element has focus. Click into the editor pane (~60% across, right of
        // HackerRank's problem pane at ~52% and inside typical textareas) so
        // keystrokes land in the document instead of vanishing into page chrome.
        // Caret parking (Ctrl+End) in the typer makes the click's caret placement
        // irrelevant; the click never leaves the target window.
        if class_name_of(target).contains("Chrome_WidgetWin") {
            use windows::Win32::UI::Input::KeyboardAndMouse::{mouse_event, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP};
            use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, SetCursorPos};
            let mut r = windows::Win32::Foundation::RECT::default();
            if unsafe { GetWindowRect(target, &mut r) }.is_ok() {
                let (w, h) = (r.right - r.left, r.bottom - r.top);
                if w > 80 && h > 80 {
                    let (x, y) = (r.left + (w * 3) / 5, r.top + (h * 3) / 5);
                    unsafe {
                        let _ = SetCursorPos(x, y);
                        mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0);
                        std::thread::sleep(std::time::Duration::from_millis(60));
                        mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(300));
                }
            }
        }
        if let Some(on) = prof.composite {
            crate::win32::capture::set_live(on);
        }

        let mut st = profile::apply(&prof, style_from_config());
        if let Some(kind) = hint {
            st.editor = kind;
            if kind == typer::EditorKind::Rich {
                st.review = false;
            }
        }
        typer::type_text_into(&cut, &st, target, resume_from.unwrap_or(0))
    })
    .await;
    // Surface aborts/failures in the log: the frontend only console.warns them,
    // which is invisible in the shipped app and made typer failures undebuggable.
    match joined {
        Ok(Ok(report)) => {
            if report.aborted {
                tracing::warn!("stealth_type aborted after {} chars: {:?}", report.chars, report.reason);
            }
            Ok(report)
        }
        Ok(Err(e)) => {
            tracing::warn!("stealth_type failed: {e}");
            Err(e)
        }
        Err(e) => Err(e.to_string()),
    }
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
