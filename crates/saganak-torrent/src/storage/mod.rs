//! Where torrent data goes: files laid out by the app, opened through a backend (a folder, or on Android a
//! document tree), with one shared budget of open handles.

mod backend;
mod factory;
mod handles;

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};

pub use backend::{FileBackend, OpenMode, PathBackend};
pub use factory::{SaganakStorage, SaganakStorageFactory, StorageRegistry};
pub use handles::HandleBudget;
use saganak_domain::torrent::{RelPath, TorrentFiles};

/// Where one torrent's files are, as the app registered it.
pub struct TorrentPlacement {
    pub backend: Arc<dyn FileBackend>,
    /// One per file of the torrent; `None` for padding files.
    pub paths: Vec<Option<RelPath>>,
    /// Indexes of the files the user wants; data of the others goes to `parts_dir`.
    pub wanted: Arc<RwLock<BTreeSet<u32>>>,
    pub files: Arc<Mutex<TorrentFiles>>,
    pub parts_dir: PathBuf,
    pub part_ext: bool,
    pub preallocate: bool,
}
