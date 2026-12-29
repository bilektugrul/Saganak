//! Installing a newer release with Windows Installer.

use std::os::windows::process::CommandExt;
use std::path::Path;

pub const EXTENSION: &str = ".msi";

/// Whether this copy can put a newer one in its own place.
pub const fn can_install() -> bool {
    true
}

const DETACHED: u32 = 0x0000_0008;

/// Starts installing `installer`; true when the app should quit now so its files can be replaced.
pub fn install(installer: &Path) -> bool {
    std::process::Command::new("msiexec")
        .arg("/i")
        .arg(installer)
        .arg("/passive")
        .creation_flags(DETACHED)
        .spawn()
        .is_ok()
}
