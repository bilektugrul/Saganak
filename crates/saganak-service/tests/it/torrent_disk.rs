#![allow(clippy::unwrap_used)]

use std::sync::atomic::Ordering;
use std::time::Duration;

use crate::common::{open, quiet_settings, resume_limit};
use saganak_domain::download::Status;
use saganak_domain::settings::DeleteMode;
use saganak_domain::torrent::WaitReason;
use saganak_testkit::swarm::{SeederOptions, Swarm};

const SIZE: u64 = 4_000_000;
/// The guard looks every second in tests.
const NEXT_LOOK: Duration = Duration::from_secs(30);

async fn slow_swarm(upload_bps: u32) -> Swarm {
    Swarm::with(
        &[("a.bin", SIZE)],
        1,
        SeederOptions {
            upload_bps: Some(upload_bps),
            ..SeederOptions::default()
        },
    )
    .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_torrent_pauses_before_the_disk_fills_and_goes_on_with_room() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = open(dir.path(), Some(&quiet_settings()), true);
    let swarm = slow_swarm(150_000).await;
    app.disk.free.store(100_000_000, Ordering::SeqCst);
    let id = app.run(&swarm).await;
    let held = app
        .wait_within(id, "held", NEXT_LOOK, |d| d.status == Status::Paused)
        .await;
    assert_eq!(held.torrent.unwrap().wait, Some(WaitReason::DiskAlmostFull));
    assert!(held.failure.is_none());
    assert!(held.downloaded_bytes < SIZE);
    assert!(app.disk.quota.used.load(Ordering::SeqCst) < SIZE);

    let checked = app.disk.checked();
    app.disk.free.store(10_000_000_000, Ordering::SeqCst);
    swarm.limit(None);
    let done = app
        .wait_within(id, "goes on by itself", Duration::from_secs(90), |d| {
            d.status == Status::Completed
        })
        .await;
    assert_eq!(done.torrent.unwrap().wait, None);
    let read = app.disk.checked() - checked;
    assert!(read <= resume_limit(1), "resuming read {read} bytes");
    assert_eq!(
        std::fs::read(app.out.join("content/a.bin")).unwrap(),
        swarm.content.bytes_of(0)
    );
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_full_disk_pauses_without_an_error() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let settings = saganak_domain::settings::Settings {
        torrent_notify_added: true,
        ..quiet_settings()
    };
    let app = open(dir.path(), Some(&settings), true);
    let swarm = slow_swarm(1_500_000).await;
    // Enough room to keep running, too little for the guard to let it go on by itself.
    app.disk.free.store(700 * 1024 * 1024, Ordering::SeqCst);
    app.disk.quota.limit.store(SIZE / 2, Ordering::SeqCst);
    let mut events = app.service.subscribe();
    let id = app.run(&swarm).await;
    let held = app.wait_for(id, "held", |d| d.status == Status::Paused).await;
    assert_eq!(held.torrent.unwrap().wait, Some(WaitReason::DiskAlmostFull));
    assert!(held.failure.is_none());
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(app.get(id).unwrap().status, Status::Paused);
    assert_eq!(app.told.all(), ["added", "NoSpace"]);

    app.disk.quota.lift();
    app.service.resume(&[id]);
    app.wait_for(id, "finished", |d| d.status == Status::Completed).await;
    let sent_again = app.disk.quota.used.load(Ordering::SeqCst).saturating_sub(SIZE);
    assert!(sent_again <= SIZE / 4, "{sent_again} bytes downloaded twice");
    assert!(app.disk.checked() < SIZE, "read {}", app.disk.checked());
    while let Ok(event) = events.try_recv() {
        if let saganak_service::ServiceEvent::Changed(d) = event {
            assert_ne!(d.status, Status::Failed);
        }
    }
    assert_eq!(
        std::fs::read(app.out.join("content/a.bin")).unwrap(),
        swarm.content.bytes_of(0)
    );
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn deleting_right_away_leaves_no_files() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = open(dir.path(), Some(&quiet_settings()), true);
    let swarm = slow_swarm(150_000).await;
    let id = app.run(&swarm).await;
    let content = app.out.join("content");
    let files = || std::fs::read_dir(&content).map_or(0, Iterator::count);
    let appeared = async {
        while files() == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(30), appeared).await.unwrap();
    app.service.delete(&[id], DeleteMode::RecordAndFiles).await;
    assert_eq!(files(), 0);
    swarm.stop();
}
