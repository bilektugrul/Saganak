//! A window's handle and its title bar's colours. The setup program uses it too.

use raw_window_handle::{HasWindowHandle, RawWindowHandle};

/// The window's Win32 handle, once it has been shown.
pub fn hwnd(window: &slint::Window) -> Option<isize> {
    match window.window_handle().window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
        _ => None,
    }
}

/// Draws the window's title bar dark or light, and on Windows 11 in the app's surface colour (`0x00BBGGRR`).
pub fn set_dark_title_bar(hwnd: isize, dark: bool, caption: Option<u32>) {
    use windows_sys::Win32::Graphics::Dwm::{
        DWMWA_CAPTION_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute,
    };
    let set = |attribute: i32, value: u32| {
        // SAFETY: the pointer is to a live u32 whose size is passed with it; Windows 10 ignores unknown attributes.
        unsafe {
            DwmSetWindowAttribute(
                hwnd as windows_sys::Win32::Foundation::HWND,
                attribute.cast_unsigned(),
                std::ptr::from_ref(&value).cast(),
                4,
            );
        }
    };
    set(DWMWA_USE_IMMERSIVE_DARK_MODE, u32::from(dark));
    if let Some(color) = caption {
        set(DWMWA_CAPTION_COLOR, color);
    }
}
