//! Human-paced synthetic typing via `SendInput`.
//!
//! Design rules:
//! * printable ASCII goes out as a real VK + scan code (+ SHIFT when needed), so
//!   `keydown.keyCode` is non-zero and matches a physical keyboard; Unicode
//!   events are reserved for non-ASCII only.
//! * inter-key latency is log-normal, not uniform, with word-boundary and
//!   line-start pauses plus a burst floor.
//! * typos are keyboard-adjacent, and 35% of them are corrected *late* (a few
//!   more characters are typed before the backspaces), which is what real
//!   humans do and what a keystroke-replay review expects to see.
//! * `review` walks back and then returns the caret to the end.
//! * aborts on foreground change, on `abort()`, and on any `SendInput` shortfall.

use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::thread::sleep;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

static ABORT: AtomicBool = AtomicBool::new(false);
static ACTIVE: AtomicBool = AtomicBool::new(false);
static SENT: AtomicU32 = AtomicU32::new(0);

pub fn abort() {
    ABORT.store(true, Ordering::SeqCst);
}
pub fn is_active() -> bool {
    ACTIVE.load(Ordering::SeqCst)
}
pub fn progress() -> u32 {
    SENT.load(Ordering::SeqCst)
}

#[derive(Debug, Clone, Copy)]
pub struct Style {
    pub wpm: f32,
    pub typo_rate: f32,
    pub pause_punct: bool,
    pub autopair: bool,
    pub autoindent: bool,
    pub review: bool,
    pub spaces_for_tab: u8,
    pub seed: u64,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            wpm: 62.0,
            typo_rate: 0.022,
            pause_punct: true,
            autopair: false,   // editor-dependent: default OFF
            autoindent: false, // editor-dependent: default OFF
            review: true,
            spaces_for_tab: 4,
            seed: 0,
        }
    }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Report {
    pub keystrokes: u32,
    pub chars: usize,
    pub ms: u64,
    pub aborted: bool,
    pub reason: Option<String>,
}

const VK_SHIFT_K: VIRTUAL_KEY = VIRTUAL_KEY(0x10);
const SCAN_SHIFT: u16 = 0x2A;

fn is_extended(vk: VIRTUAL_KEY) -> bool {
    matches!(
        vk.0,
        0x21..=0x28 | 0x2D..=0x2E | 0x5B | 0x5C | 0x5D | 0x6F | 0xA3 | 0xA5
    )
}

fn key_ev(vk: VIRTUAL_KEY, scan: u16, up: bool, ext: bool) -> INPUT {
    let mut flags = KEYBD_EVENT_FLAGS(0);
    if up {
        flags |= KEYEVENTF_KEYUP;
    }
    if ext {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn unicode_ev(c: char, up: bool) -> INPUT {
    let mut flags = KEYEVENTF_UNICODE;
    if up {
        flags |= KEYEVENTF_KEYUP;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(0),
                wScan: c as u16,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn send(evs: &[INPUT]) -> Result<(), String> {
    let n = unsafe { SendInput(evs, std::mem::size_of::<INPUT>() as i32) } as usize;
    if n != evs.len() {
        return Err(format!(
            "SendInput inserted {n}/{} (secure desktop?)",
            evs.len()
        ));
    }
    Ok(())
}

/// Resolve a character to (VK, needs-shift). `None` = not on the layout.
fn resolve(c: char) -> Option<(VIRTUAL_KEY, bool)> {
    let r = unsafe { VkKeyScanW(c as u16) };
    if r == -1 {
        return None;
    }
    let vk = VIRTUAL_KEY((r as u16) & 0xFF);
    let shift = ((r as u16) >> 8) & 0x1 != 0;
    if vk.0 == 0 {
        return None;
    }
    Some((vk, shift))
}

fn scan_of(vk: VIRTUAL_KEY) -> u16 {
    let s = unsafe { MapVirtualKeyW(vk.0 as u32, MAPVK_VK_TO_VSC) } as u16;
    if s == 0 {
        vk.0
    } else {
        s
    }
}

fn press_char(c: char) -> Result<(), String> {
    // Count one per keypress, not per INPUT event (shifted chars send 4 events).
    let r = match resolve(c) {
        Some((vk, shift)) => {
            let scan = scan_of(vk);
            let ext = is_extended(vk);
            if shift {
                send(&[
                    key_ev(VK_SHIFT_K, SCAN_SHIFT, false, false),
                    key_ev(vk, scan, false, ext),
                    key_ev(vk, scan, true, ext),
                    key_ev(VK_SHIFT_K, SCAN_SHIFT, true, false),
                ])
            } else {
                send(&[
                    key_ev(vk, scan, false, ext),
                    key_ev(vk, scan, true, ext),
                ])
            }
        }
        None => send(&[unicode_ev(c, false), unicode_ev(c, true)]),
    };
    r?;
    SENT.fetch_add(1, Ordering::SeqCst);
    Ok(())
}

fn press_vk(vk: VIRTUAL_KEY) -> Result<(), String> {
    let scan = scan_of(vk);
    let ext = is_extended(vk);
    send(&[key_ev(vk, scan, false, ext), key_ev(vk, scan, true, ext)])?;
    SENT.fetch_add(1, Ordering::SeqCst);
    Ok(())
}

fn neighbour(c: char) -> Option<char> {
    let n = match c.to_ascii_lowercase() {
        'q' => "wa",
        'w' => "qes",
        'e' => "wrd",
        'r' => "etf",
        't' => "ryg",
        'y' => "tuh",
        'u' => "yij",
        'i' => "uok",
        'o' => "ipl",
        'p' => "ol",
        'a' => "qsz",
        's' => "awdx",
        'd' => "sefc",
        'f' => "drgv",
        'g' => "fthb",
        'h' => "gyjn",
        'j' => "hukm",
        'k' => "jil",
        'l' => "kop",
        'z' => "asx",
        'x' => "zsdc",
        'c' => "xdfv",
        'v' => "cfgb",
        'b' => "vghn",
        'n' => "bhjm",
        'm' => "njk",
        '1' => "2q",
        '2' => "13w",
        '3' => "24e",
        '4' => "35r",
        '5' => "46t",
        '6' => "57y",
        '7' => "68u",
        '8' => "79i",
        '9' => "80o",
        '0' => "9p",
        _ => return None,
    };
    let pick = n.as_bytes()[0] as char; // deterministic; caller may vary
    Some(if c.is_ascii_uppercase() {
        pick.to_ascii_uppercase()
    } else {
        pick
    })
}

fn normalise(text: &str, spaces_for_tab: u8) -> Vec<char> {
    let mut out = Vec::with_capacity(text.len());
    let mut at_line_start = true;
    for c in text.replace("\r\n", "\n").replace('\r', "\n").chars() {
        if c == '\t' && at_line_start {
            let n = spaces_for_tab.max(1) as usize;
            out.resize(out.len() + n, ' ');
            continue;
        }
        at_line_start = c == '\n';
        out.push(c);
    }
    out
}

pub fn type_text(text: &str, st: &Style) -> Result<Report, String> {
    let target = unsafe { GetForegroundWindow() };
    type_text_into(text, st, target)
}

/// Type into `target`. Fails fast if it is not foreground.
pub fn type_text_into(text: &str, st: &Style, target: HWND) -> Result<Report, String> {
    if target.0.is_null() {
        return Err("no target window to type into".into());
    }
    if unsafe { GetForegroundWindow() } != target {
        return Err("target window is not foreground".into());
    }
    // Claim the typer atomically so two hotkey presses cannot interleave.
    if ACTIVE
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Err("already typing".into());
    }
    ABORT.store(false, Ordering::SeqCst);
    SENT.store(0, Ordering::SeqCst);
    let started = Instant::now();

    let result = type_inner(text, st, target);
    ACTIVE.store(false, Ordering::SeqCst);

    let (aborted, chars, reason) = result?;
    Ok(Report {
        keystrokes: SENT.load(Ordering::SeqCst),
        chars,
        ms: started.elapsed().as_millis() as u64,
        aborted,
        reason,
    })
}

fn type_inner(text: &str, st: &Style, target: HWND) -> Result<(bool, usize, Option<String>), String> {
    let cs = normalise(text, st.spaces_for_tab);
    if cs.is_empty() {
        return Ok((false, 0, None));
    }

    let mut rng: StdRng = if st.seed == 0 {
        StdRng::from_entropy()
    } else {
        StdRng::seed_from_u64(st.seed)
    };
    // `target` was claimed/verified foreground by type_text_into; the focus
    // guard below re-checks it periodically against this captured HWND.

    let base = (60_000.0 / (st.wpm.clamp(20.0, 140.0) * 5.0)).max(12.0);
    let sigma = 0.42_f64;

    let mut i = 0usize;
    let mut guard = 0u32;
    let mut burst = 0u32;

    macro_rules! delay {
        ($ms:expr) => {{
            // Callers pass ints and floats (base is f32); normalise to f64.
            let ms = ($ms) as f64;
            if ms > 0.0 {
                let total = Duration::from_millis(ms as u64);
                let step = Duration::from_millis(10);
                let mut slept = Duration::ZERO;
                while slept < total {
                    if ABORT.load(Ordering::SeqCst) {
                        return Ok((true, i, Some("aborted by user".into())));
                    }
                    sleep(step.min(total - slept));
                    slept += step;
                }
            }
        }};
    }

    macro_rules! check_focus {
        () => {{
            guard += 1;
            if guard % 12 == 0 {
                if ABORT.load(Ordering::SeqCst) {
                    return Ok((true, i, Some("aborted by user".into())));
                }
                if unsafe { GetForegroundWindow() } != target {
                    return Ok((true, i, Some("foreground window changed".into())));
                }
            }
        }};
    }

    while i < cs.len() {
        let c = cs[i];

        // Autopair: only skip a closer when the editor just inserted it.
        if st.autopair && matches!(c, '(' | '[' | '{') {
            let closer = match c {
                '(' => ')',
                '[' => ']',
                _ => '}',
            };
            if cs.get(i + 1) == Some(&closer) {
                press_char(c)?;
                i += 2;
                let extra = rng.gen_range(0..(base as u64).max(1));
                delay!((base as u64) + extra);
                continue;
            }
        }

        if c == '\n' {
            press_vk(VK_RETURN)?;
            i += 1;
            delay!(rng.gen_range(150..420));
            if st.autoindent {
                while i < cs.len() && cs[i] == ' ' {
                    i += 1;
                }
            }
            burst = 0;
            continue;
        }

        // Typo, possibly corrected late.
        let mut typed_extra = 0usize;
        let mut late: Vec<char> = Vec::new();
        let mut corrected_late = false;

        if rng.gen::<f32>() < st.typo_rate && c.is_ascii_alphanumeric() {
            if let Some(w) = neighbour(c) {
                let late_fix = rng.gen::<f32>() < 0.35;
                press_char(w)?;
                if late_fix {
                    let k = rng.gen_range(1..=3usize);
                    for _ in 0..k {
                        let n = *cs.get(i + 1 + typed_extra).unwrap_or(&' ');
                        if n == '\n' {
                            break;
                        }
                        press_char(n)?;
                        late.push(n);
                        typed_extra += 1;
                        delay!(base * 0.9);
                    }
                    delay!(rng.gen_range(220..560));
                    check_focus!();
                    for _ in 0..(late.len() + 1) {
                        press_vk(VK_BACK)?;
                    }
                    delay!(rng.gen_range(70..170));
                    // Retype the intended char first, then the late chars:
                    // retyping them first would leave them before `c`.
                    press_char(c)?;
                    corrected_late = true;
                    for n in &late {
                        press_char(*n)?;
                        delay!(base * 0.85);
                    }
                    i += typed_extra + 1;
                } else {
                    delay!(rng.gen_range(90..210));
                    press_vk(VK_BACK)?;
                    delay!(rng.gen_range(55..140));
                }
            }
        }

        if !corrected_late {
            check_focus!();
            press_char(c)?;
            i += 1;
        }
        // Late correction already advanced `i` past `c` and the retyped chars;
        // the delay below still polls ABORT, and check_focus runs next char.

        // Latency: log-normal body, burst floor, word and punctuation pauses.
        let mut d = if burst > 0 {
            burst -= 1;
            rng.gen_range(0..9) as f64
        } else {
            let z = {
                let u1: f64 = rng.gen_range(1e-9..1.0);
                let u2: f64 = rng.gen_range(0.0..1.0);
                (-2.0 * u1.ln()).sqrt() * (2.0 * std::f64::consts::PI * u2).cos()
            };
            (base as f64 * (sigma * z).exp()).clamp(base as f64 * 0.45, base as f64 * 2.8)
        };

        if rng.gen::<f32>() < 0.12 {
            burst = rng.gen_range(2..5);
        }

        if st.pause_punct && matches!(c, '.' | ',' | ';' | ':' | ')' | '}') {
            d += rng.gen_range(110..380) as f64;
        }
        if c == ' ' && cs.get(i).is_some_and(|n| n.is_ascii_alphanumeric()) {
            d += rng.gen_range(20..110) as f64;
        }
        if rng.gen::<f32>() < 0.03 {
            d += rng.gen_range(400..1400) as f64;
        }

        delay!(d as u64);
    }

    if st.review {
        let lines = cs.iter().filter(|c| **c == '\n').count();
        let up = lines.min(6);
        for _ in 0..up {
            press_vk(VK_UP)?;
            delay!(rng.gen_range(160..420));
        }
        for _ in 0..up {
            press_vk(VK_DOWN)?;
            delay!(rng.gen_range(120..300));
        }
        // UP clamps the caret to the shorter line; DOWN does not restore the
        // column, so without this the next character lands at the wrong indent.
        press_vk(VK_END)?;
        delay!(rng.gen_range(90..220));
    }

    Ok((false, i, None))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tabs_become_spaces_at_line_start_only() {
        let v = normalise("a\tb\n\tc", 4);
        let s: String = v.iter().collect();
        assert_eq!(s, "a\tb\n    c");
    }

    #[test]
    fn crlf_is_normalised() {
        let s: String = normalise("a\r\nb\r\n", 4).iter().collect();
        assert_eq!(s, "a\nb\n");
    }

    #[test]
    fn neighbours_are_adjacent_and_case_preserving() {
        assert_eq!(neighbour('D'), Some('S'));
        assert_eq!(neighbour('q'), Some('w'));
        assert_eq!(neighbour('#'), None);
    }
}
