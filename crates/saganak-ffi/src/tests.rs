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
    told: Mutex<Vec<(String, u32)>>,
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
    fn request_waiting(&self, request: FfiRequest, waiting: u32) {
        self.told
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((request.title, waiting));
    }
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
    fn local_address(&self) -> Option<String> {
        None
    }
    fn default_gateway(&self) -> Option<String> {
        None
    }
    fn on_hotspot(&self, _address: String) -> bool {
        false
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
    fn saf_rename_dir(&self, _tree: String, _path: String, _name: String) -> Result<(), HostError> {
        Ok(())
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
    fn requests_changed(&self) {}
    fn devices_changed(&self) {}
    fn live(&self, _stats: Vec<FfiLive>) {}
    fn sending(&self, _now: Vec<crate::devices::FfiSending>) {}
    fn log_changed(&self) {}
    fn network_changed(&self) {}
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
        devices_file: at("devices.json"),
        device_name: "Phone".into(),
    }
}

#[test]
fn a_download_crosses_both_ways_unchanged() {
    let mut d = saganak_domain::download::Download::new("https://example.com/a.iso", "a.iso", 1_000);
    d.id = DownloadId(7);
    d.total_bytes = Some(4096);
    d.network = saganak_domain::download::NetworkChoice::Own(saganak_domain::network::NetworkRule {
        avoid_metered: true,
        avoid_public: true,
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
    assert_eq!(core.stats("ALL".into(), None, None).all_time_files, 0);
    let bars = |from: &str, to: &str| {
        let report = core.stats("DAYS".into(), Some(from.into()), Some(to.into()));
        (report.unit, report.buckets.len())
    };
    assert_eq!(bars("2025-03-01", "2025-03-10"), ("DAY".to_owned(), 10));
    assert_eq!(bars("2025-01-01", "2025-12-31"), ("MONTH".to_owned(), 12));
    assert_eq!(bars("2025-03-01", "tomorrow").0, "HOUR", "today instead");
    let done = saganak_domain::download::Download::new("https://example.com/a.iso", "a.iso", 1);
    let category = saganak_domain::files::FileCategory::Other;
    core.service.stats().file_finished(&done, category, true);
    let largest = core.stats("ALL".into(), None, None).largest;
    let id = largest.map_or(0, |f| f.id);
    assert!(id > 0);
    core.delete_stats_file(id);
    assert!(core.stats("ALL".into(), None, None).largest.is_none());
    core.rt.block_on(core.service.shutdown());
}

#[test]
fn settings_always_come_with_every_network_rule() {
    let dir = saganak_tempdir::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let quiet = Arc::new(Quiet::default());
    let core = Core::start(config(dir.path()), quiet.clone(), quiet).unwrap_or_else(|e| panic!("{e}"));
    let read = |json: &str| serde_json::from_str::<serde_json::Value>(json).unwrap_or_default();
    let mut settings = read(&core.settings_json());
    for row in [
        "network",
        "network_torrent",
        "network_share",
        "network_receive",
        "network_send",
    ] {
        assert!(settings[row]["types"].is_array(), "{row}");
    }
    assert_eq!(settings["torrent_seed_metered"], false);
    settings["network_share"]["avoid_metered"] = false.into();
    let saved = read(&core.update_settings_json(settings.to_string()).unwrap_or_default());
    assert_eq!(saved["network_share"]["avoid_metered"], false);
    assert_eq!(saved["torrent_seed_metered"], true, "older versions read this one");
    core.rt.block_on(core.service.shutdown());
}

#[test]
fn a_held_download_names_the_network() {
    let dir = saganak_tempdir::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let quiet = Arc::new(Quiet::default());
    let core = Core::start(config(dir.path()), quiet.clone(), quiet).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(core.network_hold(1), Vec::<String>::new(), "there is no such download");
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
    assert_eq!(core.requests(), []);
    assert_eq!(core.reject_requests(vec![1]), 0);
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
fn a_request_is_answered_from_outside_the_runtime() {
    use saganak_domain::requests::{Sender, SenderKind};
    use saganak_service::RequestPayload;

    let dir = saganak_tempdir::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let quiet = Arc::new(Quiet::default());
    let core = Core::start(config(dir.path()), quiet.clone(), quiet.clone()).unwrap_or_else(|e| panic!("{e}"));
    core.set_network(false, false, None);
    let send = |url: &str| {
        let sender = Sender {
            kind: SenderKind::Lan,
            key: "lan:192.168.1.5".into(),
            name: "Firefox".into(),
        };
        let payload = RequestPayload {
            add: saganak_ipc::AddMessage::of_urls([url.to_owned()]),
            ..RequestPayload::default()
        };
        core.service
            .receive_request(sender, None, payload)
            .unwrap_or_else(|e| panic!("{e}"))[0]
            .0
    };
    let first = send("https://example.com/a.zip");
    assert_eq!(*quiet.told.lock().unwrap(), [("a.zip".to_owned(), 1)]);
    let list = core.requests();
    assert_eq!(
        (list[0].id, list[0].sender_kind.as_str(), list[0].state.as_str()),
        (first, "LAN", "WAITING")
    );
    assert_eq!(core.request_links(first).names, ["a.zip"]);
    let message = core.request_message(first).unwrap_or_default();
    assert!(message.contains(r#""url":"https://example.com/a.zip""#), "{message}");
    let how = |paused| FfiAcceptHow {
        paused,
        main_queue: false,
        queue: None,
        kind: None,
        dir_ref: None,
    };
    assert_eq!(core.accept_requests(vec![first], how(true)).accepted, 1);
    assert_eq!(core.downloads().len(), 1);
    assert_eq!(core.request_message(first), None);

    let second = send("https://example.com/b.zip");
    assert_eq!(core.reject_requests(vec![second]), 1);
    assert!(core.restore_request(second));
    let magnet = send(&format!("magnet:?xt=urn:btih:{}", "ab".repeat(20)));
    let done = core.accept_requests(vec![magnet], how(false));
    assert_eq!((done.accepted, done.choose), (0, vec![magnet]));
    assert!(core.finish_request(magnet));
    assert_eq!(core.downloads().len(), 1);
    core.rt.block_on(core.service.shutdown());
}

#[test]
fn the_receiver_turns_links_into_requests() {
    use std::io::{Read as _, Write as _};

    let dir = saganak_tempdir::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let quiet = Arc::new(Quiet::default());
    let core = Core::start(config(dir.path()), quiet.clone(), quiet).unwrap_or_else(|e| panic!("{e}"));
    let wait = tokio::runtime::Runtime::new().unwrap();
    let begin = || {
        wait.block_on(core.start_receiver("Phone".into(), "1.0.0".into()))
            .unwrap()
    };
    assert_eq!(begin(), None, "off by default");
    let mut settings: serde_json::Value = serde_json::from_str(&core.settings_json()).unwrap_or_default();
    settings["receive_links"] = true.into();
    core.update_settings_json(settings.to_string()).unwrap_or_default();
    let old = core.adopt_receiver_code("482913".into(), 0);
    assert_eq!(old, "482913");
    let port = begin().unwrap();
    assert_eq!(core.receiver_port(), Some(port));

    let add = |code: &str| {
        let body = r#"{"type":"add","items":[{"url":"https://example.com/a.zip"}]}"#;
        let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        let head = format!(
            "POST /add HTTP/1.1\r\nX-Saganak-Code: {code}\r\nContent-Length: {}",
            body.len()
        );
        s.write_all(format!("{head}\r\n\r\n{body}").as_bytes()).unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap_or_default();
        out
    };
    assert!(add(&old).contains(r#""pending":true"#));
    assert_eq!((core.requests().len(), core.downloads().len()), (1, 0));
    let new = wait.block_on(core.renew_receiver_code()).unwrap();
    assert_eq!(core.receiver_port(), Some(port));
    assert!(add(&old).starts_with("HTTP/1.1 401"));
    assert!(add(&new).starts_with("HTTP/1.1 200"));
    wait.block_on(core.stop_receiver());
    assert_eq!(core.receiver_port(), None);
    core.rt.block_on(core.service.shutdown());
}

#[test]
fn a_torrent_summary_carries_its_fixed_facts() {
    use saganak_domain::torrent::{InfoHash, PieceOrder, SeedStop, TorrentSpec, WaitReason};

    let mut spec = TorrentSpec {
        hash: Some(InfoHash::v1([0xab; 20])),
        name: "Pack".into(),
        private: true,
        pieces: 10,
        piece_length: 1 << 20,
        files: 3,
        wait: Some(WaitReason::DiskGone),
        comment: Some("Made for a test".into()),
        use_existing: true,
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
    assert!(s.use_existing);
    assert!(!s.share_waits && !s.in_order);
    assert!(s.magnet.is_some_and(|m| m.starts_with("magnet:?xt=urn:btih:abab")));
    spec.seed_stop = Some(SeedStop::Metered);
    spec.order = PieceOrder::Sequential { first_last: false };
    let s = crate::torrent_records::FfiTorrentSummary::from(&spec);
    assert!(s.share_waits && s.in_order);
}

#[cfg(feature = "torrent")]
#[test]
fn general_figures_that_are_not_known_are_marked() {
    use saganak_service::torrent::{SessionTotals, SharingState, TorrentGeneral};
    use saganak_torrent::details::PieceMap;
    use saganak_torrent::snapshot::PeerCounts;

    let resting = TorrentGeneral {
        sharing: SharingState::default(),
        session: SessionTotals {
            down: 9,
            up: 4,
            wasted: 1,
        },
        peers: None,
        peer_limit: 100,
        swarm_seeds: None,
        swarm_leechers: Some(3),
        next_announce_ms: None,
        pieces: None,
    };
    let g = crate::torrent_detail::FfiTorrentGeneral::from(resting.clone());
    assert_eq!((g.session_down, g.session_up, g.wasted), (9, 4, 1));
    assert_eq!((g.connections, g.seeds, g.others), (-1, -1, -1));
    assert_eq!((g.swarm_seeds, g.swarm_leechers), (-1, 3));
    assert_eq!((g.next_announce_ms, g.complete_at, g.pieces), (-1, 0, None));

    let running = TorrentGeneral {
        peers: Some(PeerCounts {
            connected: 5,
            connecting: 2,
            seeders: 1,
            seen: 9,
        }),
        pieces: Some(PieceMap {
            have: [0x80].into(),
            total: 3,
            arriving: [2].into(),
        }),
        ..resting
    };
    let g = crate::torrent_detail::FfiTorrentGeneral::from(running);
    assert_eq!((g.connections, g.seeds, g.others), (7, 1, 4));
    let pieces = g.pieces.unwrap();
    assert_eq!((pieces.have, pieces.total, pieces.arriving), (vec![0x80], 3, vec![2]));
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

#[test]
fn a_devices_page_opens_and_nothing_is_sent_to_strangers() {
    let dir = saganak_tempdir::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let quiet = Arc::new(Quiet::default());
    let core = Core::start(config(dir.path()), quiet.clone(), quiet).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(core.device_name(), "Phone");
    core.set_device_name(" My phone ".into());
    assert_eq!(core.device_name(), "My phone");
    let opened = core.rt.block_on(core.set_findable(true, "1".into()));
    assert!(opened.is_ok() && core.findable() && core.receiver_port().is_some());
    let failed = core.rt.block_on(core.pair_with("example.com".into()));
    assert_eq!(failed.as_deref(), Some("address"));
    let magnet = "magnet:?xt=urn:btih:0123456789012345678901234567890123456789";
    assert_eq!(
        core.send_torrent("aa".into(), magnet.into(), None).as_deref(),
        Some("device")
    );
    assert_eq!(core.send_downloads("aa".into(), vec![1]).as_deref(), Some("device"));
    let closed = core.rt.block_on(core.set_findable(false, "1".into()));
    assert!(closed.is_ok() && !core.findable() && core.receiver_port().is_none());
    assert_eq!((core.devices().len(), core.sent().len()), (0, 0));
    core.rt.block_on(core.service.shutdown());
}

#[test]
fn an_update_answer_crosses_whole() {
    use saganak_service::{NoteBlock, NoteKind, NoteRun, Release, UpdateAnswer, UpdateBuild, VersionNotes};
    let run = NoteRun {
        text: "page".into(),
        code: true,
        link: Some("https://p".into()),
        ..NoteRun::default()
    };
    let block = NoteBlock {
        kind: NoteKind::Item,
        depth: 2,
        runs: vec![run],
    };
    let release = Release {
        version: "0.9.0".into(),
        page: "https://r".into(),
        asset_name: "a.apk".into(),
        asset_url: "https://a".into(),
        size: 5,
        sha256: None,
        build: Some(UpdateBuild {
            number: 110,
            commit: "0123456".into(),
        }),
    };
    let answer = FfiUpdateAnswer::from(UpdateAnswer {
        offer: Some(release.clone()),
        notes: vec![VersionNotes {
            version: "0123456".into(),
            blocks: vec![block],
        }],
        changes: Some(1),
        ignored: true,
        note: None,
    });
    assert_eq!((answer.changes, answer.ignored, answer.note), (Some(1), true, None));
    let offer = answer.offer.unwrap_or_else(|| panic!("an offer"));
    assert_eq!(offer.id, "build:0123456");
    assert_eq!(Release::from(offer), release);
    let block = &answer.notes[0].blocks[0];
    assert_eq!(
        (answer.notes[0].version.as_str(), block.kind, block.depth),
        ("0123456", FfiNoteKind::Item, 2)
    );
    let run = &block.runs[0];
    assert_eq!((run.text.as_str(), run.link.as_deref()), ("page", Some("https://p")));
    assert_eq!((run.bold, run.italic, run.code), (false, false, true));
}

#[derive(Default)]
struct Told(Mutex<Vec<(u64, u64)>>);

impl crate::video::InstallProgress for Told {
    fn progress(&self, done: u64, total: u64) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((done, total));
    }
}

#[test]
fn the_first_and_the_last_progress_are_told() {
    let told = Arc::new(Told::default());
    let progress = crate::video::throttled(told.clone());
    for done in 1..=10 {
        progress(done, 10);
    }
    let seen = told.0.lock().unwrap_or_else(PoisonError::into_inner).clone();
    assert_eq!((seen.first(), seen.last()), (Some(&(1, 10)), Some(&(10, 10))));
}

#[test]
fn files_of_a_device_need_room_and_name_their_device() {
    use saganak_domain::requests::{Sender, SenderKind};
    use saganak_service::{Offer, OfferedFile, RequestPayload};

    let dir = saganak_tempdir::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let quiet = Arc::new(Quiet::default());
    let core = Core::start(config(dir.path()), quiet.clone(), quiet).unwrap_or_else(|e| panic!("{e}"));
    core.set_network(false, false, None);
    let sender = Sender {
        kind: SenderKind::Device,
        key: "dev:ab".into(),
        name: "Desk".into(),
    };
    let file = |no: u32, size| OfferedFile {
        no,
        name: format!("{no}.mp4"),
        size,
        tag: "\"1-1\"".into(),
    };
    let payload = RequestPayload {
        offer: Some(Offer {
            uid: "cd".into(),
            files: vec![file(0, 60), file(1, 40)],
        }),
        ..RequestPayload::default()
    };
    let id = core
        .service
        .receive_request(sender, Some("cd"), payload)
        .unwrap_or_else(|e| panic!("{e}"))[0]
        .0;
    assert_eq!(
        (core.requests()[0].kind.as_str(), core.requests()[0].items),
        ("FILES", 2)
    );
    let links = core.request_links(id);
    assert_eq!(
        (links.names, links.sizes),
        (vec!["0.mp4".to_owned(), "1.mp4".into()], vec![60, 40])
    );
    assert_eq!(core.request_message(id), None, "the add sheet can't take it");
    let how = |kind: Option<&str>| FfiAcceptHow {
        paused: true,
        main_queue: false,
        queue: None,
        kind: kind.map(str::to_owned),
        dir_ref: kind.map(|_| "content://tree".to_owned()),
    };
    // That folder has room for one byte.
    let full = core.accept_requests(vec![id], how(Some("SAF")));
    assert_eq!((full.accepted, full.no_room.len()), (0, 1));
    assert_eq!((full.no_room[0].id, full.no_room[0].missing), (id, 99));
    assert_eq!(core.accept_requests(vec![id], how(None)).accepted, 1);
    let downloads = core.downloads();
    assert_eq!(downloads.len(), 2);
    assert!(
        downloads
            .iter()
            .all(|d| d.from_device.as_deref() == Some("ab") && !d.waits_for_device)
    );
    core.rt.block_on(core.service.shutdown());
}

#[test]
fn what_is_sent_can_be_paused_and_removed() {
    use saganak_domain::requests::{FileState, SentFile, SentRequest, SentState};

    let dir = saganak_tempdir::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let config = config(dir.path());
    let request = SentRequest {
        id: 0,
        uid: "cd".into(),
        device_id: "ab".into(),
        device_name: "Desk".into(),
        created_at: saganak_engine::now_ms(),
        title: "a.mp4".into(),
        items: 1,
        state: SentState::Accepted,
        tries: 0,
        next_try: None,
        error: None,
        offer: None,
    };
    let file = SentFile {
        no: 0,
        name: "a.mp4".into(),
        size: 60,
        tag: "\"1-1\"".into(),
        place: "/a.mp4".into(),
        state: FileState::Failed,
        done: 20,
        error: Some("storage".into()),
    };
    let id = {
        std::fs::create_dir_all(&config.data_dir).unwrap_or_else(|e| panic!("{e}"));
        let db =
            Database::open(std::path::Path::new(&config.data_dir).join("saganak.db")).unwrap_or_else(|e| panic!("{e}"));
        db.sent()
            .insert_offer(&request, &[file])
            .unwrap_or_else(|e| panic!("{e}"))
    };
    let quiet = Arc::new(Quiet::default());
    let core = Core::start(config, quiet.clone(), quiet).unwrap_or_else(|e| panic!("{e}"));
    let shown = crate::devices::FfiSentFile {
        name: "a.mp4".into(),
        size: 60,
        done: 20,
        state: "FAILED".into(),
        error: Some("storage".into()),
        place: "/a.mp4".into(),
    };
    assert_eq!(core.sent_files(id), [shown]);
    assert_eq!(core.sent_files(id + 1).len(), 0);
    let on_hold = || core.sent()[0].offer.as_ref().map(|o| o.on_hold);
    assert!(core.pause_sent(id) && !core.pause_sent(id));
    assert_eq!(on_hold(), Some(true));
    assert!(core.resume_sent(id));
    assert_eq!(on_hold(), Some(false));
    core.remove_sent(vec![id]);
    assert_eq!(core.sent().len(), 0);
    core.rt.block_on(core.service.shutdown());
}

#[cfg(feature = "torrent")]
#[test]
fn a_torrent_matches_files_in_a_picked_folder() {
    let dir = saganak_tempdir::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let quiet = Arc::new(Quiet::default());
    let core = Core::start(config(dir.path()), quiet.clone(), quiet).unwrap_or_else(|e| panic!("{e}"));
    let mut torrent = b"d4:infod5:filesl".to_vec();
    torrent.extend_from_slice(b"d6:lengthi10e4:pathl5:a.bineed6:lengthi10e4:pathl5:b.binee");
    torrent.extend_from_slice(b"e4:name4:Pack12:piece lengthi16384e6:pieces20:01234567890123456789ee");
    let files = crate::import::ImportFiles::new();
    files.add("Pack.torrent".into(), torrent);
    let draft = core.import_torrents("FLUD".into(), files);
    assert_eq!(draft.app(), "Flud");
    let plan = draft.plan();
    assert!(plan.items[0].ticked && !plan.items[0].problem, "{:?}", plan.items);

    draft.set_folder("SAF".into(), "content://tree".into());
    let plan = draft.plan();
    assert_eq!(plan.items[0].absent, ["Pack/b.bin"]);
    assert!(plan.items[0].problem && !plan.folder_unusable, "{:?}", plan.items);
    draft.leave_out_missing(plan.items[0].key.clone(), true);
    let plan = draft.plan();
    assert!(plan.items[0].skips_absent && !plan.items[0].problem, "{:?}", plan.items);
    assert_eq!(plan.items[0].size, 10);

    draft.set_ticked(plan.items[0].key.clone(), false);
    assert!(!draft.plan().items[0].ticked);
    draft.set_ticked(plan.items[0].key.clone(), true);
    let result = draft.apply().unwrap_or_else(|| panic!("another import runs"));
    assert_eq!((result.torrents, result.unfinished.len()), (1, 1));
    assert_eq!(core.last_import().map(|l| l.app), Some("Flud".to_owned()));
    assert_eq!(core.undo_import().map(|u| u.removed), Some(1));
    assert_eq!(core.downloads().len(), 0);
}
