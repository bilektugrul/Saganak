use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use tokio::sync::{OwnedSemaphorePermit, Semaphore};

/// What one connection of a pool is doing, as the screen shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PoolSlot {
    pub busy: bool,
    /// The track and segment it fetches while busy.
    pub track: usize,
    pub segment: usize,
    /// Bytes of that segment received so far, and its size once the server tells.
    pub received: u64,
    pub expected: Option<u64>,
    pub last_data: Option<Instant>,
    /// Bytes and segments this connection has downloaded over the whole download.
    pub bytes: u64,
    pub parts: u32,
    /// Bytes per second when it was last measured; kept while it is idle.
    pub rate: u64,
}

/// The connections a download may have open at once, numbered so the screen can keep each one in its place; tracks
/// of a stream share one pool.
pub struct ConnectionPool {
    permits: Arc<Semaphore>,
    slots: Mutex<Vec<PoolSlot>>,
}

impl ConnectionPool {
    pub fn new(connections: usize) -> Arc<Self> {
        let n = connections.max(1);
        Arc::new(Self {
            permits: Arc::new(Semaphore::new(n)),
            slots: Mutex::new(vec![PoolSlot::default(); n]),
        })
    }

    /// Waits for a free connection and gives it the segment.
    pub async fn take(self: &Arc<Self>, track: usize, segment: usize) -> Option<Slot> {
        let permit = Arc::clone(&self.permits).acquire_owned().await.ok()?;
        let mut slots = self.lock();
        let id = slots.iter().position(|s| !s.busy)?;
        let s = &mut slots[id];
        s.busy = true;
        s.track = track;
        s.segment = segment;
        s.received = 0;
        s.expected = None;
        s.last_data = None;
        drop(slots);
        Some(Slot {
            pool: Arc::clone(self),
            id,
            _permit: permit,
        })
    }

    pub fn snapshot(&self) -> Vec<PoolSlot> {
        self.lock().clone()
    }

    /// The best speed among the connections, each as it was last measured.
    pub fn fastest(&self) -> u64 {
        self.lock().iter().map(|s| s.rate).max().unwrap_or(0)
    }

    fn lock(&self) -> MutexGuard<'_, Vec<PoolSlot>> {
        self.slots.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A connection taken from a pool; it is free again when dropped.
pub struct Slot {
    pool: Arc<ConnectionPool>,
    id: usize,
    _permit: OwnedSemaphorePermit,
}

impl Slot {
    pub fn update(&self, change: impl FnOnce(&mut PoolSlot)) {
        if let Some(s) = self.pool.lock().get_mut(self.id) {
            change(s);
        }
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.update(|s| {
            s.busy = false;
            s.received = 0;
            s.expected = None;
            s.last_data = None;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn connections_keep_their_numbers() {
        let pool = ConnectionPool::new(2);
        let a = pool.take(0, 5).await.unwrap();
        let b = pool.take(1, 9).await.unwrap();
        assert_eq!((a.id, b.id), (0, 1));
        drop(a);
        let c = pool.take(1, 10).await.unwrap();
        assert_eq!(c.id, 0);
        let slots = pool.snapshot();
        assert!(slots.iter().all(|s| s.busy));
        assert_eq!((slots[0].track, slots[0].segment), (1, 10));
        drop(b);
        assert!(!pool.snapshot()[1].busy);
    }

    #[tokio::test]
    async fn an_idle_connection_keeps_its_speed() {
        let pool = ConnectionPool::new(2);
        assert_eq!(pool.fastest(), 0);
        let a = pool.take(0, 0).await.unwrap();
        a.update(|s| s.rate = 900);
        drop(a);
        let b = pool.take(0, 1).await.unwrap();
        assert_eq!(pool.fastest(), 900);
        b.update(|s| s.rate = 100);
        assert_eq!(pool.fastest(), 100);
    }
}
