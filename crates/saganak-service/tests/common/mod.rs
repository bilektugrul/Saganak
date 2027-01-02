#![allow(dead_code, clippy::unwrap_used)]

use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use saganak_domain::download::{Download, DownloadId, StorageKind, StorageTarget};
use saganak_domain::network::{NetType, NetworkState};
use saganak_domain::settings::{ConflictPolicy, Settings};
use saganak_domain::stats::{StatsPeriod, StatsReport};
use saganak_domain::torrent::{ContentLayout, RelPath, StopCondition, TorrentOrigin};
use saganak_engine::Sink;
use saganak_service::torrent::{AddTorrent, TorrentSource};
use saganak_service::{
    DownloadService, Notifier, PathStorage, Platform, Prepared, Router, ServiceConfig, Storage, TorrentProblem,
};
use saganak_store::Database;
use saganak_testkit::swarm::{Quota, Swarm};
use saganak_torrent::storage::{FileBackend, OpenMode, PathBackend};
use tokio::sync::watch;

struct TestPlatform {
    data: PathBuf,
    loopback: bool,
    router: Router,
    other_app: Arc<AtomicBool>,
}

impl Platform for TestPlatform {
    fn ffmpeg(&self) -> Option<PathBuf> {
        None
    }

    fn cache_dir(&self) -> PathBuf {
        self.data.clone()
    }

    fn name(&self) -> &'static str {
        "Windows"
    }

    fn loopback_torrents(&self) -> bool {
        self.loopback
    }

    fn router(&self) -> Router {
        self.router
    }

    fn running(&self, programs: &[&str]) -> bool {
        !programs.is_empty() && self.other_app.load(Ordering::SeqCst)
    }
}

/// What a test sees and changes of the torrent files' disk.
pub struct Disk {
    pub quota: Quota,
    /// What the folder reports as free; `u64::MAX` for the real figure.
    pub free: AtomicU64,
    /// Milliseconds every write takes.
    pub delay: AtomicU64,
    /// The folder doesn't tell when files were created, as on Android.
    pub dateless: AtomicBool,
    pub reads: AtomicU64,
}

impl Disk {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            quota: Quota::new(u64::MAX),
            free: AtomicU64::new(u64::MAX),
            delay: AtomicU64::new(0),
            dateless: AtomicBool::new(false),
            reads: AtomicU64::new(0),
        })
    }

    /// Bytes read beyond the pieces that were read back once after downloading them.
    pub fn checked(&self) -> u64 {
        let written = self.quota.used.load(Ordering::SeqCst);
        self.reads.load(Ordering::SeqCst).saturating_sub(written)
    }
}

struct TestBackend {
    files: PathBackend,
    disk: Arc<Disk>,
}

impl FileBackend for TestBackend {
    fn open(&self, rel: &RelPath, mode: OpenMode) -> io::Result<File> {
        self.files.open(rel, mode)
    }

    fn read(&self, file: &File, buf: &mut [u8], offset: u64) -> io::Result<()> {
        self.disk.reads.fetch_add(buf.len() as u64, Ordering::SeqCst);
        self.files.read(file, buf, offset)
    }

    fn write(&self, file: &File, buf: &[u8], offset: u64) -> io::Result<()> {
        let delay = self.disk.delay.load(Ordering::SeqCst);
        if delay > 0 {
            std::thread::sleep(Duration::from_millis(delay));
        }
        self.disk.quota.charge(buf.len() as u64)?;
        self.files.write(file, buf, offset)
    }

    fn exists(&self, rel: &RelPath) -> bool {
        self.files.exists(rel)
    }

    fn list(&self) -> Option<Vec<RelPath>> {
        self.files.list()
    }

    fn len_and_modified(&self, rel: &RelPath) -> io::Result<(u64, i64)> {
        self.files.len_and_modified(rel)
    }

    fn created(&self, rel: &RelPath) -> Option<i64> {
        if self.disk.dateless.load(Ordering::SeqCst) {
            return None;
        }
        self.files.created(rel)
    }

    fn rename(&self, from: &RelPath, to: &RelPath) -> io::Result<()> {
        self.files.rename(from, to)
    }

    fn remove(&self, rel: &RelPath) -> io::Result<()> {
        self.files.remove(rel)
    }

    fn remove_dir_if_empty(&self, rel: &str) -> io::Result<()> {
        self.files.remove_dir_if_empty(rel)
    }

    fn free_space(&self) -> Option<u64> {
        self.files.free_space()
    }

    fn local_root(&self) -> Option<PathBuf> {
        self.files.local_root()
    }
}

struct TestStorage {
    files: PathStorage,
    disk: Arc<Disk>,
}

impl Storage for TestStorage {
    fn prepare(&self, target: &StorageTarget, desired: &str, policy: ConflictPolicy) -> io::Result<Prepared> {
        self.files.prepare(target, desired, policy)
    }

    fn exists(&self, target: &StorageTarget, file_ref: &str) -> bool {
        self.files.exists(target, file_ref)
    }

    fn open_sink(&self, target: &StorageTarget, part: &str, preallocate: Option<u64>) -> io::Result<Arc<dyn Sink>> {
        self.files.open_sink(target, part, preallocate)
    }

    fn open_input(&self, target: &StorageTarget, file_ref: &str) -> io::Result<Box<dyn Read + Send>> {
        self.files.open_input(target, file_ref)
    }

    fn finish(&self, target: &StorageTarget, part: &str, name: &str, policy: ConflictPolicy) -> io::Result<Prepared> {
        self.files.finish(target, part, name, policy)
    }

    fn take_part(&self, target: &StorageTarget, from: &str, part: &str) -> io::Result<()> {
        self.files.take_part(target, from, part)
    }

    fn delete(&self, target: &StorageTarget, file_ref: &str) -> io::Result<()> {
        self.files.delete(target, file_ref)
    }

    fn local_dir(&self, target: &StorageTarget) -> Option<PathBuf> {
        self.files.local_dir(target)
    }

    fn free_space(&self, target: &StorageTarget) -> Option<u64> {
        match self.disk.free.load(Ordering::SeqCst) {
            u64::MAX => self.files.free_space(target),
            free => Some(free),
        }
    }

    fn torrent_backend(&self, target: &StorageTarget) -> io::Result<Arc<dyn FileBackend>> {
        let dir = self.files.local_dir(target).unwrap();
        Ok(Arc::new(TestBackend {
            files: PathBackend::new(dir),
            disk: Arc::clone(&self.disk),
        }))
    }
}

pub struct App {
    pub service: DownloadService,
    pub db: Arc<Database>,
    pub disk: Arc<Disk>,
    pub told: Arc<Told>,
    pub out: PathBuf,
    /// Whether the app an import came from is open.
    pub open_elsewhere: Arc<AtomicBool>,
    _network: watch::Sender<NetworkState>,
}

/// The torrent notifications that were shown.
#[derive(Default)]
pub struct Told(std::sync::Mutex<Vec<String>>);

impl Told {
    pub fn all(&self) -> Vec<String> {
        self.0.lock().unwrap().clone()
    }

    fn add(&self, text: String) {
        self.0.lock().unwrap().push(text);
    }
}

impl Notifier for Told {
    fn torrent_added(&self, _: &Download) {
        self.add("added".into());
    }

    fn seeding_done(&self, _: &Download) {
        self.add("done".into());
    }

    fn torrent_error(&self, _: &Download, problem: TorrentProblem) {
        self.add(format!("{problem:?}"));
    }
}

/// Settings that keep every torrent on this computer.
pub fn quiet_settings() -> Settings {
    Settings {
        torrent_dht: false,
        torrent_incoming: false,
        torrent_lan_peers: true,
        ..Settings::default()
    }
}

/// Opens the app on `dir`; without `loopback` the engine treats this computer's own addresses as in real use.
pub fn open(dir: &Path, settings: Option<&Settings>, loopback: bool) -> App {
    open_behind(dir, settings, loopback, Router::default())
}

pub fn open_behind(dir: &Path, settings: Option<&Settings>, loopback: bool, router: Router) -> App {
    let db = Arc::new(Database::open(dir.join("saganak.db")).unwrap());
    if let Some(s) = settings {
        db.values().save_settings(s).unwrap();
    }
    let (network, rx) = watch::channel(NetworkState {
        connected: true,
        unmetered: true,
        kind: Some(NetType::Wired),
        public: false,
    });
    let disk = Disk::new();
    let told = Arc::new(Told::default());
    let other_app = Arc::new(AtomicBool::new(false));
    let service = DownloadService::start(ServiceConfig {
        db: Arc::clone(&db),
        storage: Arc::new(TestStorage {
            files: PathStorage::new(dir.join("out")),
            disk: Arc::clone(&disk),
        }),
        notifier: Arc::clone(&told) as Arc<dyn Notifier>,
        platform: Arc::new(TestPlatform {
            data: dir.join("data"),
            loopback,
            router,
            other_app: Arc::clone(&other_app),
        }),
        network: rx,
    })
    .unwrap();
    App {
        service,
        db,
        disk,
        told,
        out: dir.join("torrents"),
        open_elsewhere: other_app,
        _network: network,
    }
}

pub fn item(source: TorrentSource, out: &Path) -> AddTorrent {
    AddTorrent {
        source,
        priorities: Vec::new(),
        renamed: std::collections::BTreeMap::default(),
        root_name: None,
        layout: ContentLayout::Subfolder,
        storage: StorageTarget {
            kind: StorageKind::Path,
            dir_ref: Some(out.to_string_lossy().into_owned()),
            ..StorageTarget::default()
        },
        incomplete_dir: None,
        queue: None,
        start: true,
        top_of_queue: false,
        use_existing: false,
        create_folder: true,
        scheduled_at: None,
        origin: TorrentOrigin::File,
        stop_after: StopCondition::Nothing,
    }
}

impl App {
    /// Adds the swarm's torrent and starts it.
    pub async fn run(&self, swarm: &Swarm) -> DownloadId {
        let source = TorrentSource::File(swarm.content.torrent.clone());
        self.service.add_torrent(item(source, &self.out)).await.unwrap().id
    }

    pub fn get(&self, id: DownloadId) -> Option<Download> {
        self.service.downloads().into_iter().find(|d| d.id == id)
    }

    /// What a running torrent has now; its row in the list follows only every few seconds.
    pub fn arrived(&self, id: DownloadId) -> u64 {
        self.service.live().borrow().get(&id).map_or(0, |l| l.downloaded)
    }

    pub async fn wait_for(&self, id: DownloadId, what: &str, done: impl Fn(&Download) -> bool) -> Download {
        self.wait_within(id, what, Duration::from_secs(60), done).await
    }

    pub async fn wait_within(
        &self,
        id: DownloadId,
        what: &str,
        limit: Duration,
        done: impl Fn(&Download) -> bool,
    ) -> Download {
        let started = Instant::now();
        while started.elapsed() < limit {
            if let Some(d) = self.get(id).filter(&done) {
                return d;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("{what}: {:?}", self.get(id));
    }

    /// The torrent file kept for a download, as text.
    pub fn known_file(&self, id: DownloadId) -> String {
        let hash = self.get(id).unwrap().torrent.unwrap().hash.unwrap().key();
        let bytes = self.db.torrents().blob(&hash).unwrap().unwrap();
        String::from_utf8_lossy(&bytes).into_owned()
    }

    pub fn report(&self) -> StatsReport {
        self.service.stats().report(StatsPeriod::All)
    }

    pub fn peers(&self, id: DownloadId) -> u32 {
        self.service.torrent_live().borrow().get(&id).map_or(0, |l| l.peers)
    }

    pub async fn log_text(&self) -> String {
        self.service.logger().flush().await;
        let filter = saganak_domain::log::LogFilter {
            limit: 1000,
            ..Default::default()
        };
        let entries = self.service.logger().query(&filter);
        entries.into_iter().map(|e| e.message + "\n").collect()
    }
}

/// What a fast resume may read: a piece of every file and a sample of the rest.
pub fn resume_limit(files: u64) -> u64 {
    (files + 64) * u64::from(saganak_testkit::swarm::PIECE)
}
