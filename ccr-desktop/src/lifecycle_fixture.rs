#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
fn main() {
    ccr_gpui::run_lifecycle_fixture();
}

#[cfg(not(windows))]
fn main() {
    eprintln!("The native lifecycle fixture requires Windows.");
    std::process::exit(2);
}
