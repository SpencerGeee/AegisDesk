//! Reflective loader: map a DLL into a remote process without the Windows loader.
//!
//! Corrections vs. the original sketch: relocations and imports are read back from the
//! *mapped* image (RVAs are not file offsets), and `DllMain` is entered through a tiny
//! remote stub so it receives `(hinst, DLL_PROCESS_ATTACH, NULL)` — a bare
//! `CreateRemoteThread(entry, base)` would pass garbage in RDX/R8 and the DLL's
//! reason check would never fire. On failure the remote allocation is freed.

use std::ffi::c_void;
use std::path::Path;
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::Diagnostics::Debug::{FlushInstructionCache, ReadProcessMemory, WriteProcessMemory};
use windows::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress, LoadLibraryA};
use windows::Win32::System::Memory::{
    VirtualAllocEx, VirtualFreeEx, VirtualProtectEx, MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE,
    PAGE_PROTECTION_FLAGS, PAGE_READONLY, PAGE_READWRITE,
};
use windows::Win32::System::Threading::CreateRemoteThread;
use windows::core::PCSTR;

const SCN_MEM_EXECUTE: u32 = 0x2000_0000;
const SCN_MEM_WRITE: u32 = 0x8000_0000;
const REL_BASED_DIR64: u16 = 10;
const DIR_IMPORT: usize = 1;
const DIR_BASERELOC: usize = 5;

pub struct Mapped {
    pub base: usize,
    pub size: usize,
}

fn u16at(b: &[u8], o: usize) -> anyhow::Result<u16> {
    b.get(o..o + 2).map(|s| u16::from_le_bytes([s[0], s[1]])).ok_or_else(|| anyhow::anyhow!("short read @{o}"))
}
fn u32at(b: &[u8], o: usize) -> anyhow::Result<u32> {
    b.get(o..o + 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]])).ok_or_else(|| anyhow::anyhow!("short read @{o}"))
}
fn u64at(b: &[u8], o: usize) -> anyhow::Result<u64> {
    let s = b.get(o..o + 8).ok_or_else(|| anyhow::anyhow!("short read @{o}"))?;
    Ok(u64::from_le_bytes(s.try_into().map_err(|_| anyhow::anyhow!("short read @{o}"))?))
}

fn rpm(process: HANDLE, at: usize, buf: &mut [u8]) -> anyhow::Result<()> {
    let mut done = 0usize;
    unsafe {
        ReadProcessMemory(process, at as *const c_void, buf.as_mut_ptr() as *mut c_void, buf.len(), Some(&mut done))
            .map_err(|e| anyhow::anyhow!("ReadProcessMemory: {e}"))?;
    }
    anyhow::ensure!(done == buf.len(), "short read");
    Ok(())
}

fn rpm_u32(process: HANDLE, at: usize) -> anyhow::Result<u32> {
    let mut b = [0u8; 4];
    rpm(process, at, &mut b)?;
    Ok(u32::from_le_bytes(b))
}
fn rpm_u64(process: HANDLE, at: usize) -> anyhow::Result<u64> {
    let mut b = [0u8; 8];
    rpm(process, at, &mut b)?;
    Ok(u64::from_le_bytes(b))
}
fn rpm_cstr(process: HANDLE, at: usize) -> anyhow::Result<String> {
    let mut buf = vec![0u8; 512];
    rpm(process, at, &mut buf)?;
    let end = buf.iter().position(|c| *c == 0).ok_or_else(|| anyhow::anyhow!("unterminated remote string"))?;
    Ok(String::from_utf8_lossy(&buf[..end]).into_owned())
}

pub fn map(process: HANDLE, dll: &Path) -> anyhow::Result<Mapped> {
    let mut allocated: Option<(usize, usize)> = None;
    match map_inner(process, dll, &mut allocated) {
        Ok(m) => Ok(m),
        Err(e) => {
            if let Some((base, _)) = allocated {
                unsafe {
                    let _ = VirtualFreeEx(process, base as *mut c_void, 0, MEM_RELEASE);
                }
            }
            Err(e)
        }
    }
}

fn map_inner(process: HANDLE, dll: &Path, allocated: &mut Option<(usize, usize)>) -> anyhow::Result<Mapped> {
    let image = std::fs::read(dll)?;
    if u16at(&image, 0)? != 0x5A4D { anyhow::bail!("not a PE"); }
    let nt = u32at(&image, 0x3C)? as usize;
    if u32at(&image, nt)? != 0x0000_4550 { anyhow::bail!("no PE signature"); }
    if u16at(&image, nt + 4)? != 0x8664 { anyhow::bail!("not x64"); }

    let sections = u16at(&image, nt + 6)? as usize;
    let opt = nt + 24;
    if u16at(&image, opt)? != 0x20B { anyhow::bail!("not PE32+"); }

    let entry_rva = u32at(&image, opt + 16)? as usize;
    let image_size = u32at(&image, opt + 56)? as usize;
    let headers_size = u32at(&image, opt + 60)? as usize;
    let dirs = opt + 112;

    let reloc_rva = u32at(&image, dirs + DIR_BASERELOC * 8)? as usize;
    let reloc_size = u32at(&image, dirs + DIR_BASERELOC * 8 + 4)? as usize;
    let import_rva = u32at(&image, dirs + DIR_IMPORT * 8)? as usize;

    if reloc_rva == 0 || reloc_size == 0 { anyhow::bail!("no relocations"); }
    if image_size == 0 || headers_size > image_size { anyhow::bail!("bad image size"); }
    anyhow::ensure!(entry_rva != 0 && entry_rva < image_size, "bad entry RVA");

    let sec_table = opt + u16at(&image, nt + 20)? as usize;
    let mut secs = Vec::with_capacity(sections);
    for i in 0..sections {
        let o = sec_table + i * 40;
        secs.push((
            u32at(&image, o + 12)? as usize,
            u32at(&image, o + 16)? as usize,
            u32at(&image, o + 20)? as usize,
            u32at(&image, o + 36)?,
        ));
    }

    let base = unsafe { VirtualAllocEx(process, None, image_size, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) };
    if base.is_null() { anyhow::bail!("VirtualAllocEx failed"); }
    let base_addr = base as usize;
    *allocated = Some((base_addr, image_size));

    let write = |at: usize, buf: &[u8]| -> anyhow::Result<()> {
        let mut done = 0usize;
        unsafe {
            WriteProcessMemory(process, (base_addr + at) as *const c_void, buf.as_ptr() as *const c_void, buf.len(), Some(&mut done))
                .map_err(|e| anyhow::anyhow!("WriteProcessMemory: {e}"))?;
        }
        anyhow::ensure!(done == buf.len(), "short write");
        Ok(())
    };

    let header_len = headers_size.min(image.len());
    write(0, &image[..header_len])?;
    for (rva, raw_size, raw_ptr, _) in &secs {
        if *raw_size == 0 { continue; }
        let end = (*raw_ptr + *raw_size).min(image.len());
        if *raw_ptr >= end { continue; }
        write(*rva, &image[*raw_ptr..end])?;
    }

    // Relocations: block headers are read from the mapped image (RVA != file offset).
    let preferred = u64at(&image, opt + 24)?;
    let delta = (base_addr as u64).wrapping_sub(preferred);
    if delta != 0 {
        let mut cur = 0usize;
        while cur + 8 <= reloc_size {
            let block_rva = rpm_u32(process, base_addr + reloc_rva + cur)? as usize;
            let block_size = rpm_u32(process, base_addr + reloc_rva + cur + 4)? as usize;
            if block_size < 8 { break; }
            let count = (block_size - 8) / 2;
            for i in 0..count {
                let mut rawb = [0u8; 2];
                rpm(process, base_addr + reloc_rva + cur + 8 + i * 2, &mut rawb)?;
                let raw = u16::from_le_bytes(rawb);
                if (raw >> 12) != REL_BASED_DIR64 { continue; }
                let patch_at = base_addr + block_rva + (raw & 0x0FFF) as usize;
                let old = rpm_u64(process, patch_at)?;
                let new = old.wrapping_add(delta).to_le_bytes();
                let mut done = 0usize;
                unsafe {
                    WriteProcessMemory(process, patch_at as *const c_void, new.as_ptr() as *const c_void, 8, Some(&mut done))
                        .map_err(|e| anyhow::anyhow!("reloc write: {e}"))?;
                }
            }
            cur += block_size;
        }
    }

    if import_rva != 0 {
        let mut d = import_rva;
        loop {
            let name_rva = rpm_u32(process, base_addr + d + 12)? as usize;
            if name_rva == 0 { break; }
            let dll_name = rpm_cstr(process, base_addr + name_rva)?.to_ascii_lowercase();
            let dll_c = format!("{dll_name}\0");
            let local = match unsafe { GetModuleHandleA(PCSTR(dll_c.as_ptr())) } {
                Ok(h) => h,
                Err(_) => unsafe { LoadLibraryA(PCSTR(dll_c.as_ptr())) }
                    .map_err(|_| anyhow::anyhow!("import module not loaded locally: {dll_name}"))?,
            };
            let remote = crate::win32::inject::module_base(process, &dll_name)?;
            anyhow::ensure!(remote == local.0 as usize, "module base differs for {dll_name}");

            let original_first = rpm_u32(process, base_addr + d)? as usize;
            let first_thunk = rpm_u32(process, base_addr + d + 16)? as usize;
            let mut thunk = if original_first != 0 { original_first } else { first_thunk };
            let mut iat = first_thunk;
            loop {
                let word = rpm_u64(process, base_addr + thunk)?;
                if word == 0 { break; }
                let addr = if word & 0x8000_0000_0000_0000 != 0 {
                    let ord = (word & 0xFFFF) as usize;
                    unsafe { GetProcAddress(local, PCSTR(ord as *const u8)) }
                } else {
                    let fn_name = rpm_cstr(process, base_addr + word as usize + 2)?;
                    let fn_c = format!("{fn_name}\0");
                    unsafe { GetProcAddress(local, PCSTR(fn_c.as_ptr())) }
                };
                let addr = addr.ok_or_else(|| anyhow::anyhow!("unresolved import"))?;
                write(iat, &(addr as usize as u64).to_le_bytes())?;
                thunk += 8;
                iat += 8;
            }
            d += 20;
        }
    }

    for (rva, _, _, ch) in &secs {
        let prot = if ch & SCN_MEM_EXECUTE != 0 { PAGE_EXECUTE_READ }
            else if ch & SCN_MEM_WRITE != 0 { PAGE_READWRITE } else { PAGE_READONLY };
        let mut old = PAGE_PROTECTION_FLAGS(0);
        unsafe { let _ = VirtualProtectEx(process, (base_addr + rva) as *const c_void, 0x1000, prot, &mut old); }
    }
    let mut old = PAGE_PROTECTION_FLAGS(0);
    unsafe { let _ = VirtualProtectEx(process, base, headers_size, PAGE_READONLY, &mut old); }

    unsafe {
        let _ = FlushInstructionCache(process, Some(base), image_size);
    }
    match call_entry(process, base_addr, entry_rva) {
        Ok(()) => Ok(Mapped { base: base_addr, size: image_size }),
        Err(EntryError::MayStillRun(e)) => {
            // The entry thread may still be executing inside the image; freeing
            // it now (the generic failure path in `map`) would crash the target.
            *allocated = None;
            Err(e)
        }
        Err(EntryError::Failed(e)) => Err(e),
    }
}

enum EntryError {
    Failed(anyhow::Error),
    MayStillRun(anyhow::Error),
}

impl From<anyhow::Error> for EntryError {
    fn from(e: anyhow::Error) -> Self {
        EntryError::Failed(e)
    }
}

/// Invoke `DllMain(base, DLL_PROCESS_ATTACH, NULL)` in the target via a remote stub:
/// `mov rcx,base; mov rdx,1; xor r8,r8; mov rax,entry; call rax; xor eax,eax; ret`.
fn call_entry(process: HANDLE, base_addr: usize, entry_rva: usize) -> Result<(), EntryError> {
    let entry = (base_addr + entry_rva) as u64;
    let mut stub: Vec<u8> = Vec::with_capacity(35);
    stub.extend_from_slice(&[0x48, 0xB9]);
    stub.extend_from_slice(&(base_addr as u64).to_le_bytes());
    stub.extend_from_slice(&[0x48, 0xC7, 0xC2, 0x01, 0x00, 0x00, 0x00]);
    stub.extend_from_slice(&[0x4D, 0x31, 0xC0]);
    stub.extend_from_slice(&[0x48, 0xB8]);
    stub.extend_from_slice(&entry.to_le_bytes());
    stub.extend_from_slice(&[0xFF, 0xD0, 0x31, 0xC0, 0xC3]);

    unsafe {
        let remote = VirtualAllocEx(process, None, stub.len(), MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
        if remote.is_null() { return Err(EntryError::Failed(anyhow::anyhow!("stub VirtualAllocEx failed"))); }
        let write_r = WriteProcessMemory(process, remote, stub.as_ptr() as *const c_void, stub.len(), None);
        if let Err(e) = write_r {
            let _ = VirtualFreeEx(process, remote, 0, MEM_RELEASE);
            return Err(EntryError::Failed(anyhow::anyhow!("stub WriteProcessMemory: {e}")));
        }
        let _ = FlushInstructionCache(process, Some(remote), stub.len());
        let thread = match CreateRemoteThread(process, None, 0, Some(std::mem::transmute::<usize, unsafe extern "system" fn(*mut c_void) -> u32>(remote as usize)), Some(remote), 0, None) {
            Ok(t) => t,
            Err(e) => {
                let _ = VirtualFreeEx(process, remote, 0, MEM_RELEASE);
                return Err(EntryError::Failed(anyhow::anyhow!("CreateRemoteThread(stub): {e}")));
            }
        };
        let waited = windows::Win32::System::Threading::WaitForSingleObject(thread, 10_000);
        let _ = CloseHandle(thread);
        if waited != WAIT_OBJECT_0 {
            // Thread may still be running; do not free the stub under it.
            return Err(EntryError::MayStillRun(anyhow::anyhow!("entry point timed out")));
        }
        let _ = VirtualFreeEx(process, remote, 0, MEM_RELEASE);
    }
    Ok(())
}
