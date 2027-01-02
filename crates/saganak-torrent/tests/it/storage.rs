use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use crate::common::{add, done, from_peer, session};
use librqbit::storage::StorageFactoryExt as _;
use librqbit::{AddTorrent, SessionPersistenceConfig};
use saganak_domain::torrent::{RelPath, TorrentFiles};
use saganak_testkit::swarm::Swarm;
use saganak_torrent::storage::{
    HandleBudget, Parts, PathBackend, SaganakStorageFactory, StorageRegistry, TorrentPlacement,
};

fn placement(root: &std::path::Path, parts: &std::path::Path, names: &[&str], part_ext: bool) -> TorrentPlacement {
    TorrentPlacement {
        backend: Arc::new(PathBackend::new(root)),
        paths: names.iter().map(|n| Some(RelPath::from_parts(&["Pack", n]))).collect(),
        wanted: Arc::new(RwLock::new(
            (0..u32::try_from(names.len()).expect("ok")).collect::<BTreeSet<_>>(),
        )),
        files: Arc::new(Mutex::new(TorrentFiles::default())),
        own: BTreeSet::new(),
        parts: Parts::new(parts),
        part_ext,
        use_existing: false,
        preallocate: false,
    }
}

async fn ours(
    out: &std::path::Path,
    state: &std::path::Path,
    registry: &Arc<StorageRegistry>,
) -> Arc<librqbit::Session> {
    let factory = SaganakStorageFactory(Arc::clone(registry));
    session(out, |o| {
        o.default_storage_factory = Some(factory.boxed());
        o.persistence = Some(SessionPersistenceConfig::Json {
            folder: Some(state.to_owned()),
        });
        o.fastresume = true;
    })
    .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn only_registered_torrents_get_storage() {
    let swarm = Swarm::new(&[("a.bin", 100_000), ("b.bin", 40_000)], 1).await;
    let out = saganak_tempdir::tempdir().expect("ok");
    let state = saganak_tempdir::tempdir().expect("ok");
    let root = saganak_tempdir::tempdir().expect("ok");
    let registry = StorageRegistry::new(HandleBudget::new(8));
    let s = ours(out.path(), state.path(), &registry).await;
    let refused = s
        .add_torrent(
            AddTorrent::from_bytes(swarm.content.torrent.clone()),
            Some(from_peer(swarm.seeders[0].addr)),
        )
        .await;
    assert!(refused.is_err());
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(std::fs::read_dir(out.path()).expect("ok").count(), 0);

    registry.register(
        swarm.content.info_hash,
        placement(root.path(), &root.path().join(".parts"), &["a.bin", "b.bin"], true),
    );
    let h = add(&s, &swarm.content.torrent, from_peer(swarm.seeders[0].addr)).await;
    done(&h, 20).await;
    let a = std::fs::read(root.path().join("Pack").join("a.bin.part")).expect("ok");
    assert_eq!(a, swarm.content.bytes_of(0));
    assert_eq!(
        std::fs::read_dir(out.path()).expect("ok").count(),
        0,
        "nothing in librqbit's own folder"
    );

    s.pause(&h).await.expect("ok");
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(registry.handles.is_empty(), "pausing closes the files");
    std::fs::rename(root.path().join("Pack/a.bin.part"), root.path().join("Pack/a.bin")).expect("ok");
    s.stop().await;
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn many_files_fit_a_small_handle_budget() {
    let names: Vec<String> = (0..300).map(|i| format!("f{i:03}.bin")).collect();
    let files: Vec<(&str, u64)> = names.iter().map(|n| (n.as_str(), 3_000)).collect();
    let swarm = Swarm::new(&files, 1).await;
    let out = saganak_tempdir::tempdir().expect("ok");
    let state = saganak_tempdir::tempdir().expect("ok");
    let root = saganak_tempdir::tempdir().expect("ok");
    let registry = StorageRegistry::new(HandleBudget::new(16));
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    registry.register(
        swarm.content.info_hash,
        placement(root.path(), &root.path().join(".parts"), &refs, false),
    );
    let s = ours(out.path(), state.path(), &registry).await;
    let h = add(&s, &swarm.content.torrent, from_peer(swarm.seeders[0].addr)).await;
    done(&h, 60).await;
    assert!(registry.handles.len() <= 16);
    let last = std::fs::read(root.path().join("Pack").join("f299.bin")).expect("ok");
    assert_eq!(last, swarm.content.bytes_of(299));
    s.stop().await;
    swarm.stop();
}

#[cfg(windows)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn new_files_are_sparse_on_windows() {
    use std::os::windows::fs::MetadataExt as _;
    const SPARSE: u32 = 0x200;
    let swarm = Swarm::new(&[("a.bin", 200_000)], 1).await;
    let out = saganak_tempdir::tempdir().expect("ok");
    let state = saganak_tempdir::tempdir().expect("ok");
    let root = saganak_tempdir::tempdir().expect("ok");
    let registry = StorageRegistry::new(HandleBudget::new(8));
    registry.register(
        swarm.content.info_hash,
        placement(root.path(), &root.path().join(".parts"), &["a.bin"], false),
    );
    let s = ours(out.path(), state.path(), &registry).await;
    let h = add(&s, &swarm.content.torrent, from_peer(swarm.seeders[0].addr)).await;
    done(&h, 20).await;
    let meta = std::fs::metadata(root.path().join("Pack").join("a.bin")).expect("ok");
    assert_ne!(meta.file_attributes() & SPARSE, 0);
    s.stop().await;
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn unselected_files_stay_out_of_the_folder_until_selected() {
    let swarm = Swarm::new(&[("a.bin", 20_000), ("b.bin", 20_000)], 1).await;
    let out = saganak_tempdir::tempdir().expect("ok");
    let state = saganak_tempdir::tempdir().expect("ok");
    let root = saganak_tempdir::tempdir().expect("ok");
    let registry = StorageRegistry::new(HandleBudget::new(8));
    let parts_dir = root.path().join(".parts");
    let mut p = placement(root.path(), &parts_dir, &["a.bin", "b.bin"], false);
    let wanted = Arc::clone(&p.wanted);
    wanted.write().expect("ok").remove(&0);
    let backend = Arc::clone(&p.backend);
    p.parts = Parts::new(&parts_dir);
    registry.register(swarm.content.info_hash, p);
    let s = ours(out.path(), state.path(), &registry).await;
    let h = add(
        &s,
        &swarm.content.torrent,
        librqbit::AddTorrentOptions {
            only_files: Some(vec![1]),
            ..from_peer(swarm.seeders[0].addr)
        },
    )
    .await;
    done(&h, 20).await;
    assert!(
        !root.path().join("Pack/a.bin").exists(),
        "the unselected file is not made"
    );
    assert_eq!(
        std::fs::read(root.path().join("Pack/b.bin")).expect("ok"),
        swarm.content.bytes_of(1)
    );
    assert!(
        parts_dir.join("0").exists(),
        "the shared piece went to the parts folder"
    );

    s.pause(&h).await.expect("ok");
    let parts = Parts::new(&parts_dir);
    parts
        .adopt(0, backend.as_ref(), &RelPath::from_parts(&["Pack", "a.bin"]))
        .expect("ok");
    wanted.write().expect("ok").insert(0);
    s.update_only_files(&h, &[0, 1].into_iter().collect())
        .await
        .expect("ok");
    s.unpause(&h).await.expect("ok");
    done(&h, 20).await;
    assert_eq!(
        std::fs::read(root.path().join("Pack/a.bin")).expect("ok"),
        swarm.content.bytes_of(0)
    );
    assert!(!parts_dir.join("0").exists());
    s.stop().await;
    swarm.stop();
}

fn progress(h: &crate::common::Handle) -> (Vec<u64>, Vec<u64>) {
    let stats = h.stats();
    let sizes = h
        .with_metadata(|m| m.file_infos.iter().map(|f| f.len).collect::<Vec<_>>())
        .expect("metadata");
    (stats.file_progress, sizes)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn finished_files_get_their_names() {
    use saganak_torrent::storage::StorageNote;
    let swarm = Swarm::new(&[("a.bin", 50_000), ("b.bin", 30_000), ("c.bin", 10_000)], 1).await;
    let out = saganak_tempdir::tempdir().expect("ok");
    let state = saganak_tempdir::tempdir().expect("ok");
    let root = saganak_tempdir::tempdir().expect("ok");
    let registry = StorageRegistry::new(HandleBudget::new(8));
    let key = swarm.content.info_hash;
    registry.register(
        key,
        placement(
            root.path(),
            &root.path().join(".parts"),
            &["a.bin", "b.bin", "c.bin"],
            true,
        ),
    );
    std::fs::create_dir_all(root.path().join("Pack")).expect("ok");
    std::fs::write(root.path().join("Pack/b.bin"), b"someone else's").expect("ok");
    let s = ours(out.path(), state.path(), &registry).await;
    let h = add(&s, &swarm.content.torrent, from_peer(swarm.seeders[0].addr)).await;
    done(&h, 20).await;
    assert!(root.path().join("Pack/a.bin.part").exists());

    registry.handles.close(&key);
    #[cfg(windows)]
    let holder = {
        use std::os::windows::fs::OpenOptionsExt as _;
        std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(root.path().join("Pack/c.bin.part"))
            .expect("ok")
    };
    let (have, sizes) = progress(&h);
    registry.reconcile(&key, &have, &sizes);
    assert_eq!(
        std::fs::read(root.path().join("Pack/a.bin")).expect("ok"),
        swarm.content.bytes_of(0)
    );
    assert_eq!(
        std::fs::read(root.path().join("Pack/b.bin")).expect("ok"),
        b"someone else's"
    );
    assert!(
        root.path().join("Pack/b.bin.part").exists(),
        "a taken name keeps the working name"
    );
    let notes: Vec<StorageNote> = registry.notes.take().into_iter().map(|(_, n)| n).collect();
    assert!(notes.contains(&StorageNote::Done(0)));
    assert!(notes.contains(&StorageNote::NameTaken(1)));
    assert!(
        notes
            .iter()
            .any(|n| matches!(n, StorageNote::Created(r) if r.index == 0))
    );
    #[cfg(windows)]
    {
        assert!(notes.contains(&StorageNote::NamePending(2)));
        assert!(
            std::fs::read_to_string(root.path().join("Pack/a.bin:Zone.Identifier"))
                .expect("ok")
                .contains("ZoneId=3")
        );
        drop(holder);
        registry.reconcile(&key, &have, &sizes);
    }
    assert!(root.path().join("Pack/c.bin").exists());
    s.stop().await;
    swarm.stop();
}
