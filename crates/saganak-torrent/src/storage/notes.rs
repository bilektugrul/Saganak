//! What the storage tells the app, collected and handed over in batches rather than one event per file.

use std::sync::{Mutex, PoisonError};

use saganak_domain::torrent::FileReceipt;

use crate::status::HashKey;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StorageNote {
    /// The app made this file and may delete it later.
    Created(FileReceipt),
    Done(u32),
    /// A finished file has missing pieces after all and is written again.
    Reopened(u32),
    /// Finished, but another program holds the file so it keeps its working name for now.
    NamePending(u32),
    /// Finished, but another file already has its name.
    NameTaken(u32),
    NoSpace,
    /// The download folder is gone, as when a disk is unplugged.
    Gone,
    Error {
        file: u32,
        error: String,
    },
}

#[derive(Default)]
pub struct Notes(Mutex<Vec<(HashKey, StorageNote)>>);

impl Notes {
    pub fn push(&self, key: HashKey, note: StorageNote) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).push((key, note));
    }

    pub fn take(&self) -> Vec<(HashKey, StorageNote)> {
        std::mem::take(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}
