//! The desktop's side of the service's ports: where files and the cache go, and ffmpeg.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use saganak_service::Platform;

pub const APP_FOLDER: &str = "Sağanak";

/// The data folder; `SAGANAK_DATA` overrides it for trials.
pub fn data_dir() -> PathBuf {
    saganak_ipc::data_dir()
}

fn home() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map_or_else(PathBuf::new, PathBuf::from)
}

/// Where downloads go when no folder is chosen.
pub fn default_download_dir(hidden: bool) -> PathBuf {
    home().join("Downloads").join(if hidden {
        format!(".{APP_FOLDER}")
    } else {
        APP_FOLDER.to_owned()
    })
}

pub struct DesktopPlatform {
    data: PathBuf,
    ffmpeg: OnceLock<Option<PathBuf>>,
}

impl DesktopPlatform {
    pub const NAME: &'static str = if cfg!(windows) {
        "Windows"
    } else if cfg!(target_os = "macos") {
        "macOS"
    } else {
        "Linux"
    };

    pub fn new(data: PathBuf) -> Self {
        Self {
            data,
            ffmpeg: OnceLock::new(),
        }
    }
}

impl Platform for DesktopPlatform {
    fn ffmpeg(&self) -> Option<PathBuf> {
        self.ffmpeg
            .get_or_init(|| saganak_media::find(std::env::var_os("SAGANAK_FFMPEG").as_deref().map(Path::new)))
            .clone()
    }

    fn cache_dir(&self) -> PathBuf {
        self.data.join("cache")
    }

    #[allow(clippy::unnecessary_literal_bound)]
    fn name(&self) -> &str {
        Self::NAME
    }

    fn devices_file(&self) -> Option<PathBuf> {
        Some(self.data.join("devices.json"))
    }

    fn device_name(&self) -> String {
        device_name()
    }

    fn router(&self) -> saganak_service::Router {
        crate::os::network::router()
    }

    fn proxy_lookup(&self, pac: Option<&str>) -> Option<saganak_net::ProxyLookup> {
        crate::os::proxy::lookup(pac)
    }

    fn running(&self, programs: &[&str]) -> bool {
        crate::running::any(programs)
    }
}

/// What the person called this computer in the system.
pub fn device_name() -> String {
    #[cfg(windows)]
    let name = std::env::var("COMPUTERNAME").ok();
    #[cfg(target_os = "macos")]
    let name = Command::new("scutil")
        .args(["--get", "ComputerName"])
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned());
    #[cfg(all(unix, not(target_os = "macos")))]
    let name = std::fs::read_to_string("/etc/hostname").ok();
    name.map(|n| n.trim().to_owned())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "Sağanak".to_owned())
}

/// Opens a file with the program the system uses for it.
#[cfg(windows)]
pub fn open_file(path: &Path) {
    let _ = Command::new("explorer.exe").arg(path).spawn();
}

#[cfg(target_os = "macos")]
const OPENER: &str = "open";
#[cfg(all(unix, not(target_os = "macos")))]
const OPENER: &str = "xdg-open";

/// Opens a file with the program the system uses for it.
#[cfg(unix)]
pub fn open_file(path: &Path) {
    let _ = Command::new(OPENER).arg(path).spawn();
}

/// Opens the file's folder with the file selected, or just the folder while the file isn't there yet.
#[cfg(target_os = "macos")]
pub fn show_in_folder(path: &Path) {
    if path.exists() {
        let _ = Command::new("open").arg("-R").arg(path).spawn();
    } else if let Some(folder) = path.parent().filter(|f| f.is_dir()) {
        let _ = Command::new("open").arg(folder).spawn();
    }
}

/// Opens the file's folder with the file selected where the file manager can do that, or just the folder.
#[cfg(all(unix, not(target_os = "macos")))]
pub fn show_in_folder(path: &Path) {
    let path = path.to_owned();
    std::thread::spawn(move || {
        if path.exists() && select_in_folder(&path) {
            return;
        }
        let folder = if path.is_dir() { Some(&*path) } else { path.parent() };
        if let Some(folder) = folder.filter(|f| f.is_dir()) {
            let _ = Command::new("xdg-open").arg(folder).spawn();
        }
    });
}

/// Asks the desktop's file manager to select the file and waits for its answer.
#[cfg(all(unix, not(target_os = "macos")))]
fn select_in_folder(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    Command::new("dbus-send")
        .args([
            "--session",
            "--print-reply",
            "--reply-timeout=2000",
            "--dest=org.freedesktop.FileManager1",
            "--type=method_call",
            "/org/freedesktop/FileManager1",
            "org.freedesktop.FileManager1.ShowItems",
        ])
        .arg(format!("array:string:{}", file_uri(path.as_os_str().as_bytes())))
        .arg("string:")
        .output()
        .is_ok_and(|out| out.status.success())
}

/// The address of a file; `dbus-send` splits lists at commas, so they are encoded too.
#[cfg(any(test, all(unix, not(target_os = "macos"))))]
fn file_uri(path: &[u8]) -> String {
    use std::fmt::Write;
    path.iter().fold("file://".to_owned(), |mut uri, &byte| {
        if byte.is_ascii_alphanumeric() || b"/-._~".contains(&byte) {
            uri.push(char::from(byte));
        } else {
            let _ = write!(uri, "%{byte:02X}");
        }
        uri
    })
}

/// Opens a file that just finished; a program is only shown, as nobody is there to see it start.
pub fn open_finished(path: &Path) {
    use saganak_domain::files::{FileCategory, category_of};
    let name = path.file_name().map_or_default(std::ffi::OsStr::to_string_lossy);
    match category_of(&name, None) {
        FileCategory::App | FileCategory::Other => show_in_folder(path),
        _ => open_file(path),
    }
}

/// Opens a web address in the default browser.
#[cfg(unix)]
pub fn open_url(url: &str) {
    if url.starts_with("http://") || url.starts_with("https://") {
        let _ = Command::new(OPENER).arg(url).spawn();
    }
}

/// Opens the file's folder with the file selected, or just the folder while the file isn't there yet.
#[cfg(windows)]
pub fn show_in_folder(path: &Path) {
    use std::os::windows::process::CommandExt;
    if !path.exists() {
        if let Some(folder) = path.parent().filter(|f| f.is_dir()) {
            let _ = Command::new("explorer.exe").arg(folder).spawn();
        }
        return;
    }
    // Explorer reads `/select,"path"` itself and doesn't understand the whole argument quoted, which is what `arg`
    // does for paths with spaces.
    let mut arg = std::ffi::OsString::from("/select,\"");
    arg.push(path);
    arg.push("\"");
    let _ = Command::new("explorer.exe").raw_arg(arg).spawn();
}

/// Opens a web address in the default browser.
#[cfg(windows)]
pub fn open_url(url: &str) {
    if url.starts_with("http://") || url.starts_with("https://") {
        let _ = Command::new("rundll32.exe")
            .args(["url.dll,FileProtocolHandler", url])
            .spawn();
    }
}

#[cfg(test)]
mod tests {
    use super::file_uri;

    #[test]
    fn file_addresses_escape_what_dbus_send_would_split() {
        assert_eq!(file_uri(b"/home/a-b_c.d~e/x1"), "file:///home/a-b_c.d~e/x1");
        assert_eq!(
            file_uri("/a b/\u{15f},#%.zip".as_bytes()),
            "file:///a%20b/%C5%9F%2C%23%25.zip"
        );
    }
}
