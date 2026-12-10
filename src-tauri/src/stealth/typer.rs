//! Human-paced synthetic typing via `SendInput` (no clipboard, no paste events).
//!
//! Fixes vs. the original sketch: newlines go through `VK_RETURN` (a Unicode
//! `'\n'` event does not reliably press Enter in editors), and the typo
//! character is derived from the real char instead of a truncating `u8` cast.

use rand::Rng;
use std::thread::sleep;
use std::time::Duration;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

#[derive(Debug, Clone, Copy)]
pub struct Style {
    pub wpm: f32,
    pub typo_rate: f32,
    pub pause_punct: bool,
}

impl Default for Style {
    fn default() -> Self {
        Self { wpm: 62.0, typo_rate: 0.022, pause_punct: true }
    }
}

fn pair_of(c: char) -> Option<char> {
    match c { '(' => Some(')'), '[' => Some(']'), '{' => Some('}'), '"' => Some('"'), '\'' => Some('\''), _ => None }
}

fn key_input(w_vk: VIRTUAL_KEY, w_scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: w_vk, wScan: w_scan, dwFlags: flags, time: 0, dwExtraInfo: 0 },
        },
    }
}

fn send_char(c: char) {
    let down = key_input(VIRTUAL_KEY(0), c as u16, KEYEVENTF_UNICODE);
    let up = key_input(VIRTUAL_KEY(0), c as u16, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP);
    unsafe { let _ = SendInput(&[down, up], std::mem::size_of::<INPUT>() as i32); }
}

fn send_vk(vk: VIRTUAL_KEY) {
    let d = key_input(vk, 0, KEYBD_EVENT_FLAGS(0));
    let u = key_input(vk, 0, KEYEVENTF_KEYUP);
    unsafe { let _ = SendInput(&[d, u], std::mem::size_of::<INPUT>() as i32); }
}

fn pause(ms: u64) { sleep(Duration::from_millis(ms)); }

fn wrong_char(c: char) -> char {
    if c == 'z' { 'a' } else { char::from_u32(c as u32 + 1).unwrap_or(c) }
}

pub fn type_text(text: &str, st: &Style) {
    let mut rng = rand::thread_rng();
    let cs: Vec<char> = text.chars().collect();
    let mut i = 0;
    let base = (60_000.0 / (st.wpm.max(20.0) * 5.0)) as u64;

    while i < cs.len() {
        let c = cs[i];

        if let Some(cl) = pair_of(c) {
            if i + 1 < cs.len() && cs[i + 1] == cl {
                send_char(c);
                pause(base + rng.gen_range(0..base.max(1)));
                i += 2;
                continue;
            }
        }

        if c == '\n' {
            send_vk(VK_RETURN);
            i += 1;
            pause(rng.gen_range(28..80));
            // Auto-indent typically re-creates leading spaces; skip the ones
            // already in the text so indentation is not doubled.
            while i < cs.len() && cs[i] == ' ' { i += 1; }
            continue;
        }

        if rng.gen::<f32>() < st.typo_rate && c.is_alphanumeric() {
            send_char(wrong_char(c));
            pause(rng.gen_range(90..200));
            send_vk(VK_BACK);
            pause(rng.gen_range(55..130));
        }

        send_char(c);
        i += 1;

        let mut d = base + rng.gen_range(0..(base / 2 + 1));
        if st.pause_punct && matches!(c, '.' | ',' | ';' | ')' | '}') { d += rng.gen_range(120..400); }
        if rng.gen::<f32>() < 0.03 { d += rng.gen_range(400..1400); }
        pause(d);
    }
}

#[cfg(test)]
mod tests {
    use super::wrong_char;

    #[test]
    fn typo_char_differs_and_wraps() {
        assert_ne!(wrong_char('a'), 'a');
        assert_eq!(wrong_char('z'), 'a');
    }
}
