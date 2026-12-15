#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod tray;
#[cfg(windows)]
#[path = "../../../updates/mod.rs"]
mod updates;

#[cfg(windows)]
fn main() {
    if let Err(error) = tray::run() {
        if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--update-handover"))
        {
            std::process::exit(2);
        }
        tray::report(&error.to_string());
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("The workbench tray requires Windows.");
}
