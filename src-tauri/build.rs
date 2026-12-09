fn main() {
    // tauri_build already embeds a VERSIONINFO resource generated from
    // tauri.conf.json (publisher/productName/version -> CompanyName
    // "Runtime Host", ProductName "RuntimeHost"). Compiling
    // resources/version.rc on top puts two VERSION resources (id 1) in the
    // binary and the link fails with CVT1100 — verified. So the EXE version
    // info comes from Tauri; resources/version.rc is kept as reference, and
    // resources/version_dll.rc is compiled by the capture-hook crate.
    tauri_build::build();
}
