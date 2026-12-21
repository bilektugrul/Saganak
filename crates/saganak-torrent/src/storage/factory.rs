//! The storage librqbit is given: it serves only torrents the app registered, at the paths the app chose.

use std::any::TypeId;
use std::collections::HashMap;
use std::io::{self, IoSlice};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, PoisonError, RwLock};

use librqbit::storage::filesystem::FilesystemStorageFactory;
use librqbit::storage::{BoxStorageFactory, StorageFactory, StorageFactoryExt as _, TorrentStorage};
use librqbit::{ManagedTorrentShared, TorrentMetadata};
use saganak_domain::torrent::{FileDone, RelPath};

use super::{HandleBudget, OpenMode, TorrentPlacement};
use crate::status::HashKey;

pub struct StorageRegistry {
    map: RwLock<HashMap<HashKey, Arc<TorrentPlacement>>>,
    pub handles: HandleBudget,
}

impl StorageRegistry {
    pub fn new(handles: HandleBudget) -> Arc<Self> {
        Arc::new(Self {
            map: RwLock::new(HashMap::new()),
            handles,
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
        self.map.write().unwrap_or_else(PoisonError::into_inner).remove(key);
        self.handles.close(key);
    }

    fn get(&self, key: &HashKey) -> Option<Arc<TorrentPlacement>> {
        self.map
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(key)
            .cloned()
    }
}

#[derive(Clone)]
pub struct SaganakStorageFactory(pub Arc<StorageRegistry>);

impl StorageFactory for SaganakStorageFactory {
    type Storage = SaganakStorage;

    fn create(&self, shared: &ManagedTorrentShared, _metadata: &TorrentMetadata) -> anyhow::Result<SaganakStorage> {
        let key = shared.info_hash.0;
        let placement = self.0.get(&key).ok_or_else(|| anyhow::anyhow!("not registered"))?;
        Ok(SaganakStorage {
            key,
            placement,
            registry: Arc::clone(&self.0),
            alive: Arc::new(AtomicBool::new(true)),
        })
    }

    // librqbit's JSON store only keeps torrents whose factory reports FilesystemStorageFactory.
    fn is_type_id(&self, id: TypeId) -> bool {
        id == TypeId::of::<Self>() || id == TypeId::of::<FilesystemStorageFactory>()
    }

    fn clone_box(&self) -> BoxStorageFactory {
        self.clone().boxed()
    }
}

pub struct SaganakStorage {
    key: HashKey,
    placement: Arc<TorrentPlacement>,
    registry: Arc<StorageRegistry>,
    alive: Arc<AtomicBool>,
}

enum Target {
    Placed(RelPath, bool),
    Parts(std::path::PathBuf),
}

impl SaganakStorage {
    fn target(&self, file_id: usize) -> Target {
        let index = u32::try_from(file_id).unwrap_or(u32::MAX);
        let wanted = self
            .placement
            .wanted
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(&index);
        let path = self.placement.paths.get(file_id).and_then(Option::as_ref);
        match path {
            Some(path) if wanted => {
                let done = self
                    .placement
                    .files
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .done
                    .get(file_id)
                    .copied()
                    .unwrap_or_default();
                let finished = done == FileDone::Done;
                let path = if self.placement.part_ext && !finished {
                    RelPath::from_parts(&[format!("{}.part", path.as_str())])
                } else {
                    path.clone()
                };
                Target::Placed(path, finished)
            }
            _ => Target::Parts(self.placement.parts_dir.join(format!("{file_id}.part"))),
        }
    }

    fn handle(&self, file_id: usize, write: bool) -> io::Result<Arc<std::fs::File>> {
        if !self.alive.load(Ordering::Acquire) {
            return Err(io::Error::other("storage was taken"));
        }
        match self.target(file_id) {
            Target::Placed(path, finished) => {
                if finished && write {
                    return Err(io::Error::other("the file is finished"));
                }
                let mode = if finished { OpenMode::Read } else { OpenMode::Create };
                self.registry.handles.get((self.key, file_id, !finished), || {
                    let created = !self.placement.backend.exists(&path);
                    let file = self.placement.backend.open(&path, mode)?;
                    if created && !self.placement.preallocate {
                        saganak_engine::mark_sparse(&file);
                    }
                    Ok(file)
                })
            }
            Target::Parts(path) => self.registry.handles.get((self.key, file_id, true), || {
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                let created = !path.exists();
                let file = std::fs::OpenOptions::new()
                    .read(true)
                    .write(true)
                    .create(true)
                    .truncate(false)
                    .open(&path)?;
                if created {
                    saganak_engine::mark_sparse(&file);
                }
                Ok(file)
            }),
        }
    }
}

impl TorrentStorage for SaganakStorage {
    fn init(&mut self, _shared: &ManagedTorrentShared, _metadata: &TorrentMetadata) -> anyhow::Result<()> {
        Ok(())
    }

    fn pread_exact(&self, file_id: usize, offset: u64, buf: &mut [u8]) -> anyhow::Result<()> {
        let file = self.handle(file_id, false)?;
        saganak_engine::read_exact_at(&file, buf, offset)?;
        Ok(())
    }

    fn pwrite_all(&self, file_id: usize, offset: u64, buf: &[u8]) -> anyhow::Result<()> {
        let file = self.handle(file_id, true)?;
        saganak_engine::write_all_at(&file, buf, offset)?;
        Ok(())
    }

    fn pwrite_all_vectored(&self, file_id: usize, offset: u64, bufs: [IoSlice<'_>; 2]) -> anyhow::Result<usize> {
        let file = self.handle(file_id, true)?;
        saganak_engine::write_all_at(&file, &bufs[0], offset)?;
        saganak_engine::write_all_at(&file, &bufs[1], offset + bufs[0].len() as u64)?;
        Ok(bufs[0].len() + bufs[1].len())
    }

    // Deleting is the app's job, with its own records of which files it made.
    fn remove_file(&self, _file_id: usize, _filename: &Path) -> anyhow::Result<()> {
        Ok(())
    }

    fn remove_directory_if_empty(&self, _path: &Path) -> anyhow::Result<()> {
        Ok(())
    }

    fn ensure_file_length(&self, file_id: usize, length: u64) -> anyhow::Result<()> {
        let index = u32::try_from(file_id).unwrap_or(u32::MAX);
        if !self
            .placement
            .wanted
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(&index)
        {
            return Ok(());
        }
        let file = self.handle(file_id, true)?;
        if file.metadata()?.len() < length {
            file.set_len(length)?;
        }
        Ok(())
    }

    fn take(&self) -> anyhow::Result<Box<dyn TorrentStorage>> {
        self.alive.store(false, Ordering::Release);
        self.registry.handles.close(&self.key);
        let placement = self
            .registry
            .get(&self.key)
            .unwrap_or_else(|| Arc::clone(&self.placement));
        Ok(Box::new(Self {
            key: self.key,
            placement,
            registry: Arc::clone(&self.registry),
            alive: Arc::new(AtomicBool::new(true)),
        }))
    }
}
