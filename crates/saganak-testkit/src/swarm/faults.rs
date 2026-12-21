//! Trackers that misbehave, and counters for storage and lookups that tests wrap around real ones.

use std::io;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

use super::tracker::{Mode, Tracker};

/// A tracker that answers every request with a 302 to `location`.
pub async fn redirecting_tracker(location: &str) -> Tracker {
    Tracker::serve(Mode::Redirect(location.to_owned())).await
}

/// A tracker that lists `peer` (IPv4) as `::ffff:a.b.c.d` in `peers6`.
pub async fn mapped_address_tracker(peer: SocketAddr) -> Tracker {
    Tracker::serve(Mode::Mapped(peer)).await
}

/// A wait to put before every write of a storage wrapper.
#[derive(Clone, Copy, Debug)]
pub struct SlowFile {
    pub delay: Duration,
}

impl SlowFile {
    pub fn wait(&self) {
        std::thread::sleep(self.delay);
    }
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

/// A name resolver that counts its lookups.
#[derive(Debug, Default)]
pub struct CountingResolver {
    pub lookups: AtomicUsize,
}

impl CountingResolver {
    pub async fn resolve(&self, host: &str, port: u16) -> io::Result<Vec<SocketAddr>> {
        self.lookups.fetch_add(1, Ordering::SeqCst);
        Ok(tokio::net::lookup_host((host, port)).await?.collect())
    }

    pub fn count(&self) -> usize {
        self.lookups.load(Ordering::SeqCst)
    }
}
