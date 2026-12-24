#![allow(clippy::unwrap_used)]

use std::path::Path;
use std::sync::Arc;

use saganak_domain::network::NetworkState;
use saganak_domain::settings::Settings;
use saganak_helpers::{Helper, Program, Runner, install};
use saganak_service::helpers::prove_ytdlp;
use saganak_service::{
    DownloadService, HelperError, HelperKind, NoNotifier, PathStorage, Platform, ScriptRunner, ServiceConfig,
};
use saganak_store::Database;

/// A device that runs helpers as scripts, like Android; `sh` stands in for Python.
struct ScriptPlatform {
    dir: std::path::PathBuf,
    readers: usize,
}

impl Platform for ScriptPlatform {
    fn ffmpeg(&self) -> Option<std::path::PathBuf> {
        None
    }

    fn cache_dir(&self) -> std::path::PathBuf {
        self.dir.join("cache")
    }

    fn helpers_dir(&self) -> Option<std::path::PathBuf> {
        Some(self.dir.join("helpers"))
    }

    fn helper_kind(&self) -> HelperKind {
        HelperKind::Script
    }

    fn script_runner(&self) -> Result<ScriptRunner, String> {
        Ok(ScriptRunner {
            python: Runner {
                exe: "/bin/sh".into(),
                args: Vec::new(),
                env: Vec::new(),
            },
            quickjs: "/app/qjs".into(),
        })
    }

    fn page_readers(&self) -> usize {
        self.readers
    }

    fn name(&self) -> &'static str {
        "Android"
    }
}

fn script_service(dir: &Path, readers: usize, settings: impl FnOnce(&mut Settings)) -> DownloadService {
    let db = Arc::new(Database::open(dir.join("saganak.db")).unwrap());
    let mut s = db.values().settings().unwrap();
    settings(&mut s);
    db.values().save_settings(&s).unwrap();
    let (_, network) = tokio::sync::watch::channel(NetworkState {
        connected: true,
        unmetered: true,
        kind: None,
    });
    DownloadService::start(ServiceConfig {
        db,
        storage: Arc::new(PathStorage::new(dir.join("default"))),
        notifier: Arc::new(NoNotifier),
        platform: Arc::new(ScriptPlatform {
            dir: dir.to_owned(),
            readers,
        }),
        network,
        language: "en".into(),
    })
    .unwrap()
}

fn install_script(dir: &Path, version: &str, text: &str) -> std::path::PathBuf {
    let staged = dir.join("staged");
    std::fs::write(&staged, text).unwrap();
    install::install(&dir.join("helpers"), Helper::YtDlp, version, &staged).unwrap()
}

async fn title(service: &DownloadService, url: &str) -> String {
    match service.probe_page(url, false).await.unwrap() {
        saganak_ytdlp::Page::Video(v) => v.title,
        saganak_ytdlp::Page::Playlist(_) => panic!("a video"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_script_platform_reads_a_page_through_its_runner() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let service = script_service(dir.path(), 2, |_| {});
    assert!(service.probe_page("https://y.test/1", false).await.is_err());
    let script = install_script(
        dir.path(),
        "2026.12.12",
        "echo '{\"id\":\"a\",\"title\":\"One\",\"formats\":[]}'\n",
    );
    assert_eq!(title(&service, "https://y.test/1").await, "One");
    let status = service.ytdlp_status().await;
    assert_eq!(status.kind, HelperKind::Script);
    assert_eq!(status.found.map(|f| f.path), Some(script));
    assert!(service.node().is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn only_so_many_pages_are_read_at_once() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let service = script_service(dir.path(), 1, |_| {});
    let trace = dir.path().join("trace");
    install_script(
        dir.path(),
        "2026.12.12",
        &format!(
            "echo start >> '{0}'\nsleep 0.3\necho end >> '{0}'\necho '{{\"id\":\"a\",\"title\":\"One\",\"formats\":[]}}'\n",
            trace.display()
        ),
    );
    tokio::join!(title(&service, "https://y.test/1"), title(&service, "https://y.test/2"));
    assert_eq!(std::fs::read_to_string(trace).unwrap(), "start\nend\nstart\nend\n");
}

#[tokio::test(flavor = "multi_thread")]
async fn settings_from_another_computer_are_ignored() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let other = dir.path().join("other");
    std::fs::write(&other, "echo wrong\n").unwrap();
    let service = script_service(dir.path(), 2, |s| {
        s.ytdlp_path = Some(other.display().to_string());
        s.node_path = Some(other.display().to_string());
        s.ytdlp_pinned = Some("2020.01.01".into());
        s.ytdlp_use_config = true;
        s.ytdlp_extra_args = "--geo-bypass".into();
    });
    install_script(
        dir.path(),
        "2026.12.12",
        "printf '{\"id\":\"a\",\"title\":\"%s\",\"formats\":[]}' \"$*\"\n",
    );
    let args = title(&service, "https://y.test/1").await;
    assert!(args.contains("--ignore-config"), "{args}");
    assert!(
        args.contains("--no-js-runtimes --js-runtimes quickjs:/app/qjs"),
        "{args}"
    );
    assert!(!args.contains("--geo-bypass"), "{args}");
    assert_eq!(service.ytdlp_status().await.pinned, None);
}

fn shell(script: std::path::PathBuf) -> Program {
    let runner = Runner {
        exe: "/bin/sh".into(),
        args: Vec::new(),
        env: Vec::new(),
    };
    Program::run_by(runner, script)
}

const BROKEN: &str = "echo 'no such module' >&2\necho 'saganak-usage: python 0.1 s 9 MB' >&2\nexit 1\n";

#[tokio::test]
async fn a_version_that_doesnt_start_gives_way_to_the_one_before() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let helpers = dir.path().join("helpers");
    let good = shell(install_script(dir.path(), "2026.12.06", "echo 2026.12.06\n"));
    prove_ytdlp(&good, &helpers).await.unwrap();
    let bad = shell(install_script(dir.path(), "2026.12.12", BROKEN));
    let res = prove_ytdlp(&bad, &helpers).await;
    assert!(
        matches!(&res, Err(HelperError::WontStart(why)) if why == "no such module"),
        "{res:?}"
    );
    assert_eq!(
        install::current_version(&helpers, Helper::YtDlp).as_deref(),
        Some("2026.12.06")
    );
}

#[tokio::test]
async fn a_first_version_that_doesnt_start_is_removed() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let helpers = dir.path().join("helpers");
    let bad = shell(install_script(dir.path(), "2026.12.12", BROKEN));
    assert!(matches!(
        prove_ytdlp(&bad, &helpers).await,
        Err(HelperError::WontStart(_))
    ));
    assert!(install::current(&helpers, Helper::YtDlp).is_none());
}
