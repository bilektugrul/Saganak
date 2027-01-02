//! A full disk or a missing folder pauses writing instead of failing the torrent.

use std::io;
use std::time::Duration;

use super::StorageNote;

pub const RETRY_EVERY: Duration = Duration::from_secs(1);
pub const GIVE_UP_AFTER: Duration = Duration::from_secs(600);

pub(crate) fn space_problem(error: &io::Error) -> Option<StorageNote> {
    match (error.kind(), error.raw_os_error()) {
        (io::ErrorKind::StorageFull, _) => Some(StorageNote::NoSpace),
        (_, Some(code)) if cfg!(windows) && (code == 112 || code == 39) => Some(StorageNote::NoSpace),
        (io::ErrorKind::NotFound, _) => Some(StorageNote::Gone),
        _ => None,
    }
}
