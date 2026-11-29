//! PS5 Rich Presence: shows what your PS5 is playing on your Discord profile.
//! This is the app: a window for the settings, and a tray icon that keeps
//! presence5 running in the background.
//!
//!   presence5                open the window (or bring it to the front)
//!   presence5 --background   start in the tray (used when opened at login)

#![cfg_attr(windows, windows_subsystem = "windows")]

mod autostart;
mod icon;
mod ipc;
mod service;
mod settings;
mod tray;
mod window;
#[cfg(windows)]
mod winreg;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |flag: &str| args.iter().any(|a| a == flag);
    let verbose = has("-v") || has("--verbose");

    if has("--version") {
        println!("{} {}", presence5::APP_NAME, presence5::VERSION);
        return;
    }
    if has("--window") {
        // The window, opened by the presence5 running in the tray.
        presence5::logger::init(verbose);
        window::run();
        return;
    }

    let background = has(autostart::BACKGROUND_FLAG);
    // Already running? Then just bring its window up.
    if let Some(mut running) = ipc::Client::connect() {
        if !background {
            let _ = running.request(&ipc::Request::Show);
        }
        return;
    }

    presence5::logger::init_with_file(verbose, presence5::logger::log_file_path());
    log::info!("{} {} starting{}", presence5::APP_NAME, presence5::VERSION, if background { " in the background" } else { "" });
    autostart::refresh();
    service::run(background);
}
