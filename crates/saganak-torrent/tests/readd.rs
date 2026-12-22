use std::collections::BTreeSet;
use std::num::NonZeroU32;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use saganak_domain::settings::Settings;
use saganak_domain::torrent::{RelPath, TorrentFiles};
use saganak_testkit::swarm::Swarm;
use saganak_torrent::command::{AddSpec, Command};
use saganak_torrent::config::{NetFacts, config_from};
use saganak_torrent::meta::{Rewrite, rewrite};
use saganak_torrent::readd::{Applied, Change};
use saganak_torrent::snapshot::{EngineTorrentState, TorrentSnapshot};
use saganak_torrent::status::HashKey;
use saganak_torrent::storage::{HandleBudget, Parts, PathBackend, StorageRegistry, TorrentPlacement};
use saganak_torrent::{EngineHandle, LeaseKind};

fn spec(swarm: &Swarm, root: &std::path::Path) -> AddSpec {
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
            parts: Parts::new(root.join(".parts")),
            part_ext: false,
            preallocate: false,
        },
        wanted,
        paused: false,
        peers: swarm.seeders.iter().map(|s| s.addr).collect(),
        down_bps: None,
        up_bps: None,
        peer_limit: 0,
    }
}

fn engine(data: &std::path::Path) -> EngineHandle {
    let facts = NetFacts {
        test: true,
        ..NetFacts::default()
    };
    EngineHandle::spawn(
        config_from(&Settings::default(), &facts, data),
        StorageRegistry::new(HandleBudget::new(8)),
    )
}

async fn wait(engine: &EngineHandle, key: HashKey, what: impl Fn(&TorrentSnapshot) -> bool) -> TorrentSnapshot {
    let mut rx = engine.snapshots();
    let found = tokio::time::timeout(Duration::from_secs(30), rx.wait_for(|s| s.get(&key).is_some_and(&what))).await;
    let last = engine.snapshots().borrow().get(&key).cloned();
    found
        .unwrap_or_else(|_| panic!("in time: {last:?}"))
        .expect("engine alive")
        .get(&key)
        .cloned()
        .expect("there")
}

async fn apply(engine: &EngineHandle, key: HashKey, changes: Vec<Change>) -> Applied {
    engine
        .call(|reply| Command::Apply { key, changes, reply })
        .await
        .expect("applied")
}

const fn limits(down: Option<NonZeroU32>) -> Change {
    Change::Limits { down, up: None }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_new_limit_applies_without_a_check() {
    let swarm = Swarm::new(&[("a.bin", 2_000_000)], 1).await;
    let (data, root) = (tempfile::tempdir().expect("ok"), tempfile::tempdir().expect("ok"));
    let engine = engine(data.path());
    let _lease = engine.lease(LeaseKind::Lookup(1));
    let key = swarm.content.info_hash;
    let slow = NonZeroU32::new(100_000);
    let add = AddSpec {
        down_bps: slow,
        ..spec(&swarm, root.path())
    };
    engine.call(|r| Command::Add(Box::new(add), r)).await.expect("added");
    wait(&engine, key, |s| s.have > 200_000).await;
    assert_eq!(apply(&engine, key, vec![limits(slow)]).await, Applied::Unchanged);

    let started = Instant::now();
    let mut many = tokio::task::JoinSet::new();
    for i in 1..=5 {
        let engine = engine.clone();
        many.spawn(async move { apply(&engine, key, vec![limits(NonZeroU32::new(200_000 + i))]).await });
    }
    let answers = many.join_all().await;
    assert!(answers.iter().all(|a| *a == Applied::Readded), "{answers:?}");
    assert!(started.elapsed() < Duration::from_secs(4), "one return for all of them");
    let before = engine.snapshots().borrow()[&key].clone();
    assert!(!before.finished, "still limited");
    assert_eq!(apply(&engine, key, vec![limits(None)]).await, Applied::Readded);
    let quick = Instant::now();
    wait(&engine, key, |s| s.finished && s.state == EngineTorrentState::Live).await;
    assert!(quick.elapsed() < Duration::from_secs(6), "{:?}", quick.elapsed());
    assert_eq!(
        std::fs::read(root.path().join("Pack/a.bin")).expect("ok"),
        swarm.content.bytes_of(0)
    );
    engine.call(Command::Stop).await.expect("stopped");
    swarm.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn peers_and_trackers_join_a_running_torrent() {
    let swarm = Swarm::new(&[("a.bin", 300_000), ("b.bin", 90_000)], 1).await;
    let (data, root) = (tempfile::tempdir().expect("ok"), tempfile::tempdir().expect("ok"));
    let engine = engine(data.path());
    let _lease = engine.lease(LeaseKind::Lookup(1));
    let key = swarm.content.info_hash;
    let alone = rewrite(
        &swarm.content.torrent,
        &Rewrite {
            trackers: &[],
            web_seeds: &[],
        },
    )
    .expect("rewritten");
    let add = AddSpec {
        bytes: Arc::new(alone),
        peers: Vec::new(),
        ..spec(&swarm, root.path())
    };
    engine.call(|r| Command::Add(Box::new(add), r)).await.expect("added");
    wait(&engine, key, |s| s.state == EngineTorrentState::Live).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(engine.snapshots().borrow()[&key].have, 0, "nobody to ask");
    let announces = swarm.tracker.announces().len();

    let peers = Change::AddPeers(vec![swarm.seeders[0].addr]);
    assert_eq!(apply(&engine, key, vec![peers]).await, Applied::Readded);
    wait(&engine, key, |s| s.finished).await;
    assert_eq!(swarm.tracker.announces().len(), announces, "no tracker yet");

    let tracked = Change::SetTorrent(Arc::new(swarm.content.torrent.clone()));
    assert_eq!(apply(&engine, key, vec![tracked]).await, Applied::Readded);
    let asked = async {
        while swarm.tracker.announces().len() == announces {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(10), asked)
        .await
        .expect("the new tracker is asked");
    swarm.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_paused_torrent_takes_changes_along() {
    let swarm = Swarm::new(&[("a.bin", 1_000_000)], 1).await;
    let (data, root) = (tempfile::tempdir().expect("ok"), tempfile::tempdir().expect("ok"));
    let engine = engine(data.path());
    let _lease = engine.lease(LeaseKind::Lookup(1));
    let key = swarm.content.info_hash;
    let add = AddSpec {
        down_bps: NonZeroU32::new(50_000),
        ..spec(&swarm, root.path())
    };
    engine.call(|r| Command::Add(Box::new(add), r)).await.expect("added");
    wait(&engine, key, |s| s.have > 0).await;
    engine.call(|r| Command::Pause(key, r)).await.expect("paused");
    let started = Instant::now();
    assert_eq!(apply(&engine, key, vec![limits(None)]).await, Applied::AfterResume);
    assert!(started.elapsed() < Duration::from_secs(1));
    wait(&engine, key, |s| s.state == EngineTorrentState::Paused).await;
    engine.call(|r| Command::Resume(key, r)).await.expect("resumed");
    wait(&engine, key, |s| s.finished && s.state == EngineTorrentState::Live).await;
    assert!(started.elapsed() < Duration::from_secs(8), "{:?}", started.elapsed());
    let unknown = engine
        .call(|reply| Command::Apply {
            key: [9; 20],
            changes: vec![limits(None)],
            reply,
        })
        .await;
    assert!(unknown.is_err());
    swarm.stop().await;
}
