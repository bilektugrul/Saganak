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
use librqbit_core::lengths::ValidPieceIndex;
use saganak_domain::torrent::{FileDone, FileReceipt};

use super::pending::{Geometry, Pending};
use super::space::{GIVE_UP_AFTER, RETRY_EVERY, with_space};
use super::{HandleBudget, Notes, OpenMode, StorageNote, TorrentPlacement};
use crate::status::HashKey;

type Unchecked = (Arc<Geometry>, Arc<Pending>);

pub struct StorageRegistry {
    map: RwLock<HashMap<HashKey, Arc<TorrentPlacement>>>,
    pending: RwLock<HashMap<HashKey, Unchecked>>,
    pub handles: HandleBudget,
    /// Finished files leave the system's memory cache.
    pub release_cache: AtomicBool,
    pub notes: Notes,
}

impl StorageRegistry {
    pub fn new(handles: HandleBudget) -> Arc<Self> {
        Arc::new(Self {
            map: RwLock::new(HashMap::new()),
            pending: RwLock::new(HashMap::new()),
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
        self.map.write().unwrap_or_else(PoisonError::into_inner).remove(key);
        self.pending.write().unwrap_or_else(PoisonError::into_inner).remove(key);
        self.handles.close(key);
    }

    pub(crate) fn clear(&self) {
        self.map.write().unwrap_or_else(PoisonError::into_inner).clear();
        self.pending.write().unwrap_or_else(PoisonError::into_inner).clear();
    }

    /// The pieces that began to come but aren't checked yet, and the bytes they hold.
    pub(crate) fn arriving(&self, key: &HashKey) -> (Vec<u32>, u64) {
        self.unchecked(key)
            .map_or_default(|(geometry, pending)| pending.look(&geometry))
    }

    /// The bytes of each file that came but aren't checked yet.
    pub(crate) fn arriving_files(&self, key: &HashKey) -> Vec<u64> {
        self.unchecked(key)
            .map_or_default(|(geometry, pending)| pending.by_file(&geometry))
    }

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
        let finished = SaganakStorage::finished(p, file as usize);
        let name = if p.part_ext && !p.use_existing && !finished {
            super::part_name(rel)
        } else {
            super::current_name(rel, FileDone::NotDone, p.part_ext, backend)
        };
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

#[derive(Clone)]
pub struct SaganakStorageFactory(pub Arc<StorageRegistry>);

impl StorageFactory for SaganakStorageFactory {
    type Storage = SaganakStorage;

    fn create(&self, shared: &ManagedTorrentShared, metadata: &TorrentMetadata) -> anyhow::Result<SaganakStorage> {
        let key = shared.info_hash.0;
        let placement = self.0.get(&key).ok_or_else(|| anyhow::anyhow!("not registered"))?;
        let geometry = Arc::new(Geometry::new(
            metadata.file_infos.iter().map(|f| f.offset_in_torrent).collect(),
            u64::from(metadata.lengths().default_piece_length()),
            metadata.lengths().total_length(),
        ));
        let pending = Arc::new(Pending::default());
        self.0
            .pending
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key, (Arc::clone(&geometry), Arc::clone(&pending)));
        Ok(SaganakStorage {
            key,
            placement,
            geometry,
            pending,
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
    geometry: Arc<Geometry>,
    pending: Arc<Pending>,
    registry: Arc<StorageRegistry>,
    alive: Arc<AtomicBool>,
}

impl SaganakStorage {
    fn index(file_id: usize) -> u32 {
        u32::try_from(file_id).unwrap_or(u32::MAX)
    }

    /// Where the files are now: a resumed torrent may be registered anew while librqbit keeps this storage. Looked up
    /// before the check, so a storage that was taken never writes to a later placement.
    fn current(&self) -> io::Result<Arc<TorrentPlacement>> {
        let placement = self
            .registry
            .get(&self.key)
            .unwrap_or_else(|| Arc::clone(&self.placement));
        if self.alive.load(Ordering::Acquire) {
            Ok(placement)
        } else {
            Err(io::Error::other("storage was taken"))
        }
    }

    fn wanted(p: &TorrentPlacement, file_id: usize) -> bool {
        p.paths.get(file_id).is_some_and(Option::is_some)
            && p.wanted
                .read()
                .unwrap_or_else(PoisonError::into_inner)
                .contains(&Self::index(file_id))
    }

    fn finished(p: &TorrentPlacement, file_id: usize) -> bool {
        let files = p.files.lock().unwrap_or_else(PoisonError::into_inner);
        files.done.get(file_id) == Some(&FileDone::Done)
    }

    /// The selected file's handle: read-only once it is finished. A finished file is written again only when a check
    /// found it damaged.
    fn handle(&self, p: &TorrentPlacement, file_id: usize, write: bool) -> io::Result<Arc<std::fs::File>> {
        let Some(path) = p.paths.get(file_id).and_then(Option::as_ref) else {
            return Err(io::Error::other("no such file"));
        };
        let mut finished = Self::finished(p, file_id);
        if finished && write {
            self.registry.reopen_file(&self.key, p, Self::index(file_id))?;
            finished = false;
        }
        let mode = if finished { OpenMode::Read } else { OpenMode::Create };
        self.registry.handles.get((self.key, file_id, !finished), || {
            let backend = p.backend.as_ref();
            let path = if finished || !p.part_ext {
                path.clone()
            } else if p.use_existing {
                super::current_name(path, FileDone::NotDone, true, backend)
            } else {
                super::part_name(path)
            };
            let created = !backend.exists(&path);
            let file = backend.open(&path, mode)?;
            if created {
                if !p.preallocate {
                    saganak_engine::mark_sparse(&file);
                }
                let receipt = FileReceipt {
                    index: Self::index(file_id),
                    created_ms: backend.created(&path).unwrap_or(0),
                };
                self.registry.notes.push(self.key, StorageNote::Created(receipt));
            }
            Ok(file)
        })
    }
}

impl TorrentStorage for SaganakStorage {
    fn init(&mut self, _shared: &ManagedTorrentShared, _metadata: &TorrentMetadata) -> anyhow::Result<()> {
        Ok(())
    }

    fn pread_exact(&self, file_id: usize, offset: u64, buf: &mut [u8]) -> anyhow::Result<()> {
        // librqbit also reads and writes nothing at the end of the file before a piece.
        if buf.is_empty() {
            return Ok(());
        }
        let p = self.current()?;
        if Self::wanted(&p, file_id) {
            let file = self.handle(&p, file_id, false)?;
            p.backend.read(&file, buf, offset)?;
        } else {
            p.parts.read(Self::index(file_id), offset, buf);
        }
        Ok(())
    }

    fn pwrite_all(&self, file_id: usize, offset: u64, buf: &[u8]) -> anyhow::Result<()> {
        if buf.is_empty() {
            return Ok(());
        }
        let note = |n| self.registry.notes.push(self.key, n);
        with_space(&self.alive, note, RETRY_EVERY, GIVE_UP_AFTER, || {
            let p = self.current()?;
            if Self::wanted(&p, file_id) {
                let file = self.handle(&p, file_id, true)?;
                p.backend.write(&file, buf, offset)
            } else {
                p.parts.write(Self::index(file_id), offset, buf)
            }
        })?;
        Ok(())
    }

    fn pwrite_all_vectored(&self, file_id: usize, offset: u64, bufs: [IoSlice<'_>; 2]) -> anyhow::Result<usize> {
        self.pwrite_all(file_id, offset, &bufs[0])?;
        self.pwrite_all(file_id, offset + bufs[0].len() as u64, &bufs[1])?;
        let written = bufs[0].len() + bufs[1].len();
        if written > 0
            && let Some(at) = self.geometry.at(file_id, offset)
        {
            self.pending.wrote(&self.geometry, at);
        }
        Ok(written)
    }

    fn on_piece_completed(&self, piece: ValidPieceIndex) -> anyhow::Result<()> {
        self.pending.done(piece.get());
        Ok(())
    }

    // Deleting is the app's job, with its own records of which files it made.
    fn remove_file(&self, _file_id: usize, _filename: &Path) -> anyhow::Result<()> {
        Ok(())
    }

    fn remove_directory_if_empty(&self, _path: &Path) -> anyhow::Result<()> {
        Ok(())
    }

    fn ensure_file_length(&self, file_id: usize, length: u64) -> anyhow::Result<()> {
        let p = self.current()?;
        if !Self::wanted(&p, file_id) {
            return Ok(());
        }
        if Self::finished(&p, file_id) && self.handle(&p, file_id, false)?.metadata()?.len() >= length {
            return Ok(());
        }
        let file = self.handle(&p, file_id, true)?;
        if file.metadata()?.len() < length {
            if p.preallocate {
                use fs4::fs_std::FileExt as _;
                if file.allocate(length).is_err() {
                    file.set_len(length)?;
                }
            } else {
                file.set_len(length)?;
            }
        }
        Ok(())
    }

    fn take(&self) -> anyhow::Result<Box<dyn TorrentStorage>> {
        self.alive.store(false, Ordering::Release);
        self.registry.handles.close(&self.key);
        // librqbit asks for unfinished pieces from their start again.
        self.pending.clear();
        let placement = self
            .registry
            .get(&self.key)
            .unwrap_or_else(|| Arc::clone(&self.placement));
        Ok(Box::new(Self {
            key: self.key,
            placement,
            geometry: Arc::clone(&self.geometry),
            pending: Arc::clone(&self.pending),
            registry: Arc::clone(&self.registry),
            alive: Arc::new(AtomicBool::new(true)),
        }))
    }
}

#[cfg(test)]
mod tests {
    use saganak_domain::torrent::RelPath;

    use super::super::{Parts, PathBackend};
    use super::*;

    #[test]
    fn kept_pieces_never_go_into_somebody_elses_file() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let out = dir.path().join("out");
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("b.bin"), b"mine").unwrap();
        let placement = TorrentPlacement {
            backend: Arc::new(PathBackend::new(&out)),
            paths: ["a.bin", "b.bin"].map(|n| Some(RelPath::from_parts(&[n]))).into(),
            wanted: Arc::default(),
            files: Arc::default(),
            parts: Parts::new(dir.path().join("parts")),
            part_ext: true,
            use_existing: false,
            preallocate: false,
        };
        placement.parts.write(1, 0, b"abcd").unwrap();
        let registry = StorageRegistry::new(HandleBudget::new(8));
        registry.take_over_parts([7; 20], &placement, 1).unwrap();
        assert_eq!(std::fs::read(out.join("b.bin")).unwrap(), b"mine");
        assert_eq!(std::fs::read(out.join("b.bin.part")).unwrap(), b"abcd");
        assert!(!dir.path().join("parts/1").exists());
    }
}
