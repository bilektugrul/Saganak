//! Unpacks the setup, waits for it and cleans up after it.

use std::hash::{BuildHasher as _, Hasher as _, RandomState};
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use windows_sys::Win32::Globalization::GetUserDefaultUILanguage;
use windows_sys::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, MB_ICONERROR, MB_OK, MessageBoxW};

const SETUP: &str = "Saganak-Setup.exe";
static CARRIED: [(&str, &[u8]); 4] = [
    (SETUP, include_bytes!(env!("SAGANAK_CARRIED_SETUP"))),
    ("msvcp140.dll", include_bytes!(env!("SAGANAK_CARRIED_MSVCP140"))),
    ("vcruntime140.dll", include_bytes!(env!("SAGANAK_CARRIED_VCRUNTIME140"))),
    (
        "vcruntime140_1.dll",
        include_bytes!(env!("SAGANAK_CARRIED_VCRUNTIME140_1")),
    ),
];

/// The exit code of the setup.
pub fn run() -> i32 {
    start().unwrap_or_else(|error| {
        tell(&error);
        1
    })
}

fn start() -> io::Result<i32> {
    let folder = new_folder(&std::env::temp_dir())?;
    let done = unpack(&folder, &CARRIED).and_then(|()| open(&folder));
    remove(&folder);
    done
}

/// Always one made here: in a folder that was there already someone else could have put a library.
fn new_folder(parent: &Path) -> io::Result<PathBuf> {
    loop {
        let random = RandomState::new().build_hasher().finish();
        let folder = parent.join(format!("Saganak-setup-{random:016x}"));
        match std::fs::create_dir(&folder) {
            Ok(()) => return Ok(folder),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
}

fn unpack(folder: &Path, carried: &[(&str, &[u8])]) -> io::Result<()> {
    for (name, bytes) in carried.iter().filter(|(_, bytes)| !bytes.is_empty()) {
        std::fs::write(folder.join(name), bytes)?;
    }
    Ok(())
}

fn open(folder: &Path) -> io::Result<i32> {
    let mut setup = Command::new(folder.join(SETUP))
        .args(std::env::args_os().skip(1))
        // The folder a program works in can't be deleted.
        .current_dir(std::env::temp_dir())
        .spawn()?;
    let_it_come_forward(setup.id());
    Ok(setup.wait()?.code().unwrap_or(1))
}

/// A virus scanner may still be reading the files.
fn remove(folder: &Path) {
    for _ in 0..20 {
        if std::fs::remove_dir_all(folder).is_ok() || !folder.exists() {
            return;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

fn let_it_come_forward(process: u32) {
    // SAFETY: takes a process id and touches no memory.
    #[allow(unsafe_code)]
    unsafe {
        AllowSetForegroundWindow(process);
    }
}

fn tell(error: &io::Error) {
    const TURKISH: u16 = 0x1f;
    let wide = |text: &str| -> Vec<u16> { text.encode_utf16().chain(std::iter::once(0)).collect() };
    // SAFETY: it has no arguments.
    #[allow(unsafe_code)]
    let language = unsafe { GetUserDefaultUILanguage() };
    let text = if language & 0x3ff == TURKISH {
        format!(
            "Kurulum başlatılamadı: {error}\n\nGeçici klasörün bulunduğu diskte yer olduğundan emin olup yeniden deneyin."
        )
    } else {
        format!(
            "The setup couldn't start: {error}\n\nMake sure the drive with the temporary folder has room, then try again."
        )
    };
    let (text, title) = (wide(&text), wide("Sağanak"));
    // SAFETY: both texts end with a NUL and outlive the call.
    #[allow(unsafe_code)]
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}

#[cfg(test)]
mod tests {
    use saganak_tempdir::tempdir;

    use super::*;

    fn listed(folder: &Path) -> Vec<(String, Vec<u8>)> {
        let mut files: Vec<_> = std::fs::read_dir(folder)
            .unwrap()
            .flatten()
            .map(|e| {
                (
                    e.file_name().into_string().unwrap(),
                    std::fs::read(e.path()).unwrap_or_default(),
                )
            })
            .collect();
        files.sort();
        files
    }

    #[test]
    fn every_start_gets_a_folder_of_its_own() {
        let dir = tempdir().unwrap();
        let first = new_folder(dir.path()).unwrap();
        let second = new_folder(dir.path()).unwrap();
        assert_ne!(first, second);
        assert!(first.is_dir() && second.is_dir());
        assert!(
            new_folder(&dir.path().join("missing")).is_err(),
            "not tried for ever where none can be made"
        );
    }

    #[test]
    fn what_is_carried_comes_out_whole_and_goes_again() {
        let dir = tempdir().unwrap();
        let folder = new_folder(dir.path()).unwrap();
        unpack(&folder, &[(SETUP, b"program\0"), ("a.dll", b"library"), ("b.dll", b"")]).unwrap();
        assert_eq!(
            listed(&folder),
            [
                (SETUP.to_owned(), b"program\0".to_vec()),
                ("a.dll".to_owned(), b"library".to_vec())
            ]
        );
        remove(&folder);
        assert!(!folder.exists());
    }
}
