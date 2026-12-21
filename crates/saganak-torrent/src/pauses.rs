//! Pauses asked for from places that can't wait, such as `Drop`; the engine applies them before its next command.

use std::collections::HashSet;
use std::sync::{Mutex, PoisonError};

use tokio::sync::Notify;

use crate::status::HashKey;

#[derive(Default)]
pub struct PendingPauses {
    keys: Mutex<HashSet<HashKey>>,
    pub(crate) wake: Notify,
}

impl PendingPauses {
    pub fn push(&self, key: HashKey) {
        self.keys.lock().unwrap_or_else(PoisonError::into_inner).insert(key);
        self.wake.notify_one();
    }

    pub fn take(&self) -> Vec<HashKey> {
        self.keys
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .drain()
            .collect()
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.keys.lock().unwrap_or_else(PoisonError::into_inner).is_empty()
    }
}
