//! Whether the system asks apps for less motion.

use windows_sys::Win32::UI::WindowsAndMessaging::{SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW};

/// Windows answers `reduced` at once, so nothing has to be asked ahead.
pub fn renew(_changed: impl FnOnce() + Send + 'static) {}

/// True when "Animation effects" is off in the Windows settings.
pub fn reduced() -> bool {
    let mut on: i32 = 1;
    // SAFETY: the call writes one BOOL into `on`, which lives for the whole call.
    let ok = unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&raw mut on).cast(), 0) };
    ok != 0 && on == 0
}
