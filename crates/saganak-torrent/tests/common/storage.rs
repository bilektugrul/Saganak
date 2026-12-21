//! A storage for lock tests: wraps librqbit's file storage and counts what librqbit asks of it.

use std::any::TypeId;
use std::collections::HashSet;
use std::io::IoSlice;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use librqbit::storage::filesystem::FilesystemStorageFactory;
use librqbit::storage::{BoxStorageFactory, StorageFactory, StorageFactoryExt, TorrentStorage};
use librqbit::{ManagedTorrentShared, TorrentMetadata};
use saganak_testkit::swarm::Quota;

#[derive(Default)]
pub struct Counters {
    pub read_bytes: AtomicU64,
    pub writes_by_file: Mutex<Vec<u64>>,
    pub ensured: Mutex<Vec<usize>>,
    pub completed: Mutex<Vec<u32>>,
    pub takes: AtomicUsize,
    pub created: AtomicUsize,
}

impl Counters {
    pub fn reads(&self) -> u64 {
        self.read_bytes.load(Ordering::SeqCst)
    }

    pub fn reset_reads(&self) {
        self.read_bytes.store(0, Ordering::SeqCst);
    }

    pub fn writes(&self, file: usize) -> u64 {
        lock(&self.writes_by_file).get(file).copied().unwrap_or(0)
    }

    pub fn ensured(&self) -> Vec<usize> {
        lock(&self.ensured).clone()
    }

    pub fn completed(&self) -> Vec<u32> {
        lock(&self.completed).clone()
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Clone, Default)]
pub struct Counting {
    pub counters: Arc<Counters>,
    /// Claims to be librqbit's file storage, so session persistence accepts it.
    pub pose_as_files: bool,
    /// Only these info hashes get a storage; the rest fail to start. `None` lets every torrent in.
    pub registry: Option<Arc<Mutex<HashSet<[u8; 20]>>>>,
    /// A wait before every read, to stretch the initial check.
    pub read_delay: Duration,
    /// Writes wait while this budget is spent, and give up once the storage is taken.
    pub quota: Option<Arc<Quota>>,
}

impl Counting {
    pub fn register(&self, hash: [u8; 20]) {
        if let Some(r) = &self.registry {
            lock(r).insert(hash);
        }
    }
}

impl StorageFactory for Counting {
    type Storage = CountingStorage;

    fn create(&self, shared: &ManagedTorrentShared, metadata: &TorrentMetadata) -> anyhow::Result<CountingStorage> {
        if let Some(r) = &self.registry {
            anyhow::ensure!(lock(r).contains(&shared.info_hash.0), "this torrent isn't registered");
        }
        self.counters.created.fetch_add(1, Ordering::SeqCst);
        Ok(CountingStorage {
            inner: Box::new(FilesystemStorageFactory::default().create(shared, metadata)?),
            config: self.clone(),
            taken: Arc::new(AtomicBool::new(false)),
        })
    }

    fn is_type_id(&self, type_id: TypeId) -> bool {
        if self.pose_as_files {
            type_id == TypeId::of::<FilesystemStorageFactory>()
        } else {
            type_id == TypeId::of::<Self>()
        }
    }

    fn clone_box(&self) -> BoxStorageFactory {
        self.clone().boxed()
    }
}

pub struct CountingStorage {
    inner: Box<dyn TorrentStorage>,
    config: Counting,
    taken: Arc<AtomicBool>,
}

impl CountingStorage {
    fn wait_for_space(&self, len: usize) -> anyhow::Result<()> {
        let Some(quota) = &self.config.quota else {
            return Ok(());
        };
        loop {
            if quota.charge(len as u64).is_ok() {
                return Ok(());
            }
            if self.taken.load(Ordering::SeqCst) {
                return Err(saganak_testkit::swarm::disk_full().into());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn count_write(&self, file_id: usize, len: usize) {
        let mut w = lock(&self.config.counters.writes_by_file);
        if w.len() <= file_id {
            w.resize(file_id + 1, 0);
        }
        w[file_id] += len as u64;
    }
}

impl TorrentStorage for CountingStorage {
    fn init(&mut self, shared: &ManagedTorrentShared, metadata: &TorrentMetadata) -> anyhow::Result<()> {
        self.inner.init(shared, metadata)
    }

    fn pread_exact(&self, file_id: usize, offset: u64, buf: &mut [u8]) -> anyhow::Result<()> {
        if !self.config.read_delay.is_zero() {
            std::thread::sleep(self.config.read_delay);
        }
        self.config
            .counters
            .read_bytes
            .fetch_add(buf.len() as u64, Ordering::SeqCst);
        self.inner.pread_exact(file_id, offset, buf)
    }

    fn pwrite_all(&self, file_id: usize, offset: u64, buf: &[u8]) -> anyhow::Result<()> {
        self.wait_for_space(buf.len())?;
        self.count_write(file_id, buf.len());
        self.inner.pwrite_all(file_id, offset, buf)
    }

    fn pwrite_all_vectored(&self, file_id: usize, offset: u64, bufs: [IoSlice<'_>; 2]) -> anyhow::Result<usize> {
        let len = bufs[0].len() + bufs[1].len();
        self.wait_for_space(len)?;
        self.count_write(file_id, len);
        self.inner.pwrite_all_vectored(file_id, offset, bufs)
    }

    fn remove_file(&self, file_id: usize, filename: &Path) -> anyhow::Result<()> {
        self.inner.remove_file(file_id, filename)
    }

    fn remove_directory_if_empty(&self, path: &Path) -> anyhow::Result<()> {
        self.inner.remove_directory_if_empty(path)
    }

    fn ensure_file_length(&self, file_id: usize, length: u64) -> anyhow::Result<()> {
        lock(&self.config.counters.ensured).push(file_id);
        self.inner.ensure_file_length(file_id, length)
    }

    fn take(&self) -> anyhow::Result<Box<dyn TorrentStorage>> {
        self.config.counters.takes.fetch_add(1, Ordering::SeqCst);
        self.taken.store(true, Ordering::SeqCst);
        Ok(Box::new(Self {
            inner: self.inner.take()?,
            config: self.config.clone(),
            taken: Arc::new(AtomicBool::new(false)),
        }))
    }

    fn on_piece_completed(&self, piece_index: librqbit_core::lengths::ValidPieceIndex) -> anyhow::Result<()> {
        lock(&self.config.counters.completed).push(piece_index.get());
        Ok(())
    }
}
