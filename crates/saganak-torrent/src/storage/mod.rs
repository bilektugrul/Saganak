//! Where torrent data goes: files laid out by the app, opened through a backend (a folder, or on Android a
//! document tree), with one shared budget of open handles.

mod access;
mod backend;
#[cfg(feature = "librqbit")]
mod factory;
mod finish;
mod handles;
mod motw;
mod notes;
mod parts;
#[cfg(feature = "librqbit")]
mod pending;
mod registry;
mod space;

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, PoisonError, RwLock};

pub use backend::{FileBackend, OpenMode, PathBackend};
#[cfg(feature = "librqbit")]
pub use factory::{SaganakStorage, SaganakStorageFactory};
pub use finish::{FinishError, current_name, part_name};
pub use handles::HandleBudget;
mod cache;
pub use motw::mark_from_internet;
pub use notes::{Notes, StorageNote};
pub use parts::Parts;
pub use registry::StorageRegistry;
use saganak_domain::torrent::{RelPath, TorrentFiles};
pub use space::with_space;
#[cfg(feature = "libtorrent")]
pub(crate) use {
    access::name_in_use,
    space::{GIVE_UP_AFTER, RETRY_EVERY, space_problem},
};

/// Where one torrent's files are, as the app registered it.
pub struct TorrentPlacement {
    pub backend: Arc<dyn FileBackend>,
    /// One per file of the torrent; `None` for padding files.
    pub paths: Vec<Option<RelPath>>,
    /// Indexes of the files the user wants; data of the others goes to `parts`.
    pub wanted: Arc<RwLock<BTreeSet<u32>>>,
    pub files: Arc<Mutex<TorrentFiles>>,
    /// The files the app made itself; without a working name any other one could be somebody else's.
    pub own: BTreeSet<u32>,
    pub parts: Parts,
    pub part_ext: bool,
    /// The user let files from before the download be used; they are written in place.
    pub use_existing: bool,
    pub preallocate: bool,
}

impl TorrentPlacement {
    /// Takes over how a torrent still in the engine names its files, and which of them are finished.
    pub(crate) fn follow(&mut self, old: &Self) {
        self.part_ext = old.part_ext;
        if Arc::ptr_eq(&self.files, &old.files) {
            return;
        }
        let done = old.files.lock().unwrap_or_else(PoisonError::into_inner).done.clone();
        self.files.lock().unwrap_or_else(PoisonError::into_inner).done = done;
    }
}

#[cfg(test)]
mod tests {
    use saganak_domain::torrent::FileDone;

    use super::*;

    fn placement(files: &Arc<Mutex<TorrentFiles>>, part_ext: bool) -> TorrentPlacement {
        TorrentPlacement {
            backend: Arc::new(PathBackend::new(".")),
            paths: vec![Some(RelPath::from_parts(&["a"]))],
            wanted: Arc::default(),
            files: Arc::clone(files),
            own: BTreeSet::new(),
            parts: Parts::new("parts"),
            part_ext,
            use_existing: false,
            preallocate: false,
        }
    }

    #[test]
    fn a_new_placement_follows_the_one_in_use() {
        let (old, new) = (Arc::default(), Arc::default());
        let before = placement(&old, true);
        before.files.lock().unwrap().done = vec![FileDone::Done];
        let mut after = placement(&new, false);
        after.follow(&before);
        assert!(after.part_ext);
        assert_eq!(new.lock().unwrap().done, [FileDone::Done]);
        let mut same = placement(&old, true);
        same.follow(&before);
        assert_eq!(old.lock().unwrap().done, [FileDone::Done]);
    }
}
