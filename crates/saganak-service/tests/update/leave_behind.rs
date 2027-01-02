//! Leaves torrents in `SAGANAK_OLD` as version 0.9.0 does, for `torrent_update.rs`. The Updates workflow puts it among
//! that version's own tests; it is no part of this one's.

#![allow(clippy::unwrap_used)]

use std::path::PathBuf;
use std::sync::atomic::Ordering;

use crate::common::{App, open, quiet_settings};
use saganak_domain::download::{DownloadId, Status};
use saganak_domain::torrent::FilePriority;
use saganak_testkit::swarm::{SeederOptions, Swarm};

/// The same as in `torrent_update.rs`.
const FILES: [(&str, u64); 2] = [("film.bin", 6_000_000), ("extra.bin", 3_000_000)];

async fn start(case: &str) -> (App, DownloadId, Swarm) {
    let dir = PathBuf::from(std::env::var("SAGANAK_OLD").unwrap()).join(case);
    std::fs::create_dir_all(&dir).unwrap();
    let app = open(&dir, Some(&quiet_settings()), true);
    let slow = SeederOptions {
        upload_bps: Some(800_000),
        ..SeederOptions::default()
    };
    let swarm = Swarm::with(&FILES, 1, slow).await;
    let id = app.run(&swarm).await;
    (app, id, swarm)
}

async fn written(app: &App, bytes: u64) {
    while app.disk.quota.used.load(Ordering::SeqCst) < bytes {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn closed() {
    let (app, _, swarm) = start("closed").await;
    written(&app, 3_000_000).await;
    app.service.shutdown().await;
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn paused() {
    let (app, id, swarm) = start("paused").await;
    written(&app, 3_000_000).await;
    app.service.pause(&[id]);
    app.wait_for(id, "paused", |d| d.status == Status::Paused).await;
    app.service.shutdown().await;
    swarm.stop();
}

/// The film is deselected halfway, and the rest finished.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn deselected() {
    let (app, id, swarm) = start("deselected").await;
    written(&app, 3_000_000).await;
    app.service
        .set_file_priorities(id, &[(0, FilePriority::Skip)])
        .await
        .unwrap();
    swarm.limit(None);
    app.wait_for(id, "the rest", |d| d.finished_at.is_some()).await;
    app.service.shutdown().await;
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn finished() {
    let (app, id, swarm) = start("finished").await;
    swarm.limit(None);
    app.wait_for(id, "finished", |d| d.finished_at.is_some()).await;
    app.service.shutdown().await;
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn killed() {
    let (app, _, _swarm) = start("killed").await;
    written(&app, 3_000_000).await;
    std::process::abort();
}
