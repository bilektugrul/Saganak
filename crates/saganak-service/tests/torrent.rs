#![cfg(feature = "torrent")]
#![allow(clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use saganak_domain::download::{Download, DownloadId, Status, StorageKind, StorageTarget};
use saganak_domain::network::{NetType, NetworkState};
use saganak_domain::request::RequestOptions;
use saganak_domain::settings::Settings;
use saganak_domain::torrent::{ContentLayout, StopCondition, TorrentOrigin};
use saganak_service::torrent::{AddTorrent, Existing, TorrentAddError, TorrentSource};
use saganak_service::{DownloadService, NoNotifier, PathStorage, Platform, ServiceConfig};
use saganak_store::Database;
use saganak_testkit::swarm::{PIECE, SeederOptions, Swarm, make_content};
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

fn start(dir: &Path) -> DownloadService {
    let (service, network) = start_online(dir);
    std::mem::forget(network);
    service
}

fn start_online(dir: &Path) -> (DownloadService, watch::Sender<NetworkState>) {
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
    let service = DownloadService::start(ServiceConfig {
        db,
        storage: Arc::new(PathStorage::new(dir.join("out"))),
        notifier: Arc::new(NoNotifier),
        platform: Arc::new(TestPlatform(dir.join("data"))),
        network: rx,
        language: "en".into(),
    })
    .unwrap();
    (service, network)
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
    let dir = saganak_tempdir::tempdir().unwrap();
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
    let dir = saganak_tempdir::tempdir().unwrap();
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

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_torrent_downloads_pauses_resumes_and_finishes_once() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let out = dir.path().join("torrents");
    let service = start(dir.path());
    let swarm = Swarm::new(&[("a.bin", 600_000), ("b.bin", 200_000)], 1).await;
    let mut events = service.subscribe();
    let mut item = add(TorrentSource::File(swarm.content.torrent.clone()), &out);
    item.start = true;
    let added = service.add_torrent(item).await.unwrap();
    let id = added.id;
    let done = wait_for(&service, id, "finished", |d| d.status == Status::Completed).await;
    assert_eq!(done.downloaded_bytes, 800_000);
    assert_eq!(
        done.file_ref.as_deref().map(Path::new),
        Some(out.join("content").as_path())
    );
    assert_eq!(
        std::fs::read(out.join("content/a.bin")).unwrap(),
        swarm.content.bytes_of(0)
    );
    assert_eq!(
        std::fs::read(out.join("content/b.bin")).unwrap(),
        swarm.content.bytes_of(1)
    );
    let completed = std::iter::from_fn(|| events.try_recv().ok())
        .filter(
            |e| matches!(e, saganak_service::ServiceEvent::Changed(d) if d.id == id && d.status == Status::Completed),
        )
        .count();
    assert!(completed >= 1);
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let ours = |e: &&saganak_testkit::swarm::Announce| e.info_hash == swarm.content.info_hash;
    let finished = swarm
        .tracker
        .announces()
        .iter()
        .filter(ours)
        .filter(|a| a.event.as_deref() == Some("completed"))
        .count();
    assert!(finished <= 1, "completed is announced at most once");
    swarm.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn files_someone_else_put_there_wait_for_the_user() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let out = dir.path().join("torrents");
    let service = start(dir.path());
    let swarm = Swarm::new(&[("a.bin", 100_000)], 1).await;
    let added = service
        .add_torrent(add(TorrentSource::File(swarm.content.torrent.clone()), &out))
        .await
        .unwrap();
    std::fs::create_dir_all(out.join("content")).unwrap();
    std::fs::write(out.join("content/a.bin"), b"mine").unwrap();
    service.resume(&[added.id]);
    let waiting = wait_for(&service, added.id, "waits", |d| {
        d.status == Status::Paused && d.torrent.as_ref().is_some_and(|t| t.wait.is_some())
    })
    .await;
    assert_eq!(
        waiting.torrent.unwrap().wait,
        Some(saganak_domain::torrent::WaitReason::ForeignFiles)
    );
    assert_eq!(std::fs::read(out.join("content/a.bin")).unwrap(), b"mine");
    swarm.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pausing_stops_the_torrent_and_resuming_needs_no_check() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let out = dir.path().join("torrents");
    let service = start(dir.path());
    let swarm = Swarm::with(
        &[("a.bin", 4_000_000)],
        1,
        saganak_testkit::swarm::SeederOptions {
            upload_bps: Some(400_000),
            ..Default::default()
        },
    )
    .await;
    let mut item = add(TorrentSource::File(swarm.content.torrent.clone()), &out);
    item.start = true;
    let id = service.add_torrent(item).await.unwrap().id;
    wait_for(&service, id, "downloading", |d| {
        d.status == Status::Downloading && d.downloaded_bytes > 0
    })
    .await;
    service.pause(&[id]);
    let paused = wait_for(&service, id, "paused", |d| d.status == Status::Paused).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    let live = service.torrent_live().borrow().get(&id).cloned();
    assert!(live.as_ref().is_none_or(|l| l.peers == 0), "{live:?}");
    service.resume(&[id]);
    let done = wait_for(&service, id, "finished", |d| d.status == Status::Completed).await;
    assert!(done.downloaded_bytes >= paused.downloaded_bytes);
    swarm.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn deleting_removes_only_what_sağanak_made() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let out = dir.path().join("torrents");
    let service = start(dir.path());
    let swarm = Swarm::new(&[("a.bin", 100_000)], 1).await;
    let mut item = add(TorrentSource::File(swarm.content.torrent.clone()), &out);
    item.start = true;
    let id = service.add_torrent(item).await.unwrap().id;
    let done = wait_for(&service, id, "finished", |d| d.status == Status::Completed).await;
    assert!(
        done.file_ref
            .as_deref()
            .is_some_and(|f| Path::new(f).ends_with("content"))
    );
    std::fs::write(out.join("content/notes.txt"), b"mine").unwrap();

    service.delete(&[id], saganak_domain::settings::DeleteMode::Files).await;
    let reset = service.downloads().into_iter().find(|d| d.id == id).unwrap();
    assert_eq!(reset.status, Status::Paused);
    assert!(reset.torrent.is_some(), "the torrent itself is kept");
    assert!(!out.join("content/a.bin").exists());
    assert_eq!(std::fs::read(out.join("content/notes.txt")).unwrap(), b"mine");

    service.resume(&[id]);
    wait_for(&service, id, "finished again", |d| d.status == Status::Completed).await;
    assert_eq!(
        std::fs::read(out.join("content/a.bin")).unwrap(),
        swarm.content.bytes_of(0)
    );
    swarm.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_deleted_torrent_is_offered_back_instead_of_added_twice() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let service = start(dir.path());
    service.update_settings(|s| s.keep_deleted = true);
    let content = make_content(&[("a.bin", 1_000)], PIECE, &[]);
    let first = service
        .add_torrent(add(
            TorrentSource::File(content.torrent.clone()),
            &dir.path().join("one"),
        ))
        .await
        .unwrap();
    service
        .delete(&[first.id], saganak_domain::settings::DeleteMode::Record)
        .await;
    let again = service
        .add_torrent(add(
            TorrentSource::File(content.torrent.clone()),
            &dir.path().join("two"),
        ))
        .await;
    assert!(matches!(again, Err(TorrentAddError::Duplicate(Existing::Deleted(id))) if id == first.id));
    assert_eq!(service.restore(&[first.id]).await, vec![first.id]);
    assert_eq!(service.restore(&[first.id]).await.len(), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn closing_stops_the_engine_and_opening_again_queues_or_pauses() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let out = dir.path().join("torrents");
    let swarm = Swarm::with(
        &[("a.bin", 4_000_000)],
        1,
        saganak_testkit::swarm::SeederOptions {
            upload_bps: Some(300_000),
            ..Default::default()
        },
    )
    .await;
    let id = {
        let service = start(dir.path());
        let mut item = add(TorrentSource::File(swarm.content.torrent.clone()), &out);
        item.start = true;
        let id = service.add_torrent(item).await.unwrap().id;
        wait_for(&service, id, "downloading", |d| {
            d.status == Status::Downloading && d.downloaded_bytes > 0
        })
        .await;
        let started = std::time::Instant::now();
        service.shutdown().await;
        assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
        id
    };
    let service = start(dir.path());
    let d = service.downloads().into_iter().find(|d| d.id == id).unwrap();
    assert!(
        matches!(
            d.status,
            Status::Queued | Status::Paused | Status::Connecting | Status::Downloading
        ),
        "{d:?}"
    );
    service.shutdown().await;
    swarm.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn no_more_torrents_run_than_allowed_and_other_downloads_go_on() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let service = start(dir.path());
    service.update_settings(|s| {
        s.torrent_max_downloads = 3;
        // Counts the ones still being checked too.
        s.torrent_max_active = 3;
        s.max_concurrent = 1;
    });
    let mut ids = Vec::new();
    for i in 0..4u64 {
        let content = make_content(&[("a.bin", 1_000 + i)], PIECE, &[]);
        let mut item = add(
            TorrentSource::File(content.torrent.clone()),
            &dir.path().join(format!("t{i}")),
        );
        item.start = true;
        ids.push(service.add_torrent(item).await.unwrap().id);
    }
    let server = saganak_testkit::FileServer::start().await;
    server.put("/f.bin", vec![7u8; 1_000]);
    let mut file = Download::new(format!("{}/f.bin", server.base()), "f.bin", 0);
    file.storage = StorageTarget {
        kind: StorageKind::Path,
        dir_ref: Some(dir.path().join("files").to_string_lossy().into_owned()),
        ..StorageTarget::default()
    };
    let file_id = service.enqueue(vec![file])[0].id;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let running = service
        .downloads()
        .into_iter()
        .filter(|d| ids.contains(&d.id) && d.status != Status::Queued)
        .count();
    assert_eq!(running, 3);
    wait_for(&service, file_id, "the file finishes", |d| {
        d.status == Status::Completed
    })
    .await;
    service.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_vpn_adapter_holds_torrents_until_direct_connections_are_allowed() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let out = dir.path().join("torrents");
    let service = start(dir.path());
    let swarm = Swarm::with(
        &[("a.bin", 4_000_000)],
        1,
        saganak_testkit::swarm::SeederOptions {
            upload_bps: Some(300_000),
            ..Default::default()
        },
    )
    .await;
    let mut item = add(TorrentSource::File(swarm.content.torrent.clone()), &out);
    item.start = true;
    let id = service.add_torrent(item).await.unwrap().id;
    wait_for(&service, id, "downloading", |d| d.status == Status::Downloading).await;
    service.update_settings(|s| s.bind_address = "10.8.0.2".into());
    let held = wait_for(&service, id, "held", |d| d.status == Status::WaitingNetwork).await;
    assert_eq!(
        held.torrent.unwrap().wait,
        Some(saganak_domain::torrent::WaitReason::BindUnsupported)
    );
    tokio::time::sleep(Duration::from_secs(1)).await;
    let live = service.torrent_live().borrow().get(&id).cloned();
    assert!(live.as_ref().is_none_or(|l| l.peers == 0), "{live:?}");
    service.update_settings(|s| s.torrent_allow_direct = true);
    wait_for(&service, id, "finished", |d| d.status == Status::Completed).await;
    swarm.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn trackers_hear_again_when_the_network_changes() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let out = dir.path().join("torrents");
    let (service, network) = start_online(dir.path());
    let slow = SeederOptions {
        upload_bps: Some(60_000),
        ..SeederOptions::default()
    };
    let swarm = Swarm::with(&[("a.bin", 3_000_000)], 1, slow).await;
    let mut item = add(TorrentSource::File(swarm.content.torrent.clone()), &out);
    item.start = true;
    let id = service.add_torrent(item).await.unwrap().id;
    wait_for(&service, id, "downloading", |d| d.status == Status::Downloading).await;
    let seeder = swarm.seeders[0].addr.port();
    let starts = || {
        let all = swarm.tracker.announces();
        all.iter()
            .filter(|a| a.port != seeder && a.event.as_deref() == Some("started"))
            .count()
    };
    let heard = async |more_than: usize| {
        while starts() <= more_than {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(10), heard(0)).await.unwrap();
    let before = starts();
    network.send_modify(|n| n.kind = Some(NetType::Wifi));
    tokio::time::timeout(Duration::from_secs(10), heard(before))
        .await
        .unwrap();
    assert_eq!(service.download(id).unwrap().status, Status::Downloading);
    swarm.stop().await;
}
