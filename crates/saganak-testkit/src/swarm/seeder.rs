//! A librqbit session on 127.0.0.1 that seeds a content folder, with DHT, local discovery and port forwarding off.

use std::io::IoSlice;
use std::net::SocketAddr;
use std::num::NonZeroU32;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use librqbit::storage::filesystem::FilesystemStorageFactory;
use librqbit::storage::{BoxStorageFactory, StorageFactory, StorageFactoryExt, TorrentStorage};
use librqbit::{
    AddTorrent, AddTorrentOptions, ListenerMode, ListenerOptions, ManagedTorrentShared, Session, SessionOptions,
    TorrentMetadata,
};

use super::content::Content;

#[derive(Clone, Copy, Debug, Default)]
pub struct SeederOptions {
    pub upload_bps: Option<u32>,
    /// The seeder serves this piece with wrong bytes once it is seeding (the piece must lie in the first file).
    pub corrupt_piece: Option<u32>,
    /// The torrent is added paused, so the seeder listens but never uploads.
    pub refuse: bool,
}

pub struct Seeder {
    pub addr: SocketAddr,
    pub session: Arc<Session>,
}

/// A session that only talks to 127.0.0.1: no DHT, no local discovery, no port forwarding.
pub async fn local_session(folder: &Path, storage: Option<BoxStorageFactory>) -> Arc<Session> {
    let options = SessionOptions {
        dht: None,
        disable_local_service_discovery: true,
        persistence: None,
        fastresume: false,
        listen: Some(ListenerOptions {
            mode: ListenerMode::TcpOnly,
            listen_addr: "127.0.0.1:0".parse().expect("an address"),
            enable_upnp_port_forwarding: false,
            ipv4_only: true,
            ..ListenerOptions::default()
        }),
        ipv4_only: true,
        default_storage_factory: storage,
        ..SessionOptions::default()
    };
    Session::new_with_opts(folder.to_owned(), options)
        .await
        .expect("a librqbit session")
}

/// A peer with nothing downloads from whoever its tracker names; returns the bytes it got within `most`.
pub async fn leech(content: &Content, most: Duration) -> u64 {
    let folder = saganak_tempdir::tempdir().expect("a folder");
    let session = local_session(folder.path(), None).await;
    let handle = session
        .add_torrent(AddTorrent::from_bytes(content.torrent.clone()), None)
        .await
        .expect("the peer adds the torrent")
        .into_handle()
        .expect("a torrent handle");
    let _ = tokio::time::timeout(most, handle.wait_until_completed()).await;
    let got = handle.stats().progress_bytes;
    session.cancellation_token().cancel();
    got
}

impl Seeder {
    pub async fn start(content: &Content, opts: SeederOptions) -> Self {
        let seeding = Arc::new(AtomicBool::new(false));
        let storage = opts.corrupt_piece.map(|piece| {
            CorruptFactory {
                range: u64::from(piece) * u64::from(content.piece_length)
                    ..u64::from(piece + 1) * u64::from(content.piece_length),
                seeding: Arc::clone(&seeding),
            }
            .boxed()
        });
        let session = local_session(content.dir.path(), storage).await;
        let addr = session.listen_addr().expect("the seeder listens");
        session
            .ratelimits
            .set_upload_bps(opts.upload_bps.and_then(NonZeroU32::new));
        let handle = session
            .add_torrent(
                AddTorrent::from_bytes(content.torrent.clone()),
                Some(AddTorrentOptions {
                    overwrite: true,
                    paused: opts.refuse,
                    ..AddTorrentOptions::default()
                }),
            )
            .await
            .expect("the seeder adds its torrent")
            .into_handle()
            .expect("a torrent handle");
        if !opts.refuse {
            handle.wait_until_completed().await.expect("the seeder has every piece");
        }
        seeding.store(true, Ordering::SeqCst);
        Self { addr, session }
    }

    /// Changes the upload limit of a running seeder; `None` lifts it.
    pub fn limit(&self, upload_bps: Option<u32>) {
        self.session
            .ratelimits
            .set_upload_bps(upload_bps.and_then(NonZeroU32::new));
    }

    /// Ends the session without the second librqbit's own `stop` always waits.
    pub fn stop(self) {
        self.session.cancellation_token().cancel();
    }
}

#[derive(Clone)]
struct CorruptFactory {
    range: std::ops::Range<u64>,
    seeding: Arc<AtomicBool>,
}

impl StorageFactory for CorruptFactory {
    type Storage = CorruptStorage;

    fn create(&self, shared: &ManagedTorrentShared, metadata: &TorrentMetadata) -> anyhow::Result<CorruptStorage> {
        Ok(CorruptStorage {
            inner: Box::new(FilesystemStorageFactory::default().create(shared, metadata)?),
            range: self.range.clone(),
            seeding: Arc::clone(&self.seeding),
        })
    }

    fn clone_box(&self) -> BoxStorageFactory {
        self.clone().boxed()
    }
}

struct CorruptStorage {
    inner: Box<dyn TorrentStorage>,
    range: std::ops::Range<u64>,
    seeding: Arc<AtomicBool>,
}

impl TorrentStorage for CorruptStorage {
    fn init(&mut self, shared: &ManagedTorrentShared, metadata: &TorrentMetadata) -> anyhow::Result<()> {
        self.inner.init(shared, metadata)
    }

    fn pread_exact(&self, file_id: usize, offset: u64, buf: &mut [u8]) -> anyhow::Result<()> {
        self.inner.pread_exact(file_id, offset, buf)?;
        if file_id == 0 && self.seeding.load(Ordering::SeqCst) {
            for (i, b) in buf.iter_mut().enumerate() {
                if self.range.contains(&(offset + i as u64)) {
                    *b ^= 0xFF;
                }
            }
        }
        Ok(())
    }

    fn pwrite_all(&self, file_id: usize, offset: u64, buf: &[u8]) -> anyhow::Result<()> {
        self.inner.pwrite_all(file_id, offset, buf)
    }

    fn pwrite_all_vectored(&self, file_id: usize, offset: u64, bufs: [IoSlice<'_>; 2]) -> anyhow::Result<usize> {
        self.inner.pwrite_all_vectored(file_id, offset, bufs)
    }

    fn remove_file(&self, file_id: usize, filename: &Path) -> anyhow::Result<()> {
        self.inner.remove_file(file_id, filename)
    }

    fn remove_directory_if_empty(&self, path: &Path) -> anyhow::Result<()> {
        self.inner.remove_directory_if_empty(path)
    }

    fn ensure_file_length(&self, file_id: usize, length: u64) -> anyhow::Result<()> {
        self.inner.ensure_file_length(file_id, length)
    }

    fn take(&self) -> anyhow::Result<Box<dyn TorrentStorage>> {
        Ok(Box::new(Self {
            inner: self.inner.take()?,
            range: self.range.clone(),
            seeding: Arc::clone(&self.seeding),
        }))
    }
}
