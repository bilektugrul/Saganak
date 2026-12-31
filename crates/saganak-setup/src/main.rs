//! The program people download to install Sağanak on Windows. It carries the MSI and shows its own window for it.

#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
#[path = "../../saganak-desktop/src/win/autostart.rs"]
#[allow(dead_code, unsafe_code)]
mod autostart;
#[cfg(windows)]
mod folder;
#[cfg(windows)]
#[path = "../../saganak-desktop/src/locale.rs"]
mod locale;
#[cfg(windows)]
#[path = "../../saganak-desktop/src/paint.rs"]
mod paint;
#[cfg(windows)]
#[path = "../../saganak-desktop/src/win/registry.rs"]
#[allow(dead_code, unsafe_code)]
mod registry;
#[cfg(all(windows, test))]
mod snapshot;
#[cfg(windows)]
#[path = "../../saganak-desktop/src/theme.rs"]
#[allow(dead_code)]
mod theme;
#[cfg(windows)]
#[path = "../../saganak-desktop/src/win/title_bar.rs"]
#[allow(unsafe_code)]
mod title_bar;
#[cfg(windows)]
mod window;
#[cfg(windows)]
mod work;

#[cfg(windows)]
mod ui {
    #![allow(clippy::all, clippy::pedantic, clippy::unwrap_used)]
    slint::include_modules!();
}

#[cfg(windows)]
use ui::*;

/// NUL-terminated UTF-16, for Win32 calls.
#[cfg(windows)]
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
fn main() -> Result<(), slint::PlatformError> {
    window::run()
}

#[cfg(not(windows))]
fn main() {}
