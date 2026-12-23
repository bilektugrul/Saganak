#![cfg(feature = "torrent")]
#![allow(clippy::unwrap_used)]

mod common;

use std::time::{Duration, Instant};

use common::{item, open, quiet_settings};
use saganak_domain::download::{Download, Status};
use saganak_domain::queues::Queue;
use saganak_domain::settings::Settings;
use saganak_domain::torrent::{InfoHash, TorrentSpec};
use saganak_service::ServiceEvent;
use saganak_service::torrent::TorrentSource;
use saganak_store::Database;
use saganak_testkit::swarm::{PIECE, Swarm, make_content};
use tokio::sync::broadcast::error::RecvError;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ten_thousand_torrents_open_quickly_without_an_engine() {
    let dir = saganak_tempdir::tempdir().unwrap();
    {
        let db = Database::open(dir.path().join("saganak.db")).unwrap();
        let rows: Vec<Download> = (0..10_000_u32)
            .map(|i| {
                let mut hash = [0; 20];
                hash[..4].copy_from_slice(&i.to_le_bytes());
                let mut d = Download::new("magnet:?", format!("t{i}"), i64::from(i));
                d.torrent = Some(TorrentSpec {
                    hash: Some(InfoHash::v1(hash)),
                    ..TorrentSpec::default()
                });
                d.status = if i < 100 { Status::Queued } else { Status::Paused };
                d.queue = Some("later".into());
                d
            })
            .collect();
        for row in &rows {
            db.downloads().insert(row).unwrap();
        }
    }
    let settings = Settings {
        queues: vec![Queue {
            name: "later".into(),
            paused: true,
            ..Queue::default()
        }],
        ..quiet_settings()
    };
    let started = Instant::now();
    let app = open(dir.path(), Some(&settings), true);
    assert_eq!(app.service.downloads().len(), 10_000);
    assert!(started.elapsed() < Duration::from_secs(20), "{:?}", started.elapsed());
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(app.service.torrent_status().is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn thousands_of_files_change_the_list_rarely() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = open(dir.path(), Some(&quiet_settings()), true);
    let names: Vec<String> = (0..3_000).map(|i| format!("d{}/f{i}.bin", i / 100)).collect();
    let files: Vec<(&str, u64)> = names.iter().map(|n| (n.as_str(), 1_000)).collect();
    let swarm = Swarm::new(&files, 1).await;
    let mut events = app.service.subscribe();
    let id = app.run(&swarm).await;
    let count = tokio::spawn(async move {
        let mut changes = 0_u64;
        loop {
            match events.recv().await {
                Ok(ServiceEvent::Changed(d)) if d.id == id => {
                    changes += 1;
                    if d.status == Status::Completed {
                        return changes;
                    }
                }
                Ok(_) => {}
                Err(RecvError::Lagged(missed)) => changes += missed,
                Err(e) => panic!("{e}"),
            }
        }
    });
    let changes = tokio::time::timeout(Duration::from_secs(600), count)
        .await
        .unwrap()
        .unwrap();
    assert!(changes < 50, "{changes}");
    let receipts = || app.db.torrents().receipts(id).unwrap().len();
    let stored = async {
        while receipts() < 3_000 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    let waited = tokio::time::timeout(Duration::from_secs(10), stored).await;
    assert!(waited.is_ok(), "{}", receipts());
    swarm.stop();
}

/// This process's memory, on Linux only.
fn memory() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find_map(|l| l.strip_prefix("VmRSS:"))?;
    line.trim()
        .trim_end_matches(" kB")
        .parse::<u64>()
        .ok()
        .map(|kb| kb * 1024)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[cfg_attr(not(target_os = "linux"), ignore = "reads its memory from /proc")]
async fn a_thousand_paused_torrents_stay_light() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let settings = Settings {
        torrent_max_downloads: 50,
        torrent_max_active: 0,
        ..quiet_settings()
    };
    let app = open(dir.path(), Some(&settings), true);
    let mut ids = Vec::new();
    for i in 0..1_000_u64 {
        let content = make_content(&[("a.bin", 1_000 + i)], PIECE, &[]);
        let out = app.out.join(i.to_string());
        let added = app
            .service
            .add_torrent(item(TorrentSource::File(content.torrent.clone()), &out))
            .await;
        ids.push(added.unwrap().id);
        if ids.len() % 50 == 0 {
            for id in &ids[ids.len() - 50..] {
                app.wait_for(*id, "running", |d| d.status == Status::Downloading).await;
            }
            app.service.pause(&ids[ids.len() - 50..]);
            for id in &ids[ids.len() - 50..] {
                app.wait_for(*id, "paused", |d| d.status == Status::Paused).await;
            }
        }
    }
    let used = memory().unwrap();
    assert!(used < 300 * 1024 * 1024, "{used}");
    app.service.shutdown().await;
}
