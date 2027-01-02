#![allow(clippy::unwrap_used)]

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use crate::common::{App, item, open, quiet_settings};
use saganak_domain::download::{DownloadId, Status, StorageKind, StorageTarget};
use saganak_domain::settings::Settings;
use saganak_domain::torrent::{
    FilePriority, PieceOrder, Renaming, SeedStop, SessionFrom, ShareAfter, StopCondition, WaitReason,
};
use saganak_service::ServiceEvent;
use saganak_service::torrent::{
    DetailTab, SessionTotals, TorrentCallError, TorrentGeneral, TorrentSource, TrackerState,
};
use saganak_testkit::swarm::{Behaviour, PIECE, PeerOptions, Swarm};
use saganak_torrent::meta::{Rewrite, rewrite};

const SKIP: FilePriority = FilePriority::Skip;
const NORMAL: FilePriority = FilePriority::Normal;

fn never_sharing() -> Settings {
    Settings {
        torrent_share_after: ShareAfter::Never,
        ..quiet_settings()
    }
}

fn slow(upload_bps: u32) -> PeerOptions {
    PeerOptions {
        upload_bps: Some(upload_bps),
        ..PeerOptions::default()
    }
}

/// Far more than the few pieces the engine reads again before it trusts what is there.
const HALF: u64 = 500_000;

async fn finished(app: &App, id: DownloadId) {
    app.wait_for(id, "finished", |d| d.status == Status::Completed).await;
}

async fn until(what: &str, mut done: impl FnMut() -> bool) {
    let started = Instant::now();
    while !done() {
        assert!(started.elapsed() < Duration::from_secs(30), "{what}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn general(app: &App, id: DownloadId, what: &str, done: impl Fn(&TorrentGeneral) -> bool) -> TorrentGeneral {
    let started = Instant::now();
    loop {
        if let Some(g) = app.service.torrent_general(id).await.filter(&done) {
            return g;
        }
        assert!(started.elapsed() < Duration::from_secs(30), "{what}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_general_figures_follow_a_torrent() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = open(dir.path(), Some(&never_sharing()), true);
    let swarm = Swarm::with(&[("a.bin", 2_000_000)], 1, slow(200_000)).await;
    let id = app.run(&swarm).await;
    let g = general(&app, id, "its seeder and some data", |g| {
        g.peers.is_some_and(|p| p.seeders == 1) && g.sharing.complete_at.is_some() && g.session.down > 0
    })
    .await;
    assert_eq!(g.peer_limit, u32::from(never_sharing().torrent_max_peers_per_torrent));
    assert!(g.pieces.is_some());
    assert!(app.service.torrent_origin(id).is_some());
    swarm.limit(None);
    finished(&app, id).await;
    let g = general(&app, id, "its peers are gone", |g| g.peers.is_none()).await;
    assert_ne!(g.session.down, 0);
    app.service.shutdown().await;
    drop(app);

    let app = open(dir.path(), None, true);
    let again = app.service.torrent_general(id).await.unwrap();
    assert!(g.sharing.complete_at.is_some());
    assert!(
        again.sharing.complete_at >= g.sharing.complete_at,
        "kept over a restart"
    );
    assert_eq!(again.session, SessionTotals::default());
    app.service.shutdown().await;
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_session_can_count_from_the_last_start() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let settings = Settings {
        torrent_session_from: SessionFrom::Started,
        ..never_sharing()
    };
    let app = open(dir.path(), Some(&settings), true);
    let swarm = Swarm::with(&[("a.bin", 8_000_000)], 1, slow(400_000)).await;
    let id = app.run(&swarm).await;
    let before = general(&app, id, "some data", |g| g.session.down > 300_000).await;
    app.service.pause(&[id]);
    app.wait_for(id, "paused", |d| d.status == Status::Paused).await;
    let paused = app.service.torrent_general(id).await.unwrap();
    assert!(
        paused.session.down + 16 * 1024 >= before.session.down,
        "a pause alone keeps all but the piece on its way"
    );
    swarm.limit(Some(1_000));
    app.service.resume(&[id]);
    app.wait_for(id, "downloading", |d| d.status == Status::Downloading)
        .await;
    let resumed = app.service.torrent_general(id).await.unwrap();
    assert!(resumed.session.down < before.session.down);
    app.service.shutdown().await;
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_piece_counts_while_it_comes_and_nothing_is_wasted() {
    const SIZE: u64 = 4 << 20;
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = open(dir.path(), Some(&never_sharing()), true);
    let swarm = Swarm::in_pieces(&[("a.bin", SIZE)], 4 << 20).await;
    swarm.limit(Some(300_000));
    let id = app.run(&swarm).await;
    let coming = general(&app, id, "part of the only piece", |g| g.session.down > 0).await;
    assert!(coming.session.down < SIZE);
    swarm.limit(None);
    finished(&app, id).await;
    let g = general(&app, id, "all of it is counted", |g| g.session.down == SIZE).await;
    assert_eq!(g.session.wasted, 0);
    app.service.shutdown().await;
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_damaged_piece_is_wasted() {
    const SIZE: u64 = 500_000;
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = open(dir.path(), Some(&never_sharing()), true);
    let damages = PeerOptions {
        behaviour: Behaviour::Corrupt { piece: 3 },
        ..PeerOptions::default()
    };
    let mut swarm = Swarm::with(&[("a.bin", SIZE)], 1, damages).await;
    let id = app.run(&swarm).await;
    general(&app, id, "the damage is noticed", |g| g.session.wasted > 0).await;
    swarm.add_seeder(PeerOptions::default()).await;
    let honest = [swarm.seeders[1].addr.to_string()];
    assert_eq!(app.service.add_peers(id, &honest).await.unwrap().added, 1);
    finished(&app, id).await;
    let g = general(&app, id, "all of it is counted", |g| g.session.down == SIZE).await;
    assert!(g.session.wasted >= PIECE.into());
    until("the seeders sent all of it", || {
        swarm.seeders.iter().map(|s| s.shown().uploaded).sum::<u64>() >= SIZE + g.session.wasted
    })
    .await;
    app.service.shutdown().await;
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn files_can_be_left_out_and_fetched_later() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = open(dir.path(), Some(&never_sharing()), true);
    let swarm = Swarm::with(&[("a.bin", 600_000), ("b.bin", 900_000)], 1, slow(400_000)).await;
    let id = app.run(&swarm).await;
    app.wait_for(id, "downloading", |d| d.status == Status::Downloading)
        .await;
    let watching = app.service.subscribe_torrent(id, DetailTab::Files).unwrap();
    until("file progress", || app.service.torrent_file_progress(id).is_some()).await;
    app.service.set_file_priorities(id, &[(1, SKIP)]).await.unwrap();
    swarm.limit(None);
    finished(&app, id).await;
    drop(watching);
    assert_eq!(app.get(id).unwrap().total_bytes, Some(600_000));
    let content = app.out.join("content");
    assert_eq!(std::fs::read(content.join("a.bin")).unwrap(), swarm.content.bytes_of(0));
    assert!(!content.join("b.bin").exists());
    let rows = app.service.torrent_files(id).unwrap();
    assert_eq!(rows.iter().map(|r| r.priority).collect::<Vec<_>>(), [NORMAL, SKIP]);
    assert_eq!(rows[0].path, "content/a.bin");

    let mut events = app.service.subscribe();
    app.service.set_open_when_done(id, 1, true);
    swarm.limit(Some(400_000));
    app.service.set_file_priorities(id, &[(1, NORMAL)]).await.unwrap();
    assert_ne!(app.get(id).unwrap().status, Status::Completed);
    swarm.limit(None);
    finished(&app, id).await;
    assert_eq!(std::fs::read(content.join("b.bin")).unwrap(), swarm.content.bytes_of(1));
    let opened = tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            if let Ok(ServiceEvent::OpenFile(path)) = events.recv().await {
                return path;
            }
        }
    });
    assert_eq!(opened.await.unwrap(), content.join("b.bin"));
    until("the statistics", || {
        app.report().largest.is_some_and(|f| f.size == 1_500_000)
    })
    .await;
    let report = app.report();
    assert_eq!((report.completed, report.categories[0].bytes), (1, 1_500_000));
    assert!(!app.service.opens_when_done(id, 1));
    app.service.shutdown().await;
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_torrent_without_files_waits_for_a_choice() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = open(dir.path(), Some(&never_sharing()), true);
    let swarm = Swarm::with(&[("a.bin", 900_000)], 1, slow(300_000)).await;
    let id = app.run(&swarm).await;
    app.wait_for(id, "downloading", |d| d.status == Status::Downloading)
        .await;
    app.service.set_file_priorities(id, &[(0, SKIP)]).await.unwrap();
    let d = app.get(id).unwrap();
    assert_eq!(d.status, Status::Paused);
    assert_eq!(d.torrent.unwrap().wait, Some(WaitReason::NoFilesSelected));
    app.service.set_file_priorities(id, &[(0, NORMAL)]).await.unwrap();
    assert_eq!(app.get(id).unwrap().torrent.unwrap().wait, None);
    swarm.limit(None);
    app.service.resume(&[id]);
    finished(&app, id).await;
    app.service.shutdown().await;
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn trackers_tell_their_state_and_can_be_edited() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = open(dir.path(), Some(&never_sharing()), true);
    let swarm = Swarm::with(&[("a.bin", 2_000_000)], 1, slow(200_000)).await;
    let id = app.run(&swarm).await;
    let state = || app.service.torrent_trackers(id).unwrap().remove(0).state;
    until("an answer", || state() == TrackerState::Working).await;
    assert!(app.service.torrent_trackers(id).unwrap()[0].heard_at.is_some());

    let bad = app
        .service
        .set_trackers(id, "http://ok.example/announce\nnonsense")
        .await;
    assert!(matches!(bad, Err(TorrentCallError::BadTrackers(lines)) if lines[0].line == 2));
    let hosts = app.service.torrent_hosts(id).unwrap();
    assert_eq!(hosts, ["127.0.0.1"]);
    let dead = "http://127.0.0.1:1/announce?passkey=SECRET";
    let text = format!("{}\n\n{dead}", app.service.tracker_text(id).unwrap());
    app.service.set_trackers(id, &text).await.unwrap();
    let rows = app.service.torrent_trackers(id).unwrap();
    assert_eq!((rows.len(), rows[1].tier, rows[1].url.as_str()), (2, 1, dead));
    until("the new one is asked", || {
        matches!(
            app.service.torrent_trackers(id).unwrap()[1].state,
            TrackerState::Failed(_)
        )
    })
    .await;
    assert!(app.service.torrent_magnet(id, true).unwrap().contains("SECRET"));
    assert!(!app.service.torrent_magnet(id, false).unwrap().contains("&tr="));
    let text_of = |with| String::from_utf8_lossy(&app.service.export_torrent(id, with).unwrap()).into_owned();
    assert!(text_of(true).contains("SECRET"));
    assert!(!text_of(false).contains("announce"));
    app.service.shutdown().await;
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn checking_again_repairs_a_finished_torrent() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = open(dir.path(), Some(&never_sharing()), true);
    let swarm = Swarm::new(&[("a.bin", 500_000)], 1).await;
    let id = app.run(&swarm).await;
    finished(&app, id).await;
    let path = app.out.join("content/a.bin");
    until("the file is closed", || {
        std::fs::OpenOptions::new().write(true).open(&path).is_ok()
    })
    .await;
    let mut data = std::fs::read(&path).unwrap();
    data[250_000] ^= 0xff;
    std::fs::write(&path, &data).unwrap();
    app.service.recheck_torrents(&[id]).await;
    assert_ne!(app.get(id).unwrap().status, Status::Completed);
    finished(&app, id).await;
    assert_eq!(std::fs::read(&path).unwrap(), swarm.content.bytes_of(0));

    let whole = app.get(id).unwrap().finished_at;
    app.service.recheck_torrents(&[id]).await;
    finished(&app, id).await;
    let d = app.get(id).unwrap();
    assert_eq!(d.finished_at, whole, "an intact one didn't finish anew");
    assert_eq!(d.torrent.unwrap().seed_stop, Some(SeedStop::Declined));
    app.service.shutdown().await;
    assert_eq!(app.report().completed, 1);
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_paused_torrent_is_paused_again_after_its_check() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = open(dir.path(), Some(&never_sharing()), true);
    let swarm = Swarm::with(&[("a.bin", 8_000_000)], 1, slow(300_000)).await;
    let id = app.run(&swarm).await;
    app.wait_for(id, "some data", |_| app.arrived(id) > 200_000).await;
    app.service.pause(&[id]);
    app.wait_for(id, "paused", |d| d.status == Status::Paused).await;
    app.service.recheck_torrents(&[id]).await;
    let d = app.wait_for(id, "paused again", |d| d.status == Status::Paused).await;
    assert!(d.downloaded_bytes > 0);
    app.service.shutdown().await;
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn peers_are_added_by_hand_and_banned() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = open(dir.path(), Some(&never_sharing()), true);
    let swarm = Swarm::with(&[("a.bin", 3_000_000)], 1, slow(200_000)).await;
    let own = Rewrite {
        trackers: &[],
        web_seeds: &[],
    };
    let source = TorrentSource::File(rewrite(&swarm.content.torrent, &own).unwrap());
    let id = app.service.add_torrent(item(source, &app.out)).await.unwrap().id;
    app.wait_for(id, "started", |d| d.status == Status::Downloading).await;
    let seeder = swarm.seeders[0].addr;
    let texts = [seeder.to_string(), "nonsense".to_owned(), " ".to_owned()];
    let report = app.service.add_peers(id, &texts).await.unwrap();
    assert_eq!(
        (report.added, report.bad.as_slice()),
        (1, ["nonsense".to_owned()].as_slice())
    );
    app.wait_for(id, "data", |_| app.arrived(id) > 200_000).await;
    let peers = app.service.torrent_peers(id).await;
    assert_eq!(peers.len(), 1);
    assert_eq!(peers[0].addr, seeder.to_string());

    app.service.ban_peers(&[seeder.ip()]);
    assert_eq!(app.service.banned_peers(), [seeder.ip()]);
    let refused = app.service.add_peers(id, &texts[..1]).await.unwrap().refused;
    assert_eq!(refused, texts[..1]);
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert_eq!(app.service.torrent_peers(id).await, []);
    app.wait_for(id, "back without peers", |_| app.arrived(id) > 0).await;
    let had = app.arrived(id);
    app.service.unban_peers(&[seeder.ip()]);
    app.wait_for(id, "running again", |d| d.status == Status::Downloading)
        .await;
    app.wait_for(id, "more data", |_| app.arrived(id) > had).await;
    app.service.shutdown().await;
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_torrent_can_pause_itself_early() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = open(dir.path(), Some(&never_sharing()), true);
    let swarm = Swarm::with(&[("a.bin", 2_000_000)], 1, slow(300_000)).await;
    let mut add = item(TorrentSource::File(swarm.content.torrent.clone()), &app.out);
    add.stop_after = StopCondition::Metadata;
    let added = app.service.add_torrent(add).await.unwrap();
    assert_eq!(added.status, Status::Paused, "its files are known, so it waits");
    assert_eq!(added.torrent.unwrap().stop_after, StopCondition::Nothing);

    app.service.set_stop_condition(added.id, StopCondition::Checked);
    app.service.resume(&[added.id]);
    app.wait_for(added.id, "paused after the check", |d| {
        d.status == Status::Paused
            && d.torrent
                .as_ref()
                .is_some_and(|t| t.stop_after == StopCondition::Nothing)
    })
    .await;
    swarm.limit(None);
    app.service.resume(&[added.id]);
    finished(&app, added.id).await;
    app.service.shutdown().await;
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sharing_tells_why_it_stopped() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = open(dir.path(), Some(&never_sharing()), true);
    let swarm = Swarm::with(&[("a.bin", 200_000)], 1, PeerOptions::default()).await;
    let id = app.run(&swarm).await;
    finished(&app, id).await;
    until("a reason", || {
        app.service.torrent_sharing(id).unwrap().stopped == Some(SeedStop::Declined)
    })
    .await;
    let state = app.service.torrent_sharing(id).unwrap();
    assert_eq!((state.uploaded, state.ratio_percent, state.time_left_ms), (0, 0, None));
    app.service.shutdown().await;
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn deleting_takes_the_used_files_and_spares_the_skipped_ones() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = open(dir.path(), Some(&never_sharing()), true);
    let files = [("a.bin", 200_000), ("b.bin", 100_000), ("c.bin", 100_000)];
    let swarm = Swarm::with(&files, 1, PeerOptions::default()).await;
    let old = app.out.join("content").join("a.bin");
    let skipped = app.out.join("content").join("c.bin");
    std::fs::create_dir_all(old.parent().unwrap()).unwrap();
    std::fs::write(&old, swarm.content.bytes_of(0)).unwrap();
    std::fs::write(&skipped, b"mine").unwrap();
    let mut add = item(TorrentSource::File(swarm.content.torrent.clone()), &app.out);
    add.use_existing = true;
    add.priorities = vec![NORMAL, NORMAL, SKIP];
    let id = app.service.add_torrent(add).await.unwrap().id;
    finished(&app, id).await;
    assert_eq!(app.service.torrent_files_spared(&[id]), ["content/c.bin"]);
    app.service
        .delete(&[id], saganak_domain::settings::DeleteMode::RecordAndFiles)
        .await;
    assert!(!old.exists());
    assert!(!app.out.join("content").join("b.bin").exists());
    assert_eq!(std::fs::read(&skipped).unwrap(), b"mine");
    app.service.shutdown().await;
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn files_with_a_higher_priority_come_first() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = open(dir.path(), Some(&never_sharing()), true);
    let files = [("a.bin", 2_000_000), ("b.bin", 1_000_000), ("c.bin", 2_000_000)];
    let swarm = Swarm::with(&files, 1, slow(700_000)).await;
    let mut add = item(TorrentSource::File(swarm.content.torrent.clone()), &app.out);
    add.priorities = vec![NORMAL, NORMAL, FilePriority::Maximum];
    let id = app.service.add_torrent(add).await.unwrap().id;
    let place = |name: &str| app.out.join("content").join(name);
    until("the first file is there", || place("c.bin").exists()).await;
    assert!(!place("a.bin").exists() && !place("b.bin").exists());
    let d = app.service.download(id).unwrap();
    assert_eq!((d.status, d.total_bytes), (Status::Downloading, Some(5_000_000)));

    app.service
        .set_file_priorities(id, &[(1, FilePriority::High)])
        .await
        .unwrap();
    until("the second file is there", || place("b.bin").exists()).await;
    assert!(!place("a.bin").exists());
    swarm.limit(None);
    finished(&app, id).await;
    assert_eq!(std::fs::read(place("a.bin")).unwrap(), swarm.content.bytes_of(0));
    app.service.shutdown().await;
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pieces_come_in_order_once_that_is_asked() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = open(dir.path(), Some(&never_sharing()), true);
    let swarm = Swarm::with(&[("a.bin", 8_000_000)], 1, slow(400_000)).await;
    let id = app.run(&swarm).await;
    general(&app, id, "its first pieces", |g| g.session.down > 100_000).await;
    app.service.set_in_order(&[id], true).await;
    let g = general(&app, id, "the pieces at the start", |g| {
        g.pieces
            .as_ref()
            .is_some_and(|p| p.have[..8].iter().all(|b| *b == 0xff))
    })
    .await;
    let have: u32 = g.pieces.unwrap().have.iter().map(|b| b.count_ones()).sum();
    assert!(
        have < 300,
        "without an order the first 64 are there only near the end: {have}"
    );
    let order = || app.service.download(id).unwrap().torrent.unwrap().order;
    assert_eq!(order(), PieceOrder::Sequential { first_last: false });
    app.service.set_in_order(&[id], false).await;
    assert_eq!(order(), PieceOrder::Default);
    swarm.limit(None);
    finished(&app, id).await;
    app.service.shutdown().await;
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn files_and_folders_are_renamed_while_downloading_and_afterwards() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = open(dir.path(), Some(&never_sharing()), true);
    let files = [("one/a.bin", 1_500_000), ("one/b.bin", 1_500_000)];
    let swarm = Swarm::with(&files, 1, slow(600_000)).await;
    let id = app.run(&swarm).await;
    until("both files are begun", || {
        let there = |n: &str| app.out.join("content/one").join(n).exists();
        there("a.bin.part") && (there("b.bin.part") || there("b.bin"))
    })
    .await;
    app.wait_for(id, "downloading", |d| d.status == Status::Downloading)
        .await;
    until("enough to read again", || {
        app.disk.quota.used.load(Ordering::SeqCst) > HALF
    })
    .await;
    app.service
        .rename_in_torrent(id, Some("content/one"), "two")
        .await
        .unwrap();
    assert!(app.out.join("content/two").is_dir() && !app.out.join("content/one").exists());
    let bad = app
        .service
        .rename_in_torrent(id, Some("content/two/a.bin"), "b.bin")
        .await;
    assert!(matches!(bad, Err(TorrentCallError::Taken(_))), "{bad:?}");
    let bad = app.service.rename_in_torrent(id, None, "a/b").await;
    assert_eq!(bad, Err(TorrentCallError::BadName));
    swarm.limit(None);
    finished(&app, id).await;
    assert!(app.disk.checked() < HALF, "read {} again", app.disk.checked());

    app.service.rename_in_torrent(id, None, "Mine").await.unwrap();
    app.service
        .rename_in_torrent(id, Some("Mine/two/a.bin"), "first.bin")
        .await
        .unwrap();
    let d = app.service.download(id).unwrap();
    assert_eq!((d.status, d.file_name.as_str()), (Status::Completed, "Mine"));
    assert_eq!(d.file_ref.map(std::path::PathBuf::from), Some(app.out.join("Mine")));
    let there = std::fs::read(app.out.join("Mine/two/first.bin")).unwrap();
    assert_eq!(there, swarm.content.bytes_of(0));
    assert!(!app.out.join("content").exists());
    std::fs::write(app.out.join("Mine/two/other"), b"x").unwrap();
    let taken = app
        .service
        .rename_in_torrent(id, Some("Mine/two/first.bin"), "other")
        .await;
    assert!(matches!(taken, Err(TorrentCallError::Taken(_))), "{taken:?}");
    app.service.shutdown().await;
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_interrupted_rename_is_finished_at_the_next_start() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = open(dir.path(), Some(&never_sharing()), true);
    let swarm = Swarm::new(&[("a.bin", 300_000), ("b.bin", 300_000)], 1).await;
    let id = app.run(&swarm).await;
    finished(&app, id).await;
    app.service.shutdown().await;
    let mut d = app.db.downloads().get(id).unwrap().unwrap();
    d.torrent.as_mut().unwrap().renaming = Some(Renaming {
        path: "content".into(),
        name: "Mine".into(),
    });
    app.db.downloads().update(&d).unwrap();
    let out = app.out.clone();
    drop(app);
    std::fs::create_dir_all(out.join("Mine")).unwrap();
    std::fs::rename(out.join("content/a.bin"), out.join("Mine/a.bin")).unwrap();

    let app = open(dir.path(), None, true);
    app.wait_for(id, "renamed", |d| {
        d.file_name == "Mine" && d.torrent.as_ref().unwrap().renaming.is_none()
    })
    .await;
    assert!(out.join("Mine/a.bin").exists() && out.join("Mine/b.bin").exists());
    assert!(!out.join("content").exists());
    let d = app.service.download(id).unwrap();
    assert_eq!(d.status, Status::Completed);
    assert_eq!(d.file_ref.map(std::path::PathBuf::from), Some(out.join("Mine")));
    app.service.shutdown().await;
    swarm.stop();
}

fn folder(dir: &std::path::Path) -> StorageTarget {
    StorageTarget {
        kind: StorageKind::Path,
        dir_ref: Some(dir.to_string_lossy().into_owned()),
        ..StorageTarget::default()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn files_move_to_another_folder_and_the_torrent_goes_on() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = open(dir.path(), Some(&never_sharing()), true);
    let swarm = Swarm::with(&[("a.bin", 1_000_000), ("b.bin", 1_000_000)], 1, slow(500_000)).await;
    let id = app.run(&swarm).await;
    until("something is there", || app.out.join("content/a.bin.part").exists()).await;
    app.wait_for(id, "downloading", |d| d.status == Status::Downloading)
        .await;
    until("enough to read again", || {
        app.disk.quota.used.load(Ordering::SeqCst) > HALF
    })
    .await;
    let other = dir.path().join("other");
    std::fs::create_dir_all(other.join("content")).unwrap();
    std::fs::write(other.join("content/a.bin.part"), b"mine").unwrap();
    let taken = app.service.move_torrent(id, &folder(&other)).await;
    assert!(matches!(taken, Err(TorrentCallError::Taken(_))), "{taken:?}");
    std::fs::remove_file(other.join("content/a.bin.part")).unwrap();

    app.service.move_torrent(id, &folder(&other)).await.unwrap();
    until("the files are there", || {
        let place = app.service.download(id).unwrap().storage.dir_ref;
        place.as_deref() == other.to_str()
    })
    .await;
    assert!(!app.out.join("content").exists());
    swarm.limit(None);
    finished(&app, id).await;
    assert!(app.disk.checked() < HALF, "read {} again", app.disk.checked());
    let third = dir.path().join("third");
    app.service.move_torrent(id, &folder(&third)).await.unwrap();
    app.wait_for(id, "moved", |d| {
        d.status == Status::Completed && d.storage.dir_ref.as_deref() == third.to_str()
    })
    .await;
    let d = app.service.download(id).unwrap();
    assert_eq!(d.file_ref.map(std::path::PathBuf::from), Some(third.join("content")));
    assert_eq!(
        std::fs::read(third.join("content/a.bin")).unwrap(),
        swarm.content.bytes_of(0)
    );
    app.service
        .delete(&[id], saganak_domain::settings::DeleteMode::RecordAndFiles)
        .await;
    assert!(!third.join("content").exists(), "the moved files are still its own");
    app.service.shutdown().await;
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_unfinished_torrent_waits_in_its_own_folder() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let settings = Settings {
        torrent_share_after: ShareAfter::Always,
        ..quiet_settings()
    };
    let app = open(dir.path(), Some(&settings), true);
    let swarm = Swarm::with(&[("a.bin", 1_000_000)], 1, slow(500_000)).await;
    let apart = dir.path().join("apart");
    let mut add = item(TorrentSource::File(swarm.content.torrent.clone()), &app.out);
    add.incomplete_dir = Some(apart.to_string_lossy().into_owned());
    let id = app.service.add_torrent(add).await.unwrap().id;
    until("it is begun apart", || apart.join("content/a.bin.part").exists()).await;
    assert!(!app.out.join("content").exists());
    let later = dir.path().join("later");
    app.service.move_torrent(id, &folder(&later)).await.unwrap();
    assert!(
        apart.join("content/a.bin.part").exists(),
        "it waits there until it is finished"
    );
    swarm.limit(None);
    app.wait_for(id, "shared from its own folder", |d| {
        d.status == Status::Seeding && d.storage.dir_ref.as_deref() == later.to_str()
    })
    .await;
    assert_eq!(
        std::fs::read(later.join("content/a.bin")).unwrap(),
        swarm.content.bytes_of(0)
    );
    assert!(!apart.join("content").exists());
    app.service.shutdown().await;
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_paused_torrent_is_counted_once() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = open(dir.path(), Some(&never_sharing()), true);
    let swarm = Swarm::with(&[("a.bin", 8_000_000)], 1, slow(400_000)).await;
    let id = app.run(&swarm).await;
    until("some traffic", || app.report().bytes > 1_000_000).await;
    app.service.pause(&[id]);
    app.wait_for(id, "paused", |d| d.status == Status::Paused).await;
    let counted = app.report().bytes;
    let written = app.disk.quota.used.load(Ordering::SeqCst);
    assert!(
        counted <= written && counted * 2 > written,
        "{counted} counted, {written} written"
    );

    swarm.limit(None);
    app.service.resume(&[id]);
    finished(&app, id).await;
    until("the rest is counted", || app.report().bytes > 7_000_000).await;
    assert!(app.report().bytes <= 8_000_000, "{}", app.report().bytes);
    app.service.shutdown().await;
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn files_already_there_are_not_counted() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = open(dir.path(), Some(&never_sharing()), true);
    let swarm = Swarm::new(&[("a.bin", 500_000)], 1).await;
    let file = app.out.join("content").join("a.bin");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, swarm.content.bytes_of(0)).unwrap();
    let mut add = item(TorrentSource::File(swarm.content.torrent.clone()), &app.out);
    add.use_existing = true;
    let id = app.service.add_torrent(add).await.unwrap().id;
    finished(&app, id).await;
    app.service.shutdown().await;
    let report = app.report();
    assert_eq!((report.bytes, report.completed), (0, 0));
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_finished_torrent_has_its_time() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let swarm = Swarm::with(&[("a.bin", 4_000_000)], 1, slow(300_000)).await;
    let app = open(dir.path(), Some(&never_sharing()), true);
    let id = app.run(&swarm).await;
    app.wait_for(id, "a saved time", |d| d.active_ms >= 1000).await;
    app.service.shutdown().await;
    let before = app.get(id).unwrap().active_ms;
    drop(app);

    let app = open(dir.path(), None, true);
    app.wait_for(id, "goes on", |d| d.status == Status::Downloading).await;
    swarm.limit(None);
    finished(&app, id).await;
    let spent = app.get(id).unwrap().active_ms;
    assert!(spent >= before, "{spent} after {before}");
    let report = app.report();
    assert_eq!((report.completed, report.active_ms), (1, spent));
    app.service.shutdown().await;
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_torrent_has_the_category_of_its_largest_file() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = open(dir.path(), Some(&never_sharing()), true);
    let files = [("e1.mkv", 300_000), ("e1.nfo", 1_000), ("extras.zip", 400_000)];
    let swarm = Swarm::with(&files, 1, PeerOptions::default()).await;
    let mut add = item(TorrentSource::File(swarm.content.torrent.clone()), &app.out);
    add.priorities = vec![NORMAL, NORMAL, SKIP];
    let id = app.service.add_torrent(add).await.unwrap().id;
    finished(&app, id).await;
    app.service.shutdown().await;
    assert_eq!(app.report().categories[0].category, "VIDEO");
    swarm.stop();
}
