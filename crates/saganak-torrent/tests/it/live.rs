use std::collections::BTreeSet;
use std::num::NonZeroU32;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use saganak_domain::settings::Settings;
use saganak_domain::torrent::{RelPath, TorrentFiles};
use saganak_testkit::swarm::{PeerOptions, Served, Swarm, fetch};
use saganak_torrent::change::{Applied, Change};
use saganak_torrent::command::{AddSpec, Command, Reconfigured};
use saganak_torrent::config::{EngineConfig, NetFacts, config_from};
use saganak_torrent::snapshot::{EngineTorrentState, TorrentSnapshot};
use saganak_torrent::status::HashKey;
use saganak_torrent::storage::{HandleBudget, Parts, PathBackend, StorageNote, StorageRegistry, TorrentPlacement};
use saganak_torrent::{EngineHandle, LeaseKind};

pub(crate) fn spec(swarm: &Swarm, root: &std::path::Path) -> AddSpec {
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
        priorities: Vec::new(),
        order: saganak_domain::torrent::PieceOrder::Default,
        paused: false,
        peers: swarm.seeders.iter().map(|s| s.addr).collect(),
        down_bps: None,
        up_bps: None,
        peer_limit: 0,
    }
}

pub(crate) fn engine(data: &std::path::Path) -> EngineHandle {
    let facts = NetFacts {
        test: true,
        ..NetFacts::default()
    };
    EngineHandle::spawn(
        config_from(&Settings::default(), &facts, data),
        StorageRegistry::new(HandleBudget::new(8)),
    )
}

pub(crate) async fn wait(
    engine: &EngineHandle,
    key: HashKey,
    what: impl Fn(&TorrentSnapshot) -> bool,
) -> TorrentSnapshot {
    let mut rx = engine.snapshots();
    let found = tokio::time::timeout(Duration::from_secs(30), rx.wait_for(|s| s.get(&key).is_some_and(&what)));
    let Ok(found) = found.await else {
        panic!("in time: {:?}", engine.snapshots().borrow().get(&key));
    };
    found.expect("engine alive").get(&key).cloned().expect("there")
}

pub(crate) async fn renamed(file: &std::path::Path) {
    let there = async {
        while !file.exists() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(10), there)
        .await
        .expect("finished files get their name");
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
    let (data, root) = (
        saganak_tempdir::tempdir().expect("ok"),
        saganak_tempdir::tempdir().expect("ok"),
    );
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
    assert!(answers.iter().all(|a| *a == Applied::Live), "{answers:?}");
    assert!(started.elapsed() < Duration::from_secs(4), "one return for all of them");
    let before = engine.snapshots().borrow()[&key].clone();
    assert!(!before.finished, "still limited");
    assert_eq!(apply(&engine, key, vec![limits(None)]).await, Applied::Live);
    let quick = Instant::now();
    wait(&engine, key, |s| s.finished && s.state == EngineTorrentState::Live).await;
    assert!(quick.elapsed() < Duration::from_secs(6), "{:?}", quick.elapsed());
    assert_eq!(
        std::fs::read(root.path().join("Pack/a.bin")).expect("ok"),
        swarm.content.bytes_of(0)
    );
    engine.call(Command::Stop).await.expect("stopped");
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_new_peer_limit_reaches_a_running_torrent() {
    let slow = PeerOptions {
        upload_bps: Some(50_000),
        ..PeerOptions::default()
    };
    let swarm = Swarm::with(&[("a.bin", 4_000_000)], 2, slow).await;
    let (data, root) = (
        saganak_tempdir::tempdir().expect("ok"),
        saganak_tempdir::tempdir().expect("ok"),
    );
    let facts = NetFacts {
        test: true,
        ..NetFacts::default()
    };
    let one = Settings {
        torrent_max_peers_per_torrent: 1,
        ..Settings::default()
    };
    let config = config_from(&one, &facts, data.path());
    let engine = EngineHandle::spawn(config.clone(), StorageRegistry::new(HandleBudget::new(8)));
    let _lease = engine.lease(LeaseKind::Lookup(1));
    let key = swarm.content.info_hash;
    engine
        .call(|r| {
            let add = AddSpec {
                peers: vec![swarm.seeders[0].addr],
                ..spec(&swarm, root.path())
            };
            Command::Add(Box::new(add), r)
        })
        .await
        .expect("added");
    let first = wait(&engine, key, |s| s.have > 0 && s.peers.connected == 1).await;
    apply(&engine, key, vec![Change::AddPeers(vec![swarm.seeders[1].addr])]).await;
    let later = wait(&engine, key, |s| s.have > first.have).await;
    assert_eq!(later.peers.connected, 1);

    let more = EngineConfig {
        peer_limit: 5,
        ..config
    };
    let answer = engine.call(|r| Command::Reconfigure(Box::new(more), r)).await;
    assert_eq!(answer.expect("answered"), Reconfigured::Followed);
    let both = wait(&engine, key, |s| s.peers.connected >= 2).await;
    assert!(both.have > 0, "what it had is still there");
    swarm.limit(None);
    wait(&engine, key, |s| s.finished).await;
    assert_eq!(
        std::fs::read(root.path().join("Pack/a.bin")).expect("ok"),
        swarm.content.bytes_of(0)
    );
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn peers_join_a_running_torrent() {
    let swarm = Swarm::new(&[("a.bin", 300_000), ("b.bin", 90_000)], 1).await;
    let (data, root) = (
        saganak_tempdir::tempdir().expect("ok"),
        saganak_tempdir::tempdir().expect("ok"),
    );
    let engine = engine(data.path());
    let _lease = engine.lease(LeaseKind::Lookup(1));
    let key = swarm.content.info_hash;
    let add = AddSpec {
        peers: Vec::new(),
        ..spec(&swarm, root.path())
    };
    engine.call(|r| Command::Add(Box::new(add), r)).await.expect("added");
    let alone = wait(&engine, key, |s| s.state == EngineTorrentState::Live).await;
    assert_eq!(alone.have, 0, "nobody to ask");
    let peers = Change::AddPeers(vec![swarm.seeders[0].addr]);
    assert_eq!(apply(&engine, key, vec![peers]).await, Applied::Live);
    wait(&engine, key, |s| s.finished).await;
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_paused_torrent_takes_changes_along() {
    let swarm = Swarm::new(&[("a.bin", 1_000_000)], 1).await;
    let (data, root) = (
        saganak_tempdir::tempdir().expect("ok"),
        saganak_tempdir::tempdir().expect("ok"),
    );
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
    assert_eq!(apply(&engine, key, vec![limits(None)]).await, Applied::Live);
    assert!(started.elapsed() < Duration::from_secs(1));
    wait(&engine, key, |s| s.state == EngineTorrentState::Paused).await;
    engine.call(|r| Command::Resume(key, r)).await.expect("resumed");
    wait(&engine, key, |s| s.finished && s.state == EngineTorrentState::Live).await;
    assert!(started.elapsed() < Duration::from_secs(15), "{:?}", started.elapsed());
    let unknown = engine
        .call(|reply| Command::Apply {
            key: [9; 20],
            changes: vec![limits(None)],
            reply,
        })
        .await;
    assert!(unknown.is_err());
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_torrent_in_the_engine_keeps_its_working_names() {
    let swarm = Swarm::new(&[("a.bin", 400_000)], 1).await;
    let (data, root) = (
        saganak_tempdir::tempdir().expect("ok"),
        saganak_tempdir::tempdir().expect("ok"),
    );
    let engine = engine(data.path());
    let _lease = engine.lease(LeaseKind::Lookup(1));
    let key = swarm.content.info_hash;
    let add = |part_ext| {
        let mut add = spec(&swarm, root.path());
        add.placement.part_ext = part_ext;
        add.down_bps = NonZeroU32::new(100_000);
        Box::new(add)
    };
    engine.call(|r| Command::Add(add(true), r)).await.expect("added");
    wait(&engine, key, |s| s.have > 0).await;
    engine.call(|r| Command::Pause(key, r)).await.expect("paused");
    engine.call(|r| Command::Add(add(false), r)).await.expect("resumed");
    wait(&engine, key, |s| s.finished && s.state == EngineTorrentState::Live).await;
    let file = root.path().join("Pack/a.bin");
    renamed(&file).await;
    assert_eq!(std::fs::read(&file).expect("ok"), swarm.content.bytes_of(0));
    assert!(!root.path().join("Pack/a.bin.part").exists());
    swarm.stop();
}

fn in_folder(root: &std::path::Path) -> Vec<(String, u64)> {
    let mut files: Vec<_> = std::fs::read_dir(root.join("Pack"))
        .expect("ok")
        .map(|f| {
            let f = f.expect("ok");
            (
                f.file_name().to_string_lossy().into_owned(),
                f.metadata().expect("ok").len(),
            )
        })
        .collect();
    files.sort();
    files
}

/// Fetches the whole torrent from the engine, with the seeders gone.
async fn fetch_from(engine: &EngineHandle, swarm: &mut Swarm, root: &std::path::Path) {
    swarm.stop_seeders();
    let listen = engine.status().borrow().listen.expect("listening");
    let content = Served::of(&swarm.content);
    let whole: u64 = swarm.content.files.iter().map(|(_, len)| *len).sum();
    let got = fetch(listen, &content, Duration::from_secs(20)).await;
    assert_eq!(got, whole, "of {:?}", in_folder(root));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_resumed_torrent_shares_the_files_it_finishes() {
    let mut swarm = Swarm::new(&[("a.bin", 400_000)], 1).await;
    let (data, root) = (
        saganak_tempdir::tempdir().expect("ok"),
        saganak_tempdir::tempdir().expect("ok"),
    );
    let engine = engine(data.path());
    let _lease = engine.lease(LeaseKind::Lookup(1));
    let key = swarm.content.info_hash;
    let add = || {
        let mut add = spec(&swarm, root.path());
        add.placement.part_ext = true;
        add.down_bps = NonZeroU32::new(100_000);
        Box::new(add)
    };
    engine.call(|r| Command::Add(add(), r)).await.expect("added");
    wait(&engine, key, |s| s.have > 0).await;
    engine.call(|r| Command::Pause(key, r)).await.expect("paused");
    engine.call(|r| Command::Add(add(), r)).await.expect("resumed");
    wait(&engine, key, |s| s.finished && s.state == EngineTorrentState::Live).await;
    renamed(&root.path().join("Pack/a.bin")).await;
    fetch_from(&engine, &mut swarm, root.path()).await;
    assert_eq!(in_folder(root.path()), [("a.bin".to_owned(), 400_000)]);
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_file_selected_after_a_resume_is_whole() {
    let swarm = Swarm::new(&[("a.bin", 400_000), ("b.bin", 200_000)], 1).await;
    let (data, root) = (
        saganak_tempdir::tempdir().expect("ok"),
        saganak_tempdir::tempdir().expect("ok"),
    );
    let engine = engine(data.path());
    let _lease = engine.lease(LeaseKind::Lookup(1));
    let key = swarm.content.info_hash;
    let add = || {
        let mut add = spec(&swarm, root.path());
        add.placement.part_ext = true;
        add.wanted = [0].into();
        add.down_bps = NonZeroU32::new(100_000);
        Box::new(add)
    };
    engine.call(|r| Command::Add(add(), r)).await.expect("added");
    wait(&engine, key, |s| s.have > 0).await;
    engine.call(|r| Command::Pause(key, r)).await.expect("paused");
    engine.call(|r| Command::Add(add(), r)).await.expect("resumed");
    let wanted = [0, 1].into();
    engine
        .call(|reply| Command::SetFiles {
            key,
            wanted,
            priorities: Vec::new(),
            reply,
        })
        .await
        .expect("selected");
    wait(&engine, key, |s| s.have == 600_000 && s.finished).await;
    renamed(&root.path().join("Pack/a.bin")).await;
    renamed(&root.path().join("Pack/b.bin")).await;
    for (i, name) in ["a.bin", "b.bin"].into_iter().enumerate() {
        let file = root.path().join("Pack").join(name);
        assert!(
            std::fs::read(&file).expect("ok") == swarm.content.bytes_of(i),
            "{name} is whole"
        );
    }
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_file_finished_before_a_pause_stays_finished() {
    let mut swarm = Swarm::new(&[("a.bin", 100_000), ("b.bin", 200_000)], 1).await;
    let (data, root) = (
        saganak_tempdir::tempdir().expect("ok"),
        saganak_tempdir::tempdir().expect("ok"),
    );
    let engine = engine(data.path());
    let _lease = engine.lease(LeaseKind::Lookup(1));
    let key = swarm.content.info_hash;
    let add = || {
        let mut add = spec(&swarm, root.path());
        add.placement.part_ext = true;
        add.wanted = [0].into();
        Box::new(add)
    };
    engine.call(|r| Command::Add(add(), r)).await.expect("added");
    wait(&engine, key, |s| s.finished).await;
    renamed(&root.path().join("Pack/a.bin")).await;
    engine.call(|r| Command::Pause(key, r)).await.expect("paused");
    engine.call(|r| Command::Add(add(), r)).await.expect("resumed");
    let wanted = [0, 1].into();
    engine
        .call(|reply| Command::SetFiles {
            key,
            wanted,
            priorities: Vec::new(),
            reply,
        })
        .await
        .expect("selected");
    wait(&engine, key, |s| s.have == 300_000 && s.finished).await;
    renamed(&root.path().join("Pack/b.bin")).await;
    fetch_from(&engine, &mut swarm, root.path()).await;
    let whole = [("a.bin".to_owned(), 100_000), ("b.bin".to_owned(), 200_000)];
    assert_eq!(in_folder(root.path()), whole);
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn rechecking_fetches_only_damaged_pieces() {
    let swarm = Swarm::new(&[("a.bin", 400_000), ("b.bin", 200_000)], 1).await;
    let (data, root) = (
        saganak_tempdir::tempdir().expect("ok"),
        saganak_tempdir::tempdir().expect("ok"),
    );
    let engine = engine(data.path());
    let _lease = engine.lease(LeaseKind::Lookup(1));
    let key = swarm.content.info_hash;
    let mut add = spec(&swarm, root.path());
    add.placement.part_ext = true;
    engine.call(|r| Command::Add(Box::new(add), r)).await.expect("added");
    let live = |s: &TorrentSnapshot| s.finished && s.state == EngineTorrentState::Live;
    wait(&engine, key, live).await;
    let file = root.path().join("Pack/b.bin");
    renamed(&file).await;
    let map = engine.call(|r| Command::Pieces(key, r)).await.expect("pieces");
    assert_eq!(map.have.iter().map(|b| b.count_ones()).sum::<u32>(), map.total);

    engine.call(|r| Command::Pause(key, r)).await.expect("paused");
    let rests = wait(&engine, key, |s| s.state == EngineTorrentState::Paused).await;
    assert_eq!(rests.downloaded_session, 600_000, "still told after the pause");
    let mut bytes = std::fs::read(&file).expect("ok");
    bytes[150_000] ^= 0xff;
    std::fs::write(&file, &bytes).expect("ok");
    engine.call(|r| Command::Recheck(key, r)).await.expect("rechecked");
    let missing = u64::from(swarm.content.piece_length);
    let damaged = |s: &TorrentSnapshot| !s.finished && s.total - s.have == missing;
    wait(&engine, key, |s| s.state == EngineTorrentState::Paused && damaged(s)).await;

    engine.call(|r| Command::Resume(key, r)).await.expect("resumed");
    let done = wait(&engine, key, live).await;
    assert_eq!(done.downloaded_session, missing, "only the damaged piece");
    renamed(&file).await;
    assert_eq!(std::fs::read(&file).expect("ok"), swarm.content.bytes_of(1));
    swarm.stop();
}

/// A folder where the file belongs makes writing it fail.
async fn go_on_after_an_error(add_again: bool) {
    let swarm = Swarm::new(&[("a.bin", 200_000)], 1).await;
    let (data, root) = (
        saganak_tempdir::tempdir().expect("ok"),
        saganak_tempdir::tempdir().expect("ok"),
    );
    let engine = engine(data.path());
    let _lease = engine.lease(LeaseKind::Lookup(1));
    let key = swarm.content.info_hash;
    let blocked = root.path().join("Pack/a.bin");
    std::fs::create_dir_all(&blocked).expect("ok");
    let add = || Box::new(spec(&swarm, root.path()));
    engine.call(|r| Command::Add(add(), r)).await.expect("added");
    wait(&engine, key, |s| matches!(s.state, EngineTorrentState::Error(_))).await;
    std::fs::remove_dir(&blocked).expect("ok");
    if add_again {
        engine.call(|r| Command::Add(add(), r)).await.expect("added again");
    } else {
        engine.call(|r| Command::Resume(key, r)).await.expect("resumed");
    }
    let state = engine.snapshots().borrow()[&key].state.clone();
    assert!(!matches!(state, EngineTorrentState::Error(_)), "{state:?}");
    wait(&engine, key, |s| s.finished && s.state == EngineTorrentState::Live).await;
    assert_eq!(std::fs::read(&blocked).expect("ok"), swarm.content.bytes_of(0));
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_failed_torrent_can_be_added_again() {
    go_on_after_an_error(true).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_failed_torrent_can_be_resumed() {
    go_on_after_an_error(false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_piece_of_the_next_file_leaves_a_finished_one_alone() {
    let swarm = Swarm::new(&[("a.bin", 32_768), ("b.bin", 100_000)], 1).await;
    let (data, root) = (
        saganak_tempdir::tempdir().expect("ok"),
        saganak_tempdir::tempdir().expect("ok"),
    );
    let engine = engine(data.path());
    let _lease = engine.lease(LeaseKind::Lookup(1));
    let key = swarm.content.info_hash;
    let mut add = spec(&swarm, root.path());
    add.placement.part_ext = true;
    add.wanted = [0].into();
    engine.call(|r| Command::Add(Box::new(add), r)).await.expect("added");
    let mut notes = Vec::new();
    let marked = async {
        while !notes.contains(&(key, StorageNote::Done(0))) {
            notes.extend(engine.registry.notes.take());
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(20), marked)
        .await
        .expect("a.bin is finished");
    let wanted = [0, 1].into();
    engine
        .call(|reply| Command::SetFiles {
            key,
            wanted,
            priorities: Vec::new(),
            reply,
        })
        .await
        .expect("selected");
    renamed(&root.path().join("Pack/b.bin")).await;
    let notes = engine.registry.notes.take();
    assert!(!notes.contains(&(key, StorageNote::Reopened(0))), "{notes:?}");
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pausing_again_and_again_leaves_nothing_behind() {
    let swarm = Swarm::new(&[("a.bin", 4_000_000)], 0).await;
    let (data, root) = (
        saganak_tempdir::tempdir().expect("ok"),
        saganak_tempdir::tempdir().expect("ok"),
    );
    let engine = engine(data.path());
    let _lease = engine.lease(LeaseKind::Lookup(1));
    let key = swarm.content.info_hash;
    let mut placed = Vec::new();
    for _ in 0..20 {
        let add = spec(&swarm, root.path());
        placed.push(Arc::downgrade(&add.placement.files));
        engine.call(|r| Command::Add(Box::new(add), r)).await.expect("added");
        wait(&engine, key, |s| s.state == EngineTorrentState::Live).await;
        engine.call(|r| Command::Pause(key, r)).await.expect("paused");
    }
    let alive = || placed.iter().filter(|p| p.strong_count() > 0).count();
    assert!(alive() <= 2, "{} of 20", alive());
    engine.call(Command::Stop).await.expect("stopped");
    let gone = async {
        while alive() > 0 {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(10), gone)
        .await
        .expect("the engine lets go of its torrents");
    swarm.stop();
}

#[test]
fn exported_files_keep_their_hash() {
    use saganak_testkit::swarm::make_content;
    use saganak_torrent::meta::{ReadLimits, export, read};
    let tracker = "http://tracker.example/secret/announce".to_owned();
    let content = make_content(&[("a.bin", 50_000)], 16_384, std::slice::from_ref(&tracker));
    let limits = ReadLimits::default();
    let whole = read(&export(&content.torrent, true).expect("ok"), &limits).expect("ok");
    assert_eq!(whole.trackers, [[tracker]]);
    let bare = read(&export(&content.torrent, false).expect("ok"), &limits).expect("ok");
    assert_eq!(bare.trackers, Vec::<Vec<String>>::new());
    assert_eq!(
        (bare.hash.v1, whole.hash.v1),
        (Some(content.info_hash), Some(content.info_hash))
    );
    assert!(export(b"nope", true).is_err());
}
