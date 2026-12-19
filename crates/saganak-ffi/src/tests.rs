use std::sync::Mutex;

use super::*;

#[derive(Default)]
struct Quiet {
    changed: Mutex<Vec<FfiDownload>>,
}

impl Host for Quiet {
    fn completed(&self, _download: FfiDownload) {}
    fn failed(&self, _download: FfiDownload) {}
    fn review_needed(&self, _download: FfiDownload, _missing: i32) {}
    fn cancel_notification(&self, _id: i64) {}
    fn resume_needed(&self, _timeout: bool) {}
    fn keep_alive(&self) -> bool {
        true
    }
    fn schedule(&self, _id: i64, _at: i64) {}
    fn cancel_schedule(&self, _id: i64) {}
    fn scan(&self, _path: String) {}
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
    fn deleted_changed(&self) {}
    fn live(&self, _stats: Vec<FfiLive>) {}
    fn log_changed(&self) {}
    fn stats_changed(&self) {}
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
    let dir = std::env::temp_dir().join(format!("saganak-ffi-{}", std::process::id()));
    let quiet = Arc::new(Quiet::default());
    let core = Core::start(config(&dir), quiet.clone(), quiet).unwrap_or_else(|e| panic!("{e}"));
    assert!(core.downloads().is_empty());
    let mut settings: serde_json::Value = serde_json::from_str(&core.settings_json()).unwrap_or_default();
    settings["max_concurrent"] = 5.into();
    let saved = core.update_settings_json(settings.to_string()).unwrap_or_default();
    assert!(saved.contains("\"max_concurrent\":5"), "{saved}");
    assert_eq!(core.stats("ALL".into(), None).all_time_files, 0);
    core.rt.block_on(core.service.shutdown());
    drop(core);
    let _ = std::fs::remove_dir_all(&dir);
}
