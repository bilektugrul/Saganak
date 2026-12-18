//! The screen's own scale. Linux and macOS report it to the window, so it is read from the first shown window.

use std::sync::OnceLock;

static BASE: OnceLock<f64> = OnceLock::new();

/// The main screen's scale (1.0 until a window has been shown).
pub fn system_scale() -> f64 {
    BASE.get().copied().unwrap_or(1.0)
}

/// Keeps the first shown window's scale as the screen's; true the first time.
pub fn note_window(scale: f32) -> bool {
    BASE.set(f64::from(scale)).is_ok()
}

/// Whether the interface size is set through `SLINT_SCALE_FACTOR` before the window opens.
pub const SCALE_AT_START: bool = false;
