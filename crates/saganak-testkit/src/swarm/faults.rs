//! A tracker that misbehaves, and a byte budget that tests wrap around real storage.

use std::io;
use std::sync::atomic::{AtomicU64, Ordering};

use super::tracker::{Mode, Tracker};

/// A tracker that answers every request with a 302 to `location`.
pub async fn redirecting_tracker(location: &str) -> Tracker {
    Tracker::serve(Mode::Redirect(location.to_owned())).await
}

/// A byte budget for writes; past it writes fail like a full disk.
#[derive(Debug)]
pub struct Quota {
    pub limit: AtomicU64,
    pub used: AtomicU64,
}

impl Quota {
    pub fn new(limit: u64) -> Self {
        Self {
            limit: AtomicU64::new(limit),
            used: AtomicU64::new(0),
        }
    }

    /// Takes `len` bytes from the budget, or fails with a disk-full error and takes nothing.
    pub fn charge(&self, len: u64) -> io::Result<()> {
        let limit = self.limit.load(Ordering::SeqCst);
        let mut used = self.used.load(Ordering::SeqCst);
        loop {
            if used.saturating_add(len) > limit {
                return Err(disk_full());
            }
            match self
                .used
                .compare_exchange(used, used + len, Ordering::SeqCst, Ordering::SeqCst)
            {
                Ok(_) => return Ok(()),
                Err(now) => used = now,
            }
        }
    }

    /// Lifts the limit, like freeing space.
    pub fn lift(&self) {
        self.limit.store(u64::MAX, Ordering::SeqCst);
    }
}

/// The error a full disk gives: the raw `ERROR_DISK_FULL` code on Windows, `StorageFull` elsewhere.
pub fn disk_full() -> io::Error {
    if cfg!(windows) {
        io::Error::from_raw_os_error(112)
    } else {
        io::Error::from(io::ErrorKind::StorageFull)
    }
}
