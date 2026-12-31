//! How other programs reach the app: the browser extension through the native messaging host, later copies of the
//! app through a named pipe or Unix socket, and the extension on another computer through the local network.

pub mod browsers;
pub mod device_server;
pub mod frames;
pub mod lan;
pub mod message;
pub mod pipe;
pub mod place;
pub mod seen;

pub use message::{
    AddMessage, AddRequest, Capabilities, DownloadInfo, Item, ItemStream, Message, PageMessage, Reply, VideoOffer,
    VideoQuality, web_link,
};

use std::path::PathBuf;

/// The extension's name for the native messaging host.
pub const HOST_NAME: &str = "dev.saganak";
/// The Firefox extension allowed to start the host.
pub const EXTENSION_ID: &str = "saganak@dev.saganak";
/// The Chrome, Edge and Brave extension, fixed by the public key in its manifest.
pub const CHROMIUM_EXTENSION_ID: &str = "lpefabigiejpgoddmmbkjodonbkplnnb";

/// The data folder; `SAGANAK_DATA` overrides it, so a test copy keeps its own. On Windows it moves once, when an
/// installed app takes its data into its own folder.
pub fn data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("SAGANAK_DATA") {
        return PathBuf::from(dir);
    }
    #[cfg(windows)]
    return place::in_use(platform_data_dir());
    #[cfg(not(windows))]
    platform_data_dir()
}

fn home() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map_or_else(PathBuf::new, PathBuf::from)
}

#[cfg(windows)]
fn platform_data_dir() -> PathBuf {
    std::env::var_os("APPDATA")
        .map_or_else(home, PathBuf::from)
        .join("Saganak")
}

#[cfg(target_os = "macos")]
fn platform_data_dir() -> PathBuf {
    home().join("Library/Application Support/Saganak")
}

#[cfg(all(unix, not(target_os = "macos")))]
fn platform_data_dir() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map_or_else(|| home().join(".local/share"), PathBuf::from)
        .join("saganak")
}

/// Whether the data folder is the usual one; a copy with its own folder leaves the Firefox registration alone.
pub fn default_data_dir() -> bool {
    std::env::var_os("SAGANAK_DATA").is_none()
}

/// Where a helper beside the app keeps the app it serves: `data=` and `app=` lines. Firefox starts the helper without
/// the app's environment, so a copy with its own data folder tells the helper here.
pub const HOST_TARGET_FILE: &str = "saganak-nmhost.target";

/// The data folder and the app named by the target file beside `host`.
pub fn host_target(host: &std::path::Path) -> (Option<PathBuf>, Option<PathBuf>) {
    let Ok(text) = std::fs::read_to_string(host.with_file_name(HOST_TARGET_FILE)) else {
        return (None, None);
    };
    let value = |key: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(key))
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    (value("data="), value("app="))
}
