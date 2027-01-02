//! Installing a newer release: the app image replaces itself on Linux; on macOS the disk image is opened.

use std::path::Path;
use std::process::Command;

use saganak_domain::settings::Settings;

#[cfg(target_os = "macos")]
pub const EXTENSION: &str = ".dmg";
#[cfg(not(target_os = "macos"))]
pub const EXTENSION: &str = ".appimage";

/// Whether this copy can put a newer one in its own place.
#[cfg(target_os = "macos")]
pub const fn can_install() -> bool {
    true
}

/// Whether this copy can put a newer one in its own place; one from the archive or built by hand can't.
#[cfg(not(target_os = "macos"))]
pub fn can_install() -> bool {
    std::env::var_os("APPIMAGE").is_some()
}

/// Starts installing `installer`; true when the app should quit now.
#[cfg(target_os = "macos")]
pub fn install(installer: &Path, _: &Settings) -> bool {
    Command::new("open").arg(installer).spawn().is_ok()
}

/// Starts installing `installer`; true when the app should quit now.
#[cfg(not(target_os = "macos"))]
pub fn install(installer: &Path, _: &Settings) -> bool {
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
