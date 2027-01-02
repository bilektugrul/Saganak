//! Torrents version 0.9.0 left behind go on in this one. `tests/update/leave_behind.rs` makes them with that version
//! itself, in the Updates workflow.

#![allow(clippy::unwrap_used)]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::common::{App, open, resume_limit};
use saganak_domain::download::{DownloadId, Status};
use saganak_domain::torrent::{FilePriority, PeerProtocol};
use saganak_testkit::swarm::{PIECE, Swarm, hex};

const FILES: [(&str, u64); 2] = [("film.bin", 6_000_000), ("extra.bin", 3_000_000)];

struct Left {
    app: App,
    id: DownloadId,
    swarm: Swarm,
    /// The pieces 0.9.0 said it had.
    had: BTreeSet<u32>,
}

fn place(case: &str) -> PathBuf {
    PathBuf::from(std::env::var("SAGANAK_OLD").unwrap()).join(case)
}

fn pieces() -> u32 {
    let total: u64 = FILES.iter().map(|(_, size)| size).sum();
    u32::try_from(total.div_ceil(u64::from(PIECE))).unwrap()
}

/// The map is the one of 0.9.0, or the copy it leaves when it doesn't end properly.
fn map(dir: &Path, hash: &str) -> BTreeSet<u32> {
    let session = dir.join("data").join("torrent").join("session");
    let read = |ending: &str| std::fs::read(session.join(format!("{hash}.{ending}")));
    let map = read("bitv").or_else(|_| read("bitv.keep")).unwrap();
    let has = |piece: &u32| map[*piece as usize / 8] & (0x80 >> (piece % 8)) != 0;
    (0..pieces()).filter(has).collect()
}

async fn opened(case: &str) -> Left {
    let dir = place(case);
    let swarm = Swarm::new(&FILES, 1).await;
    let had = map(&dir, &hex(&swarm.content.info_hash));
    let app = open(&dir, None, true);
    let settings = app.service.settings();
    assert_eq!(settings.torrent_protocol, PeerProtocol::TcpAndUtp);
    assert_eq!(settings.torrent_max_peers_per_torrent, 200);
    let all = app.service.downloads();
    assert_eq!(all.len(), 1, "{all:?}");
    Left {
        id: all[0].id,
        app,
        swarm,
        had,
    }
}

impl Left {
    /// Downloads the rest from a peer with everything, and returns the pieces it was asked for.
    async fn goes_on(&self) -> BTreeSet<u32> {
        let (app, id) = (&self.app, self.id);
        app.service.resume(&[id]);
        app.wait_for(id, "going on", |d| d.status == Status::Downloading).await;
        let peer = [self.swarm.seeders[0].addr.to_string()];
        assert_eq!(app.service.add_peers(id, &peer).await.unwrap().added, 1);
        app.wait_for(id, "finished", |d| {
            d.status == Status::Completed || d.status.is_seeding()
        })
        .await;
        self.is_whole().await;
        let shown = self.swarm.seeders[0].shown();
        shown.requests.iter().map(|block| block.piece).collect()
    }

    /// The last file gets its name shortly after the torrent is finished.
    async fn is_whole(&self) {
        let folder = self.app.out.join("content");
        for (i, (name, _)) in FILES.iter().enumerate() {
            let file = folder.join(name);
            for _ in 0..100 {
                if file.exists() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            assert!(
                std::fs::read(&file).unwrap() == self.swarm.content.bytes_of(i),
                "{name}"
            );
        }
    }

    async fn end(self) {
        self.app.service.shutdown().await;
        self.swarm.stop();
    }
}

async fn only_the_rest_is_fetched(case: &str) {
    let left = opened(case).await;
    assert!(
        left.had.len() > 100 && left.had.len() < pieces() as usize,
        "{}",
        left.had.len()
    );
    let missing: BTreeSet<u32> = (0..pieces()).filter(|p| !left.had.contains(p)).collect();
    assert_eq!(left.goes_on().await, missing);
    left.end().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs what 0.9.0 left behind"]
async fn a_torrent_closed_halfway_goes_on() {
    only_the_rest_is_fetched("closed").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs what 0.9.0 left behind"]
async fn a_paused_torrent_goes_on() {
    only_the_rest_is_fetched("paused").await;
}

/// What was on its way when 0.9.0 was killed is unknown, but not everything starts over.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs what 0.9.0 left behind"]
async fn a_killed_app_leaves_a_torrent_that_goes_on() {
    let left = opened("killed").await;
    let asked = left.goes_on().await;
    assert!(asked.len() < pieces() as usize - 100, "{} pieces", asked.len());
    left.end().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs what 0.9.0 left behind"]
async fn a_file_deselected_halfway_can_be_selected_again() {
    let left = opened("deselected").await;
    let again = [(0, FilePriority::Normal)];
    left.app.service.set_file_priorities(left.id, &again).await.unwrap();
    let asked = left.goes_on().await;
    assert!(asked.is_disjoint(&left.had), "fetched again what was there");
    left.end().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs what 0.9.0 left behind"]
async fn a_finished_torrent_stays_finished() {
    let left = opened("finished").await;
    left.app.service.resume(&[left.id]);
    tokio::time::sleep(Duration::from_secs(5)).await;
    let d = left.app.get(left.id).unwrap();
    assert!(d.status == Status::Completed || d.status.is_seeding(), "{d:?}");
    left.is_whole().await;
    assert!(left.app.disk.checked() <= resume_limit(2));
    left.end().await;
}
