#![allow(clippy::unwrap_used)]

//! Bringing over what another app holds. Its files are invented, and until a download starts here they stay as they are.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;

use saganak_domain::download::{Download, DownloadId, ErrorKind, Status, StorageTarget};
use saganak_domain::import::{App as Source, SecretKind, SettingKey};
use saganak_domain::settings::DeleteMode;
use saganak_domain::torrent::{SeedStop, WaitReason};
use saganak_service::import::{Choices, Import, ImportReport, Outcome, Part, Why};
use saganak_store::Database;
use saganak_testkit::import::{QbProfile, Resume, written};
use saganak_testkit::swarm::{Content, PIECE, Swarm, make_content};
use saganak_testkit::{Config, TestServer, sample_data};

use super::common::{App, open, quiet_settings};

fn everything() -> Choices {
    Choices {
        parts: [
            Part::UnfinishedTorrents,
            Part::FinishedTorrents,
            Part::UnfinishedDownloads,
            Part::FinishedDownloads,
            Part::Queues,
            Part::Rules,
            Part::Banned,
        ]
        .into(),
        ..Choices::default()
    }
}

fn read(app: &App, place: &Path) -> Arc<Import> {
    let found = app.service.import_recognise(place).unwrap();
    app.service.import_read(&found, &AtomicBool::new(false)).unwrap()
}

async fn bring(app: &App, import: &Arc<Import>, choices: Choices) -> ImportReport {
    app.service
        .import_apply(Arc::clone(import), choices, Arc::default(), Box::new(|_, _| {}))
        .await
        .unwrap()
}

/// Every file under `dir` with its time and bytes.
fn all_of(dir: &Path) -> BTreeMap<PathBuf, (SystemTime, Vec<u8>)> {
    let mut out = BTreeMap::new();
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            out.extend(all_of(&path));
        } else {
            let modified = fs::metadata(&path).unwrap().modified().unwrap();
            out.insert(path.clone(), (modified, fs::read(&path).unwrap()));
        }
    }
    out
}

/// The folder of the other app.
struct Theirs {
    dir: PathBuf,
}

impl Theirs {
    fn new(root: &Path) -> Self {
        let dir = root.join("theirs");
        fs::create_dir_all(&dir).unwrap();
        Self { dir }
    }

    fn put(&self, name: &str, bytes: &[u8]) {
        let path = self.dir.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }

    /// The content with only its first `pieces` pieces, as qBittorrent leaves it: files in full length with its ending.
    fn partly(&self, content: &Content, pieces: usize) -> Resume {
        let there = pieces * content.piece_length as usize;
        let mut names = Vec::new();
        let mut start = 0;
        for (i, (name, _)) in content.files.iter().enumerate() {
            let mut bytes = content.bytes_of(i);
            let kept = there.saturating_sub(start).min(bytes.len());
            start += bytes.len();
            bytes[kept..].fill(0);
            names.push(if kept == bytes.len() {
                format!("content/{name}")
            } else {
                format!("content/{name}.!qB")
            });
            self.put(names.last().unwrap(), &bytes);
        }
        let total = start.div_ceil(content.piece_length as usize);
        let have: Vec<bool> = (0..total).map(|i| i < pieces).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        Resume::of(content, &self.dir).have(&have).texts("mapped_files", &names)
    }

    fn whole(&self, content: &Content) -> Resume {
        self.partly(content, usize::MAX / content.piece_length as usize)
            .int("completed_time", 1_700_000_000)
    }

    /// A list of the other download manager with one unfinished file, 600 and 400 bytes of whose parts are there.
    fn list(&self, url: &str, data: &[u8]) -> PathBuf {
        let file = written(&self.dir.join("a.bin"));
        let middle = data.len() / 2;
        let mut part = vec![0; data.len()];
        part[..600].copy_from_slice(&data[..600]);
        part[middle..middle + 400].copy_from_slice(&data[middle..middle + 400]);
        self.put("a.bin.mdm.part", &part);
        let state = format!(
            r#"{{"version":1,"size":{size},"validators":{{"etag":"\"v1\""}},"segments":[
                {{"start":0,"end":{middle},"cursor":600}},{{"start":{middle},"end":{size},"cursor":{cursor}}}]}}"#,
            size = data.len(),
            cursor = middle + 400,
        );
        self.put("a.bin.mdm.json", state.as_bytes());
        self.put("done.bin", b"finished");
        let done = written(&self.dir.join("done.bin"));
        let list = format!(
            r#"{{"version":3,"items":[
                {{"id":1,"url":"{url}","file_name":"a.bin","dest":"{file}"}},
                {{"id":2,"url":"{url}?done","file_name":"done.bin","dest":"{done}","status":"Complete","size":8}}]}}"#
        );
        self.put("misterdownloadmanager/downloads.json", list.as_bytes());
        self.dir.join("misterdownloadmanager")
    }
}

fn ids(app: &App) -> Vec<DownloadId> {
    app.service.downloads().iter().map(|d| d.id).collect()
}

fn only(app: &App) -> Download {
    let mut all = app.service.downloads();
    assert_eq!(all.len(), 1);
    all.remove(0)
}

fn paused(app: &App) -> DownloadId {
    let all = app.service.downloads();
    all.iter().find(|d| d.status == Status::Paused).unwrap().id
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn no_way_of_deleting_touches_borrowed_files() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let theirs = Theirs::new(dir.path());
    let profile = QbProfile::new(&theirs.dir);
    let half = make_content(&[("a.bin", 40_000), ("b.bin", 30_000)], PIECE, &[]);
    profile.add(&half, &theirs.partly(&half, 2));
    let list = theirs.list("http://127.0.0.1:9/a.bin", &sample_data(4_000));
    let before = all_of(&theirs.dir);

    let app = open(dir.path(), Some(&quiet_settings()), true);
    let torrents = read(&app, &profile.base);
    let files = read(&app, &list);
    for mode in [
        Some(DeleteMode::Record),
        Some(DeleteMode::RecordAndFiles),
        Some(DeleteMode::Files),
        None,
    ] {
        for import in [&torrents, &files] {
            let report = bring(&app, import, everything()).await;
            assert!(report.added() > 0, "{mode:?}: {:?}", report.left_out);
            let list = ids(&app);
            app.service.recheck_torrents(&list).await;
            let moved = StorageTarget::folder(&app.out.to_string_lossy());
            for d in app.service.downloads().iter().filter(|d| d.torrent.is_some()) {
                assert!(app.service.move_torrent(d.id, &moved).await.is_err());
            }
            assert_eq!(all_of(&theirs.dir), before, "{mode:?}");
            match mode {
                Some(mode) => app.service.delete(&list, mode).await,
                None => assert_eq!(app.service.undo_import().await.unwrap().removed, list.len()),
            }
            assert_eq!(all_of(&theirs.dir), before, "{mode:?}");
            app.service.delete(&list, DeleteMode::RecordAndFiles).await;
            app.service.empty_deleted();
            assert_eq!(app.service.downloads().len(), 0);
            assert_eq!(all_of(&theirs.dir), before, "{mode:?}");
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_unfinished_torrent_goes_on_from_where_it_was() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let theirs = Theirs::new(dir.path());
    let profile = QbProfile::new(&theirs.dir);
    let swarm = Swarm::new(&[("a.bin", 600_000), ("b.bin", 200_000)], 1).await;
    // 30 of 49 pieces.
    profile.add(&swarm.content, &theirs.partly(&swarm.content, 30));
    let app = open(dir.path(), Some(&quiet_settings()), true);
    let import = read(&app, &profile.base);
    let plan = app.service.import_plan(&import, &everything());
    assert_eq!(plan.items[0].outcome, Outcome::Resumes(61));
    bring(&app, &import, everything()).await;
    let d = only(&app);
    assert_eq!((d.status, d.downloaded_bytes), (Status::Paused, 30 * u64::from(PIECE)));

    app.service.resume(&[d.id]);
    let d = app
        .wait_for(d.id, "the rest", |d| {
            d.status == Status::Completed || d.status == Status::Failed
        })
        .await;
    assert_eq!((d.status, d.adopt), (Status::Completed, None), "{:?}", d.failure);
    let missing = 800_000 - 30 * u64::from(PIECE);
    let written = app.disk.quota.used.load(Ordering::SeqCst);
    assert!(
        written < missing + 2 * u64::from(PIECE),
        "{written} of {missing} missing bytes"
    );
    let root = theirs.dir.join("content");
    assert!(fs::read(root.join("a.bin")).unwrap() == swarm.content.bytes_of(0));
    assert!(fs::read(root.join("b.bin")).unwrap() == swarm.content.bytes_of(1));
    assert_eq!(fs::read_dir(&root).unwrap().count(), 2);
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_running_source_app_holds_the_start() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let theirs = Theirs::new(dir.path());
    let profile = QbProfile::new(&theirs.dir);
    let swarm = Swarm::new(&[("a.bin", 200_000)], 1).await;
    profile.add(&swarm.content, &theirs.partly(&swarm.content, 4));
    let app = open(dir.path(), Some(&quiet_settings()), true);
    bring(&app, &read(&app, &profile.base), everything()).await;
    let before = all_of(&theirs.dir);
    let id = only(&app).id;
    app.open_elsewhere.store(true, Ordering::SeqCst);
    app.service.resume(&[id]);
    app.wait_for(id, "the other app", |d| {
        d.torrent.as_ref().and_then(|t| t.wait) == Some(WaitReason::OtherAppOpen)
    })
    .await;
    assert_eq!(all_of(&theirs.dir), before);

    app.open_elsewhere.store(false, Ordering::SeqCst);
    app.service.resume(&[id]);
    app.wait_for(id, "the end", |d| d.status == Status::Completed).await;
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_wrong_folder_is_found_out_before_anything_is_written() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let theirs = Theirs::new(dir.path());
    let profile = QbProfile::new(&theirs.dir);
    let swarm = Swarm::new(&[("a.bin", 200_000)], 1).await;
    let resume = theirs.partly(&swarm.content, 4);
    profile.add(&swarm.content, &resume);
    theirs.put("content/a.bin.!qB", &sample_data(200_000));
    let app = open(dir.path(), Some(&quiet_settings()), true);
    bring(&app, &read(&app, &profile.base), everything()).await;
    let before = all_of(&theirs.dir);
    let id = only(&app).id;
    app.service.resume(&[id]);
    app.wait_for(id, "the question", |d| {
        d.torrent.as_ref().and_then(|t| t.wait) == Some(WaitReason::ForeignFiles)
    })
    .await;
    assert_eq!(all_of(&theirs.dir), before);

    app.service.use_existing_files(&[id]);
    app.wait_for(id, "the end", |d| d.status == Status::Completed).await;
    assert!(fs::read(theirs.dir.join("content/a.bin")).unwrap() == swarm.content.bytes_of(0));
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_finished_torrent_stays_quiet_until_told() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let theirs = Theirs::new(dir.path());
    let profile = QbProfile::new(&theirs.dir);
    let content = make_content(&[("a.bin", 100_000), ("b.bin", 50_000)], PIECE, &[]);
    profile.add(&content, &theirs.whole(&content));
    let app = open(dir.path(), Some(&quiet_settings()), true);
    bring(&app, &read(&app, &profile.base), everything()).await;
    let d = only(&app);
    assert_eq!((d.status, d.downloaded_bytes), (Status::Completed, 150_000));
    assert_eq!(d.torrent.unwrap().seed_stop, Some(SeedStop::User));

    let before = all_of(&theirs.dir);
    app.service.resume(&[d.id]);
    let d = app
        .wait_for(d.id, "sharing", |d| {
            d.adopt.is_none()
                || d.status == Status::Failed
                || d.torrent
                    .as_ref()
                    .is_some_and(|t| t.seed_stop == Some(SeedStop::FilesChanged))
        })
        .await;
    assert!(d.status.is_seeding(), "{d:?}");
    assert_eq!(all_of(&theirs.dir), before);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sharing_renames_nothing_while_the_other_app_is_open() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let theirs = Theirs::new(dir.path());
    let profile = QbProfile::new(&theirs.dir);
    let content = make_content(&[("a.bin", 100_000), ("b.bin", 50_000)], PIECE, &[]);
    theirs.put("content/a.bin", &content.bytes_of(0));
    // b.bin wasn't selected; only its start is there, in the piece it shares with a.bin.
    let mut other = content.bytes_of(1);
    other[7 * PIECE as usize - 100_000..].fill(0);
    theirs.put("content/.unwanted/b.bin.!qB", &other);
    let resume = Resume::of(&content, &theirs.dir)
        .have(&[true, true, true, true, true, true, true, false, false, false])
        .ints("file_priority", &[1, 0])
        .int("completed_time", 1_700_000_000)
        .texts("mapped_files", &["content/a.bin", "content/.unwanted/b.bin.!qB"]);
    profile.add(&content, &resume);
    let app = open(dir.path(), Some(&quiet_settings()), true);
    bring(&app, &read(&app, &profile.base), everything()).await;
    let d = only(&app);
    assert_eq!((d.status, d.downloaded_bytes), (Status::Completed, 100_000));

    let before = all_of(&theirs.dir);
    app.open_elsewhere.store(true, Ordering::SeqCst);
    app.service.resume(&[d.id]);
    let stop = |d: &Download| d.torrent.as_ref().and_then(|t| t.seed_stop);
    let d = app
        .wait_for(d.id, "the other app", |d| stop(d) == Some(SeedStop::OtherAppOpen))
        .await;
    assert_eq!(d.status, Status::Completed);
    assert!(d.adopt.is_some());
    assert_eq!(all_of(&theirs.dir), before);

    app.open_elsewhere.store(false, Ordering::SeqCst);
    app.service.resume(&[d.id]);
    let d = app
        .wait_for(d.id, "sharing", |d| {
            d.adopt.is_none() || d.status == Status::Failed || stop(d) == Some(SeedStop::FilesChanged)
        })
        .await;
    assert!(d.status.is_seeding(), "{d:?}");
    assert!(theirs.dir.join("content/b.bin.part").is_file());
    assert!(!theirs.dir.join("content/.unwanted").exists());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_partial_file_asks_only_for_the_rest() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let theirs = Theirs::new(dir.path());
    let data = sample_data(400_000);
    let server = TestServer::start(data.clone(), Config::default()).await;
    let list = theirs.list(&server.url(), &data);
    let app = open(dir.path(), Some(&quiet_settings()), true);
    bring(&app, &read(&app, &list), everything()).await;
    let id = paused(&app);
    assert_eq!(app.get(id).unwrap().downloaded_bytes, 1_000);
    assert!(theirs.dir.join("a.bin.mdm.part").is_file());
    assert_eq!(server.requests().len(), 0);

    app.service.resume(&[id]);
    let d = app
        .wait_for(id, "the rest", |d| {
            matches!(d.status, Status::Completed | Status::Failed)
        })
        .await;
    assert_eq!(d.status, Status::Completed, "{:?}", d.failure);
    assert!(fs::read(theirs.dir.join("a.bin")).unwrap() == data);
    assert!(!theirs.dir.join("a.bin.mdm.part").exists());
    let first: Vec<Option<String>> = server
        .requests()
        .iter()
        .map(|r| r.headers.get("range").cloned())
        .collect();
    assert!(
        first
            .iter()
            .all(|r| r.as_ref().is_some_and(|r| !r.starts_with("bytes=0-"))),
        "{first:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_changed_file_on_the_server_isnt_mixed_with_the_old_one() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let theirs = Theirs::new(dir.path());
    let newer: Vec<u8> = sample_data(400_000).into_iter().rev().collect();
    let config = Config {
        etag: Some("\"v2\"".into()),
        ..Config::default()
    };
    let server = TestServer::start(newer.clone(), config).await;
    let list = theirs.list(&server.url(), &sample_data(400_000));
    let app = open(dir.path(), Some(&quiet_settings()), true);
    bring(&app, &read(&app, &list), everything()).await;
    let id = paused(&app);
    app.service.resume(&[id]);
    let d = app
        .wait_for(id, "the refusal", |d| {
            matches!(d.status, Status::Completed | Status::Failed)
        })
        .await;
    assert_eq!(d.failure.map(|f| f.kind), Some(ErrorKind::FileChanged));

    app.service.resume(&[id]);
    let d = app
        .wait_for(id, "the newer file", |d| d.status == Status::Completed)
        .await;
    assert!(fs::read(d.file_ref.unwrap()).unwrap() == newer);
}

/// As many torrents as asked for, none with a file.
fn many(profile: &QbProfile, theirs: &Theirs, count: u64) {
    for size in 1..=count {
        let content = make_content(&[("a.bin", size)], PIECE, &[]);
        profile.add(&content, &Resume::of(&content, &theirs.dir.join(size.to_string())));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stopped_import_can_be_finished_and_adds_nothing_twice() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let theirs = Theirs::new(dir.path());
    let profile = QbProfile::new(&theirs.dir);
    many(&profile, &theirs, 250);
    let app = open(dir.path(), Some(&quiet_settings()), true);
    let import = read(&app, &profile.base);
    let stop = Arc::new(AtomicBool::new(false));
    let once = Arc::clone(&stop);
    let progress = Box::new(move |_: usize, _: usize| once.store(true, Ordering::SeqCst));
    let report = app
        .service
        .import_apply(Arc::clone(&import), everything(), stop, progress)
        .await
        .unwrap();
    assert!(report.stopped);
    assert_eq!((report.torrents, app.service.downloads().len()), (200, 200));
    assert!(!app.service.last_import().unwrap().finished);

    let report = bring(&app, &import, everything()).await;
    assert_eq!((report.torrents, report.left_out.len()), (50, 200));
    assert!(report.left_out.iter().all(|l| l.why == Why::Listed));
    let report = bring(&app, &import, everything()).await;
    assert_eq!((report.torrents, app.service.downloads().len()), (0, 250));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn undo_leaves_what_has_started() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let theirs = Theirs::new(dir.path());
    let profile = QbProfile::new(&theirs.dir);
    let swarm = Swarm::new(&[("a.bin", 200_000)], 1).await;
    profile.add(&swarm.content, &theirs.partly(&swarm.content, 4));
    let other = make_content(&[("b.bin", 50_000)], PIECE, &[]);
    profile.add(&other, &Resume::of(&other, &theirs.dir.join("other")));
    let app = open(dir.path(), Some(&quiet_settings()), true);
    assert_eq!(app.service.undo_import().await, None);
    bring(&app, &read(&app, &profile.base), everything()).await;
    let started = app
        .service
        .downloads()
        .into_iter()
        .find(|d| d.total_bytes == Some(200_000))
        .unwrap();
    app.service.resume(&[started.id]);
    app.wait_for(started.id, "the end", |d| d.status == Status::Completed)
        .await;
    let undone = app.service.undo_import().await.unwrap();
    assert_eq!((undone.removed, undone.kept.len()), (1, 1));
    assert_eq!(only(&app).id, started.id);
    assert!(fs::read(theirs.dir.join("content/a.bin")).unwrap() == swarm.content.bytes_of(0));
    assert!(app.service.last_import().is_none());
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn undo_keeps_settings_changed_since() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let theirs = Theirs::new(dir.path());
    let profile = QbProfile::new(&theirs.dir);
    let ini = "[BitTorrent]\nSession\\GlobalDLSpeedLimit=100\nSession\\MaxConnectionsPerTorrent=77\n";
    fs::write(profile.ini(false), ini).unwrap();
    let app = open(dir.path(), Some(&quiet_settings()), true);
    let before = app.service.settings();
    let choices = Choices {
        settings: [SettingKey::DownLimit, SettingKey::MaxPeers].into(),
        ..everything()
    };
    let report = bring(&app, &read(&app, &profile.base), choices).await;
    assert_eq!(report.settings, 2);
    let now = app.service.settings();
    assert_eq!(
        (now.torrent_download_limit, now.torrent_max_peers_per_torrent),
        (102_400, 77)
    );
    app.service.update_settings(|s| s.torrent_max_peers_per_torrent = 50);
    let undone = app.service.undo_import().await.unwrap();
    assert_eq!(
        (undone.settings_back, undone.settings_kept),
        (1, vec![SettingKey::MaxPeers])
    );
    let now = app.service.settings();
    assert_eq!(now.torrent_download_limit, before.torrent_download_limit);
    assert_eq!(now.torrent_max_peers_per_torrent, 50);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn no_secret_reaches_the_log_the_report_or_what_is_kept_for_undoing() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let theirs = Theirs::new(dir.path());
    let profile = QbProfile::new(&theirs.dir);
    let ini = concat!(
        "[Network]\n",
        "Proxy\\Type=SOCKS5\nProxy\\IP=127.0.0.1\nProxy\\Port=9\n",
        "Proxy\\AuthEnabled=true\nProxy\\Username=biri\nProxy\\Password=GIZLIPAROLA\n",
    );
    fs::write(profile.ini(false), ini).unwrap();
    let content = make_content(&[("a.bin", 40_000)], PIECE, &[]);
    let tracker: &[&[&str]] = &[&["http://127.0.0.1:9/GIZLIANAHTAR/announce"]];
    profile.add(&content, &theirs.partly(&content, 1).tiers("trackers", tracker));
    let app = open(dir.path(), Some(&quiet_settings()), true);
    let import = read(&app, &profile.base);
    let wanted = |secrets: &[SecretKind]| Choices {
        settings: [SettingKey::Proxy].into(),
        secrets: secrets.iter().copied().collect(),
        ..everything()
    };
    for change in app.service.import_plan(&import, &wanted(&[])).settings {
        assert!(!(change.now_text() + &change.next_text()).contains("GIZLI"));
    }
    bring(&app, &import, wanted(&[])).await;
    assert!(
        !app.service.settings().proxy_url.contains("GIZLI"),
        "only when asked for"
    );
    app.service.undo_import().await.unwrap();
    bring(&app, &import, wanted(&[SecretKind::ProxyPassword])).await;
    assert!(app.service.settings().proxy_url.contains("GIZLIPAROLA"));

    let row = app.db.imports().last().unwrap().unwrap();
    let changes = app.db.imports().changes(row.id).unwrap();
    let told = format!(
        "{row:?} {changes:?} {} {} {:?}",
        app.service.import_report().unwrap(),
        app.log_text().await,
        app.service.downloads()
    );
    assert!(!told.contains("GIZLI"), "{told}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn picked_torrents_find_their_files_by_name() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let theirs = Theirs::new(dir.path());
    let swarm = Swarm::new(&[("a.bin", 200_000), ("b.bin", 50_000)], 1).await;
    theirs.put("content/A.BIN", &swarm.content.bytes_of(0));
    theirs.put("other.txt", b"something else");
    let app = open(dir.path(), Some(&quiet_settings()), true);
    let files = vec![("Ders.torrent".to_owned(), swarm.content.torrent.clone())];
    let import = app.service.import_torrents(Source::Flud, files);
    let nowhere = app.service.import_plan(&import, &everything());
    assert_eq!(nowhere.items[0].outcome, Outcome::StartsOver);

    let mut choices = Choices {
        place: Some(StorageTarget::folder(&theirs.dir.to_string_lossy())),
        ..everything()
    };
    let plan = app.service.import_plan(&import, &choices);
    assert_eq!(plan.items[0].outcome, Outcome::Checked { found: 1, wanted: 2 });
    assert_eq!(plan.items[0].absent, ["content/b.bin"]);
    choices.skip_absent.insert(plan.items[0].key.clone());
    let plan = app.service.import_plan(&import, &choices);
    assert_eq!(plan.items[0].outcome, Outcome::Checked { found: 1, wanted: 1 });
    bring(&app, &import, choices).await;

    let before = all_of(&theirs.dir);
    let id = only(&app).id;
    app.service.resume(&[id]);
    app.wait_for(id, "the user's word", |d| {
        d.torrent.as_ref().and_then(|t| t.wait) == Some(WaitReason::OtherAppOpen)
    })
    .await;
    assert_eq!(all_of(&theirs.dir), before);
    app.service.release_imported(&[id]);
    app.service.resume(&[id]);
    app.wait_for(id, "the end", |d| d.status == Status::Completed).await;
    let written = app.disk.quota.used.load(Ordering::SeqCst);
    assert!(
        written <= u64::from(PIECE),
        "only the piece both files share: {written}"
    );
    assert!(!theirs.dir.join("content/b.bin").exists());
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_larger_file_and_a_path_outside_are_left_out() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let theirs = Theirs::new(dir.path());
    let profile = QbProfile::new(&theirs.dir);
    let larger = make_content(&[("a.bin", 1_000)], PIECE, &[]);
    theirs.put("content/a.bin", &[1; 2_000]);
    profile.add(&larger, &Resume::of(&larger, &theirs.dir));
    let outside = make_content(&[("b.bin", 2_000)], PIECE, &[]);
    let resume = Resume::of(&outside, &theirs.dir).texts("mapped_files", &["../b.bin"]);
    profile.add(&outside, &resume);
    let app = open(dir.path(), Some(&quiet_settings()), true);
    let report = bring(&app, &read(&app, &profile.base), everything()).await;
    let mut why: Vec<String> = report.left_out.iter().map(|l| format!("{:?}", l.why)).collect();
    why.sort();
    assert_eq!(
        (report.torrents, why),
        (0, vec!["BadName".to_owned(), "Larger".to_owned()])
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_moved_folder_is_asked_about_and_found_again() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let theirs = Theirs::new(dir.path());
    let profile = QbProfile::new(&theirs.dir);
    let content = make_content(&[("a.bin", 40_000)], PIECE, &[]);
    let gone = dir.path().join("gone");
    let resume = theirs.partly(&content, 1).text("save_path", &written(&gone));
    profile.add(&content, &resume);
    let app = open(dir.path(), Some(&quiet_settings()), true);
    let import = read(&app, &profile.base);
    let plan = app.service.import_plan(&import, &everything());
    assert_eq!(plan.items[0].outcome, Outcome::Skipped(Why::NoFolder));
    assert_eq!(plan.missing.len(), 1);
    assert_eq!(
        (Path::new(&plan.missing[0].root), plan.missing[0].items),
        (gone.as_path(), 1)
    );
    let choices = Choices {
        folders: vec![(plan.missing[0].root.clone(), theirs.dir.to_string_lossy().into_owned())],
        ..everything()
    };
    let plan = app.service.import_plan(&import, &choices);
    assert_eq!(plan.items[0].outcome, Outcome::Resumes(40));
    assert_eq!(plan.missing.len(), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_half_done_rename_goes_on() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let theirs = Theirs::new(dir.path());
    let profile = QbProfile::new(&theirs.dir);
    let swarm = Swarm::new(&[("a.bin", 200_000), ("b.bin", 100_000)], 1).await;
    profile.add(&swarm.content, &theirs.partly(&swarm.content, 4));
    let app = open(dir.path(), Some(&quiet_settings()), true);
    bring(&app, &read(&app, &profile.base), everything()).await;
    let root = theirs.dir.join("content");
    fs::rename(root.join("a.bin.!qB"), root.join("a.bin.part")).unwrap();
    let id = only(&app).id;
    app.service.resume(&[id]);
    app.wait_for(id, "the end", |d| d.status == Status::Completed).await;
    assert!(fs::read(root.join("a.bin")).unwrap() == swarm.content.bytes_of(0));
    assert!(fs::read(root.join("b.bin")).unwrap() == swarm.content.bytes_of(1));
    assert_eq!(fs::read_dir(&root).unwrap().count(), 2);
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_part_that_has_its_new_name_already_is_found() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let theirs = Theirs::new(dir.path());
    let data = sample_data(400_000);
    let server = TestServer::start(data.clone(), Config::default()).await;
    let list = theirs.list(&server.url(), &data);
    let app = open(dir.path(), Some(&quiet_settings()), true);
    bring(&app, &read(&app, &list), everything()).await;
    let id = paused(&app);
    app.service.shutdown().await;
    drop(app);

    // As after a crash between giving the file its name and noting that this was done.
    let moved = theirs.dir.join("a.bin.part");
    {
        let db = Database::open(dir.path().join("saganak.db")).unwrap();
        let mut d = db.downloads().get(id).unwrap().unwrap();
        let part = d.adopt.as_mut().unwrap().part.as_mut().unwrap();
        part.to = Some(moved.to_string_lossy().into_owned());
        db.downloads().update(&d).unwrap();
    }
    fs::rename(theirs.dir.join("a.bin.mdm.part"), &moved).unwrap();

    let app = open(dir.path(), None, true);
    app.service.resume(&[id]);
    let d = app
        .wait_for(id, "the rest", |d| {
            matches!(d.status, Status::Completed | Status::Failed)
        })
        .await;
    assert_eq!(d.status, Status::Completed, "{:?}", d.failure);
    assert!(fs::read(d.file_ref.unwrap()).unwrap() == data);
    let ranges: Vec<_> = server
        .requests()
        .iter()
        .map(|r| r.headers.get("range").cloned())
        .collect();
    assert!(!ranges.contains(&None), "only the rest was asked for: {ranges:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_plan_made_again_reads_no_torrent_twice() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let theirs = Theirs::new(dir.path());
    let profile = QbProfile::new(&theirs.dir);
    many(&profile, &theirs, 20);
    let app = open(dir.path(), Some(&quiet_settings()), true);
    let import = read(&app, &profile.base);
    let outcomes = || -> Vec<Outcome> {
        let plan = app.service.import_plan(&import, &everything());
        plan.items.iter().map(|i| i.outcome).collect()
    };
    assert_eq!(outcomes(), [Outcome::StartsOver; 20]);
    fs::remove_dir_all(profile.backup("")).unwrap();
    assert_eq!(outcomes(), [Outcome::StartsOver; 20]);
}
