#![allow(clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use saganak_domain::download::{Status, StorageKind, StorageTarget};
use saganak_domain::network::{NetType, NetworkState};
use saganak_domain::request::RequestOptions;
use saganak_domain::settings::Settings;
use saganak_domain::torrent::{ContentLayout, StopCondition, TorrentOrigin};
use saganak_service::torrent::{AddTorrent, Existing, TorrentAddError, TorrentSource};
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
}

fn start(dir: &Path) -> DownloadService {
    let db = Arc::new(Database::open(dir.join("saganak.db")).unwrap());
    let s = Settings {
        torrent_dht: false,
        torrent_incoming: false,
        ..Settings::default()
    };
    db.values().save_settings(&s).unwrap();
    let (network, rx) = watch::channel(NetworkState {
        connected: true,
        unmetered: true,
        kind: Some(NetType::Wired),
    });
    std::mem::forget(network);
    DownloadService::start(ServiceConfig {
        db,
        storage: Arc::new(PathStorage::new(dir.join("out"))),
        notifier: Arc::new(NoNotifier),
        platform: Arc::new(TestPlatform(dir.join("data"))),
        network: rx,
        language: "en".into(),
    })
    .unwrap()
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

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn torrents_join_the_list_after_their_checks() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("torrents");
    let service = start(dir.path());
    let content = make_content(
        &[("a.bin", 30_000), ("b.bin", 10_000)],
        PIECE,
        &["http://t.example/a?passkey=secret".into()],
    );

    let preview = service.preview_torrent(&content.torrent).unwrap();
    assert_eq!(preview.meta.files.len(), 2);
    assert!(!preview.magnet.contains("passkey"));
    let added = service
        .add_torrent(add(TorrentSource::File(content.torrent.clone()), &out))
        .await
        .unwrap();
    assert_eq!(added.status, Status::Paused);
    assert_eq!(added.total_bytes, Some(40_000));
    assert_eq!(added.mime_type.as_deref(), Some("application/x-bittorrent"));
    assert!(added.url.starts_with("magnet:?") && !added.url.contains("passkey") && !added.url.contains("tr="));
    assert_eq!(
        added.torrent.as_ref().unwrap().hash.unwrap().v1,
        Some(content.info_hash)
    );

    let again = service
        .add_torrent(add(TorrentSource::File(content.torrent.clone()), &out))
        .await;
    assert!(matches!(again, Err(TorrentAddError::Duplicate(Existing::Listed(id))) if id == added.id));

    let unsafe_content = make_content(&[("CON", 10), ("ok.bin", 10)], PIECE, &[]);
    let refused = service
        .add_torrent(add(TorrentSource::File(unsafe_content.torrent.clone()), &out))
        .await;
    if cfg!(windows) {
        assert!(matches!(refused, Err(TorrentAddError::UnsafeName(_))), "{refused:?}");
    }

    let other = make_content(&[("x.bin", 5_000)], PIECE, &[]);
    let out = dir.path().join("second");
    std::fs::create_dir_all(out.join("content")).unwrap();
    std::fs::write(out.join("content/x.bin"), b"old").unwrap();
    let existing = service
        .add_torrent(add(TorrentSource::File(other.torrent.clone()), &out))
        .await;
    assert!(
        matches!(&existing, Err(TorrentAddError::ExistingFiles { total: 1, .. })),
        "{existing:?}"
    );
    let mut accept = add(TorrentSource::File(other.torrent.clone()), &out);
    accept.use_existing = true;
    accept.start = true;
    accept.origin = TorrentOrigin::Remote;
    let accepted = service.add_torrent(accept).await.unwrap();
    assert_eq!(accepted.status, Status::Paused, "remote control never starts a torrent");

    let missing = service
        .add_torrent(AddTorrent {
            create_folder: false,
            ..add(
                TorrentSource::File(make_content(&[("y.bin", 10)], PIECE, &[]).torrent),
                &dir.path().join("nope"),
            )
        })
        .await;
    assert!(matches!(missing, Err(TorrentAddError::FolderMissing(_))));
    assert_eq!(service.downloads().len(), 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn magnets_and_links_bring_their_torrent() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("torrents");
    let service = start(dir.path());
    let swarm = Swarm::new(&[("a.bin", 40_000)], 1).await;
    let magnet = format!("{}&x.pe={}", swarm.magnet(), swarm.seeders[0].addr);
    let handle = service.torrent_lookup(&magnet).unwrap();
    let bytes = tokio::time::timeout(Duration::from_secs(30), handle.result)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(
        service.preview_torrent(&bytes).unwrap().meta.hash.v1,
        Some(swarm.content.info_hash)
    );
    let added = service
        .add_torrent(add(TorrentSource::Magnet(magnet), &out))
        .await
        .unwrap();
    assert_eq!(added.torrent.unwrap().files, 1);

    let server = saganak_testkit::FileServer::start().await;
    let content = make_content(&[("c.bin", 1_000)], PIECE, &[]);
    server.put("/c.torrent", content.torrent.clone());
    let fetched = service
        .fetch_torrent(&format!("{}/c.torrent", server.base()), &RequestOptions::default())
        .await
        .unwrap();
    assert_eq!(fetched, content.torrent);
    let links = dir.path().join("links");
    let by_link = service
        .add_torrent(add(
            TorrentSource::Url {
                url: format!("{}/c.torrent", server.base()),
                options: RequestOptions::default(),
            },
            &links,
        ))
        .await
        .unwrap();
    assert_eq!(by_link.file_name, "content");
    swarm.stop().await;
}
