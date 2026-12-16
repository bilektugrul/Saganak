//! How other programs reach the app: the browser extension through the native messaging host, later copies of the
//! app through a named pipe, and the extension on another computer through the local network.

pub mod frames;
pub mod lan;
pub mod message;
#[cfg(windows)]
pub mod pipe;

pub use message::{AddMessage, AddRequest, Item, Message, Reply};

use std::path::PathBuf;

/// The extension's name for the native messaging host.
pub const HOST_NAME: &str = "dev.saganak";
/// The Firefox extension allowed to start the host.
pub const EXTENSION_ID: &str = "saganak@dev.saganak";

/// The data folder; `SAGANAK_DATA` overrides it, so a test copy keeps its own.
pub fn data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("SAGANAK_DATA") {
        return PathBuf::from(dir);
    }
    let home = || {
        std::env::var_os("USERPROFILE")
            .or_else(|| std::env::var_os("HOME"))
            .map_or_else(PathBuf::new, PathBuf::from)
    };
    std::env::var_os("APPDATA")
        .map_or_else(home, PathBuf::from)
        .join("Saganak")
}

/// Whether the data folder is the usual one; a copy with its own folder leaves the Firefox registration alone.
pub fn default_data_dir() -> bool {
    std::env::var_os("SAGANAK_DATA").is_none()
}
