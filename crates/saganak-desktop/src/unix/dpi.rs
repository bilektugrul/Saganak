//! The screen's own scale. Linux and macOS report it to the window, so it is read from the first shown window.

use std::sync::OnceLock;

use slint::winit_030::WinitWindowAccessor;
use slint::winit_030::winit::window::Window;

static BASE: OnceLock<f64> = OnceLock::new();

/// The main screen's scale (1.0 until a window has been shown).
pub fn system_scale() -> f64 {
    BASE.get().copied().unwrap_or(1.0)
}

/// The scale of the screen the window is on, or the one somebody set for every screen.
pub fn scale_of(window: &slint::Window) -> f64 {
    if std::env::var_os("SLINT_SCALE_FACTOR").is_some() {
        return system_scale();
    }
    window
        .with_winit_window(Window::scale_factor)
        .unwrap_or_else(system_scale)
}

/// Only Windows tells the scale of a screen without a window on it.
pub fn scale_at(_at: Option<(i32, i32)>) -> Option<f64> {
    None
}

/// Keeps the first shown window's scale as the screen's.
pub fn note_window(scale: f32) {
    let _ = BASE.set(f64::from(scale));
}

/// Whether the interface size is set through `SLINT_SCALE_FACTOR` before the window opens.
pub const SCALE_AT_START: bool = false;
