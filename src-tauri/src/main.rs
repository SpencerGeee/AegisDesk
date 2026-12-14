// Prevents an extra console window on Windows in release.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    let config = aegisdesk_lib::config::load();
    aegisdesk_lib::identity::init(&config);
    aegisdesk_lib::win32::bootstrap::init(&config);

    // Audit dev hook (scripts/audit-lib.ps1 Set-Canary): paint (or clear)
    // the magenta canary in the v3 slot and exit. Only honoured when the
    // page already exists (a live session); never creates a session.
    let args: Vec<String> = std::env::args().collect();
    // `--require-green`: refuse the first overlay show unless capture exclusion verifies
    // (see `session::launch`). Logged as AEGISDESK_GATE=blocked when it trips.
    if args.iter().any(|a| a == "--require-green") {
        std::env::set_var("AEGISDESK_REQUIRE_GREEN", "1");
    }
    if let Some(pos) = args.iter().position(|a| a == "--canary") {
        let on = args.get(pos + 1).map(|v| v == "1").unwrap_or(false);
        if aegisdesk_lib::win32::capture_v3::is_ready() {
            aegisdesk_lib::win32::capture_v3::paint_canary(on);
            std::process::exit(0);
        }
        eprintln!("canary: v3 page not live (start a live session first)");
        std::process::exit(2);
    }

    aegisdesk_lib::run()
}
