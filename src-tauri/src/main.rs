// Prevents an extra console window on Windows in release.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    let config = aegisdesk_lib::config::load();
    aegisdesk_lib::identity::init(&config);
    aegisdesk_lib::win32::bootstrap::init(&config);
    aegisdesk_lib::run()
}
