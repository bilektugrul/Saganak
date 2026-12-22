//! Opening `.torrent` files and magnet links with Sağanak: values under the user's own `Software\Classes`.

use std::io;
use std::path::Path;
use std::ptr::null;

use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegDeleteTreeW, RegGetValueW, RegSetKeyValueW,
};
use windows_sys::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify};

use super::wide;

const TORRENT: &str = "Saganak.Torrent";
const EXTENSION: &str = r"Software\Classes\.torrent";
const MAGNET: &str = r"Software\Classes\magnet";
const CHOICES: [&str; 2] = [
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts\.torrent\UserChoice",
    r"Software\Microsoft\Windows\Shell\Associations\UrlAssociations\magnet\UserChoice",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegValue {
    pub key: String,
    /// Empty for the key's default value.
    pub name: &'static str,
    pub data: String,
}

fn command(exe: &Path) -> String {
    format!("\"{}\" \"%1\"", exe.display())
}

/// Everything written to open both kinds with `exe`.
pub fn association_values(exe: &Path) -> Vec<RegValue> {
    let value = |key: &str, name, data: &str| RegValue {
        key: key.to_owned(),
        name,
        data: data.to_owned(),
    };
    let class = format!(r"Software\Classes\{TORRENT}");
    let icon = format!("\"{}\",0", exe.display());
    let open = command(exe);
    vec![
        value(&class, "", "Torrent"),
        value(&format!(r"{class}\DefaultIcon"), "", &icon),
        value(&format!(r"{class}\shell\open\command"), "", &open),
        value(EXTENSION, "", TORRENT),
        value(MAGNET, "", "URL:Magnet link"),
        value(MAGNET, "URL Protocol", ""),
        value(&format!(r"{MAGNET}\DefaultIcon"), "", &icon),
        value(&format!(r"{MAGNET}\shell\open\command"), "", &open),
    ]
}

fn read(key: &str, name: &str) -> Option<String> {
    let mut text = [0_u16; 1024];
    let mut size = u32::try_from(size_of_val(&text)).ok()?;
    // SAFETY: the buffer is live and `size` holds its length in bytes; both strings end with a NUL.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide(key).as_ptr(),
            wide(name).as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            text.as_mut_ptr().cast(),
            &raw mut size,
        )
    };
    let len = (size as usize / 2).saturating_sub(1).min(text.len());
    (status == ERROR_SUCCESS).then(|| String::from_utf16_lossy(&text[..len]))
}

fn write(v: &RegValue) -> io::Result<()> {
    let data = wide(&v.data);
    let bytes = u32::try_from(data.len() * 2).unwrap_or(0);
    // SAFETY: the strings end with a NUL and `bytes` is the length of `data`.
    let status = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            wide(&v.key).as_ptr(),
            wide(v.name).as_ptr(),
            REG_SZ,
            data.as_ptr().cast(),
            bytes,
        )
    };
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(i32::try_from(status).unwrap_or(0)))
    }
}

fn changed() {
    // SAFETY: this event takes no items.
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED.cast_signed(), SHCNF_IDLIST, null(), null()) };
}

fn owns_magnet(exe: &Path) -> bool {
    read(&format!(r"{MAGNET}\shell\open\command"), "").is_some_and(|c| c.eq_ignore_ascii_case(&command(exe)))
}

fn owns_files() -> bool {
    read(EXTENSION, "").is_some_and(|v| v == TORRENT)
}

pub fn enabled() -> bool {
    std::env::current_exe().is_ok_and(|exe| owns_files() && owns_magnet(&exe))
}

/// Whether the user picked another app in Windows, which only they can change there.
pub fn taken() -> bool {
    CHOICES
        .iter()
        .any(|key| read(key, "ProgId").is_some_and(|id| !id.starts_with("Saganak.") && id != "magnet"))
}

/// Turning it off removes only what still points to this copy.
pub fn set(on: bool) -> io::Result<()> {
    let exe = std::env::current_exe()?;
    if on {
        for value in association_values(&exe) {
            write(&value)?;
        }
    } else {
        if owns_files() {
            // SAFETY: both strings end with a NUL.
            unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, wide(EXTENSION).as_ptr(), wide("").as_ptr()) };
        }
        if owns_magnet(&exe) {
            // SAFETY: the string ends with a NUL.
            unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, wide(MAGNET).as_ptr()) };
        }
    }
    changed();
    Ok(())
}

/// The Windows page where the user can pick another app for them.
pub fn open_system_settings() {
    let _ = std::process::Command::new("explorer.exe")
        .arg("ms-settings:defaultapps")
        .spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_kinds_open_this_copy_with_the_link_quoted() {
        let values = association_values(Path::new(r"C:\Sağanak\Saganak.exe"));
        let opens: Vec<_> = values.iter().filter(|v| v.key.ends_with("command")).collect();
        assert_eq!(opens.len(), 2);
        assert!(opens.iter().all(|v| v.data == r#""C:\Sağanak\Saganak.exe" "%1""#));
        assert!(values.iter().any(|v| v.key == EXTENSION && v.data == TORRENT));
        assert!(values.iter().any(|v| v.key == MAGNET && v.name == "URL Protocol"));
        assert!(values.iter().all(|v| v.key.starts_with(r"Software\Classes\")));
    }
}
