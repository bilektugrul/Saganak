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
    pub const NAME: &'static str = "Windows";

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

    fn proxy_lookup(&self, pac: Option<&str>) -> Option<saganak_net::ProxyLookup> {
        crate::win::proxy::lookup(pac)
    }
}

/// Opens a file with the program the system uses for it.
pub fn open_file(path: &Path) {
    let _ = Command::new("explorer.exe").arg(path).spawn();
}

/// Opens the file's folder with the file selected, or just the folder while the file isn't there yet.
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
pub fn open_url(url: &str) {
    if url.starts_with("http://") || url.starts_with("https://") {
        let _ = Command::new("rundll32.exe")
            .args(["url.dll,FileProtocolHandler", url])
            .spawn();
    }
}
