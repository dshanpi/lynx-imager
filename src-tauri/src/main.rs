// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(all(windows, feature = "a1-ui-test"))]
fn main() {
    std::process::exit(lynx_app_lib::run_ui_test());
}

#[cfg(not(all(windows, feature = "a1-ui-test")))]
fn main() {
    if let Some(code) = lynx_app_lib::card_worker_entry() {
        std::process::exit(code);
    }
    lynx_app_lib::run()
}
