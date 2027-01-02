//! The torrents the app registered, and what every engine shares to reach their files.

use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, PoisonError, RwLock};

use saganak_domain::torrent::FileReceipt;

use super::{HandleBudget, Notes, StorageNote, TorrentPlacement};
use crate::status::HashKey;

pub struct StorageRegistry {
    map: RwLock<HashMap<HashKey, Arc<TorrentPlacement>>>,
    /// Which files nobody wants have their data in their own place, as far as that was looked up.
    pub(super) here: Mutex<HashMap<(HashKey, u32), bool>>,
    pub handles: HandleBudget,
    /// Finished files leave the system's memory cache.
    pub release_cache: AtomicBool,
    pub notes: Notes,
}

impl StorageRegistry {
    pub fn new(handles: HandleBudget) -> Arc<Self> {
        Arc::new(Self {
            map: RwLock::new(HashMap::new()),
            here: Mutex::default(),
            handles,
            release_cache: AtomicBool::new(false),
            notes: Notes::default(),
        })
    }

    /// A second registration of the same torrent replaces the first.
    pub fn register(&self, key: HashKey, placement: TorrentPlacement) {
        self.map
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key, Arc::new(placement));
    }

    pub fn unregister(&self, key: &HashKey) {
        let left = self.map.write().unwrap_or_else(PoisonError::into_inner).remove(key);
        if let Some(p) = left {
            p.parts.close();
        }
        self.forget_places(key);
        self.handles.close(key);
    }

    /// They open again when they are needed.
    pub(crate) fn close_files(&self, key: &HashKey) {
        self.handles.close(key);
        if let Some(p) = self.get(key) {
            p.parts.close();
        }
    }

    fn forget_places(&self, key: &HashKey) {
        self.here
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|(torrent, _), _| torrent != key);
    }

    pub(crate) fn clear(&self) {
        for (_, p) in self.map.write().unwrap_or_else(PoisonError::into_inner).drain() {
            p.parts.close();
        }
        self.here.lock().unwrap_or_else(PoisonError::into_inner).clear();
    }

    /// Moves what the parts folder kept of a file to its place.
    pub(crate) fn take_over_parts(&self, key: HashKey, p: &TorrentPlacement, file: u32) -> std::io::Result<()> {
        let Some(name) = super::access::name_in_use(p, file) else {
            return Ok(());
        };
        let backend = p.backend.as_ref();
        if p.parts.adopt(file, backend, &name)? {
            let receipt = FileReceipt {
                index: file,
                created_ms: backend.created(&name).unwrap_or(0),
            };
            self.notes.push(key, StorageNote::Created(receipt));
        }
        Ok(())
    }

    pub(crate) fn get(&self, key: &HashKey) -> Option<Arc<TorrentPlacement>> {
        self.map
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(key)
            .cloned()
    }
}
