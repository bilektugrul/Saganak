//! Where the data is. A copy the Windows installer put somewhere keeps it in its own folder; until 0.10.0 it was in
//! `%APPDATA%\Saganak`, and it is still used from there until the app has moved it.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

/// The data folder inside the folder the app is installed in.
pub const FOLDER: &str = "UserData";
/// The file that makes a folder the one in use; it is moved last.
pub const DATABASE: &str = "saganak.db";
const LEGACY_STATS: &str = "stats.db";
/// Browsers load the unpacked extension from where it was put, so it never moves.
pub const EXTENSION: &str = "extension";

/// The folder to use: `home` unless only an earlier one has data.
#[cfg(any(windows, test))]
fn choose(home: PathBuf, earlier: &[PathBuf]) -> PathBuf {
    if home.join(DATABASE).is_file() {
        return home;
    }
    [DATABASE, LEGACY_STATS]
        .iter()
        .find_map(|file| earlier.iter().find(|dir| dir.join(file).is_file()))
        .cloned()
        .unwrap_or(home)
}

/// The libraries the installer puts beside the program.
pub const RUNTIME: [&str; 3] = ["msvcp140.dll", "vcruntime140.dll", "vcruntime140_1.dll"];

/// In an install folder that is the data folder too.
const PROGRAM: [&str; 4] = [FOLDER, "Saganak.exe", "saganak-nmhost.exe", crate::HOST_TARGET_FILE];

/// Moves what is in `from` to `to`, together with what is there. When it can't, everything stays in `from`.
pub fn move_data(from: &Path, to: &Path) -> io::Result<()> {
    std::fs::create_dir_all(to)?;
    let mut names = Vec::new();
    for entry in std::fs::read_dir(from)? {
        let name = entry?.file_name();
        let stays = |other: &&str| name.eq_ignore_ascii_case(other);
        if name != EXTENSION && !PROGRAM.iter().chain(&RUNTIME).any(stays) {
            names.push(name);
        }
    }
    names.sort_by_key(|name| (name == DATABASE, name == LEGACY_STATS));
    let mut moved = Vec::new();
    let renamed = names
        .iter()
        .try_for_each(|name| rename(&from.join(name), &to.join(name), &mut moved));
    if let Err(e) = renamed {
        for (old, new) in moved.iter().rev() {
            if let Some(dir) = old.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let _ = std::fs::rename(new, old);
        }
        if e.kind() != io::ErrorKind::CrossesDevices {
            return Err(e);
        }
        copy_data(from, to, &names)?;
    }
    let _ = std::fs::remove_dir(from);
    Ok(())
}

/// Renames `old` to `new`; a folder that is there already gets what is in the old one.
fn rename(old: &Path, new: &Path, moved: &mut Vec<(PathBuf, PathBuf)>) -> io::Result<()> {
    if old.is_dir() && new.is_dir() {
        let entries: Vec<_> = std::fs::read_dir(old)?.collect::<io::Result<_>>()?;
        for entry in entries {
            let name = entry.file_name();
            rename(&old.join(&name), &new.join(&name), moved)?;
        }
        return std::fs::remove_dir(old);
    }
    std::fs::rename(old, new)?;
    moved.push((old.to_path_buf(), new.to_path_buf()));
    Ok(())
}

/// Takes `names` to another drive. Only one of the folders has the database afterwards.
fn copy_data(from: &Path, to: &Path, names: &[OsString]) -> io::Result<()> {
    for name in names {
        copy(&from.join(name), &to.join(name))?;
    }
    let old = from.join(DATABASE);
    if old.is_file()
        && let Err(e) = std::fs::remove_file(old)
    {
        let _ = std::fs::remove_file(to.join(DATABASE));
        return Err(e);
    }
    for name in names {
        let _ = remove(&from.join(name));
    }
    Ok(())
}

fn copy(old: &Path, new: &Path) -> io::Result<()> {
    if old.is_dir() {
        std::fs::create_dir_all(new)?;
        for entry in std::fs::read_dir(old)? {
            let name = entry?.file_name();
            copy(&old.join(&name), &new.join(&name))?;
        }
        return Ok(());
    }
    let mut part = new.as_os_str().to_owned();
    part.push(".part");
    std::fs::copy(old, &part)?;
    std::fs::OpenOptions::new().write(true).open(&part)?.sync_all()?;
    std::fs::rename(&part, new)
}

/// Deletes a file or a folder with everything in it.
pub fn remove(path: &Path) -> io::Result<()> {
    if path.is_dir() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    }
}

#[cfg(windows)]
mod installed {
    use super::{EXTENSION, FOLDER, PathBuf, choose};

    /// What the installer and the app write under the user's own part of the registry.
    pub const KEY: &str = r"Software\Saganak";
    /// The last data folder used, for a later install in another folder.
    pub const DATA: &str = "DataDir";
    /// Where the extension stayed when the data moved.
    pub const EXTENSION_DIR: &str = "ExtensionDir";

    fn registered(name: &str) -> Option<PathBuf> {
        use windows_sys::Win32::Foundation::ERROR_SUCCESS;
        use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};

        let wide = |text: &str| -> Vec<u16> { text.encode_utf16().chain(std::iter::once(0)).collect() };
        let mut text = [0_u16; 1024];
        let mut size = u32::try_from(size_of_val(&text)).ok()?;
        // SAFETY: the buffer is live and `size` holds its length in bytes; both strings end with a NUL.
        #[allow(unsafe_code)]
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                wide(KEY).as_ptr(),
                wide(name).as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                text.as_mut_ptr().cast(),
                &raw mut size,
            )
        };
        let len = (size as usize / 2).saturating_sub(1).min(text.len());
        (status == ERROR_SUCCESS && len > 0).then(|| PathBuf::from(String::from_utf16_lossy(&text[..len])))
    }

    /// The folder the installer last put the app into.
    pub fn installed_in() -> Option<PathBuf> {
        registered("InstallDir").filter(|dir| dir.join("Saganak.exe").is_file())
    }

    /// The data folder of the app installed in `dir`.
    pub fn data_of(dir: &std::path::Path) -> PathBuf {
        let earlier: Vec<PathBuf> = registered(DATA)
            .into_iter()
            .chain([crate::platform_data_dir()])
            .collect();
        choose(dir.join(FOLDER), &earlier)
    }

    /// The folder of this copy when it is the one the installer put there.
    pub fn install_dir() -> Option<PathBuf> {
        let own = std::env::current_exe().ok()?.parent()?.to_path_buf();
        let name = |dir: &PathBuf| dir.to_string_lossy().trim_end_matches('\\').to_lowercase();
        registered("InstallDir")
            .is_some_and(|dir| name(&dir) == name(&own))
            .then_some(own)
    }

    /// Where the data of this copy belongs; `None` when it isn't installed or was given a folder.
    pub fn home() -> Option<PathBuf> {
        if !crate::default_data_dir() {
            return None;
        }
        install_dir().map(|dir| dir.join(FOLDER))
    }

    pub fn in_use(usual: PathBuf) -> PathBuf {
        install_dir().map_or(usual, |dir| data_of(&dir))
    }

    /// Where the browser extension is unpacked.
    pub fn extension_dir(data: &std::path::Path) -> PathBuf {
        let stayed = crate::default_data_dir().then(|| {
            let usual = crate::platform_data_dir().join(EXTENSION);
            registered(EXTENSION_DIR).into_iter().chain([usual])
        });
        stayed
            .into_iter()
            .flatten()
            .find(|dir| dir.join("chromium").is_dir())
            .unwrap_or_else(|| data.join(EXTENSION))
    }
}

#[cfg(windows)]
pub use installed::{DATA, EXTENSION_DIR, KEY, data_of, extension_dir, home, in_use, install_dir, installed_in};

#[cfg(not(windows))]
pub fn extension_dir(data: &Path) -> PathBuf {
    data.join(EXTENSION)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn read(path: &Path) -> String {
        std::fs::read_to_string(path).unwrap()
    }

    #[test]
    fn data_is_used_where_it_is() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let [home, last, usual] = ["home", "last", "usual"].map(|n| dir.path().join(n));
        let chosen = || choose(home.clone(), &[last.clone(), usual.clone()]);
        assert_eq!(chosen(), home, "a new install");
        put(&last.join(LEGACY_STATS), "");
        assert_eq!(chosen(), last);
        put(&usual.join(DATABASE), "");
        assert_eq!(chosen(), usual, "a database comes before old statistics");
        put(&last.join(DATABASE), "");
        assert_eq!(chosen(), last);
        put(&home.join(DATABASE), "");
        assert_eq!(chosen(), home);
    }

    #[test]
    fn everything_but_the_extension_moves() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let (from, to) = (dir.path().join("from"), dir.path().join("to"));
        put(&from.join(DATABASE), "new");
        put(&from.join("cache/torrent/parts/a"), "part");
        put(&from.join("extension/chromium/manifest.json"), "{}");
        put(&to.join("native-host.log"), "kept");
        put(&to.join("cache/torrent/parts/b"), "moved before an interruption");

        move_data(&from, &to).unwrap();
        assert_eq!(read(&to.join(DATABASE)), "new");
        assert_eq!(read(&to.join("cache/torrent/parts/a")), "part");
        assert_eq!(read(&to.join("cache/torrent/parts/b")), "moved before an interruption");
        assert_eq!(read(&to.join("native-host.log")), "kept");
        assert_eq!(read(&from.join("extension/chromium/manifest.json")), "{}");
        assert_eq!(std::fs::read_dir(&from).unwrap().count(), 1);
    }

    #[test]
    fn the_program_stays_where_it_is_installed() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let (from, to) = (dir.path().to_path_buf(), dir.path().join(FOLDER));
        let program = ["Saganak.exe"].into_iter().chain(RUNTIME);
        for name in program.clone() {
            put(&from.join(name), "program");
        }
        put(&from.join(DATABASE), "data");
        move_data(&from, &to).unwrap();
        for name in program {
            assert!(from.join(name).is_file() && !to.join(name).exists(), "{name}");
        }
        assert!(!from.join(DATABASE).exists());
        assert_eq!(read(&to.join(DATABASE)), "data");
    }

    #[cfg(windows)]
    #[test]
    fn a_move_that_fails_takes_everything_back() {
        use std::os::windows::fs::OpenOptionsExt;

        let dir = saganak_tempdir::tempdir().unwrap();
        let (from, to) = (dir.path().join("from"), dir.path().join("to"));
        put(&from.join("devices.json"), "devices");
        put(&from.join("cache/a"), "a");
        put(&to.join("cache/b"), "b");
        put(&from.join(DATABASE), "data");
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(from.join(DATABASE))
            .unwrap();

        assert!(move_data(&from, &to).is_err());
        drop(held);
        assert_eq!(read(&from.join(DATABASE)), "data");
        assert_eq!(read(&from.join("devices.json")), "devices");
        assert_eq!(read(&from.join("cache/a")), "a");
        assert!(!to.join("devices.json").exists() && !to.join("cache/a").exists());
        move_data(&from, &to).unwrap();
        assert!(to.join(DATABASE).is_file() && !from.exists());
    }

    #[test]
    fn another_drive_gets_a_copy() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let (from, to) = (dir.path().join("from"), dir.path().join("to"));
        put(&from.join("a/b"), "new");
        put(&to.join("a/b"), "old");
        put(&from.join(DATABASE), "data");
        copy_data(&from, &to, &["a".into(), DATABASE.into()]).unwrap();
        assert_eq!(read(&to.join("a/b")), "new");
        assert_eq!(read(&to.join(DATABASE)), "data");
        assert!(!to.join("a/b.part").exists());
        assert_eq!(std::fs::read_dir(&from).unwrap().count(), 0);
    }
}
