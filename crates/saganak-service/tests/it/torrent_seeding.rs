#![allow(clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use saganak_domain::download::{Download, DownloadId, Status, StorageKind, StorageTarget};
use saganak_domain::network::{NetColumn, NetType, NetworkState, TransferKind};
use saganak_domain::settings::Settings;
use saganak_domain::torrent::{
    ContentLayout, InfoHash, LimitAction, LimitHit, SeedStop, ShareAfter, ShareChoice, ShareLimits, StopCondition,
    TorrentOrigin, TorrentSpec,
};
use saganak_service::torrent::{AddTorrent, ShareAnswer, TorrentSource};
use saganak_service::{DownloadService, Hold, Notifier, PathStorage, Platform, ServiceConfig, ServiceEvent};
use saganak_store::Database;
use saganak_testkit::swarm::{SeederOptions, Swarm, leech};
use saganak_testkit::{Config, TestServer, sample_data};
use tokio::sync::watch;

struct TestPlatform(PathBuf, Arc<std::sync::atomic::AtomicBool>);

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

    fn in_background(&self) -> bool {
        self.1.load(std::sync::atomic::Ordering::SeqCst)
    }
}

struct App {
    service: DownloadService,
    done: Arc<Done>,
    network: watch::Sender<NetworkState>,
    hidden: Arc<std::sync::atomic::AtomicBool>,
}

/// Counts the "done sharing" notifications.
#[derive(Default)]
struct Done(std::sync::atomic::AtomicUsize);

impl Notifier for Done {
    fn seeding_done(&self, _: &Download) {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}

fn start(dir: &Path, change: impl FnOnce(&mut Settings)) -> App {
    let db = Arc::new(Database::open(dir.join("saganak.db")).unwrap());
    let mut s = Settings {
        torrent_dht: false,
        torrent_lan_peers: true,
        torrent_share_after: ShareAfter::Always,
        ..Settings::default()
    };
    change(&mut s);
    db.values().save_settings(&s).unwrap();
    let (network, rx) = watch::channel(NetworkState {
        connected: true,
        unmetered: true,
        kind: Some(NetType::Wired),
        public: false,
    });
    let done = Arc::new(Done::default());
    let hidden = Arc::default();
    let service = DownloadService::start(ServiceConfig {
        db,
        storage: Arc::new(PathStorage::new(dir.join("out"))),
        notifier: Arc::clone(&done) as Arc<dyn Notifier>,
        platform: Arc::new(TestPlatform(dir.join("data"), Arc::clone(&hidden))),
        network: rx,
    })
    .unwrap();
    App {
        service,
        done,
        network,
        hidden,
    }
}

fn adding(swarm: &Swarm, out: &Path) -> AddTorrent {
    AddTorrent {
        source: TorrentSource::File(swarm.content.torrent.clone()),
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

async fn finish(app: &App, swarm: &Swarm, out: &Path) -> DownloadId {
    let id = app.service.add_torrent(adding(swarm, out)).await.unwrap().id;
    // A limit reached at once may already have removed it.
    let finished = async {
        while let Some(d) = app.service.download(id).filter(|d| d.finished_at.is_none()) {
            assert_ne!(d.status, Status::Failed, "{:?}", d.failure);
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(30), finished).await.unwrap();
    id
}

async fn wait_for(app: &App, id: DownloadId, what: &str, done: impl Fn(&Download) -> bool) -> Download {
    for _ in 0..600 {
        let d = app.service.download(id).unwrap();
        if done(&d) {
            return d;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("waited for {what}: {:?}", app.service.download(id));
}

fn stop(d: &Download) -> Option<SeedStop> {
    d.torrent.as_ref().unwrap().seed_stop
}

fn stopped(d: &Download, why: SeedStop) -> bool {
    d.status == Status::Completed && stop(d) == Some(why)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_finished_torrent_is_shared_until_its_ratio() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = start(dir.path(), |s| s.torrent_notify_seed_done = true);
    let swarm = Swarm::new(&[("a.bin", 400_000)], 1).await;
    let id = finish(&app, &swarm, &dir.path().join("t")).await;
    wait_for(&app, id, "sharing", |d| d.status == Status::Seeding).await;
    swarm.seeders[0].session.stop().await;
    let taken = leech(&swarm.content, Duration::from_secs(20)).await;
    assert_eq!(taken, 400_000, "another peer got everything from us");
    wait_for(&app, id, "ratio reached", |d| {
        stopped(d, SeedStop::Limit(LimitHit::Ratio))
    })
    .await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(app.done.0.load(std::sync::atomic::Ordering::SeqCst), 1);
    let report = app.service.stats().report(saganak_domain::stats::StatsPeriod::All);
    assert!(
        report.uploaded >= 400_000,
        "{} bytes in the statistics",
        report.uploaded
    );
    assert_eq!(report.buckets.iter().map(|b| b.uploaded).sum::<u64>(), report.uploaded);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nothing_is_shared_before_the_user_agreed() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = start(dir.path(), |s| s.torrent_share_after = ShareAfter::Ask);
    let swarm = Swarm::new(&[("a.bin", 200_000)], 1).await;
    let id = finish(&app, &swarm, &dir.path().join("t")).await;
    wait_for(&app, id, "asks", |d| stopped(d, SeedStop::AwaitingConsent)).await;
    swarm.seeders[0].session.stop().await;
    assert_eq!(leech(&swarm.content, Duration::from_secs(5)).await, 0);
    app.service.resume(&[id]);
    wait_for(&app, id, "shared on request", |d| d.status == Status::Seeding).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn torrents_finishing_together_are_asked_about_once() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = start(dir.path(), |s| s.torrent_share_after = ShareAfter::Ask);
    let mut events = app.service.subscribe();
    let swarms = [
        Swarm::new(&[("a.bin", 100_000)], 1).await,
        Swarm::new(&[("b.bin", 110_000)], 1).await,
        Swarm::new(&[("c.bin", 120_000)], 1).await,
    ];
    let out = |name: &str| dir.path().join(name);
    let [a, b, c] = &swarms;
    let (to_a, to_b, to_c) = (out("a"), out("b"), out("c"));
    let (a, b, c) = tokio::join!(finish(&app, a, &to_a), finish(&app, b, &to_b), finish(&app, c, &to_c));
    let mut ids = vec![a, b, c];
    ids.sort_unstable();
    let mut asked = Vec::new();
    let until = tokio::time::Instant::now() + Duration::from_secs(4);
    while let Ok(event) = tokio::time::timeout_at(until, events.recv()).await {
        if let Ok(ServiceEvent::ShareAsk(mut waiting)) = event {
            waiting.sort_unstable();
            asked.push(waiting);
        }
    }
    assert_eq!(asked, [ids.clone()]);

    app.service.answer_share(&ids, ShareAnswer::Always, true);
    for id in ids {
        let d = wait_for(&app, id, "shared", |d| d.status == Status::Seeding).await;
        assert_eq!(d.torrent.unwrap().share, ShareChoice::Unlimited);
    }
    assert_eq!(app.service.share_asks(), Vec::new());
    let later = Swarm::new(&[("d.bin", 90_000)], 1).await;
    let id = finish(&app, &later, &out("d")).await;
    wait_for(&app, id, "remembered", |d| d.status == Status::Seeding).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_no_ends_the_question() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = start(dir.path(), |s| s.torrent_share_after = ShareAfter::Ask);
    let swarm = Swarm::new(&[("a.bin", 100_000)], 1).await;
    let id = finish(&app, &swarm, &dir.path().join("t")).await;
    wait_for(&app, id, "asks", |d| stopped(d, SeedStop::AwaitingConsent)).await;
    app.service.answer_share(&[id], ShareAnswer::Never, false);
    wait_for(&app, id, "declined", |d| stopped(d, SeedStop::Declined)).await;
    assert_eq!(app.service.share_asks(), Vec::new());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_slow_torrent_gives_up_its_place() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = start(dir.path(), |s| {
        s.torrent_max_downloads = 1;
        s.torrent_slow_secs = 1;
        s.torrent_share_after = ShareAfter::Never;
    });
    let dead = Swarm::new(&[("dead.bin", 100_000)], 0).await;
    let alive = Swarm::new(&[("alive.bin", 110_000)], 1).await;
    let stuck = app
        .service
        .add_torrent(adding(&dead, &dir.path().join("a")))
        .await
        .unwrap()
        .id;
    wait_for(&app, stuck, "started", |d| d.status == Status::Downloading).await;
    let next = app
        .service
        .add_torrent(adding(&alive, &dir.path().join("b")))
        .await
        .unwrap()
        .id;
    assert_eq!(app.service.download(next).unwrap().status, Status::Queued);
    wait_for(&app, next, "took the place", |d| d.status == Status::Completed).await;
    assert_eq!(app.service.download(stuck).unwrap().status, Status::Downloading);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_forced_torrent_ignores_the_limit() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = start(dir.path(), |s| {
        s.torrent_max_downloads = 1;
        s.torrent_ignore_slow = false;
        s.torrent_share_after = ShareAfter::Never;
    });
    let dead = Swarm::new(&[("dead.bin", 100_000)], 0).await;
    let alive = Swarm::new(&[("alive.bin", 110_000)], 1).await;
    let stuck = app
        .service
        .add_torrent(adding(&dead, &dir.path().join("a")))
        .await
        .unwrap()
        .id;
    wait_for(&app, stuck, "started", |d| d.status == Status::Downloading).await;
    let next = app
        .service
        .add_torrent(adding(&alive, &dir.path().join("b")))
        .await
        .unwrap()
        .id;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(app.service.download(next).unwrap().status, Status::Queued);
    app.service.force_torrents(&[next]);
    let done = wait_for(&app, next, "forced", |d| d.status == Status::Completed).await;
    assert!(!done.torrent.unwrap().force_start, "sharing keeps its own limits");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sharing_pauses_and_goes_on() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = start(dir.path(), |_| {});
    let swarm = Swarm::new(&[("a.bin", 100_000)], 1).await;
    let id = finish(&app, &swarm, &dir.path().join("t")).await;
    let seeding = |d: &Download| d.status == Status::Seeding && stop(d).is_none();
    wait_for(&app, id, "sharing", seeding).await;

    app.service.pause(&[id]);
    assert!(stopped(&app.service.download(id).unwrap(), SeedStop::User));
    app.service.resume_all();
    assert!(
        stopped(&app.service.download(id).unwrap(), SeedStop::User),
        "the user stopped it"
    );
    app.service.resume(&[id]);
    wait_for(&app, id, "resumed", seeding).await;

    app.service.pause_all(false);
    assert!(stopped(&app.service.download(id).unwrap(), SeedStop::PauseAll));
    app.service.resume_all();
    wait_for(&app, id, "all resumed", seeding).await;

    app.network.send_modify(|n| n.unmetered = false);
    wait_for(&app, id, "metered", |d| stopped(d, SeedStop::Metered)).await;
    app.network.send_modify(|n| n.unmetered = true);
    wait_for(&app, id, "unmetered again", seeding).await;
    app.service
        .delete(&[id], saganak_domain::settings::DeleteMode::Record)
        .await;
    assert!(app.service.download(id).is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn after_a_restart_only_untouched_files_are_shared() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let out = dir.path().join("t");
    let swarm = Swarm::new(&[("a.bin", 100_000)], 1).await;
    let id = {
        let app = start(dir.path(), |_| {});
        let id = finish(&app, &swarm, &out).await;
        wait_for(&app, id, "sharing", |d| d.status == Status::Seeding).await;
        app.service.shutdown().await;
        id
    };
    let app = start(dir.path(), |_| {});
    wait_for(&app, id, "sharing again", |d| d.status == Status::Seeding).await;
    app.service.shutdown().await;
    drop(app);

    tokio::time::sleep(Duration::from_millis(2500)).await;
    let file = out.join("content/a.bin");
    std::fs::write(&file, vec![1; 100_000]).unwrap();
    let app = start(dir.path(), |_| {});
    wait_for(&app, id, "changed", |d| stopped(d, SeedStop::FilesChanged)).await;
    std::fs::remove_file(&file).unwrap();
    app.service.resume(&[id]);
    let d = wait_for(&app, id, "missing", |d| d.status == Status::Failed).await;
    let kind = d.failure.unwrap().kind;
    assert_eq!(kind, saganak_domain::download::ErrorKind::MissingFiles);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_reached_limit_can_remove_the_torrent_with_its_files() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let out = dir.path().join("t");
    let app = start(dir.path(), |s| {
        s.torrent_recheck_on_finish = true;
        s.torrent_share_limits = ShareLimits {
            inactive_minutes: Some(0),
            action: LimitAction::RemoveWithFiles,
            ..ShareLimits::default()
        };
    });
    let swarm = Swarm::new(&[("a.bin", 100_000)], 1).await;
    let id = finish(&app, &swarm, &out).await;
    let file = out.join("content/a.bin");
    let gone = async {
        while app.service.download(id).is_some() || file.exists() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(20), gone).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn files_and_torrents_stay_within_one_limit() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = start(dir.path(), |s| {
        s.global_speed_limit = 1_000_000;
        s.torrent_share_after = ShareAfter::Never;
    });
    let server = TestServer::start(sample_data(2_500_000), Config::default()).await;
    let swarm = Swarm::new(&[("pack.bin", 2_500_000)], 1).await;
    let started = std::time::Instant::now();
    let torrent = app
        .service
        .add_torrent(adding(&swarm, &dir.path().join("a")))
        .await
        .unwrap()
        .id;
    let mut file = Download::new(server.url(), "file.bin", 1);
    file.storage.kind = StorageKind::Path;
    file.storage.dir_ref = Some(dir.path().join("b").to_string_lossy().into_owned());
    let file = app.service.enqueue(vec![file])[0].id;
    wait_for(&app, torrent, "torrent done", |d| d.status == Status::Completed).await;
    wait_for(&app, file, "file done", |d| d.status == Status::Completed).await;
    let took = started.elapsed();
    assert!(took > Duration::from_millis(3500), "5 MB at 1 MB/s took only {took:?}");
    assert!(took < Duration::from_secs(12), "one side starved: {took:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn little_is_uploaded_on_metered_networks() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = start(dir.path(), |s| s.torrent_seed_metered = true);
    let swarm = Swarm::new(&[("pack.bin", 1_000_000)], 1).await;
    let id = finish(&app, &swarm, &dir.path().join("out")).await;
    swarm.seeders[0].session.stop().await;
    app.network.send_modify(|n| n.unmetered = false);
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(app.service.download(id).unwrap().status, Status::Seeding);
    let got = leech(&swarm.content, Duration::from_secs(4)).await;
    assert!(got < 200_000, "{got} bytes in 4 s at 16 KiB/s");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sharing_waits_on_a_public_network() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = start(dir.path(), |s| {
        s.set_cell(TransferKind::Share, NetColumn::Public, false);
    });
    let swarm = Swarm::new(&[("a.bin", 100_000)], 1).await;
    let id = finish(&app, &swarm, &dir.path().join("t")).await;
    let sharing = |d: &Download| d.status == Status::Seeding;
    wait_for(&app, id, "sharing", sharing).await;
    app.network.send_modify(|n| n.public = true);
    wait_for(&app, id, "held", |d| stopped(d, SeedStop::Metered)).await;
    assert_eq!(app.service.network_hold(id), Hold::Rule(vec![NetColumn::Public]));
    app.network.send_modify(|n| n.public = false);
    wait_for(&app, id, "sharing again", sharing).await;
}

/// A torrent that takes about ten seconds, once some of it has arrived, with the rule that stops it on metered
/// networks.
async fn slow_torrent(dir: &Path) -> (App, Swarm, DownloadId) {
    let app = start(dir, |s| {
        s.torrent_share_after = ShareAfter::Never;
        s.set_cell(TransferKind::Torrent, NetColumn::Metered, false);
    });
    let slow = SeederOptions {
        upload_bps: Some(300_000),
        ..SeederOptions::default()
    };
    let swarm = Swarm::with(&[("slow.bin", 3_000_000)], 1, slow).await;
    let id = app
        .service
        .add_torrent(adding(&swarm, &dir.join("slow")))
        .await
        .unwrap()
        .id;
    let mut live = app.service.live();
    let arriving = live.wait_for(|l| l.get(&id).is_some_and(|l| l.downloaded > 0));
    tokio::time::timeout(Duration::from_secs(30), arriving)
        .await
        .unwrap()
        .unwrap();
    (app, swarm, id)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_rule_holds_a_running_torrent_and_lets_it_go_on() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let (app, swarm, id) = slow_torrent(dir.path()).await;
    app.network.send_modify(|n| n.unmetered = false);
    let held = wait_for(&app, id, "held", |d| d.status == Status::WaitingNetwork).await;
    assert_eq!(held.finished_at, None);
    assert_eq!(app.service.network_hold(id), Hold::Rule(vec![NetColumn::Metered]));
    assert!(app.service.active_ids().borrow().contains(&id), "it isn't over");
    swarm.limit(None);
    app.network.send_modify(|n| n.unmetered = true);
    wait_for(&app, id, "finished", |d| d.finished_at.is_some()).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_held_torrent_can_be_paused() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let (app, _swarm, id) = slow_torrent(dir.path()).await;
    app.network.send_modify(|n| n.unmetered = false);
    wait_for(&app, id, "held", |d| d.status == Status::WaitingNetwork).await;
    app.service.pause(&[id]);
    wait_for(&app, id, "paused", |d| d.status == Status::Paused).await;
    app.network.send_modify(|n| n.unmetered = true);
    let other = Swarm::new(&[("b.bin", 100_000)], 1).await;
    finish(&app, &other, &dir.path().join("other")).await;
    assert_eq!(app.service.download(id).unwrap().status, Status::Paused);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_held_magnet_asks_again() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = start(dir.path(), |s| {
        s.set_cell(TransferKind::Torrent, NetColumn::Metered, false);
    });
    // Nobody has the torrent, so the lookup never ends by itself.
    let swarm = Swarm::new(&[("a.bin", 100_000)], 0).await;
    let mut d = Download::new(swarm.magnet(), "content", 1);
    d.storage = adding(&swarm, &dir.path().join("magnet")).storage;
    d.torrent = Some(TorrentSpec {
        hash: Some(InfoHash::v1(swarm.content.info_hash)),
        ..TorrentSpec::default()
    });
    let id = app.service.enqueue(vec![d])[0].id;
    let asks = |d: &Download| d.status == Status::Metadata;
    wait_for(&app, id, "asking", asks).await;
    app.network.send_modify(|n| n.unmetered = false);
    wait_for(&app, id, "held", |d| d.status == Status::WaitingNetwork).await;
    app.network.send_modify(|n| n.unmetered = true);
    wait_for(&app, id, "asking again", asks).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn losing_the_connection_does_not_hold_a_running_torrent() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let (app, swarm, id) = slow_torrent(dir.path()).await;
    app.network.send_modify(|n| {
        n.connected = false;
        n.unmetered = false;
    });
    let mut live = app.service.live();
    let had = live.borrow().get(&id).map_or(0, |l| l.downloaded);
    let more = live.wait_for(|l| l.get(&id).is_some_and(|l| l.downloaded > had + 600_000));
    tokio::time::timeout(Duration::from_secs(30), more)
        .await
        .unwrap()
        .unwrap();
    swarm.limit(None);
    wait_for(&app, id, "finished", |d| d.finished_at.is_some()).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sharing_waits_while_the_app_is_in_the_background() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = start(dir.path(), |_| {});
    let swarm = Swarm::new(&[("a.bin", 100_000)], 1).await;
    let id = finish(&app, &swarm, &dir.path().join("t")).await;
    let sharing = |d: &Download| d.status == Status::Seeding;
    wait_for(&app, id, "sharing", sharing).await;
    app.hidden.store(true, std::sync::atomic::Ordering::SeqCst);
    wait_for(&app, id, "waits in the background", |d| {
        stopped(d, SeedStop::Background)
    })
    .await;
    app.hidden.store(false, std::sync::atomic::Ordering::SeqCst);
    app.service.on_shown();
    wait_for(&app, id, "sharing again", sharing).await;

    app.service.update_settings(|s| s.torrent_seed_in_background = true);
    app.service.on_system_timeout();
    wait_for(&app, id, "stopped by the system", |d| stopped(d, SeedStop::Background)).await;
    // Sharing is looked at every second in tests.
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert!(stopped(&app.service.download(id).unwrap(), SeedStop::Background));
    app.service.on_shown();
    wait_for(&app, id, "sharing after coming back", sharing).await;
}
