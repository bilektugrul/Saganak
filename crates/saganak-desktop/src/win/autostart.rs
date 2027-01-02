//! Starting with Windows: a value under the user's `Run` key opens the app in the tray at sign-in.

use std::io;
use std::path::Path;

use super::registry;

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE: &str = "Sağanak";
pub const BACKGROUND_FLAG: &str = "--background";

fn command(exe: &Path) -> String {
    format!("\"{}\" {BACKGROUND_FLAG}", exe.display())
}

/// Whether it is `exe` that starts.
pub fn starts(exe: &Path) -> bool {
    registry::read(RUN_KEY, VALUE).is_some_and(|c| c.eq_ignore_ascii_case(&command(exe)))
}

pub fn enabled() -> bool {
    registry::read(RUN_KEY, VALUE).is_some()
}

pub fn set(on: bool) -> io::Result<()> {
    set_for(&std::env::current_exe()?, on)
}

pub fn set_for(exe: &Path, on: bool) -> io::Result<()> {
    if on {
        // A new Windows user may not have the key yet; this makes it.
        return registry::write(&registry::value(RUN_KEY, VALUE, &command(exe)));
    }
    registry::delete_value(RUN_KEY, VALUE);
    Ok(())
}
