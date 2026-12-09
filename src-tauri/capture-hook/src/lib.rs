//! `rh_capture.dll` — the user-mode half of the Runtime Host capture hook.
//!
//! The injector (`src-tauri/src/win32/inject.rs`) loads this DLL into target processes; `DllMain`
//! only spawns the installation thread, because hooking needs COM/DXGI and the loader lock must not
//! be held while those initialise.  All state comes from the app's shared page
//! (`Local\<ns>.cap.v2`, discovered by enumeration — see `shared`), so the DLL never talks to
//! the app over IPC.  ETW suppression and the affinity mask are installed from the install
//! thread (after `MH_Initialize`), never from `DllMain`.
//!
//! Design notes and the threat model live in `docs/HOOK.md`.

mod composite;
mod etw;
mod hooks;
mod shared;

use std::ffi::c_void;

use windows::Win32::Foundation::{BOOL, HINSTANCE};

const DLL_PROCESS_ATTACH: u32 = 1;

/// The DLL is deliberately never unloaded: MinHook trampolines live in this image, and a target
/// process that calls `FreeLibrary` on us would leave dangling jumps.  Hooks idle (the shared
/// `enabled` flag is 0) instead of being removed.
#[no_mangle]
pub extern "system" fn DllMain(_module: HINSTANCE, reason: u32, _reserved: *mut c_void) -> BOOL {
    if reason == DLL_PROCESS_ATTACH {
        // SAFETY: spawning a thread here is the documented workaround for doing real work outside
        // DllMain; the thread waits for the app's page before touching anything.
        let _ = std::thread::Builder::new().name("rh-hook".into()).spawn(hooks::install);
    }
    BOOL(1)
}
