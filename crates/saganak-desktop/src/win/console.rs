//! Printing to the console the app was started from; the app has no console of its own.

use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};

/// Writes to the parent console from now on; false when there is none (started from Explorer).
pub fn attach() -> bool {
    // SAFETY: a plain call without pointers.
    unsafe { AttachConsole(ATTACH_PARENT_PROCESS) != 0 }
}
