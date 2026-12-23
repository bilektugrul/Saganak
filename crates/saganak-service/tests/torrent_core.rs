#![cfg(feature = "torrent")]
#![allow(clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use saganak_domain::download::{Download, DownloadId, Status, StorageKind, StorageTarget};
use saganak_domain::log::LogFilter;
use saganak_domain::network::{NetType, NetworkState};
use saganak_domain::settings::Settings;
use saganak_domain::torrent::{ContentLayout, FilePriority, StopCondition, TorrentOrigin};
use saganak_service::torrent::{AddTorrent, TorrentAddError, TorrentSource};
use saganak_service::{DownloadService, NoNotifier, PathStorage, Platform, ServiceConfig};
use saganak_store::Database;
use saganak_testkit::swarm::{PIECE, Swarm, make_content};
use tokio::sync::watch;

struct TestPlatform(PathBuf);

impl Platform for TestPlatform {
    fn ffmpeg(&self) -> Option<PathBuf> {
        None
    }

    fn cache_dir(&self) -> PathBuf {
        self.0.clone()
    }

    fn name(&self) -> &'static str {
        "Windows"
    }

    fn loopback_torrents(&self) -> bool {
        true
    }
}

fn start(dir: &Path) -> (DownloadService, Arc<Database>) {
    let db = Arc::new(Database::open(dir.join("saganak.db")).unwrap());
    let s = Settings {
        torrent_dht: false,
        torrent_incoming: false,
        torrent_lan_peers: true,
        ..Settings::default()
    };
    db.values().save_settings(&s).unwrap();
    let (network, rx) = watch::channel(NetworkState {
        connected: true,
        unmetered: true,
        kind: Some(NetType::Wired),
    });
    std::mem::forget(network);
    let service = DownloadService::start(ServiceConfig {
        db: db.clone(),
        storage: Arc::new(PathStorage::new(dir.join("out"))),
        notifier: Arc::new(NoNotifier),
        platform: Arc::new(TestPlatform(dir.join("data"))),
        network: rx,
        language: "en".into(),
    })
    .unwrap();
    (service, db)
}

fn add(source: TorrentSource, out: &Path) -> AddTorrent {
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
        queue: None,
        start: false,
        top_of_queue: false,
        use_existing: false,
        create_folder: true,
        scheduled_at: None,
        origin: TorrentOrigin::File,
        stop_after: StopCondition::Nothing,
    }
}

async fn wait_for(service: &DownloadService, id: DownloadId, what: &str, done: impl Fn(&Download) -> bool) -> Download {
    for _ in 0..300 {
        if let Some(d) = service.downloads().into_iter().find(|d| d.id == id)
            && done(&d)
        {
            return d;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let last = service.downloads().into_iter().find(|d| d.id == id);
    panic!("{what}: {last:?}");
}

fn files_under(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            out.extend(files_under(&path));
        } else {
            out.push(path.file_name().unwrap().to_string_lossy().into_owned());
        }
    }
    out
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_unselected_file_is_absent_and_no_part_file_is_left() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let out = dir.path().join("torrents");
    let (service, _db) = start(dir.path());
    let swarm = Swarm::new(&[("a.bin", 600_000), ("b.bin", 200_000)], 1).await;
    let mut item = add(TorrentSource::File(swarm.content.torrent.clone()), &out);
    item.priorities = vec![FilePriority::Normal, FilePriority::Skip];
    item.start = true;
    let id = service.add_torrent(item).await.unwrap().id;
    wait_for(&service, id, "finished", |d| d.status == Status::Completed).await;
    assert_eq!(
        std::fs::read(out.join("content/a.bin")).unwrap(),
        swarm.content.bytes_of(0)
    );
    let left = files_under(&out);
    assert!(!left.iter().any(|f| f == "b.bin"), "skipped file was written: {left:?}");
    assert!(
        !left
            .iter()
            .any(|f| Path::new(f).extension().is_some_and(|e| e.eq_ignore_ascii_case("part"))),
        "a .part file stayed: {left:?}"
    );
    swarm.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn damaged_and_unsafe_torrents_are_refused() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let out = dir.path().join("torrents");
    let (service, _db) = start(dir.path());
    let damaged = service
        .add_torrent(add(TorrentSource::File(b"not a torrent".to_vec()), &out))
        .await;
    assert!(matches!(damaged, Err(TorrentAddError::Damaged(_))), "{damaged:?}");
    let unsafe_name = make_content(&[("../evil.bin", 1000), ("ok.bin", 1000)], PIECE, &[]);
    let refused = service
        .add_torrent(add(TorrentSource::File(unsafe_name.torrent.clone()), &out))
        .await;
    assert!(matches!(refused, Err(TorrentAddError::UnsafeName(_))), "{refused:?}");
    assert_eq!(service.downloads().len(), 0);
    assert!(!out.exists() || files_under(&out).is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_engine_waits_for_the_first_torrent() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let (service, _db) = start(dir.path());
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(
        service.torrent_status().is_none(),
        "no engine and no port without torrents"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_private_passkey_stays_out_of_the_list_and_the_log() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let out = dir.path().join("torrents");
    let (service, db) = start(dir.path());
    let secret = "SECRETPASSKEY123";
    let content = make_content(
        &[("a.bin", 40_000)],
        PIECE,
        &[format!("http://127.0.0.1:9/{secret}/announce?passkey={secret}")],
    );
    let id = service
        .add_torrent(add(TorrentSource::File(content.torrent.clone()), &out))
        .await
        .unwrap()
        .id;
    let magnet = format!(
        "magnet:?xt=urn:btih:{}&dn=x&tr=http%3A%2F%2F127.0.0.1%3A9%2Fannounce%3Fpasskey%3D{secret}",
        "ab".repeat(20)
    );
    let _ = service.add_torrent(add(TorrentSource::Magnet(magnet), &out)).await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    for d in service.downloads() {
        assert!(
            !d.url.contains(secret),
            "address of {} carries the passkey: {}",
            d.id,
            d.url
        );
        assert!(!d.file_name.contains(secret));
    }
    assert!(service.downloads().iter().any(|d| d.id == id));
    let logs = db
        .logs()
        .query(&LogFilter {
            limit: 1000,
            ..LogFilter::default()
        })
        .unwrap();
    for entry in logs {
        let text = format!("{} {}", entry.message, entry.detail.unwrap_or_default());
        assert!(!text.contains(secret), "the log carries the passkey: {text}");
    }
}
