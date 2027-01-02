use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock};
use std::time::Duration;

use saganak_domain::checksum::{self, Checksum, ChecksumType};
use saganak_domain::download::{
    Download, DownloadId, ErrorKind, Failure, NetworkChoice, ResumeSupport, Status, StorageTarget,
};
use saganak_domain::log::{LogCategory, LogLevel};
use saganak_domain::network::NetworkState;
use saganak_domain::queues::WhenDone;
use saganak_domain::request::RequestOptions;
use saganak_domain::requests::IncomingRequest;
use saganak_domain::settings::{DeleteMode, ProxyMode, Settings, UpdateChannel};
use saganak_domain::site_rules;
use saganak_engine::{Throttle, now_ms};
use saganak_net::{ClientConfig, DownloadError, HttpClient, ProbeResult, Prober, ProxyChoice};
use saganak_store::Database;
use saganak_stream::{Stream, StreamChoice};
use tokio::sync::{broadcast, watch};
use tokio::task::AbortHandle;

use crate::checksum::compute;
use crate::events::{LiveStats, ServiceEvent};
use crate::hosts::Hosts;
use crate::logger::Logger;
use crate::ports::{Notifier, Platform, Storage};
use crate::queue_order::start_order;
use crate::repo::Repo;
use crate::run::{Active, Run, StopReason, StreamTrackView, StreamTracks};
use crate::stats::StatsRecorder;

/// A tiny page that answers 204, used to check the connection settings.
const CONNECTION_TEST_URL: &str = "https://www.gstatic.com/generate_204";
/// Pages that say the address they are asked from: one over IPv4, one also over IPv6.
const ADDRESS_PAGES: [&str; 2] = ["https://checkip.amazonaws.com/", "https://checkip.global.api.aws/"];
/// Where the id of the ignored update is kept.
const IGNORED_UPDATE: &str = "update.ignored";

/// What the service needs to start.
pub struct ServiceConfig {
    pub db: Arc<Database>,
    pub storage: Arc<dyn Storage>,
    pub notifier: Arc<dyn Notifier>,
    pub platform: Arc<dyn Platform>,
    pub network: watch::Receiver<NetworkState>,
}

#[derive(Debug, thiserror::Error)]
pub enum StartError {
    #[error(transparent)]
    Store(#[from] saganak_store::Error),
    #[error(transparent)]
    Net(#[from] DownloadError),
}

/// The result of replacing an expired link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RefreshResult {
    Ok,
    SizeMismatch { expected: u64, actual: u64 },
    FileChanged,
    Error(String),
}

/// How many files are fetched from one paired device at once.
const FILES_PER_DEVICE: usize = 2;

/// What the person asked for a stream under review: retry only some failed segments, or merge without them.
#[derive(Clone, Debug)]
pub(crate) struct StreamOrder {
    pub retry: HashMap<usize, BTreeSet<usize>>,
    pub merge: bool,
}

pub(crate) struct Inner {
    pub repo: Repo,
    pub log: Logger,
    pub stats: StatsRecorder,
    pub hosts: Hosts,
    pub storage: Arc<dyn Storage>,
    pub notifier: Arc<dyn Notifier>,
    pub platform: Arc<dyn Platform>,
    pub network: watch::Receiver<NetworkState>,
    pub settings: watch::Sender<Settings>,
    /// Goes up when a download gets another network rule.
    pub(crate) rule_edits: watch::Sender<u64>,
    pub db: Arc<Database>,
    client: RwLock<HttpClient>,
    pub global_throttle: Arc<Throttle>,
    /// Limits the files sent to paired devices.
    pub(crate) local_send: Arc<Throttle>,
    /// Limits the files received from them.
    pub(crate) local_receive: Arc<Throttle>,
    pub(crate) running: Mutex<HashMap<DownloadId, Arc<Run>>>,
    pub(crate) pump_lock: Mutex<()>,
    /// Held while downloads are imported from another app, or an import is undone.
    pub(crate) importing: Mutex<()>,
    pub live: watch::Sender<BTreeMap<DownloadId, LiveStats>>,
    active_ids: watch::Sender<BTreeSet<DownloadId>>,
    pub events: broadcast::Sender<ServiceEvent>,
    pub stream_orders: Mutex<HashMap<DownloadId, StreamOrder>>,
    pub stream_views: Mutex<HashMap<DownloadId, Arc<StreamTracks>>>,
    timers: Mutex<HashMap<DownloadId, AbortHandle>>,
    pub(crate) closing: AtomicBool,
    when_done: Mutex<WhenDone>,
    pub(crate) extractor: Mutex<Option<Arc<saganak_ytdlp::Extractor>>>,
    pub(crate) page_slots: tokio::sync::Semaphore,
    /// Held while yt-dlp is installed, updated or removed.
    pub(crate) installing: tokio::sync::Mutex<()>,
    pub(crate) requests: Mutex<Vec<IncomingRequest>>,
    /// Woken when the requests have something new to do on time.
    pub(crate) requests_due: Arc<tokio::sync::Notify>,
    /// When the last notification about a request was shown.
    pub(crate) request_told: Mutex<Option<std::time::Instant>>,
    pub(crate) receiver: crate::receiver::ReceiverSlot,
    pub(crate) devices: crate::devices::Hub,
    #[cfg(feature = "torrent")]
    pub(crate) torrent: crate::torrent::TorrentHub,
}

/// Queue, concurrency, retries, waiting for the network and scheduling. Each running download is its own task; the
/// interface talks to it only through these methods and the announced events.
#[derive(Clone)]
pub struct DownloadService {
    pub(crate) inner: Arc<Inner>,
}

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

async fn seen_from(client: &HttpClient, page: &str) -> Option<IpAddr> {
    let answer = async {
        let response = client
            .send(client.get(page, &RequestOptions::default(), None))
            .await
            .ok()?;
        let bytes = response.bytes().await.ok()?;
        let ip: IpAddr = std::str::from_utf8(&bytes).ok()?.trim().parse().ok()?;
        Some(ip.to_canonical())
    };
    tokio::time::timeout(Duration::from_secs(10), answer).await.ok()?
}

fn client_for(settings: &Settings, platform: &dyn Platform) -> Result<HttpClient, DownloadError> {
    HttpClient::new(&client_config(settings, platform))
}

pub(crate) fn client_config(settings: &Settings, platform: &dyn Platform) -> ClientConfig {
    ClientConfig {
        http2: settings.use_http2,
        default_user_agent: settings
            .effective_user_agent(saganak_domain::agents::for_platform(platform.name()))
            .to_owned(),
        proxy: proxy_for(settings, platform),
        dns: saganak_net::DnsConfig::from_settings(settings),
        local_address: settings.bind_address.trim().parse().ok(),
        ..ClientConfig::default()
    }
}

pub(crate) fn proxy_for(settings: &Settings, platform: &dyn Platform) -> ProxyChoice {
    match settings.proxy_mode {
        ProxyMode::System => platform
            .proxy_lookup(None)
            .map_or(ProxyChoice::System, ProxyChoice::Lookup),
        ProxyMode::Direct => ProxyChoice::Direct,
        ProxyMode::Manual => {
            let url = saganak_domain::proxy::ProxyParts::parse(&settings.proxy_url)
                .connect_address(settings.proxy_remote_dns);
            match (url.is_empty(), settings.proxy_http, settings.proxy_https) {
                (true, ..) | (false, false, false) => ProxyChoice::Direct,
                (false, true, true) => ProxyChoice::Fixed(url),
                (false, http, _) => ProxyChoice::Lookup(Arc::new(move |address: &str| {
                    let secure = address.starts_with("https:");
                    (secure != http).then(|| url.clone())
                })),
            }
        }
        ProxyMode::Pac => {
            let pac = settings.pac_url.trim();
            if pac.is_empty() {
                ProxyChoice::Direct
            } else {
                platform
                    .proxy_lookup(Some(pac))
                    .map_or(ProxyChoice::Direct, ProxyChoice::Lookup)
            }
        }
    }
}

/// The settings that shape the HTTP client.
#[derive(PartialEq)]
struct ConnectionKey<'a> {
    http2: bool,
    proxy_mode: ProxyMode,
    proxy: (&'a str, bool, bool, bool),
    pac: &'a str,
    dns: saganak_net::DnsConfig,
    bind: &'a str,
}

fn connection_settings(s: &Settings) -> ConnectionKey<'_> {
    ConnectionKey {
        http2: s.use_http2,
        proxy_mode: s.proxy_mode,
        proxy: (&s.proxy_url, s.proxy_remote_dns, s.proxy_http, s.proxy_https),
        pac: &s.pac_url,
        dns: saganak_net::DnsConfig::from_settings(s),
        bind: &s.bind_address,
    }
}

fn merge_cookies(old: Option<&str>, new: &str) -> String {
    let mut map: Vec<(String, String)> = Vec::new();
    for part in old.unwrap_or_default().split(';').chain(new.split(';')) {
        if let Some((k, v)) = part.trim().split_once('=') {
            let (k, v) = (k.trim().to_owned(), v.trim().to_owned());
            match map.iter_mut().find(|(key, _)| *key == k) {
                Some(entry) => entry.1 = v,
                None => map.push((k, v)),
            }
        }
    }
    map.iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("; ")
}

pub(crate) fn stream_choice(choice: Option<&saganak_domain::request::StreamChoice>) -> StreamChoice {
    let Some(c) = choice else {
        return StreamChoice::default();
    };
    StreamChoice {
        video: c.video.clone(),
        video_bandwidth: c.video_bandwidth,
        audio: c.audio.clone(),
        subtitles: c
            .subtitles
            .iter()
            .map(|s| saganak_stream::Subtitle {
                url: s.url.clone(),
                label: s.label.clone(),
                language: s.language.clone(),
                is_default: s.is_default,
            })
            .collect(),
    }
}

impl DownloadService {
    /// Loads the downloads and starts what was queued. Must be called inside a Tokio runtime.
    pub fn start(config: ServiceConfig) -> Result<Self, StartError> {
        crate::pages::clear_old_cookies(&config.platform.cache_dir());
        #[allow(unused_mut, reason = "only torrents have defaults to renew")]
        let mut settings = config.db.values().settings()?;
        #[cfg(feature = "torrent")]
        crate::torrent::defaults::renew_once(&config.db, &mut settings)?;
        let log = Logger::start(Arc::clone(&config.db), settings.verbose_log);
        let (events, _) = broadcast::channel(1024);
        let repo = Repo::load(Arc::clone(&config.db), events.clone(), log.clone())?;
        let client = client_for(&settings, config.platform.as_ref())?;
        let page_slots = tokio::sync::Semaphore::new(config.platform.page_readers());
        let devices = crate::devices::Hub::open(config.platform.devices_file(), &log);
        let global_throttle = Arc::new(Throttle::new(settings.global_speed_limit));
        let local_send = Arc::new(Throttle::new(settings.local_send_limit));
        let local_receive = Arc::new(Throttle::new(settings.local_receive_limit));
        let settings = watch::Sender::new(settings);
        let inner = Arc::new(Inner {
            repo,
            stats: StatsRecorder::start(Arc::clone(&config.db), log.clone(), settings.subscribe()),
            hosts: Hosts::new(Arc::clone(&config.db)),
            storage: config.storage,
            notifier: config.notifier,
            platform: config.platform,
            network: config.network,
            global_throttle,
            local_send,
            local_receive,
            settings,
            rule_edits: watch::Sender::new(0),
            db: config.db,
            client: RwLock::new(client),
            running: Mutex::default(),
            pump_lock: Mutex::new(()),
            importing: Mutex::new(()),
            live: watch::Sender::new(BTreeMap::new()),
            active_ids: watch::Sender::new(BTreeSet::new()),
            when_done: Mutex::new(WhenDone::Nothing),
            events,
            stream_orders: Mutex::default(),
            stream_views: Mutex::default(),
            timers: Mutex::default(),
            closing: AtomicBool::new(false),
            extractor: Mutex::default(),
            page_slots,
            installing: tokio::sync::Mutex::new(()),
            requests: Mutex::default(),
            requests_due: Arc::default(),
            request_told: Mutex::default(),
            receiver: crate::receiver::ReceiverSlot::default(),
            devices,
            #[cfg(feature = "torrent")]
            torrent: crate::torrent::TorrentHub::new(),
            log,
        });
        #[cfg(feature = "torrent")]
        {
            inner.reconcile_torrents_at_start();
            inner.go_on_renaming();
            inner.resume_seeds_at_start();
            inner.watch_torrent_adapter();
        }
        let resume = inner.settings().auto_resume;
        for id in inner.repo.ids_where(|d| d.status.is_running()) {
            inner
                .repo
                .update(id, |d| d.status = if resume { Status::Queued } else { Status::Paused });
        }
        #[cfg(feature = "torrent")]
        inner.go_on_moving();
        inner.prune_deleted(now_ms());
        inner.load_requests();
        inner.watch_requests();
        inner.watch_network();
        inner.watch_ytdlp_updates();
        let service = Self { inner };
        service.watch_outbox();
        service.watch_files();
        service.watch_received();
        service.reschedule();
        service.inner.pump();
        Ok(service)
    }

    // --- Reading -----------------------------------------------------------------------------------------------

    pub fn downloads(&self) -> Vec<Download> {
        self.inner.repo.all()
    }

    /// The downloads in Deleted, the most recently deleted first.
    pub fn deleted(&self) -> Vec<Download> {
        self.inner.repo.deleted()
    }

    pub fn download(&self, id: DownloadId) -> Option<Download> {
        self.inner.repo.get(id)
    }

    pub fn subscribe(&self) -> broadcast::Receiver<ServiceEvent> {
        self.inner.events.subscribe()
    }

    /// Live figures of running downloads.
    pub fn live(&self) -> watch::Receiver<BTreeMap<DownloadId, LiveStats>> {
        self.inner.live.subscribe()
    }

    pub fn active_ids(&self) -> watch::Receiver<BTreeSet<DownloadId>> {
        self.inner.active_ids.subscribe()
    }

    pub fn logger(&self) -> &Logger {
        &self.inner.log
    }

    pub fn stats(&self) -> &StatsRecorder {
        &self.inner.stats
    }

    pub fn settings(&self) -> Settings {
        self.inner.settings()
    }

    pub fn watch_settings(&self) -> watch::Receiver<Settings> {
        self.inner.settings.subscribe()
    }

    pub fn http_client(&self) -> HttpClient {
        self.inner.client()
    }

    // --- Servers -----------------------------------------------------------------------------------------------

    /// What earlier downloads learned about servers: request limits and bans, connection limits.
    pub fn server_records(&self) -> Vec<crate::ServerRecord> {
        self.inner.hosts.records()
    }

    /// Forgets what was learned about `host`, or about every server with `None`.
    pub fn forget_server(&self, host: Option<&str>) {
        self.inner.hosts.forget(host);
    }

    /// Free bytes where `dir` is, or on its nearest existing parent.
    pub fn free_space(&self, dir: &std::path::Path) -> Option<u64> {
        dir.ancestors()
            .find(|d| d.exists())
            .and_then(|d| saganak_engine::available_space(d).ok())
    }

    // --- Settings ----------------------------------------------------------------------------------------------

    pub fn update_settings(&self, change: impl FnOnce(&mut Settings)) -> Settings {
        let inner = &self.inner;
        let before = inner.settings();
        let mut after = before.clone();
        change(&mut after);
        after.keep_old_names();
        if after == before {
            return after;
        }
        if let Err(e) = inner.db.values().save_settings(&after) {
            inner.log.log(
                LogLevel::Error,
                LogCategory::Storage,
                None,
                "Could not save settings",
                Some(&e.to_string()),
            );
        }
        inner.log.set_verbose(after.verbose_log);
        inner.global_throttle.set_rate(after.global_speed_limit);
        if after.local_send_limit != before.local_send_limit {
            inner.local_send.set_rate(after.local_send_limit);
        }
        if after.local_receive_limit != before.local_receive_limit {
            inner.local_receive.set_rate(after.local_receive_limit);
        }
        let identity = |s: &Settings| {
            s.effective_user_agent(saganak_domain::agents::for_platform(inner.platform.name()))
                .to_owned()
        };
        if connection_settings(&before) != connection_settings(&after) || identity(&before) != identity(&after) {
            match client_for(&after, inner.platform.as_ref()) {
                Ok(client) => *inner.client.write().unwrap_or_else(PoisonError::into_inner) = client,
                Err(e) => inner
                    .log
                    .log(LogLevel::Error, LogCategory::Network, None, &e.to_string(), None),
            }
        }
        inner.settings.send_replace(after.clone());
        #[cfg(feature = "torrent")]
        inner.torrent_settings_changed(
            &before,
            &after,
            connection_settings(&before) != connection_settings(&after) || identity(&before) != identity(&after),
        );
        inner.pump();
        if after.receive_links && !before.receive_links && self.receiver_port().is_some() {
            self.announce();
        }
        after
    }

    // --- Adding and probing ------------------------------------------------------------------------------------

    pub async fn probe(&self, url: &str, options: &RequestOptions) -> Result<ProbeResult, DownloadError> {
        self.inner.probe(url, options).await
    }

    /// Why `url` can't be reached: the name, the connection and the request tried one by one.
    pub async fn diagnose(&self, url: &str, options: &RequestOptions) -> saganak_net::diagnose::Diagnosis {
        let settings = self.inner.settings();
        let proxy = matches!(settings.proxy_mode, ProxyMode::Manual | ProxyMode::Pac);
        let resolver = saganak_net::FallbackResolver::with_config(saganak_net::DnsConfig::from_settings(&settings));
        let direct = saganak_net::sites::direct_link(url).map(|(u, _)| u);
        let url = direct.as_deref().unwrap_or(url);
        saganak_net::diagnose::diagnose(&self.inner.client(), &resolver, url, options, proxy).await
    }

    /// Whether the connection settings reach the internet: the time a small request took, or why it failed.
    pub async fn test_connection(&self) -> Result<std::time::Duration, String> {
        let client = self.inner.client();
        let start = std::time::Instant::now();
        let request = client.get(CONNECTION_TEST_URL, &RequestOptions::default(), None);
        match tokio::time::timeout(std::time::Duration::from_secs(15), client.send(request)).await {
            Ok(Ok(_)) => Ok(start.elapsed()),
            Ok(Err(e)) => Err(e.to_string()),
            Err(_) => Err("timed out".to_owned()),
        }
    }

    /// Our addresses as the internet sees them, IPv4 first; none while it can't be reached.
    pub async fn external_ips(&self) -> Vec<IpAddr> {
        self.external_ips_at(ADDRESS_PAGES).await
    }

    /// Like [`Self::external_ips`], asking `pages`.
    pub async fn external_ips_at(&self, pages: [&str; 2]) -> Vec<IpAddr> {
        let client = self.inner.client();
        let [one, two] = pages.map(|page| seen_from(&client, page));
        let (one, two) = tokio::join!(one, two);
        let found = [one, two].into_iter().flatten();
        let v4 = found.clone().find(IpAddr::is_ipv4);
        let v6 = found.clone().find(IpAddr::is_ipv6);
        v4.into_iter().chain(v6).collect()
    }

    /// The video and audio links in the page at `url`, streams first.
    pub async fn find_media(&self, url: &str, options: &RequestOptions) -> Result<Vec<String>, DownloadError> {
        let html = saganak_stream::fetch_text(&self.inner.client(), url, options, |_| true)
            .await?
            .unwrap_or_default();
        Ok(crate::page::media_links(&html, url))
    }

    /// Every downloadable link in the page at `url`, for the link collector.
    pub async fn collect_links(
        &self,
        url: &str,
        options: &RequestOptions,
    ) -> Result<Vec<crate::page::PageLink>, DownloadError> {
        let html = saganak_stream::fetch_text(&self.inner.client(), url, options, |_| true)
            .await?
            .unwrap_or_default();
        Ok(crate::page::page_links(&html, url))
    }

    /// The tracks to download when the link is an HLS or DASH stream.
    pub async fn probe_stream(
        &self,
        url: &str,
        options: &RequestOptions,
        choice: Option<&saganak_domain::request::StreamChoice>,
    ) -> Result<Option<Stream>, DownloadError> {
        let can_mux = self.inner.platform.ffmpeg().is_some();
        saganak_stream::load_stream(&self.inner.client(), url, options, can_mux, &stream_choice(choice)).await
    }

    pub fn enqueue(&self, mut downloads: Vec<Download>) -> Vec<Download> {
        let inner = &self.inner;
        let settings = inner.settings();
        let mut handled = Vec::new();
        for (i, d) in downloads.iter_mut().enumerate().filter(|(_, d)| !d.from_device()) {
            if let Some((direct, site)) = saganak_net::sites::direct_link(&d.url) {
                d.url = direct;
                handled.push((i, site));
            }
        }
        let mut ruled = Vec::new();
        if !settings.site_rules.is_empty() {
            let platform_agent = saganak_domain::agents::for_platform(inner.platform.name());
            let defaults = site_rules::Defaults {
                connections: settings.default_connections,
                storage_kind: settings.storage_kind,
                storage_dir: settings.storage_dir.as_deref(),
                user_agent: settings.effective_user_agent(platform_agent),
            };
            for (i, d) in downloads.iter_mut().enumerate().filter(|(_, d)| !d.from_device()) {
                if let Some(rule) = site_rules::rule_for(&settings.site_rules, &d.url) {
                    rule.apply(d, &defaults);
                    ruled.push((i, rule.site.clone()));
                }
            }
        }
        for d in downloads.iter_mut().filter(|d| d.storage.dir_ref.is_none()) {
            d.storage.dir_ref = inner
                .platform
                .default_folder(d.storage.kind, settings.hide_default_folder);
        }
        let saved = inner.repo.insert(downloads);
        for (i, site) in handled {
            if let Some(d) = saved.get(i) {
                inner.log.say(
                    LogLevel::Info,
                    LogCategory::Queue,
                    Some(d),
                    "log_site_handler",
                    &[&site.name()],
                    None,
                );
            }
        }
        for (i, site) in ruled {
            if let Some(d) = saved.get(i) {
                inner.log.say(
                    LogLevel::Info,
                    LogCategory::Queue,
                    Some(d),
                    "log_site_rule",
                    &[&site],
                    None,
                );
            }
        }
        for d in &saved {
            inner.log.say(
                LogLevel::Info,
                LogCategory::Queue,
                Some(d),
                "log_added",
                &[&d.connections],
                Some(&inner.shown_source(d)),
            );
            if d.status == Status::Scheduled
                && let Some(at) = d.scheduled_at
            {
                inner.schedule(d.id, at);
                let when = jiff::Timestamp::from_millisecond(at).map_or_default(|t| {
                    t.to_zoned(jiff::tz::TimeZone::system())
                        .strftime("%Y-%m-%d %H:%M")
                        .to_string()
                });
                inner.log.say(
                    LogLevel::Info,
                    LogCategory::Queue,
                    Some(d),
                    "log_scheduled",
                    &[&when],
                    None,
                );
            }
        }
        inner.pump();
        saved
    }

    // --- Control -----------------------------------------------------------------------------------------------

    pub fn pause(&self, ids: &[DownloadId]) {
        let inner = &self.inner;
        for &id in ids {
            // Asked first: a run that just finished may not be gone yet.
            #[cfg(feature = "torrent")]
            if inner.pause_seeding(id, saganak_domain::torrent::SeedStop::User) || inner.cancel_move(id) {
                continue;
            }
            if let Some(run) = inner.running(id) {
                match run.active() {
                    Some(Active::Live(live)) => live.stop(),
                    _ => run.stop(StopReason::UserPause),
                }
                continue;
            }
            let Some(d) = inner.repo.get(id) else { continue };
            if d.status.is_pending() || d.waits_for_device() {
                inner.cancel_schedule(id);
                let paused = inner.repo.update(id, |d| {
                    d.status = Status::Paused;
                    if d.from_device() {
                        d.failure = None;
                    }
                });
                if let Some(d) = paused {
                    inner.log.say(
                        LogLevel::Info,
                        LogCategory::Queue,
                        Some(&d),
                        "log_paused_user",
                        &[],
                        None,
                    );
                }
            }
        }
    }

    /// `skip_not_resumable`: downloads that couldn't continue aren't stopped from places that can't ask first.
    pub fn pause_all(&self, skip_not_resumable: bool) {
        #[cfg(feature = "torrent")]
        self.inner.pause_all_seeding();
        self.pause_all_sent();
        let ids: Vec<DownloadId> = self
            .inner
            .repo
            .all()
            .into_iter()
            .filter(|d| {
                d.status.can_pause()
                    && d.status != Status::Moving
                    && !(skip_not_resumable && d.resume_support == ResumeSupport::NotSupported)
            })
            .map(|d| d.id)
            .collect();
        self.pause(&ids);
    }

    pub fn resume(&self, ids: &[DownloadId]) {
        let inner = &self.inner;
        let mut restart = Vec::new();
        for &id in ids {
            let Some(d) = inner.repo.get(id) else { continue };
            #[cfg(feature = "torrent")]
            if inner.resume_seeding(&d) {
                continue;
            }
            if inner.running(id).is_some() {
                continue;
            }
            if !d.status.can_resume() && d.status != Status::Scheduled && !d.waits_for_device() {
                continue;
            }
            if d.failure
                .as_ref()
                .is_some_and(|f| matches!(f.kind, ErrorKind::FileChanged | ErrorKind::ResumeUnsupported))
            {
                restart.push(id);
                continue;
            }
            inner.cancel_schedule(id);
            #[cfg(feature = "torrent")]
            inner.torrent.rest(id);
            inner.repo.update(id, |d| {
                d.status = Status::Queued;
                d.failure = None;
            });
            inner
                .log
                .say(LogLevel::Info, LogCategory::Queue, Some(&d), "log_resumed", &[], None);
        }
        if restart.is_empty() {
            inner.pump();
        } else {
            let service = self.clone();
            tokio::spawn(async move { service.restart(&restart).await });
        }
    }

    pub fn resume_all(&self) {
        #[cfg(feature = "torrent")]
        self.inner.resume_all_seeding();
        self.resume_all_sent();
        let ids: Vec<DownloadId> = self
            .inner
            .repo
            .all()
            .into_iter()
            .filter(|d| d.status.can_resume())
            .map(|d| d.id)
            .collect();
        self.resume(&ids);
    }

    /// Starts over from nothing, deleting what was downloaded.
    pub async fn restart(&self, ids: &[DownloadId]) {
        let inner = &self.inner;
        for &id in ids {
            inner.stop_and_wait(id).await;
            let Some(d) = inner.repo.get(id) else { continue };
            // Its device gave it once and would refuse it now.
            if d.from_device() && d.status == Status::Completed {
                continue;
            }
            #[cfg(feature = "torrent")]
            if d.torrent.is_some() {
                inner.delete_torrent(&d, DeleteMode::Files).await;
                inner.torrent.rest(id);
            }
            if d.torrent.is_none() {
                let left = inner.delete_files(&d);
                inner.delete_working_files(&d);
                inner.tell_files_left(&d, left);
            }
            inner.cancel_schedule(id);
            inner
                .log
                .say(LogLevel::Info, LogCategory::Queue, Some(&d), "log_restarted", &[], None);
            inner.repo.update(id, |d| {
                reset(d);
                d.status = Status::Queued;
                if d.torrent.is_none() {
                    d.adopt = None;
                }
            });
            inner.notifier.cancel(id);
        }
        inner.pump();
    }

    /// What is newer than `installed` on the chosen channel, with an installer ending in `extension` (".exe", ".apk").
    pub async fn check_update(
        &self,
        installed: &crate::Installed,
        extension: &str,
    ) -> Result<crate::UpdateAnswer, DownloadError> {
        self.check_update_at(&crate::UpdateSources::default(), installed, extension)
            .await
    }

    /// Like [`Self::check_update`], looking in `sources`.
    pub async fn check_update_at(
        &self,
        sources: &crate::UpdateSources,
        installed: &crate::Installed,
        extension: &str,
    ) -> Result<crate::UpdateAnswer, DownloadError> {
        let mut answer = self.look_for_update(sources, installed, extension).await?;
        let ignored = self.inner.db.values().get(IGNORED_UPDATE).ok().flatten();
        answer.ignored = answer.offer.as_ref().is_some_and(|o| ignored == Some(o.id()));
        Ok(answer)
    }

    /// Marks the offer called `id` as ignored in later answers, in place of the one ignored before.
    pub fn ignore_update(&self, id: &str) {
        let _ = self.inner.db.values().set(IGNORED_UPDATE, id);
    }

    async fn look_for_update(
        &self,
        sources: &crate::UpdateSources,
        installed: &crate::Installed,
        extension: &str,
    ) -> Result<crate::UpdateAnswer, DownloadError> {
        let latest = self.inner.settings().update_channel == UpdateChannel::Latest;
        let releases = self.newest_release(sources, &installed.version, extension);
        let Some(number) = installed.build.filter(|_| latest) else {
            let (offer, notes) = releases.await?;
            let answer = crate::UpdateAnswer {
                offer,
                note: latest.then_some(crate::UpdateNote::Unnumbered),
                ..crate::UpdateAnswer::default()
            };
            return Ok(crate::update::with_notes(answer, notes));
        };
        let build = self.latest_build(&sources.latest_build, number, &installed.reference, extension);
        let (releases, build) = tokio::join!(releases, build);
        let (release, notes) = crate::update::parted(releases);
        let (build, changes) = crate::update::parted(build);
        let answer = crate::update::with_notes(crate::update::merge(release, build)?, notes);
        Ok(crate::update::with_changes(answer, changes.as_ref(), number))
    }

    /// The newest release later than `current`, and the notes of all later ones; when GitHub's API takes no more
    /// questions, by the address of its page and without notes.
    async fn newest_release(
        &self,
        sources: &crate::UpdateSources,
        current: &str,
        extension: &str,
    ) -> Result<(Option<crate::Release>, Vec<crate::VersionNotes>), DownloadError> {
        let limited = match self.update_text(&sources.releases, "application/vnd.github+json").await {
            Ok(text) => {
                let newest = crate::update::newest(&text, current, extension);
                return Ok((newest, crate::update::newer_notes(&text, current)));
            }
            Err(e @ DownloadError::Http { code: 403 | 429, .. }) => e,
            Err(e) => return Err(e),
        };
        let client = self.inner.client();
        let request = client.get(&sources.newest_page, &RequestOptions::default(), None);
        let page = client.send(request).await.ok().filter(|r| r.status().is_success());
        match page.and_then(|r| crate::update::from_page(r.url(), current, extension)) {
            Some(crate::update::Latest::Offer(release)) => Ok((Some(release), Vec::new())),
            Some(_) => Ok((None, Vec::new())),
            None => Err(limited),
        }
    }

    /// What the Latest Build in `folder` is to the running build `number`, and its changes; none there is no failure.
    async fn latest_build(
        &self,
        folder: &str,
        number: u32,
        reference: &str,
        extension: &str,
    ) -> Result<(crate::update::Latest, Option<crate::update::Changes>), DownloadError> {
        let Some(name) = crate::update::manifest_name(extension) else {
            return Ok((crate::update::Latest::Missing, None));
        };
        let text = match self.update_text(&format!("{folder}/{name}"), "application/json").await {
            Err(DownloadError::Http { code: 404, .. }) => return Ok((crate::update::Latest::Missing, None)),
            text => text?,
        };
        let latest = crate::update::read_latest(&text, number, reference, extension, folder)
            .ok_or_else(|| DownloadError::Unknown(saganak_i18n::texts().get("update_unreadable", &[])))?;
        Ok((latest, crate::update::read_changes(&text)))
    }

    async fn update_text(&self, url: &str, accept: &str) -> Result<String, DownloadError> {
        let mut options = RequestOptions::default();
        options.headers.insert("Accept".into(), accept.into());
        let client = self.inner.client();
        let response = client.send(client.get(url, &options, None)).await?;
        if !response.status().is_success() {
            let code = response.status().as_u16();
            let message = if matches!(code, 403 | 429) {
                saganak_i18n::texts().get("update_rate_limited", &[])
            } else {
                format!("HTTP {code}")
            };
            return Err(DownloadError::Http { code, message });
        }
        Ok(String::from_utf8_lossy(&response.bytes().await?).into_owned())
    }

    /// The newest browser extension release, read from GitHub at most once a day; the last one read when offline.
    pub async fn latest_extension(&self) -> Option<crate::ExtensionRelease> {
        const KEY: &str = "extension.latest";
        #[derive(serde::Serialize, serde::Deserialize)]
        struct Cached {
            at: i64,
            release: Option<crate::ExtensionRelease>,
        }
        let now = jiff::Timestamp::now().as_second();
        let cached: Option<Cached> = self
            .inner
            .db
            .values()
            .get(KEY)
            .ok()
            .flatten()
            .and_then(|t| serde_json::from_str(&t).ok());
        if let Some(c) = &cached
            && now - c.at < 24 * 60 * 60
        {
            return c.release.clone();
        }
        let mut options = RequestOptions::default();
        options
            .headers
            .insert("Accept".into(), "application/vnd.github+json".into());
        let client = self.inner.client();
        let fetched = async {
            let response = client
                .send(client.get(crate::update::RELEASES_URL, &options, None))
                .await
                .ok()?;
            if !response.status().is_success() {
                return None;
            }
            let text = String::from_utf8_lossy(&response.bytes().await.ok()?).into_owned();
            Some(crate::update::newest_extension(&text))
        }
        .await;
        match fetched {
            Some(release) => {
                if let Ok(text) = serde_json::to_string(&Cached {
                    at: now,
                    release: release.clone(),
                }) {
                    let _ = self.inner.db.values().set(KEY, &text);
                }
                release
            }
            None => cached.and_then(|c| c.release),
        }
    }

    /// The newest yt-dlp release for this computer.
    pub async fn latest_ytdlp(&self) -> Result<crate::HelperRelease, crate::HelperError> {
        crate::helpers::latest_ytdlp(&self.inner.client(), crate::helpers::YTDLP_RELEASE_URL).await
    }

    /// Downloads and checks yt-dlp's `release` into `helpers` and makes it the one in use; returns the program.
    pub async fn install_ytdlp(
        &self,
        release: &crate::HelperRelease,
        helpers: &std::path::Path,
        progress: impl Fn(u64, u64),
    ) -> Result<std::path::PathBuf, crate::HelperError> {
        crate::helpers::install_ytdlp(
            &self.inner.client(),
            release,
            saganak_helpers::YTDLP_KEY,
            helpers,
            progress,
        )
        .await
    }

    /// The newest long-term-support Node.js for this computer.
    pub async fn latest_node(&self) -> Result<crate::HelperRelease, crate::HelperError> {
        crate::helpers::latest_node(&self.inner.client(), crate::helpers::NODE_DIST_URL).await
    }

    /// Downloads and checks Node.js's `release` into `helpers` and makes it the one in use; returns the program.
    pub async fn install_node(
        &self,
        release: &crate::HelperRelease,
        helpers: &std::path::Path,
        progress: impl Fn(u64, u64),
    ) -> Result<std::path::PathBuf, crate::HelperError> {
        crate::helpers::install_node(
            &self.inner.client(),
            release,
            saganak_helpers::NODE_KEYS,
            helpers,
            progress,
        )
        .await
    }

    /// Saves the file at `url` to `path`, through a `.part` file beside it.
    pub async fn fetch_file(&self, url: &str, path: &std::path::Path) -> Result<(), DownloadError> {
        let client = self.inner.client();
        let mut response = client.send(client.get(url, &RequestOptions::default(), None)).await?;
        if !response.status().is_success() {
            let code = response.status().as_u16();
            return Err(DownloadError::Http {
                code,
                message: format!("HTTP {code}"),
            });
        }
        let store = |e: std::io::Error| DownloadError::Storage(e.to_string());
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(store)?;
        }
        let part = path.with_extension("part");
        let mut file = std::fs::File::create(&part).map_err(store)?;
        while let Some(chunk) = response.chunk().await? {
            std::io::Write::write_all(&mut file, &chunk).map_err(store)?;
        }
        drop(file);
        std::fs::rename(&part, path).map_err(store)
    }

    /// Saves the release's installer into `dir`, reporting bytes received, and checks it; returns the file. One that is
    /// already there whole isn't downloaded again; otherwise installers of earlier updates in `dir` are removed.
    pub async fn download_update(
        &self,
        release: &crate::Release,
        dir: &std::path::Path,
        progress: impl Fn(u64, u64),
    ) -> Result<std::path::PathBuf, DownloadError> {
        let store = |e: std::io::Error| DownloadError::Storage(e.to_string());
        std::fs::create_dir_all(dir).map_err(store)?;
        let path = crate::update::installer_path(dir, release);
        if let Some(want) = &release.sha256
            && saganak_helpers::verify::sha256_file(&path).is_ok_and(|sum| sum == *want)
        {
            return Ok(path);
        }
        crate::update::clear_old_installers(dir);
        let part = path.with_extension("part");
        let saved = self.save_installer(release, &part, progress).await;
        if let Err(e) = saved.and_then(|()| std::fs::rename(&part, &path).map_err(store)) {
            let _ = std::fs::remove_file(&part);
            return Err(e);
        }
        Ok(path)
    }

    async fn save_installer(
        &self,
        release: &crate::Release,
        part: &std::path::Path,
        progress: impl Fn(u64, u64),
    ) -> Result<(), DownloadError> {
        let store = |e: std::io::Error| DownloadError::Storage(e.to_string());
        let damaged = || DownloadError::Unknown(saganak_i18n::texts().get("update_damaged", &[]));
        let client = self.inner.client();
        let mut response = client
            .send(client.get(&release.asset_url, &RequestOptions::default(), None))
            .await?;
        if !response.status().is_success() {
            let code = response.status().as_u16();
            let message = if code == 404 && release.build.is_some() {
                saganak_i18n::texts().get("update_replaced", &[])
            } else {
                format!("HTTP {code}")
            };
            return Err(DownloadError::Http { code, message });
        }
        let total = response.content_length().unwrap_or(release.size);
        let mut file = std::fs::File::create(part).map_err(store)?;
        let mut done = 0;
        while let Some(chunk) = response.chunk().await? {
            std::io::Write::write_all(&mut file, &chunk).map_err(store)?;
            done += chunk.len() as u64;
            if release.size > 0 && done > release.size {
                return Err(damaged());
            }
            progress(done, total);
        }
        drop(file);
        if release.size > 0 && done != release.size {
            return Err(damaged());
        }
        if let Some(want) = &release.sha256
            && saganak_helpers::verify::sha256_file(part).map_err(store)? != *want
        {
            return Err(damaged());
        }
        Ok(())
    }

    /// The settings, the download list and the statistics, those asked for, as a backup file's text.
    pub fn export_backup(&self, settings: bool, downloads: bool, stats: bool) -> String {
        let s = settings.then(|| {
            let mut s = self.inner.settings();
            s.remote_code.clear();
            s
        });
        let list = if downloads { self.inner.repo.all() } else { Vec::new() };
        let mut torrents: Vec<(String, Vec<u8>)> = Vec::new();
        for key in list.iter().filter_map(|d| {
            d.torrent
                .as_ref()?
                .hash
                .as_ref()
                .map(saganak_domain::torrent::InfoHash::key)
        }) {
            if !torrents.iter().any(|(k, _)| *k == key)
                && let Ok(Some(bytes)) = self.inner.db.torrents().blob(&key)
            {
                torrents.push((key, bytes));
            }
        }
        let stats = stats.then(|| self.inner.stats.export());
        crate::backup::write(s.as_ref(), &list, &torrents, stats)
    }

    /// Restores what the backup holds of what was asked for: the settings replace the current ones, and downloads
    /// not already in the list are added (unfinished ones paused), and so are statistics. Whether this device takes links, with which
    /// code, whether it asks first and which updates it is offered stay as they are. Returns how many downloads were
    /// added.
    pub fn import_backup(
        &self,
        text: &str,
        settings: bool,
        downloads: bool,
        stats: bool,
    ) -> Result<usize, crate::BackupError> {
        let contents = crate::backup::read(text, jiff::Timestamp::now().as_millisecond())?;
        if settings && let Some(s) = contents.settings {
            self.update_settings(|current| {
                *current = saganak_domain::settings::Settings {
                    receive_links: current.receive_links,
                    accept_requests: current.accept_requests,
                    accept_files: current.accept_files,
                    remote_control: current.remote_control,
                    remote_code: std::mem::take(&mut current.remote_code),
                    update_channel: current.update_channel,
                    torrent_bind_adapter: current.torrent_bind_adapter.take(),
                    torrent_ip_filter_path: current.torrent_ip_filter_path.take(),
                    ..s
                };
            });
        }
        let mut added = 0;
        if downloads {
            let existing = self.inner.repo.all();
            let fresh: Vec<Download> = contents
                .downloads
                .into_iter()
                .filter(|d| !existing.iter().any(|e| e.url == d.url && e.file_name == d.file_name))
                .collect();
            added = fresh.len();
            let now = jiff::Timestamp::now().as_millisecond();
            for (hash, bytes) in &contents.torrents {
                let _ = self.inner.db.torrents().put_blob(hash, None, bytes, now);
            }
            self.inner.repo.insert(fresh);
        }
        if stats && let Some(rows) = contents.stats {
            self.inner.stats.import(rows);
        }
        self.inner.log.say(
            LogLevel::Info,
            LogCategory::System,
            None,
            "log_backup_restored",
            &[&added],
            None,
        );
        Ok(added)
    }

    /// What happens once every download has finished; it is done once, then reset.
    pub fn set_when_done(&self, action: WhenDone) {
        *lock(&self.inner.when_done) = action;
    }

    pub fn when_done(&self) -> WhenDone {
        *lock(&self.inner.when_done)
    }

    /// Moves downloads to a named queue, or the main one with `None`.
    pub fn set_queue(&self, ids: &[DownloadId], queue: Option<&str>) {
        for id in ids {
            self.inner.repo.update(*id, |d| d.queue = queue.map(str::to_owned));
        }
        self.inner.pump();
    }

    /// Renames a queue and moves its downloads along, holding the pump back so none starts in the main queue
    /// meanwhile.
    pub fn rename_queue(&self, from: &str, to: &str) {
        let to = to.trim();
        let _guard = lock(&self.inner.pump_lock);
        self.move_queue(from, Some(to));
        self.update_settings(|s| {
            if let Some(q) = s.queues.iter_mut().find(|q| q.name == from) {
                to.clone_into(&mut q.name);
            }
            if s.default_queue.as_deref() == Some(from) {
                s.default_queue = Some(to.to_owned());
            }
        });
    }

    /// Removes a queue; its downloads go to the main queue.
    pub fn delete_queue(&self, name: &str) {
        let _guard = lock(&self.inner.pump_lock);
        self.move_queue(name, None);
        self.update_settings(|s| {
            s.queues.retain(|q| q.name != name);
            if s.default_queue.as_deref() == Some(name) {
                s.default_queue = None;
            }
        });
    }

    fn move_queue(&self, from: &str, to: Option<&str>) {
        for d in self.inner.repo.all() {
            if d.queue.as_deref() == Some(from) {
                self.inner.repo.update(d.id, |d| d.queue = to.map(str::to_owned));
            }
        }
    }

    /// An unfinished download that `url` is likely a fresh link for: one stopped by an expired link first, then any
    /// paused or failed one for the same file.
    pub fn expired_match(&self, url: &str) -> Option<Download> {
        let candidates: Vec<Download> = self
            .inner
            .repo
            .all()
            .into_iter()
            .filter(|d| matches!(d.status, Status::Failed | Status::Paused) && d.stream.is_none())
            .filter(|d| d.same_file_link(url))
            .collect();
        let expired = |d: &Download| d.failure.as_ref().is_some_and(|f| f.kind == ErrorKind::LinkExpired);
        candidates
            .iter()
            .rev()
            .find(|d| expired(d))
            .or_else(|| candidates.last())
            .cloned()
    }

    /// Replaces the download's extra sources; a running file download picks them up without stopping.
    pub fn set_mirrors(&self, id: DownloadId, mirrors: Vec<String>) {
        let inner = &self.inner;
        let Some(before) = inner.repo.get(id).map(|d| d.mirrors) else {
            return;
        };
        if before == mirrors {
            return;
        }
        let Some(d) = inner.repo.update(id, |d| d.mirrors = mirrors) else {
            return;
        };
        let Some(run) = inner.running(id) else { return };
        inner.change_mirrors(&run, &d, &before);
    }

    /// Finished downloads whose file is no longer where it was saved: moved, renamed or deleted outside the app.
    pub async fn missing_files(&self) -> BTreeSet<DownloadId> {
        let inner = Arc::clone(&self.inner);
        tokio::task::spawn_blocking(move || {
            inner
                .repo
                .ids_where(|d| d.status == Status::Completed && d.file_ref.is_some())
                .into_iter()
                .filter(|id| {
                    inner
                        .repo
                        .with(*id, |d| (d.storage.clone(), d.file_ref.clone()))
                        .is_some_and(|(storage, file)| file.is_some_and(|f| !inner.storage.exists(&storage, &f)))
                })
                .collect()
        })
        .await
        .unwrap_or_default()
    }

    /// Points a finished download at its file's new place; `target` when the new place is a different kind of storage.
    pub fn relocate(&self, id: DownloadId, file_ref: &str, target: Option<StorageTarget>) -> bool {
        let inner = &self.inner;
        let Some(d) = inner.repo.get(id) else { return false };
        let target = target.unwrap_or_else(|| d.storage.clone());
        if d.status != Status::Completed || !inner.storage.exists(&target, file_ref) {
            return false;
        }
        let path = inner.storage.local_path(file_ref);
        let moved = inner.repo.update(id, |d| {
            d.file_ref = Some(file_ref.to_owned());
            d.storage = target;
            if let Some(path) = &path {
                if let Some(name) = path.file_name() {
                    d.file_name = name.to_string_lossy().into_owned();
                }
                if let Some(dir) = path.parent() {
                    d.storage.kind = saganak_domain::download::StorageKind::Path;
                    d.storage.dir_ref = Some(dir.to_string_lossy().into_owned());
                    d.storage.sub_dir = None;
                }
            }
        });
        if let Some(d) = &moved {
            inner.log.say(
                LogLevel::Info,
                LogCategory::Storage,
                Some(d),
                "log_relocated",
                &[&file_ref],
                None,
            );
        }
        moved.is_some()
    }

    pub async fn delete(&self, ids: &[DownloadId], mode: DeleteMode) {
        let inner = &self.inner;
        let keep = inner.settings().keep_deleted;
        for &id in ids {
            inner.stop_and_wait(id).await;
            inner.cancel_schedule(id);
            inner.notifier.cancel(id);
            let Some(d) = inner.repo.get(id) else { continue };
            let key = match (mode, keep) {
                (DeleteMode::Record, false) => "delete_mode_record",
                (DeleteMode::Record, true) => "delete_mode_record_kept",
                (DeleteMode::RecordAndFiles, false) => "delete_mode_both",
                (DeleteMode::RecordAndFiles, true) => "delete_mode_both_kept",
                (DeleteMode::Files, _) => "delete_mode_files",
            };
            inner.log.say(
                LogLevel::Info,
                LogCategory::Queue,
                Some(&d),
                "log_deleted",
                &[&inner.log.text(key, &[])],
                None,
            );
            #[cfg(feature = "torrent")]
            let torrent_left = if d.torrent.is_some() {
                Some(inner.delete_torrent(&d, mode).await)
            } else {
                None
            };
            #[cfg(not(feature = "torrent"))]
            let torrent_left: Option<Vec<String>> = None;
            let left = if let Some(left) = torrent_left {
                left
            } else if mode == DeleteMode::Record {
                if let Some(part) = &d.part_ref {
                    let _ = inner.storage.delete(&d.storage, part);
                }
                Vec::new()
            } else {
                inner.delete_files(&d)
            };
            if d.torrent.is_none() {
                inner.delete_working_files(&d);
                if d.storage.own_folder {
                    inner.storage.remove_empty_sub_dir(&d.storage);
                }
            }
            inner.tell_files_left(&d, left);
            if mode == DeleteMode::Files && d.adopt.is_none() {
                inner.repo.update(id, |d| {
                    reset(d);
                    d.status = Status::Paused;
                });
            }
        }
        if mode != DeleteMode::Files {
            if keep {
                let now = now_ms();
                inner.repo.discard(ids, |d| discard(d, now, mode == DeleteMode::Record));
            } else {
                #[cfg(feature = "torrent")]
                let gone: Vec<Download> = ids.iter().filter_map(|id| inner.repo.get(*id)).collect();
                inner.repo.delete(ids);
                #[cfg(feature = "torrent")]
                inner.forget_torrent_files(&gone);
            }
            inner.prune_deleted(now_ms());
        }
        inner.pump();
    }

    /// Brings deleted downloads back to the list: a finished one whose file is still there as it was, any other
    /// reset and paused. Returns the ones brought back.
    pub async fn restore(&self, ids: &[DownloadId]) -> Vec<DownloadId> {
        let inner = &self.inner;
        let mut back = Vec::new();
        for d in inner.repo.deleted().into_iter().filter(|d| ids.contains(&d.id)) {
            #[cfg(feature = "torrent")]
            if !inner.torrent_restorable(&d) {
                continue;
            }
            let kept = match (&d.file_ref, d.status) {
                (Some(file), Status::Completed) => {
                    let storage = Arc::clone(&inner.storage);
                    let (target, file) = (d.storage.clone(), file.clone());
                    tokio::task::spawn_blocking(move || storage.exists(&target, &file))
                        .await
                        .unwrap_or(false)
                }
                _ => false,
            };
            let Some(d) = inner.repo.restore(d.id, |d| {
                if !kept && (d.adopt.is_none() || d.status == Status::Completed) {
                    reset(d);
                    d.status = Status::Paused;
                }
            }) else {
                continue;
            };
            inner
                .log
                .say(LogLevel::Info, LogCategory::Queue, Some(&d), "log_restored", &[], None);
            back.push(d.id);
        }
        back
    }

    /// Restores deleted downloads and downloads them again from the start. Files kept when they were deleted stay.
    pub async fn download_again(&self, ids: &[DownloadId]) {
        let deleted = self.inner.repo.deleted();
        let given = |id: &DownloadId| deleted.iter().any(|d| d.id == *id && d.from_device());
        let ids: Vec<DownloadId> = ids.iter().copied().filter(|id| !given(id)).collect();
        let back = self.restore(&ids).await;
        for &id in &back {
            self.inner.repo.update(id, |d| {
                if d.torrent.is_none() {
                    d.file_ref = None;
                }
            });
        }
        self.restart(&back).await;
    }

    /// Deletes records in Deleted for good; their files aren't touched.
    pub fn purge(&self, ids: &[DownloadId]) {
        #[cfg(feature = "torrent")]
        let gone: Vec<Download> = self
            .inner
            .repo
            .deleted()
            .into_iter()
            .filter(|d| ids.contains(&d.id))
            .collect();
        self.inner.repo.purge(ids);
        #[cfg(feature = "torrent")]
        self.inner.forget_torrent_files(&gone);
    }

    /// Deletes every record in Deleted for good and returns how many there were.
    pub fn empty_deleted(&self) -> usize {
        let gone = self.inner.repo.deleted();
        let ids: Vec<DownloadId> = gone.iter().map(|d| d.id).collect();
        self.inner.repo.purge(&ids);
        #[cfg(feature = "torrent")]
        self.inner.forget_torrent_files(&gone);
        if !ids.is_empty() {
            self.inner.log.say(
                LogLevel::Info,
                LogCategory::Queue,
                None,
                "log_deleted_emptied",
                &[&ids.len()],
                None,
            );
        }
        ids.len()
    }

    pub fn set_speed_limit(&self, id: DownloadId, bytes_per_second: u64) {
        self.inner.repo.update(id, |d| d.speed_limit = bytes_per_second);
        if let Some(run) = self.inner.running(id) {
            run.throttle.set_rate(bytes_per_second);
        }
        #[cfg(feature = "torrent")]
        self.inner.apply_torrent_limits(id);
    }

    /// Gives a download its own network rule or the one in settings again; it stops or goes on at once.
    pub fn set_network(&self, id: DownloadId, choice: NetworkChoice) {
        self.inner.repo.update(id, |d| d.network = choice);
        self.inner.rule_edits.send_modify(|n| *n += 1);
    }

    /// A file being downloaded changes at once; a stream uses the new number from its next start.
    pub fn set_connections(&self, id: DownloadId, connections: u16) {
        let connections = connections.clamp(1, 32);
        self.inner.repo.update(id, |d| d.connections = connections);
        let active = self.inner.running(id).and_then(|run| run.lock().active.clone());
        if let Some(Active::File(downloader)) = active {
            downloader.set_connections(connections);
        }
    }

    /// Carries the cookies and browser identity of a bot check passed in a browser over to the download and resumes it.
    pub async fn apply_verification(&self, id: DownloadId, cookies: &str, user_agent: &str) {
        let inner = &self.inner;
        let Some(d) = inner.repo.update(id, |d| {
            d.options.cookies = Some(merge_cookies(d.options.cookies.as_deref(), cookies));
            if !user_agent.trim().is_empty() {
                d.options.user_agent = Some(user_agent.to_owned());
            }
        }) else {
            return;
        };
        inner
            .log
            .say(LogLevel::Info, LogCategory::Http, Some(&d), "log_verified", &[], None);
        if let Some(run) = inner.running(id) {
            run.stop(StopReason::UserPause);
            run.wait_finished().await;
        }
        self.resume(&[id]);
    }

    /// Replaces an expired link. The new one must serve the same file (size and strong `ETag`); with `force`, a
    /// different file restarts the download with the new link.
    pub async fn refresh_link(&self, id: DownloadId, new_url: &str, force: bool) -> RefreshResult {
        let inner = &self.inner;
        let Some(d) = inner.repo.get(id) else {
            return RefreshResult::Error("not found".into());
        };
        let probe = match Prober::new(inner.client()).probe(new_url, &d.options).await {
            Ok(p) => p,
            Err(e) => {
                inner.log.say(
                    LogLevel::Warn,
                    LogCategory::Http,
                    Some(&d),
                    "log_link_refresh_failed",
                    &[],
                    Some(&e.to_string()),
                );
                return RefreshResult::Error(e.to_string());
            }
        };
        let size_mismatch = matches!((d.total_bytes, probe.content_length), (Some(a), Some(b)) if a != b);
        let strong = |e: &Option<String>| e.as_deref().is_some_and(saganak_net::headers::is_strong_etag);
        let etag_mismatch = strong(&d.etag) && strong(&probe.etag) && d.etag != probe.etag;
        if !force && size_mismatch {
            return RefreshResult::SizeMismatch {
                expected: d.total_bytes.unwrap_or(0),
                actual: probe.content_length.unwrap_or(0),
            };
        }
        if !force && etag_mismatch {
            return RefreshResult::FileChanged;
        }
        inner.stop_and_wait(id).await;
        if size_mismatch || etag_mismatch {
            inner.log.say(
                LogLevel::Warn,
                LogCategory::Queue,
                Some(&d),
                "log_link_refreshed_restart",
                &[],
                Some(new_url),
            );
            inner.repo.update(id, |d| new_url.clone_into(&mut d.url));
            self.restart(&[id]).await;
            return RefreshResult::Ok;
        }
        inner.repo.update(id, |d| {
            new_url.clone_into(&mut d.url);
            d.final_url = Some(probe.final_url.clone());
            d.etag.clone_from(&probe.etag);
            d.last_modified.clone_from(&probe.last_modified);
            d.resume_support = probe.resume_support;
            d.status = Status::Queued;
            d.failure = None;
        });
        inner.log.say(
            LogLevel::Info,
            LogCategory::Queue,
            Some(&d),
            "log_link_refreshed",
            &[],
            Some(new_url),
        );
        inner.pump();
        RefreshResult::Ok
    }

    /// Computes and keeps the finished file's checksum; `None` when the file can't be read.
    pub async fn verify_checksum(&self, id: DownloadId, kind: ChecksumType, expected: Option<&str>) -> Option<String> {
        let inner = Arc::clone(&self.inner);
        let d = inner.repo.get(id)?;
        let file = d.file_ref.clone()?;
        let storage = Arc::clone(&inner.storage);
        let target = d.storage.clone();
        let actual = tokio::task::spawn_blocking(move || compute(storage.open_input(&target, &file)?, kind))
            .await
            .ok()?
            .ok()?;
        let expected = expected.map(str::trim).filter(|e| !e.is_empty()).map(str::to_owned);
        let mismatch = expected.as_deref().is_some_and(|e| !checksum::matches(e, &actual));
        if expected.is_some() {
            let (level, key) = if mismatch {
                (LogLevel::Error, "log_checksum_bad")
            } else {
                (LogLevel::Info, "log_checksum_ok")
            };
            inner
                .log
                .say(level, LogCategory::Storage, Some(&d), key, &[&kind], Some(&actual));
        }
        inner.repo.update(id, |d| {
            d.checksum = Some(Checksum {
                kind,
                expected: expected.clone().unwrap_or_default(),
                actual: Some(actual.clone()),
            });
            if mismatch {
                d.failure = Some(Failure {
                    kind: ErrorKind::ChecksumMismatch,
                    message: None,
                });
            } else if d
                .failure
                .as_ref()
                .is_some_and(|f| f.kind == ErrorKind::ChecksumMismatch)
            {
                d.failure = None;
            }
        });
        Some(actual)
    }

    // --- Streams under review ----------------------------------------------------------------------------------

    /// The stream's segment states; `None` when it isn't a stream or its playlists can't be read.
    pub async fn stream_segments(&self, id: DownloadId) -> Option<Vec<StreamTrackView>> {
        self.inner.stream_segments(id).await
    }

    /// Retries the chosen failed segments of one track; other failed segments are left alone.
    pub fn retry_stream_segments(&self, id: DownloadId, track: usize, indices: BTreeSet<usize>) {
        self.order_stream(
            id,
            StreamOrder {
                retry: HashMap::from([(track, indices)]),
                merge: false,
            },
        );
    }

    /// Merges, leaving out the segments that couldn't be downloaded.
    pub fn merge_stream(&self, id: DownloadId) {
        self.order_stream(
            id,
            StreamOrder {
                retry: HashMap::new(),
                merge: true,
            },
        );
    }

    /// A download that just went to review may still be winding down; the order waits for it instead of being lost.
    fn order_stream(&self, id: DownloadId, order: StreamOrder) {
        let run = self.inner.running(id);
        if run.is_some() && self.inner.repo.get(id).map(|d| d.status) != Some(Status::Review) {
            return;
        }
        let service = self.clone();
        tokio::spawn(async move {
            if let Some(run) = run {
                run.wait_finished().await;
            }
            if service.inner.running(id).is_some() {
                return;
            }
            lock(&service.inner.stream_orders).insert(id, order);
            service.resume(&[id]);
        });
    }

    // --- Scheduling and the system -----------------------------------------------------------------------------

    pub fn on_schedule_fired(&self, id: DownloadId) {
        self.inner.on_schedule_fired(id);
    }

    /// Sets timers for scheduled downloads again (after a restart of the process).
    pub fn reschedule(&self) {
        let now = now_ms();
        for d in self
            .inner
            .repo
            .all()
            .into_iter()
            .filter(|d| d.status == Status::Scheduled)
        {
            match d.scheduled_at {
                Some(at) if at > now => self.inner.schedule(d.id, at),
                _ => self.inner.on_schedule_fired(d.id),
            }
        }
    }

    /// Android's foreground service time ran out: pause safely.
    pub fn on_system_timeout(&self) {
        self.inner.log.say(
            LogLevel::Warn,
            LogCategory::System,
            None,
            "log_system_timeout",
            &[],
            None,
        );
        self.inner.stop_all(StopReason::SystemTimeout);
        #[cfg(feature = "torrent")]
        self.inner.lose_background();
        self.inner.notifier.resume_needed(true);
    }

    /// The service couldn't go to the foreground: the process may be killed any time, so pause safely.
    pub fn on_foreground_denied(&self) {
        self.inner
            .log
            .say(LogLevel::Error, LogCategory::System, None, "log_fg_denied", &[], None);
        self.inner.stop_all(StopReason::Background);
        #[cfg(feature = "torrent")]
        self.inner.lose_background();
        self.inner.notifier.resume_needed(false);
    }

    /// The app is on screen again: sharing that stopped in the background goes on.
    pub fn on_shown(&self) {
        #[cfg(feature = "torrent")]
        {
            self.inner.torrent.background_lost.store(false, Ordering::Relaxed);
            self.inner.seed_tick();
        }
    }

    /// Stops running downloads keeping their progress, and writes what is pending. The next start resumes them as
    /// the settings say.
    pub async fn shutdown(&self) {
        let inner = &self.inner;
        inner.closing.store(true, Ordering::SeqCst);
        self.recheck_files();
        self.stop_receiver().await;
        self.close_outbox();
        self.save_flows();
        let runs: Vec<Arc<Run>> = lock(&inner.running).values().cloned().collect();
        for run in &runs {
            run.stop(StopReason::Shutdown);
        }
        for run in runs {
            run.wait_finished().await;
        }
        for (_, timer) in lock(&inner.timers).drain() {
            timer.abort();
        }
        #[cfg(feature = "torrent")]
        inner.shutdown_torrents().await;
        inner.stats.flush();
        inner.log.flush().await;
    }
}

/// What a record keeps in Deleted: what it was and where it came from, but no progress, schedule or credentials.
fn discard(d: &mut Download, at: i64, files_kept: bool) {
    d.deleted_at = Some(at);
    let borrowed = d.adopt.is_some();
    if d.status != Status::Completed {
        if !borrowed {
            reset(d);
        }
        d.status = Status::Paused;
    }
    if !files_kept && !borrowed {
        d.file_ref = None;
    }
    d.part_ref = None;
    d.progress_state = None;
    d.scheduled_at = None;
    d.options.cookies = None;
    d.options.basic_auth = None;
    d.options.headers.clear();
}

/// Forgets a download's progress and files so it can start again.
pub(crate) fn reset(d: &mut Download) {
    d.downloaded_bytes = 0;
    d.progress_state = None;
    d.part_ref = None;
    d.file_ref = None;
    d.probed = false;
    d.failure = None;
    d.finished_at = None;
    if let Some(c) = &mut d.checksum {
        c.actual = None;
    }
    d.active_ms = 0;
}

impl Inner {
    pub fn settings(&self) -> Settings {
        self.settings.borrow().clone()
    }

    /// Clears deleted records older than the setting allows.
    fn prune_deleted(&self, now: i64) {
        let days = i64::from(self.settings().deleted_keep_days);
        if days == 0 {
            return;
        }
        let oldest = now - days * 86_400_000;
        let old: Vec<DownloadId> = self
            .repo
            .deleted()
            .iter()
            .filter(|d| d.deleted_at.is_some_and(|at| at < oldest))
            .map(|d| d.id)
            .collect();
        self.repo.purge(&old);
    }

    pub fn client(&self) -> HttpClient {
        self.client.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    pub fn running(&self, id: DownloadId) -> Option<Arc<Run>> {
        lock(&self.running).get(&id).cloned()
    }

    pub async fn probe(&self, url: &str, options: &RequestOptions) -> Result<ProbeResult, DownloadError> {
        let direct = saganak_net::sites::direct_link(url).map(|(u, _)| u);
        let url = direct.as_deref().unwrap_or(url);
        let p = match Prober::new(self.client()).probe(url, options).await {
            Ok(p) => p,
            Err(e) => {
                let cookies = options
                    .cookies
                    .as_deref()
                    .map_or(0, |c| c.split(';').filter(|c| c.contains('=')).count());
                self.log.log(
                    LogLevel::Warn,
                    LogCategory::Probe,
                    None,
                    &format!("{url}: {e}"),
                    Some(&format!(
                        "Referer: {}\nUser-Agent: {}\nCookies: {cookies}",
                        options.referer.as_deref().unwrap_or("-"),
                        options.user_agent.as_deref().unwrap_or("-"),
                    )),
                );
                return Err(e);
            }
        };
        if p.bounded_ranges {
            self.hosts.set_bounded(&p.final_url);
        }
        Ok(p)
    }

    fn watch_network(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        let mut rx = self.network.clone();
        tokio::spawn(async move {
            loop {
                let n = *rx.borrow_and_update();
                let Some(inner) = weak.upgrade() else { return };
                let text = if n.connected {
                    let mut parts = Vec::new();
                    if let Some(kind) = n.kind {
                        parts.push(inner.log.text(crate::job::net_type_key(kind), &[]));
                    }
                    parts.push(inner.log.text(
                        if n.unmetered {
                            "log_net_unmetered"
                        } else {
                            "log_net_metered"
                        },
                        &[],
                    ));
                    if n.public {
                        parts.push(inner.log.text("log_net_public", &[]));
                    }
                    parts.join(" · ")
                } else {
                    inner.log.text("log_net_none", &[])
                };
                inner.log.say(
                    LogLevel::Debug,
                    LogCategory::Network,
                    None,
                    "log_net_state",
                    &[&text],
                    None,
                );
                drop(inner);
                if rx.changed().await.is_err() {
                    return;
                }
            }
        });
    }

    pub fn pump(self: &Arc<Self>) {
        let inner = Arc::clone(self);
        tokio::spawn(async move { inner.pump_now() });
    }

    fn pump_now(self: &Arc<Self>) {
        let _guard = lock(&self.pump_lock);
        if self.closing.load(Ordering::SeqCst) {
            return;
        }
        let settings = self.settings();
        let max = usize::from(settings.max_concurrent.max(1));
        let line = |name: Option<&String>| settings.queues.iter().find(|q| name == Some(&q.name));
        // Files from devices don't take the places of other downloads, unless they were put in a queue.
        let device_of = |d: &Download| {
            let own = line(d.queue.as_ref()).is_none();
            d.device_id().filter(|_| own).map(str::to_owned)
        };
        let mut busy: HashMap<Option<String>, usize> = HashMap::new();
        let mut busy_devices: HashMap<String, usize> = HashMap::new();
        let running: Vec<DownloadId> = lock(&self.running).keys().copied().collect();
        for id in &running {
            if self.repo.with(*id, |d| d.torrent.is_some()) == Some(true) {
                continue;
            }
            if let Some(device) = self.repo.with(*id, device_of).flatten() {
                *busy_devices.entry(device).or_default() += 1;
                continue;
            }
            if let Some(name) = self.repo.with(*id, |d| line(d.queue.as_ref()).map(|q| q.name.clone())) {
                *busy.entry(name).or_default() += 1;
            }
        }
        let mut queued: Vec<_> = self
            .repo
            .ids_where(|d| d.status == Status::Queued && d.torrent.is_none() && !running.contains(&d.id))
            .into_iter()
            .filter_map(|id| self.repo.with(id, |d| (start_order(d), d.queue.clone(), device_of(d))))
            .collect();
        queued.sort_unstable_by_key(|(order, ..)| *order);
        let mut launched = Vec::new();
        for ((.., id), queue_name, device) in queued {
            if let Some(device) = device {
                let count = busy_devices.entry(device).or_default();
                if *count < FILES_PER_DEVICE {
                    *count += 1;
                    launched.push(self.launch(id));
                }
                continue;
            }
            let queue = line(queue_name.as_ref());
            let limit = queue.map_or(max, |q| usize::from(q.max_concurrent.max(1)));
            if queue.is_some_and(|q| q.paused) {
                continue;
            }
            let count = busy.entry(queue.map(|q| q.name.clone())).or_default();
            if *count >= limit {
                continue;
            }
            *count += 1;
            launched.push(self.launch(id));
        }
        #[cfg(feature = "torrent")]
        for id in self.next_torrents(&settings, &running) {
            launched.push(self.launch(id));
        }
        self.publish_active();
        if !launched.is_empty() && !self.platform.keep_alive() {
            self.log
                .say(LogLevel::Error, LogCategory::System, None, "log_fg_denied", &[], None);
            for run in launched {
                run.stop(StopReason::Background);
            }
            self.notifier.resume_needed(false);
        }
    }

    fn launch(self: &Arc<Self>, id: DownloadId) -> Arc<Run> {
        let spent = self.repo.with(id, |d| d.active_ms).unwrap_or_default();
        let run = Arc::new(Run::new(id, spent));
        lock(&self.running).insert(id, Arc::clone(&run));
        let inner = Arc::clone(self);
        let task_run = Arc::clone(&run);
        tokio::spawn(async move {
            let run = task_run;
            let finished = tokio::select! {
                () = inner.execute(&run) => true,
                () = run.stopped() => false,
            };
            if !finished {
                inner.on_stopped(&run);
            }
            {
                let mut running = lock(&inner.running);
                if running.get(&id).is_some_and(|r| Arc::ptr_eq(r, &run)) {
                    running.remove(&id);
                }
            }
            inner.live.send_modify(|live| {
                live.remove(&id);
            });
            inner.publish_active();
            run.mark_finished();
            inner.pump();
        });
        run
    }

    fn publish_active(&self) {
        let ids: BTreeSet<DownloadId> = lock(&self.running).keys().copied().collect();
        let mut emptied = false;
        self.active_ids.send_if_modified(|current| {
            let changed = *current != ids;
            if changed {
                emptied = ids.is_empty();
                current.clone_from(&ids);
            }
            changed
        });
        if emptied {
            self.check_done();
        }
    }

    /// Does what was asked for once every download has finished and no file is on its way to a device.
    pub(crate) fn check_done(&self) {
        if self.active_ids.borrow().is_empty() && !self.work_left() && !self.devices.sends() {
            let action = std::mem::replace(&mut *lock(&self.when_done), WhenDone::Nothing);
            if action != WhenDone::Nothing {
                self.log.say(
                    LogLevel::Info,
                    LogCategory::Queue,
                    None,
                    "log_all_done",
                    &[&action.as_str()],
                    None,
                );
                let _ = self.events.send(ServiceEvent::AllDone(action));
            }
        }
    }

    /// Whether a queued download could still start: one in the main queue or a running named queue.
    fn work_left(&self) -> bool {
        let settings = self.settings();
        self.repo.any(|d| {
            d.status == Status::Queued
                && !settings
                    .queues
                    .iter()
                    .any(|q| q.paused && d.queue.as_ref() == Some(&q.name))
        })
    }

    pub async fn stop_and_wait(&self, id: DownloadId) {
        #[cfg(feature = "torrent")]
        self.wait_let_go(id).await;
        if let Some(run) = self.running(id) {
            run.stop(StopReason::Discard);
            run.wait_finished().await;
        }
    }

    fn stop_all(&self, reason: StopReason) {
        for run in lock(&self.running).values() {
            run.stop(reason);
        }
    }

    fn on_stopped(&self, run: &Run) {
        #[cfg(feature = "torrent")]
        if self.on_torrent_stopped(run) {
            return;
        }
        let kind = match run.stop_reason() {
            Some(StopReason::Discard | StopReason::Shutdown) => return,
            Some(StopReason::SystemTimeout) => Some(ErrorKind::SystemTimeout),
            Some(StopReason::Background) => Some(ErrorKind::BackgroundRestricted),
            Some(StopReason::UserPause) | None => None,
        };
        self.publish_live(run);
        self.stats.flush();
        let active = run.active_ms();
        let Some(d) = self.repo.update(run.id, |d| {
            d.status = Status::Paused;
            d.failure = kind.map(|kind| Failure { kind, message: None });
            d.active_ms = active;
        }) else {
            return;
        };
        let (level, category, key) = match run.stop_reason() {
            Some(StopReason::SystemTimeout) => (LogLevel::Warn, LogCategory::System, "log_paused_timeout"),
            Some(StopReason::Background) => (LogLevel::Warn, LogCategory::System, "log_paused_background"),
            _ => (LogLevel::Info, LogCategory::Queue, "log_paused_user"),
        };
        self.log.say(level, category, Some(&d), key, &[], None);
    }

    pub fn schedule(self: &Arc<Self>, id: DownloadId, at: i64) {
        self.platform.schedule(id, at);
        let weak = Arc::downgrade(self);
        let wait = Duration::from_millis(u64::try_from(at - now_ms()).unwrap_or(0));
        let task = tokio::spawn(async move {
            tokio::time::sleep(wait).await;
            if let Some(inner) = weak.upgrade() {
                inner.on_schedule_fired(id);
            }
        });
        if let Some(old) = lock(&self.timers).insert(id, task.abort_handle()) {
            old.abort();
        }
    }

    pub fn cancel_schedule(&self, id: DownloadId) {
        self.platform.cancel_schedule(id);
        if let Some(timer) = lock(&self.timers).remove(&id) {
            timer.abort();
        }
    }

    fn on_schedule_fired(self: &Arc<Self>, id: DownloadId) {
        lock(&self.timers).remove(&id);
        self.repo.update(id, |d| {
            if d.status == Status::Scheduled {
                d.status = Status::Queued;
            }
        });
        self.pump();
    }

    /// Deletes a download's files, unless they still belong to another app; returns those still there afterwards.
    fn delete_files(&self, d: &Download) -> Vec<String> {
        if d.adopt.is_some() {
            return Vec::new();
        }
        [d.part_ref.as_ref(), d.file_ref.as_ref()]
            .into_iter()
            .flatten()
            .filter(|r| {
                let _ = self.storage.delete(&d.storage, r);
                self.storage.exists(&d.storage, r)
            })
            .cloned()
            .collect()
    }

    /// Tells about files that couldn't be deleted.
    fn tell_files_left(&self, d: &Download, left: Vec<String>) {
        if left.is_empty() {
            return;
        }
        self.log.say(
            LogLevel::Warn,
            LogCategory::Storage,
            Some(d),
            "log_delete_failed",
            &[&left.len()],
            Some(&left.join("\n")),
        );
        let _ = self.events.send(ServiceEvent::DeleteFailed(left));
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use std::path::PathBuf;
    use std::time::Instant;

    use saganak_domain::queues::Queue;

    use super::*;
    use crate::ports::{NoNotifier, PathStorage};

    struct Quiet(PathBuf);

    impl Platform for Quiet {
        fn ffmpeg(&self) -> Option<PathBuf> {
            None
        }

        fn cache_dir(&self) -> PathBuf {
            self.0.clone()
        }

        fn name(&self) -> &'static str {
            "Windows"
        }
    }

    #[tokio::test]
    async fn the_queue_reads_ten_thousand_downloads_quickly() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let db = Arc::new(Database::open(dir.path().join("saganak.db")).unwrap());
        let mut settings = db.values().settings().unwrap();
        settings.queues.push(Queue {
            name: "held".into(),
            paused: true,
            ..Queue::default()
        });
        db.values().save_settings(&settings).unwrap();
        for i in 0..10_000 {
            let mut d = Download::new(format!("https://example.com/{i}"), format!("{i}.bin"), i);
            d.status = Status::Queued;
            d.queue = Some("held".into());
            db.downloads().insert(&d).unwrap();
        }
        let (_network, rx) = watch::channel(NetworkState {
            connected: true,
            unmetered: true,
            kind: None,
            public: false,
        });
        let service = DownloadService::start(ServiceConfig {
            db,
            storage: Arc::new(PathStorage::new(dir.path().join("default"))),
            notifier: Arc::new(NoNotifier),
            platform: Arc::new(Quiet(dir.path().join("cache"))),
            network: rx,
        })
        .unwrap();
        service.inner.pump_now();
        let started = Instant::now();
        service.inner.pump_now();
        let took = started.elapsed();
        assert!(lock(&service.inner.running).is_empty());
        assert!(took < Duration::from_millis(200), "pump_now took {took:?}");
    }
}
