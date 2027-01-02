//! The torrents the app registered, and what every engine shares to reach their files.

use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, PoisonError, RwLock};

use saganak_domain::torrent::{FileDone, FileReceipt};

#[cfg(feature = "librqbit")]
use super::pending::{Geometry, Pending};
use super::{HandleBudget, Notes, StorageNote, TorrentPlacement};
use crate::status::HashKey;

#[cfg(feature = "librqbit")]
pub(super) type Unchecked = (Arc<Geometry>, Arc<Pending>);

pub struct StorageRegistry {
    map: RwLock<HashMap<HashKey, Arc<TorrentPlacement>>>,
    #[cfg(feature = "librqbit")]
    pub(super) pending: RwLock<HashMap<HashKey, Unchecked>>,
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
            #[cfg(feature = "librqbit")]
            pending: RwLock::new(HashMap::new()),
            here: Mutex::default(),
            handles,
            release_cache: AtomicBool::new(false),
            notes: Notes::default(),
        })
    }

    /// A second registration of the same torrent replaces the first.
    pub fn register(&self, key: HashKey, placement: TorrentPlacement) {
        self.forget_places(&key);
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
        #[cfg(feature = "librqbit")]
        self.pending.write().unwrap_or_else(PoisonError::into_inner).remove(key);
        self.forget_places(key);
        self.handles.close(key);
    }

    /// They open again when they are needed.
    #[cfg(feature = "libtorrent")]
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
        #[cfg(feature = "librqbit")]
        self.pending.write().unwrap_or_else(PoisonError::into_inner).clear();
        self.here.lock().unwrap_or_else(PoisonError::into_inner).clear();
    }

    /// The pieces that began to come but aren't checked yet, and the bytes they hold.
    #[cfg(feature = "librqbit")]
    pub(crate) fn arriving(&self, key: &HashKey) -> (Vec<u32>, u64) {
        self.unchecked(key)
            .map_or_default(|(geometry, pending)| pending.look(&geometry))
    }

    /// The bytes of each file that came but aren't checked yet.
    #[cfg(feature = "librqbit")]
    pub(crate) fn arriving_files(&self, key: &HashKey) -> Vec<u64> {
        self.unchecked(key)
            .map_or_default(|(geometry, pending)| pending.by_file(&geometry))
    }

    #[cfg(feature = "librqbit")]
    fn unchecked(&self, key: &HashKey) -> Option<Unchecked> {
        self.pending
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(key)
            .cloned()
    }

    /// Moves what the parts folder kept for a file the user now wants to its place.
    pub(crate) fn take_over_parts(&self, key: HashKey, p: &TorrentPlacement, file: u32) -> std::io::Result<()> {
        let Some(rel) = p.paths.get(file as usize).and_then(Option::as_ref) else {
            return Ok(());
        };
        let backend = p.backend.as_ref();
        let name = super::current_name(rel, FileDone::NotDone, p.part_ext, backend);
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
