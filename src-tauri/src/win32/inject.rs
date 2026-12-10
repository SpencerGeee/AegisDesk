//! Injects the capture-hook DLL into processes that own a visible top-level window.
//!
//! This is the user-mode half of `docs/HOOK.md`: no driver, no signing, no PPL bypass.  A jittered
//! sweep (2.4–3.6 s) enumerates visible windows, matches their image names against the target list,
//! and calls `CreateRemoteThread` + `LoadLibraryW` once per pid.  The DLL itself claims a per-pid
//! named mutex, so a second injection in the same process is a no-op even if this process restarts.
//!
//! Targets that cannot be opened are reported as `skipped_elevated`; the HUD turns the hook pill
//! amber so the operator knows to relaunch elevated.  Hooks are deliberately **not** removed on
//! session close: the DLL's detours become passthrough when `enabled = 0`, and live unhooking is
//! riskier than leaving them idle.

use serde::Serialize;
use std::collections::HashSet;
use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;
use windows::core::{s, Error, HSTRING};
use windows::Win32::Foundation::{CloseHandle, BOOL, HANDLE, HWND, LPARAM, WAIT_OBJECT_0};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::Memory::{VirtualAllocEx, VirtualFreeEx, MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE};
use windows::Win32::System::Threading::{
    CreateRemoteThread, GetExitCodeThread, IsWow64Process, OpenProcess, WaitForSingleObject, LPTHREAD_START_ROUTINE, PROCESS_CREATE_THREAD,
    PROCESS_QUERY_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_OPERATION, PROCESS_VM_READ, PROCESS_VM_WRITE,
};
use windows::Win32::UI::Shell::IsUserAnAdmin;
use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId, IsWindowVisible};

use crate::win32::capture;

#[derive(Debug, Clone, Default, Serialize)]
pub struct HookStatus {
    /// Pids where the DLL was loaded successfully during this session.
    pub injected: Vec<u32>,
    /// Visible targets that could not be opened (usually because they are elevated).
    pub skipped_elevated: Vec<u32>,
    pub needs_elevation: bool,
    /// True when this process itself is elevated.  An unelevated app cannot inject into an elevated
    /// client, so the pill warns before a session rather than after.
    pub app_elevated: bool,
    pub dll_present: bool,
    /// Panics observed inside a detour (fault page, all processes).
    pub faults: u32,
    /// Cumulative count of processes armed via reflective manual mapping.
    pub mapped: usize,
    /// Cumulative count of processes armed via LoadLibrary + PEB unlink fallback.
    pub unlinked: usize,
}

static LIVE: AtomicBool = AtomicBool::new(false);
static STARTED: AtomicBool = AtomicBool::new(false);
static STATUS: OnceLock<Mutex<HookStatus>> = OnceLock::new();
static DLL_PATH: OnceLock<Option<PathBuf>> = OnceLock::new();

fn status() -> &'static Mutex<HookStatus> {
    STATUS.get_or_init(|| Mutex::new(HookStatus::default()))
}

fn elevated() -> bool {
    unsafe { IsUserAnAdmin().as_bool() }
}

/// Start the jittered injection sweep.  Idempotent; the worker exits on `stop()`.
pub fn start() {
    LIVE.store(true, Ordering::SeqCst);
    if STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    let delay = crate::config::inject_delay_ms(&crate::config::load());
    let spawned = std::thread::Builder::new().name("capture-inject".into()).spawn(move || {
        // Startup delay (profile-dependent): arming instantly at process start is a
        // conspicuous burst next to the browser launch; strict/ghost profiles wait 8 s.
        let mut slept = 0u64;
        while slept < delay && LIVE.load(Ordering::Relaxed) {
            let step = 100.min(delay - slept);
            std::thread::sleep(Duration::from_millis(step));
            slept += step;
        }
        let mut n: u64 = 0;
        while LIVE.load(Ordering::Relaxed) {
            n = n.wrapping_add(1);
            if let Err(e) = sweep_once() {
                tracing::debug!("capture hook sweep: {e:#}");
            }
            // 2.4–3.6 s, deterministic per sweep, sliced so stop() is responsive.
            let total = 2400 + (n.wrapping_mul(2_654_435_761) % 1200);
            let mut slept = 0;
            while slept < total && LIVE.load(Ordering::Relaxed) {
                let step = 100.min(total - slept);
                std::thread::sleep(Duration::from_millis(step));
                slept += step;
            }
        }
        STARTED.store(false, Ordering::SeqCst);
    });
    if spawned.is_err() {
        STARTED.store(false, Ordering::SeqCst);
        LIVE.store(false, Ordering::SeqCst);
        tracing::warn!("capture hook: could not start injection worker");
    }
}

/// Stop sweeping.  Existing detours stay installed and become passthrough on `capture::teardown()`.
pub fn stop() {
    LIVE.store(false, Ordering::SeqCst);
}

/// True when the capture-hook DLL is staged on disk.  The HUD pill turns amber when false.
pub fn dll_present() -> bool {
    dll_path().is_some()
}

/// Base address of a loaded module (by file name, case-insensitive) in another process.
/// Used by the manual mapper to confirm system DLLs share our load base before IAT writes.
pub fn module_base(process: HANDLE, name: &str) -> anyhow::Result<usize> {
    use windows::Win32::System::ProcessStatus::{EnumProcessModules, GetModuleBaseNameW};
    let mut mods = [windows::Win32::Foundation::HMODULE::default(); 1024];
    let mut needed = 0u32;
    unsafe {
        EnumProcessModules(process, mods.as_mut_ptr(), (mods.len() * std::mem::size_of::<windows::Win32::Foundation::HMODULE>()) as u32, &mut needed)
            .map_err(|e| anyhow::anyhow!("EnumProcessModules: {e}"))?;
    }
    let count = (needed as usize / std::mem::size_of::<windows::Win32::Foundation::HMODULE>()).min(mods.len());
    let want = name.to_ascii_lowercase();
    for m in &mods[..count] {
        let mut buf = [0u16; 260];
        let len = unsafe { GetModuleBaseNameW(process, *m, &mut buf) };
        if len == 0 {
            continue;
        }
        let got = String::from_utf16_lossy(&buf[..len as usize]).to_ascii_lowercase();
        if got == want {
            return Ok(m.0 as usize);
        }
    }
    anyhow::bail!("module {name} not found in target")
}

/// Snapshot for `overlay_get_status`.  Cheap: no process enumeration on the command path.
pub fn sweep() -> HookStatus {
    let mut s = status().lock().map(|s| s.clone()).unwrap_or_default();
    s.dll_present = dll_path().is_some();
    s.app_elevated = elevated();
    s.faults = capture::faults();
    s
}

fn sweep_once() -> anyhow::Result<()> {
    let dll = dll_path();
    let prev = status().lock().map(|s| s.clone()).unwrap_or_default();
    let mut next = HookStatus {
        dll_present: dll.is_some(),
        app_elevated: elevated(),
        faults: capture::faults(),
        mapped: prev.mapped,
        unlinked: prev.unlinked,
        ..Default::default()
    };
    let Some(dll) = dll else {
        publish(next);
        return Ok(());
    };
    let targets = targets();
    let blocklist = blocklist();
    let all = all_visible();
    let visible = visible_pids();
    let me = std::process::id();
    let mut injected: HashSet<u32> = status().lock().map(|s| s.injected.iter().copied().collect()).unwrap_or_default();
    injected.retain(|pid| *pid != me && is_alive(*pid));

    let snapshot = match unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) } {
        Ok(h) => h,
        Err(e) => anyhow::bail!("process snapshot failed: {e}"),
    };
    let mut entry = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
    let mut first = unsafe { Process32FirstW(snapshot, &mut entry) }.is_ok();
    while first {
        let pid = entry.th32ProcessID;
        let name = exe_name(&entry);
        let wanted = all || targets.contains(&name);
        if pid != 0 && pid != me && visible.contains(&pid) && wanted && !blocklist.contains(&name) && !injected.contains(&pid) {
            match inject(pid, dll) {
                Ok(method) => {
                    tracing::info!("capture hook injected into {name} ({pid}) via {method:?}");
                    injected.insert(pid);
                    match method {
                        Method::Mapped => next.mapped += 1,
                        Method::Unlinked => next.unlinked += 1,
                    }
                }
                Err(InjectError::Elevated) => next.skipped_elevated.push(pid),
                Err(InjectError::Failed(e)) => tracing::debug!("capture hook: {name} ({pid}) not injected: {e}"),
            }
        }
        first = unsafe { Process32NextW(snapshot, &mut entry) }.is_ok();
    }
    // SAFETY: the snapshot handle is owned by this function.
    unsafe {
        let _ = CloseHandle(snapshot);
    }
    next.injected = injected.into_iter().collect();
    next.injected.sort_unstable();
    next.skipped_elevated.sort_unstable();
    next.skipped_elevated.dedup();
    next.needs_elevation = !next.skipped_elevated.is_empty();
    publish(next);
    Ok(())
}

fn publish(next: HookStatus) {
    if let Ok(mut s) = status().lock() {
        *s = next;
    }
}

fn exe_name(entry: &PROCESSENTRY32W) -> String {
    let len = entry.szExeFile.iter().position(|c| *c == 0).unwrap_or(entry.szExeFile.len());
    String::from_utf16_lossy(&entry.szExeFile[..len]).to_ascii_lowercase()
}

/// `RH_HOOK_ALL=1` (legacy `AEGISDESK_HOOK_ALL=1`) arms every visible non-blocklisted process
/// instead of the curated list.  Useful on an unfamiliar proctoring client whose image name is
/// not in the list below.
fn all_visible() -> bool {
    std::env::var("RH_HOOK_ALL")
        .or_else(|_| std::env::var("AEGISDESK_HOOK_ALL"))
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false)
}

/// Default target set: meeting clients, recorders, remote-support tools and the
/// proctoring / assessment clients that render their own windows.  `AEGISDESK_HOOK_TARGETS`
/// replaces the list (comma separated).  Browsers are deliberately absent: Chromium-class
/// browsers do capture/GPU work in child processes, so detours in the visible browser
/// process never composite anything — they only corrupt/hang the browser (see `blocklist()`).
fn targets() -> HashSet<String> {
    if let Some(cfg) = crate::config::load().hook_targets {
        let custom: HashSet<String> = cfg.iter().map(|s| normalize_exe(s.trim())).filter(|s| !s.is_empty()).collect();
        if !custom.is_empty() {
            return custom;
        }
    }
    if let Ok(raw) = std::env::var("RH_HOOK_TARGETS").or_else(|_| std::env::var("AEGISDESK_HOOK_TARGETS")) {
        let custom: HashSet<String> = raw.split(',').map(|s| normalize_exe(s.trim())).filter(|s| !s.is_empty()).collect();
        if !custom.is_empty() {
            return custom;
        }
    }
    [
        // meeting / call clients
        "zoom.exe",
        "teams.exe",
        "ms-teams.exe",
        "slack.exe",
        "discord.exe",
        "webex.exe",
        "webexmta.exe",
        "gotomeeting.exe",
        "bluejeans.exe",
        "ringcentral.exe",
        // recorders / screen tools
        "obs64.exe",
        "obs32.exe",
        "sharex.exe",
        "snippingtool.exe",
        "screenclippinghost.exe",
        "gamebar.exe",
        "camtasia.exe",
        "snagit32.exe",
        "snagit64.exe",
        "loom.exe",
        "bandicam.exe",
        "fraps.exe",
        // remote support
        "anydesk.exe",
        "teamviewer.exe",
        "rustdesk.exe",
        "parsec.exe",
        "mstsc.exe",
        "logmeinrescue.exe",
        // proctoring / lockdown / assessment clients
        "lockdowndbrowser.exe",
        "respondus.exe",
        "securebrowser.exe",
        "safeexambrowser.exe",
        "examsoft.exe",
        "examplify.exe",
        "proctoru.exe",
        "guardian.exe",
        "proctorio.exe",
        "honorlock.exe",
        "examity.exe",
        "psionline.exe",
        "kryterion.exe",
        "proproctor.exe",
        "mettl.exe",
        "italent.exe",
        "hirepro.exe",
        "amcat.exe",
        "shl.exe",
        "codility.exe",
        "coderpad.exe",
        "hackerrank.exe",
        "codesignal.exe",
        "testgorilla.exe",
        "talentlyft.exe",
        "hackerearth.exe",
        "qualified.exe",
        "codingame.exe",
    ]
    .into_iter()
    .map(String::from)
    .collect()
}

/// Never touch these, even when a user override matches by accident.  The sweep checks this
/// list after the target/override/`RH_HOOK_ALL` match, so it wins over every override.
///
/// Browsers are hard-blocked (not merely absent from the defaults): a manual-mapped DLL plus
/// MinHook detours on D3D11/DXGI/GDI/`NtQuerySystemInformation` inside Chromium's *browser*
/// process hangs or crashes Edge/Chrome — creating a hardware D3D11 device and a desktop
/// duplication there fights Chromium's own GPU-process init, and the detours outlive this app
/// inside Edge's long-lived background process, so the browser stays broken across window
/// closes until every `msedge.exe` (or the machine) is restarted.  Browser capture happens in
/// GPU/network child processes this injector never targeted anyway, and WGC capture honours
/// display affinity without any hook, so excluding browsers costs no compositing ability.
fn blocklist() -> HashSet<String> {
    let mut out: HashSet<String> = [
        "system",
        "registry",
        "smss.exe",
        "csrss.exe",
        "wininit.exe",
        "services.exe",
        "lsass.exe",
        "svchost.exe",
        "winlogon.exe",
        "explorer.exe",
        "dwm.exe",
        "audiodg.exe",
        "aegisdesk.exe",
        "runtimhost.exe",
        "runtimehost.exe",
        // browsers / WebView2 hosts: multi-process, never inject (see above)
        "msedge.exe",
        "chrome.exe",
        "brave.exe",
        "opera.exe",
        "vivaldi.exe",
        "firefox.exe",
        "iexplore.exe",
        "msedgewebview2.exe",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    if let Ok(raw) = std::env::var("RH_HOOK_BLOCKLIST").or_else(|_| std::env::var("AEGISDESK_HOOK_BLOCKLIST")) {
        out.extend(raw.split(',').map(|s| normalize_exe(s.trim())).filter(|s| !s.is_empty()));
    }
    out
}

fn normalize_exe(s: &str) -> String {
    let s = s.to_ascii_lowercase();
    if s.is_empty() || s.contains('.') {
        s
    } else {
        format!("{s}.exe")
    }
}

/// Pids that own at least one visible top-level window.  Renderer/utility children are skipped,
/// which keeps injection limited to the process that actually performs screen capture.
fn visible_pids() -> HashSet<u32> {
    static VISIBLE: OnceLock<Mutex<HashSet<u32>>> = OnceLock::new();
    let slot = VISIBLE.get_or_init(|| Mutex::new(HashSet::new()));
    if let Ok(mut g) = slot.lock() {
        g.clear();
    }
    // SAFETY: the callback only touches the static set.
    unsafe {
        let _ = EnumWindows(Some(enum_window), LPARAM(slot as *const _ as isize));
    }
    slot.lock().map(|g| g.clone()).unwrap_or_default()
}

unsafe extern "system" fn enum_window(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let slot = &*(lparam.0 as *const Mutex<HashSet<u32>>);
    if IsWindowVisible(hwnd).as_bool() {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid != 0 {
            if let Ok(mut g) = slot.lock() {
                g.insert(pid);
            }
        }
    }
    BOOL(1)
}

fn is_alive(pid: u32) -> bool {
    // SAFETY: query-only handle, closed immediately.
    unsafe {
        match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            Ok(h) => {
                let _ = CloseHandle(h);
                true
            }
            Err(_) => false,
        }
    }
}

fn dll_path() -> Option<&'static Path> {
    DLL_PATH
        .get_or_init(|| {
            let mut candidates: Vec<PathBuf> = Vec::new();
            if let Some(p) = std::env::var_os("RH_HOOK_DLL").or_else(|| std::env::var_os("AEGISDESK_HOOK_DLL")) {
                candidates.push(PathBuf::from(p));
            }
            if let Ok(exe) = std::env::current_exe() {
                if let Some(dir) = exe.parent() {
                    candidates.push(dir.join("rh_capture.dll"));
                    candidates.push(dir.join("aegisdesk_hook.dll"));
                }
            }
            if let Ok(cwd) = std::env::current_dir() {
                candidates.push(cwd.join("binaries").join("rh_capture.dll"));
                candidates.push(cwd.join("binaries").join("aegisdesk_hook.dll"));
                candidates.push(cwd.join("src-tauri").join("binaries").join("rh_capture.dll"));
                candidates.push(cwd.join("src-tauri").join("binaries").join("aegisdesk_hook.dll"));
                candidates.push(cwd.join("capture-hook").join("target").join("x86_64-pc-windows-msvc").join("release").join("rh_capture.dll"));
                candidates.push(cwd.join("src-tauri").join("capture-hook").join("target").join("x86_64-pc-windows-msvc").join("release").join("rh_capture.dll"));
                candidates.push(cwd.join("capture-hook").join("target").join("release").join("rh_capture.dll"));
                candidates.push(cwd.join("src-tauri").join("capture-hook").join("target").join("release").join("rh_capture.dll"));
                candidates.push(cwd.join("capture-hook").join("target").join("release").join("aegisdesk_hook.dll"));
                candidates.push(cwd.join("src-tauri").join("capture-hook").join("target").join("release").join("aegisdesk_hook.dll"));
            }
            candidates.into_iter().find(|p| p.is_file())
        })
        .as_deref()
}

enum InjectError {
    Elevated,
    Failed(anyhow::Error),
}

impl From<anyhow::Error> for InjectError {
    fn from(e: anyhow::Error) -> Self {
        InjectError::Failed(e)
    }
}

#[derive(Debug, Clone, Copy)]
enum Method {
    Mapped,
    Unlinked,
}

fn inject(pid: u32, dll: &Path) -> Result<Method, InjectError> {
    if std::env::var("RH_FORCE_LOADLIBRARY").map(|v| v == "1").unwrap_or(false) {
        return inject_loadlibrary(pid, dll);
    }
    let access = PROCESS_CREATE_THREAD | PROCESS_QUERY_INFORMATION | PROCESS_VM_OPERATION | PROCESS_VM_WRITE | PROCESS_VM_READ;
    // SAFETY: plain process-handle Win32 calls; every handle is closed on every path.
    unsafe {
        let process = match OpenProcess(access, false, pid) {
            Ok(h) => h,
            Err(e) => return Err(if is_access_denied(&e) { InjectError::Elevated } else { InjectError::Failed(e.into()) }),
        };
        let result = (|| -> anyhow::Result<Method> {
            match crate::win32::manual_map::map(process, dll) {
                Ok(mapped) => {
                    capture::note_image_base(pid, mapped.base);
                    Ok(Method::Mapped)
                }
                Err(map_err) => {
                    tracing::debug!("manual map failed for {pid}: {map_err:#}; falling back to LoadLibrary");
                    load_library(process, dll)?;
                    if let Ok(base) = module_base(process, &dll.file_name().unwrap_or_default().to_string_lossy()) {
                        crate::win32::peb_unlink::unlink(process, base).ok();
                        capture::note_image_base(pid, base);
                    }
                    Ok(Method::Unlinked)
                }
            }
        })();
        let _ = CloseHandle(process);
        result.map_err(InjectError::Failed)
    }
}

fn inject_loadlibrary(pid: u32, dll: &Path) -> Result<Method, InjectError> {
    let access = PROCESS_CREATE_THREAD | PROCESS_QUERY_INFORMATION | PROCESS_VM_OPERATION | PROCESS_VM_WRITE | PROCESS_VM_READ;
    unsafe {
        let process = match OpenProcess(access, false, pid) {
            Ok(h) => h,
            Err(e) => return Err(if is_access_denied(&e) { InjectError::Elevated } else { InjectError::Failed(e.into()) }),
        };
        let r = (|| -> anyhow::Result<Method> {
            load_library(process, dll)?;
            if let Ok(base) = module_base(process, &dll.file_name().unwrap_or_default().to_string_lossy()) {
                crate::win32::peb_unlink::unlink(process, base).ok();
                capture::note_image_base(pid, base);
            }
            Ok(Method::Unlinked)
        })();
        let _ = CloseHandle(process);
        r.map_err(InjectError::Failed)
    }
}

unsafe fn load_library(process: HANDLE, dll: &Path) -> anyhow::Result<()> {
    let mut wow64 = BOOL(0);
    if IsWow64Process(process, &mut wow64).is_ok() && wow64.as_bool() {
        anyhow::bail!("32-bit target");
    }
    let mut path: Vec<u16> = dll.as_os_str().encode_wide().collect();
    path.push(0);
    let bytes = path.len() * std::mem::size_of::<u16>();
    let remote = VirtualAllocEx(process, None, bytes, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
    if remote.is_null() {
        return Err(Error::from_win32().into());
    }
    let written = windows::Win32::System::Diagnostics::Debug::WriteProcessMemory(process, remote, path.as_ptr() as *const c_void, bytes, None);
    if let Err(e) = written {
        let _ = VirtualFreeEx(process, remote, 0, MEM_RELEASE);
        return Err(e.into());
    }
    let kernel32 = GetModuleHandleW(&HSTRING::from("kernel32.dll"))?;
    let Some(load_library) = GetProcAddress(kernel32, s!("LoadLibraryW")) else {
        let _ = VirtualFreeEx(process, remote, 0, MEM_RELEASE);
        anyhow::bail!("LoadLibraryW not found");
    };
    let start: LPTHREAD_START_ROUTINE = Some(std::mem::transmute::<unsafe extern "system" fn() -> isize, unsafe extern "system" fn(*mut c_void) -> u32>(load_library));
    let thread = match CreateRemoteThread(process, None, 0, start, Some(remote), 0, None) {
        Ok(t) => t,
        Err(e) => {
            let _ = VirtualFreeEx(process, remote, 0, MEM_RELEASE);
            return Err(e.into());
        }
    };
    let waited = WaitForSingleObject(thread, 10_000);
    let mut exit_code = 0u32;
    let _ = GetExitCodeThread(thread, &mut exit_code);
    let _ = CloseHandle(thread);
    let _ = VirtualFreeEx(process, remote, 0, MEM_RELEASE);
    if waited != WAIT_OBJECT_0 {
        anyhow::bail!("remote thread timed out");
    }
    if exit_code == 0 {
        anyhow::bail!("LoadLibraryW failed in target");
    }
    Ok(())
}

fn is_access_denied(e: &Error) -> bool {
    e.code().0 == 0x8007_0005u32 as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_targets_are_lowercase_exe_names() {
        std::env::remove_var("RH_HOOK_TARGETS");
        std::env::remove_var("AEGISDESK_HOOK_TARGETS");
        let t = targets();
        assert!(t.contains("lockdowndbrowser.exe"));
        assert!(t.iter().all(|n| n.ends_with(".exe")));
    }

    #[test]
    fn normalize_adds_extension() {
        assert_eq!(normalize_exe("OBS64"), "obs64.exe");
        assert_eq!(normalize_exe("obs64.exe"), "obs64.exe");
    }

    #[test]
    fn browsers_are_never_targets() {
        std::env::remove_var("RH_HOOK_TARGETS");
        std::env::remove_var("AEGISDESK_HOOK_TARGETS");
        let t = targets();
        let b = blocklist();
        for name in [
            "msedge.exe",
            "chrome.exe",
            "brave.exe",
            "opera.exe",
            "vivaldi.exe",
            "firefox.exe",
            "iexplore.exe",
            "msedgewebview2.exe",
        ] {
            assert!(!t.contains(name), "{name} must not be a default target");
            assert!(b.contains(name), "{name} must be hard-blocked even for custom targets / RH_HOOK_ALL");
        }
    }

    #[test]
    fn proctoring_clients_are_never_blocked() {
        let b = blocklist();
        for name in ["lockdowndbrowser.exe", "proctoru.exe", "honorlock.exe", "guardian.exe"] {
            assert!(!b.contains(name));
        }
    }
}
