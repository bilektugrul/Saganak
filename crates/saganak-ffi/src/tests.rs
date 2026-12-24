use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;
use crate::host::{FfiPython, FfiTorrentProblem};

#[derive(Default)]
struct Quiet {
    changed: Mutex<Vec<FfiDownload>>,
    scanned: Mutex<Vec<String>>,
    multicast: Mutex<Vec<bool>>,
    python_calls: AtomicUsize,
}

impl Host for Quiet {
    fn completed(&self, _download: FfiDownload) {}
    fn failed(&self, _download: FfiDownload) {}
    fn review_needed(&self, _download: FfiDownload, _missing: i32) {}
    fn torrent_added(&self, _: FfiDownload) {}
    fn seeding_done(&self, _: FfiDownload) {}
    fn torrent_error(&self, _: FfiDownload, _: FfiTorrentProblem) {}
    fn cancel_notification(&self, _id: i64) {}
    fn resume_needed(&self, _timeout: bool) {}
    fn keep_alive(&self) -> bool {
        true
    }
    fn schedule(&self, _id: i64, _at: i64) {}
    fn cancel_schedule(&self, _id: i64) {}
    fn scan(&self, _path: String) {}
    fn scan_all(&self, paths: Vec<String>) {
        self.scanned
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend(paths);
    }
    fn multicast(&self, on: bool) {
        self.multicast.lock().unwrap_or_else(PoisonError::into_inner).push(on);
    }
    fn saf_names(&self, _tree: String, _sub_dir: Option<String>) -> Result<Vec<String>, HostError> {
        Ok(Vec::new())
    }
    fn saf_create(&self, _tree: String, _sub_dir: Option<String>, _name: String) -> Result<String, HostError> {
        Err(HostError::Failed { reason: "none".into() })
    }
    fn saf_open(&self, _uri: String, _write: bool) -> Result<i32, HostError> {
        Err(HostError::Failed { reason: "none".into() })
    }
    fn saf_exists(&self, _uri: String) -> bool {
        false
    }
    fn saf_rename(&self, _uri: String, _name: String) -> Result<String, HostError> {
        Err(HostError::Failed { reason: "none".into() })
    }
    fn saf_delete(&self, _uri: String) -> Result<(), HostError> {
        Ok(())
    }
    fn saf_create_path(&self, _tree: String, path: String) -> Result<crate::host::FfiCreated, HostError> {
        let name = path.rsplit('/').next().unwrap_or_default();
        Ok(crate::host::FfiCreated {
            uri: format!("content://{path}"),
            name: if name.contains(':') {
                name.replace(':', "_")
            } else {
                name.to_owned()
            },
        })
    }
    fn saf_list_tree(
        &self,
        _tree: String,
        _sub_dir: Option<String>,
    ) -> Result<Vec<crate::host::FfiTreeEntry>, HostError> {
        Ok(vec![crate::host::FfiTreeEntry {
            path: "Pack/a.bin".into(),
            uri: "content://a".into(),
        }])
    }
    fn saf_delete_dir_if_empty(&self, _tree: String, _path: String) -> Result<(), HostError> {
        Ok(())
    }
    fn saf_probe_seekable(&self, _tree: String) -> bool {
        true
    }
    fn saf_free_space(&self, _tree: String) -> Option<u64> {
        Some(1)
    }
    fn prepare_python(&self) -> Result<FfiPython, HostError> {
        self.python_calls.fetch_add(1, Ordering::Relaxed);
        Err(HostError::Failed { reason: "none".into() })
    }
    fn remove_python(&self) {
        self.python_calls.fetch_add(1, Ordering::Relaxed);
    }
}

impl crate::video::InstallProgress for Quiet {
    fn progress(&self, _done: u64, _total: u64) {}
}

impl Listener for Quiet {
    fn changed(&self, download: FfiDownload) {
        self.changed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(download);
    }
    fn removed(&self, _ids: Vec<i64>) {}
    fn delete_failed(&self, _paths: Vec<String>) {}
    fn all_done(&self, _action: String) {}
    fn share_ask(&self, _ids: Vec<i64>) {}
    fn deleted_changed(&self) {}
    fn live(&self, _stats: Vec<FfiLive>) {}
    fn log_changed(&self) {}
    fn stats_changed(&self) {}
    fn torrent_live(&self, _changed: Vec<crate::torrent_records::FfiTorrentLive>, _removed: Vec<i64>) {}
    fn reload(&self) {}
}

fn config(dir: &std::path::Path) -> CoreConfig {
    let at = |name: &str| dir.join(name).to_string_lossy().into_owned();
    CoreConfig {
        data_dir: at("data"),
        cache_dir: at("cache"),
        download_dir: at("Download"),
        hidden_download_dir: at(".Download"),
        vault_dir: at("vault"),
        ffmpeg: None,
        helpers_dir: at("helpers"),
        has_python: true,
        legacy_stats: None,
        language: "en".into(),
    }
}

#[test]
fn a_download_crosses_both_ways_unchanged() {
    let mut d = saganak_domain::download::Download::new("https://example.com/a.iso", "a.iso", 1_000);
    d.id = DownloadId(7);
    d.total_bytes = Some(4096);
    d.network = saganak_domain::download::NetworkChoice::Own(saganak_domain::network::NetworkRule {
        avoid_metered: true,
        types: [NetType::Wifi].into_iter().collect(),
    });
    d.options.cookies = Some("k=v".into());
    let back: saganak_domain::download::Download = FfiDownload::from(&d).into();
    assert_eq!(back, d);
}

#[test]
fn the_core_starts_and_keeps_settings() {
    let dir = saganak_tempdir::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let quiet = Arc::new(Quiet::default());
    let core = Core::start(config(dir.path()), quiet.clone(), quiet).unwrap_or_else(|e| panic!("{e}"));
    assert!(core.downloads().is_empty());
    let mut settings: serde_json::Value = serde_json::from_str(&core.settings_json()).unwrap_or_default();
    settings["max_concurrent"] = 5.into();
    let saved = core.update_settings_json(settings.to_string()).unwrap_or_default();
    assert!(saved.contains("\"max_concurrent\":5"), "{saved}");
    assert_eq!(core.stats("ALL".into(), None).all_time_files, 0);
    core.rt.block_on(core.service.shutdown());
}

#[test]
fn python_is_not_prepared_before_ytdlp_is_installed() {
    let dir = saganak_tempdir::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let quiet = Arc::new(Quiet::default());
    let core = Core::start(config(dir.path()), quiet.clone(), quiet.clone()).unwrap_or_else(|e| panic!("{e}"));
    let status = core.rt.block_on(core.ytdlp_status());
    assert!(status.supported && !status.installed);
    let page = core.rt.block_on(core.video_page("https://youtu.be/x".into(), false));
    assert!(page.is_err());
    assert_eq!(quiet.python_calls.load(Ordering::Relaxed), 0);
    core.rt.block_on(core.service.shutdown());
}

#[test]
fn a_build_without_python_says_so() {
    let dir = saganak_tempdir::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let quiet = Arc::new(Quiet::default());
    let without = CoreConfig {
        has_python: false,
        ..config(dir.path())
    };
    let core = Core::start(without, quiet.clone(), quiet.clone()).unwrap_or_else(|e| panic!("{e}"));
    let status = core.rt.block_on(core.ytdlp_status());
    assert!(!status.supported && !status.installed);
    let refused = core.rt.block_on(core.install_ytdlp(quiet));
    assert!(matches!(&refused, Err(CoreError::Failed { reason }) if reason.starts_with("This build can't")));
    core.rt.block_on(core.service.shutdown());
}

/// Kotlin calls from its own threads, where no runtime is entered.
#[test]
fn calls_that_start_work_run_outside_the_runtime() {
    let dir = saganak_tempdir::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let quiet = Arc::new(Quiet::default());
    let core = Core::start(config(dir.path()), quiet.clone(), quiet).unwrap_or_else(|e| panic!("{e}"));
    let mut settings: serde_json::Value = serde_json::from_str(&core.settings_json()).unwrap_or_default();
    settings["queues"] = serde_json::json!([{ "name": "Night" }]);
    for off in ["torrent_dht", "torrent_incoming", "torrent_upnp"] {
        settings[off] = false.into();
    }
    let saved = core.update_settings_json(settings.to_string()).unwrap_or_default();
    assert!(saved.contains("\"Night\""), "{saved}");
    core.set_queue(vec![1], Some("Night".into()));
    core.rename_queue("Night".into(), "Day".into());
    core.delete_queue("Day".into());
    assert!(!core.settings_json().contains("\"Day\""));
    core.remote_answer(r#"{"type":"list"}"#.into());
    core.empty_deleted();
    #[cfg(feature = "torrent")]
    {
        let magnet = format!("magnet:?xt=urn:btih:{}", "ab".repeat(20));
        let lookup = core.torrent_lookup(magnet).unwrap_or_else(|e| panic!("{e}"));
        lookup.cancel();
    }
    core.rt.block_on(core.service.shutdown());
}

#[test]
fn a_torrent_summary_carries_its_fixed_facts() {
    use saganak_domain::torrent::{InfoHash, TorrentSpec, WaitReason};

    let spec = TorrentSpec {
        hash: Some(InfoHash::v1([0xab; 20])),
        name: "Pack".into(),
        private: true,
        pieces: 10,
        piece_length: 1 << 20,
        files: 3,
        wait: Some(WaitReason::DiskGone),
        comment: Some("Made for a test".into()),
        ..TorrentSpec::default()
    };
    let s = crate::torrent_records::FfiTorrentSummary::from(&spec);
    assert_eq!(s.hash.as_deref(), Some("abababababababababababababababababababab"));
    assert_eq!(
        (s.private, s.pieces, s.files, s.layout.as_str()),
        (true, 10, 3, "SUBFOLDER")
    );
    assert_eq!(s.wait.as_deref(), Some("DiskGone"));
    assert_eq!(s.comment.as_deref(), Some("Made for a test"));
    assert!(s.magnet.is_some_and(|m| m.starts_with("magnet:?xt=urn:btih:abab")));
}

#[cfg(feature = "torrent")]
#[test]
fn add_errors_keep_their_kind_and_figures() {
    use saganak_service::torrent::TorrentAddError;

    let crate::torrent_records::FfiTorrentAddError::Failed { kind, count, free, .. } =
        TorrentAddError::NoSpace { needed: 9, free: 4 }.into();
    assert_eq!((kind.as_str(), count, free), ("NO_SPACE", 9, 4));
}

#[cfg(feature = "torrent")]
#[test]
fn a_document_folder_refuses_names_it_changes() {
    use saganak_domain::torrent::RelPath;
    use saganak_torrent::storage::{FileBackend, OpenMode};

    let backend = crate::saf_backend::SafBackend::new(Arc::new(Quiet::default()), "tree".into());
    assert!(
        backend.exists(&RelPath::from_parts(&["Pack", "a.bin"])),
        "listed once from the folder"
    );
    assert!(!backend.exists(&RelPath::from_parts(&["Pack", "b.bin"])));
    let err = backend
        .open(&RelPath::from_parts(&["Pack", "c:d.bin"]), OpenMode::Create)
        .expect_err("a changed name is refused");
    assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
    assert!(!backend.exists(&RelPath::from_parts(&["Pack", "c:d.bin"])));
    assert_eq!(backend.free_space(), Some(1));
}

#[test]
fn finished_torrent_files_reach_the_gallery_unless_hidden() {
    use saganak_service::Storage as _;

    let host = Arc::new(Quiet::default());
    let storage = host::AndroidStorage {
        host: host.clone(),
        files: saganak_service::PathStorage::new("/sd/Download"),
        hidden: vec!["/sd/vault".into()],
        naming: Mutex::new(()),
    };
    storage.files_finished(&[
        "/sd/Download/Pack/a.jpg".into(),
        "/sd/vault/b.jpg".into(),
        "/sd/.Download/c.jpg".into(),
    ]);
    assert_eq!(*host.scanned.lock().unwrap(), ["/sd/Download/Pack/a.jpg"]);
}

#[cfg(feature = "torrent")]
#[test]
fn torrent_names_are_checked_for_the_form() {
    assert!(crate::torrent::torrent_name_allowed("Season 1".into()));
    assert!(!crate::torrent::torrent_name_allowed("a/b".into()));
    assert!(!crate::torrent::torrent_name_allowed("..".into()));
}
