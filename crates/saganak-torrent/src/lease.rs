//! The engine runs while anyone holds a lease.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use tokio::sync::Notify;

use crate::status::HashKey;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeaseKind {
    Torrent(HashKey),
    Lookup(u64),
    Create(u64),
}

#[derive(Default)]
pub(crate) struct Leases {
    count: AtomicUsize,
    pub(crate) changed: Notify,
}

impl Leases {
    pub(crate) fn held(&self) -> usize {
        self.count.load(Ordering::Acquire)
    }
}

/// Dropping it gives the lease back.
pub struct Lease {
    kind: LeaseKind,
    leases: Arc<Leases>,
}

impl Lease {
    pub(crate) fn new(kind: LeaseKind, leases: Arc<Leases>) -> Self {
        leases.count.fetch_add(1, Ordering::AcqRel);
        leases.changed.notify_one();
        Self { kind, leases }
    }

    pub const fn kind(&self) -> LeaseKind {
        self.kind
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        self.leases.count.fetch_sub(1, Ordering::AcqRel);
        self.leases.changed.notify_one();
    }
}
