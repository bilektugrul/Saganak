//! Where torrent data goes: files laid out by the app, opened through a backend (a folder, or on Android a
//! document tree), with one shared budget of open handles.

mod backend;
mod factory;
mod finish;
mod handles;
mod motw;
mod notes;
mod parts;
mod space;

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, RwLock};

pub use backend::{FileBackend, OpenMode, PathBackend};
pub use factory::{SaganakStorage, SaganakStorageFactory, StorageRegistry};
pub use finish::{FinishError, current_name, part_name};
pub use handles::HandleBudget;
mod cache;
pub use motw::mark_from_internet;
pub use notes::{Notes, StorageNote};
pub use parts::Parts;
use saganak_domain::torrent::{RelPath, TorrentFiles};
pub use space::with_space;

/// Where one torrent's files are, as the app registered it.
pub struct TorrentPlacement {
    pub backend: Arc<dyn FileBackend>,
    /// One per file of the torrent; `None` for padding files.
    pub paths: Vec<Option<RelPath>>,
    /// Indexes of the files the user wants; data of the others goes to `parts`.
    pub wanted: Arc<RwLock<BTreeSet<u32>>>,
    pub files: Arc<Mutex<TorrentFiles>>,
    pub parts: Parts,
    pub part_ext: bool,
    /// The user let files from before the download be used; they are written in place.
    pub use_existing: bool,
    pub preallocate: bool,
}
