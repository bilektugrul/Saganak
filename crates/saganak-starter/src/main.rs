//! What people download to install Sağanak on Windows. It needs no library itself, and starts the real setup from a
//! new folder together with the libraries that one needs.

#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod start;

#[cfg(windows)]
fn main() {
    std::process::exit(start::run());
}

#[cfg(not(windows))]
fn main() {}
