//! Windows integration: tray icon and notifications, taskbar progress, one running copy, starting with Windows,
//! the Recycle Bin, the network state and the proxy settings.

#![allow(unsafe_code)]

#[cfg(test)]
mod add_window_test;
#[cfg(feature = "torrent")]
pub mod associations;
pub mod autostart;
pub mod browsers;
pub mod console;
pub mod data;
pub mod dpi;
pub mod drop;
pub mod explorer;
pub mod firefox;
pub mod firewall;
pub mod motion;
pub mod network;
#[cfg(test)]
mod own_window_test;
pub mod power;
pub mod proxy;
mod registry;
pub mod shortcuts;
pub mod taskbar;
pub mod trash;
pub mod tray;
pub mod uninstall;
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

/// `text` as a fixed Win32 text field, cut to fit.
pub(crate) fn fixed<const N: usize>(text: &str) -> [u16; N] {
    let mut field = [0; N];
    for (to, unit) in field[..N - 1].iter_mut().zip(text.encode_utf16()) {
        *to = unit;
    }
    field
}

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

/// Whether a point (physical pixels) is on one of the screens now attached.
pub fn on_a_screen(x: i32, y: i32) -> bool {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONULL, MonitorFromPoint};
    // SAFETY: a plain call with a point passed by value.
    !unsafe { MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONULL) }.is_null()
}

/// The part of the screen at this point (physical pixels), or of the main one, that the taskbar leaves free.
pub fn work_area(at: Option<(i32, i32)>) -> Option<crate::add_window::Rect> {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint,
    };
    let (x, y) = at.unwrap_or_default();
    let which = if at.is_some() {
        MONITOR_DEFAULTTONEAREST
    } else {
        MONITOR_DEFAULTTOPRIMARY
    };
    let mut info = MONITORINFO {
        cbSize: u32::try_from(std::mem::size_of::<MONITORINFO>()).unwrap_or(0),
        ..Default::default()
    };
    // SAFETY: a point passed by value, and a live struct whose size is written in it.
    let known = unsafe { GetMonitorInfoW(MonitorFromPoint(POINT { x, y }, which), &raw mut info) };
    let r = info.rcWork;
    (known != 0).then(|| crate::add_window::Rect {
        x: r.left,
        y: r.top,
        width: r.right - r.left,
        height: r.bottom - r.top,
    })
}

/// Whether the person works in this window now.
pub fn is_active(window: &slint::Window) -> bool {
    // SAFETY: a plain call without arguments.
    let front = unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() };
    hwnd(window).is_some_and(|hwnd| front as isize == hwnd)
}

/// The window the person works in now, of whichever app.
pub fn front() -> Option<isize> {
    // SAFETY: a plain call without arguments.
    let front = unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() };
    Some(front as isize).filter(|front| *front != 0)
}

/// Gives the keys back to a window that was in front before; one that is gone, hidden or minimized stays as it is.
pub fn give_front(hwnd: isize) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{IsWindow, IsWindowVisible};
    let h = hwnd as windows_sys::Win32::Foundation::HWND;
    // SAFETY: the system checks the handle, also one of a window that is gone.
    unsafe {
        if IsWindow(h) != 0 && IsWindowVisible(h) != 0 && IsIconic(h) == 0 {
            SetForegroundWindow(h);
        }
    }
}

/// Whether a full-screen app, a game or a presentation is on screen.
pub fn busy_full_screen() -> bool {
    use windows_sys::Win32::UI::Shell::{
        QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState,
    };
    let mut state = 0;
    // SAFETY: the pointer is to a live i32 that is only written during the call.
    let result = unsafe { SHQueryUserNotificationState(&raw mut state) };
    result >= 0 && matches!(state, QUNS_BUSY | QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_PRESENTATION_MODE)
}

/// Keeps a window above the one it belongs to; without an owner it stands on its own.
pub fn set_owner(hwnd: isize, owner: Option<isize>) {
    #[cfg(target_pointer_width = "64")]
    use windows_sys::Win32::UI::WindowsAndMessaging::SetWindowLongPtrW as set_long;
    #[cfg(target_pointer_width = "32")]
    use windows_sys::Win32::UI::WindowsAndMessaging::SetWindowLongW as set_long;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWLP_HWNDPARENT, HWND_TOP, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos,
    };
    let h = hwnd as windows_sys::Win32::Foundation::HWND;
    // SAFETY: both are handles of this process's own windows; a stale one makes the call fail without effect.
    unsafe {
        set_long(h, GWLP_HWNDPARENT, owner.unwrap_or(0) as _);
        if owner.is_some() {
            // The system keeps the order of windows that are already open until one of them is moved.
            SetWindowPos(h, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
    }
}

/// The system's dialog that belongs to this window, or the window itself.
fn dialog_over(h: windows_sys::Win32::Foundation::HWND) -> windows_sys::Win32::Foundation::HWND {
    use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowExW, GW_OWNER, GetWindow, IsWindowVisible};
    let class = wide("#32770");
    let mut found = std::ptr::null_mut();
    loop {
        // SAFETY: the class name ends with a zero and outlives the call; the system checks the handles.
        unsafe {
            found = FindWindowExW(std::ptr::null_mut(), found, class.as_ptr(), std::ptr::null());
            if found.is_null() {
                return h;
            }
            if GetWindow(found, GW_OWNER) == h && IsWindowVisible(found) != 0 {
                return found;
            }
        }
    }
}

/// Brings the window in front of others, restoring it when minimized. While a dialog of the system blocks it, the
/// dialog gets the keys.
pub fn raise(hwnd: isize) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GWL_STYLE, GetWindowLongW, WS_DISABLED};
    let h = hwnd as windows_sys::Win32::Foundation::HWND;
    unsafe {
        if IsIconic(h) != 0 {
            ShowWindow(h, SW_RESTORE);
        }
        let blocked = GetWindowLongW(h, GWL_STYLE).cast_unsigned() & WS_DISABLED != 0;
        SetForegroundWindow(if blocked { dialog_over(h) } else { h });
    }
}
