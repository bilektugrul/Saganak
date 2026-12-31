//! Opening `.torrent` files and magnet links with Sağanak: values under the user's own `Software\Classes`.

use std::io;
use std::path::Path;

use super::registry::{RegValue, changed, delete_tree, delete_value, read, value, write};

const TORRENT: &str = "Saganak.Torrent";
const EXTENSION: &str = r"Software\Classes\.torrent";
const MAGNET: &str = r"Software\Classes\magnet";
const CHOICES: [&str; 2] = [
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts\.torrent\UserChoice",
    r"Software\Microsoft\Windows\Shell\Associations\UrlAssociations\magnet\UserChoice",
];

fn command(exe: &Path) -> String {
    format!("\"{}\" \"%1\"", exe.display())
}

/// Everything written to open both kinds with `exe`.
pub fn association_values(exe: &Path) -> Vec<RegValue> {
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

pub fn owns_magnet(exe: &Path) -> bool {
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
            delete_value(EXTENSION, "");
        }
        if owns_magnet(&exe) {
            delete_tree(MAGNET);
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
