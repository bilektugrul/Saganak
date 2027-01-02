use std::collections::BTreeSet;
use std::num::NonZeroU32;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use saganak_domain::settings::Settings;
use saganak_domain::torrent::{RelPath, TorrentFiles};
use saganak_testkit::swarm::Swarm;
use saganak_torrent::command::{AddSpec, Command};
use saganak_torrent::config::{NetFacts, config_from};
use saganak_torrent::snapshot::{EngineTorrentState, TorrentSnapshot};
use saganak_torrent::status::HashKey;
use saganak_torrent::storage::{HandleBudget, Parts, PathBackend, StorageRegistry, TorrentPlacement};
use saganak_torrent::{EngineHandle, LeaseKind};

fn spec(swarm: &Swarm, root: &std::path::Path, paused: bool) -> AddSpec {
    let names: Vec<String> = swarm.content.files.iter().map(|(n, _)| n.clone()).collect();
    let wanted: BTreeSet<u32> = (0..u32::try_from(names.len()).expect("few")).collect();
    AddSpec {
        key: swarm.content.info_hash,
        bytes: Arc::new(swarm.content.torrent.clone()),
        placement: TorrentPlacement {
            backend: Arc::new(PathBackend::new(root)),
            paths: names.iter().map(|n| Some(RelPath::from_parts(&["Pack", n]))).collect(),
            wanted: Arc::new(RwLock::new(wanted.clone())),
            files: Arc::new(Mutex::new(TorrentFiles::default())),
            own: BTreeSet::new(),
            parts: Parts::new(root.join(".parts")),
            part_ext: false,
            use_existing: false,
            preallocate: false,
        },
        wanted,
        open: None,
        priorities: Vec::new(),
        order: saganak_domain::torrent::PieceOrder::Default,
        paused,
        peers: swarm.seeders.iter().map(|s| s.addr).collect(),
        down_bps: None,
        up_bps: None,
        peer_limit: 0,
    }
}

async fn wait(engine: &EngineHandle, key: HashKey, what: impl Fn(&TorrentSnapshot) -> bool) -> TorrentSnapshot {
    let mut rx = engine.snapshots();
    let found = tokio::time::timeout(Duration::from_secs(30), rx.wait_for(|s| s.get(&key).is_some_and(&what)));
    let Ok(found) = found.await else {
        panic!("in time: {:?}", engine.snapshots().borrow().get(&key));
    };
    found.expect("engine alive").get(&key).cloned().expect("there")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn add_pause_leave_and_come_back_without_a_check() {
    let swarm = Swarm::new(&[("a.bin", 120_000), ("b.bin", 40_000)], 1).await;
    let data = saganak_tempdir::tempdir().expect("ok");
    let root = saganak_tempdir::tempdir().expect("ok");
    let facts = NetFacts {
        test: true,
        ..NetFacts::default()
    };
    let engine = EngineHandle::spawn(
        config_from(&Settings::default(), &facts, data.path()),
        StorageRegistry::new(HandleBudget::new(8)),
    );
    let _lease = engine.lease(LeaseKind::Lookup(1));
    let key = swarm.content.info_hash;

    let empty = AddSpec {
        wanted: BTreeSet::new(),
        ..spec(&swarm, root.path(), false)
    };
    assert!(engine.call(|r| Command::Add(Box::new(empty), r)).await.is_err());

    engine
        .call(|r| Command::Add(Box::new(spec(&swarm, root.path(), false)), r))
        .await
        .expect("added");
    let done = wait(&engine, key, |s| s.finished && s.state == EngineTorrentState::Live).await;
    assert_eq!(done.have, 160_000);
    assert_eq!(
        std::fs::read(root.path().join("Pack/a.bin")).expect("ok"),
        swarm.content.bytes_of(0)
    );

    engine.call(|r| Command::Pause(key, r)).await.expect("paused");
    wait(&engine, key, |s| s.state == EngineTorrentState::Paused).await;
    assert!(engine.registry.handles.is_empty(), "pausing closes the files");
    engine.call(|r| Command::Resume(key, r)).await.expect("resumed");
    wait(&engine, key, |s| s.state == EngineTorrentState::Live && s.finished).await;

    engine.call(|r| Command::Release(key, r)).await.expect("released");
    assert!(engine.snapshots().borrow().get(&key).is_none());
    let bitv = data
        .path()
        .join("torrent/session")
        .join(format!("{}.bitv", saganak_torrent::bitv::hex(&key)));
    assert!(bitv.exists(), "resume data kept");
    std::fs::write(root.path().join("Pack/b.bin"), vec![0; 40_000]).expect("ok");
    engine
        .call(|r| Command::Add(Box::new(spec(&swarm, root.path(), true)), r))
        .await
        .expect("back");
    let back = wait(&engine, key, |s| s.state == EngineTorrentState::Paused).await;
    assert_eq!(
        back.have, 160_000,
        "the resume data was trusted, nothing was read again"
    );

    engine.call(|r| Command::Remove(key, r)).await.expect("removed");
    assert!(!bitv.exists(), "removing forgets the resume data");
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_unfinished_piece_already_counts_as_arriving() {
    let swarm = Swarm::in_pieces(&[("a.bin", 1_500_000)], 1024 * 1024).await;
    let data = saganak_tempdir::tempdir().expect("ok");
    let root = saganak_tempdir::tempdir().expect("ok");
    let facts = NetFacts {
        test: true,
        ..NetFacts::default()
    };
    let engine = EngineHandle::spawn(
        config_from(&Settings::default(), &facts, data.path()),
        StorageRegistry::new(HandleBudget::new(8)),
    );
    let _lease = engine.lease(LeaseKind::Lookup(1));
    let key = swarm.content.info_hash;
    let add = AddSpec {
        down_bps: NonZeroU32::new(250_000),
        ..spec(&swarm, root.path(), false)
    };
    engine.call(|r| Command::Add(Box::new(add), r)).await.expect("added");
    let first = wait(&engine, key, |s| s.arriving >= 200_000).await;
    assert_eq!(first.have, 0, "no piece is complete yet");
    let map = engine.call(|r| Command::Pieces(key, r)).await.expect("pieces");
    assert_ne!(map.arriving.len(), 0);
    let here = |piece: u32| map.have[piece as usize / 8] & (0x80 >> (piece % 8)) != 0;
    assert!(map.arriving.iter().all(|p| *p < map.total && !here(*p)));
    let done = wait(&engine, key, |s| s.finished).await;
    assert_eq!((done.have, done.arriving), (1_500_000, 0));
    // A piece counts as here a moment before the storage is told.
    let started = std::time::Instant::now();
    loop {
        let map = engine.call(|r| Command::Pieces(key, r)).await.expect("pieces");
        if map.arriving.is_empty() {
            break;
        }
        assert!(started.elapsed().as_secs() < 30, "no piece is on its way any more");
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_magnet_brings_its_metadata_and_can_be_cancelled() {
    use saganak_torrent::lookup::LookupProgress;
    let swarm = Swarm::new(&[("a.bin", 60_000)], 1).await;
    let data = saganak_tempdir::tempdir().expect("ok");
    let facts = NetFacts {
        test: true,
        ..NetFacts::default()
    };
    let engine = EngineHandle::spawn(
        config_from(&Settings::default(), &facts, data.path()),
        StorageRegistry::new(HandleBudget::new(8)),
    );
    let _lease = engine.lease(LeaseKind::Lookup(1));
    let mut magnet = saganak_domain::torrent::magnet::parse(&swarm.magnet()).expect("a magnet");
    magnet.trackers.clear();
    magnet.peers = vec![swarm.seeders[0].addr];

    let (progress, _seen) = tokio::sync::watch::channel(LookupProgress::default());
    let bytes = engine
        .call(|r| Command::Lookup {
            request: 1,
            magnet: Box::new(magnet.clone()),
            progress,
            reply: r,
        })
        .await
        .expect("metadata");
    let meta = saganak_torrent::meta::read(&bytes, &saganak_torrent::meta::ReadLimits::default()).expect("valid");
    assert_eq!(meta.hash.v1, Some(swarm.content.info_hash));

    let mut nobody = magnet;
    nobody.peers.clear();
    let (progress, _seen) = tokio::sync::watch::channel(LookupProgress::default());
    let pending = {
        let engine = engine.clone();
        tokio::spawn(async move {
            engine
                .call(|r| Command::Lookup {
                    request: 2,
                    magnet: Box::new(nobody),
                    progress,
                    reply: r,
                })
                .await
        })
    };
    tokio::time::sleep(Duration::from_millis(300)).await;
    engine.send(Command::CancelLookup { request: 2 }).await;
    let cancelled = tokio::time::timeout(Duration::from_secs(5), pending)
        .await
        .expect("ended")
        .expect("joined");
    assert!(cancelled.is_err());
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_torrent_starts_with_the_peers_its_lookup_met() {
    let swarm = Swarm::new(&[("a.bin", 60_000)], 1).await;
    let data = saganak_tempdir::tempdir().expect("ok");
    let root = saganak_tempdir::tempdir().expect("ok");
    let facts = NetFacts {
        test: true,
        ..NetFacts::default()
    };
    let engine = EngineHandle::spawn(
        config_from(&Settings::default(), &facts, data.path()),
        StorageRegistry::new(HandleBudget::new(8)),
    );
    let _lease = engine.lease(LeaseKind::Lookup(1));
    let mut magnet = saganak_domain::torrent::magnet::parse(&swarm.magnet()).expect("a magnet");
    magnet.trackers.clear();
    magnet.peers = vec![swarm.seeders[0].addr];
    let (progress, _seen) = tokio::sync::watch::channel(saganak_torrent::lookup::LookupProgress::default());
    let bytes = engine
        .call(|r| Command::Lookup {
            request: 1,
            magnet: Box::new(magnet),
            progress,
            reply: r,
        })
        .await
        .expect("metadata");

    let add = AddSpec {
        bytes,
        peers: Vec::new(),
        ..spec(&swarm, root.path(), false)
    };
    engine.call(|r| Command::Add(Box::new(add), r)).await.expect("added");
    let done = wait(&engine, swarm.content.info_hash, |s| s.finished).await;
    assert_eq!(done.have, 60_000, "no tracker and no peer was named");
    swarm.stop();
}

/// A peer that hangs up on the first connection and passes the others on to `to`.
async fn hangs_up_once(to: std::net::SocketAddr) -> std::net::SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("a port");
    let addr = listener.local_addr().expect("an address");
    tokio::spawn(async move {
        drop(listener.accept().await);
        while let Ok((mut from, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut peer = tokio::net::TcpStream::connect(to).await?;
                tokio::io::copy_bidirectional(&mut from, &mut peer).await
            });
        }
    });
    addr
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_magnet_asks_a_peer_again_that_hung_up() {
    let swarm = Swarm::new(&[("a.bin", 60_000)], 1).await;
    let nobody_else = saganak_testkit::swarm::Tracker::start().await;
    let data = saganak_tempdir::tempdir().expect("ok");
    let facts = NetFacts {
        test: true,
        ..NetFacts::default()
    };
    let engine = EngineHandle::spawn(
        config_from(&Settings::default(), &facts, data.path()),
        StorageRegistry::new(HandleBudget::new(8)),
    );
    let _lease = engine.lease(LeaseKind::Lookup(1));
    for (request, trackers) in [(1, vec![nobody_else.url()]), (2, Vec::new())] {
        let mut magnet = saganak_domain::torrent::magnet::parse(&swarm.magnet()).expect("a magnet");
        magnet.trackers = trackers;
        magnet.peers = vec![hangs_up_once(swarm.seeders[0].addr).await];
        let (progress, _seen) = tokio::sync::watch::channel(saganak_torrent::lookup::LookupProgress::default());
        let lookup = engine.call(|r| Command::Lookup {
            request,
            magnet: Box::new(magnet),
            progress,
            reply: r,
        });
        let bytes = tokio::time::timeout(Duration::from_secs(60), lookup)
            .await
            .expect("in time")
            .expect("metadata");
        let meta = saganak_torrent::meta::read(&bytes, &saganak_torrent::meta::ReadLimits::default()).expect("valid");
        assert_eq!(meta.hash.v1, Some(swarm.content.info_hash));
    }
    swarm.stop();
}
