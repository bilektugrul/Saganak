#![allow(clippy::unwrap_used, clippy::format_push_string, clippy::cast_possible_truncation)]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use saganak_domain::checksum::{Checksum, ChecksumType};
use saganak_domain::download::{Download, DownloadId, ErrorKind, Status, StorageKind, StorageTarget};
use saganak_domain::log::LogFilter;
use saganak_domain::network::{NetType, NetworkState};
use saganak_domain::output::{Clip, Container};
use saganak_domain::request::RequestOptions;
use saganak_domain::settings::{DeleteMode, Settings, UpdateChannel};
use saganak_domain::site_rules::{RuleFolder, SiteRule};
use saganak_domain::stats::{StatsPeriod, StatsReport};
use saganak_engine::now_ms;
use saganak_net::DownloadError;
use saganak_service::{
    DownloadService, Installed, ListUpdate, NoNotifier, Notifier, PathStorage, Platform, ServiceConfig, ServiceEvent,
    UpdateAnswer, UpdateNote, UpdateSources,
};
use saganak_store::Database;
use saganak_stream::{SegmentStatus, StreamProgress};
use saganak_testkit::{Config, FileServer, Reply, TestServer, sample_data};
use tokio::sync::watch;

struct TestPlatform {
    cache: PathBuf,
    ffmpeg: Option<PathBuf>,
}

impl Platform for TestPlatform {
    fn ffmpeg(&self) -> Option<PathBuf> {
        self.ffmpeg.clone()
    }

    fn cache_dir(&self) -> PathBuf {
        self.cache.clone()
    }

    fn name(&self) -> &'static str {
        "Windows"
    }

    fn devices_file(&self) -> Option<PathBuf> {
        Some(self.cache.with_file_name("devices.json"))
    }

    fn device_name(&self) -> String {
        let folder = self.cache.parent().and_then(Path::file_name).unwrap_or_default();
        folder.to_string_lossy().into_owned()
    }
}

pub const ONLINE: NetworkState = NetworkState {
    connected: true,
    unmetered: true,
    kind: Some(NetType::Wired),
    public: false,
};
pub const OFFLINE: NetworkState = NetworkState {
    connected: false,
    unmetered: false,
    kind: None,
    public: false,
};

pub struct App {
    pub service: DownloadService,
    pub network: watch::Sender<NetworkState>,
}

pub fn start(dir: &Path, network: NetworkState, settings: impl FnOnce(&mut Settings)) -> App {
    start_with(dir, network, None, settings)
}

fn start_with(dir: &Path, network: NetworkState, ffmpeg: Option<PathBuf>, settings: impl FnOnce(&mut Settings)) -> App {
    start_telling(dir, network, ffmpeg, Arc::new(NoNotifier), settings)
}

pub fn start_telling(
    dir: &Path,
    network: NetworkState,
    ffmpeg: Option<PathBuf>,
    notifier: Arc<dyn Notifier>,
    settings: impl FnOnce(&mut Settings),
) -> App {
    let db = Arc::new(Database::open(dir.join("saganak.db")).unwrap());
    let mut s = db.values().settings().unwrap();
    settings(&mut s);
    db.values().save_settings(&s).unwrap();
    let (network, rx) = watch::channel(network);
    let service = DownloadService::start(ServiceConfig {
        db,
        storage: Arc::new(PathStorage::new(dir.join("default"))),
        notifier,
        platform: Arc::new(TestPlatform {
            cache: dir.join("cache"),
            ffmpeg,
        }),
        network: rx,
    })
    .unwrap();
    App { service, network }
}

pub fn item(url: &str, name: &str, out: &Path) -> Download {
    let mut d = Download::new(url, name, now_ms());
    d.storage = StorageTarget {
        kind: StorageKind::Path,
        dir_ref: Some(out.to_string_lossy().into_owned()),
        ..StorageTarget::default()
    };
    d
}

pub async fn wait_for(app: &App, id: DownloadId, what: &str, done: impl Fn(&Download) -> bool) -> Download {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let d = app.service.download(id).unwrap();
        if done(&d) {
            return d;
        }
        if Instant::now() > deadline {
            app.service.logger().flush().await;
            let log: Vec<String> = app
                .service
                .logger()
                .query(&LogFilter::default())
                .into_iter()
                .map(|e| e.message)
                .collect();
            panic!("waited for {what}: {d:?}\nlog: {log:#?}");
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

pub async fn wait_status(app: &App, id: DownloadId, status: Status) -> Download {
    wait_for(app, id, &format!("{status:?}"), |d| d.status == status).await
}

pub async fn wait_live(app: &App, id: DownloadId, at_least: u64) {
    let mut live = app.service.live();
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if live
            .borrow_and_update()
            .get(&id)
            .is_some_and(|l| l.downloaded >= at_least)
        {
            return;
        }
        assert!(Instant::now() < deadline, "no progress past {at_least}");
        let _ = tokio::time::timeout(Duration::from_millis(100), live.changed()).await;
    }
}

pub async fn log_text(app: &App) -> String {
    app.service.logger().flush().await;
    app.service
        .logger()
        .query(&LogFilter::default())
        .into_iter()
        .map(|e| e.message + "\n")
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn downloads_pauses_and_resumes_after_a_restart() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let data = sample_data(6 << 20);
    let server = TestServer::start(
        data.clone(),
        Config {
            chunk_delay: Duration::from_millis(100),
            ..Config::default()
        },
    )
    .await;
    let out = dir.path().join("out");
    let first = start(dir.path(), ONLINE, |_| {});
    let id = first.service.enqueue(vec![item(&server.url(), "file.bin", &out)])[0].id;
    wait_live(&first, id, 1 << 20).await;
    first.service.pause(&[id]);
    let paused = wait_status(&first, id, Status::Paused).await;
    assert!(
        (1..data.len() as u64).contains(&paused.downloaded_bytes),
        "partly downloaded: {}",
        paused.downloaded_bytes
    );
    first.service.shutdown().await;
    drop(first);

    let second = start(dir.path(), ONLINE, |_| {});
    assert_eq!(
        second.service.download(id).unwrap().downloaded_bytes,
        paused.downloaded_bytes
    );
    server.set(|c| c.chunk_delay = Duration::ZERO);
    second.service.resume(&[id]);
    let done = wait_status(&second, id, Status::Completed).await;
    let file = PathBuf::from(done.file_ref.unwrap());
    assert_eq!(file, out.join("test file.bin"), "the server's name, as none was typed");
    assert_eq!(std::fs::read(&file).unwrap(), data);
    assert_eq!(done.total_bytes, Some(data.len() as u64));
    assert!(log_text(&second).await.contains("Continuing"));
    let (counted, size) = (report(&second).bytes, data.len() as u64);
    assert!(
        (size * 9 / 10..=size * 5 / 4).contains(&counted),
        "{counted} counted of {size}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_recorded_while_statistics_are_off() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let server = TestServer::start(sample_data(10_000), Config::default()).await;
    let app = start(dir.path(), ONLINE, |s| s.stats_record = false);
    let out = dir.path().join("out");
    let id = app.service.enqueue(vec![item(&server.url(), "a.bin", &out)])[0].id;
    wait_status(&app, id, Status::Completed).await;
    let off = report(&app);
    assert_eq!((off.bytes, off.all_time_files, off.first_record), (0, 0, None));
    app.service.update_settings(|s| s.stats_record = true);
    let id = app
        .service
        .enqueue(vec![item(&format!("{}?b", server.url()), "b.bin", &out)])[0]
        .id;
    wait_status(&app, id, Status::Completed).await;
    let on = report(&app);
    assert_eq!((on.bytes, on.all_time_files), (10_000, 1));
}

fn report(app: &App) -> StatsReport {
    app.service.stats().report(StatsPeriod::All)
}

fn ts_segment(index: usize) -> Vec<u8> {
    (0..188 * 40)
        .map(|b| if b % 188 == 0 { 0x47 } else { (index * 7 + b) as u8 })
        .collect()
}

/// A playlist of `count` TS segments; `missing` ones are listed but answer 404. Each answer takes `delay`.
fn publish_stream(server: &FileServer, dir: &str, count: usize, missing: &[usize], delay: Duration) -> Vec<Vec<u8>> {
    let mut list = String::from("#EXTM3U\n#EXT-X-TARGETDURATION:4\n");
    let segments: Vec<Vec<u8>> = (0..count).map(ts_segment).collect();
    for (i, s) in segments.iter().enumerate() {
        list.push_str(&format!("#EXTINF:4,\nseg{i}.jpg\n"));
        if !missing.contains(&i) {
            server.put(&format!("/{dir}/seg{i}.jpg"), s.clone());
        }
    }
    list.push_str("#EXT-X-ENDLIST\n");
    server.put(&format!("/{dir}/list.txt"), list);
    if !delay.is_zero() {
        server.route(&format!("/{dir}/seg"), move |_, file| match file {
            Some(body) => Reply {
                delay,
                ..Reply::ok(body)
            },
            None => Reply::status(404),
        });
    }
    segments
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stream_pauses_and_resumes_after_a_restart() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let server = FileServer::start().await;
    let segments = publish_stream(&server, "film", 40, &[], Duration::from_millis(40));
    let out = dir.path().join("out");
    let first = start(dir.path(), ONLINE, |_| {});
    let mut d = item(&format!("{}/film/list.txt", server.base()), "Film (720p).ts", &out);
    d.user_named = true;
    d.connections = 4;
    let id = first.service.enqueue(vec![d])[0].id;
    wait_live(&first, id, 40_000).await;
    first.service.pause(&[id]);
    wait_status(&first, id, Status::Paused).await;
    let saved = || {
        let d = first.service.download(id).unwrap();
        d.progress_state.as_deref().is_some_and(|s| s.starts_with("hls:"))
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    while !saved() {
        assert!(Instant::now() < deadline, "progress wasn't saved");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    first.service.shutdown().await;
    drop(first);

    let second = start(dir.path(), ONLINE, |_| {});
    second.service.resume(&[id]);
    let done = wait_status(&second, id, Status::Completed).await;
    let file = PathBuf::from(done.file_ref.unwrap());
    assert_eq!(file.file_name().unwrap(), "Film (720p).ts");
    let bytes = std::fs::read(&file).unwrap();
    assert_eq!(bytes, segments.concat());
    assert_eq!(done.total_bytes, Some(bytes.len() as u64));
    assert!(!out.join("Film (720p).ts.part.s0").exists(), "segment folder removed");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_streams_traffic_is_what_its_parts_weigh() {
    for join in [false, true] {
        let dir = saganak_tempdir::tempdir().unwrap();
        let server = FileServer::start().await;
        let segments = publish_stream(&server, "film", 60, &[], Duration::from_millis(30));
        let app = start(dir.path(), ONLINE, |s| s.join_while_downloading = join);
        let url = format!("{}/film/list.txt", server.base());
        let id = app
            .service
            .enqueue(vec![item(&url, "Film.ts", &dir.path().join("out"))])[0]
            .id;
        wait_status(&app, id, Status::Completed).await;
        assert_eq!(report(&app).bytes, segments.concat().len() as u64, "joining: {join}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn failed_stream_segments_wait_for_review_then_retry_and_merge() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let server = FileServer::start().await;
    let segments = publish_stream(&server, "show", 40, &[20, 37], Duration::ZERO);
    let app = start(dir.path(), ONLINE, |_| {});
    let mut d = item(
        &format!("{}/show/list.txt", server.base()),
        "Show.ts",
        &dir.path().join("out"),
    );
    d.user_named = true;
    let id = app.service.enqueue(vec![d])[0].id;
    wait_status(&app, id, Status::Review).await;
    let view = app.service.stream_segments(id).await.unwrap();
    let segs = &view.single().segments;
    let failed: Vec<usize> = segs
        .iter()
        .filter(|s| s.status == SegmentStatus::Failed)
        .map(|s| s.index)
        .collect();
    assert_eq!(failed, [20, 37]);
    assert_eq!(segs[37].error.as_deref(), Some("404"));
    assert_eq!(
        segs.iter()
            .filter(|s| matches!(s.status, SegmentStatus::Done | SegmentStatus::Merged))
            .count(),
        38
    );

    server.put("/show/seg37.jpg", segments[37].clone());
    app.service.retry_stream_segments(id, 0, BTreeSet::from([37]));
    wait_for(&app, id, "segment 37 to come down", |d| {
        d.status == Status::Review && d.progress_state.as_deref().is_some_and(|p| !p.contains("37~"))
    })
    .await;
    let view = app.service.stream_segments(id).await.unwrap();
    let failed: Vec<usize> = view
        .single()
        .segments
        .iter()
        .filter(|s| s.status == SegmentStatus::Failed)
        .map(|s| s.index)
        .collect();
    assert_eq!(failed, [20]);

    app.service.merge_stream(id);
    let done = wait_status(&app, id, Status::Completed).await;
    let expected: Vec<u8> = segments
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != 20)
        .flat_map(|(_, s)| s.clone())
        .collect();
    assert_eq!(std::fs::read(done.file_ref.unwrap()).unwrap(), expected);
    let saved = StreamProgress::decode_all(done.progress_state.as_deref().unwrap()).unwrap();
    assert_eq!(saved.single().skipped, [20]);
    assert!(log_text(&app).await.contains("1 failed segments"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_merge_ordered_as_review_starts_is_not_lost() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let server = FileServer::start().await;
    let segments = publish_stream(&server, "race", 12, &[3], Duration::ZERO);
    let app = start(dir.path(), ONLINE, |_| {});
    let mut events = app.service.subscribe();
    let id = app.service.enqueue(vec![item(
        &format!("{}/race/list.txt", server.base()),
        "Race.ts",
        &dir.path().join("out"),
    )])[0]
        .id;
    let review = async {
        loop {
            if let Ok(ServiceEvent::Changed(d)) = events.recv().await
                && d.id == id
                && d.status == Status::Review
            {
                app.service.merge_stream(id);
                break;
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(30), review).await.unwrap();
    let done = wait_status(&app, id, Status::Completed).await;
    let expected: Vec<u8> = segments
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != 3)
        .flat_map(|(_, s)| s.clone())
        .collect();
    assert_eq!(std::fs::read(done.file_ref.unwrap()).unwrap(), expected);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_queue_runs_no_more_than_allowed_at_once_in_order() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let server = TestServer::start(
        sample_data(300_000),
        Config {
            chunk_delay: Duration::from_millis(2),
            ..Config::default()
        },
    )
    .await;
    let app = start(dir.path(), ONLINE, |s| s.max_concurrent = 1);
    let mut active = app.service.active_ids();
    let peak = tokio::spawn(async move {
        let mut peak = 0;
        while active.changed().await.is_ok() {
            peak = peak.max(active.borrow().len());
        }
        peak
    });
    let out = dir.path().join("out");
    let ids: Vec<DownloadId> = app
        .service
        .enqueue(
            (0..3)
                .map(|i| item(&server.url(), &format!("f{i}.bin"), &out))
                .collect(),
        )
        .iter()
        .map(|d| d.id)
        .collect();
    let mut finished = Vec::new();
    for id in &ids {
        finished.push(wait_status(&app, *id, Status::Completed).await.finished_at.unwrap());
    }
    assert!(
        finished.windows(2).all(|w| w[0] <= w[1]),
        "in the order added: {finished:?}"
    );
    app.service.shutdown().await;
    drop(app);
    assert_eq!(peak.await.unwrap(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_download_moved_to_the_top_starts_next() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let server = TestServer::start(
        sample_data(300_000),
        Config {
            chunk_delay: Duration::from_millis(200),
            ..Config::default()
        },
    )
    .await;
    let app = start(dir.path(), ONLINE, |s| s.max_concurrent = 1);
    let out = dir.path().join("out");
    let items = (0..3)
        .map(|i| item(&server.url(), &format!("f{i}.bin"), &out))
        .collect();
    let ids: Vec<DownloadId> = app.service.enqueue(items).iter().map(|d| d.id).collect();
    wait_status(&app, ids[0], Status::Downloading).await;
    app.service.move_in_queue(&[ids[2]], saganak_service::Move::Top);
    server.set(|c| c.chunk_delay = Duration::ZERO);
    let mut finished = Vec::new();
    for id in [ids[0], ids[2], ids[1]] {
        finished.push(wait_status(&app, id, Status::Completed).await.finished_at.unwrap());
    }
    assert!(
        finished.is_sorted(),
        "the last one went before the second: {finished:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_temporary_server_error_is_retried() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let data = sample_data(50_000);
    let server = Arc::new(
        TestServer::start(
            data.clone(),
            Config {
                status: Some(503),
                ..Config::default()
            },
        )
        .await,
    );
    let app = start(dir.path(), ONLINE, |s| s.auto_retries = 2);
    let id = app
        .service
        .enqueue(vec![item(&server.url(), "r.bin", &dir.path().join("out"))])[0]
        .id;
    wait_for(&app, id, "the first failure", |d| d.failure.is_some()).await;
    server.set(|c| c.status = None);
    let done = wait_status(&app, id, Status::Completed).await;
    assert_eq!(done.failure, None);
    assert_eq!(std::fs::read(done.file_ref.unwrap()).unwrap(), data);
    assert!(log_text(&app).await.contains("retrying in 2 s (1/2)"));
}

#[tokio::test(flavor = "multi_thread")]
async fn failures_name_their_cause() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let busy = TestServer::start(
        sample_data(10),
        Config {
            status: Some(503),
            ..Config::default()
        },
    )
    .await;
    let gone = TestServer::start(
        sample_data(10),
        Config {
            status: Some(404),
            ..Config::default()
        },
    )
    .await;
    let app = start(dir.path(), ONLINE, |s| s.auto_retries = 0);
    let out = dir.path().join("out");
    let saved = app
        .service
        .enqueue(vec![item(&busy.url(), "a.bin", &out), item(&gone.url(), "b.bin", &out)]);
    let a = wait_status(&app, saved[0].id, Status::Failed).await;
    let b = wait_status(&app, saved[1].id, Status::Failed).await;
    assert_eq!(a.failure.unwrap().kind, ErrorKind::Network);
    assert_eq!(b.failure.unwrap().kind, ErrorKind::LinkExpired);
    let log = log_text(&app).await;
    assert!(log.contains("Failed: The link may have expired"), "{log}");

    app.service.resume(&[b.id]);
    wait_status(&app, b.id, Status::Failed).await;
    let counts = || {
        let r = report(&app);
        (r.completed, r.failed)
    };
    assert_eq!(counts(), (0, 2));
    gone.set(|c| c.status = None);
    app.service.resume(&[b.id]);
    wait_status(&app, b.id, Status::Completed).await;
    let deadline = Instant::now() + Duration::from_secs(10);
    while counts() != (1, 1) {
        assert!(Instant::now() < deadline, "{:?}", counts());
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(report(&app).domains[0].files, 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn waits_for_an_allowed_network() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let data = sample_data(80_000);
    let server = TestServer::start(data.clone(), Config::default()).await;
    let app = start(dir.path(), OFFLINE, |_| {});
    let id = app
        .service
        .enqueue(vec![item(&server.url(), "n.bin", &dir.path().join("out"))])[0]
        .id;
    wait_status(&app, id, Status::WaitingNetwork).await;
    assert!(server.requests().is_empty());
    app.network.send_replace(ONLINE);
    let done = wait_status(&app, id, Status::Completed).await;
    assert_eq!(std::fs::read(done.file_ref.unwrap()).unwrap(), data);
    let log = log_text(&app).await;
    assert!(
        log.contains("Waiting for network") && log.contains("Network is back"),
        "{log}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn waiting_for_the_network_is_not_download_time() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let server = TestServer::start(sample_data(4 << 20), slow_source()).await;
    let app = start(dir.path(), ONLINE, |_| {});
    let mut d = item(&server.url(), "w.bin", &dir.path().join("out"));
    d.connections = 1;
    let started = Instant::now();
    let id = app.service.enqueue(vec![d])[0].id;
    wait_live(&app, id, 500_000).await;
    app.network.send_replace(OFFLINE);
    wait_status(&app, id, Status::WaitingNetwork).await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    server.set(|c| c.chunk_delay = Duration::ZERO);
    app.network.send_replace(ONLINE);
    let done = wait_status(&app, id, Status::Completed).await;
    let took = u64::try_from(started.elapsed().as_millis()).unwrap();
    assert!(
        done.active_ms > 0 && done.active_ms + 2500 <= took,
        "{} ms of {took} ms",
        done.active_ms
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn delete_modes() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let server = TestServer::start(sample_data(20_000), Config::default()).await;
    let app = start(dir.path(), ONLINE, |_| {});
    let out = dir.path().join("out");
    let saved = app.service.enqueue(
        (0..3)
            .map(|i| item(&server.url(), &format!("d{i}.bin"), &out))
            .collect(),
    );
    let mut files = Vec::new();
    for d in &saved {
        files.push(PathBuf::from(
            wait_status(&app, d.id, Status::Completed).await.file_ref.unwrap(),
        ));
    }
    app.service.delete(&[saved[0].id], DeleteMode::Record).await;
    assert!(app.service.download(saved[0].id).is_none() && files[0].exists());
    app.service.delete(&[saved[1].id], DeleteMode::RecordAndFiles).await;
    assert!(app.service.download(saved[1].id).is_none() && !files[1].exists());
    app.service.delete(&[saved[2].id], DeleteMode::Files).await;
    let kept = app.service.download(saved[2].id).unwrap();
    assert!(!files[2].exists());
    assert_eq!(
        (kept.status, kept.downloaded_bytes, kept.file_ref),
        (Status::Paused, 0, None)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_scheduled_download_waits_for_its_time() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let server = TestServer::start(sample_data(10_000), Config::default()).await;
    let app = start(dir.path(), ONLINE, |_| {});
    let mut d = item(&server.url(), "s.bin", &dir.path().join("out"));
    d.status = Status::Scheduled;
    d.scheduled_at = Some(now_ms() + 1500);
    let id = app.service.enqueue(vec![d])[0].id;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(app.service.download(id).unwrap().status, Status::Scheduled);
    let done = wait_status(&app, id, Status::Completed).await;
    assert!(done.finished_at.unwrap() >= done.scheduled_at.unwrap());
}

#[tokio::test(flavor = "multi_thread")]
async fn checksums_are_verified_when_finishing() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let data = sample_data(30_000);
    let server = TestServer::start(data.clone(), Config::default()).await;
    let app = start(dir.path(), ONLINE, |_| {});
    let out = dir.path().join("out");
    let sha = saganak_service::compute_checksum(&data[..], ChecksumType::Sha256).unwrap();
    let mut good = item(&server.url(), "good.bin", &out);
    good.checksum = Some(Checksum {
        kind: ChecksumType::Sha256,
        expected: sha.to_uppercase(),
        actual: None,
    });
    let mut bad = item(&server.url(), "bad.bin", &out);
    bad.checksum = Some(Checksum {
        kind: ChecksumType::Sha256,
        expected: "00".repeat(32),
        actual: None,
    });
    let saved = app.service.enqueue(vec![good, bad]);
    let good = wait_status(&app, saved[0].id, Status::Completed).await;
    let bad = wait_status(&app, saved[1].id, Status::Completed).await;
    assert_eq!(good.failure, None);
    assert_eq!(good.checksum.unwrap().actual.as_deref(), Some(sha.as_str()));
    assert_eq!(bad.failure.unwrap().kind, ErrorKind::ChecksumMismatch);
}

#[tokio::test(flavor = "multi_thread")]
async fn restart_downloads_again_from_nothing() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let data = sample_data(40_000);
    let server = TestServer::start(data.clone(), Config::default()).await;
    let app = start(dir.path(), ONLINE, |_| {});
    let id = app
        .service
        .enqueue(vec![item(&server.url(), "x.bin", &dir.path().join("out"))])[0]
        .id;
    let first = wait_status(&app, id, Status::Completed).await;
    let before = server.requests().len();
    app.service.restart(&[id]).await;
    let again = wait_for(&app, id, "a second completion", |d| {
        d.status == Status::Completed && d.finished_at != first.finished_at
    })
    .await;
    assert!(server.requests().len() > before);
    assert_eq!(again.file_ref, first.file_ref);
    assert_eq!(std::fs::read(again.file_ref.unwrap()).unwrap(), data);
    assert_eq!(std::fs::read_dir(dir.path().join("out")).unwrap().count(), 1);
}

trait Single<T> {
    fn single(&self) -> &T;
}

impl<T> Single<T> for Vec<T> {
    fn single(&self) -> &T {
        assert_eq!(self.len(), 1);
        &self[0]
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn downloads_of_the_same_name_get_their_own_files() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let data = sample_data(100_000);
    let server = TestServer::start(data.clone(), Config::default()).await;
    let app = start(dir.path(), ONLINE, |s| s.max_concurrent = 4);
    let out = dir.path().join("out");
    let saved = app
        .service
        .enqueue((0..4).map(|_| item(&server.url(), "same.bin", &out)).collect());
    let mut names = BTreeSet::new();
    for d in &saved {
        let done = wait_status(&app, d.id, Status::Completed).await;
        assert_eq!(std::fs::read(done.file_ref.as_ref().unwrap()).unwrap(), data);
        names.insert(done.file_name);
    }
    assert_eq!(names.len(), 4, "{names:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn site_rules_fill_in_what_was_left_at_its_default() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let data = sample_data(50_000);
    let server = TestServer::start(
        data.clone(),
        Config {
            need_referer: true,
            ..Config::default()
        },
    )
    .await;
    let out = dir.path().join("ruled");
    let app = start(dir.path(), ONLINE, |s| {
        s.site_rules = vec![SiteRule {
            connections: Some(3),
            referer: Some("https://player.example/".into()),
            folder: Some(RuleFolder {
                kind: StorageKind::Path,
                dir_ref: out.to_string_lossy().into_owned(),
            }),
            ..SiteRule::new("127.0.0.1")
        }];
    });
    let mut d = Download::new(server.url(), "s.bin", now_ms());
    d.connections = 8;
    let added = app.service.enqueue(vec![d]).remove(0);
    assert_eq!(added.connections, 3);
    assert_eq!(added.options.referer.as_deref(), Some("https://player.example/"));
    let done = wait_status(&app, added.id, Status::Completed).await;
    let file = done.file_ref.unwrap();
    assert!(file.starts_with(&*out.to_string_lossy()), "{file}");
    assert_eq!(std::fs::read(file).unwrap(), data);
    assert!(log_text(&app).await.contains("Site rule for 127.0.0.1 applied"));
}

#[tokio::test(flavor = "multi_thread")]
async fn finished_files_moved_away_are_noticed_and_can_be_found_again() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let data = sample_data(20_000);
    let server = TestServer::start(data.clone(), Config::default()).await;
    let app = start(dir.path(), ONLINE, |_| {});
    let id = app
        .service
        .enqueue(vec![item(&server.url(), "m.bin", &dir.path().join("out"))])[0]
        .id;
    let done = wait_status(&app, id, Status::Completed).await;
    assert!(app.service.missing_files().await.is_empty());

    let old = std::path::PathBuf::from(done.file_ref.unwrap());
    let moved = dir.path().join("elsewhere").join("renamed.bin");
    std::fs::create_dir_all(moved.parent().unwrap()).unwrap();
    std::fs::rename(&old, &moved).unwrap();
    assert!(app.service.missing_files().await.contains(&id));

    assert!(!app.service.relocate(id, &old.to_string_lossy(), None));
    assert!(app.service.relocate(id, &moved.to_string_lossy(), None));
    let found = app.service.download(id).unwrap();
    assert_eq!(found.file_name, "renamed.bin");
    assert_eq!(found.file_ref.as_deref(), Some(&*moved.to_string_lossy()));
    assert!(app.service.missing_files().await.is_empty());
}

pub fn slow_source() -> Config {
    Config {
        chunk_delay: std::time::Duration::from_millis(20),
        ..Config::default()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn extra_sources_serving_the_same_file_share_the_download() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let data = sample_data(4 << 20);
    let main = TestServer::start(data.clone(), slow_source()).await;
    let mirror = TestServer::start(data.clone(), slow_source()).await;
    let mut other = data.clone();
    other[(2 << 20) + 100] ^= 0xff;
    let wrong = TestServer::start(other, slow_source()).await;
    let app = start(dir.path(), ONLINE, |_| {});
    let mut d = item(&main.url(), "s.bin", &dir.path().join("out"));
    d.connections = 4;
    d.mirrors = d.parse_mirrors(&format!("{}\n{} {} not-a-link", mirror.url(), wrong.url(), main.url()));
    assert_eq!(d.mirrors, vec![mirror.url(), wrong.url()]);
    let id = app.service.enqueue(vec![d])[0].id;
    let done = wait_status(&app, id, Status::Completed).await;
    assert_eq!(std::fs::read(done.file_ref.unwrap()).unwrap(), data);
    let log = log_text(&app).await;
    assert!(log.contains("serves the same file"), "{log}");
    assert!(log.contains("not used: its bytes differ"), "{log}");
    assert!(mirror.range_requests() > 1, "the source served parts");
}

#[tokio::test(flavor = "multi_thread")]
async fn sources_change_without_stopping_the_download() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let data = sample_data(16 << 20);
    let main = TestServer::start(
        data.clone(),
        Config {
            chunk_delay: std::time::Duration::from_millis(60),
            ..Config::default()
        },
    )
    .await;
    let limited = TestServer::start(
        data.clone(),
        Config {
            max_concurrent: Some(1),
            ..slow_source()
        },
    )
    .await;
    let app = start(dir.path(), ONLINE, |_| {});
    let mut d = item(&main.url(), "live.bin", &dir.path().join("out"));
    d.connections = 4;
    let id = app.service.enqueue(vec![d])[0].id;
    wait_status(&app, id, Status::Downloading).await;
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    app.service.set_mirrors(id, vec![limited.url()]);
    assert_eq!(app.service.download(id).unwrap().status, Status::Downloading);
    let mut live = app.service.live();
    let served = async {
        loop {
            let found = live
                .borrow_and_update()
                .get(&id)
                .is_some_and(|l| l.sources.len() == 2 && l.sources[1].downloaded > 0);
            if found {
                break;
            }
            live.changed().await.unwrap();
        }
    };
    let waited = tokio::time::timeout(std::time::Duration::from_secs(20), served).await;
    assert!(waited.is_ok(), "{}", log_text(&app).await);
    app.service.set_mirrors(id, Vec::new());
    main.set(|c| c.chunk_delay = Duration::ZERO);
    let done = wait_status(&app, id, Status::Completed).await;
    assert_eq!(std::fs::read(done.file_ref.unwrap()).unwrap(), data);
    let log = log_text(&app).await;
    assert!(!log.contains("Paused"), "{log}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_source_finishes_a_download_whose_link_died() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let data = sample_data(8 << 20);
    let main = TestServer::start(data.clone(), slow_source()).await;
    let mirror = TestServer::start(data.clone(), slow_source()).await;
    let app = start(dir.path(), ONLINE, |_| {});
    let mut d = item(&main.url(), "dead.bin", &dir.path().join("out"));
    d.connections = 4;
    let id = app.service.enqueue(vec![d])[0].id;
    wait_live(&app, id, 1 << 20).await;
    app.service.pause(&[id]);
    wait_status(&app, id, Status::Paused).await;
    main.set(|c| c.status = Some(404));
    app.service.set_mirrors(id, vec![mirror.url()]);
    app.service.resume(&[id]);
    let done = wait_status(&app, id, Status::Completed).await;
    assert_eq!(std::fs::read(done.file_ref.unwrap()).unwrap(), data);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_source_joins_while_the_links_server_is_full() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let data = sample_data(12 << 20);
    let config = Config {
        max_concurrent: Some(2),
        ..slow_source()
    };
    let main = TestServer::start(data.clone(), config).await;
    let mirror = TestServer::start(data.clone(), slow_source()).await;
    let app = start(dir.path(), ONLINE, |_| {});
    let mut d = item(&main.url(), "full.bin", &dir.path().join("out"));
    d.connections = 4;
    let id = app.service.enqueue(vec![d])[0].id;
    wait_live(&app, id, 2 << 20).await;
    app.service.set_mirrors(id, vec![mirror.url()]);
    let joined = async {
        while !log_text(&app).await.contains("serves the same file") {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    let waited = tokio::time::timeout(Duration::from_secs(20), joined).await;
    assert!(waited.is_ok(), "{}", log_text(&app).await);
    for server in [&main, &mirror] {
        server.set(|c| c.chunk_delay = Duration::ZERO);
    }
    let done = wait_status(&app, id, Status::Completed).await;
    assert_eq!(std::fs::read(done.file_ref.unwrap()).unwrap(), data);
    let log = log_text(&app).await;
    assert!(log.contains("serves the same file"), "{log}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_source_on_the_server_a_link_redirects_to_gets_no_cookies() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let data = sample_data(4 << 20);
    let target = TestServer::start(data.clone(), slow_source()).await;
    let config = Config {
        redirect: Some(target.url()),
        ..Config::default()
    };
    let link = TestServer::start(Vec::new(), config).await;
    let app = start(dir.path(), ONLINE, |_| {});
    let mut d = item(&link.url(), "cookies.bin", &dir.path().join("out"));
    d.options.cookies = Some("session=1".into());
    d.mirrors = vec![format!("{}?extra", target.url())];
    let id = app.service.enqueue(vec![d])[0].id;
    let done = wait_status(&app, id, Status::Completed).await;
    assert_eq!(std::fs::read(done.file_ref.unwrap()).unwrap(), data);
    let extra: Vec<_> = target
        .requests()
        .into_iter()
        .filter(|r| r.line.contains("?extra"))
        .collect();
    assert!(!extra.is_empty());
    assert!(extra.iter().all(|r| !r.headers.contains_key("cookie")), "{extra:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_fresh_link_is_matched_to_the_download_it_belongs_to() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let data = sample_data(30_000);
    let server = TestServer::start(
        data.clone(),
        Config {
            status: Some(403),
            ..Config::default()
        },
    )
    .await;
    let app = start(dir.path(), ONLINE, |s| s.auto_retries = 0);
    let old = format!("{}?sig=old", server.url());
    let id = app
        .service
        .enqueue(vec![item(&old, "test file.bin", &dir.path().join("out"))])[0]
        .id;
    wait_status(&app, id, Status::Failed).await;
    let fresh = format!("{}?sig=new", server.url());
    assert_eq!(app.service.expired_match(&fresh).map(|d| d.id), Some(id));
    assert!(app.service.expired_match(&old).is_none());
    server.set(|c| c.status = None);
    assert_eq!(
        app.service.refresh_link(id, &fresh, false).await,
        saganak_service::RefreshResult::Ok
    );
    let done = wait_status(&app, id, Status::Completed).await;
    assert_eq!(std::fs::read(done.file_ref.unwrap()).unwrap(), data);
}

#[tokio::test(flavor = "multi_thread")]
async fn named_queues_run_on_their_own_and_the_end_action_fires_once() {
    use saganak_domain::queues::{Queue, WhenDone};
    let dir = saganak_tempdir::tempdir().unwrap();
    let server = TestServer::start(sample_data(20_000), Config::default()).await;
    let app = start(dir.path(), ONLINE, |s| {
        s.queues = vec![Queue {
            paused: true,
            ..Queue::new("Night")
        }];
    });
    let mut events = app.service.subscribe();
    app.service.set_when_done(WhenDone::Sleep);
    let out = dir.path().join("out");
    let mut night = item(&server.url(), "night.bin", &out);
    night.queue = Some("Night".into());
    let ids: Vec<_> = app
        .service
        .enqueue(vec![night, item(&server.url(), "main.bin", &out)])
        .iter()
        .map(|d| d.id)
        .collect();
    wait_status(&app, ids[1], Status::Completed).await;
    let fired = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            if let Ok(ServiceEvent::AllDone(action)) = events.recv().await {
                return action;
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(
        fired,
        WhenDone::Sleep,
        "a stopped queue's downloads don't hold the end action back"
    );
    assert_eq!(app.service.when_done(), WhenDone::Nothing);
    assert_eq!(app.service.download(ids[0]).unwrap().status, Status::Queued);
    app.service.update_settings(|s| s.queues[0].paused = false);
    wait_status(&app, ids[0], Status::Completed).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_main_and_a_named_queue_run_side_by_side_each_within_its_limit() {
    use saganak_domain::queues::Queue;
    let dir = saganak_tempdir::tempdir().unwrap();
    let server = TestServer::start(
        sample_data(300_000),
        Config {
            chunk_delay: Duration::from_millis(20),
            ..Config::default()
        },
    )
    .await;
    let app = start(dir.path(), ONLINE, |s| {
        s.max_concurrent = 2;
        s.queues = vec![Queue {
            max_concurrent: 2,
            ..Queue::new("Night")
        }];
    });
    let out = dir.path().join("out");
    let mut all: Vec<_> = (0..4)
        .map(|i| item(&server.url(), &format!("m{i}.bin"), &out))
        .collect();
    all.extend((0..4).map(|i| {
        let mut d = item(&server.url(), &format!("n{i}.bin"), &out);
        d.queue = Some("Night".into());
        d
    }));
    let ids: Vec<DownloadId> = app.service.enqueue(all).iter().map(|d| d.id).collect();
    let night = |id: &DownloadId| app.service.download(*id).unwrap().queue.is_some();
    let (mut peak_main, mut peak_night) = (0, 0);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    loop {
        let running: Vec<DownloadId> = app.service.active_ids().borrow().iter().copied().collect();
        let running: Vec<DownloadId> = running
            .into_iter()
            .filter(|id| app.service.download(*id).is_some_and(|d| d.status.is_running()))
            .collect();
        let n = running.iter().filter(|id| night(id)).count();
        peak_night = peak_night.max(n);
        peak_main = peak_main.max(running.len() - n);
        if ids
            .iter()
            .all(|id| app.service.download(*id).unwrap().status == Status::Completed)
        {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline, "the downloads finish");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(
        (peak_main, peak_night),
        (2, 2),
        "both queues run two at a time, side by side"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn renaming_a_queue_keeps_its_downloads_and_deleting_it_frees_them() {
    use saganak_domain::queues::Queue;
    let dir = saganak_tempdir::tempdir().unwrap();
    let server = TestServer::start(sample_data(20_000), Config::default()).await;
    let app = start(dir.path(), ONLINE, |s| {
        s.queues = vec![Queue {
            paused: true,
            ..Queue::new("Night")
        }];
        s.default_queue = Some("Night".into());
    });
    let out = dir.path().join("out");
    let mut night = item(&server.url(), "night.bin", &out);
    night.queue = Some("Night".into());
    let id = app.service.enqueue(vec![night])[0].id;
    app.service.rename_queue("Night", " Late ");
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let d = app.service.download(id).unwrap();
    assert_eq!(d.queue.as_deref(), Some("Late"));
    assert_eq!(d.status, Status::Queued, "the renamed queue is still stopped");
    assert_eq!(app.service.settings().queues[0].name, "Late");
    assert_eq!(app.service.settings().default_queue.as_deref(), Some("Late"));
    app.service.delete_queue("Late");
    wait_status(&app, id, Status::Completed).await;
    assert_eq!(app.service.settings().queues, Vec::new());
    assert_eq!(app.service.settings().default_queue, None);
    assert_eq!(app.service.download(id).unwrap().queue, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_download_can_get_a_folder_named_after_it() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let data = sample_data(10_000);
    let server = TestServer::start(data.clone(), Config::default()).await;
    let app = start(dir.path(), ONLINE, |_| {});
    let out = dir.path().join("out");
    let mut d = item(&server.url(), "Some Show 01.mkv", &out);
    d.storage.own_folder = true;
    let id = app.service.enqueue(vec![d])[0].id;
    let done = wait_status(&app, id, Status::Completed).await;
    assert_eq!(
        std::path::PathBuf::from(done.file_ref.unwrap()),
        out.join("test file").join("test file.bin"),
        "the folder follows the name the server gave"
    );
    app.service.delete(&[id], DeleteMode::RecordAndFiles).await;
    assert!(!out.join("test file").exists());
    assert!(out.exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_backup_carries_settings_and_the_list_to_another_install() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let server = TestServer::start(sample_data(10_000), Config::default()).await;
    let app = start(dir.path(), ONLINE, |s| s.max_concurrent = 7);
    let out = dir.path().join("out");
    let done = app.service.enqueue(vec![item(&server.url(), "done.bin", &out)])[0].id;
    wait_status(&app, done, Status::Completed).await;
    let mut waiting = item(&format!("{}?w", server.url()), "waiting.bin", &out);
    waiting.status = Status::Paused;
    waiting.queue = Some("Night".into());
    app.service.enqueue(vec![waiting]);
    let text = app.service.export_backup(true, true, true);

    let other_dir = saganak_tempdir::tempdir().unwrap();
    let other = start(other_dir.path(), ONLINE, |_| {});
    assert!(other.service.import_backup("{\"hello\":1}", true, true, true).is_err());
    assert_eq!(other.service.import_backup(&text, true, true, true).unwrap(), 2);
    let (here, there) = (report(&app), report(&other));
    assert_eq!((here.bytes, here.all_time_files), (10_000, 1));
    assert_eq!((there.bytes, there.all_time_files), (10_000, 1));
    assert_eq!(other.service.settings().max_concurrent, 7);
    let list = other.service.downloads();
    let finished = list.iter().find(|d| d.file_name == "test file.bin").unwrap();
    assert_eq!(finished.status, Status::Completed);
    assert!(finished.file_ref.is_some());
    let paused = list.iter().find(|d| d.file_name == "waiting.bin").unwrap();
    assert_eq!(paused.status, Status::Paused);
    assert_eq!(paused.queue.as_deref(), Some("Night"));
    assert_eq!(
        other.service.import_backup(&text, false, true, true).unwrap(),
        0,
        "nothing is added twice"
    );
    let older = app.service.export_backup(false, true, false);
    assert!(!older.contains("\"stats\""), "{older}");
    other.service.import_backup(&older, true, true, true).unwrap();
    let again = report(&other);
    assert_eq!((again.bytes, again.all_time_files), (10_000, 1));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_backup_leaves_the_pairing_code_alone() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = start(dir.path(), ONLINE, |s| {
        s.remote_control = true;
        s.remote_code = "482913".into();
        s.accept_requests = true;
        s.accept_files = true;
        s.local_send_limit = 5000;
    });
    let text = app.service.export_backup(true, false, true);
    assert!(!text.contains("482913"), "{text}");

    let other_dir = saganak_tempdir::tempdir().unwrap();
    let other = start(other_dir.path(), ONLINE, |s| {
        s.receive_links = true;
        s.remote_code = "111222".into();
    });
    let older = text.replace(r#""remote_code":"""#, r#""remote_code":"482913""#);
    assert_ne!(older, text);
    for backup in [&text, &older] {
        other.service.import_backup(backup, true, false, false).unwrap();
        let s = other.service.settings();
        assert!(s.receive_links && !s.remote_control && !s.accept_requests && !s.accept_files);
        assert_eq!(s.local_send_limit, 5000);
        assert_eq!(s.remote_code, "111222");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_backup_leaves_the_update_channel_alone() {
    let mut kept = Vec::new();
    for (from, here) in [
        (UpdateChannel::Latest, UpdateChannel::Release),
        (UpdateChannel::Release, UpdateChannel::Latest),
    ] {
        let dir = saganak_tempdir::tempdir().unwrap();
        let app = start(dir.path(), ONLINE, |s| {
            s.update_channel = from;
            s.max_concurrent = 7;
        });
        let text = app.service.export_backup(true, false, false);
        let other_dir = saganak_tempdir::tempdir().unwrap();
        let other = start(other_dir.path(), ONLINE, |s| s.update_channel = here);
        other.service.import_backup(&text, true, false, false).unwrap();
        let s = other.service.settings();
        kept.push((s.update_channel, s.max_concurrent));
    }
    assert_eq!(kept, [(UpdateChannel::Release, 7), (UpdateChannel::Latest, 7)]);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_update_installer_is_saved_whole() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let data = sample_data(50_000);
    let server = TestServer::start(data.clone(), Config::default()).await;
    let app = start(dir.path(), ONLINE, |_| {});
    let release = saganak_service::Release {
        version: "9.9.9".into(),
        page: String::new(),
        asset_name: "Saganak 9.9.9.exe".into(),
        asset_url: server.url(),
        size: 0,
        sha256: None,
        build: None,
    };
    let seen = std::sync::atomic::AtomicU64::new(0);
    let path = app
        .service
        .download_update(&release, dir.path(), |done, _| {
            seen.store(done, std::sync::atomic::Ordering::Relaxed);
        })
        .await
        .unwrap();
    assert_eq!(path.file_name().unwrap(), "Saganak_9.9.9.exe");
    assert_eq!(std::fs::read(&path).unwrap(), data);
    assert_eq!(seen.into_inner(), 50_000);
}

/// "Saganak-Setup-9.9.9.exe" at the server's `/app.exe`, said to be `size` long with the sum `sha256`.
fn installer_release(server: &FileServer, size: usize, sha256: String) -> saganak_service::Release {
    saganak_service::Release {
        version: "9.9.9".into(),
        page: String::new(),
        asset_name: "Saganak-Setup-9.9.9.exe".into(),
        asset_url: format!("{}/app.exe", server.base()),
        size: size as u64,
        sha256: Some(sha256),
        build: None,
    }
}

fn installed(build: Option<u32>) -> Installed {
    Installed {
        version: "0.8.0".into(),
        build,
        reference: "v0.8.0".into(),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn our_addresses_are_read_from_pages_that_say_them() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let server = FileServer::start().await;
    server.put("/four", "203.0.113.7\n");
    server.put("/six", "2001:db8::7\n");
    server.put("/other", "<html>Sign in</html>");
    let app = start(dir.path(), ONLINE, |_| {});
    for (pages, known) in [
        (["six", "four"], "203.0.113.7 2001:db8::7"),
        (["four", "four"], "203.0.113.7"),
        (["other", "six"], "2001:db8::7"),
        (["other", "gone"], ""),
    ] {
        let [one, two] = pages.map(|page| format!("{}/{page}", server.base()));
        let ips = app.service.external_ips_at([&one, &two]).await;
        let ips: Vec<String> = ips.iter().map(ToString::to_string).collect();
        assert_eq!(ips.join(" "), known, "{pages:?}");
    }
}

fn update_sources(server: &FileServer) -> UpdateSources {
    UpdateSources {
        releases: format!("{}/releases", server.base()),
        latest_build: format!("{}/latest", server.base()),
        newest_page: format!("{}/newest", server.base()),
    }
}

/// Publishes build 110 with `data` as its installer, and no newer release.
fn publish_build(server: &FileServer, data: &[u8]) {
    let sum = saganak_service::compute_checksum(data, ChecksumType::Sha256).unwrap();
    let (size, commit) = (data.len(), "0123456789".repeat(4));
    let json = format!(
        r#"{{"format":1,"version":"0.8.0","number":110,"commit":"{commit}","files":[
        {{"name":"Saganak-Setup-dev-0123456.exe","arch":"universal","size":{size},"sha256":"{sum}"}}]}}"#
    );
    server.put("/releases", "[]");
    server.put("/latest/windows.json", json);
    server.put("/latest/Saganak-Setup-dev-0123456.exe", data);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_latest_build_is_offered_and_saved() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let data = sample_data(50_000);
    let server = FileServer::start().await;
    publish_build(&server, &data);
    let app = start(dir.path(), ONLINE, |s| s.update_channel = UpdateChannel::Latest);
    let sources = update_sources(&server);
    let same = app
        .service
        .check_update_at(&sources, &installed(Some(110)), ".exe")
        .await
        .unwrap();
    assert_eq!(same, UpdateAnswer::default(), "the build that is running");
    let found = app
        .service
        .check_update_at(&sources, &installed(Some(100)), ".exe")
        .await
        .unwrap();
    assert_eq!(found.note, None);
    let offer = found.offer.unwrap();
    assert_eq!(offer.build.as_ref().map(|b| b.number), Some(110));
    let updates = dir.path().join("updates");
    let path = app.service.download_update(&offer, &updates, |_, _| {}).await.unwrap();
    assert_eq!(std::fs::read(path).unwrap(), data);
    assert_eq!(
        names_in(&updates),
        BTreeSet::from(["Saganak-Setup-dev-0123456.exe".to_owned()])
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn builds_are_asked_for_only_on_their_channel() {
    let server = FileServer::start().await;
    publish_build(&server, b"installer");
    let mut seen = Vec::new();
    for (channel, build) in [
        (UpdateChannel::Release, Some(100)),
        (UpdateChannel::Latest, None),
        (UpdateChannel::Latest, Some(100)),
    ] {
        let dir = saganak_tempdir::tempdir().unwrap();
        let app = start(dir.path(), ONLINE, |s| s.update_channel = channel);
        server.reset_hits();
        let found = app
            .service
            .check_update_at(&update_sources(&server), &installed(build), ".exe")
            .await
            .unwrap();
        seen.push((server.hits(), found.offer.is_some(), found.note));
    }
    assert_eq!(
        seen,
        [
            (1, false, None),
            (1, false, Some(UpdateNote::Unnumbered)),
            (2, true, None)
        ],
        "requests, an offer, the note"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_missing_latest_build_is_no_fault() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let server = FileServer::start().await;
    let app = start(dir.path(), ONLINE, |s| s.update_channel = UpdateChannel::Latest);
    let sources = update_sources(&server);
    let here = installed(Some(100));
    let mut seen = Vec::new();
    for releases in [
        "[]",
        r#"[{"tag_name":"v0.9.0","assets":[{"name":"Saganak-Setup-0.9.0.exe","browser_download_url":"m"}]}]"#,
    ] {
        server.put("/releases", releases);
        let found = app.service.check_update_at(&sources, &here, ".exe").await.unwrap();
        seen.push((found.offer.map(|r| r.version), found.note));
    }
    let note = Some(UpdateNote::NoBuild);
    assert_eq!(seen, [(None, note), (Some("0.9.0".to_owned()), note)]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_check_says_why() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let server = FileServer::start().await;
    publish_build(&server, b"installer");
    let app = start(dir.path(), ONLINE, |s| s.update_channel = UpdateChannel::Latest);
    let sources = update_sources(&server);
    let here = installed(Some(100));
    let mut offer = app
        .service
        .check_update_at(&sources, &here, ".exe")
        .await
        .unwrap()
        .offer
        .unwrap();
    offer.asset_url = format!("{}/latest/gone.exe", server.base());
    let updates = dir.path().join("updates");
    let gone = app.service.download_update(&offer, &updates, |_, _| {}).await;
    server.put("/latest/windows.json", "{}");
    let unreadable = app.service.check_update_at(&sources, &here, ".exe").await;
    server.route("/releases", |_, _| Reply::status(403));
    let limited = app.service.check_update_at(&sources, &here, ".exe").await;
    let texts = saganak_i18n::texts();
    assert_eq!(
        [
            gone.unwrap_err().to_string(),
            unreadable.unwrap_err().to_string(),
            limited.unwrap_err().to_string()
        ],
        ["update_replaced", "update_unreadable", "update_rate_limited"].map(|key| texts.get(key, &[]))
    );
    assert!(names_in(&updates).is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_used_up_limit_leaves_the_releases_page() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let server = FileServer::start().await;
    server.route("/api", |_, _| Reply::status(403));
    let app = start(dir.path(), ONLINE, |_| {});
    let mut sources = update_sources(&server);
    sources.releases = format!("{}/api", server.base());
    let mut seen = Vec::new();
    for page in [
        "/releases/tag/v0.8.0",
        "/releases/tag/v0.9.0",
        "/releases/tag/ext-v0.9.0",
    ] {
        server.put(page, "page");
        sources.newest_page = format!("{}{page}", server.base());
        let found = app.service.check_update_at(&sources, &installed(None), ".dmg").await;
        assert!(found.iter().all(|a| a.notes.is_empty()));
        seen.push(found.map(|a| a.offer.map(|r| r.asset_url)).map_err(|e| e.to_string()));
    }
    assert_eq!(
        seen,
        [
            Ok(None),
            Ok(Some(format!(
                "{}/releases/download/v0.9.0/Saganak-0.9.0.dmg",
                server.base()
            ))),
            Err(saganak_i18n::texts().get("update_rate_limited", &[]))
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_notes_of_missed_releases_come_with_the_offer() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let server = FileServer::start().await;
    server.put(
        "/releases",
        r#"[
        {"tag_name":"v0.10.0","body":"Ten","assets":[{"name":"Saganak-0.10.0.apk","browser_download_url":"a"}]},
        {"tag_name":"v0.9.0","body":"Nine","assets":[{"name":"Saganak-Setup-0.9.0.exe","browser_download_url":"m"}]},
        {"tag_name":"v0.8.1","body":"Fixes","assets":[{"name":"Saganak-Setup-0.8.1.exe","browser_download_url":"m"}]},
        {"tag_name":"v0.8.0","body":"Installed"}]"#,
    );
    let app = start(dir.path(), ONLINE, |_| {});
    let sources = update_sources(&server);
    let found = app
        .service
        .check_update_at(&sources, &installed(None), ".exe")
        .await
        .unwrap();
    assert_eq!(found.offer.map(|r| r.version).as_deref(), Some("0.9.0"));
    let versions: Vec<&str> = found.notes.iter().map(|n| n.version.as_str()).collect();
    assert_eq!(versions, ["0.9.0", "0.8.1"]);
    assert_eq!(found.notes[1].blocks, saganak_service::read_notes("Fixes"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_latest_build_comes_with_its_changes() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let server = FileServer::start().await;
    publish_build(&server, b"installer");
    let app = start(dir.path(), ONLINE, |s| s.update_channel = UpdateChannel::Latest);
    let sources = update_sources(&server);
    let here = installed(Some(100));
    let bare = app.service.check_update_at(&sources, &here, ".exe").await.unwrap();
    assert_eq!((bare.notes, bare.changes), (Vec::new(), None));
    let (commit, sum) = ("0123456789".repeat(4), "ab".repeat(32));
    let json = format!(
        r#"{{"format":1,"version":"0.8.0","number":110,"commit":"{commit}",
        "changes":{{"since":0,"released":90,"list":[
            {{"number":108,"title":"Add *this*"}},{{"number":101,"title":"Fix that"}},{{"number":100,"title":"Old"}}]}},
        "files":[{{"name":"a.exe","arch":"universal","size":9,"sha256":"{sum}"}}]}}"#
    );
    server.put("/latest/windows.json", json);
    let found = app.service.check_update_at(&sources, &here, ".exe").await.unwrap();
    assert_eq!(found.changes, Some(2));
    assert_eq!(found.notes.len(), 1);
    assert_eq!(found.notes[0].version, "0123456");
    let titles: Vec<&str> = found.notes[0].blocks.iter().map(|b| b.runs[0].text.as_str()).collect();
    assert_eq!(titles, ["Add *this*", "Fix that"]);
}

/// The name of the offer and whether it is ignored.
async fn offered(app: &App, sources: &UpdateSources, build: Option<u32>, extension: &str) -> (Option<String>, bool) {
    let here = installed(build);
    let found = app.service.check_update_at(sources, &here, extension).await.unwrap();
    (found.offer.map(|o| o.id()), found.ignored)
}

#[tokio::test(flavor = "multi_thread")]
async fn an_ignored_release_stays_ignored_until_the_next_one() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let server = FileServer::start().await;
    let list = |version: &str| {
        format!(
            r#"[{{"tag_name":"v{version}","assets":[{{"name":"Saganak-{version}.dmg","browser_download_url":"m"}}]}}]"#
        )
    };
    server.put("/releases", list("0.9.0"));
    server.put("/releases/tag/v0.9.0", "page");
    server.route("/api", |_, _| Reply::status(403));
    let sources = update_sources(&server);
    let limited = UpdateSources {
        releases: format!("{}/api", server.base()),
        newest_page: format!("{}/releases/tag/v0.9.0", server.base()),
        ..update_sources(&server)
    };
    let first = start(dir.path(), ONLINE, |_| {});
    let before = offered(&first, &sources, None, ".dmg").await;
    first.service.ignore_update("v0.9.0");
    let after = offered(&first, &sources, None, ".dmg").await;
    first.service.shutdown().await;
    drop(first);

    let second = start(dir.path(), ONLINE, |_| {});
    let restarted = offered(&second, &sources, None, ".dmg").await;
    let by_page = offered(&second, &limited, None, ".dmg").await;
    server.put("/releases", list("0.10.0"));
    let newer = offered(&second, &sources, None, ".dmg").await;
    let nine = Some("v0.9.0".to_owned());
    assert_eq!(
        [before, after, restarted, by_page, newer],
        [
            (nine.clone(), false),
            (nine.clone(), true),
            (nine.clone(), true),
            (nine, true),
            (Some("v0.10.0".to_owned()), false)
        ],
        "before, ignored, after a restart, by the page's address, the next release"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_ignored_build_stays_ignored_until_the_next_one() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let server = FileServer::start().await;
    let build = |commit: &str| {
        let sum = "ab".repeat(32);
        format!(
            r#"{{"format":1,"version":"0.8.0","number":110,"commit":"{commit}",
            "files":[{{"name":"a.exe","arch":"universal","size":9,"sha256":"{sum}"}}]}}"#
        )
    };
    let [one, two] = ["0123456789", "9876543210"].map(|c| c.repeat(4));
    server.put("/releases", "[]");
    server.put("/latest/windows.json", build(&one));
    let app = start(dir.path(), ONLINE, |s| s.update_channel = UpdateChannel::Latest);
    let sources = update_sources(&server);
    app.service.ignore_update(&format!("build:{one}"));
    let ignored = offered(&app, &sources, Some(100), ".exe").await;
    server.put("/latest/windows.json", build(&two));
    let next = offered(&app, &sources, Some(100), ".exe").await;
    assert_eq!(
        [ignored, next],
        [
            (Some(format!("build:{one}")), true),
            (Some(format!("build:{two}")), false)
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_update_installer_that_is_there_is_not_fetched_again() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let data = sample_data(50_000);
    let sum = saganak_service::compute_checksum(&data[..], ChecksumType::Sha256).unwrap();
    let server = FileServer::start().await;
    server.put("/app.exe", data.clone());
    let app = start(dir.path(), ONLINE, |_| {});
    let updates = dir.path().join("updates");
    let known = installer_release(&server, data.len(), sum);
    let unknown = saganak_service::Release {
        sha256: None,
        ..known.clone()
    };
    let path = app.service.download_update(&known, &updates, |_, _| {}).await.unwrap();
    let mut damaged = data.clone();
    damaged[100] ^= 1;
    let mut hits = Vec::new();
    for (release, there) in [(&known, &data), (&known, &damaged), (&unknown, &data)] {
        std::fs::write(&path, there).unwrap();
        server.reset_hits();
        let again = app.service.download_update(release, &updates, |_, _| {}).await.unwrap();
        assert_eq!(again, path);
        assert_eq!(std::fs::read(&path).unwrap(), data);
        hits.push(server.hits());
    }
    assert_eq!(hits, [0, 1, 1], "whole, damaged, without a sum to compare");
}

fn names_in(dir: &Path) -> BTreeSet<String> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn an_update_installer_with_the_right_sum_is_kept() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let data = sample_data(50_000);
    let sum = saganak_service::compute_checksum(&data[..], ChecksumType::Sha256).unwrap();
    let server = FileServer::start().await;
    server.put("/app.exe", data.clone());
    let app = start(dir.path(), ONLINE, |_| {});
    let updates = dir.path().join("updates");
    std::fs::create_dir(&updates).unwrap();
    for name in ["Saganak-old.exe", "Saganak-old.part", "other.txt"] {
        std::fs::write(updates.join(name), "old").unwrap();
    }
    let release = installer_release(&server, data.len(), sum);
    let path = app
        .service
        .download_update(&release, &updates, |_, _| {})
        .await
        .unwrap();
    assert_eq!(std::fs::read(path).unwrap(), data);
    let kept = BTreeSet::from(["Saganak-Setup-9.9.9.exe", "other.txt"].map(String::from));
    assert_eq!(names_in(&updates), kept);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_damaged_update_installer_is_thrown_away() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let data = sample_data(50_000);
    let sum = saganak_service::compute_checksum(&data[..], ChecksumType::Sha256).unwrap();
    let server = FileServer::start().await;
    server.put("/app.exe", data.clone());
    let app = start(dir.path(), ONLINE, |_| {});
    let updates = dir.path().join("updates");
    let mut faults = Vec::new();
    for (what, size, sum) in [
        ("another sum", data.len(), "0".repeat(64)),
        ("a longer file", data.len() - 1, sum.clone()),
        ("a shorter file", data.len() + 1, sum),
    ] {
        let release = installer_release(&server, size, sum);
        match app.service.download_update(&release, &updates, |_, _| {}).await {
            Err(DownloadError::Unknown(_)) => {}
            other => faults.push(format!("{what}: {other:?}")),
        }
        let left = names_in(&updates);
        if !left.is_empty() {
            faults.push(format!("{what} left {left:?}"));
        }
    }
    assert!(faults.is_empty(), "{faults:#?}");
}

fn run_ffmpeg(ffmpeg: &Path, dir: &Path, args: &[&str]) {
    let status = std::process::Command::new(ffmpeg)
        .current_dir(dir)
        .args(args)
        .status()
        .unwrap();
    assert!(status.success(), "ffmpeg {args:?}");
}

/// What ffmpeg says about `file`: its stream lines and its length in seconds.
fn describe(ffmpeg: &Path, file: &Path) -> (String, f64) {
    let out = std::process::Command::new(ffmpeg)
        .arg("-hide_banner")
        .arg("-i")
        .arg(file)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stderr).into_owned();
    let at = text.find("Duration: ").unwrap() + 10;
    let parts: Vec<f64> = text[at..at + 11].split(':').map(|p| p.parse().unwrap()).collect();
    (text, parts[0] * 3600.0 + parts[1] * 60.0 + parts[2])
}

/// Runs only where a full ffmpeg is installed.
#[tokio::test(flavor = "multi_thread")]
async fn output_settings_cut_streams_and_convert_files() {
    let Some(ffmpeg) = saganak_media::find(None) else {
        return;
    };
    let encoders = saganak_media::Encoders::of(&ffmpeg).await;
    if !encoders.mp3 || !encoders.h264 {
        return;
    }
    let dir = saganak_tempdir::tempdir().unwrap();
    let media = dir.path().join("media");
    std::fs::create_dir_all(&media).unwrap();
    run_ffmpeg(
        &ffmpeg,
        &media,
        &[
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=12:size=320x240:rate=25",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=12",
            "-c:v",
            "libx264",
            "-g",
            "25",
            "-c:a",
            "aac",
            "-shortest",
            "-f",
            "hls",
            "-hls_time",
            "2",
            "-hls_list_size",
            "0",
            "-hls_segment_filename",
            "seg%d.ts",
            "list.m3u8",
        ],
    );
    run_ffmpeg(
        &ffmpeg,
        &media,
        &[
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=6:size=160x120:rate=25",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=330:duration=6",
            "-c:v",
            "libx264",
            "-c:a",
            "aac",
            "-shortest",
            "clip.mp4",
        ],
    );
    let server = FileServer::start().await;
    for entry in std::fs::read_dir(&media).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        server.put(&format!("/m/{name}"), std::fs::read(&path).unwrap());
    }
    let out = dir.path().join("out");
    let app = start_with(dir.path(), ONLINE, Some(ffmpeg.clone()), |_| {});

    let mut part = item(&format!("{}/m/list.m3u8", server.base()), "Part.mp4", &out);
    part.output.clip = Some(Clip {
        start_ms: 3_000,
        end_ms: 7_000,
        precise: false,
    });
    let mut song = item(&format!("{}/m/clip.mp4", server.base()), "Song.mp4", &out);
    song.output.container = Some(Container::Mp3);
    song.output.audio_bitrate = Some(128);
    song.file_name = song.output.file_name(&song.file_name);
    let ids: Vec<DownloadId> = app.service.enqueue(vec![part, song]).iter().map(|d| d.id).collect();

    let part = wait_status(&app, ids[0], Status::Completed).await;
    let (text, length) = describe(&ffmpeg, Path::new(part.file_ref.as_deref().unwrap()));
    assert!(text.contains("Video: h264") && text.contains("Audio: aac"), "{text}");
    assert!((length - 4.0).abs() < 1.2, "a 4-second part, got {length}");

    let song = wait_status(&app, ids[1], Status::Completed).await;
    let file = PathBuf::from(song.file_ref.unwrap());
    assert_eq!(file.extension().unwrap(), "mp3");
    let (text, length) = describe(&ffmpeg, &file);
    assert!(text.contains("Audio: mp3") && !text.contains("Video:"), "{text}");
    assert!((length - 6.0).abs() < 0.5, "{length}");
    assert!(log_text(&app).await.contains("MP3"));
}

#[tokio::test(flavor = "multi_thread")]
async fn offers_only_what_ffmpeg_can_make() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = start(dir.path(), ONLINE, |_| {});
    assert!(app.service.output_containers().await.is_empty(), "no ffmpeg");

    let Some(ffmpeg) = saganak_media::find(None) else {
        return;
    };
    let encoders = saganak_media::Encoders::of(&ffmpeg).await;
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = start_with(dir.path(), ONLINE, Some(ffmpeg), |_| {});
    let offered = app.service.output_containers().await;
    assert!(offered.contains(&Container::Mp4) && offered.contains(&Container::M4a));
    assert_eq!(offered.contains(&Container::Mp3), encoders.mp3);
    assert_eq!(offered.contains(&Container::Opus), encoders.opus);
    assert_eq!(offered.contains(&Container::Flac), encoders.flac);
}

/// Runs only where an ffmpeg with Opus and AAC is installed.
#[tokio::test(flavor = "multi_thread")]
async fn opus_sound_becomes_an_m4a() {
    let Some(ffmpeg) = saganak_media::find(None) else {
        return;
    };
    let encoders = saganak_media::Encoders::of(&ffmpeg).await;
    if !encoders.opus || !encoders.aac {
        return;
    }
    let dir = saganak_tempdir::tempdir().unwrap();
    let media = dir.path().join("media");
    std::fs::create_dir_all(&media).unwrap();
    run_ffmpeg(
        &ffmpeg,
        &media,
        &[
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=6",
            "-c:a",
            "libopus",
            "song.webm",
        ],
    );
    let server = FileServer::start().await;
    server.put("/m/song.webm", std::fs::read(media.join("song.webm")).unwrap());
    let app = start_with(dir.path(), ONLINE, Some(ffmpeg.clone()), |_| {});

    let mut song = item(
        &format!("{}/m/song.webm", server.base()),
        "Song.webm",
        &dir.path().join("out"),
    );
    song.output.container = Some(Container::M4a);
    song.file_name = song.output.file_name(&song.file_name);
    let id = app.service.enqueue(vec![song])[0].id;

    let song = wait_status(&app, id, Status::Completed).await;
    let file = PathBuf::from(song.file_ref.unwrap());
    assert_eq!(file.extension().unwrap(), "m4a");
    let (text, length) = describe(&ffmpeg, &file);
    assert!(text.contains("Audio: aac"), "{text}");
    assert!((length - 6.0).abs() < 0.5, "{length}");
}

#[tokio::test(flavor = "multi_thread")]
async fn undoes_compressed_replies_but_keeps_archives() {
    use std::io::Write;
    let dir = saganak_tempdir::tempdir().unwrap();
    let plain: Vec<u8> = (0..300_000u32).flat_map(|i| (i % 97).to_le_bytes()).collect();
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    gz.write_all(&plain).unwrap();
    let packed = gz.finish().unwrap();
    let zst = zstd::encode_all(plain.as_slice(), 3).unwrap();
    let server = FileServer::start().await;
    server.put("/data.json", packed.clone());
    server.put("/data.tar.gz", packed.clone());
    server.put("/log.txt", zst);
    server.route("/", |path, file| {
        let encoding = if path.contains(".txt") { "zstd" } else { "gzip" };
        file.map_or_else(
            || Reply::status(404),
            |body| Reply {
                encoding: Some(encoding),
                ..Reply::ok(body)
            },
        )
    });
    let out = dir.path().join("out");
    let app = start(dir.path(), ONLINE, |_| {});
    let base = server.base();
    let ids: Vec<DownloadId> = app
        .service
        .enqueue(vec![
            item(&format!("{base}/data.json"), "data.json", &out),
            item(&format!("{base}/data.tar.gz"), "data.tar.gz", &out),
            item(&format!("{base}/log.txt"), "log.txt", &out),
        ])
        .iter()
        .map(|d| d.id)
        .collect();
    for id in &ids {
        wait_status(&app, *id, Status::Completed).await;
    }
    let got = std::fs::read(out.join("data.json")).unwrap();
    assert_eq!(
        got.len(),
        plain.len(),
        "gzip undone (packed {}) log: {}",
        packed.len(),
        log_text(&app).await
    );
    assert_eq!(got, plain, "gzip undone");
    assert_eq!(std::fs::read(out.join("data.tar.gz")).unwrap(), packed, "archive kept");
    assert_eq!(std::fs::read(out.join("log.txt")).unwrap(), plain, "zstd undone");
}

#[tokio::test(flavor = "multi_thread")]
async fn downloads_an_ftp_link() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let data = sample_data(1_500_000);
    let server = saganak_testkit::FtpServer::start("/pub/disk.img", data.clone(), None, Duration::ZERO).await;
    let out = dir.path().join("out");
    let app = start(dir.path(), ONLINE, |_| {});
    let id = app
        .service
        .enqueue(vec![item(&server.url("/pub/disk.img"), "disk.img", &out)])[0]
        .id;
    let done = wait_status(&app, id, Status::Completed).await;
    assert_eq!(done.total_bytes, Some(1_500_000));
    assert_eq!(std::fs::read(out.join("disk.img")).unwrap(), data);
}

/// A ZIP with each `(name, data, deflate)` entry.
pub fn make_zip(entries: &[(&str, &[u8], bool)]) -> Vec<u8> {
    use std::io::Write;
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, data, deflate) in entries {
        let packed = if *deflate {
            let mut e = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
            e.write_all(data).unwrap();
            e.finish().unwrap()
        } else {
            data.to_vec()
        };
        let crc = crc32fast::hash(data);
        let method: u16 = if *deflate { 8 } else { 0 };
        let offset = u32::try_from(out.len()).unwrap();
        let sizes = |v: &mut Vec<u8>| {
            v.extend(crc.to_le_bytes());
            v.extend(u32::try_from(packed.len()).unwrap().to_le_bytes());
            v.extend(u32::try_from(data.len()).unwrap().to_le_bytes());
        };
        let name_len = u16::try_from(name.len()).unwrap();
        out.extend(0x0403_4b50u32.to_le_bytes());
        out.extend([20, 0, 0, 8]);
        out.extend(method.to_le_bytes());
        out.extend([0, 0, 0, 0]);
        sizes(&mut out);
        out.extend(name_len.to_le_bytes());
        out.extend([3, 0]);
        out.extend(name.as_bytes());
        out.extend([0, 0, 0]);
        out.extend(&packed);
        central.extend(0x0201_4b50u32.to_le_bytes());
        central.extend([20, 0, 20, 0, 0, 8]);
        central.extend(method.to_le_bytes());
        central.extend([0, 0, 0, 0]);
        sizes(&mut central);
        central.extend(name_len.to_le_bytes());
        central.extend([0u8; 12]);
        central.extend(offset.to_le_bytes());
        central.extend(name.as_bytes());
    }
    let cd_offset = u32::try_from(out.len()).unwrap();
    let count = u16::try_from(entries.len()).unwrap();
    out.extend(&central);
    out.extend(0x0605_4b50u32.to_le_bytes());
    out.extend([0, 0, 0, 0]);
    out.extend(count.to_le_bytes());
    out.extend(count.to_le_bytes());
    out.extend(u32::try_from(central.len()).unwrap().to_le_bytes());
    out.extend(cd_offset.to_le_bytes());
    out.extend([0, 0]);
    out
}

#[tokio::test(flavor = "multi_thread")]
async fn lists_a_zip_and_unpacks_only_the_chosen_files() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let big = sample_data(400_000);
    let text = b"hello from inside the archive".repeat(500);
    let archive = make_zip(&[
        ("readme.txt", &text, true),
        ("data/big.mp4", &big, false),
        ("data/skip.bin", &sample_data(300_000), true),
        ("../evil.txt", b"no", false),
    ]);
    let server = FileServer::start().await;
    server.put("/pack.zip", archive.clone());
    let url = format!("{}/pack.zip", server.base());
    let out = dir.path().join("out");
    let app = start(dir.path(), ONLINE, |_| {});
    let entries = app.service.list_zip(&url, &RequestOptions::default()).await.unwrap();
    let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["readme.txt", "data/big.mp4", "data/skip.bin", "../evil.txt"]);
    assert_eq!(entries[1].size, 400_000);
    server.reset_hits();
    let mut d = item(&url, "pack.zip", &out);
    d.zip_pick = vec!["readme.txt".into(), "data/big.mp4".into(), "../evil.txt".into()];
    let id = app.service.enqueue(vec![d])[0].id;
    let done = wait_status(&app, id, Status::Completed).await;
    assert_eq!(done.file_name, "pack");
    assert_eq!(std::fs::read(out.join("pack").join("readme.txt")).unwrap(), text);
    assert_eq!(
        std::fs::read(out.join("pack").join("data").join("big.mp4")).unwrap(),
        big
    );
    assert!(!out.join("pack").join("data").join("skip.bin").exists());
    assert!(!out.join("evil.txt").exists() && !dir.path().join("evil.txt").exists());
    assert!(log_text(&app).await.contains("its path leads outside"));
    app.service.shutdown().await;
    assert_eq!(report(&app).categories[0].category, "VIDEO");
}

#[tokio::test(flavor = "multi_thread")]
async fn records_a_live_broadcast_until_paused_and_keeps_it() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let server = FileServer::start().await;
    let reads = Arc::new(std::sync::atomic::AtomicU64::new(0));
    server.route("/live/", move |path, _| {
        if std::path::Path::new(path).extension().is_some_and(|e| e == "m3u8") {
            let first = reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
            let mut text = format!("#EXTM3U\n#EXT-X-TARGETDURATION:1\n#EXT-X-MEDIA-SEQUENCE:{first}\n");
            for n in first..first + 4 {
                text += &format!("#EXTINF:1.0,\nseg{n}.ts\n");
            }
            return Reply::ok(text.into_bytes());
        }
        let n = path.trim_start_matches("/live/seg").trim_end_matches(".ts");
        Reply::ok(format!("<{n}>").into_bytes())
    });
    let out = dir.path().join("out");
    let app = start(dir.path(), ONLINE, |_| {});
    let url = format!("{}/live/index.m3u8", server.base());
    let id = app.service.enqueue(vec![item(&url, "news.m3u8", &out)])[0].id;
    let mut live = app.service.live();
    let deadline = Instant::now() + Duration::from_secs(30);
    while live
        .borrow_and_update()
        .get(&id)
        .and_then(|l| l.recording_ms)
        .is_none_or(|ms| ms < 4000)
    {
        assert!(Instant::now() < deadline, "the recording didn't advance");
        let _ = tokio::time::timeout(Duration::from_millis(100), live.changed()).await;
    }
    app.service.pause(&[id]);
    let done = wait_status(&app, id, Status::Completed).await;
    let text = String::from_utf8(std::fs::read(out.join(&done.file_name)).unwrap()).unwrap();
    let numbers: Vec<u64> = text
        .trim_matches(|c| c == '<' || c == '>')
        .split("><")
        .map(|n| n.parse().unwrap())
        .collect();
    assert!(numbers.len() >= 4, "{text}");
    assert!(
        numbers.windows(2).all(|w| w[1] == w[0] + 1),
        "in order without gaps: {text}"
    );
    assert_eq!(done.total_bytes, Some(text.len() as u64));
    let log = log_text(&app).await;
    assert!(
        log.contains("Recording the live broadcast") && log.contains("Recording stopped"),
        "{log}"
    );
}

#[tokio::test]
#[ignore = "needs yt-dlp (SAGANAK_YTDLP), ffmpeg on PATH and the internet"]
async fn downloads_a_youtube_video_from_its_page() {
    let program = std::env::var("SAGANAK_YTDLP").expect("SAGANAK_YTDLP");
    let ffmpeg = saganak_helpers::locate::on_path("ffmpeg").expect("ffmpeg on PATH");
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = start_with(dir.path(), ONLINE, Some(ffmpeg), |s| s.ytdlp_path = Some(program));
    let url = "https://www.youtube.com/watch?v=jNQXAC9IVRw";
    let saganak_ytdlp::Page::Video(info) = app.service.probe_page(url, false).await.unwrap() else {
        panic!("a video")
    };
    let selection = saganak_ytdlp::choose::choose(&info, &app.service.video_preference(false)).unwrap();
    assert_eq!(selection.audio.len(), 1, "separate video and sound");
    let mut d = item(url, &info.title, &dir.path().join("out"));
    d.page = Some(saganak_service::page_source(&selection, vec!["en".into()]));
    let id = app.service.enqueue(vec![d])[0].id;
    let done = wait_status(&app, id, Status::Completed).await;
    let file = PathBuf::from(done.file_ref.unwrap());
    let size = std::fs::metadata(&file).unwrap().len();
    assert!(size > 200_000, "{} is {size} bytes", file.display());
    assert!(done.options.user_agent.is_some(), "the format's identity is kept");
    if let Some(ffprobe) = saganak_helpers::locate::on_path("ffprobe") {
        let out = std::process::Command::new(ffprobe)
            .args(["-v", "error", "-show_entries", "stream=codec_type", "-of", "csv=p=0"])
            .arg(&file)
            .output()
            .unwrap();
        let kinds = String::from_utf8_lossy(&out.stdout);
        for kind in ["video", "audio", "subtitle"] {
            assert!(kinds.lines().any(|l| l.trim() == kind), "no {kind} track: {kinds}");
        }
    }
}

#[tokio::test]
#[ignore = "needs yt-dlp (SAGANAK_YTDLP), ffmpeg on PATH and the internet"]
async fn downloads_a_youtube_page_as_sound() {
    let program = std::env::var("SAGANAK_YTDLP").expect("SAGANAK_YTDLP");
    let ffmpeg = saganak_helpers::locate::on_path("ffmpeg").expect("ffmpeg on PATH");
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = start_with(dir.path(), ONLINE, Some(ffmpeg), |s| s.ytdlp_path = Some(program));
    let url = "https://www.youtube.com/watch?v=jNQXAC9IVRw";
    let saganak_ytdlp::Page::Video(info) = app.service.probe_page(url, false).await.unwrap() else {
        panic!("a video")
    };
    for (audio_only, container) in [(true, Container::Mp3), (false, Container::M4a), (true, Container::Flac)] {
        let selection = saganak_ytdlp::choose::choose(&info, &app.service.video_preference(audio_only)).unwrap();
        let name = format!("{}.{}", info.title, container.extension());
        let mut d = item(url, &name, &dir.path().join("out"));
        d.page = Some(saganak_service::page_source(&selection, Vec::new()));
        d.output.container = Some(container);
        let id = app.service.enqueue(vec![d])[0].id;
        let done = wait_status(&app, id, Status::Completed).await;
        let file = PathBuf::from(done.file_ref.unwrap());
        let size = std::fs::metadata(&file).unwrap().len();
        assert!(size > 20_000, "{} is {size} bytes", file.display());
        assert_eq!(file.extension().and_then(|e| e.to_str()), Some(container.extension()));
    }
}

#[tokio::test]
#[ignore = "needs yt-dlp (SAGANAK_YTDLP), ffmpeg on PATH and the internet"]
async fn a_list_entry_picks_its_quality_when_it_starts() {
    let program = std::env::var("SAGANAK_YTDLP").expect("SAGANAK_YTDLP");
    let ffmpeg = saganak_helpers::locate::on_path("ffmpeg").expect("ffmpeg on PATH");
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = start_with(dir.path(), ONLINE, Some(ffmpeg), |s| s.ytdlp_path = Some(program));
    let url = "https://www.youtube.com/watch?v=jNQXAC9IVRw";
    let mut d = item(url, "Me at the zoo.mp4", &dir.path().join("out"));
    d.page = Some(saganak_domain::request::PageSource {
        video: String::new(),
        audio: Vec::new(),
        subtitles: Vec::new(),
        height: Some(240),
        vcodec: None,
    });
    d.options.cookies = Some("PREF=hl=en".into());
    let id = app.service.enqueue(vec![d])[0].id;
    let done = wait_status(&app, id, Status::Completed).await;
    let file = PathBuf::from(done.file_ref.unwrap());
    let ffprobe = saganak_helpers::locate::on_path("ffprobe").expect("ffprobe on PATH");
    let out = std::process::Command::new(ffprobe)
        .args([
            "-v",
            "error",
            "-show_entries",
            "stream=codec_type,height",
            "-of",
            "csv=p=0",
        ])
        .arg(&file)
        .output()
        .unwrap();
    let streams = String::from_utf8_lossy(&out.stdout);
    let height: u32 = streams
        .lines()
        .find_map(|l| l.strip_prefix("video,"))
        .and_then(|h| h.trim().parse().ok())
        .unwrap_or_else(|| panic!("no video track: {streams}"));
    assert!(height <= 240, "capped at 240p: {streams}");
    assert!(
        streams.lines().any(|l| l.starts_with("audio")),
        "sound is put in: {streams}"
    );
    let leftovers: Vec<_> = std::fs::read_dir(dir.path().join("cache").join("ytdlp"))
        .map_or_default(|r| r.flatten().map(|e| e.file_name()).collect());
    assert!(
        leftovers.iter().all(|n| !n.to_string_lossy().starts_with("cookies-")),
        "{leftovers:?}"
    );
}

#[tokio::test]
#[ignore = "needs yt-dlp (SAGANAK_YTDLP), ffmpeg on PATH and the internet"]
async fn downloads_facebook_and_tiktok_pages() {
    let program = std::env::var("SAGANAK_YTDLP").expect("SAGANAK_YTDLP");
    let ffmpeg = saganak_helpers::locate::on_path("ffmpeg").expect("ffmpeg on PATH");
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = start_with(dir.path(), ONLINE, Some(ffmpeg), |s| s.ytdlp_path = Some(program));
    for (url, name) in [
        ("https://www.facebook.com/reel/1505923941489821", "reel.mp4"),
        (
            "https://www.tiktok.com/@scout2015/video/6718335390845095173",
            "tiktok.mp4",
        ),
    ] {
        let mut d = item(url, name, &dir.path().join("out"));
        // The browser's own TikTok cookies, which the file addresses yt-dlp reads don't go with.
        d.options.cookies = Some("ttwid=1%7Cstale; tt_chain_token=stale; tt_csrf_token=stale".into());
        d.page = Some(saganak_domain::request::PageSource {
            video: String::new(),
            audio: Vec::new(),
            subtitles: Vec::new(),
            height: None,
            vcodec: None,
        });
        let id = app.service.enqueue(vec![d])[0].id;
        let done = wait_status(&app, id, Status::Completed).await;
        let file = PathBuf::from(done.file_ref.unwrap());
        let size = std::fs::metadata(&file).unwrap().len();
        assert!(size > 100_000, "{url}: {} is {size} bytes", file.display());
    }
}

/// A stand-in yt-dlp printing `text` and, with `wait`, then sitting quiet for 30 s.
fn fake_ytdlp(dir: &Path, text: &str, wait: bool) -> String {
    let out = dir.join("list.txt");
    std::fs::write(&out, text).unwrap();
    if cfg!(windows) {
        let path = dir.join("yt-dlp.cmd");
        let pause = if wait { "ping -n 30 127.0.0.1 >NUL\r\n" } else { "" };
        std::fs::write(
            &path,
            format!("@echo off\r\ntype \"{}\"\r\n{pause}exit /b 0\r\n", out.display()),
        )
        .unwrap();
        path.to_string_lossy().into_owned()
    } else {
        let path = dir.join("yt-dlp.sh");
        let pause = if wait { "sleep 30\n" } else { "" };
        std::fs::write(&path, format!("#!/bin/sh\ncat '{}'\n{pause}exit 0\n", out.display())).unwrap();
        #[cfg(unix)]
        saganak_tempdir::make_runnable(&path).unwrap();
        path.to_string_lossy().into_owned()
    }
}

fn list_lines(range: std::ops::RangeInclusive<u64>) -> String {
    use std::fmt::Write as _;
    let mut text = String::new();
    for n in range {
        let _ = writeln!(
            text,
            "{{\"_type\":\"url\",\"id\":\"v{n}\",\"url\":\"https://y/v{n}\",\"title\":\"Video {n}\",\"playlist_index\":{n},\"playlist_title\":\"Uploads\"}}"
        );
    }
    text
}

#[tokio::test]
async fn reads_a_list_in_batches_and_tells_when_it_goes_on() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let program = fake_ytdlp(dir.path(), &list_lines(1..=1001), false);
    let app = start(dir.path(), ONLINE, |s| s.ytdlp_path = Some(program));
    let mut read = app.service.read_list("https://y/list", 1, None);
    let mut entries = Vec::new();
    let mut batches = 0;
    let mut title = String::new();
    let more = loop {
        match tokio::time::timeout(Duration::from_secs(30), read.next())
            .await
            .unwrap()
        {
            Some(ListUpdate::List { title: t, .. }) => title = t,
            Some(ListUpdate::Entries(batch)) => {
                assert!(batch.len() <= 50);
                batches += 1;
                entries.extend(batch);
            }
            Some(ListUpdate::Done { more }) => break more,
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(title, "Uploads");
    assert_eq!(entries.len(), 1000);
    assert_eq!(entries.last().unwrap().number, Some(1000));
    assert!(batches >= 20);
    assert!(more, "the 1001st entry says the list goes on");
}

#[tokio::test]
async fn cancelling_a_list_read_ends_it() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let program = fake_ytdlp(dir.path(), &list_lines(1..=3), true);
    let app = start(dir.path(), ONLINE, |s| s.ytdlp_path = Some(program));
    let mut read = app.service.read_list("https://y/list", 1, None);
    assert!(matches!(
        tokio::time::timeout(Duration::from_secs(30), read.next())
            .await
            .unwrap(),
        Some(ListUpdate::List { .. })
    ));
    read.cancel();
    let started = std::time::Instant::now();
    while tokio::time::timeout(Duration::from_secs(5), read.next())
        .await
        .unwrap()
        .is_some()
    {}
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[tokio::test]
async fn cookie_files_an_earlier_run_left_go_at_the_start() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let cache = dir.path().join("cache");
    let folder = cache.join("ytdlp").join("cookies-1767225600000-4.txt");
    std::fs::create_dir_all(&folder).unwrap();
    let left = cache.join("ytdlp").join("cookies-1767225600000-3.txt");
    let kept = [
        cache.join("ytdlp").join("cookies-mine-3.txt"),
        cache.join("ytdlp").join("notes.txt"),
        cache.join("cookies-1767225600000-3.txt"),
    ];
    for file in kept.iter().chain([&left]) {
        std::fs::write(file, "SID").unwrap();
    }
    let _app = start(dir.path(), OFFLINE, |_| {});
    assert!(!left.exists());
    for file in &kept {
        assert!(file.is_file(), "{}", file.display());
    }
    assert!(folder.is_dir());
}

fn keep(s: &mut Settings) {
    s.keep_deleted = true;
}

#[tokio::test(flavor = "multi_thread")]
async fn deleted_records_are_forgotten_unless_kept() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let server = TestServer::start(sample_data(20_000), Config::default()).await;
    let app = start(dir.path(), ONLINE, |_| {});
    let out = dir.path().join("out");
    let id = app.service.enqueue(vec![item(&server.url(), "a.bin", &out)])[0].id;
    wait_status(&app, id, Status::Completed).await;
    app.service.delete(&[id], DeleteMode::Record).await;
    assert!(app.service.download(id).is_none());
    assert_eq!(app.service.deleted(), Vec::new());

    app.service.update_settings(keep);
    let mut events = app.service.subscribe();
    let id = app.service.enqueue(vec![item(&server.url(), "b.bin", &out)])[0].id;
    let file = PathBuf::from(wait_status(&app, id, Status::Completed).await.file_ref.unwrap());
    app.service.delete(&[id], DeleteMode::Record).await;
    assert!(app.service.download(id).is_none());
    assert!(file.exists(), "only the record goes");
    let deleted = app.service.deleted();
    assert_eq!(deleted.len(), 1);
    assert!(deleted[0].deleted_at.is_some());
    assert_eq!(deleted[0].file_ref.as_deref(), Some(file.to_string_lossy().as_ref()));
    let (mut removed, mut changed) = (false, false);
    while let Ok(e) = events.try_recv() {
        removed |= matches!(&e, ServiceEvent::Removed(ids) if ids == &[id]);
        changed |= matches!(e, ServiceEvent::DeletedChanged);
    }
    assert!(removed && changed);
}

#[tokio::test(flavor = "multi_thread")]
async fn deleted_downloads_never_start_or_count() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let server = TestServer::start(
        sample_data(3_000_000),
        Config {
            chunk_delay: Duration::from_millis(100),
            ..Config::default()
        },
    )
    .await;
    let app = start(dir.path(), ONLINE, keep);
    let out = dir.path().join("out");
    let mut slow = item(&server.url(), "slow.bin", &out);
    slow.options.cookies = Some("session=1".into());
    let id = app.service.enqueue(vec![slow])[0].id;
    wait_live(&app, id, 1).await;
    app.service.pause(&[id]);
    wait_status(&app, id, Status::Paused).await;
    app.service.delete(&[id], DeleteMode::RecordAndFiles).await;
    let d = &app.service.deleted()[0];
    assert_eq!(
        (
            d.status,
            d.downloaded_bytes,
            d.part_ref.as_deref(),
            d.options.cookies.as_deref()
        ),
        (Status::Paused, 0, None, None)
    );
    app.service.resume(&[id]);
    app.service.resume_all();
    server.set(|c| c.chunk_delay = Duration::ZERO);
    let other = app.service.enqueue(vec![item(&server.url(), "other.bin", &out)])[0].id;
    wait_status(&app, other, Status::Completed).await;
    assert!(!app.service.active_ids().borrow().contains(&id));
    assert_eq!(app.service.deleted()[0].status, Status::Paused);
    assert!(app.service.expired_match(&server.url()).is_none_or(|d| d.id != id));
    assert!(!app.service.export_backup(false, true, false).contains("slow.bin"));
}

#[tokio::test(flavor = "multi_thread")]
async fn restoring_brings_records_back_fresh() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let data = sample_data(40_000);
    let server = TestServer::start(data.clone(), Config::default()).await;
    let app = start(dir.path(), ONLINE, keep);
    let out = dir.path().join("out");
    let ids: Vec<DownloadId> = app
        .service
        .enqueue(
            (0..3)
                .map(|i| item(&server.url(), &format!("r{i}.bin"), &out))
                .collect(),
        )
        .iter()
        .map(|d| d.id)
        .collect();
    for id in &ids {
        wait_status(&app, *id, Status::Completed).await;
    }
    app.service.delete(&ids[..1], DeleteMode::Record).await;
    app.service.delete(&ids[1..], DeleteMode::RecordAndFiles).await;
    assert_eq!(app.service.restore(&ids[..2]).await.len(), 2);
    assert_eq!(app.service.download(ids[0]).unwrap().status, Status::Completed);
    let fresh = app.service.download(ids[1]).unwrap();
    assert_eq!(
        (fresh.status, fresh.downloaded_bytes, fresh.file_ref, fresh.deleted_at),
        (Status::Paused, 0, None, None)
    );
    app.service.resume(&[ids[1]]);
    let done = wait_status(&app, ids[1], Status::Completed).await;
    assert_eq!(std::fs::read(done.file_ref.unwrap()).unwrap(), data);
    app.service.download_again(&ids[2..]).await;
    wait_status(&app, ids[2], Status::Completed).await;
    assert_eq!(app.service.deleted(), Vec::new());
    let kept = PathBuf::from(app.service.download(ids[0]).unwrap().file_ref.unwrap());
    app.service.delete(&ids[..1], DeleteMode::Record).await;
    app.service.download_again(&ids[..1]).await;
    let again = PathBuf::from(wait_status(&app, ids[0], Status::Completed).await.file_ref.unwrap());
    assert_ne!(again, kept);
    assert_eq!(std::fs::read(kept).unwrap(), data);
    assert_eq!(std::fs::read(again).unwrap(), data);
}

#[tokio::test(flavor = "multi_thread")]
async fn deleted_records_can_be_purged_survive_a_restart_and_age_out() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let server = TestServer::start(sample_data(10_000), Config::default()).await;
    let out = dir.path().join("out");
    let mut kept_file = PathBuf::new();
    let ids: Vec<DownloadId> = {
        let app = start(dir.path(), ONLINE, keep);
        let ids: Vec<DownloadId> = app
            .service
            .enqueue(
                (0..4)
                    .map(|i| item(&server.url(), &format!("p{i}.bin"), &out))
                    .collect(),
            )
            .iter()
            .map(|d| d.id)
            .collect();
        for id in &ids {
            kept_file = PathBuf::from(wait_status(&app, *id, Status::Completed).await.file_ref.unwrap());
        }
        app.service.delete(&ids, DeleteMode::Record).await;
        app.service.purge(&ids[..1]);
        assert_eq!(app.service.deleted().len(), 3);
        app.service.shutdown().await;
        ids
    };
    let db = Database::open(dir.path().join("saganak.db")).unwrap();
    let mut old = db.downloads().get(ids[1]).unwrap().unwrap();
    old.deleted_at = Some(1);
    db.downloads().update(&old).unwrap();
    drop(db);
    {
        let app = start(dir.path(), ONLINE, |s| s.deleted_keep_days = 0);
        assert_eq!(
            app.service.deleted().len(),
            3,
            "nothing ages out when kept until emptied"
        );
        assert_eq!(app.service.downloads(), Vec::new());
        app.service.shutdown().await;
    }
    let app = start(dir.path(), ONLINE, |s| s.deleted_keep_days = 7);
    let left: Vec<DownloadId> = app.service.deleted().iter().map(|d| d.id).collect();
    assert_eq!(left.len(), 2);
    assert!(!left.contains(&ids[1]));
    assert_eq!(app.service.empty_deleted(), 2);
    assert_eq!(app.service.deleted(), Vec::new());
    assert!(kept_file.exists(), "files are not touched");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_changed_connection_count_reaches_the_running_download() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let data = sample_data(24 << 20);
    let config = Config {
        chunk_delay: Duration::from_millis(30),
        ..Config::default()
    };
    let server = TestServer::start(data.clone(), config).await;
    let app = start(dir.path(), ONLINE, |_| {});
    let mut d = item(&server.url(), "c.bin", &dir.path().join("out"));
    d.connections = 1;
    let id = app.service.enqueue(vec![d])[0].id;
    for count in [1, 5, 2] {
        app.service.set_connections(id, count);
        let mut live = app.service.live();
        let reached = tokio::time::timeout(
            Duration::from_secs(20),
            live.wait_for(|l| l.get(&id).is_some_and(|l| l.connections == usize::from(count))),
        )
        .await
        .is_ok();
        assert!(reached, "{count} connections");
    }
    server.set(|c| c.chunk_delay = Duration::ZERO);
    let done = wait_status(&app, id, Status::Completed).await;
    assert_eq!(done.connections, 2);
    assert!(std::fs::read(done.file_ref.unwrap()).unwrap() == data);
}

#[cfg(feature = "torrent")]
#[tokio::test(flavor = "multi_thread")]
async fn a_download_that_doesnt_fit_fails_before_it_starts() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let data = sample_data(100_000);
    let server = TestServer::start(data.clone(), Config::default()).await;
    let app = crate::common::open(dir.path(), Some(&crate::common::quiet_settings()), true);
    app.disk.free.store(1000, std::sync::atomic::Ordering::SeqCst);
    let out = dir.path().join("files");
    let id = app.service.enqueue(vec![item(&server.url(), "big.bin", &out)])[0].id;
    let failed = app.wait_for(id, "failed", |d| d.status == Status::Failed).await;
    let failure = failed.failure.unwrap();
    assert_eq!(failure.kind, ErrorKind::Storage);
    assert!(failure.message.unwrap().contains("Not enough free space"));
    assert!(!out.exists(), "no partial file was made");
    app.service.update_settings(|s| s.preallocate = false);
    let started = Instant::now();
    while app.get(id).unwrap().status == Status::Failed {
        assert!(started.elapsed() < Duration::from_secs(20), "it stays failed");
        app.service.resume(&[id]);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let done = app.wait_for(id, "completed", |d| d.status == Status::Completed).await;
    assert_eq!(std::fs::read(done.file_ref.unwrap()).unwrap(), data);
}
