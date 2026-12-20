//! Windows integration: tray icon and notifications, taskbar progress, one running copy, starting with Windows,
//! the Recycle Bin, the network state and the proxy settings.

#![allow(unsafe_code)]

pub mod autostart;
pub mod browsers;
pub mod console;
pub mod dpi;
pub mod drop;
pub mod firefox;
pub mod motion;
pub mod network;
pub mod power;
pub mod proxy;
pub mod taskbar;
pub mod trash;
pub mod tray;
pub mod update;

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::UI::WindowsAndMessaging::{IsIconic, SW_RESTORE, SetForegroundWindow, ShowWindow};

/// Changes whenever the clipboard's contents change.
pub fn clipboard_seq() -> u32 {
    // SAFETY: a plain call without pointers.
    unsafe { windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber() }
}

/// NUL-terminated UTF-16, for Win32 calls.
pub(crate) fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Copies `text` into a fixed Win32 text field, cutting it to fit.
pub(crate) fn fill(field: &mut [u16], text: &str) {
    let mut units: Vec<u16> = text.encode_utf16().take(field.len() - 1).collect();
    units.push(0);
    field[..units.len()].copy_from_slice(&units);
}

/// The window's Win32 handle, once it has been shown.
pub fn hwnd(window: &slint::Window) -> Option<isize> {
    match window.window_handle().window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
        _ => None,
    }
}

/// Draws the window's title bar dark or light.
pub fn set_dark_title_bar(hwnd: isize, dark: bool) {
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
    let value: i32 = i32::from(dark);
    // SAFETY: the pointer is to a live i32 whose size is passed with it.
    unsafe {
        DwmSetWindowAttribute(
            hwnd as windows_sys::Win32::Foundation::HWND,
            DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
            std::ptr::from_ref(&value).cast(),
            4,
        );
    }
}

/// Whether a point (physical pixels) is on one of the screens now attached.
pub fn on_a_screen(x: i32, y: i32) -> bool {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONULL, MonitorFromPoint};
    // SAFETY: a plain call with a point passed by value.
    !unsafe { MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONULL) }.is_null()
}

/// Brings the window in front of others, restoring it when minimized.
pub fn raise(hwnd: isize) {
    let h = hwnd as windows_sys::Win32::Foundation::HWND;
    unsafe {
        if IsIconic(h) != 0 {
            ShowWindow(h, SW_RESTORE);
        }
        SetForegroundWindow(h);
    }
}
