//! Marks finished files as downloaded from the internet, as browsers do, so the system warns before running them.

use std::path::Path;

#[cfg(windows)]
pub fn mark_from_internet(path: &Path) {
    let mut stream = path.as_os_str().to_owned();
    stream.push(":Zone.Identifier");
    let _ = std::fs::write(stream, "[ZoneTransfer]\r\nZoneId=3\r\n");
}

#[cfg(target_os = "macos")]
pub fn mark_from_internet(path: &Path) {
    let _ = std::process::Command::new("xattr")
        .args(["-w", "com.apple.quarantine", "0081;00000000;Saganak;"])
        .arg(path)
        .status();
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn mark_from_internet(_path: &Path) {}
