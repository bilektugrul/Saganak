//! What one download goes through: probe, download, finish, with retries and waiting for the network.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use saganak_domain::checksum;
use saganak_domain::download::{Download, ErrorKind, Failure, ResumeSupport, Status};
use saganak_domain::files;
use saganak_domain::log::{LogCategory, LogLevel};
use saganak_domain::network::{NetType, NetworkRule};
use saganak_domain::segments::{self, SegmentState};
use saganak_domain::settings::ConflictPolicy;
use saganak_engine::{
    DownloadSpec, DownloaderOptions, EngineEvent, Hooks, Patience, SAMPLE_LEN, Sample, SegmentInfo,
    SegmentedDownloader, Sink, SourceInfo, SpeedMeter, check_same_file, now_ms,
};
use saganak_net::{DownloadError, HttpClient, ProbeResult};
use saganak_stream::{Stream, StreamDownloader, StreamProgress, dash, hls};
use tokio::sync::watch;

use crate::checksum::compute;
use crate::devices::{DeviceSource, DeviceWait};
use crate::events::{ConnectionStats, LiveStats, MergeStage, SourceStats, ThreadState, ThreadStats, TrackParts};
use crate::hosts::host_of;
use crate::network_rules::{Hold, column_key, kind_of};
use crate::run::{AbortOnDrop, Active, EndMirrorChecks, MergeTracker, Run, StreamTracks};
use crate::service::{Inner, reset, stream_choice};

/// The slice asked per request from a server that serves the file only in bounded ranges.
const BOUNDED_CHUNK: u64 = 8 << 20;
const HISTORY: usize = 120;
const MAX_RETRY_AFTER: Duration = Duration::from_secs(3600);
const LIVE_EVERY: Duration = Duration::from_millis(500);
/// An address that takes longer to compare isn't worth using.
const MIRROR_CHECK: Duration = Duration::from_secs(20);
const SAMPLES_POLL: Duration = Duration::from_millis(100);
/// Extra sources are then compared with fewer places than would be best.
const SAMPLES_HURRY: Duration = Duration::from_secs(3);
/// How long a link that brings nothing is given while there is nothing to compare extra sources with.
const SAMPLES_WAIT: Duration = Duration::from_secs(20);

pub(crate) const fn net_type_key(kind: NetType) -> &'static str {
    match kind {
        NetType::Wired => "net_wired",
        NetType::Wifi => "net_wifi",
        NetType::Cellular => "net_cellular",
    }
}

const fn error_key(kind: ErrorKind) -> &'static str {
    match kind {
        ErrorKind::Network => "error_network",
        ErrorKind::LinkExpired => "error_link_expired",
        ErrorKind::Http => "error_http",
        ErrorKind::Challenge => "error_challenge",
        ErrorKind::Quota => "error_quota",
        ErrorKind::FileChanged => "error_file_changed",
        ErrorKind::ResumeUnsupported => "error_resume_unsupported",
        ErrorKind::Storage => "error_storage",
        ErrorKind::ChecksumMismatch => "error_checksum",
        ErrorKind::SystemTimeout => "error_system_timeout",
        ErrorKind::BackgroundRestricted => "error_background",
        ErrorKind::MissingFiles => "error_missing_files",
        ErrorKind::Torrent => "error_torrent",
        ErrorKind::OfferEnded => "error_offer_ended",
        ErrorKind::Unknown => "error_unknown",
    }
}

const fn category_of(kind: ErrorKind) -> LogCategory {
    match kind {
        ErrorKind::Network | ErrorKind::OfferEnded => LogCategory::Network,
        ErrorKind::Http | ErrorKind::LinkExpired | ErrorKind::Challenge | ErrorKind::Quota => LogCategory::Http,
        ErrorKind::Storage | ErrorKind::ChecksumMismatch => LogCategory::Storage,
        ErrorKind::SystemTimeout | ErrorKind::BackgroundRestricted => LogCategory::System,
        ErrorKind::MissingFiles | ErrorKind::Torrent => LogCategory::Torrent,
        ErrorKind::FileChanged | ErrorKind::ResumeUnsupported | ErrorKind::Unknown => LogCategory::Connection,
    }
}

pub(crate) fn storage_error(e: &std::io::Error) -> DownloadError {
    DownloadError::Storage(e.to_string())
}

/// Playlists are often served as ".txt" or without an extension, as text or binary; small files of such types are
/// read to tell.
fn may_be_stream(d: &Download) -> bool {
    let mime = d.mime_type.as_deref().map(str::to_ascii_lowercase);
    let url = d.request_url();
    if d.progress_state
        .as_deref()
        .is_some_and(|s| StreamProgress::decode_all(s).is_some())
        || hls::looks_like_hls(url, mime.as_deref())
        || dash::looks_like_dash(url, mime.as_deref())
    {
        return true;
    }
    // One partly downloaded as a plain file isn't a stream.
    let begun = d.downloaded_bytes > 0 && d.progress_state.is_some();
    let small = d.total_bytes.is_none_or(|t| t <= 8 << 20);
    !begun
        && small
        && mime.as_deref().is_none_or(|m| {
            m.starts_with("text/") || m.contains("octet-stream") || m.contains("json") || m.contains("xml")
        })
}

/// Keeps only the part of the stream the output settings ask for.
pub fn clip_stream(stream: &mut Stream, d: &Download) {
    if let Some(clip) = d.output.clip {
        #[allow(clippy::cast_precision_loss)]
        stream.clip(clip.start_ms as f64 / 1000.0, clip.end_ms as f64 / 1000.0);
    }
}

fn stream_file_name(name: &str, extension: &str) -> String {
    let base = files::base_name_of(name);
    format!("{}.{extension}", if base.trim().is_empty() { "video" } else { base })
}

impl Inner {
    pub fn set_status(&self, d: &Download, status: Status) {
        self.repo.update(d.id, |d| d.status = status);
    }

    pub fn rule_for(&self, d: &Download) -> NetworkRule {
        d.network.effective(&self.settings.borrow().rule(kind_of(d)))
    }

    fn network_allows(&self, d: &Download) -> bool {
        self.hold_of(d) == Hold::None
    }

    fn log_waiting(&self, d: &Download, hold: &Hold) {
        let Hold::Rule(columns) = hold else {
            self.log.say(
                LogLevel::Warn,
                LogCategory::Network,
                Some(d),
                "log_waiting_network",
                &[],
                None,
            );
            return;
        };
        let names: Vec<String> = columns.iter().map(|c| self.log.text(column_key(*c), &[])).collect();
        self.log.say(
            LogLevel::Warn,
            LogCategory::Network,
            Some(d),
            "log_waiting_rule",
            &[&names.join(", ")],
            None,
        );
    }

    /// Waits until the download's network rule lets it run.
    pub(crate) async fn wait_network(&self, run: &Run) {
        let mut rules = self.watch_rules();
        let Some(mut d) = self.repo.get(run.id) else { return };
        let hold = self.hold_of(&d);
        if hold == Hold::None {
            return;
        }
        self.log_waiting(&d, &hold);
        self.set_status(&d, Status::WaitingNetwork);
        while !self.network_allows(&d) {
            rules.changed().await;
            let Some(now) = self.repo.get(run.id) else { return };
            d = now;
        }
        self.log.say(
            LogLevel::Info,
            LogCategory::Network,
            Some(&d),
            "log_network_back",
            &[],
            None,
        );
        let downloading = run.active().is_some();
        self.repo.update(run.id, |d| {
            if d.status == Status::WaitingNetwork {
                d.status = if downloading {
                    Status::Downloading
                } else {
                    Status::Connecting
                };
            }
        });
    }

    /// A switch the engine waits on while the network rule doesn't allow the download; the download's status
    /// follows it.
    pub fn network_gate(self: &Arc<Self>, run: &Arc<Run>) -> (watch::Receiver<bool>, AbortOnDrop) {
        let (tx, rx) = watch::channel(true);
        let inner = Arc::clone(self);
        let run = Arc::clone(run);
        let task = tokio::spawn(async move {
            let mut rules = inner.watch_rules();
            loop {
                if let Some(d) = inner.repo.get(run.id) {
                    let hold = inner.hold_of(&d);
                    let allowed = hold == Hold::None;
                    let was = *tx.borrow();
                    if allowed != was {
                        tx.send_replace(allowed);
                        run.count_time(allowed);
                        if allowed {
                            inner.log.say(
                                LogLevel::Info,
                                LogCategory::Network,
                                Some(&d),
                                "log_network_back",
                                &[],
                                None,
                            );
                            inner.repo.update(run.id, |d| {
                                if d.status == Status::WaitingNetwork {
                                    d.status = Status::Downloading;
                                }
                            });
                        } else {
                            inner.log_waiting(&d, &hold);
                            inner.set_status(&d, Status::WaitingNetwork);
                        }
                    }
                }
                rules.changed().await;
            }
        });
        (rx, AbortOnDrop(task))
    }

    pub fn fail(&self, run: Option<&Run>, d: &Download, kind: ErrorKind, message: Option<&str>) {
        if let Some(run) = run {
            self.publish_live(run);
        }
        let active = run.map_or(d.active_ms, Run::active_ms);
        let Some(failed) = self.repo.update(d.id, |d| {
            d.status = Status::Failed;
            d.failure = Some(Failure {
                kind,
                message: message.map(str::to_owned),
            });
            d.active_ms = active;
        }) else {
            return;
        };
        let reason = self.log.text(error_key(kind), &[]);
        self.log.say(
            LogLevel::Error,
            category_of(kind),
            Some(&failed),
            "log_failed",
            &[&reason],
            message,
        );
        self.stats.file_finished(&failed, failed.category(), false);
        self.notifier.failed(&failed);
    }

    pub async fn execute(self: &Arc<Self>, run: &Arc<Run>) {
        let mut attempt = 0u32;
        let mut device = DeviceWait::new(0);
        loop {
            let result = self.run_once(run).await;
            let Some(d) = self.repo.get(run.id) else { return };
            let error = match result {
                Ok(()) => return,
                Err(e) => e,
            };
            self.publish_live(run);
            run.end_session();
            let DownloadError::Network {
                message,
                http_code,
                retry_after,
                ..
            } = &error
            else {
                let kind = match &error {
                    DownloadError::Challenge { .. } => ErrorKind::Challenge,
                    DownloadError::Quota { .. } => ErrorKind::Quota,
                    DownloadError::Http {
                        code: 401 | 403 | 404 | 410,
                        ..
                    } => ErrorKind::LinkExpired,
                    DownloadError::Http { .. } => ErrorKind::Http,
                    DownloadError::FileChanged(_) => ErrorKind::FileChanged,
                    DownloadError::ResumeUnsupported(_) => ErrorKind::ResumeUnsupported,
                    DownloadError::Storage(_) => ErrorKind::Storage,
                    DownloadError::Torrent(_) => ErrorKind::Torrent,
                    DownloadError::MissingFiles(_) => ErrorKind::MissingFiles,
                    DownloadError::OfferEnded(_) => ErrorKind::OfferEnded,
                    DownloadError::Network { .. } | DownloadError::Unknown(_) => ErrorKind::Unknown,
                };
                self.fail(Some(run), &d, kind, Some(&error.to_string()));
                return;
            };
            if d.from_device() {
                if self.wait_device(&d, &mut device).await {
                    continue;
                }
                return;
            }
            attempt += 1;
            let max = u32::from(self.settings().auto_retries);
            if attempt > max {
                self.fail(Some(run), &d, ErrorKind::Network, Some(message));
                return;
            }
            let d = self
                .repo
                .update(run.id, |d| {
                    d.status = Status::Connecting;
                    d.failure = Some(Failure {
                        kind: ErrorKind::Network,
                        message: Some(message.clone()),
                    });
                })
                .unwrap_or(d);
            let backoff = Duration::from_secs(2 << (attempt - 1).min(5)).min(Duration::from_secs(60));
            let wait = backoff.max(retry_after.unwrap_or_default().min(MAX_RETRY_AFTER));
            let category = if *http_code > 0 {
                LogCategory::Http
            } else {
                LogCategory::Network
            };
            let seconds = self.log.duration(wait.as_secs());
            self.log.say(
                LogLevel::Warn,
                category,
                Some(&d),
                "log_retry",
                &[&seconds, &attempt, &max],
                Some(message),
            );
            self.wait_network(run).await;
            tokio::time::sleep(wait).await;
        }
    }

    fn log_probe(&self, d: &Download, p: &ProbeResult) {
        let size = p
            .content_length
            .map_or_else(|| self.log.text("size_unknown", &[]), |l| self.log.bytes(l));
        let split = DownloadSpec::new(p.final_url.as_str(), p.content_length, p.resume_support).can_segment();
        let multi = if split || p.supports_segmentation() {
            "log_multi"
        } else if p.resume_support != ResumeSupport::Supported {
            "log_single_range"
        } else if p.content_length.is_none() {
            "log_single_size"
        } else {
            "log_single_encoded"
        };
        let mut detail = String::new();
        if p.final_url != p.request_url {
            detail.push_str(&self.log.text("log_probe_redirect", &[&p.final_url]));
            detail.push('\n');
        }
        let dash = "—";
        let _ = write!(
            detail,
            "MIME: {}\nETag: {} · Last-Modified: {}\nRange: {}",
            p.mime_type.as_deref().unwrap_or(dash),
            if p.etag.is_some() { "✓" } else { dash },
            p.last_modified.as_deref().unwrap_or(dash),
            p.resume_support,
        );
        if let Some(encoding) = &p.content_encoding {
            let _ = write!(detail, " · Content-Encoding: {encoding}");
        }
        let multi = self.log.text(multi, &[]);
        self.log.say(
            LogLevel::Info,
            LogCategory::Probe,
            Some(d),
            "log_probe",
            &[&p.http_code, &size, &multi],
            Some(&detail),
        );
    }

    async fn run_once(self: &Arc<Self>, run: &Arc<Run>) -> Result<(), DownloadError> {
        let Some(mut d) = self.repo.get(run.id) else {
            return Ok(());
        };
        self.begin_attempt(run, &d).await;
        #[cfg(feature = "torrent")]
        if d.torrent.is_some() {
            return self.run_torrent_by_rule(run, d).await;
        }
        if d.from_device() {
            return self.run_device_file(run, d).await;
        }
        if d.adopt.is_some() {
            d = self.take_over_part(d)?;
        }
        if !d.probed && d.page.is_none() {
            d = self.probe_download(d).await?;
        }
        if !d.zip_pick.is_empty() {
            return self.run_zip(run, d).await;
        }
        let (d, stream) = self.detect_stream(d).await?;
        let preallocate = (stream.is_none() && self.settings().preallocate)
            .then_some(d.total_bytes)
            .flatten()
            .filter(|t| *t > 0);
        let d = self.prepare_part(d, preallocate)?;
        let part = d.part_ref.clone().unwrap_or_default();
        let sink = self
            .storage
            .open_sink(&d.storage, &part, preallocate)
            .map_err(|e| storage_error(&e))?;
        run.throttle.set_rate(d.speed_limit);
        match stream {
            Some(stream) if stream.is_live() => self.run_live(run, d, stream, sink).await,
            Some(stream) => self.run_stream(run, d, stream, sink).await,
            None => self.run_file(run, d, sink).await,
        }
    }

    /// Makes another app's partial file this download's own when it first starts. Its new name is noted before it gets
    /// that name, so a start that was cut short goes on with the next one.
    fn take_over_part(&self, d: Download) -> Result<Download, DownloadError> {
        let Some((app, part)) = d.adopt.as_ref().and_then(|a| Some((a.app, a.part.clone()?))) else {
            return Ok(self.repo.update(d.id, |d| d.adopt = None).unwrap_or(d));
        };
        if self.platform.running(app.programs()) {
            return Err(DownloadError::Storage(
                self.log.text("import_close_first", &[&app.label()]),
            ));
        }
        let here = self.storage.exists(&d.storage, &part.from);
        let to = match part.to {
            Some(to) => to,
            None if here => self.name_part(&d)?,
            None => String::new(),
        };
        if here {
            self.storage
                .take_part(&d.storage, &part.from, &to)
                .map_err(|e| storage_error(&e))?;
        }
        let needed = segments::decode_all(&part.segments)
            .iter()
            .filter(|s| s.position > s.start)
            .map(|s| s.position)
            .max()
            .unwrap_or(0);
        let length = self.storage.local_path(&to).and_then(|p| std::fs::metadata(p).ok());
        let whole = length.is_some_and(|m| m.len() >= needed);
        Ok(self
            .repo
            .update(d.id, |d| {
                if !whole {
                    reset(d);
                }
                d.part_ref = Some(to.clone()).filter(|to| !to.is_empty());
                d.progress_state = Some(part.segments.clone()).filter(|_| whole);
                d.adopt = None;
            })
            .unwrap_or(d))
    }

    /// Makes an empty partial file for the other app's one and notes its name.
    fn name_part(&self, d: &Download) -> Result<String, DownloadError> {
        let prepared = self
            .storage
            .prepare(&d.storage, &d.file_name, self.conflict_policy(d))
            .map_err(|e| storage_error(&e))?;
        self.repo.update(d.id, |d| {
            d.file_name.clone_from(&prepared.name);
            if let Some(part) = d.adopt.as_mut().and_then(|a| a.part.as_mut()) {
                part.to = Some(prepared.file_ref.clone());
            }
        });
        Ok(prepared.file_ref)
    }

    /// Fetches a file from the paired device that offered it; everything about it is known already.
    async fn run_device_file(self: &Arc<Self>, run: &Arc<Run>, d: Download) -> Result<(), DownloadError> {
        let total = d.total_bytes.unwrap_or(0);
        let preallocate = self.settings().preallocate.then_some(total).filter(|t| *t > 0);
        let d = self.prepare_part(d, Some(total))?;
        let part = d.part_ref.clone().unwrap_or_default();
        let sink = self
            .storage
            .open_sink(&d.storage, &part, preallocate)
            .map_err(|e| storage_error(&e))?;
        run.throttle.set_rate(d.speed_limit);
        if total == 0 {
            drop(sink);
            return self.finish(run, d, 0).await;
        }
        self.run_file(run, d, sink).await
    }

    /// Files from devices never replace what is there, as their names are chosen elsewhere.
    fn conflict_policy(&self, d: &Download) -> ConflictPolicy {
        if d.from_device() {
            ConflictPolicy::Rename
        } else {
            self.settings.borrow().conflict_policy
        }
    }

    async fn begin_attempt(&self, run: &Run, d: &Download) {
        {
            let active = run.active_ms();
            let mut s = run.lock();
            s.base_active_ms = d.active_ms.max(active);
            s.session_start = None;
        }
        self.repo.update(d.id, |d| {
            d.status = Status::Connecting;
            if d.from_device() {
                d.failure = None;
            }
        });
        if d.downloaded_bytes > 0 {
            let bytes = self.log.bytes(d.downloaded_bytes);
            self.log.say(
                LogLevel::Info,
                LogCategory::Queue,
                Some(d),
                "log_resumed_at",
                &[&bytes],
                None,
            );
        } else {
            self.log
                .say(LogLevel::Info, LogCategory::Queue, Some(d), "log_started", &[], None);
        }
        self.wait_network(run).await;
    }

    /// Learns the file's size, name and range support, and what identity and referrer the server takes.
    async fn probe_download(&self, d: Download) -> Result<Download, DownloadError> {
        let p = match self.probe(&d.url, &d.options).await {
            Ok(p) => p,
            Err(e) => {
                let detail = e.to_string();
                self.log.say(
                    LogLevel::Warn,
                    LogCategory::Probe,
                    Some(&d),
                    "log_probe_failed",
                    &[],
                    Some(&detail),
                );
                return Err(e);
            }
        };
        self.log_probe(&d, &p);
        if let Some(ua) = &p.user_agent {
            self.log.say(
                LogLevel::Warn,
                LogCategory::Probe,
                Some(&d),
                "log_neutral_user_agent",
                &[ua],
                None,
            );
        }
        if p.dropped_referer {
            let referer = d.options.referer.as_deref();
            self.log.say(
                LogLevel::Warn,
                LogCategory::Probe,
                Some(&d),
                "log_dropped_referer",
                &[],
                referer,
            );
        }
        if let Some(referer) = &p.added_referer {
            self.log.say(
                LogLevel::Info,
                LogCategory::Probe,
                Some(&d),
                "log_added_referer",
                &[referer],
                None,
            );
        }
        if p.browser_tls {
            self.log.say(
                LogLevel::Info,
                LogCategory::Probe,
                Some(&d),
                "log_browser_tls",
                &[],
                None,
            );
        }
        Ok(self
            .repo
            .update(d.id, |d| {
                if p.dropped_referer {
                    d.options.referer = None;
                }
                if let Some(referer) = &p.added_referer {
                    d.options.referer = Some(referer.clone());
                }
                if p.browser_tls {
                    d.options.browser_tls = true;
                }
                if let Some(ua) = &p.user_agent {
                    d.options.user_agent = Some(ua.clone());
                }
                d.final_url = Some(p.final_url.clone());
                d.total_bytes = p.content_length;
                d.resume_support = p.resume_support;
                d.etag.clone_from(&p.etag);
                d.last_modified.clone_from(&p.last_modified);
                if p.mime_type.is_some() {
                    d.mime_type.clone_from(&p.mime_type);
                }
                if !d.user_named {
                    d.file_name = d.output.file_name(&p.file_name);
                }
                d.probed = true;
            })
            .unwrap_or(d))
    }

    /// Reads the link as an HLS or DASH playlist when it may be one.
    async fn detect_stream(&self, d: Download) -> Result<(Download, Option<Stream>), DownloadError> {
        let (d, mut stream) = if d.page.is_some() {
            let (stream, request) = self.page_stream(&d).await?;
            let d = self.repo.update(d.id, |d| d.options = request).unwrap_or(d);
            (d, stream)
        } else {
            if !may_be_stream(&d) {
                return Ok((d, None));
            }
            let can_mux = self.platform.ffmpeg().is_some();
            let choice = stream_choice(d.stream.as_ref());
            let Some(stream) =
                saganak_stream::load_stream(&self.client(), d.request_url(), &d.options, can_mux, &choice).await?
            else {
                return Ok((d, None));
            };
            (d, stream)
        };
        if !stream.is_live() {
            clip_stream(&mut stream, &d);
        }
        let source_extension = stream.extension().to_owned();
        let fresh = d
            .progress_state
            .as_deref()
            .and_then(StreamProgress::decode_all)
            .is_none();
        let d = self
            .repo
            .update(d.id, |d| {
                d.mime_type = Some(if stream.dash { dash::MIME } else { hls::MIME }.to_owned());
                d.resume_support = ResumeSupport::Supported;
                if d.part_ref.is_none() {
                    let extension = match d.output.container {
                        Some(c) => c.extension(),
                        None => source_extension.as_str(),
                    };
                    d.file_name = stream_file_name(&d.file_name, extension);
                }
                if fresh {
                    d.total_bytes = None;
                }
            })
            .unwrap_or(d);
        let key = if stream.dash {
            "log_dash_detected"
        } else {
            "log_stream_detected"
        };
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let length = self.log.duration(stream.video.media.duration() as u64);
        let count = stream.video.media.segments.len();
        let kind = stream.extension().to_uppercase();
        self.log.say(
            LogLevel::Info,
            LogCategory::Probe,
            Some(&d),
            key,
            &[&count, &length, &kind],
            None,
        );
        Ok((d, Some(stream)))
    }

    /// Makes the partial file unless it is already there. Fails when the folder can't hold the `reserve` bytes it needs.
    fn prepare_part(&self, d: Download, reserve: Option<u64>) -> Result<Download, DownloadError> {
        if d.part_ref
            .as_deref()
            .is_some_and(|p| self.storage.exists(&d.storage, p))
        {
            return Ok(d);
        }
        let mut target = d.storage.clone();
        if target.sub_dir.is_none() {
            let category = target
                .category_subfolder
                .then(|| self.storage.category_folder(d.category()).to_owned());
            let own = target.own_folder.then(|| {
                saganak_domain::files::sanitize(saganak_domain::files::base_name_of(&d.file_name), "download")
            });
            target.sub_dir = match (category, own) {
                (Some(c), Some(o)) => Some(format!("{c}/{o}")),
                (c, o) => c.or(o),
            };
        }
        if let (Some(needed), Some(free)) = (reserve, self.storage.free_space(&target))
            && free < needed
        {
            return Err(DownloadError::Storage(format!(
                "Not enough free space: {} needed, {} free",
                self.log.bytes(needed),
                self.log.bytes(free)
            )));
        }
        let prepared = self
            .storage
            .prepare(&target, &d.file_name, self.conflict_policy(&d))
            .map_err(|e| storage_error(&e))?;
        self.log.say(
            LogLevel::Debug,
            LogCategory::Storage,
            Some(&d),
            "log_file_prepared",
            &[&prepared.name],
            None,
        );
        Ok(self
            .repo
            .update(d.id, |d| {
                d.storage = target.clone();
                d.file_name.clone_from(&prepared.name);
                d.part_ref = Some(prepared.file_ref.clone());
                d.progress_state = None;
                d.downloaded_bytes = 0;
            })
            .unwrap_or(d))
    }

    pub(crate) fn live_ticker(self: &Arc<Self>, run: &Arc<Run>) -> AbortOnDrop {
        let (inner, run) = (Arc::clone(self), Arc::clone(run));
        AbortOnDrop(tokio::spawn(async move {
            loop {
                inner.publish_live(&run);
                tokio::time::sleep(LIVE_EVERY).await;
            }
        }))
    }

    /// Checks extra addresses in the background and hands each one serving the very same file to the running download;
    /// the others are logged and left out. They are compared with what is already downloaded, so the link's server
    /// isn't asked for more.
    fn start_mirror_checks(
        self: &Arc<Self>,
        run: &Arc<Run>,
        d: &Download,
        mirrors: Vec<String>,
        downloader: &Arc<SegmentedDownloader>,
    ) {
        if mirrors.is_empty() {
            return;
        }
        if d.total_bytes.unwrap_or(0) < SAMPLE_LEN * 2 || d.resume_support != ResumeSupport::Supported {
            self.log.say(
                LogLevel::Warn,
                LogCategory::Connection,
                Some(d),
                "log_mirrors_unusable",
                &[],
                None,
            );
            return;
        }
        let expecting = downloader.expect_sources();
        let (inner, run_c, d, downloader) = (Arc::clone(self), Arc::clone(run), d.clone(), Arc::clone(downloader));
        let check = tokio::spawn(async move {
            let started = Instant::now();
            let mut expecting = Some(expecting);
            let samples = loop {
                let waited = started.elapsed();
                let samples = downloader.samples(waited >= SAMPLES_HURRY);
                if !samples.is_empty() {
                    break samples;
                }
                if waited >= SAMPLES_WAIT {
                    expecting = None;
                }
                tokio::time::sleep(SAMPLES_POLL).await;
            };
            inner.check_mirrors(&run_c, &d, mirrors, samples, &downloader).await;
            drop(expecting);
        });
        run.lock().mirror_checks.push(AbortOnDrop(check));
    }

    async fn check_mirrors(
        &self,
        run: &Run,
        d: &Download,
        mirrors: Vec<String>,
        samples: Vec<Sample>,
        downloader: &SegmentedDownloader,
    ) {
        let total = d.total_bytes.unwrap_or(0);
        let samples = Arc::new(samples);
        let mut checks = tokio::task::JoinSet::new();
        for url in mirrors {
            let (client, link, options, samples) =
                (self.client(), d.url.clone(), d.options.clone(), Arc::clone(&samples));
            checks.spawn(async move {
                let check = check_same_file(&client, &link, &url, &options, total, &samples);
                let checked = tokio::time::timeout(MIRROR_CHECK, check)
                    .await
                    .unwrap_or_else(|_| Err("it answered too slowly".into()));
                (url, checked)
            });
        }
        while let Some(joined) = checks.join_next().await {
            let Ok((url, checked)) = joined else { continue };
            let (level, key, reason) = match checked {
                Ok(mut source) => {
                    source.max_connections = self.hosts.known_limit(source.served());
                    // Under the run's lock, so a source removed meanwhile isn't added.
                    let mut s = run.lock();
                    if self.repo.get(d.id).is_none_or(|now| !now.mirrors.contains(&url)) {
                        continue;
                    }
                    s.mirrors.push(url.clone());
                    downloader.add_source(source);
                    (LogLevel::Info, "log_mirror_added", String::new())
                }
                Err(reason) => (LogLevel::Warn, "log_mirror_rejected", reason),
            };
            self.log
                .say(level, LogCategory::Connection, Some(d), key, &[&url, &reason], None);
        }
    }

    /// Gives a running file download its new extra sources and takes the removed ones away, without stopping it. One
    /// that hasn't begun yet reads them when it does.
    pub fn change_mirrors(self: &Arc<Self>, run: &Arc<Run>, d: &Download, before: &[String]) {
        let Some(Active::File(downloader)) = run.active() else {
            return;
        };
        run.lock().mirrors.retain(|url| {
            let kept = d.mirrors.contains(url);
            if !kept {
                downloader.remove_source(url);
            }
            kept
        });
        let fresh = d.mirrors.iter().filter(|m| !before.contains(m)).cloned().collect();
        self.start_mirror_checks(run, d, fresh, &downloader);
    }

    fn file_spec(&self, d: &Download) -> DownloadSpec {
        let mut spec = DownloadSpec::new(d.url.clone(), d.total_bytes, d.resume_support);
        spec.options = d.options.clone();
        spec.etag.clone_from(&d.etag);
        spec.last_modified.clone_from(&d.last_modified);
        spec.connections = d.connections.clamp(1, 32);
        spec.max_connections = self.hosts.known_limit(d.request_url());
        spec.served_from = Some(d.request_url().to_owned());
        spec.file_name = Some(d.file_name.clone());
        if d.from_device() {
            // Every request then names its range, and small parts aren't worth a connection of their own.
            spec.bounded_chunk = Some(1 << 40);
            spec.min_split = 16 << 20;
            spec.max_retries = 3;
        }
        spec
    }

    /// What reads the file: the internet, or the device that offered it. `have` follows how much is here.
    fn reader(self: &Arc<Self>, d: &Download, have: &Arc<AtomicU64>) -> Result<HttpClient, DownloadError> {
        if !d.from_device() {
            return Ok(self.client());
        }
        let source = DeviceSource::of(self, d, Arc::clone(have));
        let source = source.ok_or_else(|| DownloadError::OfferEnded("ended".into()))?;
        Ok(self.client().with_source(Arc::new(source)))
    }

    fn file_options(&self, run: &Run, d: &Download, network: watch::Receiver<bool>) -> DownloaderOptions {
        let (shared, patience) = if d.from_device() {
            // The other device may hold back by a limit of its own, which looks like silence from here.
            let patience = Patience {
                among_others: Duration::from_secs(15),
                alone: Duration::from_secs(20),
            };
            (&self.local_receive, patience)
        } else {
            (&self.global_throttle, Patience::default())
        };
        DownloaderOptions {
            restart_if_not_resumable: self.settings().restart_non_resumable,
            throttles: vec![Arc::clone(&run.throttle), Arc::clone(shared)],
            network: Some(network),
            patience,
            ..DownloaderOptions::default()
        }
    }

    async fn run_file(self: &Arc<Self>, run: &Arc<Run>, d: Download, sink: Arc<dyn Sink>) -> Result<(), DownloadError> {
        let url = d.request_url().to_owned();
        let mut spec = self.file_spec(&d);
        if self.hosts.bounded(&url) {
            spec.bounded_chunk = Some(BOUNDED_CHUNK);
            self.log.say(
                LogLevel::Info,
                LogCategory::Connection,
                Some(&d),
                "log_bounded_ranges",
                &[&self.log.bytes(BOUNDED_CHUNK)],
                None,
            );
        }
        let (network, gate) = self.network_gate(run);
        let options = self.file_options(run, &d, network);
        let have = Arc::new(AtomicU64::new(d.downloaded_bytes));
        let client = self.reader(&d, &have)?;
        let hooks = {
            let (inner, run_c, item) = (Arc::clone(self), Arc::clone(run), d.clone());
            let (inner_e, item_e) = (Arc::clone(self), d.clone());
            Hooks {
                on_checkpoint: Box::new(move |segs: &[SegmentState]| {
                    let downloaded = segs.iter().map(SegmentState::downloaded).sum();
                    have.store(downloaded, Ordering::Relaxed);
                    let total = segs
                        .iter()
                        .map(|s| s.end)
                        .collect::<Option<Vec<u64>>>()
                        .and_then(|ends| ends.into_iter().max())
                        .map(|e| e + 1);
                    inner.repo.save_progress(
                        item.id,
                        downloaded,
                        Some(segments::encode_all(segs)),
                        total,
                        run_c.active_ms(),
                    );
                }),
                on_event: Box::new(move |e: &EngineEvent| inner_e.on_engine_event(&item_e, e)),
            }
        };
        let initial = d.progress_state.as_deref().map_or_default(segments::decode_all);
        let downloader = Arc::new(SegmentedDownloader::new(client, spec, &initial, sink, options, hooks));
        self.log.say(
            LogLevel::Info,
            LogCategory::Connection,
            Some(&d),
            "log_connections",
            &[&downloader.planned_connections()],
            None,
        );
        run.begin(&d.url, Active::File(Arc::clone(&downloader)));
        run.lock().mirrors.clear();
        let _checks = EndMirrorChecks(Arc::clone(run));
        if let Some(now) = self.repo.get(d.id) {
            downloader.set_connections(now.connections);
            self.start_mirror_checks(run, &d, now.mirrors, &downloader);
        }
        self.set_status(&d, Status::Downloading);
        let ticker = self.live_ticker(run);
        if let Err(e) = downloader.run().await {
            self.publish_live(run);
            run.lock().active = None;
            return Err(e);
        }
        drop(ticker);
        self.publish_live(run);
        drop(gate);
        run.end_session();
        let total = downloader
            .total_bytes()
            .unwrap_or_else(|| downloader.downloaded_bytes());
        run.lock().active = None;
        drop(downloader);
        let total = if d.output.needs_processing() {
            let tracker = Arc::new(MergeTracker::new(vec![MergeStage::Muxing], 0, 0));
            run.lock().merge = Some(Arc::clone(&tracker));
            self.set_status(&d, Status::Merging);
            let ticker = self.live_ticker(run);
            let size = self.process_file(&d, total, &tracker).await?;
            drop(ticker);
            size
        } else {
            total
        };
        self.finish(run, d, total).await
    }

    /// Verifies the checksum when one is given and moves the file to its final name.
    pub async fn finish(&self, run: &Run, started: Download, total: u64) -> Result<(), DownloadError> {
        let active = run.end_session();
        let Some(d) = self.repo.update(started.id, |d| {
            d.total_bytes = Some(total);
            d.downloaded_bytes = total;
            d.active_ms = active;
        }) else {
            return Ok(());
        };
        let part = d.part_ref.clone().unwrap_or_default();
        let expected = d
            .checksum
            .as_ref()
            .filter(|c| !c.expected.trim().is_empty())
            .map(|c| (c.kind, c.expected.clone()));
        let mut actual = None;
        if let Some((kind, _)) = &expected {
            self.set_status(&d, Status::Verifying);
            let (storage, target, file, kind) = (Arc::clone(&self.storage), d.storage.clone(), part.clone(), *kind);
            let hex = tokio::task::spawn_blocking(move || compute(storage.open_input(&target, &file)?, kind))
                .await
                .map_err(|e| DownloadError::Unknown(e.to_string()))?
                .map_err(|e| storage_error(&e))?;
            actual = Some(hex);
        }
        let done = self
            .storage
            .finish(&d.storage, &part, &d.file_name, self.conflict_policy(&d))
            .map_err(|e| storage_error(&e))?;
        let mismatch = matches!((&expected, &actual), (Some((_, e)), Some(a)) if !checksum::matches(e, a));
        let Some(completed) = self.repo.update(d.id, |d| {
            d.status = Status::Completed;
            d.file_name.clone_from(&done.name);
            d.file_ref = Some(done.file_ref.clone());
            d.part_ref = None;
            if let (Some(c), Some(a)) = (&mut d.checksum, &actual) {
                c.actual = Some(a.clone());
            }
            d.failure = mismatch.then_some(Failure {
                kind: ErrorKind::ChecksumMismatch,
                message: None,
            });
            d.finished_at = Some(now_ms());
        }) else {
            return Ok(());
        };
        let seconds = (active / 1000).max(1);
        self.log.say(
            LogLevel::Info,
            LogCategory::Queue,
            Some(&completed),
            "log_completed",
            &[
                &self.log.bytes(total),
                &self.log.duration(seconds),
                &self.log.bytes(total / seconds),
            ],
            None,
        );
        if let (Some((kind, _)), Some(a)) = (&expected, &actual) {
            let (level, key) = if mismatch {
                (LogLevel::Error, "log_checksum_bad")
            } else {
                (LogLevel::Info, "log_checksum_ok")
            };
            self.log
                .say(level, LogCategory::Storage, Some(&completed), key, &[kind], Some(a));
        }
        self.stats.file_finished(&completed, completed.category(), true);
        self.notifier.completed(&completed);
        Ok(())
    }

    #[allow(clippy::too_many_lines)]
    pub fn on_engine_event(&self, d: &Download, e: &EngineEvent) {
        let log = &self.log;
        let secs = |t: &Duration| log.duration(t.as_secs());
        let is_stream = matches!(d.mime_type.as_deref(), Some(m) if m == hls::MIME || m == dash::MIME);
        match e {
            EngineEvent::ConnectionOpened { segment, code } => {
                log.say(
                    LogLevel::Debug,
                    LogCategory::Connection,
                    Some(d),
                    "log_conn_opened",
                    &[&log.bytes(*segment), code],
                    None,
                );
            }
            EngineEvent::SegmentSplit { new_segment, .. } => {
                log.say(
                    LogLevel::Debug,
                    LogCategory::Connection,
                    Some(d),
                    "log_split",
                    &[&log.bytes(*new_segment)],
                    None,
                );
            }
            EngineEvent::ConnectionRefused { message, retry_in, .. } => {
                log.say(
                    LogLevel::Warn,
                    LogCategory::Connection,
                    Some(d),
                    "log_refused",
                    &[&secs(retry_in)],
                    Some(message),
                );
            }
            EngineEvent::ServerLimit { host, limit } => {
                log.say(
                    LogLevel::Warn,
                    LogCategory::Connection,
                    Some(d),
                    "log_server_limit",
                    &[limit],
                    Some(host),
                );
                // With another download on the server, the limit seen here is only this one's share.
                let shared = self.repo.any(|o| {
                    o.id != d.id && o.status.is_running() && host_of(o.request_url()).as_deref() == Some(host.as_str())
                });
                if !is_stream && !shared {
                    self.hosts
                        .remember_host_limit(host, u16::try_from(*limit).unwrap_or(u16::MAX));
                }
            }
            EngineEvent::LimitRaised { host, limit, lifted } => {
                log.say(
                    LogLevel::Info,
                    LogCategory::Connection,
                    Some(d),
                    "log_limit_raised",
                    &[limit],
                    Some(host),
                );
                let limit = u16::try_from(*limit).unwrap_or(u16::MAX);
                self.hosts.raise_host_limit(host, (!lifted).then_some(limit));
            }
            EngineEvent::RangeThrottled {
                plain_rate,
                ranged_rate,
            } => {
                let (ranged, plain) = (log.bytes(*ranged_rate), log.bytes(*plain_rate));
                log.say(
                    LogLevel::Warn,
                    LogCategory::Connection,
                    Some(d),
                    "log_range_throttled",
                    &[&ranged, &plain],
                    None,
                );
                self.hosts.remember_limit(d.request_url(), 1);
            }
            EngineEvent::ChunkShrunk(size) => {
                log.say(
                    LogLevel::Info,
                    LogCategory::Connection,
                    Some(d),
                    "log_chunk_shrunk",
                    &[&log.bytes(*size)],
                    None,
                );
            }
            EngineEvent::SegmentRetry {
                message,
                attempt,
                max_attempts,
                ..
            } => {
                log.say(
                    LogLevel::Warn,
                    LogCategory::Connection,
                    Some(d),
                    "log_segment_retry",
                    &[attempt, max_attempts],
                    Some(message),
                );
            }
            EngineEvent::SlowPartMoved { rate } => {
                log.say(
                    LogLevel::Info,
                    LogCategory::Connection,
                    Some(d),
                    "log_slow_part_moved",
                    &[&log.bytes(*rate)],
                    None,
                );
            }
            EngineEvent::RestartingFromZero => {
                log.say(
                    LogLevel::Warn,
                    LogCategory::Connection,
                    Some(d),
                    "log_restart_zero",
                    &[],
                    None,
                );
            }
            EngineEvent::RequestLimit {
                interval,
                connections,
                retry_in,
                message,
            } => {
                let interval = log.seconds(u64::try_from(interval.as_millis()).unwrap_or(u64::MAX));
                log.say(
                    LogLevel::Warn,
                    LogCategory::Connection,
                    Some(d),
                    "log_request_limit",
                    &[&interval, connections, &secs(retry_in)],
                    Some(message),
                );
            }
            EngineEvent::MirrorLimited {
                host,
                retry_in,
                free,
                message,
            } => {
                let detail = format!("Unrestricted mirrors: {}\n{message}", free.join(", "));
                log.say(
                    LogLevel::Warn,
                    LogCategory::Connection,
                    Some(d),
                    "log_mirror_limited",
                    &[host, &secs(retry_in), &free.len()],
                    Some(&detail),
                );
            }
            EngineEvent::MirrorRecovered { host } => {
                log.say(
                    LogLevel::Info,
                    LogCategory::Connection,
                    Some(d),
                    "log_mirror_recovered",
                    &[host],
                    None,
                );
            }
            EngineEvent::SegmentsSkipped { count, seconds } => {
                log.say(
                    LogLevel::Warn,
                    LogCategory::Http,
                    Some(d),
                    "log_stream_skipped",
                    &[count, &log.duration(*seconds)],
                    None,
                );
            }
            EngineEvent::SourceDropped { host, reason, rest } => {
                let rest = rest.as_ref().map(secs);
                let (key, args): (_, Vec<&dyn std::fmt::Display>) = match &rest {
                    Some(rest) => ("log_source_rests", vec![host, rest]),
                    None => ("log_source_dropped", vec![host]),
                };
                log.say(
                    LogLevel::Warn,
                    LogCategory::Connection,
                    Some(d),
                    key,
                    &args,
                    Some(reason),
                );
            }
            EngineEvent::LinkRefreshed { host } => {
                log.say(
                    LogLevel::Info,
                    LogCategory::Queue,
                    Some(d),
                    "log_link_refreshed",
                    &[],
                    Some(host),
                );
            }
            EngineEvent::CheckpointFailed(message) => {
                log.say(
                    LogLevel::Warn,
                    LogCategory::Storage,
                    Some(d),
                    "log_checkpoint_failed",
                    &[],
                    Some(message),
                );
            }
        }
    }

    /// Refreshes the running download's live figures; also adds its traffic to the statistics, except a torrent's.
    pub fn publish_live(&self, run: &Run) {
        let Some(active) = run.active() else {
            self.publish_merge(run);
            return;
        };
        let downloaded = active.downloaded();
        let moved = active.moved();
        let total = active.total();
        let infos = active.infos();
        let connections = active.connections();
        let server_limit = active.server_limit();
        let range_throttled = active.range_throttled();
        let joining = match &active {
            Active::Stream(s) => Some(
                s.downloaders
                    .iter()
                    .map(|d| d.merge_progress())
                    .fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1)),
            ),
            Active::File(_) | Active::Zip(_) | Active::Live(_) => None,
            #[cfg(feature = "torrent")]
            Active::Torrent(_) => None,
        };
        let recording_ms = match &active {
            Active::Live(l) => Some(l.millis()),
            _ => None,
        };
        let now = u64::try_from(now_ms()).unwrap_or(0);
        let mut s = run.lock();
        let speed = s.meter.sample(downloaded, now);
        let delta = moved.saturating_sub(s.last_moved);
        s.last_moved = moved;
        let url = s.url.clone();
        s.history.push_back(speed);
        while s.history.len() > HISTORY {
            s.history.pop_front();
        }
        let history: Vec<u64> = s.history.iter().copied().collect();
        let threads = thread_stats(&infos, &mut s.thread_meters, now);
        let sources = match &active {
            Active::File(f) => source_stats(&f.sources(), &mut s.source_meters, now),
            _ => Vec::new(),
        };
        let (stream_connections, track_parts) = match &active {
            Active::Stream(st) => (
                stream_connections(&st.downloaders, &mut s.connection_meters, now),
                track_parts(&st.downloaders),
            ),
            _ => (Vec::new(), Vec::new()),
        };
        let merge = s.merge.clone();
        if let (Some(m), Some((done, all))) = (&merge, joining)
            && m.stage() == MergeStage::Joining
        {
            m.set(done, all);
        }
        // Slowdowns we cause ourselves (a speed limit, a server ban, waiting for a connection) don't count.
        let excluded = merge.is_some()
            || active.counted_by_engine()
            || run.throttle.rate() > 0
            || self.global_throttle.rate() > 0
            || infos.iter().any(|(_, i)| i.last_error.is_some());
        let slowdown = s.slowdown.sample(speed, now, excluded);
        drop(s);
        if !active.counted_by_engine() {
            self.stats.add_bytes(&url, delta, speed);
        }
        if let Some(slow) = slowdown {
            self.log_slowdown(run, &active, slow.peak, slow.current);
        }
        let live = LiveStats {
            downloaded,
            total,
            speed,
            eta: total.and_then(|t| saganak_engine::eta_seconds(Some(t.saturating_sub(downloaded)), speed)),
            connections,
            segments: threads.iter().map(|t| t.segment).collect(),
            history,
            threads,
            server_limit,
            range_throttled,
            merge: merge.map(|m| m.snapshot()),
            recording_ms,
            active_ms: run.active_ms(),
            stream_connections,
            track_parts,
            sources,
        };
        self.live.send_modify(|map| {
            map.insert(run.id, live);
        });
    }

    /// After the transfer, while the parts are muxed, converted or saved, only the merge's figures change.
    fn publish_merge(&self, run: &Run) {
        let Some(merge) = run.lock().merge.clone() else { return };
        let snapshot = merge.snapshot();
        self.live.send_modify(|map| {
            map.entry(run.id).or_default().merge = Some(snapshot);
        });
    }

    /// Logs a speed drop, with its cause when the stream's state reveals it.
    #[allow(clippy::cast_precision_loss)]
    fn slowdown_detail(
        &self,
        tracks: &StreamTracks,
        states: &[saganak_stream::Diagnosis],
        mirrors: &std::collections::BTreeMap<String, Duration>,
        interval: u64,
    ) -> String {
        let log = &self.log;
        let names = tracks.stream.tracks().enumerate().map(|(i, t)| {
            if i == 0 {
                "Video".to_owned()
            } else {
                format!("Audio ({})", t.name.as_deref().unwrap_or("?"))
            }
        });
        let mut lines: Vec<String> = states
            .iter()
            .zip(names)
            .map(|(s, n)| {
                format!(
                    "{n}: {} segments left · average segment {} · {} connections",
                    s.remaining,
                    log.bytes(s.average_segment),
                    s.active
                )
            })
            .collect();
        if mirrors.len() > 1 {
            let list: Vec<String> = mirrors
                .iter()
                .map(|(h, w)| {
                    if w.is_zero() {
                        h.clone()
                    } else {
                        format!("{h} (banned, {})", log.duration(w.as_secs()))
                    }
                })
                .collect();
            lines.push(format!("Mirrors: {}", list.join(", ")));
        }
        if interval > 0 {
            lines.push(format!("At least {:.1} s between requests", interval as f64 / 1000.0));
        }
        lines.join("\n")
    }

    #[allow(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss
    )]
    fn log_slowdown(&self, run: &Run, active: &Active, peak: u64, current: u64) {
        let d = self.repo.get(run.id);
        let log = &self.log;
        let (p, c) = (log.bytes(peak), log.bytes(current));
        let Active::Stream(tracks) = active else {
            log.say(
                LogLevel::Warn,
                LogCategory::Connection,
                d.as_ref(),
                "log_slowdown",
                &[&p, &c],
                None,
            );
            return;
        };
        let states: Vec<_> = tracks.downloaders.iter().map(|d| d.diagnosis()).collect();
        let mut mirrors: std::collections::BTreeMap<String, Duration> = std::collections::BTreeMap::new();
        for (host, wait) in states.iter().flat_map(|s| s.mirrors.iter().cloned()) {
            let entry = mirrors.entry(host).or_default();
            *entry = (*entry).max(wait);
        }
        let banned = mirrors.values().filter(|w| !w.is_zero()).count();
        let interval = states.iter().map(|s| s.interval_ms).max().unwrap_or(0);
        let detail = self.slowdown_detail(tracks, &states, &mirrors, interval);
        let left: Vec<usize> = states
            .iter()
            .enumerate()
            .filter(|(_, s)| s.remaining > 0)
            .map(|(i, _)| i)
            .collect();
        let small_only = !left.is_empty()
            && !left.contains(&0)
            && left
                .iter()
                .all(|i| (1..512 * 1024).contains(&states[*i].average_segment));
        if small_only {
            let remaining: usize = left.iter().map(|i| states[*i].remaining).sum();
            let average = left.iter().map(|i| states[*i].average_segment).sum::<u64>() / left.len() as u64;
            log.say(
                LogLevel::Info,
                LogCategory::Connection,
                d.as_ref(),
                "log_slowdown_small_parts",
                &[&p, &c, &remaining, &log.bytes(average)],
                Some(&detail),
            );
        } else if banned > 0 && banned < mirrors.len() {
            let free = mirrors.len() - banned;
            log.say(
                LogLevel::Warn,
                LogCategory::Connection,
                d.as_ref(),
                "log_slowdown_mirrors",
                &[&p, &c, &banned, &free],
                Some(&detail),
            );
        } else if interval >= 500 {
            log.say(
                LogLevel::Warn,
                LogCategory::Connection,
                d.as_ref(),
                "log_slowdown_interval",
                &[&p, &c, &log.seconds(interval)],
                Some(&detail),
            );
        } else {
            log.say(
                LogLevel::Warn,
                LogCategory::Connection,
                d.as_ref(),
                "log_slowdown",
                &[&p, &c],
                Some(&detail),
            );
        }
    }
}

fn track_parts(downloaders: &[Arc<StreamDownloader>]) -> Vec<TrackParts> {
    downloaders
        .iter()
        .map(|d| TrackParts {
            done: d.segments_done(),
            segments: d.segment_count(),
        })
        .collect()
}

/// A connection that got no data for this long is shown as connecting again.
const QUIET: Duration = Duration::from_secs(2);

fn stream_connections(
    downloaders: &[Arc<StreamDownloader>],
    meters: &mut HashMap<u64, SpeedMeter>,
    now: u64,
) -> Vec<ConnectionStats> {
    let Some(first) = downloaders.first() else {
        return Vec::new();
    };
    let counts: Vec<usize> = downloaders.iter().map(|d| d.segment_count()).collect();
    let slots = first.pool().snapshot();
    meters.retain(|k, _| *k < slots.len() as u64);
    slots
        .into_iter()
        .enumerate()
        .map(|(id, s)| {
            let sampled = meters.entry(id as u64).or_default().sample(s.bytes, now);
            let state = if !s.busy {
                ThreadState::Idle
            } else if s.last_data.is_some_and(|t| t.elapsed() < QUIET) {
                ThreadState::Receiving
            } else {
                ThreadState::Connecting
            };
            ConnectionStats {
                state,
                track: s.track,
                segment: s.segment,
                segments: counts.get(s.track).copied().unwrap_or(0),
                received: s.received,
                expected: s.expected,
                speed: if state == ThreadState::Receiving { sampled } else { 0 },
                parts: s.parts,
            }
        })
        .collect()
}

fn thread_stats(infos: &[(u64, SegmentInfo)], meters: &mut HashMap<u64, SpeedMeter>, now: u64) -> Vec<ThreadStats> {
    let keys: std::collections::HashSet<u64> = infos.iter().map(|(k, _)| *k).collect();
    meters.retain(|k, _| keys.contains(k));
    infos
        .iter()
        .map(|(key, info)| {
            let state = thread_state(info);
            let sampled = meters.entry(*key).or_default().sample(info.state.downloaded(), now);
            ThreadStats {
                segment: info.state,
                speed: if state == ThreadState::Receiving { sampled } else { 0 },
                state,
                error: info.last_error.clone(),
                retry_at: info.retry_at,
                worker: info.worker,
                source: info.source,
            }
        })
        .collect()
}

/// The addresses a file comes from, the link first, with the speed each reaches.
fn source_stats(infos: &[SourceInfo], meters: &mut Vec<SpeedMeter>, now: u64) -> Vec<SourceStats> {
    meters.resize_with(infos.len(), SpeedMeter::default);
    infos
        .iter()
        .zip(meters)
        .map(|(i, meter)| SourceStats {
            url: i.url.clone(),
            host: i.host.clone(),
            connections: i.receiving,
            downloaded: i.delivered,
            speed: meter.sample(i.delivered, now),
            limit: i.limit,
            unused: i.dropped,
            removed: i.removed,
            error: i.last_error.clone(),
        })
        .collect()
}

fn thread_state(info: &saganak_engine::SegmentInfo) -> ThreadState {
    if info.state.is_done() {
        ThreadState::Done
    } else if info.connected {
        ThreadState::Receiving
    } else if info.active && info.last_error.is_none() {
        ThreadState::Connecting
    } else if info.last_error.is_some() {
        ThreadState::Refused
    } else {
        ThreadState::Idle
    }
}
