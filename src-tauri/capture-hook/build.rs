//! Compiles the vendored MinHook v1.3.3 sources into the DLL.
//!
//! MinHook is MIT licensed; see `vendor/minhook/LICENSE.txt`.  Only the x64
//! disassembler (`hde64.c`) is compiled: the injector rejects WOW64 targets and
//! the crate's `.cargo/config.toml` pins `x86_64-pc-windows-msvc`.

use std::path::PathBuf;

fn main() {
    let arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    if arch != "x86_64" {
        panic!("aegisdesk_hook is x64-only (MinHook is vendored for x64); got target arch `{arch}`");
    }
    let msvc = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if msvc != "msvc" {
        panic!("aegisdesk_hook requires the MSVC target environment; got `{msvc}`");
    }

    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("vendor").join("minhook");
    let src = root.join("src");

    let mut build = cc::Build::new();
    build
        .include(root.join("include"))
        .include(&src)
        .include(src.join("hde"))
        .define("WIN32_LEAN_AND_MEAN", None)
        .define("_WIN32_WINNT", Some("0x0A00"))
        .warnings(false);

    for file in ["buffer.c", "hook.c", "trampoline.c", "hde/hde64.c"] {
        let path = src.join(file);
        if !path.is_file() {
            panic!("missing vendored MinHook source: {}", path.display());
        }
        build.file(path);
    }
    build.compile("minhook");

    // Version info for rh_capture.dll. The resource lives beside the app crate
    // (`src-tauri/resources/`), i.e. one level up from this crate — the sketch's
    // `../../resources/...` would resolve to the repo root and not exist.
    let rc = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("resources").join("version_dll.rc");
    embed_resource::compile(rc.to_str().unwrap_or("resources/version_dll.rc"), embed_resource::NONE);

    println!("cargo:rerun-if-changed={}", root.display());
    println!("cargo:rerun-if-changed={}", rc.display());
    println!("cargo:rerun-if-changed=build.rs");
}
