//! Unlink an already-`LoadLibrary`'d module from the target's PEB loader lists.

use std::ffi::c_void;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Diagnostics::Debug::{ReadProcessMemory, WriteProcessMemory};
use windows::Win32::System::Threading::PROCESS_BASIC_INFORMATION;

// `NtQueryInformationProcess` only exists in the crate under the Wdk feature;
// link ntdll directly instead of enabling it for one call.
const PROCESS_BASIC_INFORMATION_CLASS: u32 = 0;

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtQueryInformationProcess(
        handle: HANDLE,
        class: u32,
        info: *mut c_void,
        len: u32,
        ret_len: *mut u32,
    ) -> i32;
}

const LDR_IN_LOAD: usize = 0x10;
const LDR_IN_MEM: usize = 0x20;
const LDR_IN_INIT: usize = 0x30;
const ENTRY_DLL_BASE: usize = 0x30;
const ENTRY_FULL_NAME: usize = 0x48;
const ENTRY_BASE_NAME: usize = 0x58;

fn read(process: HANDLE, at: usize, len: usize) -> anyhow::Result<Vec<u8>> {
    let mut buf = vec![0u8; len];
    let mut done = 0usize;
    unsafe { ReadProcessMemory(process, at as *const c_void, buf.as_mut_ptr() as *mut c_void, len, Some(&mut done)) }
        .map_err(|e| anyhow::anyhow!("ReadProcessMemory: {e}"))?;
    anyhow::ensure!(done == len, "short read");
    Ok(buf)
}

fn u64le(process: HANDLE, at: usize) -> anyhow::Result<usize> {
    let b = read(process, at, 8)?;
    let a: [u8; 8] = b.try_into().map_err(|_| anyhow::anyhow!("bad read"))?;
    Ok(usize::from_le_bytes(a))
}

fn write(process: HANDLE, at: usize, bytes: &[u8]) -> anyhow::Result<()> {
    let mut done = 0usize;
    unsafe { WriteProcessMemory(process, at as *const c_void, bytes.as_ptr() as *const c_void, bytes.len(), Some(&mut done)) }
        .map_err(|e| anyhow::anyhow!("WriteProcessMemory: {e}"))?;
    anyhow::ensure!(done == bytes.len(), "short write");
    Ok(())
}

pub fn unlink(process: HANDLE, base: usize) -> anyhow::Result<()> {
    let mut pbi = PROCESS_BASIC_INFORMATION::default();
    let mut ret = 0u32;
    let status = unsafe {
        NtQueryInformationProcess(process, PROCESS_BASIC_INFORMATION_CLASS, &mut pbi as *mut _ as *mut c_void,
            std::mem::size_of_val(&pbi) as u32, &mut ret)
    };
    anyhow::ensure!(status >= 0, "NtQueryInformationProcess failed: {status:#010x}");
    if pbi.PebBaseAddress.is_null() { anyhow::bail!("no PEB"); }

    let ldr = u64le(process, pbi.PebBaseAddress as usize + 0x18)?;
    let head = ldr + LDR_IN_MEM;

    let mut cursor = u64le(process, head)?;
    let mut guard = 0;
    while cursor != head {
        guard += 1;
        anyhow::ensure!(guard < 4096, "LDR list too long");
        let entry = cursor - LDR_IN_MEM;
        if u64le(process, entry + ENTRY_DLL_BASE)? == base {
            for list in [LDR_IN_LOAD, LDR_IN_MEM, LDR_IN_INIT] {
                let link = entry + list;
                let flink = u64le(process, link)?;
                let blink = u64le(process, link + 8)?;
                write(process, blink, &flink.to_le_bytes())?;
                write(process, flink + 8, &blink.to_le_bytes())?;
                write(process, link, &link.to_le_bytes())?;
            }
            for name in [ENTRY_FULL_NAME, ENTRY_BASE_NAME] {
                write(process, entry + name, &0u16.to_le_bytes())?;
                write(process, entry + name + 2, &0u16.to_le_bytes())?;
                write(process, entry + name + 8, &0usize.to_le_bytes())?;
            }
            return Ok(());
        }
        cursor = u64le(process, cursor)?;
    }
    anyhow::bail!("module not found in LDR")
}
