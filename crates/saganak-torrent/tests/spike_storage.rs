//! Lock tests for storage, fast resume and shutdown (doc 25, §3.1), run against a counting storage of our own.
//! They depend on librqbit's state folder layout: `session.json` and `<info hash>.bitv`.

mod common;

use std::collections::HashSet;
use std::num::NonZeroU32;
use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::storage::Counting;
use common::{add, done, from_peer, hex, live, session};
use librqbit::limits::LimitsConfig;
use librqbit::storage::StorageFactoryExt;
use librqbit::{AddTorrent, AddTorrentOptions, ManagedTorrentState, SessionPersistenceConfig};
use saganak_testkit::swarm::{PIECE, Quota, SeederOptions, Swarm, layout};

fn persistent_with(storage: &Counting) -> impl FnOnce(&mut librqbit::SessionOptions) + use<'_> {
    move |o| {
        o.default_storage_factory = Some(storage.clone().boxed());
    }
}

async fn persistent_session(out: &Path, state: &Path, storage: &Counting) -> Arc<librqbit::Session> {
    session(out, |o| {
        o.persistence = Some(SessionPersistenceConfig::Json {
            folder: Some(state.to_owned()),
        });
        o.fastresume = true;
        persistent_with(storage)(o);
    })
    .await
}

fn bitv_path(state: &Path, hash: &[u8; 20]) -> std::path::PathBuf {
    state.join(format!("{}.bitv", hex(hash)))
}

fn ones(bits: &[u8]) -> usize {
    bits.iter().map(|b| b.count_ones() as usize).sum()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn s02_unselected_file_writes_and_reads() {
    let swarm = Swarm::new(&[("a.bin", 20_000), ("b.bin", 20_000)], 1).await;
    let out = saganak_tempdir::tempdir().expect("a folder");
    let storage = Counting::default();
    let s = session(out.path(), persistent_with(&storage)).await;
    let h = add(
        &s,
        &swarm.content.torrent,
        AddTorrentOptions {
            only_files: Some(vec![1]),
            ..from_peer(swarm.seeders[0].addr)
        },
    )
    .await;
    done(&h, 10).await;
    let c = &storage.counters;
    eprintln!(
        "S-2: writes a.bin {} b.bin {}; ensure_file_length for {:?}",
        c.writes(0),
        c.writes(1),
        c.ensured()
    );
    assert!(
        c.writes(0) > 0,
        "the piece shared with the unselected file is written into it too"
    );
    assert!(!c.ensured().contains(&0), "only selected files get their length set");
    s.stop().await;
    swarm.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn s03_piece_completed_only_from_network() {
    let swarm = Swarm::new(&[("a.bin", 5 * u64::from(PIECE))], 1).await;
    let out = saganak_tempdir::tempdir().expect("a folder");
    let mut data = swarm.content.bytes_of(0);
    let last = 4 * PIECE as usize;
    data[last] ^= 0xFF;
    std::fs::write(layout(out.path(), 1).join("a.bin"), &data).expect("a nearly complete file");
    let storage = Counting::default();
    let s = session(out.path(), persistent_with(&storage)).await;
    let h = add(&s, &swarm.content.torrent, from_peer(swarm.seeders[0].addr)).await;
    done(&h, 10).await;
    let completed = storage.counters.completed();
    eprintln!("S-3: on_piece_completed for {completed:?}");
    assert_eq!(completed, vec![4], "pieces found by the check don't count as completed");
    s.stop().await;
    swarm.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn s12_pause_takes_files() {
    let swarm = Swarm::new(&[("a.bin", 100_000)], 1).await;
    let out = saganak_tempdir::tempdir().expect("a folder");
    let storage = Counting::default();
    let s = session(out.path(), persistent_with(&storage)).await;
    let h = add(&s, &swarm.content.torrent, from_peer(swarm.seeders[0].addr)).await;
    done(&h, 10).await;
    s.pause(&h).await.expect("pause");
    let takes = storage.counters.takes.load(Ordering::SeqCst);
    eprintln!("S-12: pausing called take() {takes} times");
    assert!(takes >= 1, "pausing calls take()");
    s.stop().await;
    swarm.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn s15a_custom_storage_with_persistence() {
    let swarm = Swarm::new(&[("a.bin", 100_000)], 1).await;
    let out = saganak_tempdir::tempdir().expect("a folder");
    let state = saganak_tempdir::tempdir().expect("a folder");
    let plain = Counting::default();
    let s = persistent_session(out.path(), state.path(), &plain).await;
    let refused = s
        .add_torrent(
            AddTorrent::from_bytes(swarm.content.torrent.clone()),
            Some(common::reuse()),
        )
        .await;
    eprintln!(
        "S-15a: own storage without is_type_id -> {:?}",
        refused.as_ref().err().map(|e| format!("{e:#}"))
    );
    assert!(refused.is_err(), "persistence refuses a storage that isn't librqbit's");
    s.stop().await;

    let state2 = saganak_tempdir::tempdir().expect("a folder");
    let posing = Counting {
        pose_as_files: true,
        ..Counting::default()
    };
    let s = persistent_session(out.path(), state2.path(), &posing).await;
    let ok = s
        .add_torrent(
            AddTorrent::from_bytes(swarm.content.torrent.clone()),
            Some(common::reuse()),
        )
        .await;
    assert!(ok.is_ok(), "overriding is_type_id lets it in: {:?}", ok.err());
    s.stop().await;
    swarm.stop().await;
}

async fn fast_resume_reads(files: &[(&str, u64)]) -> (u64, Duration, usize) {
    let swarm = Swarm::new(files, 1).await;
    let out = saganak_tempdir::tempdir().expect("a folder");
    let state = saganak_tempdir::tempdir().expect("a folder");
    let storage = Counting {
        pose_as_files: true,
        ..Counting::default()
    };
    let s = persistent_session(out.path(), state.path(), &storage).await;
    let h = add(&s, &swarm.content.torrent, from_peer(swarm.seeders[0].addr)).await;
    done(&h, 30).await;
    s.stop().await;
    drop(h);
    drop(s);
    tokio::time::sleep(Duration::from_millis(300)).await;
    std::fs::write(state.path().join("session.json"), br#"{"torrents":{}}"#).expect("reset");
    storage.counters.reset_reads();
    let s = persistent_session(out.path(), state.path(), &storage).await;
    let h = add(&s, &swarm.content.torrent, common::reuse()).await;
    let took = live(&h, 30).await;
    let finished = h.stats().finished;
    assert!(finished, "the resumed torrent is complete");
    let reads = storage.counters.reads();
    s.stop().await;
    swarm.stop().await;
    (reads, took, files.len())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn s15b_fast_resume_reads_little() {
    let one = [("a.bin", 4 * 1024 * 1024)];
    let names: Vec<String> = (0..200).map(|i| format!("d/f{i}.bin")).collect();
    let many: Vec<(&str, u64)> = names.iter().map(|n| (n.as_str(), 20_000)).collect();
    for files in [&one[..], &many[..]] {
        let (reads, took, count) = fast_resume_reads(files).await;
        let limit = (count as u64 + 64) * u64::from(PIECE);
        eprintln!("S-15b: {count} files -> read {reads} bytes (limit {limit}), live after {took:?}");
        assert!(reads <= limit, "{reads} > {limit}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn s15c_unregistered_writes_nothing() {
    let swarm = Swarm::new(&[("a.bin", 100_000)], 1).await;
    let out = saganak_tempdir::tempdir().expect("a folder");
    let storage = Counting {
        registry: Some(Arc::new(Mutex::new(HashSet::new()))),
        ..Counting::default()
    };
    let s = session(out.path(), persistent_with(&storage)).await;
    let refused = s
        .add_torrent(
            AddTorrent::from_bytes(swarm.content.torrent.clone()),
            Some(from_peer(swarm.seeders[0].addr)),
        )
        .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let files = std::fs::read_dir(out.path()).expect("the folder").count();
    eprintln!(
        "S-15c: unregistered -> {:?}; {files} entries in the folder; {} torrents in the session",
        refused.as_ref().err().map(|e| format!("{e:#}")),
        s.with_torrents(|t| t.count())
    );
    assert!(refused.is_err(), "a storage that refuses to start fails the add itself");
    assert_eq!(files, 0);
    storage.register(swarm.content.info_hash);
    let h = add(&s, &swarm.content.torrent, from_peer(swarm.seeders[0].addr)).await;
    done(&h, 10).await;
    s.stop().await;
    swarm.stop().await;
}

fn rename_with_retry(from: &Path, to: &Path) -> Duration {
    let started = Instant::now();
    loop {
        match std::fs::rename(from, to) {
            Ok(()) => return started.elapsed(),
            Err(_) if started.elapsed() < Duration::from_secs(2) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => panic!("rename {} -> {}: {e}", from.display(), to.display()),
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn s16_keep_bitv_across_delete() {
    let swarm = Swarm::new(&[("a.bin", 2 * 1024 * 1024)], 1).await;
    let out = saganak_tempdir::tempdir().expect("a folder");
    let state = saganak_tempdir::tempdir().expect("a folder");
    let storage = Counting {
        pose_as_files: true,
        ..Counting::default()
    };
    let s = persistent_session(out.path(), state.path(), &storage).await;
    let h = add(&s, &swarm.content.torrent, from_peer(swarm.seeders[0].addr)).await;
    done(&h, 20).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let bitv = bitv_path(state.path(), &swarm.content.info_hash);
    let keep = bitv.with_extension("keep");
    let first = rename_with_retry(&bitv, &keep);
    s.delete(common::hash_id(&swarm.content.info_hash), false)
        .await
        .expect("delete");
    let back = rename_with_retry(&keep, &bitv);
    storage.counters.reset_reads();
    let h = add(&s, &swarm.content.torrent, common::reuse()).await;
    live(&h, 20).await;
    let reads = storage.counters.reads();
    let limit = 65 * u64::from(PIECE);
    eprintln!(
        "S-16: renames took {first:?} and {back:?}; re-add read {reads} bytes (limit {limit}), finished {}",
        h.stats().finished
    );
    assert!(reads <= limit);
    s.stop().await;
    swarm.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn s20_pause_while_initializing() {
    let swarm = Swarm::new(&[("a.bin", 64 * u64::from(PIECE))], 1).await;
    let out = saganak_tempdir::tempdir().expect("a folder");
    std::fs::write(out.path().join("a.bin"), swarm.content.bytes_of(0)).expect("a full file");
    let storage = Counting {
        read_delay: Duration::from_millis(20),
        ..Counting::default()
    };
    let s = session(out.path(), persistent_with(&storage)).await;
    let h = add(&s, &swarm.content.torrent, common::reuse()).await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    let checked = || {
        h.with_state(|st| match st {
            ManagedTorrentState::Initializing(i) => Some(i.get_checked_bytes()),
            _ => None,
        })
    };
    let before = checked();
    let paused = s.pause(&h).await;
    eprintln!(
        "S-20: checked {before:?} bytes, pause while checking -> {:?}",
        paused.as_ref().err().map(|e| format!("{e:#}"))
    );
    s.unpause(&h).await.expect("unpause");
    tokio::time::sleep(Duration::from_millis(100)).await;
    eprintln!("S-20: checked after unpause {:?}", checked());
    let took = live(&h, 30).await;
    eprintln!("S-20: live {took:?} after unpause; finished {}", h.stats().finished);
    s.stop().await;
    swarm.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn s22_shutdown_keeps_bitv() {
    let swarm = Swarm::with(
        &[("a.bin", 4 * 1024 * 1024)],
        1,
        SeederOptions {
            upload_bps: Some(1024 * 1024),
            ..SeederOptions::default()
        },
    )
    .await;
    let out = saganak_tempdir::tempdir().expect("a folder");
    let state = saganak_tempdir::tempdir().expect("a folder");
    let storage = Counting {
        pose_as_files: true,
        ..Counting::default()
    };
    let s = persistent_session(out.path(), state.path(), &storage).await;
    let h = add(&s, &swarm.content.torrent, from_peer(swarm.seeders[0].addr)).await;
    live(&h, 10).await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let have = h.live().and_then(|l| l.get_hns()).map_or(0, |n| n.have_bytes) / u64::from(PIECE);
    let started = Instant::now();
    s.pause(&h).await.expect("pause");
    s.stop().await;
    drop(h);
    drop(s);
    let took = started.elapsed();
    let bits = std::fs::read(bitv_path(state.path(), &swarm.content.info_hash)).expect("the bitv");
    let on = ones(&bits);
    eprintln!("S-22: {have} pieces before pausing, {on} bits in the .bitv, shutdown took {took:?}");
    assert!(on as u64 * 10 >= have * 9, "{on} of {have}");
    assert!(took <= Duration::from_secs(3));
    swarm.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn s25_disk_full_wait_then_pause() {
    let swarm = Swarm::new(&[("a.bin", 2 * 1024 * 1024)], 1).await;
    let out = saganak_tempdir::tempdir().expect("a folder");
    let state = saganak_tempdir::tempdir().expect("a folder");
    let quota = Arc::new(Quota::new(512 * 1024));
    let storage = Counting {
        pose_as_files: true,
        quota: Some(Arc::clone(&quota)),
        ..Counting::default()
    };
    let s = persistent_session(out.path(), state.path(), &storage).await;
    let h = add(&s, &swarm.content.torrent, from_peer(swarm.seeders[0].addr)).await;
    live(&h, 10).await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    s.pause(&h).await.expect("pause");
    tokio::time::sleep(Duration::from_millis(500)).await;
    let error = h.with_state(|st| matches!(st, ManagedTorrentState::Error(_)));
    let bitv = bitv_path(state.path(), &swarm.content.info_hash).exists();
    quota.lift();
    storage.counters.reset_reads();
    s.unpause(&h).await.expect("unpause");
    done(&h, 20).await;
    let reads = storage.counters.reads();
    eprintln!("S-25: error after pausing on a full disk {error}; .bitv kept {bitv}; reads on resume {reads}");
    assert!(!error);
    assert!(bitv);
    s.stop().await;
    swarm.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn s28_prewritten_bitv_assumes_complete() {
    let swarm = Swarm::new(&[("a.bin", 64 * u64::from(PIECE)), ("b.bin", 64 * u64::from(PIECE))], 1).await;
    let pieces = 128usize;
    for corrupt in [false, true] {
        let out = saganak_tempdir::tempdir().expect("a folder");
        let state = saganak_tempdir::tempdir().expect("a folder");
        let root = layout(out.path(), 2);
        std::fs::create_dir_all(&root).expect("a folder");
        for (i, (name, _)) in swarm.content.files.iter().enumerate() {
            let mut data = swarm.content.bytes_of(i);
            if corrupt && i == 1 {
                data[0] ^= 0xFF;
            }
            std::fs::write(root.join(name), data).expect("a file");
        }
        std::fs::write(
            bitv_path(state.path(), &swarm.content.info_hash),
            vec![0xFFu8; pieces / 8],
        )
        .expect("a bitv");
        let storage = Counting {
            pose_as_files: true,
            ..Counting::default()
        };
        let s = persistent_session(out.path(), state.path(), &storage).await;
        let h = add(&s, &swarm.content.torrent, common::reuse()).await;
        let took = live(&h, 20).await;
        let after = h.stats();
        eprintln!(
            "S-28: corrupt {corrupt}: read {} bytes, live after {took:?}, have {} of {}, finished {}",
            storage.counters.reads(),
            after.progress_bytes,
            after.total_bytes,
            after.finished
        );
        if !corrupt {
            assert!(storage.counters.reads() <= 66 * u64::from(PIECE));
            assert!(after.finished);
        }
        s.stop().await;
    }
    swarm.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn s29_rate_limit_below_chunk() {
    let swarm = Swarm::new(&[("a.bin", 1024 * 1024)], 1).await;
    swarm.seeders[0]
        .session
        .ratelimits
        .set_upload_bps(NonZeroU32::new(8 * 1024));
    let out = saganak_tempdir::tempdir().expect("a folder");
    let s = session(out.path(), |_| {}).await;
    let h = add(
        &s,
        &swarm.content.torrent,
        AddTorrentOptions {
            ratelimits: LimitsConfig {
                upload_bps: None,
                download_bps: NonZeroU32::new(8 * 1024),
            },
            ..from_peer(swarm.seeders[0].addr)
        },
    )
    .await;
    live(&h, 10).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    let before = h.stats().progress_bytes;
    tokio::time::sleep(Duration::from_secs(4)).await;
    let gained = h.stats().progress_bytes - before;
    eprintln!("S-29: {gained} bytes in 4 s with 8 KiB/s limits ({} B/s)", gained / 4);
    s.stop().await;
    swarm.stop().await;
}
