//! The download service for the Android app, called from Kotlin through `UniFFI`.

// Values crossing to Kotlin are owned, and records mirror Kotlin's flag-heavy models.
#![allow(clippy::needless_pass_by_value, clippy::struct_excessive_bools)]

mod devices;
mod host;
mod import;
mod languages;
mod list;
mod receiver;
mod records;
mod reports;
mod requests;
#[cfg(feature = "torrent")]
mod saf_backend;
#[cfg(feature = "torrent")]
mod torrent;
#[cfg(feature = "torrent")]
mod torrent_detail;
#[cfg(feature = "torrent")]
mod torrent_network;
mod torrent_records;
mod video;

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use saganak_domain::download::{DownloadId, NetworkChoice};
use saganak_domain::network::{NetType, NetworkRule, NetworkState};
use saganak_domain::settings::{DeleteMode, Settings};
use saganak_service::{DownloadService, Hold, PathStorage, RefreshResult, ServiceConfig, ServiceEvent};
use saganak_store::Database;
use tokio::sync::watch;

pub use host::{Host, HostError};
pub use import::*;
pub use languages::*;
pub use records::*;
pub use reports::*;
pub use requests::*;

uniffi::setup_scaffolding!();

#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum CoreError {
    #[error("{text}")]
    Http { code: i32, text: String },
    /// A bot check that wants a person in a browser.
    #[error("{text}")]
    Challenge { code: i32, text: String },
    /// The file's download quota on the server is used up for now.
    #[error("{text}")]
    Quota { code: i32, text: String },
    #[error("{reason}")]
    Failed { reason: String },
}

impl From<saganak_net::DownloadError> for CoreError {
    fn from(e: saganak_net::DownloadError) -> Self {
        match e {
            saganak_net::DownloadError::Http { code, message } => Self::Http {
                code: i32::from(code),
                text: saganak_service::mask(&message),
            },
            saganak_net::DownloadError::Challenge { code, message } => Self::Challenge {
                code: i32::from(code),
                text: saganak_service::mask(&message),
            },
            saganak_net::DownloadError::Quota { code, message } => Self::Quota {
                code: i32::from(code),
                text: saganak_service::mask(&message),
            },
            other => failed(other),
        }
    }
}

fn failed(e: impl std::fmt::Display) -> CoreError {
    CoreError::Failed {
        reason: saganak_service::mask(&e.to_string()),
    }
}

/// Where the service keeps its data and finds its tools.
#[derive(uniffi::Record)]
pub struct CoreConfig {
    /// The app's private folder; `saganak.db` lives here.
    pub data_dir: String,
    pub cache_dir: String,
    /// The default download folder, and the hidden one when the person hides it from the gallery.
    pub download_dir: String,
    pub hidden_download_dir: String,
    pub vault_dir: String,
    pub ffmpeg: Option<String>,
    /// Where yt-dlp is kept once installed.
    pub helpers_dir: String,
    /// Whether this build comes with the Python and `QuickJS` yt-dlp needs.
    pub has_python: bool,
    /// The 0.4.0 statistics database, imported once.
    pub legacy_stats: Option<String>,
    /// The language to write in, as a tag such as "tr-TR".
    pub language: String,
    /// This device's key and the devices it is paired with; kept out of the system's backups.
    pub devices_file: String,
    pub device_name: String,
}

/// Told about changes as they happen; implemented in Kotlin.
#[uniffi::export(with_foreign)]
pub trait Listener: Send + Sync {
    fn changed(&self, download: FfiDownload);
    fn removed(&self, ids: Vec<i64>);
    fn delete_failed(&self, paths: Vec<String>);
    /// Every download finished and the chosen finish action (a `WhenDone` name) is due.
    fn all_done(&self, action: String);
    /// Finished torrents waiting for the user to say whether they are shared.
    fn share_ask(&self, ids: Vec<i64>);
    /// The Deleted list changed; read it with `deleted`.
    fn deleted_changed(&self);
    /// The incoming requests changed; read them with `requests`.
    fn requests_changed(&self);
    /// The paired devices, a pairing under way or what was sent to them changed.
    fn devices_changed(&self);
    /// Running downloads' progress, about twice a second.
    fn live(&self, stats: Vec<FfiLive>);
    /// The files going to paired devices now, about once a second; empty when none do any more.
    fn sending(&self, now: Vec<devices::FfiSending>);
    fn log_changed(&self);
    /// The connection changed; what keeps downloads waiting may be another network now.
    fn network_changed(&self);
    fn stats_changed(&self);
    /// Torrents whose live figures changed, and the ids that stopped being live; about twice a second while shown.
    fn torrent_live(&self, changed: Vec<torrent_records::FfiTorrentLive>, removed: Vec<i64>);
    /// Some changes were missed; read the whole list again.
    fn reload(&self);
}

/// Whether the app is on screen; live torrent figures wait while it isn't.
#[derive(Default)]
pub struct Visible(std::sync::atomic::AtomicBool);

impl Visible {
    pub fn shown(&self) -> bool {
        self.0.load(std::sync::atomic::Ordering::Relaxed)
    }
}

#[derive(uniffi::Object)]
pub struct Core {
    rt: tokio::runtime::Runtime,
    service: DownloadService,
    network: watch::Sender<NetworkState>,
    tasks: Mutex<Vec<tokio::task::JoinHandle<()>>>,
    visible: Arc<Visible>,
}

/// The fields of a manual proxy address, for the settings form.
#[uniffi::export]
pub fn proxy_parts(address: String) -> records::FfiProxyParts {
    saganak_domain::proxy::ProxyParts::parse(&address).into()
}

/// The address the settings keep for [parts]; empty while there is no server.
#[uniffi::export]
pub fn proxy_address(parts: records::FfiProxyParts) -> String {
    saganak_domain::proxy::ProxyParts::from(parts).address()
}

fn ids(list: &[i64]) -> Vec<DownloadId> {
    list.iter().copied().map(DownloadId).collect()
}

#[uniffi::export]
impl Core {
    #[uniffi::constructor]
    pub fn start(config: CoreConfig, host: Arc<dyn Host>, listener: Arc<dyn Listener>) -> Result<Arc<Self>, CoreError> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(4)
            .enable_all()
            .build()
            .map_err(failed)?;
        let entered = rt.enter();
        let data = PathBuf::from(&config.data_dir);
        std::fs::create_dir_all(&data).map_err(failed)?;
        let db = Arc::new(Database::open(data.join("saganak.db")).map_err(failed)?);
        if let Some(legacy) = &config.legacy_stats {
            let _ = db.import_legacy_stats(std::path::Path::new(legacy));
        }
        let (network, network_rx) = watch::channel(NetworkState {
            connected: true,
            unmetered: true,
            kind: Some(NetType::Wifi),
            public: false,
        });
        let storage = host::AndroidStorage {
            host: Arc::clone(&host),
            files: PathStorage::new(&config.download_dir),
            hidden: vec![
                PathBuf::from(&config.hidden_download_dir),
                PathBuf::from(&config.vault_dir),
            ],
            naming: Mutex::new(()),
        };
        let visible = Arc::new(Visible(std::sync::atomic::AtomicBool::new(true)));
        saganak_i18n::set_language(&config.language);
        let service = DownloadService::start(ServiceConfig {
            db: Arc::clone(&db),
            storage: Arc::new(storage),
            notifier: Arc::new(host::AndroidNotifier(Arc::clone(&host))),
            platform: Arc::new(host::AndroidPlatform {
                host,
                ffmpeg: config.ffmpeg.map(PathBuf::from),
                cache: PathBuf::from(&config.cache_dir),
                helpers: PathBuf::from(&config.helpers_dir),
                download_dir: config.download_dir.clone(),
                hidden_download_dir: config.hidden_download_dir.clone(),
                vault_dir: config.vault_dir.clone(),
                has_python: config.has_python,
                devices: PathBuf::from(&config.devices_file),
                device_name: config.device_name.clone(),
                visible: Arc::clone(&visible),
            }),
            network: network_rx,
        })
        .map_err(failed)?;
        #[allow(unused_mut)]
        let mut tasks = forward(&rt, &service, &listener);
        #[cfg(feature = "torrent")]
        tasks.push(torrent::forward_live(&rt, &service, &listener, &visible));
        drop(entered);
        Ok(Arc::new(Self {
            rt,
            service,
            network,
            tasks: Mutex::new(tasks),
            visible,
        }))
    }

    /// The app came on screen or went to the background.
    pub fn set_visible(&self, visible: bool) {
        self.visible.0.store(visible, std::sync::atomic::Ordering::Relaxed);
        if visible {
            let _guard = self.rt.enter();
            self.service.on_shown();
        }
    }

    pub fn downloads(&self) -> Vec<FfiDownload> {
        self.service.downloads().iter().map(Into::into).collect()
    }

    /// The downloads in Deleted, the most recently deleted first.
    pub fn deleted(&self) -> Vec<FfiDownload> {
        self.service.deleted().iter().map(Into::into).collect()
    }

    pub fn download(&self, id: i64) -> Option<FfiDownload> {
        self.service.download(DownloadId(id)).as_ref().map(Into::into)
    }

    /// A stopped download that `url` is likely a fresh link for.
    pub fn expired_match(&self, url: String) -> Option<FfiDownload> {
        self.service.expired_match(&url).as_ref().map(Into::into)
    }

    pub fn enqueue(&self, downloads: Vec<FfiDownload>) -> Vec<FfiDownload> {
        let _guard = self.rt.enter();
        self.service
            .enqueue(downloads.into_iter().map(Into::into).collect())
            .iter()
            .map(Into::into)
            .collect()
    }

    pub fn pause(&self, ids_: Vec<i64>) {
        let _guard = self.rt.enter();
        self.service.pause(&ids(&ids_));
    }

    pub fn pause_all(&self, skip_not_resumable: bool) {
        let _guard = self.rt.enter();
        self.service.pause_all(skip_not_resumable);
    }

    pub fn resume(&self, ids_: Vec<i64>) {
        let _guard = self.rt.enter();
        self.service.resume(&ids(&ids_));
    }

    pub fn resume_all(&self) {
        let _guard = self.rt.enter();
        self.service.resume_all();
    }

    pub fn set_speed_limit(&self, id: i64, bytes_per_second: i64) {
        let _guard = self.rt.enter();
        self.service.set_speed_limit(DownloadId(id), uint(bytes_per_second));
    }

    pub fn set_connections(&self, id: i64, connections: i32) {
        let _guard = self.rt.enter();
        self.service
            .set_connections(DownloadId(id), u16::try_from(connections.max(1)).unwrap_or(u16::MAX));
    }

    pub fn retry_stream_segments(&self, id: i64, track: i32, indices: Vec<i32>) {
        let _guard = self.rt.enter();
        let indices = indices
            .into_iter()
            .filter_map(|i| usize::try_from(i).ok())
            .collect::<BTreeSet<_>>();
        self.service
            .retry_stream_segments(DownloadId(id), usize::try_from(track).unwrap_or(0), indices);
    }

    pub fn merge_stream(&self, id: i64) {
        let _guard = self.rt.enter();
        self.service.merge_stream(DownloadId(id));
    }

    pub fn on_schedule_fired(&self, id: i64) {
        let _guard = self.rt.enter();
        self.service.on_schedule_fired(DownloadId(id));
    }

    pub fn reschedule(&self) {
        let _guard = self.rt.enter();
        self.service.reschedule();
    }

    pub fn on_system_timeout(&self) {
        let _guard = self.rt.enter();
        self.service.on_system_timeout();
    }

    pub fn on_foreground_denied(&self) {
        let _guard = self.rt.enter();
        self.service.on_foreground_denied();
    }

    /// The connection changed; `kind` is `WIRED`, `WIFI` or `CELLULAR`.
    pub fn set_network(&self, connected: bool, unmetered: bool, kind: Option<String>) {
        let state = NetworkState {
            connected,
            unmetered,
            kind: kind.and_then(|k| k.parse().ok()),
            public: false,
        };
        self.network.send_if_modified(|old| {
            let changed = *old != state;
            *old = state;
            changed
        });
    }

    /// What keeps a download, or the sharing of a finished torrent, waiting for the network: `OFFLINE`, or the
    /// `NetColumn` names its rule stops; empty when nothing does.
    pub fn network_hold(&self, id: i64) -> Vec<String> {
        match self.service.network_hold(DownloadId(id)) {
            Hold::None => Vec::new(),
            Hold::Offline => vec!["OFFLINE".to_owned()],
            Hold::Rule(columns) => columns.iter().map(|c| c.as_str().to_owned()).collect(),
        }
    }

    /// Lets one download run on every network until it is finished.
    pub fn run_on_any_network(&self, id: i64) {
        self.service
            .set_network(DownloadId(id), NetworkChoice::Own(NetworkRule::default()));
    }

    pub fn follow_network_rules(&self, id: i64) {
        self.service.set_network(DownloadId(id), NetworkChoice::default());
    }

    /// The settings as JSON, field names as stored; every network rule is written out.
    pub fn settings_json(&self) -> String {
        let mut settings = self.service.settings();
        settings.fill_rules();
        serde_json::to_string(&settings).unwrap_or_default()
    }

    pub fn update_settings_json(&self, json: String) -> Result<String, CoreError> {
        let _guard = self.rt.enter();
        let next: Settings = serde_json::from_str(&json).map_err(failed)?;
        let mut saved = self.service.update_settings(|s| *s = next);
        saved.fill_rules();
        Ok(serde_json::to_string(&saved).unwrap_or_default())
    }

    pub fn logs(&self, filter: FfiLogFilter) -> Vec<FfiLogEntry> {
        self.service
            .logger()
            .query(&filter.into())
            .into_iter()
            .map(Into::into)
            .collect()
    }

    /// Writes an entry from the Kotlin side; `download_id` 0 when about no download.
    pub fn log(&self, level: String, category: String, download_id: i64, message: String, detail: Option<String>) {
        let download = (download_id > 0)
            .then(|| self.service.download(DownloadId(download_id)))
            .flatten();
        self.service.logger().log(
            level.parse().unwrap_or(saganak_domain::log::LogLevel::Info),
            category.parse().unwrap_or(saganak_domain::log::LogCategory::System),
            download.as_ref(),
            &message,
            detail.as_deref(),
        );
    }

    /// Writes the matching entries to a text file in `dir` and returns its path.
    pub fn export_logs(&self, filter: FfiLogFilter, header: Vec<String>, dir: String) -> Result<String, CoreError> {
        self.service
            .logger()
            .export(&filter.into(), &header, std::path::Path::new(&dir))
            .map(|p| p.to_string_lossy().into_owned())
            .map_err(failed)
    }

    pub fn stats(&self, period: String, from: Option<String>, to: Option<String>) -> FfiStatsReport {
        reports::stats(self.service.stats(), &period, from.as_deref(), to.as_deref())
    }

    /// Takes one finished file out of the statistics; its traffic stays.
    pub fn delete_stats_file(&self, id: i64) {
        self.service.stats().delete_file(id);
    }

    pub fn clear_stats(&self) {
        let _guard = self.rt.enter();
        self.service.stats().clear();
    }
}

#[uniffi::export(async_runtime = "tokio")]
impl Core {
    /// The containers a download can be turned into on this device (`"MP4"`, …).
    pub async fn output_containers(&self) -> Vec<String> {
        let containers = self.service.output_containers().await;
        containers.iter().map(|c| c.as_str().to_owned()).collect()
    }

    pub async fn probe(&self, url: String, options: FfiRequestOptions) -> Result<FfiProbe, CoreError> {
        self.service
            .probe(&url, &options.into())
            .await
            .map(Into::into)
            .map_err(Into::into)
    }

    pub async fn probe_stream(
        &self,
        url: String,
        options: FfiRequestOptions,
        choice: Option<FfiStreamChoice>,
    ) -> Result<Option<FfiStream>, CoreError> {
        let choice: Option<saganak_domain::request::StreamChoice> = choice.map(Into::into);
        self.service
            .probe_stream(&url, &options.into(), choice.as_ref())
            .await
            .map(|s| s.as_ref().map(Into::into))
            .map_err(Into::into)
    }

    /// What earlier downloads learned about servers.
    pub fn server_records(&self) -> Vec<FfiServerRecord> {
        self.service.server_records().into_iter().map(Into::into).collect()
    }

    /// Forgets what was learned about `host`, or about every server when it is `None`.
    pub fn forget_server(&self, host: Option<String>) {
        let _guard = self.rt.enter();
        self.service.forget_server(host.as_deref());
    }

    /// The settings and the download list as a backup file's text.
    pub fn export_backup(&self) -> String {
        self.service.export_backup(true, true, true)
    }

    /// Restores a backup; the number of downloads added, or the reason it was refused.
    pub fn import_backup(&self, text: String) -> Result<u32, HostError> {
        let _guard = self.rt.enter();
        self.service
            .import_backup(&text, true, true, true)
            .map(|n| u32::try_from(n).unwrap_or(u32::MAX))
            .map_err(|e| HostError::Failed { reason: e.to_string() })
    }

    pub fn set_when_done(&self, action: String) {
        let _guard = self.rt.enter();
        self.service
            .set_when_done(action.parse().unwrap_or(saganak_domain::queues::WhenDone::Nothing));
    }

    pub fn when_done(&self) -> String {
        self.service.when_done().as_str().to_owned()
    }

    pub fn set_queue(&self, ids: Vec<i64>, queue: Option<String>) {
        let _guard = self.rt.enter();
        let ids: Vec<DownloadId> = ids.into_iter().map(DownloadId).collect();
        self.service.set_queue(&ids, queue.as_deref());
    }

    pub fn rename_queue(&self, from: String, to: String) {
        let _guard = self.rt.enter();
        self.service.rename_queue(&from, &to);
    }

    pub fn delete_queue(&self, name: String) {
        let _guard = self.rt.enter();
        self.service.delete_queue(&name);
    }

    /// Web addresses in `text` usable as other sources for the download of `url`.
    pub fn parse_mirrors(&self, url: String, text: String) -> Vec<String> {
        saganak_domain::download::Download::new(url, "", 0).parse_mirrors(&text)
    }

    /// Why `url` can't be reached; the download's own request options are used when `id` is given.
    pub async fn diagnose(&self, url: String, id: Option<i64>) -> FfiDiagnosis {
        let options = id
            .and_then(|id| self.service.downloads().into_iter().find(|d| d.id.0 == id))
            .map_or_default(|d| d.options);
        self.service.diagnose(&url, &options).await.into()
    }

    /// Milliseconds a small request took with the current connection settings; the error says why it failed.
    pub async fn test_connection(&self) -> Result<u64, CoreError> {
        self.service
            .test_connection()
            .await
            .map(|took| u64::try_from(took.as_millis()).unwrap_or(u64::MAX))
            .map_err(|reason| CoreError::Failed { reason })
    }

    /// Every downloadable link in the page at `url`.
    pub async fn collect_links(&self, url: String) -> Result<Vec<FfiPageLink>, CoreError> {
        self.service
            .collect_links(&url, &saganak_domain::request::RequestOptions::default())
            .await
            .map(|links| links.into_iter().map(Into::into).collect())
            .map_err(Into::into)
    }

    /// The files in the ZIP at `url`; the server must serve ranges.
    pub async fn list_zip(&self, url: String, options: FfiRequestOptions) -> Result<Vec<FfiZipEntry>, CoreError> {
        self.service
            .list_zip(&url, &options.into())
            .await
            .map(|entries| entries.into_iter().map(Into::into).collect())
            .map_err(Into::into)
    }

    /// What is newer than `installed` on the chosen channel and has an APK for this device.
    pub async fn check_update(&self, installed: FfiInstalled) -> Result<FfiUpdateAnswer, CoreError> {
        self.service
            .check_update(&installed.into(), ".apk")
            .await
            .map(Into::into)
            .map_err(Into::into)
    }

    /// Marks the offer called `id` as ignored in later answers.
    pub fn ignore_update(&self, id: String) {
        self.service.ignore_update(&id);
    }

    /// Saves the release's APK into `dir`; returns its path.
    pub async fn download_update(
        &self,
        release: FfiRelease,
        dir: String,
        progress: Arc<dyn video::InstallProgress>,
    ) -> Result<String, CoreError> {
        let release: saganak_service::Release = release.into();
        self.service
            .download_update(&release, std::path::Path::new(&dir), video::throttled(progress))
            .await
            .map(|p| p.to_string_lossy().into_owned())
            .map_err(Into::into)
    }

    pub fn set_mirrors(&self, id: i64, mirrors: Vec<String>) {
        let _guard = self.rt.enter();
        self.service.set_mirrors(DownloadId(id), mirrors);
    }

    /// Finished downloads whose file was moved or deleted outside the app.
    pub async fn missing_files(&self) -> Vec<i64> {
        self.service.missing_files().await.into_iter().map(|id| id.0).collect()
    }

    /// Points a finished download at the file the user picked; `saf` for a document picked through the system.
    pub fn relocate(&self, id: i64, file_ref: String, saf: bool) -> bool {
        let _guard = self.rt.enter();
        let target = saf.then(|| saganak_domain::download::StorageTarget {
            kind: saganak_domain::download::StorageKind::Saf,
            ..saganak_domain::download::StorageTarget::default()
        });
        self.service.relocate(DownloadId(id), &file_ref, target)
    }

    pub async fn restart(&self, ids_: Vec<i64>) {
        self.service.restart(&ids(&ids_)).await;
    }

    /// `mode`: `RECORD`, `RECORD_AND_FILES` or `FILES`.
    pub async fn delete(&self, ids_: Vec<i64>, mode: String) {
        self.service
            .delete(&ids(&ids_), mode.parse().unwrap_or(DeleteMode::Record))
            .await;
    }

    pub async fn restore(&self, ids_: Vec<i64>) {
        self.service.restore(&ids(&ids_)).await;
    }

    pub async fn download_again(&self, ids_: Vec<i64>) {
        self.service.download_again(&ids(&ids_)).await;
    }

    pub fn purge(&self, ids_: Vec<i64>) {
        let _guard = self.rt.enter();
        self.service.purge(&ids(&ids_));
    }

    pub fn empty_deleted(&self) -> u32 {
        let _guard = self.rt.enter();
        u32::try_from(self.service.empty_deleted()).unwrap_or(u32::MAX)
    }

    pub async fn apply_verification(&self, id: i64, cookies: String, user_agent: String) {
        self.service
            .apply_verification(DownloadId(id), &cookies, &user_agent)
            .await;
    }

    /// `OK`, `FILE_CHANGED`, `SIZE_MISMATCH:<expected>:<actual>` or `ERROR:<message>`.
    pub async fn refresh_link(&self, id: i64, url: String, force: bool) -> String {
        match self.service.refresh_link(DownloadId(id), &url, force).await {
            RefreshResult::Ok => "OK".to_owned(),
            RefreshResult::FileChanged => "FILE_CHANGED".to_owned(),
            RefreshResult::SizeMismatch { expected, actual } => format!("SIZE_MISMATCH:{expected}:{actual}"),
            RefreshResult::Error(e) => format!("ERROR:{e}"),
        }
    }

    pub async fn verify_checksum(&self, id: i64, kind: String, expected: Option<String>) -> Option<String> {
        let kind = kind.parse().ok()?;
        self.service
            .verify_checksum(DownloadId(id), kind, expected.as_deref())
            .await
    }

    pub async fn stream_segments(&self, id: i64) -> Option<Vec<FfiStreamTrack>> {
        self.service
            .stream_segments(DownloadId(id))
            .await
            .map(|tracks| tracks.into_iter().map(Into::into).collect())
    }

    /// Every line, or only one download's when `download_id` is above 0.
    pub async fn clear_logs(&self, download_id: i64) {
        self.service
            .logger()
            .clear_for((download_id > 0).then_some(DownloadId(download_id)))
            .await;
    }

    pub async fn shutdown(&self) {
        for task in self.tasks.lock().unwrap_or_else(PoisonError::into_inner).drain(..) {
            task.abort();
        }
        self.service.shutdown().await;
    }
}

/// Passes the service's events and live figures to Kotlin.
fn forward(
    rt: &tokio::runtime::Runtime,
    service: &DownloadService,
    listener: &Arc<dyn Listener>,
) -> Vec<tokio::task::JoinHandle<()>> {
    let mut events = service.subscribe();
    let to = Arc::clone(listener);
    let changes = rt.spawn(async move {
        loop {
            match events.recv().await {
                Ok(ServiceEvent::Changed(d)) => to.changed((&*d).into()),
                Ok(ServiceEvent::Removed(list)) => to.removed(list.iter().map(|i| i.0).collect()),
                Ok(ServiceEvent::DeleteFailed(paths)) => to.delete_failed(paths),
                Ok(ServiceEvent::AllDone(action)) => to.all_done(action.as_str().to_owned()),
                Ok(ServiceEvent::DeletedChanged) => to.deleted_changed(),
                Ok(ServiceEvent::RequestsChanged) => to.requests_changed(),
                Ok(ServiceEvent::DevicesChanged) => to.devices_changed(),
                Ok(ServiceEvent::OpenFile(_)) => {}
                Ok(ServiceEvent::Imported) => to.reload(),
                Ok(ServiceEvent::ShareAsk(ids)) => to.share_ask(ids.iter().map(|i| i.0).collect()),
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => to.reload(),
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });
    let mut live = service.live();
    let to = Arc::clone(listener);
    let figures = rt.spawn(async move {
        while live.changed().await.is_ok() {
            let stats = live
                .borrow_and_update()
                .iter()
                .map(|(id, l)| FfiLive::new(*id, l))
                .collect();
            to.live(stats);
        }
    });
    let mut flowing = service.sending();
    let to = Arc::clone(listener);
    let sending = rt.spawn(async move {
        while flowing.changed().await.is_ok() {
            let now = flowing.borrow_and_update().iter().map(Into::into).collect();
            to.sending(now);
        }
    });
    let mut log = service.logger().version();
    let to = Arc::clone(listener);
    let logs = rt.spawn(async move {
        while log.changed().await.is_ok() {
            to.log_changed();
        }
    });
    let mut stats = service.stats().version();
    let to = Arc::clone(listener);
    let totals = rt.spawn(async move {
        while stats.changed().await.is_ok() {
            to.stats_changed();
        }
    });
    let mut network = service.watch_network();
    let to = Arc::clone(listener);
    let connection = rt.spawn(async move {
        while network.changed().await.is_ok() {
            to.network_changed();
        }
    });
    vec![changes, figures, sending, logs, totals, connection]
}

/// Running the core's own tests needs no Android.
#[cfg(test)]
mod tests;
