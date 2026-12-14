#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod tray;

#[cfg(windows)]
fn main() {
    if let Err(error) = tray::run() {
        tray::report(&error.to_string());
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("The workbench tray requires Windows.");
}
