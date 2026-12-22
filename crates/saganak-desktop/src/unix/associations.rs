//! Opening `.torrent` files and magnet links with Sağanak: the desktop's default apps on Linux. macOS hands files
//! over in a way the window toolkit doesn't pass on yet, so there it stays off.

#[cfg(target_os = "macos")]
use std::io;

#[cfg(not(target_os = "macos"))]
mod linux {
    use std::io;
    use std::path::PathBuf;
    use std::process::Command;

    const ENTRY: &str = "saganak.desktop";
    const TYPES: [&str; 2] = ["application/x-bittorrent", "x-scheme-handler/magnet"];

    fn dir(var: &str, fallback: &str) -> PathBuf {
        let home = std::env::var_os("HOME").map_or_else(PathBuf::new, PathBuf::from);
        std::env::var_os(var).map_or_else(|| home.join(fallback), PathBuf::from)
    }

    pub fn enabled() -> bool {
        TYPES.iter().all(|t| {
            Command::new("xdg-mime")
                .args(["query", "default", t])
                .output()
                .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).trim() == ENTRY)
        })
    }

    /// The lines of `mimeapps.list` without the ones that make Sağanak the default for torrents.
    pub fn without_us(text: &str) -> String {
        text.lines()
            .filter(|l| !TYPES.iter().any(|t| l.trim() == format!("{t}={ENTRY}")))
            .fold(String::new(), |out, l| out + l + "\n")
    }

    pub fn set(on: bool) -> io::Result<()> {
        if !on {
            let list = dir("XDG_CONFIG_HOME", ".config").join("mimeapps.list");
            return match std::fs::read_to_string(&list) {
                Ok(text) => std::fs::write(&list, without_us(&text)),
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(e),
            };
        }
        let apps = dir("XDG_DATA_HOME", ".local/share").join("applications");
        std::fs::create_dir_all(&apps)?;
        let app = super::super::app_path().to_string_lossy().replace('"', "\\\"");
        let entry =
            include_str!("../../packaging/saganak.desktop").replace("Exec=saganak ", &format!("Exec=\"{app}\" "));
        std::fs::write(apps.join(ENTRY), entry)?;
        Command::new("xdg-mime")
            .args(["default", ENTRY])
            .args(TYPES)
            .status()
            .map(|_| ())
    }
}

#[cfg(not(target_os = "macos"))]
pub use linux::{enabled, set};

#[cfg(target_os = "macos")]
pub fn enabled() -> bool {
    false
}

#[cfg(target_os = "macos")]
pub fn set(_on: bool) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

pub fn taken() -> bool {
    false
}

pub fn open_system_settings() {}

#[cfg(all(test, not(target_os = "macos")))]
mod tests {
    #[test]
    fn turning_it_off_keeps_other_defaults() {
        let text = "[Default Applications]\ntext/html=firefox.desktop\nx-scheme-handler/magnet=saganak.desktop\n";
        assert_eq!(
            super::linux::without_us(text),
            "[Default Applications]\ntext/html=firefox.desktop\n"
        );
    }
}
