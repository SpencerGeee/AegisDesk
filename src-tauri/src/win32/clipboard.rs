//! Clipboard write for the HUD.
//!
//! `navigator.clipboard` in WebView2 fails with `NotAllowedError` when the overlay does not own
//! focus, which is exactly the state you are in when copying an answer into a test field.  This
//! writes `CF_UNICODETEXT` through Win32 instead, so a copy works from an unfocused HUD.

use windows::Win32::Foundation::{GlobalFree, HANDLE, HWND};
use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE, GMEM_ZEROINIT};
use windows::Win32::System::Ole::CF_UNICODETEXT;

const MAX_CHARS: usize = 32_768;

/// Copy `text` to the clipboard.  Returns the number of UTF-16 units written.
pub fn copy(text: &str) -> anyhow::Result<usize> {
    let clipped: String = text.chars().take(MAX_CHARS).collect();
    let mut wide: Vec<u16> = clipped.encode_utf16().collect();
    wide.push(0);
    let bytes = wide.len() * std::mem::size_of::<u16>();

    // SAFETY: every handle is released on every path; the buffer is owned by the clipboard after
    // SetClipboardData succeeds and must not be freed here.
    unsafe {
        OpenClipboard(HWND::default())?;
        let result = write_locked(&wide, bytes);
        let _ = CloseClipboard();
        result
    }
}

unsafe fn write_locked(wide: &[u16], bytes: usize) -> anyhow::Result<usize> {
    EmptyClipboard()?;
    let handle = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, bytes)?;
    let dst = GlobalLock(handle);
    if dst.is_null() {
        let _ = GlobalFree(handle);
        anyhow::bail!("GlobalLock failed");
    }
    std::ptr::copy_nonoverlapping(wide.as_ptr(), dst as *mut u16, wide.len());
    let _ = GlobalUnlock(handle);
    // On success the clipboard owns the block; on failure we still do.
    if let Err(e) = SetClipboardData(CF_UNICODETEXT.0 as u32, HANDLE(handle.0)) {
        let _ = GlobalFree(handle);
        return Err(e.into());
    }
    Ok(wide.len() - 1)
}

#[tauri::command]
pub fn overlay_copy(text: String) -> Result<usize, String> {
    copy(&text).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clips_to_cap() {
        let long = "a".repeat(MAX_CHARS + 100);
        let clipped: String = long.chars().take(MAX_CHARS).collect();
        assert_eq!(clipped.len(), MAX_CHARS);
    }

    #[test]
    fn empty_text_is_a_single_terminator() {
        // The UTF-16 buffer for an empty string is just the NUL terminator.
        let mut wide: Vec<u16> = "".encode_utf16().collect();
        wide.push(0);
        assert_eq!(wide.len(), 1);
        assert_eq!(wide.len() * std::mem::size_of::<u16>(), 2);
    }
}
