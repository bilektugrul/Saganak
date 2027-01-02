//! Reads what other download managers keep: their downloads, torrents and settings. Nothing of theirs is changed.

#![forbid(unsafe_code)]

mod bundle;
mod files;
mod input;
mod mdm;
mod places;
mod qbittorrent;

use std::io;
use std::path::Path;

pub use bundle::{
    Bundle, HttpItem, HttpState, Partial, QueueItem, Secret, SecretItem, SettingItem, TorrentItem, TorrentSource,
};
pub use files::{read_bytes, torrents};
pub use places::{Found, Place, Roots, find, recognise};

#[derive(Debug, thiserror::Error)]
pub enum ReadError {
    #[error("{0}")]
    Io(#[from] io::Error),
    #[error("{0} is damaged")]
    Damaged(String),
    /// Written by a newer version of the app than is known here.
    #[error("format {0} isn't known")]
    TooNew(u64),
    #[error("{0} is too large")]
    TooLarge(String),
    #[error("stopped")]
    Stopped,
}

/// Reads everything a found app holds. `scratch` is a folder of Sağanak's own for databases, which are read from a
/// copy; `stop` ends it early.
pub fn read(found: &Found, scratch: &Path, stop: &dyn Fn() -> bool) -> Result<Bundle, ReadError> {
    match &found.place {
        Place::QBittorrent { ini, state, data, base } => {
            let home = qbittorrent::Profile {
                ini,
                state,
                data,
                base: base.as_deref(),
            };
            qbittorrent::read(&home, scratch, stop)
        }
        Place::Folder(path) => mdm::read(path, stop),
        Place::File(path) => files::read(path, stop),
    }
}

fn file_label(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}
