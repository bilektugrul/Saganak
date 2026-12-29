//! The screen's own scale, so the interface size setting can be applied on top of it.

use slint::winit_030::WinitWindowAccessor;
use slint::winit_030::winit::window::Window;
use windows_sys::Win32::Foundation::POINT;
use windows_sys::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint};
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor, GetDpiForSystem, MDT_EFFECTIVE_DPI,
    SetProcessDpiAwarenessContext,
};

/// The main screen's scale (1.0 at 96 DPI).
pub fn system_scale() -> f64 {
    // SAFETY: plain calls without pointers; making the process aware first lets the real DPI be read.
    let dpi = unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        GetDpiForSystem()
    };
    if dpi == 0 { 1.0 } else { f64::from(dpi) / 96.0 }
}

/// The scale of the screen the window is on, or the main one's before the system has made the window.
pub fn scale_of(window: &slint::Window) -> f64 {
    window
        .with_winit_window(Window::scale_factor)
        .unwrap_or_else(system_scale)
}

/// The scale of the screen at this point (physical pixels), or of the main one.
pub fn scale_at(at: Option<(i32, i32)>) -> Option<f64> {
    let (x, y) = at.unwrap_or_default();
    let which = if at.is_some() {
        MONITOR_DEFAULTTONEAREST
    } else {
        MONITOR_DEFAULTTOPRIMARY
    };
    let (mut dpi, mut same) = (0, 0);
    // SAFETY: a point passed by value, and pointers to two live u32 that are only written during the call.
    let result = unsafe {
        let screen = MonitorFromPoint(POINT { x, y }, which);
        GetDpiForMonitor(screen, MDT_EFFECTIVE_DPI, &raw mut dpi, &raw mut same)
    };
    (result >= 0 && dpi > 0).then(|| f64::from(dpi) / 96.0)
}

/// Windows reports the screen's scale itself, so a shown window adds nothing.
pub fn note_window(_scale: f32) {}

/// Whether the interface size is set through `SLINT_SCALE_FACTOR` before the window opens.
pub const SCALE_AT_START: bool = true;
