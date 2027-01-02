//! How peers are greeted and reached, and what they are asked for first.

use std::num::NonZeroU32;
use std::path::Path;
use std::time::Duration;

use saganak_domain::settings::Settings;
use saganak_domain::torrent::{Encryption, PeerProtocol, PieceOrder};
use saganak_testkit::swarm::{Behaviour, Peer, PeerOptions, Swarm};
use saganak_torrent::command::{AddSpec, Command};
use saganak_torrent::config::{NetFacts, config_from};
use saganak_torrent::details::PeerRow;
use saganak_torrent::snapshot::EngineTorrentState;
use saganak_torrent::status::HashKey;
use saganak_torrent::storage::{HandleBudget, StorageRegistry};
use saganak_torrent::{EngineHandle, LeaseKind};

use crate::live::{spec, wait};

const SIZE: u64 = 1_000_000;

fn engine(settings: &Settings, data: &Path) -> EngineHandle {
    let facts = NetFacts {
        test: true,
        ..NetFacts::default()
    };
    EngineHandle::spawn(
        config_from(settings, &facts, data),
        StorageRegistry::new(HandleBudget::new(8)),
    )
}

fn encrypting(how: Encryption) -> Settings {
    Settings {
        torrent_encryption: how,
        ..Settings::default()
    }
}

async fn until(what: &str, done: impl Fn() -> bool) {
    let there = async {
        while !done() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    assert!(
        tokio::time::timeout(Duration::from_secs(15), there).await.is_ok(),
        "{what}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_peer_that_hangs_up_on_a_plain_greeting_gets_an_encrypted_one() {
    let hates = PeerOptions {
        behaviour: Behaviour::HatesPlain,
        ..PeerOptions::default()
    };
    let swarm = Swarm::with(&[("a.bin", SIZE)], 1, hates).await;
    let (data, root) = (
        saganak_tempdir::tempdir().expect("ok"),
        saganak_tempdir::tempdir().expect("ok"),
    );
    let engine = engine(&encrypting(Encryption::Prefer), data.path());
    let _lease = engine.lease(LeaseKind::Lookup(1));
    let add = Box::new(spec(&swarm, root.path()));
    engine.call(|r| Command::Add(add, r)).await.expect("added");
    until("greeted twice", || swarm.seeders[0].shown().plain.len() >= 2).await;
    assert_eq!(swarm.seeders[0].shown().plain[..2], [true, false]);
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nobody_is_greeted_plainly_when_encryption_is_required() {
    let swarm = Swarm::new(&[("a.bin", SIZE)], 1).await;
    let (data, root) = (
        saganak_tempdir::tempdir().expect("ok"),
        saganak_tempdir::tempdir().expect("ok"),
    );
    let engine = engine(&encrypting(Encryption::Require), data.path());
    let _lease = engine.lease(LeaseKind::Lookup(1));
    let add = Box::new(spec(&swarm, root.path()));
    engine.call(|r| Command::Add(add, r)).await.expect("added");
    until("greeted", || !swarm.seeders[0].shown().plain.is_empty()).await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    let shown = swarm.seeders[0].shown();
    assert!(shown.plain.iter().all(|plain| !plain), "{:?}", shown.plain);
    assert_eq!(shown.uploaded, 0);
    swarm.stop();
}

/// One engine shares with another, which has these settings; returns how the second saw the first.
async fn from_engine_to_engine(settings: &Settings) -> PeerRow {
    let swarm = Swarm::new(&[("a.bin", SIZE)], 0).await;
    let key = swarm.content.info_hash;
    let dirs: Vec<_> = (0..4).map(|_| saganak_tempdir::tempdir().expect("ok")).collect();
    std::fs::create_dir(dirs[1].path().join("Pack")).expect("ok");
    std::fs::copy(swarm.content.path("a.bin"), dirs[1].path().join("Pack/a.bin")).expect("ok");
    let sharing = engine(&Settings::default(), dirs[0].path());
    let _lease = sharing.lease(LeaseKind::Lookup(1));
    let mut add = spec(&swarm, dirs[1].path());
    add.placement.use_existing = true;
    sharing.call(|r| Command::Add(Box::new(add), r)).await.expect("added");
    wait(&sharing, key, |s| s.finished && s.state == EngineTorrentState::Live).await;

    let taking = engine(settings, dirs[2].path());
    let _other = taking.lease(LeaseKind::Lookup(1));
    let add = AddSpec {
        peers: vec![sharing.status().borrow().listen.expect("listening")],
        down_bps: NonZeroU32::new(200_000),
        ..spec(&swarm, dirs[3].path())
    };
    taking.call(|r| Command::Add(Box::new(add), r)).await.expect("added");
    wait(&taking, key, |s| s.have > 0 && !s.finished).await;
    let mut rows = taking.call(|r| Command::Peers(key, r)).await.expect("asked");
    wait(&taking, key, |s| s.finished).await;
    assert_eq!(
        std::fs::read(dirs[3].path().join("Pack/a.bin")).expect("ok"),
        swarm.content.bytes_of(0)
    );
    assert_eq!(rows.len(), 1, "{rows:?}");
    rows.remove(0)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn encrypted_peers_are_reached() {
    let row = from_engine_to_engine(&encrypting(Encryption::Require)).await;
    assert!(row.encrypted, "{row:?}");
    let row = from_engine_to_engine(&encrypting(Encryption::Prefer)).await;
    assert!(!row.encrypted, "both take a plain one: {row:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn utp_alone_works() {
    let utp = Settings {
        torrent_protocol: PeerProtocol::Utp,
        ..Settings::default()
    };
    let row = from_engine_to_engine(&utp).await;
    assert_eq!(row.kind.as_deref(), Some("µTP"));
}

/// The pieces a peer was asked for, each by its first request.
fn asked(peer: &Peer) -> Vec<u32> {
    let mut pieces = Vec::new();
    for block in peer.shown().requests {
        if !pieces.contains(&block.piece) {
            pieces.push(block.piece);
        }
    }
    pieces
}

/// Downloads three files of 40 pieces each from one peer and tells in which order it was asked.
async fn order_of(change: impl FnOnce(&mut AddSpec)) -> Vec<u32> {
    let file = 40 * u64::from(saganak_testkit::swarm::PIECE);
    let swarm = Swarm::new(&[("a.bin", file), ("b.bin", file), ("c.bin", file)], 1).await;
    swarm.limit(Some(600_000));
    let (data, root) = (
        saganak_tempdir::tempdir().expect("ok"),
        saganak_tempdir::tempdir().expect("ok"),
    );
    let engine = engine(&Settings::default(), data.path());
    let _lease = engine.lease(LeaseKind::Lookup(1));
    let mut add = spec(&swarm, root.path());
    change(&mut add);
    engine.call(|r| Command::Add(Box::new(add), r)).await.expect("added");
    wait(&engine, swarm.content.info_hash, |s| s.finished).await;
    let order = asked(&swarm.seeders[0]);
    assert_eq!(order.len(), 120);
    swarm.stop();
    order
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pieces_come_in_order_when_asked() {
    let order = order_of(|add| add.order = PieceOrder::Sequential { first_last: false }).await;
    assert!(order.is_sorted(), "{order:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_ends_of_files_come_first_when_asked() {
    let order = order_of(|add| add.order = PieceOrder::Sequential { first_last: true }).await;
    let place = |piece: u32| order.iter().position(|p| *p == piece).expect("asked for");
    for end in [0, 39, 40, 79, 80, 119] {
        assert!(place(end) < place(60), "{end} in {order:?}");
    }
    assert!(place(20) < place(60) && place(60) < place(100), "{order:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn files_with_a_high_priority_come_first() {
    let order = order_of(|add| add.priorities = vec![4, 4, 7]).await;
    // The very first pieces may be any, so the files are compared by where their pieces are on the whole.
    let places = |file: u32| -> usize {
        let places = order.iter().enumerate().filter(|(_, piece)| **piece / 40 == file);
        places.map(|(place, _)| place).sum()
    };
    assert!(places(2) < places(0).min(places(1)), "{order:?}");
}

async fn counted(engine: &EngineHandle, key: HashKey, expected: &[i32]) {
    let mut last = Vec::new();
    for _ in 0..100 {
        last = engine.call(|r| Command::Availability(key, r)).await.expect("asked");
        if last == expected {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("{last:?} instead of {expected:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_copies_of_each_piece_are_counted() {
    let silent = PeerOptions {
        behaviour: Behaviour::Refuses,
        ..PeerOptions::default()
    };
    let size = 40 * u64::from(saganak_testkit::swarm::PIECE);
    let mut swarm = Swarm::with(&[("a.bin", size)], 1, silent).await;
    swarm
        .add_seeder(PeerOptions {
            pieces: Some(15),
            ..silent
        })
        .await;
    let (data, root) = (
        saganak_tempdir::tempdir().expect("ok"),
        saganak_tempdir::tempdir().expect("ok"),
    );
    let engine = engine(&Settings::default(), data.path());
    let _lease = engine.lease(LeaseKind::Lookup(1));
    let key = swarm.content.info_hash;
    let add = Box::new(spec(&swarm, root.path()));
    engine.call(|r| Command::Add(add, r)).await.expect("added");
    let mut expected = vec![2; 15];
    expected.resize(40, 1);
    counted(&engine, key, &expected).await;
    swarm.stop();
}
