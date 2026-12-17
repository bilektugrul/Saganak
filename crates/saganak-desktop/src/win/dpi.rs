//! The screen's own scale, so the interface size setting can be applied on top of it.

use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForSystem, SetProcessDpiAwarenessContext,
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
