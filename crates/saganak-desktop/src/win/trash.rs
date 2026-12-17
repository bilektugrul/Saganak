//! Deleting into the Recycle Bin, so a deleted download can still be restored, when the setting asks for it.

use std::io;
use std::path::Path;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering};

use windows_sys::Win32::UI::Shell::{
    FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, SHFILEOPSTRUCTW, SHFileOperationW,
};

static ENABLED: AtomicBool = AtomicBool::new(false);

pub fn set_enabled(on: bool) {
    ENABLED.store(on, Ordering::Relaxed);
}

/// Removes a finished file: into the Recycle Bin when that is turned on, for good otherwise.
pub fn delete(path: &Path) -> io::Result<()> {
    if ENABLED.load(Ordering::Relaxed) {
        return remove(path);
    }
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

pub fn remove(path: &Path) -> io::Result<()> {
    if !path.exists() {
        return Ok(());
    }
    // The list of paths ends with an extra NUL.
    let mut from: Vec<u16> = path.as_os_str().to_string_lossy().encode_utf16().collect();
    from.extend([0, 0]);
    let mut op = SHFILEOPSTRUCTW {
        hwnd: null_mut(),
        wFunc: FO_DELETE,
        pFrom: from.as_ptr(),
        pTo: null_mut(),
        fFlags: u16::try_from(FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI).unwrap_or(0),
        fAnyOperationsAborted: 0,
        hNameMappings: null_mut(),
        lpszProgressTitle: null_mut(),
    };
    match unsafe { SHFileOperationW(&raw mut op) } {
        0 => Ok(()),
        code => Err(io::Error::other(format!("Recycle Bin error {code:#x}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_leaves_its_folder() {
        let dir = std::env::temp_dir().join(format!("saganak-trash-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap_or_default();
        let file = dir.join("deleted.txt");
        std::fs::write(&file, b"x").unwrap_or_default();
        assert!(remove(&file).is_ok());
        assert!(!file.exists());
        assert!(remove(&file).is_ok());
        let _ = std::fs::remove_dir(&dir);
    }
}
