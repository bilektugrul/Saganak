//! The plain records Kotlin sees, and their conversions. Enums cross as their stored names ("QUEUED"), which are
//! also the Kotlin enum names; numbers cross as `i64`, Kotlin's `Long`.

use std::collections::{BTreeSet, HashMap};
use std::str::FromStr;

use saganak_domain::checksum::{Checksum, ChecksumType};
use saganak_domain::download::{
    Download, DownloadId, ErrorKind, Failure, NetworkChoice, ResumeSupport, Status, StorageKind, StorageTarget,
};
use saganak_domain::network::{NetType, NetworkRule};
use saganak_domain::output::{ChapterMode, Clip, Container, OutputSpec};
use saganak_domain::request::{RequestOptions, StreamChoice, Subtitle};
use saganak_domain::segments::SegmentState;
use saganak_service::{ConnectionStats, LiveStats, MergeProgress, SourceStats, StreamTrackView, ThreadStats};

pub(crate) fn int(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

pub(crate) fn uint(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

fn parse<T: FromStr>(text: &str, fallback: T) -> T {
    text.parse().unwrap_or(fallback)
}

/// What was learned about one server. `interval_ms` 0 when it set no pace, `banned_until` 0 when it isn't banning
/// (epoch milliseconds otherwise), `connections` 0 when no limit is known.
#[derive(Clone, Debug, uniffi::Record)]
pub struct FfiServerRecord {
    pub host: String,
    pub connections: u32,
    pub interval_ms: u64,
    pub banned_until: i64,
    pub bounded: bool,
}

impl From<saganak_service::ServerRecord> for FfiServerRecord {
    fn from(r: saganak_service::ServerRecord) -> Self {
        let now = jiff::Timestamp::now().as_millisecond();
        Self {
            host: r.host,
            connections: u32::from(r.connections.or(r.rate.map(|l| l.concurrent)).unwrap_or(0)),
            interval_ms: r.rate.map_or(0, |l| l.interval_ms),
            banned_until: r.rate.map(|l| l.banned_until).filter(|t| *t > now).unwrap_or(0),
            bounded: r.bounded,
        }
    }
}

#[derive(Clone, Debug, Default, uniffi::Record)]
pub struct FfiRequestOptions {
    pub user_agent: Option<String>,
    pub referer: Option<String>,
    pub cookies: Option<String>,
    pub basic_auth: Option<String>,
    pub headers: HashMap<String, String>,
}

impl From<RequestOptions> for FfiRequestOptions {
    fn from(o: RequestOptions) -> Self {
        Self {
            user_agent: o.user_agent,
            referer: o.referer,
            cookies: o.cookies,
            basic_auth: o.basic_auth,
            headers: o.headers.into_iter().collect(),
        }
    }
}

impl From<FfiRequestOptions> for RequestOptions {
    fn from(o: FfiRequestOptions) -> Self {
        Self {
            user_agent: o.user_agent,
            referer: o.referer,
            cookies: o.cookies,
            basic_auth: o.basic_auth,
            headers: o.headers.into_iter().collect(),
            browser_tls: false,
        }
    }
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct FfiSubtitle {
    pub url: String,
    pub label: Option<String>,
    pub language: Option<String>,
    pub is_default: bool,
}

impl From<Subtitle> for FfiSubtitle {
    fn from(s: Subtitle) -> Self {
        Self {
            url: s.url,
            label: s.label,
            language: s.language,
            is_default: s.is_default,
        }
    }
}

impl From<FfiSubtitle> for Subtitle {
    fn from(s: FfiSubtitle) -> Self {
        Self {
            url: s.url,
            label: s.label,
            language: s.language,
            is_default: s.is_default,
        }
    }
}

impl From<saganak_stream::Subtitle> for FfiSubtitle {
    fn from(s: saganak_stream::Subtitle) -> Self {
        Self {
            url: s.url,
            label: s.label,
            language: s.language,
            is_default: s.is_default,
        }
    }
}

#[derive(Clone, Debug, Default, uniffi::Record)]
pub struct FfiStreamChoice {
    pub video: Option<String>,
    pub video_bandwidth: i64,
    pub audio: Option<Vec<String>>,
    pub subtitles: Vec<FfiSubtitle>,
}

impl From<StreamChoice> for FfiStreamChoice {
    fn from(c: StreamChoice) -> Self {
        Self {
            video: c.video,
            video_bandwidth: int(c.video_bandwidth),
            audio: c.audio,
            subtitles: c.subtitles.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<FfiStreamChoice> for StreamChoice {
    fn from(c: FfiStreamChoice) -> Self {
        Self {
            video: c.video,
            video_bandwidth: uint(c.video_bandwidth),
            audio: c.audio,
            subtitles: c.subtitles.into_iter().map(Into::into).collect(),
        }
    }
}

/// How the file comes out: container (`"MP4"`, …; none keeps the source's), a part in milliseconds, subtitles
/// beside the file, chapters left out, a cover picture.
#[derive(Clone, Debug, Default, uniffi::Record)]
pub struct FfiOutput {
    pub container: Option<String>,
    pub audio_bitrate: Option<u32>,
    pub clip_start_ms: Option<u64>,
    pub clip_end_ms: Option<u64>,
    pub precise: bool,
    pub separate_subtitles: bool,
    pub drop_chapters: bool,
    pub cover_url: Option<String>,
}

impl From<&OutputSpec> for FfiOutput {
    fn from(o: &OutputSpec) -> Self {
        Self {
            container: o.container.map(|c| c.as_str().to_owned()),
            audio_bitrate: o.audio_bitrate,
            clip_start_ms: o.clip.map(|c| c.start_ms),
            clip_end_ms: o.clip.map(|c| c.end_ms),
            precise: o.clip.is_some_and(|c| c.precise),
            separate_subtitles: o.separate_subtitles,
            drop_chapters: o.chapters == ChapterMode::Drop,
            cover_url: o.cover_url.clone(),
        }
    }
}

impl From<FfiOutput> for OutputSpec {
    fn from(o: FfiOutput) -> Self {
        Self {
            container: o.container.as_deref().and_then(|c| Container::from_str(c).ok()),
            audio_bitrate: o.audio_bitrate,
            clip: match (o.clip_start_ms, o.clip_end_ms) {
                (start, Some(end)) if end > start.unwrap_or(0) => Some(Clip {
                    start_ms: start.unwrap_or(0),
                    end_ms: end,
                    precise: o.precise,
                }),
                _ => None,
            },
            separate_subtitles: o.separate_subtitles,
            chapters: if o.drop_chapters {
                ChapterMode::Drop
            } else {
                ChapterMode::Keep
            },
            cover_url: o.cover_url,
        }
    }
}

/// A download, field for field as the Kotlin interface shows it.
#[derive(Clone, Debug, uniffi::Record)]
pub struct FfiDownload {
    pub id: i64,
    pub url: String,
    pub final_url: Option<String>,
    pub file_name: String,
    pub user_named: bool,
    pub mime_type: Option<String>,
    /// -1 when unknown.
    pub total_bytes: i64,
    pub downloaded_bytes: i64,
    pub status: String,
    pub resume_support: String,
    pub probed: bool,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub connections: i32,
    pub speed_limit: i64,
    pub avoid_metered: bool,
    /// Counts only with `allowed_networks`.
    pub avoid_public: bool,
    /// The download's own connection types; `None` follows the settings.
    pub allowed_networks: Option<Vec<String>>,
    pub stream: Option<FfiStreamChoice>,
    pub storage_kind: String,
    pub dir_ref: Option<String>,
    pub sub_dir: Option<String>,
    pub category_subfolder: bool,
    pub own_folder: bool,
    pub part_ref: Option<String>,
    pub file_ref: Option<String>,
    pub progress_state: Option<String>,
    pub options: FfiRequestOptions,
    pub checksum_type: Option<String>,
    pub checksum_expected: Option<String>,
    pub checksum_actual: Option<String>,
    pub error_kind: Option<String>,
    pub error_message: Option<String>,
    /// 0 when not scheduled.
    pub scheduled_at: i64,
    pub created_at: i64,
    /// 0 while unfinished.
    pub finished_at: i64,
    /// 0 unless it is in Deleted.
    pub deleted_at: i64,
    pub active_ms: i64,
    pub mirrors: Vec<String>,
    pub queue: Option<String>,
    pub torrent: Option<crate::torrent_records::FfiTorrentSummary>,
    pub output: FfiOutput,
    pub zip_pick: Vec<String>,
    /// For a download made from a video page: the quality to fetch when it starts.
    pub page: Option<crate::video::FfiPageSource>,
    /// The id of the paired device that gives the file rather than a server; only told, like the next two.
    pub from_device: Option<String>,
    /// Whether it waits for that device rather than for a network it may use.
    pub waits_for_device: bool,
    /// Why the device no longer gives the file.
    pub offer_ended: Option<String>,
    /// The app it was imported from while its files are still that app's, empty for one without a name; only told.
    pub borrowed_from: Option<String>,
}

/// One step of a connection check.
#[derive(Clone, Debug, uniffi::Record)]
pub struct FfiDiagnoseStep {
    /// NAME, CONNECT or REQUEST.
    pub kind: String,
    pub ok: bool,
    pub detail: String,
    pub millis: u64,
}

/// Why a server can't be reached; `advice` names what to do (FINE, ADDRESS, DOH, UNREACHABLE, PROXY, SECURE,
/// FORBIDDEN, GONE, `TOO_MANY`, SERVER, BOT, SLOW).
#[derive(Clone, Debug, uniffi::Record)]
pub struct FfiDiagnosis {
    pub steps: Vec<FfiDiagnoseStep>,
    pub advice: String,
}

impl From<saganak_net::diagnose::Diagnosis> for FfiDiagnosis {
    fn from(d: saganak_net::diagnose::Diagnosis) -> Self {
        use saganak_net::diagnose::{Advice, StepKind};
        Self {
            steps: d
                .steps
                .into_iter()
                .map(|s| FfiDiagnoseStep {
                    kind: match s.kind {
                        StepKind::Name => "NAME",
                        StepKind::Connect => "CONNECT",
                        StepKind::Request => "REQUEST",
                    }
                    .to_owned(),
                    ok: s.ok,
                    detail: s.detail,
                    millis: s.millis,
                })
                .collect(),
            advice: match d.advice {
                Advice::Fine => "FINE",
                Advice::CheckAddress => "ADDRESS",
                Advice::UseDoh => "DOH",
                Advice::Unreachable => "UNREACHABLE",
                Advice::CheckProxy => "PROXY",
                Advice::Secure => "SECURE",
                Advice::Forbidden => "FORBIDDEN",
                Advice::Gone => "GONE",
                Advice::TooMany => "TOO_MANY",
                Advice::ServerError => "SERVER",
                Advice::BotCheck => "BOT",
                Advice::Slow => "SLOW",
            }
            .to_owned(),
        }
    }
}

/// A link the link collector found in a page.
#[derive(Clone, Debug, uniffi::Record)]
pub struct FfiPageLink {
    pub url: String,
    pub name: String,
    /// VIDEO, MUSIC, DOCUMENT, ARCHIVE, APP or IMAGE.
    pub category: String,
    pub text: Option<String>,
}

impl From<saganak_service::PageLink> for FfiPageLink {
    fn from(l: saganak_service::PageLink) -> Self {
        Self {
            category: l.category.as_str().to_owned(),
            url: l.url,
            name: l.name,
            text: l.text,
        }
    }
}

/// A file inside a ZIP on the server.
#[derive(Clone, Debug, uniffi::Record)]
pub struct FfiZipEntry {
    pub name: String,
    pub size: u64,
    pub compressed: u64,
    /// Not encrypted and in a compression Sağanak can unpack.
    pub supported: bool,
}

impl From<saganak_net::zip::ZipEntry> for FfiZipEntry {
    fn from(e: saganak_net::zip::ZipEntry) -> Self {
        Self {
            supported: e.supported(),
            name: e.name,
            size: e.size,
            compressed: e.compressed,
        }
    }
}

impl From<&Download> for FfiDownload {
    fn from(d: &Download) -> Self {
        let (avoid_metered, avoid_public, allowed_networks) = match &d.network {
            NetworkChoice::Settings { avoid_metered } => (*avoid_metered, false, None),
            NetworkChoice::Own(rule) => (
                rule.avoid_metered,
                rule.avoid_public,
                Some(rule.types.iter().map(|t| t.as_str().to_owned()).collect()),
            ),
        };
        Self {
            id: d.id.0,
            url: d.url.clone(),
            final_url: d.final_url.clone(),
            file_name: d.file_name.clone(),
            user_named: d.user_named,
            mime_type: d.mime_type.clone(),
            total_bytes: d.total_bytes.map_or(-1, int),
            downloaded_bytes: int(d.downloaded_bytes),
            status: d.status.as_str().to_owned(),
            resume_support: d.resume_support.as_str().to_owned(),
            probed: d.probed,
            etag: d.etag.clone(),
            last_modified: d.last_modified.clone(),
            connections: i32::from(d.connections),
            speed_limit: int(d.speed_limit),
            avoid_metered,
            avoid_public,
            allowed_networks,
            stream: d.stream.clone().map(Into::into),
            storage_kind: d.storage.kind.as_str().to_owned(),
            dir_ref: d.storage.dir_ref.clone(),
            sub_dir: d.storage.sub_dir.clone(),
            category_subfolder: d.storage.category_subfolder,
            own_folder: d.storage.own_folder,
            part_ref: d.part_ref.clone(),
            file_ref: d.file_ref.clone(),
            progress_state: d.progress_state.clone(),
            options: d.options.clone().into(),
            checksum_type: d.checksum.as_ref().map(|c| c.kind.as_str().to_owned()),
            checksum_expected: d.checksum.as_ref().map(|c| c.expected.clone()),
            checksum_actual: d.checksum.as_ref().and_then(|c| c.actual.clone()),
            error_kind: d.failure.as_ref().map(|f| f.kind.as_str().to_owned()),
            error_message: d.failure.as_ref().and_then(|f| f.message.clone()),
            scheduled_at: d.scheduled_at.unwrap_or(0),
            created_at: d.created_at,
            finished_at: d.finished_at.unwrap_or(0),
            deleted_at: d.deleted_at.unwrap_or(0),
            active_ms: int(d.active_ms),
            mirrors: d.mirrors.clone(),
            queue: d.queue.clone(),
            torrent: d.torrent.as_ref().map(Into::into),
            output: (&d.output).into(),
            zip_pick: d.zip_pick.clone(),
            page: d.page.clone().map(Into::into),
            from_device: d.device_id().map(str::to_owned),
            waits_for_device: d.waits_for_device(),
            offer_ended: saganak_service::offer_ended_text(d),
            borrowed_from: d.adopt.as_ref().map(|a| a.app.label().to_owned()),
        }
    }
}

impl From<FfiDownload> for Download {
    fn from(f: FfiDownload) -> Self {
        let network = match f.allowed_networks {
            None => NetworkChoice::Settings {
                avoid_metered: f.avoid_metered,
            },
            Some(types) => NetworkChoice::Own(NetworkRule {
                avoid_metered: f.avoid_metered,
                avoid_public: f.avoid_public,
                types: types
                    .iter()
                    .filter_map(|t| t.parse::<NetType>().ok())
                    .collect::<BTreeSet<_>>(),
            }),
        };
        let checksum = match (
            f.checksum_type.as_deref().and_then(|t| t.parse::<ChecksumType>().ok()),
            f.checksum_expected,
        ) {
            (Some(kind), Some(expected)) if !expected.trim().is_empty() => Some(Checksum {
                kind,
                expected,
                actual: f.checksum_actual,
            }),
            _ => None,
        };
        let mut d = Download::new(f.url, f.file_name, f.created_at);
        d.id = DownloadId(f.id);
        d.final_url = f.final_url;
        d.user_named = f.user_named;
        d.mime_type = f.mime_type;
        d.total_bytes = u64::try_from(f.total_bytes).ok();
        d.downloaded_bytes = uint(f.downloaded_bytes);
        d.status = parse(&f.status, Status::Queued);
        d.resume_support = parse(&f.resume_support, ResumeSupport::Unknown);
        d.probed = f.probed;
        d.etag = f.etag;
        d.last_modified = f.last_modified;
        d.connections = u16::try_from(f.connections.max(1)).unwrap_or(Download::DEFAULT_CONNECTIONS);
        d.speed_limit = uint(f.speed_limit);
        d.network = network;
        d.stream = f.stream.map(Into::into);
        d.storage = StorageTarget {
            kind: parse(&f.storage_kind, StorageKind::Default),
            dir_ref: f.dir_ref,
            sub_dir: f.sub_dir,
            category_subfolder: f.category_subfolder,
            own_folder: f.own_folder,
        };
        d.part_ref = f.part_ref;
        d.file_ref = f.file_ref;
        d.progress_state = f.progress_state;
        d.options = f.options.into();
        d.checksum = checksum;
        d.failure = f.error_kind.map(|k| Failure {
            kind: parse(&k, ErrorKind::Unknown),
            message: f.error_message,
        });
        d.scheduled_at = (f.scheduled_at > 0).then_some(f.scheduled_at);
        d.finished_at = (f.finished_at > 0).then_some(f.finished_at);
        d.active_ms = uint(f.active_ms);
        d.mirrors = f.mirrors;
        d.queue = f.queue;
        d.output = f.output.into();
        d.zip_pick = f.zip_pick;
        d.page = f.page.map(Into::into);
        d
    }
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct FfiRelease {
    /// Tells this offer from any other.
    pub id: String,
    pub version: String,
    pub page: String,
    pub asset_name: String,
    pub asset_url: String,
    pub size: u64,
    pub sha256: Option<String>,
    /// Set for a Latest Build; `version` is then the release it comes after.
    pub build: Option<FfiBuild>,
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct FfiBuild {
    pub number: u32,
    pub commit: String,
}

/// The app that is running.
#[derive(Clone, Debug, uniffi::Record)]
pub struct FfiInstalled {
    /// The last released version it is based on.
    pub version: String,
    /// How many commits it has behind it; null when its build didn't know.
    pub build: Option<u32>,
    /// What GitHub knows it by: a commit or a tag.
    pub reference: String,
}

impl From<FfiInstalled> for saganak_service::Installed {
    fn from(i: FfiInstalled) -> Self {
        Self {
            version: i.version,
            build: i.build,
            reference: i.reference,
        }
    }
}

/// What a look for updates found.
#[derive(Clone, Debug, uniffi::Record)]
pub struct FfiUpdateAnswer {
    pub offer: Option<FfiRelease>,
    /// What is new in the offer, the newest version first.
    pub notes: Vec<FfiVersionNotes>,
    /// How many changes a Latest Build brings; null when that isn't known.
    pub changes: Option<u32>,
    /// The user doesn't want to hear of this offer.
    pub ignored: bool,
    /// Why the Latest Build had nothing to say: `NO_BUILD` or `UNNUMBERED`.
    pub note: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum FfiNoteKind {
    Paragraph,
    Heading,
    Item,
}

impl From<saganak_service::NoteKind> for FfiNoteKind {
    fn from(k: saganak_service::NoteKind) -> Self {
        match k {
            saganak_service::NoteKind::Paragraph => Self::Paragraph,
            saganak_service::NoteKind::Heading => Self::Heading,
            saganak_service::NoteKind::Item => Self::Item,
        }
    }
}

/// A piece of text with one look.
#[derive(Clone, Debug, uniffi::Record)]
pub struct FfiNoteRun {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    /// A web address.
    pub link: Option<String>,
}

impl From<saganak_service::NoteRun> for FfiNoteRun {
    fn from(r: saganak_service::NoteRun) -> Self {
        Self {
            text: r.text,
            bold: r.bold,
            italic: r.italic,
            code: r.code,
            link: r.link,
        }
    }
}

/// A line of the notes; it holds no line breaks.
#[derive(Clone, Debug, uniffi::Record)]
pub struct FfiNoteBlock {
    pub kind: FfiNoteKind,
    /// How many lists it is in.
    pub depth: u8,
    pub runs: Vec<FfiNoteRun>,
}

impl From<saganak_service::NoteBlock> for FfiNoteBlock {
    fn from(b: saganak_service::NoteBlock) -> Self {
        Self {
            kind: b.kind.into(),
            depth: b.depth,
            runs: b.runs.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct FfiVersionNotes {
    pub version: String,
    pub blocks: Vec<FfiNoteBlock>,
}

impl From<saganak_service::VersionNotes> for FfiVersionNotes {
    fn from(n: saganak_service::VersionNotes) -> Self {
        Self {
            version: n.version,
            blocks: n.blocks.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<saganak_service::UpdateAnswer> for FfiUpdateAnswer {
    fn from(a: saganak_service::UpdateAnswer) -> Self {
        let note = a.note.map(|note| match note {
            saganak_service::UpdateNote::NoBuild => "NO_BUILD",
            saganak_service::UpdateNote::Unnumbered => "UNNUMBERED",
        });
        Self {
            offer: a.offer.map(Into::into),
            notes: a.notes.into_iter().map(Into::into).collect(),
            changes: a.changes,
            ignored: a.ignored,
            note: note.map(str::to_owned),
        }
    }
}

impl From<saganak_service::Release> for FfiRelease {
    fn from(r: saganak_service::Release) -> Self {
        Self {
            id: r.id(),
            version: r.version,
            page: r.page,
            asset_name: r.asset_name,
            asset_url: r.asset_url,
            size: r.size,
            sha256: r.sha256,
            build: r.build.map(|b| FfiBuild {
                number: b.number,
                commit: b.commit,
            }),
        }
    }
}

impl From<FfiRelease> for saganak_service::Release {
    fn from(r: FfiRelease) -> Self {
        Self {
            version: r.version,
            page: r.page,
            asset_name: r.asset_name,
            asset_url: r.asset_url,
            size: r.size,
            sha256: r.sha256,
            build: r.build.map(|b| saganak_service::UpdateBuild {
                number: b.number,
                commit: b.commit,
            }),
        }
    }
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct FfiSegment {
    pub start: i64,
    /// -1 when the size is unknown.
    pub end: i64,
    pub position: i64,
}

impl From<&SegmentState> for FfiSegment {
    fn from(s: &SegmentState) -> Self {
        Self {
            start: int(s.start),
            end: s.end.map_or(-1, int),
            position: int(s.position),
        }
    }
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct FfiThread {
    pub segment: FfiSegment,
    pub speed: i64,
    /// RECEIVING, CONNECTING, REFUSED, IDLE or DONE.
    pub state: String,
    pub error: Option<String>,
    /// Milliseconds until the next try; 0 when none is waiting.
    pub retry_in_ms: i64,
    /// The connection working on it, from 0; -1 when none.
    pub worker: i32,
    /// Its index in [`FfiLive::sources`]; -1 when unknown.
    pub source: i32,
}

/// One of the servers a file comes from.
#[derive(Clone, Debug, uniffi::Record)]
pub struct FfiSource {
    pub host: String,
    pub connections: i32,
    pub downloaded: i64,
    pub speed: i64,
    /// The connections it allows; 0 when unknown.
    pub limit: i32,
    /// Given up, or left alone for a while.
    pub unused: bool,
    pub removed: bool,
    pub error: Option<String>,
}

impl From<&SourceStats> for FfiSource {
    fn from(s: &SourceStats) -> Self {
        Self {
            host: s.host.clone(),
            connections: i32::try_from(s.connections).unwrap_or(i32::MAX),
            downloaded: int(s.downloaded),
            speed: int(s.speed),
            limit: s.limit.map_or(0, |l| i32::try_from(l).unwrap_or(i32::MAX)),
            unused: s.unused,
            removed: s.removed,
            error: s.error.clone(),
        }
    }
}

impl From<&ThreadStats> for FfiThread {
    fn from(t: &ThreadStats) -> Self {
        Self {
            segment: (&t.segment).into(),
            speed: int(t.speed),
            state: format!("{:?}", t.state).to_uppercase(),
            error: t.error.clone(),
            retry_in_ms: t.retry_at.map_or(0, |at| {
                i64::try_from(at.saturating_duration_since(std::time::Instant::now()).as_millis()).unwrap_or(0)
            }),
            worker: t.worker.map_or(-1, |w| i32::try_from(w).unwrap_or(-1)),
            source: t.source.map_or(-1, |s| i32::try_from(s).unwrap_or(-1)),
        }
    }
}

/// One connection of a stream download.
#[derive(Clone, Debug, uniffi::Record)]
pub struct FfiConnection {
    /// The track it works for, from 0.
    pub track: i32,
    /// The segment it fetches, from 1, of `segments`.
    pub segment: i32,
    pub segments: i32,
    pub received: i64,
    /// -1 when unknown.
    pub expected: i64,
    pub speed: i64,
    /// RECEIVING, CONNECTING or IDLE.
    pub state: String,
    /// Segments it has downloaded so far.
    pub parts: i32,
}

/// How far a stream's track got, in segments.
#[derive(Clone, Debug, uniffi::Record)]
pub struct FfiTrackParts {
    pub done: i32,
    pub segments: i32,
}

impl From<&ConnectionStats> for FfiConnection {
    fn from(c: &ConnectionStats) -> Self {
        Self {
            track: i32::try_from(c.track).unwrap_or(0),
            segment: i32::try_from(c.segment + 1).unwrap_or(0),
            segments: i32::try_from(c.segments).unwrap_or(0),
            received: int(c.received),
            expected: c.expected.map_or(-1, int),
            speed: int(c.speed),
            state: format!("{:?}", c.state).to_uppercase(),
            parts: i32::try_from(c.parts).unwrap_or(i32::MAX),
        }
    }
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct FfiMerge {
    /// JOINING, SUBTITLES, MUXING, FINALIZING or SAVING.
    pub stage: String,
    pub stages: Vec<String>,
    pub done: i64,
    pub total: i64,
    pub speed: i64,
    /// -1 when unknown.
    pub eta: i64,
    pub elapsed_ms: i64,
    pub output_bytes: i64,
    pub factor: f64,
    pub audio_tracks: i32,
    pub subtitles: i32,
}

impl From<&MergeProgress> for FfiMerge {
    fn from(m: &MergeProgress) -> Self {
        let name = |s: &saganak_service::MergeStage| format!("{s:?}").to_uppercase();
        Self {
            stage: name(&m.stage),
            stages: m.stages.iter().map(name).collect(),
            done: int(m.done),
            total: int(m.total),
            speed: int(m.speed),
            eta: m.eta.map_or(-1, int),
            elapsed_ms: int(m.elapsed_ms),
            output_bytes: int(m.output_bytes),
            factor: m.factor,
            audio_tracks: i32::try_from(m.audio_tracks).unwrap_or(i32::MAX),
            subtitles: i32::try_from(m.subtitles).unwrap_or(i32::MAX),
        }
    }
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct FfiLive {
    pub id: i64,
    pub downloaded: i64,
    /// -1 when unknown.
    pub total: i64,
    pub speed: i64,
    /// -1 when unknown.
    pub eta: i64,
    pub connections: i32,
    pub segments: Vec<FfiSegment>,
    pub history: Vec<i64>,
    pub threads: Vec<FfiThread>,
    pub server_limit: i32,
    pub range_throttled: bool,
    pub merge: Option<FfiMerge>,
    /// Recorded milliseconds of a live broadcast; -1 for other downloads.
    pub recording_ms: i64,
    /// Average speed over the time spent downloading; 0 until a second has passed.
    pub average: i64,
    /// Time spent downloading over every session.
    pub active_ms: i64,
    /// A stream's connections, one per place in its pool.
    pub stream_connections: Vec<FfiConnection>,
    pub track_parts: Vec<FfiTrackParts>,
    /// The servers the file comes from, the link's first.
    pub sources: Vec<FfiSource>,
}

impl FfiLive {
    pub(crate) fn new(id: DownloadId, l: &LiveStats) -> Self {
        Self {
            id: id.0,
            downloaded: int(l.downloaded),
            total: l.total.map_or(-1, int),
            speed: int(l.speed),
            eta: l.eta.map_or(-1, int),
            connections: i32::try_from(l.connections).unwrap_or(i32::MAX),
            segments: l.segments.iter().map(Into::into).collect(),
            history: l.history.iter().copied().map(int).collect(),
            threads: l.threads.iter().map(Into::into).collect(),
            server_limit: i32::try_from(l.server_limit).unwrap_or(i32::MAX),
            range_throttled: l.range_throttled,
            merge: l.merge.as_ref().map(Into::into),
            recording_ms: l.recording_ms.map_or(-1, int),
            average: if l.active_ms >= 1000 {
                int(l.downloaded * 1000 / l.active_ms)
            } else {
                0
            },
            active_ms: int(l.active_ms),
            stream_connections: l.stream_connections.iter().map(Into::into).collect(),
            track_parts: l
                .track_parts
                .iter()
                .map(|t| FfiTrackParts {
                    done: i32::try_from(t.done).unwrap_or(i32::MAX),
                    segments: i32::try_from(t.segments).unwrap_or(i32::MAX),
                })
                .collect(),
            sources: l.sources.iter().map(Into::into).collect(),
        }
    }
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct FfiProbe {
    pub final_url: String,
    /// -1 when unknown.
    pub content_length: i64,
    pub resume_support: String,
    pub file_name: String,
    pub mime_type: Option<String>,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub content_encoding: Option<String>,
    /// The identity the server only answered to, when it refused ours.
    pub user_agent: Option<String>,
    pub dropped_referer: bool,
    pub added_referer: Option<String>,
}

impl From<saganak_net::ProbeResult> for FfiProbe {
    fn from(p: saganak_net::ProbeResult) -> Self {
        Self {
            final_url: p.final_url,
            content_length: p.content_length.map_or(-1, int),
            resume_support: p.resume_support.as_str().to_owned(),
            file_name: p.file_name,
            mime_type: p.mime_type,
            etag: p.etag,
            last_modified: p.last_modified,
            content_encoding: p.content_encoding,
            user_agent: p.user_agent,
            dropped_referer: p.dropped_referer,
            added_referer: p.added_referer,
        }
    }
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct FfiTrack {
    pub url: String,
    pub name: Option<String>,
    pub language: Option<String>,
    pub bandwidth: i64,
    pub resolution: Option<String>,
    pub duration_ms: i64,
    pub segments: i32,
}

impl From<&saganak_stream::Track> for FfiTrack {
    fn from(t: &saganak_stream::Track) -> Self {
        #[allow(clippy::cast_possible_truncation)]
        let duration_ms = (t.media.duration() * 1000.0) as i64;
        Self {
            url: t.url.clone(),
            name: t.name.clone(),
            language: t.language.clone(),
            bandwidth: int(t.bandwidth),
            resolution: t.resolution.clone(),
            duration_ms,
            segments: i32::try_from(t.media.segments.len()).unwrap_or(i32::MAX),
        }
    }
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct FfiStream {
    pub video: FfiTrack,
    pub audio: Vec<FfiTrack>,
    pub dash: bool,
    pub extension: String,
    pub audio_options: Vec<String>,
    pub subtitle_options: Vec<FfiSubtitle>,
    pub can_mux: bool,
}

impl From<&saganak_stream::Stream> for FfiStream {
    fn from(s: &saganak_stream::Stream) -> Self {
        Self {
            video: (&s.video).into(),
            audio: s.audio.iter().map(Into::into).collect(),
            dash: s.dash,
            extension: s.extension().to_owned(),
            audio_options: s.audio_options.clone(),
            subtitle_options: s.subtitle_options.iter().cloned().map(Into::into).collect(),
            can_mux: s.can_mux,
        }
    }
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct FfiStreamSegment {
    pub index: i32,
    pub start: f64,
    pub duration: f64,
    /// PENDING, DOWNLOADING, DONE, MERGED, FAILED or SKIPPED.
    pub status: String,
    pub bytes: i64,
    pub error: Option<String>,
    pub source: Option<String>,
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct FfiStreamSource {
    pub host: String,
    pub segments: i32,
    pub bytes: i64,
    pub active: i32,
    pub refused: i32,
    pub errors: i32,
    pub last_error: Option<String>,
    pub waiting_ms: i64,
    pub limit: i32,
    pub interval_ms: i64,
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct FfiStreamTrack {
    pub audio: bool,
    pub name: Option<String>,
    pub language: Option<String>,
    pub segments: Vec<FfiStreamSegment>,
    pub sources: Vec<FfiStreamSource>,
}

fn small(n: usize) -> i32 {
    i32::try_from(n).unwrap_or(i32::MAX)
}

impl From<StreamTrackView> for FfiStreamTrack {
    fn from(t: StreamTrackView) -> Self {
        Self {
            audio: t.audio,
            name: t.name,
            language: t.language,
            segments: t
                .segments
                .into_iter()
                .map(|s| FfiStreamSegment {
                    index: small(s.index),
                    start: s.start,
                    duration: s.duration,
                    status: format!("{:?}", s.status).to_uppercase(),
                    bytes: int(s.bytes),
                    error: s.error,
                    source: s.source,
                })
                .collect(),
            sources: t
                .sources
                .into_iter()
                .map(|s| FfiStreamSource {
                    host: s.host,
                    segments: small(s.segments),
                    bytes: int(s.bytes),
                    active: small(s.active),
                    refused: small(s.refused),
                    errors: small(s.errors),
                    last_error: s.last_error,
                    waiting_ms: i64::try_from(s.waiting.as_millis()).unwrap_or(i64::MAX),
                    limit: i32::from(s.limit),
                    interval_ms: int(s.interval_ms),
                })
                .collect(),
        }
    }
}

/// The manual proxy's fields; `kind` is `http`, `https` or `socks5`.
#[derive(Clone, Debug, Default, uniffi::Record)]
pub struct FfiProxyParts {
    pub kind: String,
    pub host: String,
    pub port: String,
    pub user: String,
    pub password: String,
}

impl From<saganak_domain::proxy::ProxyParts> for FfiProxyParts {
    fn from(p: saganak_domain::proxy::ProxyParts) -> Self {
        Self {
            kind: p.kind.scheme().to_owned(),
            host: p.host,
            port: p.port,
            user: p.user,
            password: p.password,
        }
    }
}

impl From<FfiProxyParts> for saganak_domain::proxy::ProxyParts {
    fn from(p: FfiProxyParts) -> Self {
        use saganak_domain::proxy::ProxyKind;
        Self {
            kind: ProxyKind::ALL
                .into_iter()
                .find(|k| k.scheme() == p.kind)
                .unwrap_or_default(),
            host: p.host,
            port: p.port,
            user: p.user,
            password: p.password,
        }
    }
}
