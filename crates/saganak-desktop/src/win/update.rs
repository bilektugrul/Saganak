//! Installing a newer release with its setup program.

use std::os::windows::process::CommandExt;
use std::path::Path;

use saganak_domain::settings::Settings;

pub const EXTENSION: &str = ".exe";

/// Whether this copy can put a newer one in its own place.
pub const fn can_install() -> bool {
    true
}

const DETACHED: u32 = 0x0000_0008;

/// Starts installing `installer`; true when the app should quit now so its files can be replaced.
pub fn install(installer: &Path, settings: &Settings) -> bool {
    std::process::Command::new(installer)
        .args(["--update", &crate::language(settings), settings.theme_mode.as_str()])
        .creation_flags(DETACHED)
        .spawn()
        .is_ok()
}
