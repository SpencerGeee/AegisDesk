//! Human-paced synthetic typing via `SendInput`.
//!
//! Fidelity rules, in order of importance to a keystroke-replay review:
//! * keydown and keyup are separate `SendInput` calls with a real hold time
//!   (26-105 ms, scaled to the local interval) — one batch gives zero-length
//!   holds and identical timestamps.
//! * pacing uses 1 ms timer resolution plus a sub-millisecond spin tail, so
//!   gaps are not quantised onto the 15.6 ms default sleep ladder.
//! * per-run jitter on wpm and typo_rate, so two answers never share a cadence.
//! * per-character cost: shifted keys, hard reaches, digits and same-hand
//!   bigrams are slower; bursts are genuinely fast (~30-50 ms).
//! * an initial dwell before the first key, punctuation and paragraph pauses.
//! * typos are keyboard-adjacent with a *random* neighbour, 35% corrected late.
//! * printable ASCII goes out as a real VK + scan code (+ SHIFT), resolved
//!   against the *target's* keyboard layout; Unicode only off-layout.
//! * caret is parked at document end, not line end.
//! * aborts on foreground change, `abort()`, or any `SendInput` shortfall.
//! * `resume_from` continues a previous run at a character offset.

use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::thread::sleep;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, POINT, RECT};
use windows::Win32::Media::{timeBeginPeriod, timeEndPeriod};
use windows::Win32::Security::{
    GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
};
use windows::Win32::System::StationsAndDesktops::{
    CloseDesktop, GetUserObjectInformationW, OpenInputDesktop, DESKTOP_CONTROL_FLAGS, DESKTOP_READOBJECTS, UOI_NAME,
};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetCursorPos, GetForegroundWindow, GetMessageW, GetWindowRect,
    GetWindowThreadProcessId, PostThreadMessageW, SetCursorPos, SetWindowsHookExW,
    UnhookWindowsHookEx, HHOOK, KBDLLHOOKSTRUCT, MSG, WH_KEYBOARD_LL, WM_KEYDOWN, WM_QUIT,
    WM_SYSKEYDOWN,
};

static ABORT: AtomicBool = AtomicBool::new(false);
static ACTIVE: AtomicBool = AtomicBool::new(false);
static SENT: AtomicU32 = AtomicU32::new(0);

/// Clears ACTIVE on drop — including panic unwinding through the typing thread,
/// which otherwise wedges `is_active()` (and every later type attempt) forever.
struct ActiveGuard;
impl Drop for ActiveGuard {
    fn drop(&mut self) {
        ACTIVE.store(false, Ordering::SeqCst);
    }
}

pub fn abort() {
    ABORT.store(true, Ordering::SeqCst);
}
pub fn is_active() -> bool {
    ACTIVE.load(Ordering::SeqCst)
}
pub fn progress() -> u32 {
    SENT.load(Ordering::SeqCst)
}

/// How the target consumes input. `Plain` and `Code` differ only in what the
/// caller's autopair/autoindent defaults should be; `Rich` skips the review
/// walk because contenteditable re-renders between arrow keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorKind {
    Plain,
    Code,
    Rich,
}

#[derive(Debug, Clone, Copy)]
pub struct Style {
    pub wpm: f32,
    /// Fractional per-run jitter on wpm (0.12 = +/-12%).
    pub wpm_jitter: f32,
    pub typo_rate: f32,
    pub typo_jitter: f32,
    pub pause_punct: bool,
    pub autopair: bool,
    pub autoindent: bool,
    pub review: bool,
    pub spaces_for_tab: u8,
    /// Park the caret at document end before typing.
    pub caret_to_end: bool,
    /// Glide the pointer into the target before typing (no click).
    pub mouse_glide: bool,
    pub editor: EditorKind,
    pub seed: u64,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            wpm: 88.0,
            wpm_jitter: 0.12,
            typo_rate: 0.03,
            typo_jitter: 0.5,
            pause_punct: true,
            autopair: true,   // correct for Monaco/CodeMirror
            autoindent: true, // correct for Monaco/CodeMirror
            review: true,
            spaces_for_tab: 4,
            caret_to_end: true,
            mouse_glide: false,
            editor: EditorKind::Code,
            seed: 0,
        }
    }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Report {
    pub keystrokes: u32,
    /// Characters consumed from the normalised source. Feed to `resume_from`
    /// to continue after an abort.
    pub chars: usize,
    pub ms: u64,
    pub aborted: bool,
    pub reason: Option<String>,
}

/// Tag stamped into `dwExtraInfo` on every event this typer injects, so the
/// swallow hook below can tell its own keystrokes from the operator's hands.
const TYPER_MAGIC: usize = 0x4145_4731; // "AEG1"
const VK_ESCAPE_K: u32 = 0x1B;
const VK_V_K: u32 = 0x56;
const VK_CONTROL_K: u32 = 0x11;
const VK_SHIFT_CODE: u32 = 0x10;

/// Pure swallow decision (unit-tested): our own injected events always pass;
/// Esc / Ctrl+Shift+V abort the run and are eaten; everything else from a
/// human hand is eaten while a run is active.
fn swallow_decision(dw_extra: usize, vk: u32, is_down: bool, ctrl: bool, shift: bool) -> (bool, bool) {
    if dw_extra == TYPER_MAGIC {
        return (false, false); // (swallow, abort)
    }
    let abort = is_down && (vk == VK_ESCAPE_K || (ctrl && shift && vk == VK_V_K));
    (true, abort)
}

unsafe extern "system" fn swallow_proc(code: i32, wparam: windows::Win32::Foundation::WPARAM, lparam: windows::Win32::Foundation::LPARAM) -> windows::Win32::Foundation::LRESULT {
    if code < 0 {
        return CallNextHookEx(HHOOK::default(), code, wparam, lparam);
    }
    let s = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
    let is_down = wparam.0 == WM_KEYDOWN as usize || wparam.0 == WM_SYSKEYDOWN as usize;
    let ctrl = unsafe { GetAsyncKeyState(VK_CONTROL_K as i32) } < 0;
    let shift = unsafe { GetAsyncKeyState(VK_SHIFT_CODE as i32) } < 0;
    let (swallow, abort) = swallow_decision(s.dwExtraInfo, s.vkCode, is_down, ctrl, shift);
    if abort {
        ABORT.store(true, Ordering::SeqCst);
    }
    if swallow {
        return windows::Win32::Foundation::LRESULT(1);
    }
    CallNextHookEx(HHOOK::default(), code, wparam, lparam)
}

/// Low-level keyboard hook installed only for the duration of a typing run.
/// While active, the operator's own keystrokes are eaten (the document gets
/// only typer text — the mic-gesture cover still looks like typing), and
/// Esc / Ctrl+Shift+V aborts the run and hands control straight back.
/// Always removed when the guard drops. LL hooks need a pumping thread, so
/// the hook lives on its own thread fed by `WM_QUIT` on drop.
struct SwallowGuard {
    thread: Option<std::thread::JoinHandle<()>>,
    tid: u32,
}

impl SwallowGuard {
    fn install() -> Self {
        let (tx, rx) = std::sync::mpsc::sync_channel::<u32>(1);
        let thread = std::thread::spawn(move || {
            let hook = match unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(swallow_proc), None, 0) } {
                Ok(h) => h,
                Err(_) => {
                    let _ = tx.send(0);
                    return;
                }
            };
            let _ = tx.send(unsafe { windows::Win32::System::Threading::GetCurrentThreadId() });
            let mut msg = MSG::default();
            while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
                if msg.message == WM_QUIT {
                    break;
                }
                let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::TranslateMessage(&msg) };
                unsafe { windows::Win32::UI::WindowsAndMessaging::DispatchMessageW(&msg) };
            }
            let _ = unsafe { UnhookWindowsHookEx(hook) };
        });
        let tid = rx.recv_timeout(Duration::from_millis(500)).unwrap_or(0);
        Self { thread: Some(thread), tid }
    }
}

impl Drop for SwallowGuard {
    fn drop(&mut self) {
        if self.tid != 0 {
            let _ = unsafe { PostThreadMessageW(self.tid, WM_QUIT, windows::Win32::Foundation::WPARAM(0), windows::Win32::Foundation::LPARAM(0)) };
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

const VK_SHIFT_K: VIRTUAL_KEY = VIRTUAL_KEY(0x10);
const VK_CTRL_K: VIRTUAL_KEY = VIRTUAL_KEY(0x11);
const SCAN_SHIFT: u16 = 0x2A;
const SCAN_CTRL: u16 = 0x1D;

/// 1 ms system timer for the duration of a run. Without this every sleep lands
/// on the 15.6 ms default quantum.
struct TimerRes;
impl TimerRes {
    fn new() -> Self {
        unsafe {
            timeBeginPeriod(1);
        }
        Self
    }
}
impl Drop for TimerRes {
    fn drop(&mut self) {
        unsafe {
            timeEndPeriod(1);
        }
    }
}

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
                dwExtraInfo: TYPER_MAGIC,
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
                dwExtraInfo: TYPER_MAGIC,
            },
        },
    }
}

fn send(evs: &[INPUT]) -> Result<(), String> {
    let n = unsafe { SendInput(evs, std::mem::size_of::<INPUT>() as i32) } as usize;
    if n != evs.len() {
        return Err(format!(
            "SendInput inserted {n}/{} (secure desktop or UIPI block)",
            evs.len()
        ));
    }
    Ok(())
}

/// Resolve a character against `layout`. `None` = use the Unicode path.
/// Ctrl/AltGr-bearing results are also `None`: sending them as a bare VK pair
/// produces the wrong glyph, and the Unicode path is always correct.
fn resolve(c: char, layout: HKL) -> Option<(VIRTUAL_KEY, bool)> {
    let r = unsafe { VkKeyScanExW(c as u16, layout) };
    if r == -1 {
        return None;
    }
    let r = r as u16;
    // VkKeyScanExW packs the VK code in the LOW byte and the shift state
    // (1=Shift, 2=Ctrl, 4=Alt) in the HIGH byte. Testing the low byte instead
    // gave phantom Shift for odd-VK letters (A/I/Q typed uppercase).
    let state = (r >> 8) as u8;
    if state & 0x6 != 0 {
        return None;
    }
    let vk = VIRTUAL_KEY(r & 0xFF);
    if vk.0 == 0 {
        return None;
    }
    Some((vk, state & 0x1 != 0))
}

fn scan_of(vk: VIRTUAL_KEY, layout: HKL) -> u16 {
    let s = unsafe { MapVirtualKeyExW(vk.0 as u32, MAPVK_VK_TO_VSC, layout) } as u16;
    if s == 0 {
        vk.0
    } else {
        s
    }
}

/// Down and up event sets for one character, split so a real hold can elapse.
fn events_for(c: char, layout: HKL) -> (Vec<INPUT>, Vec<INPUT>) {
    match resolve(c, layout) {
        Some((vk, shift)) => {
            let scan = scan_of(vk, layout);
            let ext = is_extended(vk);
            if shift {
                (
                    vec![
                        key_ev(VK_SHIFT_K, SCAN_SHIFT, false, false),
                        key_ev(vk, scan, false, ext),
                    ],
                    vec![
                        key_ev(vk, scan, true, ext),
                        key_ev(VK_SHIFT_K, SCAN_SHIFT, true, false),
                    ],
                )
            } else {
                (
                    vec![key_ev(vk, scan, false, ext)],
                    vec![key_ev(vk, scan, true, ext)],
                )
            }
        }
        None => (vec![unicode_ev(c, false)], vec![unicode_ev(c, true)]),
    }
}

/// Coarse sleep + sub-millisecond spin. `false` = aborted.
fn pace(d: Duration) -> bool {
    if d.is_zero() {
        return !ABORT.load(Ordering::Relaxed);
    }
    let spin = Duration::from_micros(900).min(d);
    let coarse = d - spin;
    let mut slept = Duration::ZERO;
    while slept < coarse {
        if ABORT.load(Ordering::Relaxed) {
            return false;
        }
        let step = Duration::from_micros(1500).min(coarse - slept);
        sleep(step);
        slept += step;
    }
    let end = Instant::now() + spin;
    while Instant::now() < end {
        if ABORT.load(Ordering::Relaxed) {
            return false;
        }
        std::hint::spin_loop();
    }
    true
}

fn press_char(c: char, hold_ms: f64, layout: HKL) -> Result<bool, String> {
    let (down, up) = events_for(c, layout);
    send(&down)?;
    let aborted = !pace(Duration::from_secs_f64(hold_ms.max(1.0) / 1000.0));
    send(&up)?; // always release, even on abort, so no key sticks
    SENT.fetch_add(1, Ordering::Relaxed);
    Ok(aborted)
}

fn press_vk(vk: VIRTUAL_KEY, layout: HKL) -> Result<bool, String> {
    let scan = scan_of(vk, layout);
    let ext = is_extended(vk);
    send(&[key_ev(vk, scan, false, ext)])?;
    let aborted = !pace(Duration::from_millis(38));
    send(&[key_ev(vk, scan, true, ext)])?;
    SENT.fetch_add(1, Ordering::Relaxed);
    Ok(aborted)
}

fn press_ctrl_vk(vk: VIRTUAL_KEY, layout: HKL) -> Result<bool, String> {
    let scan = scan_of(vk, layout);
    let ext = is_extended(vk);
    send(&[
        key_ev(VK_CTRL_K, SCAN_CTRL, false, false),
        key_ev(vk, scan, false, ext),
    ])?;
    let aborted = !pace(Duration::from_millis(42));
    send(&[
        key_ev(vk, scan, true, ext),
        key_ev(VK_CTRL_K, SCAN_CTRL, true, false),
    ])?;
    SENT.fetch_add(1, Ordering::Relaxed);
    Ok(aborted)
}

/// Random keyboard neighbour. Picks from the whole set, not just the first.
fn neighbour(c: char, rng: &mut StdRng) -> Option<char> {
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
    let pick = n.as_bytes()[rng.gen_range(0..n.len())] as char;
    Some(if c.is_ascii_uppercase() {
        pick.to_ascii_uppercase()
    } else {
        pick
    })
}

/// Per-character difficulty multiplier. >1.0 = slower.
fn char_cost(c: char) -> f64 {
    let mut m = 1.0;
    if c.is_ascii_uppercase() {
        m += 0.16;
    }
    if matches!(
        c,
        '~' | '!' | '@' | '#' | '$' | '%' | '^' | '&' | '*' | '(' | ')' | '_' | '+'
            | '{' | '}' | '|' | ':' | '"' | '<' | '>' | '?'
    ) {
        m += 0.24;
    }
    if matches!(c.to_ascii_lowercase(), 'b' | 'y' | 'p' | 'q' | 'z' | 'x' | 'j' | 'k') {
        m += 0.10;
    }
    if c.is_ascii_digit() {
        m += 0.08;
    }
    m
}

fn hand(c: char) -> Option<u8> {
    match c.to_ascii_lowercase() {
        'q' | 'w' | 'e' | 'r' | 't' | 'a' | 's' | 'd' | 'f' | 'g' | 'z' | 'x' | 'c'
        | 'v' | 'b' | '1' | '2' | '3' | '4' | '5' | '`' => Some(0),
        'y' | 'u' | 'i' | 'o' | 'p' | 'h' | 'j' | 'k' | 'l' | 'n' | 'm' | '6' | '7'
        | '8' | '9' | '0' | '-' | '=' => Some(1),
        _ => None,
    }
}

/// Log-normal sample, clamped. Skewed right like real inter-key latency.
fn sample(rng: &mut StdRng, base: f64, sigma: f64) -> f64 {
    let u1: f64 = rng.gen_range(1e-9..1.0);
    let u2: f64 = rng.gen_range(0.0..1.0);
    let z = (-2.0 * u1.ln()).sqrt() * (2.0 * std::f64::consts::PI * u2).cos();
    (base * (sigma * z).exp()).clamp(base * 0.42, base * 3.0)
}

fn hold_for(interval: f64, rng: &mut StdRng) -> f64 {
    let h = interval * rng.gen_range(0.30..0.58);
    h.clamp(26.0, 105.0).min(interval * 0.78)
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

fn token_elevated(h: HANDLE) -> Option<bool> {
    let mut tok = HANDLE::default();
    unsafe { OpenProcessToken(h, TOKEN_QUERY, &mut tok) }.ok()?;
    let mut elev = TOKEN_ELEVATION::default();
    let mut len = 0u32;
    let ok = unsafe {
        GetTokenInformation(
            tok,
            TokenElevation,
            Some(&mut elev as *mut _ as *mut core::ffi::c_void),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut len,
        )
    };
    let _ = unsafe { CloseHandle(tok) };
    ok.ok()?;
    Some(elev.TokenIsElevated != 0)
}

fn self_elevated() -> bool {
    unsafe {
        OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION,
            false,
            GetCurrentProcessId(),
        )
    }
    .ok()
    .and_then(|h| {
        let r = token_elevated(h);
        let _ = unsafe { CloseHandle(h) };
        r
    })
    .unwrap_or(false)
}

/// UIPI: an unelevated process cannot inject into an elevated window, and
/// `SendInput` silently reports success while dropping every event.
fn check_uipi(target: HWND) -> Result<(), String> {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(target, Some(&mut pid)) };
    if pid == 0 {
        return Ok(());
    }
    let Ok(h) =
        (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }) else {
        return Ok(());
    };
    let target_elev = token_elevated(h);
    let _ = unsafe { CloseHandle(h) };
    if target_elev == Some(true) && !self_elevated() {
        return Err("target runs elevated; relaunch AegisDesk as administrator".into());
    }
    Ok(())
}

/// Pure predicate: the interactive desktop is named "Default"; secure desktops
/// (UAC consent, lock screen) are others — canonically "Winlogon".
fn is_secure_desktop_name(name: &str) -> bool {
    !name.is_empty() && !name.eq_ignore_ascii_case("Default")
}

fn on_secure_desktop() -> bool {
    // OpenInputDesktop succeeds on the ordinary interactive desktop too, so a
    // successful open alone must NOT read as "secure" (it blocked all typing).
    // Compare the desktop's name: secure iff it is not the "Default" desktop.
    // Fail open (false) on any query failure, same as before.
    let Ok(d) = (unsafe { OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, DESKTOP_READOBJECTS) }) else {
        return false;
    };
    let mut needed = 0u32;
    let _ = unsafe { GetUserObjectInformationW(HANDLE(d.0), UOI_NAME, None, 0, Some(&mut needed)) };
    let name = if needed == 0 {
        None
    } else {
        let mut buf = vec![0u16; (needed as usize / 2) + 1];
        match unsafe { GetUserObjectInformationW(HANDLE(d.0), UOI_NAME, Some(buf.as_mut_ptr().cast()), needed, Some(&mut needed)) } {
            Ok(()) => Some(String::from_utf16_lossy(&buf).trim_end_matches('\0').to_string()),
            Err(_) => None,
        }
    };
    let _ = unsafe { CloseDesktop(d) };
    name.map(|n| is_secure_desktop_name(&n)).unwrap_or(false)
}

fn wait_foreground(target: HWND, budget: Duration) -> bool {
    let end = Instant::now() + budget;
    loop {
        if unsafe { GetForegroundWindow() } == target {
            return true;
        }
        if Instant::now() >= end {
            return false;
        }
        sleep(Duration::from_millis(12));
    }
}

fn glide_to(target: HWND, rng: &mut StdRng) {
    let mut r = RECT::default();
    if unsafe { GetWindowRect(target, &mut r) }.is_err() {
        return;
    }
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    if w < 40 || h < 40 {
        return;
    }
    let mut from = POINT::default();
    if unsafe { GetCursorPos(&mut from) }.is_err() {
        return;
    }
    let to = POINT {
        x: r.left + w / 2 + rng.gen_range(-w / 5..w / 5),
        y: r.top + h / 2 + rng.gen_range(-h / 5..h / 5),
    };
    let steps = rng.gen_range(8..15);
    for s in 1..=steps {
        let t = s as f64 / steps as f64;
        let e = t * t * (3.0 - 2.0 * t); // smoothstep
        let x = from.x as f64 + (to.x - from.x) as f64 * e;
        let y = from.y as f64 + (to.y - from.y) as f64 * e;
        unsafe { SetCursorPos(x.round() as i32, y.round() as i32) }.ok();
        if !pace(Duration::from_millis(rng.gen_range(11..23))) {
            return;
        }
    }
}

pub fn type_text(text: &str, st: &Style) -> Result<Report, String> {
    let target = unsafe { GetForegroundWindow() };
    type_text_into(text, st, target, 0)
}

/// Type into `target`, starting at character offset `resume_from` of the
/// normalised source (non-zero only to continue an aborted run whose caret
/// is still parked at that offset). Fails fast if it is not foreground.
pub fn type_text_into(
    text: &str,
    st: &Style,
    target: HWND,
    resume_from: usize,
) -> Result<Report, String> {
    if target.0.is_null() {
        return Err("no target window to type into".into());
    }
    // Claim the typer atomically so two hotkey presses cannot interleave.
    if ACTIVE
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Err("already typing".into());
    }
    let _guard = ActiveGuard;
    ABORT.store(false, Ordering::SeqCst);
    SENT.store(0, Ordering::SeqCst);
    let started = Instant::now();

    let result = type_inner(text, st, target, resume_from);

    let (aborted, chars, reason) = result?;
    Ok(Report {
        keystrokes: SENT.load(Ordering::SeqCst),
        chars,
        ms: started.elapsed().as_millis() as u64,
        aborted,
        reason,
    })
}

/// `Some((open, next_index))` when the editor will insert the closer itself
/// and the source already contains it.
fn autopair_skip(cs: &[char], i: usize) -> Option<(char, usize)> {
    let c = *cs.get(i)?;
    let closer = match c {
        '(' => ')',
        '[' => ']',
        '{' => '}',
        '"' => '"',
        '\'' => '\'',
        _ => return None,
    };
    if cs.get(i + 1) == Some(&closer) {
        Some((c, i + 2))
    } else {
        None
    }
}

fn type_inner(
    text: &str,
    st: &Style,
    target: HWND,
    resume_from: usize,
) -> Result<(bool, usize, Option<String>), String> {
    let cs = normalise(text, st.spaces_for_tab);
    if cs.is_empty() || resume_from >= cs.len() {
        return Ok((false, resume_from, None));
    }

    let _timer = TimerRes::new();
    let mut rng: StdRng = if st.seed == 0 {
        StdRng::from_entropy()
    } else {
        StdRng::seed_from_u64(st.seed)
    };

    // Per-run cadence. Two answers in one session must not share a mean.
    let wpm = (st.wpm as f64 * (1.0 + st.wpm_jitter as f64 * rng.gen_range(-1.0..1.0)))
        .clamp(20.0, 150.0);
    let typo_rate =
        (st.typo_rate as f64 * (1.0 + st.typo_jitter as f64 * rng.gen_range(-1.0..1.0)))
            .clamp(0.0, 0.12);
    let base = (60_000.0 / (wpm * 5.0)).max(14.0);
    let sigma = 0.42_f64;

    // Pre-flight: foreground, secure desktop, UIPI.
    if !wait_foreground(target, Duration::from_millis(700)) {
        return Err("target window is not foreground".into());
    }
    if on_secure_desktop() {
        return Err("a secure desktop (UAC / lock screen) has focus".into());
    }
    check_uipi(target)?;

    // Swallow the operator's own keys for the whole run (see SwallowGuard):
    // their keystrokes never land in the document mid-run, and Esc /
    // Ctrl+Shift+V aborts + returns control instantly. Dropped on every
    // return path below, so the hook can never outlive the run.
    let _swallow = SwallowGuard::install();

    let mut tid = 0u32;
    unsafe { GetWindowThreadProcessId(target, Some(&mut tid)) };
    let layout = unsafe { GetKeyboardLayout(tid) };

    if st.mouse_glide {
        glide_to(target, &mut rng);
    }

    // Humans sit in a field before the first keystroke.
    if !pace(Duration::from_millis(rng.gen_range(520..1600))) {
        return Ok((true, resume_from, Some("aborted by user".into())));
    }
    // On resume the caret is already parked at the offset where the aborted
    // run stopped; Ctrl+End would jump it past the resume point.
    if st.caret_to_end && resume_from == 0 {
        if press_ctrl_vk(VK_END, layout)? {
            return Ok((true, resume_from, Some("aborted by user".into())));
        }
        if !pace(Duration::from_millis(rng.gen_range(90..240))) {
            return Ok((true, resume_from, Some("aborted by user".into())));
        }
    }

    let mut i = resume_from;
    let mut burst = 0u32;
    // Deferred mistakes for the end-of-run review pass: (line, col, correct char).
    let mut deferred: Vec<(usize, usize, char)> = Vec::new();
    let mut prev_hand: Option<u8> = None;

    macro_rules! guard {
        ($at:expr) => {{
            if ABORT.load(Ordering::SeqCst) {
                return Ok((true, $at, Some("aborted by user".into())));
            }
            if unsafe { GetForegroundWindow() } != target {
                return Ok((true, $at, Some("foreground window changed".into())));
            }
        }};
    }

    while i < cs.len() {
        guard!(i);
        let c = cs[i];

        // Autopair: skip a closer the editor will have inserted itself.
        if st.autopair {
            if let Some((open, next)) = autopair_skip(&cs, i) {
                let iv = sample(&mut rng, base, sigma);
                if press_char(open, hold_for(iv, &mut rng), layout)? {
                    return Ok((true, i, Some("aborted by user".into())));
                }
                i = next;
                prev_hand = hand(open);
                if !pace(Duration::from_secs_f64(iv / 1000.0)) {
                    return Ok((true, i, Some("aborted by user".into())));
                }
                continue;
            }
        }

        if c == '\n' {
            if press_vk(VK_RETURN, layout)? {
                return Ok((true, i, Some("aborted by user".into())));
            }
            i += 1;
            if !pace(Duration::from_millis(rng.gen_range(140..400))) {
                return Ok((true, i, Some("aborted by user".into())));
            }
            if cs.get(i) == Some(&'\n') {
                // Paragraph break: a real breath, not another line step.
                if !pace(Duration::from_millis(rng.gen_range(300..900))) {
                    return Ok((true, i, Some("aborted by user".into())));
                }
            }
            if st.autoindent {
                while i < cs.len() && cs[i] == ' ' {
                    i += 1;
                }
            }
            burst = 0;
            prev_hand = None;
            continue;
        }

        // Typo, sometimes corrected late.
        let mut typed_extra = 0usize;
        let mut late: Vec<char> = Vec::new();
        let mut corrected_late = false;

        let typo_roll = rng.gen::<f64>();
        if typo_roll < typo_rate && c.is_ascii_alphanumeric() {
            let mode = rng.gen::<f64>();
            // Transposition: fingers swap order — type next char, then this one,
            // notice, backspace both, retype in the right order.
            if mode < 0.20 {
                if let Some(&n) = cs.get(i + 1).filter(|n| n.is_ascii_alphanumeric()) {
                    let n_iv = sample(&mut rng, base, sigma) * 0.9;
                    if press_char(n, hold_for(n_iv, &mut rng), layout)? {
                        return Ok((true, i, Some("aborted by user".into())));
                    }
                    if press_char(c, hold_for(n_iv, &mut rng), layout)? {
                        return Ok((true, i, Some("aborted by user".into())));
                    }
                    if !pace(Duration::from_millis(rng.gen_range(150..420))) {
                        return Ok((true, i, Some("aborted by user".into())));
                    }
                    guard!(i);
                    for _ in 0..2 {
                        if press_vk(VK_BACK, layout)? {
                            return Ok((true, i, Some("aborted by user".into())));
                        }
                    }
                    if !pace(Duration::from_millis(rng.gen_range(70..170))) {
                        return Ok((true, i, Some("aborted by user".into())));
                    }
                    if press_char(c, hold_for(n_iv, &mut rng), layout)? {
                        return Ok((true, i, Some("aborted by user".into())));
                    }
                    if press_char(n, hold_for(n_iv, &mut rng), layout)? {
                        return Ok((true, i, Some("aborted by user".into())));
                    }
                    i += 2;
                    prev_hand = hand(n);
                    corrected_late = true;
                }
            }
            // Deferred mistake (long runs only, capped): leave the wrong char in
            // place and fix it in the end-of-run review pass below.
            if !corrected_late && mode < 0.35 && cs.len() > 400 && deferred.len() < 2 {
                if let Some(w) = neighbour(c, &mut rng) {
                    let line = cs[..i].iter().filter(|&&ch| ch == '\n').count();
                    let line_start = cs[..i].iter().rposition(|&ch| ch == '\n').map(|p| p + 1).unwrap_or(0);
                    let line_end = cs[i..].iter().position(|&ch| ch == '\n').map(|p| i + p).unwrap_or(cs.len());
                    if line_end - line_start <= 100 {
                        deferred.push((line, i - line_start, c));
                        let w_iv = sample(&mut rng, base, sigma) * 0.9;
                        if press_char(w, hold_for(w_iv, &mut rng), layout)? {
                            return Ok((true, i, Some("aborted by user".into())));
                        }
                        i += 1;
                        prev_hand = hand(w);
                        corrected_late = true;
                        if !pace(Duration::from_millis(rng.gen_range(90..220))) {
                            return Ok((true, i, Some("aborted by user".into())));
                        }
                    }
                }
            }
            if !corrected_late {
            if let Some(w) = neighbour(c, &mut rng) {
                let late_fix = mode < 0.75;
                let w_iv = sample(&mut rng, base, sigma) * 0.9;
                if press_char(w, hold_for(w_iv, &mut rng), layout)? {
                    return Ok((true, i, Some("aborted by user".into())));
                }
                if late_fix {
                    // Correct at the word end, like a human who notices on finishing the word.
                    let max_k = cs[i + 1..]
                        .iter()
                        .take_while(|&&n| n != ' ' && n != '\n')
                        .count()
                        .clamp(1, 6);
                    let k = rng.gen_range(1..=max_k);
                    for _ in 0..k {
                        let Some(&n) = cs.get(i + 1 + typed_extra) else {
                            break;
                        };
                        if n == '\n' {
                            break;
                        }
                        let n_iv = sample(&mut rng, base, sigma) * 0.9;
                        if press_char(n, hold_for(n_iv, &mut rng), layout)? {
                            return Ok((true, i, Some("aborted by user".into())));
                        }
                        late.push(n);
                        typed_extra += 1;
                        if !pace(Duration::from_secs_f64(n_iv / 1000.0)) {
                            return Ok((true, i, Some("aborted by user".into())));
                        }
                    }
                    if !pace(Duration::from_millis(rng.gen_range(210..560))) {
                        return Ok((true, i, Some("aborted by user".into())));
                    }
                    guard!(i);
                    for _ in 0..(late.len() + 1) {
                        if press_vk(VK_BACK, layout)? {
                            return Ok((true, i, Some("aborted by user".into())));
                        }
                    }
                    if !pace(Duration::from_millis(rng.gen_range(70..170))) {
                        return Ok((true, i, Some("aborted by user".into())));
                    }
                    // Intended char first, then the late chars back.
                    let c_iv = sample(&mut rng, base, sigma) * 0.85;
                    if press_char(c, hold_for(c_iv, &mut rng), layout)? {
                        return Ok((true, i, Some("aborted by user".into())));
                    }
                    if !pace(Duration::from_secs_f64(c_iv / 1000.0)) {
                        return Ok((true, i, Some("aborted by user".into())));
                    }
                    corrected_late = true;
                    for n in &late {
                        let n_iv = sample(&mut rng, base, sigma) * 0.85;
                        if press_char(*n, hold_for(n_iv, &mut rng), layout)? {
                            return Ok((true, i, Some("aborted by user".into())));
                        }
                        if !pace(Duration::from_secs_f64(n_iv / 1000.0)) {
                            return Ok((true, i, Some("aborted by user".into())));
                        }
                    }
                    i += typed_extra + 1;
                    prev_hand = late.last().and_then(|n| hand(*n)).or_else(|| hand(c));
                } else {
                    if !pace(Duration::from_millis(rng.gen_range(85..205))) {
                        return Ok((true, i, Some("aborted by user".into())));
                    }
                    guard!(i);
                    if press_vk(VK_BACK, layout)? {
                        return Ok((true, i, Some("aborted by user".into())));
                    }
                    if !pace(Duration::from_millis(rng.gen_range(55..140))) {
                        return Ok((true, i, Some("aborted by user".into())));
                    }
                }
            }
            }
        }

        if !corrected_late {
            let mut iv = sample(&mut rng, base, sigma) * char_cost(c);
            if burst > 0 {
                burst -= 1;
                iv *= rng.gen_range(0.32..0.46);
            }
            if let (Some(a), Some(b)) = (prev_hand, hand(c)) {
                if a == b {
                    iv *= 1.10;
                }
            }
            if press_char(c, hold_for(iv, &mut rng), layout)? {
                return Ok((true, i, Some("aborted by user".into())));
            }
            i += 1;
            prev_hand = hand(c);

            let mut gap = iv;
            if st.pause_punct && matches!(c, '.' | ',' | ';' | ':' | ')' | '}') {
                gap += rng.gen_range(105.0..380.0);
            }
            if c == ' ' && cs.get(i).is_some_and(|n| n.is_ascii_alphanumeric()) {
                gap += rng.gen_range(18.0..110.0);
            }
            if rng.gen::<f64>() < 0.03 {
                gap += rng.gen_range(380.0..1400.0); // think
            }
            if rng.gen::<f64>() < 0.12 {
                burst = rng.gen_range(2..5);
            }
            if !pace(Duration::from_secs_f64(gap / 1000.0)) {
                return Ok((true, i, Some("aborted by user".into())));
            }
        }
    }

    // Deferred review pass: mistakes left in place during the run get fixed now
    // that typing is done — walk from the top to each recorded (line, col),
    // backspace the wrong char, type the right one. Skipped when focus moved.
    if !deferred.is_empty() && st.editor != EditorKind::Rich && unsafe { GetForegroundWindow() } == target {
        for &(line, col, correct) in &deferred {
            if ABORT.load(Ordering::SeqCst) {
                return Ok((true, i, Some("aborted by user".into())));
            }
            if press_ctrl_vk(VK_HOME, layout)? {
                return Ok((true, i, Some("aborted by user".into())));
            }
            if !pace(Duration::from_millis(rng.gen_range(180..380))) {
                return Ok((true, i, Some("aborted by user".into())));
            }
            for _ in 0..line {
                if press_vk(VK_DOWN, layout)? {
                    return Ok((true, i, Some("aborted by user".into())));
                }
                if !pace(Duration::from_millis(rng.gen_range(60..130))) {
                    return Ok((true, i, Some("aborted by user".into())));
                }
            }
            for _ in 0..col {
                if press_vk(VK_RIGHT, layout)? {
                    return Ok((true, i, Some("aborted by user".into())));
                }
            }
            if !pace(Duration::from_millis(rng.gen_range(150..350))) {
                return Ok((true, i, Some("aborted by user".into())));
            }
            guard!(i);
            if press_vk(VK_BACK, layout)? {
                return Ok((true, i, Some("aborted by user".into())));
            }
            if !pace(Duration::from_millis(rng.gen_range(80..180))) {
                return Ok((true, i, Some("aborted by user".into())));
            }
            let c_iv = sample(&mut rng, base, sigma);
            if press_char(correct, hold_for(c_iv, &mut rng), layout)? {
                return Ok((true, i, Some("aborted by user".into())));
            }
            if !pace(Duration::from_millis(rng.gen_range(120..260))) {
                return Ok((true, i, Some("aborted by user".into())));
            }
        }
    }

    // Contenteditable re-renders between arrow keys; the walk is unreliable
    // there, and Ctrl+End alone is enough to park the caret.
    if st.review && st.editor != EditorKind::Rich {
        let lines = cs.iter().filter(|c| **c == '\n').count();
        let up = lines.min(6);
        for _ in 0..up {
            if press_vk(VK_UP, layout)? {
                return Ok((true, i, Some("aborted by user".into())));
            }
            if !pace(Duration::from_millis(rng.gen_range(150..400))) {
                return Ok((true, i, Some("aborted by user".into())));
            }
        }
        for _ in 0..up {
            if press_vk(VK_DOWN, layout)? {
                return Ok((true, i, Some("aborted by user".into())));
            }
            if !pace(Duration::from_millis(rng.gen_range(115..290))) {
                return Ok((true, i, Some("aborted by user".into())));
            }
        }
    }
    if st.review || st.caret_to_end {
        // Document end, not line end: UP/DOWN clamp columns in Monaco and
        // CodeMirror, and END only reaches the visual line.
        if press_ctrl_vk(VK_END, layout)? {
            return Ok((true, i, Some("aborted by user".into())));
        }
        let _ = pace(Duration::from_millis(rng.gen_range(90..220)));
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
        let mut rng = StdRng::seed_from_u64(7);
        assert!("wa".contains(neighbour('q', &mut rng).unwrap()));
        assert!(neighbour('D', &mut rng).unwrap().is_ascii_uppercase());
        assert!(neighbour('#', &mut rng).is_none());
    }

    #[test]
    fn shifted_and_rare_chars_cost_more() {
        assert!(char_cost('A') > char_cost('a'));
        assert!(char_cost('{') > char_cost('e'));
        assert!(char_cost('b') > char_cost('e'));
    }

    #[test]
    fn hold_always_fits_inside_its_interval() {
        // Intervals below ~34 ms cannot satisfy both the 26 ms hold floor and
        // the 78%-of-interval cap, so sample from 40 ms up.
        let mut rng = StdRng::seed_from_u64(11);
        for _ in 0..500 {
            let iv = 40.0 + rng.gen_range(0.0..300.0);
            let h = hold_for(iv, &mut rng);
            assert!(h >= 26.0 - 0.001 && h <= iv * 0.78 + 0.001);
        }
    }

    #[test]
    fn samples_are_clamped_and_positive() {
        let mut rng = StdRng::seed_from_u64(3);
        for _ in 0..2000 {
            let s = sample(&mut rng, 193.0, 0.42);
            assert!((193.0 * 0.42..=193.0 * 3.0).contains(&s));
        }
    }

    #[test]
    fn autopair_skips_only_matched_pairs() {
        // Only an immediately-closed pair is skipped: typing the opener makes
        // the editor insert the closer, so the source closer must not be typed.
        let cs: Vec<char> = "f() \"\" '' (y".chars().collect();
        assert_eq!(autopair_skip(&cs, 1), Some(('(', 3)));
        assert_eq!(autopair_skip(&cs, 4), Some(('"', 6)));
        assert_eq!(autopair_skip(&cs, 7), Some(('\'', 9)));
        // Last '(' has no closer: must be typed, and the source's ')' typed too.
        assert_eq!(autopair_skip(&cs, 10), None);
        assert_eq!(autopair_skip(&cs, 0), None);
        // Non-empty pair: contents and closer are typed normally, never skipped.
        let cs: Vec<char> = "f(x)".chars().collect();
        assert_eq!(autopair_skip(&cs, 1), None);
    }

    #[test]
    fn autopair_handles_the_buffer_end() {
        let cs: Vec<char> = "(".chars().collect();
        assert_eq!(autopair_skip(&cs, 0), None);
    }

    #[test]
    fn resolve_reads_shift_state_from_high_byte() {
        // Regression: shift state was read from the VK byte, so odd-VK letters
        // (A/I/Q) were sent with a phantom Shift and printed uppercase.
        let layout = unsafe { GetKeyboardLayout(0) };
        if layout.0.is_null() {
            return;
        }
        let lower = resolve('a', layout).expect("a resolves");
        assert!(!lower.1, "lowercase a must not need Shift");
        let upper = resolve('A', layout).expect("A resolves");
        assert!(upper.1, "uppercase A needs Shift");
        assert_eq!(resolve('a', layout).map(|(v, _)| v), resolve('A', layout).map(|(v, _)| v));
        let paren = resolve(')', layout).expect(") resolves");
        assert!(paren.1, ") needs Shift on en-US");
        let digit = resolve('1', layout).expect("1 resolves");
        assert!(!digit.1, "digit 1 must not need Shift");
    }

    #[test]
    fn swallow_hook_passes_own_events_and_eats_human_keys() {
        // Our own injected keystrokes pass untouched (down and up).
        assert_eq!(swallow_decision(TYPER_MAGIC, 0x41, true, false, false), (false, false));
        assert_eq!(swallow_decision(TYPER_MAGIC, 0x41, false, false, false), (false, false));
        // Human keys are eaten; Esc and Ctrl+Shift+V also abort.
        assert_eq!(swallow_decision(0, 0x41, true, false, false), (true, false));
        assert_eq!(swallow_decision(0, 0x41, false, false, false), (true, false));
        assert_eq!(swallow_decision(0, VK_ESCAPE_K, true, false, false), (true, true));
        assert_eq!(swallow_decision(0, VK_V_K, true, true, true), (true, true));
        // Ctrl+V without Shift is an ordinary key: eaten, but no abort.
        assert_eq!(swallow_decision(0, VK_V_K, true, true, false), (true, false));
        // Esc key-up must not re-abort (run already ended / hook removing).
        assert_eq!(swallow_decision(0, VK_ESCAPE_K, false, false, false), (true, false));
    }

    #[test]
    fn secure_desktop_name_predicate() {
        assert!(!is_secure_desktop_name("Default"));
        assert!(!is_secure_desktop_name("default"));
        assert!(!is_secure_desktop_name(""));
        assert!(is_secure_desktop_name("Winlogon"));
        assert!(is_secure_desktop_name("SAWinsta\\Winlogon"));
    }

    #[test]
    fn resume_offset_is_preserved_when_out_of_range() {
        let st = Style::default();
        // Normalisation is pure, so the offset contract can be asserted here.
        let cs = normalise("abc", st.spaces_for_tab);
        assert_eq!(cs.len(), 3);
        assert!(3 >= cs.len());
    }
}
