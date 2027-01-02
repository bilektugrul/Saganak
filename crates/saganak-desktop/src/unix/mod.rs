//! Linux and macOS integration with the same shape as the Windows one: the tray icon and notifications, starting at
//! sign-in, the trash, the browser helper and power actions. There is no taskbar progress yet.

#[cfg(feature = "torrent")]
pub mod associations;
pub mod autostart;
pub mod browsers;
pub mod console;
pub mod dpi;
pub mod firefox;
pub mod motion;
pub mod network;
pub mod power;
pub mod proxy;
pub mod running;
pub mod taskbar;
pub mod trash;
pub mod tray;
pub mod update;

use slint::winit_030::WinitWindowAccessor;
use slint::winit_030::winit::window::Window;

/// The window's native handle; only Windows uses it.
pub fn hwnd(_window: &slint::Window) -> Option<isize> {
    None
}

pub fn set_owner(_hwnd: isize, _owner: Option<isize>) {}

pub fn work_area(_at: Option<(i32, i32)>) -> Option<crate::add_window::Rect> {
    None
}

/// Whether the person works in this window now.
pub fn is_active(window: &slint::Window) -> bool {
    window.with_winit_window(Window::has_focus).unwrap_or(false)
}

pub fn front() -> Option<isize> {
    None
}

pub fn give_front(_hwnd: isize) {}

pub fn busy_full_screen() -> bool {
    false
}

pub fn set_dark_title_bar(_hwnd: isize, _dark: bool, _caption: Option<u32>) {}

pub fn on_a_screen(_x: i32, _y: i32) -> bool {
    true
}

/// Changes whenever the clipboard's text changes.
pub fn clipboard_seq() -> u32 {
    let text = crate::clipboard::text().unwrap_or_default();
    text.bytes()
        .fold(0x811c_9dc5_u32, |h, b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193))
}

/// The program to point launchers at: the app image when running from one, else this binary.
pub fn app_path() -> std::path::PathBuf {
    std::env::var_os("APPIMAGE")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::current_exe().ok())
        .unwrap_or_default()
}
