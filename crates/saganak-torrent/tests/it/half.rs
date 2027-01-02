//! Torrents that were left unfinished, by 0.9.0 or by this version, and go on.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::{Arc, Mutex};

use saganak_domain::settings::Settings;
use saganak_domain::torrent::TorrentFiles;
use saganak_testkit::swarm::{PIECE, Swarm, hex};
use saganak_torrent::command::Command;
use saganak_torrent::config::{NetFacts, config_from};
use saganak_torrent::snapshot::EngineTorrentState;
use saganak_torrent::storage::{HandleBudget, StorageRegistry};
use saganak_torrent::{EngineHandle, LeaseKind};

use crate::live::{engine, renamed, spec, wait};

const PIECES: u32 = 90;
const HERE: u32 = 30;
const SIZE: u64 = PIECES as u64 * PIECE as u64 - 5_000;

/// The map as 0.9.0 wrote it: the first piece in the highest bit, and nothing else in the file.
fn map(has: impl Fn(u32) -> bool) -> Vec<u8> {
    let mut map = vec![0; PIECES.div_ceil(8) as usize];
    for piece in (0..PIECES).filter(|p| has(*p)) {
        map[piece as usize / 8] |= 0x80 >> (piece % 8);
    }
    map
}

fn session(data: &Path) -> std::path::PathBuf {
    let dir = data.join("torrent").join("session");
    std::fs::create_dir_all(&dir).expect("ok");
    dir
}

/// A file as long as it is going to be, with only its first pieces.
fn half(swarm: &Swarm, root: &Path) {
    let mut bytes = swarm.content.bytes_of(0);
    bytes[(HERE * PIECE) as usize..].fill(0);
    std::fs::create_dir_all(root.join("Pack")).expect("ok");
    std::fs::write(root.join("Pack/a.bin.part"), bytes).expect("ok");
}

/// Goes on from what `leave` wrote for a torrent with its first `HERE` pieces on the disk, and returns the pieces the
/// peer was asked for.
async fn goes_on(doubted: bool, leave: impl FnOnce(&Path, &str)) -> BTreeSet<u32> {
    let swarm = Swarm::new(&[("a.bin", SIZE)], 1).await;
    let (data, root) = (
        saganak_tempdir::tempdir().expect("ok"),
        saganak_tempdir::tempdir().expect("ok"),
    );
    let key = swarm.content.info_hash;
    leave(&session(data.path()), &hex(&key));
    half(&swarm, root.path());
    let facts = NetFacts {
        test: true,
        doubted,
        ..NetFacts::default()
    };
    let engine = EngineHandle::spawn(
        config_from(&Settings::default(), &facts, data.path()),
        StorageRegistry::new(HandleBudget::new(8)),
    );
    let _lease = engine.lease(LeaseKind::Lookup(1));
    let mut add = spec(&swarm, root.path());
    add.placement.part_ext = true;
    engine.call(|r| Command::Add(Box::new(add), r)).await.expect("added");
    wait(&engine, key, |s| s.finished && s.state == EngineTorrentState::Live).await;
    let file = root.path().join("Pack/a.bin");
    renamed(&file).await;
    assert!(std::fs::read(&file).expect("ok") == swarm.content.bytes_of(0));
    let asked = swarm.seeders[0].shown().requests.iter().map(|b| b.piece).collect();
    swarm.stop();
    asked
}

fn missing() -> BTreeSet<u32> {
    (HERE..PIECES).collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_torrent_0_9_0_left_halfway_goes_on() {
    let asked = goes_on(false, |dir, hash| {
        std::fs::write(dir.join(format!("{hash}.bitv")), map(|p| p < HERE)).expect("ok");
        for old in ["session.json", &format!("{hash}.torrent")] {
            std::fs::write(dir.join(old), b"{}").expect("ok");
        }
    });
    assert_eq!(asked.await, missing());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_map_a_crash_of_0_9_0_left_as_a_copy_is_used() {
    let asked = goes_on(true, |dir, hash| {
        std::fs::write(dir.join(format!("{hash}.bitv.keep")), map(|p| p < HERE)).expect("ok");
    });
    assert_eq!(asked.await, missing());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn without_a_map_what_is_on_the_disk_still_counts() {
    assert_eq!(goes_on(false, |_, _| {}).await, missing());
    let cut = goes_on(false, |dir, hash| {
        std::fs::write(dir.join(format!("{hash}.bitv")), [0xFF; 3]).expect("ok");
    });
    assert_eq!(cut.await, missing(), "a map of the wrong length");
}

/// The map was written and the data not, as after a power cut.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn after_a_crash_a_map_that_promises_too_much_is_found_out() {
    let asked = goes_on(true, |dir, hash| {
        std::fs::write(dir.join(format!("{hash}.bitv")), map(|p| p < HERE || p == 61)).expect("ok");
    });
    assert_eq!(asked.await, missing());
}

/// 0.9.0 put what came of a file into the parts folder from the moment it was deselected.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_file_0_9_0_tore_apart_loses_nothing() {
    let swarm = Swarm::new(&[("a.bin", SIZE)], 0).await;
    let (data, root) = (
        saganak_tempdir::tempdir().expect("ok"),
        saganak_tempdir::tempdir().expect("ok"),
    );
    let key = swarm.content.info_hash;
    std::fs::write(session(data.path()).join(format!("{}.bitv", hex(&key))), map(|_| true)).expect("ok");
    half(&swarm, root.path());
    let engine = engine(data.path());
    let _lease = engine.lease(LeaseKind::Lookup(1));
    let mut add = spec(&swarm, root.path());
    add.placement.part_ext = true;
    let at = (HERE * PIECE) as usize;
    let rest = &swarm.content.bytes_of(0)[at..];
    add.placement.parts.write(0, at as u64, rest).expect("ok");
    engine.call(|r| Command::Add(Box::new(add), r)).await.expect("added");
    wait(&engine, key, |s| s.finished).await;
    let file = root.path().join("Pack/a.bin");
    renamed(&file).await;
    assert!(std::fs::read(&file).expect("ok") == swarm.content.bytes_of(0));
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn blocks_of_an_unfinished_piece_survive_a_restart() {
    const LARGE: u32 = 1 << 20;
    const BLOCKS: usize = 64;
    let swarm = Swarm::in_pieces(&[("a.bin", LARGE.into())], LARGE).await;
    swarm.limit(Some(150_000));
    let (data, root) = (
        saganak_tempdir::tempdir().expect("ok"),
        saganak_tempdir::tempdir().expect("ok"),
    );
    let key = swarm.content.info_hash;
    let add = || {
        let mut add = spec(&swarm, root.path());
        add.placement.part_ext = true;
        Box::new(add)
    };
    let first = engine(data.path());
    let lease = first.lease(LeaseKind::Lookup(1));
    first.call(|r| Command::Add(add(), r)).await.expect("added");
    let before = wait(&first, key, |s| s.arriving > 200_000).await;
    assert_eq!(before.have, 0, "the only piece isn't whole");
    first.call(Command::Stop).await.expect("stopped");
    drop((lease, first));
    let asked_before = swarm.seeders[0].shown().requests.len();

    swarm.limit(None);
    let second = engine(data.path());
    let _lease = second.lease(LeaseKind::Lookup(1));
    second.call(|r| Command::Add(add(), r)).await.expect("added");
    wait(&second, key, |s| s.finished).await;
    let file = root.path().join("Pack/a.bin");
    renamed(&file).await;
    assert!(std::fs::read(&file).expect("ok") == swarm.content.bytes_of(0));
    let again = swarm.seeders[0].shown().requests.len() - asked_before;
    assert!(again <= BLOCKS - 200_000 / (16 * 1024), "{again} blocks were asked for");
    swarm.stop();
}

/// A file nobody wants shares a piece with one that is; its part of it stays where it was kept.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_file_selected_after_a_restart_is_whole() {
    let swarm = Swarm::new(&[("a.bin", 100_000), ("b.bin", 200_000)], 1).await;
    let (data, root) = (
        saganak_tempdir::tempdir().expect("ok"),
        saganak_tempdir::tempdir().expect("ok"),
    );
    let key = swarm.content.info_hash;
    let files = Arc::new(Mutex::new(TorrentFiles::default()));
    for wanted in [[0].as_slice(), &[0, 1]] {
        let engine = engine(data.path());
        let _lease = engine.lease(LeaseKind::Lookup(1));
        let mut add = spec(&swarm, root.path());
        add.placement.part_ext = true;
        add.placement.files = Arc::clone(&files);
        add.wanted = wanted.iter().copied().collect();
        engine.call(|r| Command::Add(Box::new(add), r)).await.expect("added");
        wait(&engine, key, |s| s.finished && s.state == EngineTorrentState::Live).await;
        renamed(&root.path().join("Pack").join(["a.bin", "b.bin"][wanted.len() - 1])).await;
        engine.call(Command::Stop).await.expect("stopped");
    }
    let folder = root.path().join("Pack");
    assert!(std::fs::read(folder.join("a.bin")).expect("ok") == swarm.content.bytes_of(0));
    assert!(std::fs::read(folder.join("b.bin")).expect("ok") == swarm.content.bytes_of(1));
    swarm.stop();
}
