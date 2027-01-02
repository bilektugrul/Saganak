//! A full disk or a missing folder pauses writing instead of failing the torrent.

use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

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

/// Runs `op` again every `every` while the disk is full or the folder is gone, telling the app once, until it
/// works, the storage is taken (the app paused the torrent) or `limit` has passed.
///
/// # Errors
/// Another error, or the last space error once waiting stops.
pub fn with_space<T>(
    alive: &AtomicBool,
    mut note: impl FnMut(StorageNote),
    every: Duration,
    limit: Duration,
    mut op: impl FnMut() -> io::Result<T>,
) -> io::Result<T> {
    let started = Instant::now();
    let mut told = false;
    loop {
        match op() {
            Ok(value) => return Ok(value),
            Err(error) => {
                let Some(problem) = space_problem(&error) else {
                    return Err(error);
                };
                if !told {
                    note(problem);
                    told = true;
                }
                if !alive.load(Ordering::Acquire) || started.elapsed() >= limit {
                    return Err(error);
                }
                std::thread::sleep(every);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_once_told_and_stops_when_taken() {
        let alive = AtomicBool::new(true);
        let mut notes = Vec::new();
        let mut tries = 0;
        let out = with_space(
            &alive,
            |n| notes.push(n),
            Duration::from_millis(1),
            Duration::from_secs(5),
            || {
                tries += 1;
                if tries < 4 {
                    Err(io::Error::from(io::ErrorKind::StorageFull))
                } else {
                    Ok(tries)
                }
            },
        );
        assert_eq!(out.unwrap(), 4);
        assert_eq!(notes, [StorageNote::NoSpace]);

        alive.store(false, Ordering::Release);
        let out: io::Result<()> = with_space(
            &alive,
            |_| {},
            Duration::from_millis(1),
            Duration::from_secs(5),
            || Err(io::Error::from(io::ErrorKind::NotFound)),
        );
        assert!(out.is_err());
        let other: io::Result<()> = with_space(
            &alive,
            |_| panic!("not a space error"),
            Duration::ZERO,
            Duration::ZERO,
            || Err(io::Error::other("x")),
        );
        assert!(other.is_err());
    }
}
