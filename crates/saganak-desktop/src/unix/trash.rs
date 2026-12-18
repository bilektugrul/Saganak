//! Deleting into the trash, so a deleted download can still be restored, when the setting asks for it.

use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

static ENABLED: AtomicBool = AtomicBool::new(false);

pub fn set_enabled(on: bool) {
    ENABLED.store(on, Ordering::Relaxed);
}

#[cfg(target_os = "macos")]
fn to_trash(path: &Path) -> io::Result<()> {
    let quoted = path.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\"");
    let script = format!("tell application \"Finder\" to delete POSIX file \"{quoted}\"");
    run(std::process::Command::new("osascript").args(["-e", &script]))
}

#[cfg(not(target_os = "macos"))]
fn to_trash(path: &Path) -> io::Result<()> {
    run(std::process::Command::new("gio").arg("trash").arg(path))
}

fn run(command: &mut std::process::Command) -> io::Result<()> {
    let status = command
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!("moving to the trash failed: {status}")))
    }
}

/// Removes a finished file: into the trash when that is turned on, for good otherwise.
pub fn delete(path: &Path) -> io::Result<()> {
    if ENABLED.load(Ordering::Relaxed) && path.exists() {
        return to_trash(path);
    }
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}
