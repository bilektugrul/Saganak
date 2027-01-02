//! The storage librqbit is given: it serves only torrents the app registered, at the paths the app chose.

use std::any::TypeId;
use std::io::{self, IoSlice};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, PoisonError};

use librqbit::storage::filesystem::FilesystemStorageFactory;
use librqbit::storage::{BoxStorageFactory, StorageFactory, StorageFactoryExt as _, TorrentStorage};
use librqbit::{ManagedTorrentShared, TorrentMetadata};
use librqbit_core::lengths::ValidPieceIndex;

use super::pending::{Geometry, Pending};
use super::space::{GIVE_UP_AFTER, RETRY_EVERY, with_space};
use super::{StorageRegistry, TorrentPlacement};
use crate::status::HashKey;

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
        self.registry
            .read_at(&self.key, &p, Self::index(file_id), offset, buf)?;
        Ok(())
    }

    fn pwrite_all(&self, file_id: usize, offset: u64, buf: &[u8]) -> anyhow::Result<()> {
        if buf.is_empty() {
            return Ok(());
        }
        let note = |n| self.registry.notes.push(self.key, n);
        with_space(&self.alive, note, RETRY_EVERY, GIVE_UP_AFTER, || {
            let p = self.current()?;
            self.registry.write_at(&self.key, &p, Self::index(file_id), offset, buf)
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
        self.registry.fit(&self.key, &p, Self::index(file_id), length)?;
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
        placement.parts.close();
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
