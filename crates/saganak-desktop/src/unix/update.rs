//! Installing a newer release: the app image replaces itself on Linux; on macOS the disk image is opened.

use std::path::Path;
use std::process::Command;

#[cfg(target_os = "macos")]
pub const EXTENSION: &str = ".dmg";
#[cfg(not(target_os = "macos"))]
pub const EXTENSION: &str = ".appimage";

/// Starts installing `installer`; true when the app should quit now.
#[cfg(target_os = "macos")]
pub fn install(installer: &Path) -> bool {
    Command::new("open").arg(installer).spawn().is_ok()
}

/// Starts installing `installer`; true when the app should quit now.
#[cfg(not(target_os = "macos"))]
pub fn install(installer: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    let Some(current) = std::env::var_os("APPIMAGE").map(std::path::PathBuf::from) else {
        return false;
    };
    let fresh = current.with_extension("new");
    let replaced = std::fs::copy(installer, &fresh).is_ok()
        && std::fs::set_permissions(&fresh, std::fs::Permissions::from_mode(0o755)).is_ok()
        && std::fs::rename(&fresh, &current).is_ok();
    if !replaced {
        let _ = std::fs::remove_file(&fresh);
    }
    replaced && Command::new(&current).spawn().is_ok()
}
