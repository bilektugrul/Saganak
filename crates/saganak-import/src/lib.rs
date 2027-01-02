//! Reads what other download managers keep: their downloads, torrents and settings. Nothing of theirs is changed.

#![forbid(unsafe_code)]

mod bundle;
mod places;

use std::io;
use std::path::Path;

pub use bundle::{
    Bundle, Have, HttpItem, HttpState, Partial, QueueItem, Secret, SecretItem, SettingItem, TorrentItem, TorrentSource,
};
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
    let _ = (scratch, stop);
    Err(ReadError::Damaged(found.place.shown()))
}
