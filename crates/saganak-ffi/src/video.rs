//! Video pages read with yt-dlp, and the state of yt-dlp itself, for the Android add sheet and settings.

use std::cell::Cell;
use std::sync::Arc;
use std::time::{Duration, Instant};

use saganak_domain::request::PageSource;
use saganak_service::video_offer::{choices, error_text, helper_error_text};
use saganak_service::{HelperError, HelperKind};
use saganak_ytdlp::{LiveStatus, Page, Playlist, VideoInfo};

use crate::{Core, CoreError};

/// The quality to fetch from a video page; an empty `video` lets the download pick by `height` when it starts
/// (a list entry), with `vcodec` "audio" for sound alone.
#[derive(Clone, Debug, uniffi::Record)]
pub struct FfiPageSource {
    pub video: String,
    pub audio: Vec<String>,
    pub subtitles: Vec<String>,
    pub height: Option<u32>,
    pub vcodec: Option<String>,
}

impl From<PageSource> for FfiPageSource {
    fn from(p: PageSource) -> Self {
        Self {
            video: p.video,
            audio: p.audio,
            subtitles: p.subtitles,
            height: p.height,
            vcodec: p.vcodec,
        }
    }
}

impl From<FfiPageSource> for PageSource {
    fn from(p: FfiPageSource) -> Self {
        Self {
            video: p.video,
            audio: p.audio,
            subtitles: p.subtitles,
            height: p.height,
            vcodec: p.vcodec,
        }
    }
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct FfiVideoQuality {
    /// "Recommended · 1080p · VP9 · Opus 160 kbps · 245 MB".
    pub label: String,
    pub ext: String,
    /// -1 when unknown.
    pub size: i64,
    pub source: FfiPageSource,
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct FfiVideoSubtitle {
    pub language: String,
    pub name: String,
    pub automatic: bool,
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct FfiListEntry {
    pub id: String,
    pub url: String,
    pub title: String,
    /// Seconds; 0 when unknown.
    pub duration: i64,
    pub channel: Option<String>,
    pub available: bool,
}

/// A video (`kind` "video", with qualities and subtitles) or a playlist or channel (`kind` "list", with entries).
#[derive(Clone, Debug, uniffi::Record)]
pub struct FfiVideoPage {
    pub kind: String,
    pub title: String,
    pub channel: Option<String>,
    /// Seconds; 0 when unknown.
    pub duration: i64,
    pub live: bool,
    pub chapters: u32,
    pub qualities: Vec<FfiVideoQuality>,
    pub subtitles: Vec<FfiVideoSubtitle>,
    pub entries: Vec<FfiListEntry>,
    /// How many videos the list holds, which may be more than `entries`.
    pub count: i64,
}

#[allow(clippy::cast_possible_truncation)]
pub(crate) fn seconds(d: Option<f64>) -> i64 {
    d.filter(|d| *d > 0.0).map_or(0, |d| d.round() as i64)
}

pub(crate) fn video_page(info: &VideoInfo, service: &saganak_service::DownloadService) -> FfiVideoPage {
    let qualities = choices(info, &service.video_preference(false), &saganak_i18n::texts())
        .into_iter()
        .map(|c| FfiVideoQuality {
            label: c.label,
            ext: c.ext,
            size: c.size.and_then(|s| i64::try_from(s).ok()).unwrap_or(-1),
            source: c.source.into(),
        })
        .collect();
    let subtitles = info
        .subtitles
        .iter()
        .map(|t| FfiVideoSubtitle {
            language: t.language.clone(),
            name: t.name.clone().unwrap_or_else(|| t.language.clone()),
            automatic: t.automatic,
        })
        .collect();
    FfiVideoPage {
        kind: "video".into(),
        title: info.title.clone(),
        channel: info.channel.clone(),
        duration: seconds(info.duration),
        live: info.live == LiveStatus::Live,
        chapters: u32::try_from(info.chapters.len()).unwrap_or(u32::MAX),
        qualities,
        subtitles,
        entries: Vec::new(),
        count: 1,
    }
}

fn list_page(list: &Playlist) -> FfiVideoPage {
    FfiVideoPage {
        kind: "list".into(),
        title: list.title.clone(),
        channel: list.channel.clone(),
        duration: 0,
        live: false,
        chapters: 0,
        qualities: Vec::new(),
        subtitles: Vec::new(),
        entries: list
            .entries
            .iter()
            .map(|e| FfiListEntry {
                id: e.id.clone(),
                url: e.url.clone(),
                title: e.title.clone().unwrap_or_else(|| e.id.clone()),
                duration: seconds(e.duration),
                channel: e.channel.clone(),
                available: e.available,
            })
            .collect(),
        count: list
            .count
            .and_then(|c| i64::try_from(c).ok())
            .unwrap_or(i64::try_from(list.entries.len()).unwrap_or(i64::MAX)),
    }
}

/// The state of yt-dlp for the settings page.
#[derive(Clone, Debug, uniffi::Record)]
pub struct FfiHelperStatus {
    pub installed: bool,
    /// Sağanak's own copy, which it can update.
    pub own: bool,
    pub version: Option<String>,
    /// STABLE, NIGHTLY or MASTER.
    pub channel: Option<String>,
    pub pinned: Option<String>,
    pub latest: Option<String>,
    /// Milliseconds since 1970; 0 when never checked.
    pub checked_at: i64,
    pub previous: Option<String>,
    pub disk_bytes: u64,
    /// Whether this build can run yt-dlp on this device.
    pub supported: bool,
    /// The connection in use is metered.
    pub metered: bool,
}

/// Told how far a download the app makes for itself is; implemented in Kotlin.
#[uniffi::export(with_foreign)]
pub trait InstallProgress: Send + Sync {
    /// Bytes; `total` is 0 while unknown. Both are equal once the file is in and being checked.
    fn progress(&self, done: u64, total: u64);
}

const PROGRESS_EVERY: Duration = Duration::from_millis(100);

/// Passes on the first report, the last one and those a while after the one before.
pub(crate) fn throttled(progress: Arc<dyn InstallProgress>) -> impl Fn(u64, u64) + Send {
    let told: Cell<Option<Instant>> = Cell::new(None);
    move |done, total| {
        if done == total || told.get().is_none_or(|at| at.elapsed() >= PROGRESS_EVERY) {
            told.set(Some(Instant::now()));
            progress.progress(done, total);
        }
    }
}

#[uniffi::export]
pub fn is_video_site(url: String) -> bool {
    saganak_ytdlp::is_video_site(&url)
}

#[uniffi::export]
pub fn is_list_url(url: String) -> bool {
    saganak_ytdlp::is_list_url(&url)
}

#[uniffi::export(async_runtime = "tokio")]
impl Core {
    /// Reads a video page (or, with `playlist`, a playlist or channel) with yt-dlp.
    pub async fn video_page(&self, url: String, playlist: bool) -> Result<FfiVideoPage, CoreError> {
        let page = self
            .service
            .probe_page(&url, playlist)
            .await
            .map_err(|e| CoreError::Failed {
                reason: error_text(&e, &saganak_i18n::texts()),
            })?;
        Ok(match page {
            Page::Video(info) => video_page(&info, &self.service),
            Page::Playlist(list) => list_page(&list),
        })
    }

    pub async fn ytdlp_status(&self) -> FfiHelperStatus {
        let s = self.service.ytdlp_status().await;
        FfiHelperStatus {
            installed: s.found.is_some(),
            own: s
                .found
                .as_ref()
                .is_some_and(|f| f.source == saganak_helpers::Source::Own),
            version: s.version,
            channel: s.channel.map(|c| format!("{c:?}").to_uppercase()),
            pinned: s.pinned,
            latest: s.latest,
            checked_at: s.checked_at.unwrap_or(0),
            previous: s.previous,
            disk_bytes: s.disk_bytes,
            supported: s.kind != HelperKind::Unsupported,
            metered: s.metered,
        }
    }

    /// Installs or updates Sağanak's own yt-dlp from the chosen channel; the version installed. Fails with a reason
    /// on devices yt-dlp has no build for.
    pub async fn install_ytdlp(&self, progress: Arc<dyn InstallProgress>) -> Result<Option<String>, CoreError> {
        let channel = self.service.settings().ytdlp_channel;
        self.service
            .install_ytdlp_from(channel, None, true, throttled(progress))
            .await
            .map_err(|e| helper_error(&e))?;
        Ok(self.service.ytdlp_status().await.version)
    }

    /// Looks for a newer yt-dlp now; the newest version of the chosen channel.
    pub async fn check_ytdlp(&self) -> Result<Option<String>, CoreError> {
        self.service.check_ytdlp().await.map_err(|e| helper_error(&e))
    }

    pub fn uninstall_ytdlp(&self) -> Result<(), CoreError> {
        let _guard = self.rt.enter();
        self.service
            .uninstall_helper(saganak_helpers::Helper::YtDlp)
            .map_err(|e| helper_error(&e))
    }
}

fn helper_error(e: &HelperError) -> CoreError {
    CoreError::Failed {
        reason: helper_error_text(e, &saganak_i18n::texts()),
    }
}
