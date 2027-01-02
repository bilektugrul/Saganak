#![allow(clippy::unwrap_used)]

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use crate::common::{App, item, open, quiet_settings, resume_limit};
use saganak_domain::download::{DownloadId, Status};
use saganak_domain::request::RequestOptions;
use saganak_domain::settings::{DeleteMode, Settings};
use saganak_domain::torrent::WaitReason;
use saganak_service::torrent::{TorrentAddError, TorrentSource};
use saganak_testkit::FileServer;
use saganak_testkit::swarm::{Announce, SeederOptions, Swarm, is_child, run_child};
use saganak_torrent::meta::{Rewrite, rewrite};

fn limited(upload_bps: u32) -> SeederOptions {
    SeederOptions {
        upload_bps: Some(upload_bps),
        ..SeederOptions::default()
    }
}

/// Announces the app sent, told from the seeders' by its client name.
fn ours(swarm: &Swarm) -> Vec<Announce> {
    let mut list = swarm.tracker.announces();
    list.retain(|a| a.query.contains("SG0"));
    list
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn files_links_and_magnets_all_finish() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = open(dir.path(), Some(&quiet_settings()), true);
    let server = FileServer::start().await;
    for (i, name) in ["file.bin", "link.bin", "magnet.bin"].into_iter().enumerate() {
        let swarm = Swarm::new(&[(name, 200_000)], 1).await;
        let out = app.out.join(i.to_string());
        let source = match i {
            0 => TorrentSource::File(swarm.content.torrent.clone()),
            1 => {
                server.put("/t.torrent", swarm.content.torrent.clone());
                TorrentSource::Url {
                    url: format!("{}/t.torrent", server.base()),
                    options: RequestOptions::default(),
                }
            }
            _ => {
                let magnet = format!("{}&x.pe={}", swarm.magnet(), swarm.seeders[0].addr);
                let lookup = app.service.torrent_lookup(&magnet).unwrap();
                tokio::time::timeout(Duration::from_secs(60), lookup.result)
                    .await
                    .unwrap()
                    .unwrap()
                    .unwrap();
                TorrentSource::Magnet(magnet)
            }
        };
        let id = app.service.add_torrent(item(source, &out)).await.unwrap().id;
        app.wait_for(id, name, |d| d.status == Status::Completed).await;
        assert!(app.known_file(id).contains(&swarm.tracker.url()), "the tracker is kept");
        assert_eq!(
            std::fs::read(out.join("content").join(name)).unwrap(),
            swarm.content.bytes_of(0)
        );
        swarm.stop();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pausing_silences_the_engine() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = open(dir.path(), Some(&quiet_settings()), true);
    let swarm = Swarm::with(&[("a.bin", 4_000_000)], 1, limited(200_000)).await;
    let id = app.run(&swarm).await;
    app.wait_for(id, "downloading", |d| d.downloaded_bytes > 0).await;
    app.service.pause(&[id]);
    app.wait_for(id, "paused", |d| d.status == Status::Paused).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(app.peers(id), 0);
    let after_pause = ours(&swarm);
    assert_eq!(after_pause.last().unwrap().event.as_deref(), Some("stopped"));
    // The tracker asks for an announce every five seconds.
    tokio::time::sleep(Duration::from_secs(7)).await;
    assert_eq!(ours(&swarm).len(), after_pause.len());

    let checked = app.disk.checked();
    swarm.limit(None);
    app.service.resume(&[id]);
    app.wait_for(id, "finished", |d| d.status == Status::Completed).await;
    let read = app.disk.checked().saturating_sub(checked);
    assert!(read <= resume_limit(1), "resuming read {read}");
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_folder_without_creation_dates_doesnt_stop_a_torrent_from_going_on() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = open(dir.path(), Some(&quiet_settings()), true);
    app.disk.dateless.store(true, Ordering::SeqCst);
    let swarm = Swarm::with(&[("a.bin", 4_000_000)], 1, limited(400_000)).await;
    let id = app.run(&swarm).await;
    for lost in [false, true] {
        app.wait_for(id, "downloading", |d| {
            d.status == Status::Downloading && d.downloaded_bytes > 0
        })
        .await;
        app.service.pause(&[id]);
        app.wait_for(id, "paused", |d| d.status == Status::Paused).await;
        assert_eq!(app.db.torrents().receipts(id).unwrap().len(), 1);
        if lost {
            app.db.torrents().clear_receipts(id).unwrap();
            swarm.limit(None);
        }
        app.service.resume(&[id]);
    }
    let done = app.wait_for(id, "finished", |d| d.status == Status::Completed).await;
    assert_eq!(done.torrent.unwrap().wait, None);
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn files_already_in_place_are_noticed_and_can_be_used_later() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = open(dir.path(), Some(&quiet_settings()), true);
    app.disk.dateless.store(true, Ordering::SeqCst);
    let swarm = Swarm::new(&[("a.bin", 100_000)], 1).await;
    let add = || item(TorrentSource::File(swarm.content.torrent.clone()), &app.out);
    let file = app.out.join("content/a.bin");
    let part = app.out.join("content/a.bin.part");
    std::fs::create_dir_all(app.out.join("content")).unwrap();
    std::fs::write(&part, b"old").unwrap();
    let refused = app.service.add_torrent(add()).await;
    assert!(
        matches!(&refused, Err(TorrentAddError::ExistingFiles { total: 1, .. })),
        "{refused:?}"
    );
    std::fs::remove_file(&part).unwrap();

    let mut paused = add();
    paused.start = false;
    let id = app.service.add_torrent(paused).await.unwrap().id;
    app.service.use_existing_files(&[id]);
    assert!(
        !app.get(id).unwrap().torrent.unwrap().use_existing,
        "it wasn't waiting for that"
    );
    std::fs::write(&file, b"old").unwrap();
    app.service.resume(&[id]);
    app.wait_for(id, "waiting", |d| {
        d.torrent.as_ref().unwrap().wait == Some(WaitReason::ForeignFiles)
    })
    .await;
    app.service.use_existing_files(&[id]);
    app.wait_for(id, "finished", |d| d.status == Status::Completed).await;
    assert_eq!(std::fs::read(&file).unwrap(), swarm.content.bytes_of(0));
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_torrents_own_files_are_deleted_where_no_creation_date_is_told() {
    for lost in [false, true] {
        let dir = saganak_tempdir::tempdir().unwrap();
        let app = open(dir.path(), Some(&quiet_settings()), true);
        app.disk.dateless.store(true, Ordering::SeqCst);
        let swarm = Swarm::new(&[("a.bin", 100_000), ("sub/b.bin", 100_000)], 1).await;
        let id = app.run(&swarm).await;
        app.wait_for(id, "finished", |d| d.status == Status::Completed).await;
        std::fs::write(app.out.join("content/notes.txt"), b"mine").unwrap();
        if lost {
            app.db.torrents().clear_receipts(id).unwrap();
        }
        app.service.delete(&[id], DeleteMode::RecordAndFiles).await;
        assert!(!app.out.join("content/a.bin").exists());
        assert!(!app.out.join("content/sub").exists());
        assert_eq!(std::fs::read(app.out.join("content/notes.txt")).unwrap(), b"mine");
        swarm.stop();
    }
}

async fn resumed_reads(files: &[(&str, u64)]) -> u64 {
    let dir = saganak_tempdir::tempdir().unwrap();
    let swarm = Swarm::with(files, 1, limited(2_000_000)).await;
    let total: u64 = files.iter().map(|(_, len)| len).sum();
    let id = {
        let app = open(dir.path(), Some(&quiet_settings()), true);
        let id = app.run(&swarm).await;
        app.wait_within(id, "half way", Duration::from_secs(180), |_| {
            app.service
                .torrent_live()
                .borrow()
                .get(&id)
                .is_some_and(|l| l.checking.is_none())
                && app.disk.quota.used.load(Ordering::SeqCst) > total / 2
        })
        .await;
        let closing = Instant::now();
        app.service.shutdown().await;
        assert!(closing.elapsed() < Duration::from_secs(10), "{:?}", closing.elapsed());
        id
    };
    let app = open(dir.path(), None, true);
    app.wait_within(id, "live again", Duration::from_secs(120), |d| {
        matches!(d.status, Status::Downloading | Status::Completed)
    })
    .await;
    let reads = app.disk.checked();
    swarm.limit(None);
    app.wait_within(id, "finished", Duration::from_secs(180), |d| {
        d.status == Status::Completed
    })
    .await;
    app.service.shutdown().await;
    swarm.stop();
    reads
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn opening_again_resumes_without_a_full_check() {
    let reads = resumed_reads(&[("a.bin", 8_000_000)]).await;
    assert!(reads <= resume_limit(1), "read {reads}");
}

/// Downloads part of `a.bin` with one setting for working names, then opens the app again with the other.
async fn reopened_with_other_names(dir: &std::path::Path, swarm: &Swarm, part: bool) -> (App, DownloadId) {
    let named = |torrent_part_extension| Settings {
        torrent_part_extension,
        ..quiet_settings()
    };
    let app = open(dir, Some(&named(part)), true);
    let id = app.run(swarm).await;
    app.wait_for(id, "downloading", |_| app.arrived(id) > 1_000_000).await;
    app.service.pause(&[id]);
    app.wait_for(id, "paused", |d| d.status == Status::Paused).await;
    app.service.shutdown().await;
    (open(dir, Some(&named(!part)), true), id)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_changed_working_name_keeps_what_was_fetched() {
    let renamed = async |part: bool| {
        let dir = saganak_tempdir::tempdir().unwrap();
        let swarm = Swarm::with(&[("a.bin", 4_000_000)], 1, limited(400_000)).await;
        let (app, id) = reopened_with_other_names(dir.path(), &swarm, part).await;
        swarm.limit(None);
        app.service.resume(&[id]);
        app.wait_for(id, "finished", |d| d.status == Status::Completed).await;
        let written = app.disk.quota.used.load(Ordering::SeqCst);
        assert!(written < 3_600_000, "wrote {written} again");
        let folder = app.out.join("content");
        assert_eq!(std::fs::read(folder.join("a.bin")).unwrap(), swarm.content.bytes_of(0));
        assert_eq!(std::fs::read_dir(folder).unwrap().count(), 1);
        swarm.stop();
    };
    tokio::join!(renamed(true), renamed(false));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_changed_working_name_spares_the_users_file() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let swarm = Swarm::with(&[("a.bin", 4_000_000)], 1, limited(400_000)).await;
    let (app, id) = reopened_with_other_names(dir.path(), &swarm, true).await;
    let folder = app.out.join("content");
    std::fs::write(folder.join("a.bin"), b"mine").unwrap();
    swarm.limit(None);
    app.service.resume(&[id]);
    app.wait_for(id, "finished", |d| d.status == Status::Completed).await;
    assert!(std::fs::read(folder.join("a.bin")).unwrap() == b"mine");
    assert!(std::fs::read(folder.join("a.bin.part")).unwrap() == swarm.content.bytes_of(0));
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn many_files_resume_with_a_bounded_check() {
    let names: Vec<String> = (0..2_000).map(|i| format!("d{}/f{i}.bin", i / 100)).collect();
    let files: Vec<(&str, u64)> = names.iter().map(|n| (n.as_str(), 5_000)).collect();
    let reads = resumed_reads(&files).await;
    assert!(reads <= resume_limit(2_000), "read {reads}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn local_trackers_and_peers_are_skipped() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let settings = Settings {
        torrent_lan_peers: false,
        ..quiet_settings()
    };
    let app = open(dir.path(), Some(&settings), false);
    let swarm = Swarm::new(&[("a.bin", 100_000)], 1).await;
    let magnet = format!("{}&x.pe={}", swarm.magnet(), swarm.seeders[0].addr);
    let lookup = app.service.torrent_lookup(&magnet).unwrap();
    let found = tokio::time::timeout(Duration::from_secs(5), lookup.result).await;
    assert!(!matches!(found, Ok(Ok(Ok(_)))), "a local peer sent the metadata");
    app.service.cancel_torrent_lookup(lookup.request).await;

    let id = app.run(&swarm).await;
    app.wait_for(id, "running", |d| d.status == Status::Downloading).await;
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert_eq!(app.peers(id), 0);
    assert_eq!(app.get(id).unwrap().downloaded_bytes, 0);
    assert_eq!(ours(&swarm).len(), 0);
    let log = app.log_text().await;
    assert!(log.contains("Tracker left out"), "{log}");
    app.service.shutdown().await;
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_engine_stops_after_the_last_torrent() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = open(dir.path(), Some(&quiet_settings()), true);
    let swarm = Swarm::new(&[("a.bin", 100_000)], 1).await;
    let id = app.run(&swarm).await;
    app.wait_for(id, "finished", |d| d.status == Status::Completed).await;
    let mut engine = app.service.torrent_engine();
    tokio::time::timeout(Duration::from_secs(10), engine.wait_for(|s| !s.running))
        .await
        .expect("the engine stops when idle")
        .unwrap();
    assert_eq!(engine.borrow().listen, None);
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_privacy_change_restarts_the_engine_and_the_torrent_goes_on() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = open(dir.path(), Some(&quiet_settings()), true);
    let swarm = Swarm::with(&[("a.bin", 8_000_000)], 1, limited(800_000)).await;
    let id = app.run(&swarm).await;
    app.wait_for(id, "downloading", |_| app.arrived(id) > 2_000_000).await;
    let mut engine = app.service.torrent_engine();
    assert_eq!(engine.borrow().listen, None);
    let checked = app.disk.checked();
    let changed = Instant::now();
    app.service.update_settings(|s| s.torrent_incoming = true);
    tokio::time::timeout(Duration::from_secs(10), engine.wait_for(|s| s.listen.is_some()))
        .await
        .expect("restarted")
        .unwrap();
    assert!(changed.elapsed() < Duration::from_secs(6), "{:?}", changed.elapsed());
    app.wait_for(id, "goes on", |d| d.status == Status::Downloading).await;
    let read = app.disk.checked().saturating_sub(checked);
    assert!(read <= resume_limit(1), "read {read}");
    swarm.limit(None);
    app.wait_for(id, "finished", |d| d.status == Status::Completed).await;
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn commands_answer_at_once_on_a_slow_disk() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = open(dir.path(), Some(&quiet_settings()), true);
    app.disk.delay.store(2_000, Ordering::SeqCst);
    let swarm = Swarm::new(&[("a.bin", 2_000_000)], 1).await;
    let id = app.run(&swarm).await;
    app.wait_for(id, "downloading", |d| d.status == Status::Downloading)
        .await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    let asked = Instant::now();
    app.service.pause(&[id]);
    let _ = app.service.downloads();
    assert!(asked.elapsed() < Duration::from_millis(500), "{:?}", asked.elapsed());
    app.wait_within(id, "paused", Duration::from_secs(5), |d| d.status == Status::Paused)
        .await;
    app.disk.delay.store(0, Ordering::SeqCst);
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_adapter_holds_lookups_too() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let settings = Settings {
        bind_address: "10.8.0.2".into(),
        ..quiet_settings()
    };
    let app = open(dir.path(), Some(&settings), true);
    let magnet = format!("magnet:?xt=urn:btih:{}", "ab".repeat(20));
    assert!(matches!(
        app.service.torrent_lookup(&magnet),
        Err(TorrentAddError::Lookup(_))
    ));
    assert!(app.service.torrent_status().is_none(), "no engine behind a closed gate");
    let swarm = Swarm::new(&[("a.bin", 1_000)], 0).await;
    let id = app.run(&swarm).await;
    let held = app.wait_for(id, "held", |d| d.status == Status::WaitingNetwork).await;
    assert_eq!(held.torrent.unwrap().wait, Some(WaitReason::BindUnsupported));
    assert!(app.service.torrent_status().is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn torrents_stay_on_the_adapter_chosen_for_them() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let settings = Settings {
        torrent_bind_adapter: Some("no-such-device".into()),
        torrent_allow_direct: true,
        ..quiet_settings()
    };
    let app = open(dir.path(), Some(&settings), true);
    let swarm = Swarm::new(&[("a.bin", 100_000)], 1).await;
    let id = app.run(&swarm).await;
    let held = app.wait_for(id, "held", |d| d.status == Status::WaitingNetwork).await;
    let linux = cfg!(target_os = "linux");
    let why = if linux {
        WaitReason::AdapterGone
    } else {
        WaitReason::BindUnsupported
    };
    assert_eq!(held.torrent.unwrap().wait, Some(why));
    assert!(app.service.torrent_status().is_none(), "no engine without its adapter");
    if linux {
        app.service
            .update_settings(|s| s.torrent_bind_adapter = Some("lo".into()));
        app.wait_for(id, "finished", |d| d.status == Status::Completed).await;
        assert!(!swarm.tracker.announces().is_empty(), "trackers are reached too");
    }
    app.service.shutdown().await;
    swarm.stop();
}

#[test]
fn killed_app() {
    if !is_child("torrent_accept::killed_app") {
        return;
    }
    let dir = std::path::PathBuf::from(std::env::var("APP_DIR").unwrap());
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let app = open(&dir, Some(&quiet_settings()), true);
        let torrent = std::fs::read(dir.join("t.torrent")).unwrap();
        let added = app
            .service
            .add_torrent(item(TorrentSource::File(torrent), &app.out))
            .await;
        assert!(added.is_ok());
        tokio::time::sleep(Duration::from_secs(120)).await;
    });
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_kill_after_the_last_piece_leaves_no_part_file() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let swarm = Swarm::new(&[("a.bin", 3_000_000)], 1).await;
    std::fs::write(dir.path().join("t.torrent"), &swarm.content.torrent).unwrap();
    let mut child = run_child(
        "torrent_accept::killed_app",
        &[("APP_DIR", dir.path().to_str().unwrap())],
    );
    let whole = swarm.content.bytes_of(0);
    let folder = dir.path().join("torrents/content");
    let started = Instant::now();
    let complete = |name: &str| std::fs::read(folder.join(name)).is_ok_and(|b| b == whole);
    while !complete("a.bin.part") && !complete("a.bin") {
        assert!(started.elapsed() < Duration::from_secs(90), "the child never finished");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    child.kill().unwrap();
    child.wait().unwrap();

    let app = open(dir.path(), None, true);
    let id = app.service.downloads()[0].id;
    app.wait_for(id, "finished", |d| d.status == Status::Completed).await;
    assert!(complete("a.bin"));
    assert!(!folder.join("a.bin.part").exists());
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_unclean_exit_is_noticed_once() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let swarm = Swarm::with(&[("a.bin", 4_000_000)], 1, limited(100_000)).await;
    std::fs::write(dir.path().join("t.torrent"), &swarm.content.torrent).unwrap();
    let mut child = run_child(
        "torrent_accept::killed_app",
        &[("APP_DIR", dir.path().to_str().unwrap())],
    );
    let part = dir.path().join("torrents/content/a.bin.part");
    let started = Instant::now();
    while !part.exists() {
        assert!(started.elapsed() < Duration::from_secs(90), "the child never started");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    child.kill().unwrap();
    child.wait().unwrap();
    let app = open(dir.path(), None, true);
    assert_eq!(unclean_notices(&app).await, 1);
    app.service.shutdown().await;
    drop(app);
    let app = open(dir.path(), None, true);
    assert_eq!(unclean_notices(&app).await, 1, "a clean exit isn't reported");
    app.service.shutdown().await;
    swarm.stop();
}

async fn unclean_notices(app: &App) -> usize {
    app.log_text().await.matches("didn't close properly").count()
}

fn files_with(dir: &std::path::Path, text: &[u8]) -> Vec<std::path::PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.extend(files_with(&path, text));
        } else if std::fs::read(&path).is_ok_and(|b| b.windows(text.len()).any(|w| w == text)) {
            found.push(path);
        }
    }
    found
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_passkey_reaches_its_tracker_but_no_engine_file() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = open(dir.path(), Some(&quiet_settings()), true);
    let swarm = Swarm::new(&[("a.bin", 200_000)], 1).await;
    let tiers = [vec![format!("{}?passkey=SECRETKEY", swarm.tracker.url())]];
    let own = Rewrite {
        trackers: &tiers,
        web_seeds: &[],
    };
    let torrent = rewrite(&swarm.content.torrent, &own).unwrap();
    let id = app
        .service
        .add_torrent(item(TorrentSource::File(torrent), &app.out))
        .await
        .unwrap()
        .id;
    app.wait_for(id, "finished", |d| d.status == Status::Completed).await;
    assert!(ours(&swarm).iter().any(|a| a.query.contains("passkey=SECRETKEY")));
    app.service.shutdown().await;
    let leaked = files_with(&dir.path().join("data"), b"SECRETKEY");
    assert!(leaked.is_empty(), "{leaked:?}");
    swarm.stop();
}
