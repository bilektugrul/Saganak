use serde::{Deserialize, Serialize};

use crate::checksum::Checksum;
use crate::files::{self, FileCategory};
use crate::network::NetworkRule;
use crate::request::{RequestOptions, StreamChoice};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct DownloadId(pub i64);

impl std::fmt::Display for DownloadId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

text_enum! {
    pub enum Status {
        Queued = "QUEUED",
        Scheduled = "SCHEDULED",
        Connecting = "CONNECTING",
        Downloading = "DOWNLOADING",
        WaitingNetwork = "WAITING_NETWORK",
        Verifying = "VERIFYING",
        Merging = "MERGING",
        Paused = "PAUSED",
        Completed = "COMPLETED",
        Failed = "FAILED",
        /// A stream has segments that could not be downloaded; the user checks them and approves merging.
        Review = "REVIEW",
        /// A magnet link is being turned into a torrent's file list.
        Metadata = "METADATA",
        /// A torrent's files on disk are being checked against its hashes.
        Checking = "CHECKING",
        /// A finished torrent is shared with others.
        Seeding = "SEEDING",
        /// A torrent's files are being moved to another folder.
        Moving = "MOVING",
    }
}

impl Status {
    pub const fn is_running(self) -> bool {
        matches!(
            self,
            Self::Connecting
                | Self::Downloading
                | Self::WaitingNetwork
                | Self::Verifying
                | Self::Merging
                | Self::Metadata
                | Self::Checking
                | Self::Moving
        )
    }

    pub const fn is_seeding(self) -> bool {
        matches!(self, Self::Seeding)
    }

    pub const fn is_pending(self) -> bool {
        matches!(self, Self::Queued | Self::Scheduled)
    }

    pub const fn can_resume(self) -> bool {
        matches!(self, Self::Paused | Self::Failed | Self::Review)
    }

    pub const fn can_pause(self) -> bool {
        self.is_running() || self.is_pending() || self.is_seeding()
    }
}

text_enum! {
    pub enum ErrorKind {
        Network = "NETWORK",
        LinkExpired = "LINK_EXPIRED",
        Http = "HTTP",
        FileChanged = "FILE_CHANGED",
        ResumeUnsupported = "RESUME_UNSUPPORTED",
        Storage = "STORAGE",
        ChecksumMismatch = "CHECKSUM_MISMATCH",
        SystemTimeout = "SYSTEM_TIMEOUT",
        BackgroundRestricted = "BACKGROUND_RESTRICTED",
        Challenge = "CHALLENGE",
        /// The server's download quota for the file is used up for now; the link itself still works.
        Quota = "QUOTA",
        /// A torrent's files are no longer where they were saved.
        MissingFiles = "MISSING_FILES",
        /// The torrent itself is damaged or the torrent engine failed.
        Torrent = "TORRENT",
        /// The device that offered the file no longer gives it.
        OfferEnded = "OFFER_ENDED",
        Unknown = "UNKNOWN",
    }
}

text_enum! {
    pub enum ResumeSupport {
        Supported = "SUPPORTED",
        NotSupported = "NOT_SUPPORTED",
        Unknown = "UNKNOWN",
    }
}

text_enum! {
    #[derive(Default)]
    pub enum StorageKind {
        #[default]
        Default = "DEFAULT",
        Path = "PATH",
        /// An Android Storage Access Framework folder.
        Saf = "SAF",
        /// The app's private folder.
        Vault = "VAULT",
    }
}

/// Where a download is saved.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StorageTarget {
    pub kind: StorageKind,
    pub dir_ref: Option<String>,
    pub sub_dir: Option<String>,
    pub category_subfolder: bool,
    /// Put the file in a folder named after it.
    pub own_folder: bool,
}

impl StorageTarget {
    /// The folder at `dir`: a path, or on Android the address of a folder the user picked.
    pub fn folder(dir: &str) -> Self {
        Self {
            kind: if dir.starts_with("content://") {
                StorageKind::Saf
            } else {
                StorageKind::Path
            },
            dir_ref: Some(dir.to_owned()),
            ..Self::default()
        }
    }
}

impl Default for StorageTarget {
    fn default() -> Self {
        Self {
            kind: StorageKind::Default,
            dir_ref: None,
            sub_dir: None,
            category_subfolder: false,
            own_folder: false,
        }
    }
}

/// The connections a download may use: the rule in settings (optionally also avoiding metered ones) or its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NetworkChoice {
    Settings { avoid_metered: bool },
    Own(NetworkRule),
}

impl Default for NetworkChoice {
    fn default() -> Self {
        Self::Settings { avoid_metered: false }
    }
}

impl NetworkChoice {
    pub fn effective(&self, settings: &NetworkRule) -> NetworkRule {
        match self {
            Self::Own(rule) => rule.clone(),
            Self::Settings { avoid_metered } => NetworkRule {
                avoid_metered: settings.avoid_metered || *avoid_metered,
                avoid_public: settings.avoid_public,
                types: settings.types.clone(),
            },
        }
    }
}

/// Why a download last failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub kind: ErrorKind,
    pub message: Option<String>,
}

/// A download and everything needed to resume it. Times are epoch milliseconds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Download {
    pub id: DownloadId,
    pub url: String,
    /// The address after redirects.
    pub final_url: Option<String>,
    pub file_name: String,
    /// The user typed the name; it isn't replaced by the server's.
    pub user_named: bool,
    pub mime_type: Option<String>,
    pub total_bytes: Option<u64>,
    pub downloaded_bytes: u64,
    pub status: Status,
    pub resume_support: ResumeSupport,
    pub probed: bool,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub connections: u16,
    /// Bytes per second; 0 for no limit.
    pub speed_limit: u64,
    pub network: NetworkChoice,
    pub stream: Option<StreamChoice>,
    pub storage: StorageTarget,
    /// The partial file while downloading.
    pub part_ref: Option<String>,
    /// The finished file.
    pub file_ref: Option<String>,
    /// Saved progress: segment states for files, track and segment progress for streams.
    pub progress_state: Option<String>,
    pub options: RequestOptions,
    pub checksum: Option<Checksum>,
    pub failure: Option<Failure>,
    pub scheduled_at: Option<i64>,
    pub created_at: i64,
    pub finished_at: Option<i64>,
    /// Time spent connected; pauses not counted.
    pub active_ms: u64,
    /// Other addresses the user gave for the same file; used once they prove to serve the same bytes.
    pub mirrors: Vec<String>,
    /// The named queue it waits in; `None` for the main one.
    pub queue: Option<String>,
    /// What the file becomes after downloading.
    pub output: crate::output::OutputSpec,
    /// For a ZIP file: the entries to fetch and unpack, instead of the whole archive.
    pub zip_pick: Vec<String>,
    /// For a video page read with yt-dlp: the formats to fetch.
    pub page: Option<crate::request::PageSource>,
    /// When its record was deleted while deleted downloads are kept; it then only shows in Deleted.
    pub deleted_at: Option<i64>,
    /// What is kept about a torrent download; `None` for every other kind.
    pub torrent: Option<crate::torrent::TorrentSpec>,
    /// The place in its queue when the user reordered it; `None` keeps the order it was added in.
    pub queue_pos: Option<i64>,
    /// Its files still belong to the app it was imported from; nothing here may change them.
    pub adopt: Option<Box<crate::import::Adopt>>,
}

/// What the address of a file from a paired device starts with; the device's id comes next.
pub const DEVICE_SCHEME: &str = "device://";

impl Download {
    pub const DEFAULT_CONNECTIONS: u16 = 8;

    /// Whether a paired device gives the file rather than a server.
    pub fn from_device(&self) -> bool {
        self.url.starts_with(DEVICE_SCHEME)
    }

    /// Whether its files belong to the app it was imported from and the user hasn't tried to start it.
    pub fn is_untouched(&self) -> bool {
        let tried = self.status == Status::Failed
            || self
                .torrent
                .as_ref()
                .is_some_and(|t| t.wait.is_some() || t.seed_stop == Some(crate::torrent::SeedStop::FilesChanged));
        self.adopt.is_some() && !tried
    }

    /// Whether it waits for the device that gives the file, rather than for a network it may use.
    pub fn waits_for_device(&self) -> bool {
        self.from_device()
            && self.status == Status::WaitingNetwork
            && self.failure.as_ref().is_some_and(|f| f.kind == ErrorKind::Network)
    }

    /// The paired device that gives the file.
    pub fn device_id(&self) -> Option<&str> {
        self.url.strip_prefix(DEVICE_SCHEME)?.split('/').next()
    }

    /// Whether `url` looks like a new address for this download's file: the same file at the same place with a new
    /// query (a fresh signature or token), or the same file name on the same site.
    pub fn same_file_link(&self, url: &str) -> bool {
        let (Ok(new), Ok(old)) = (url::Url::parse(url), url::Url::parse(&self.url)) else {
            return false;
        };
        if url == self.url {
            return false;
        }
        let site = |u: &url::Url| {
            let host = u.host_str().unwrap_or_default();
            let parts: Vec<&str> = host.rsplit('.').take(2).collect();
            parts.join(".")
        };
        if site(&new) != site(&old) {
            return false;
        }
        if new.path() == old.path() && new.path().len() > 1 {
            return true;
        }
        let name = |u: &url::Url| crate::files::from_url(u.as_str()).filter(|n| n.contains('.'));
        matches!((name(&new), name(&old)), (Some(a), Some(b)) if a == b)
    }

    /// Web and FTP addresses from `text`, one per line or separated by spaces, without the download's own link or repeats.
    pub fn parse_mirrors(&self, text: &str) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for word in text.split_whitespace() {
            let ok = url::Url::parse(word).is_ok_and(|u| matches!(u.scheme(), "http" | "https" | "ftp"));
            if ok && word != self.url && !out.iter().any(|m| m == word) {
                out.push(word.to_owned());
            }
        }
        out
    }

    /// A queued download not yet saved (its id is 0 until then).
    pub fn new(url: impl Into<String>, file_name: impl Into<String>, created_at: i64) -> Self {
        Self {
            id: DownloadId(0),
            url: url.into(),
            final_url: None,
            file_name: file_name.into(),
            user_named: false,
            mime_type: None,
            total_bytes: None,
            downloaded_bytes: 0,
            status: Status::Queued,
            resume_support: ResumeSupport::Unknown,
            probed: false,
            etag: None,
            last_modified: None,
            connections: Self::DEFAULT_CONNECTIONS,
            speed_limit: 0,
            network: NetworkChoice::default(),
            stream: None,
            storage: StorageTarget::default(),
            part_ref: None,
            file_ref: None,
            progress_state: None,
            options: RequestOptions::default(),
            checksum: None,
            failure: None,
            scheduled_at: None,
            created_at,
            finished_at: None,
            active_ms: 0,
            mirrors: Vec::new(),
            queue: None,
            output: crate::output::OutputSpec::default(),
            zip_pick: Vec::new(),
            page: None,
            deleted_at: None,
            torrent: None,
            queue_pos: None,
            adopt: None,
        }
    }

    pub fn category(&self) -> FileCategory {
        files::category_of(&self.file_name, self.mime_type.as_deref())
    }

    /// The address requests go to.
    pub fn request_url(&self) -> &str {
        self.final_url.as_deref().unwrap_or(&self.url)
    }

    /// From 0 to 1; 0 while the size is unknown.
    #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
    pub fn fraction_done(&self) -> f32 {
        match self.total_bytes {
            Some(total) if total > 0 => (self.downloaded_bytes as f64 / total as f64).clamp(0.0, 1.0) as f32,
            _ => 0.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    #[test]
    fn torrent_status_groups() {
        assert!(Status::Metadata.is_running());
        assert!(Status::Checking.is_running());
        assert!(Status::Moving.is_running());
        assert!(!Status::Seeding.is_running());
        assert!(Status::Seeding.can_pause());
        assert!(Status::Seeding.is_seeding());
        assert!(!Status::Seeding.can_resume());
        for s in Status::ALL {
            assert_eq!(s.as_str().parse::<Status>().ok(), Some(*s));
        }
        for k in ErrorKind::ALL {
            assert_eq!(k.as_str().parse::<ErrorKind>().ok(), Some(*k));
        }
    }

    #[test]
    fn recognises_fresh_links_for_the_same_file() {
        let d = Download::new("https://cdn1.files.example/dl/movie.mkv?sig=old&exp=1", "movie.mkv", 0);
        assert!(d.same_file_link("https://cdn1.files.example/dl/movie.mkv?sig=new&exp=2"));
        assert!(d.same_file_link("https://cdn7.files.example/other/path/movie.mkv?t=9"));
        assert!(!d.same_file_link("https://cdn1.files.example/dl/movie.mkv?sig=old&exp=1"));
        assert!(!d.same_file_link("https://cdn1.files.example/dl/other.mkv?sig=new"));
        assert!(!d.same_file_link("https://elsewhere.test/dl/movie.mkv"));
        let root = Download::new("https://example.com/?id=1", "f", 0);
        assert!(!root.same_file_link("https://example.com/?id=2"));
    }
    use crate::network::NetType;

    #[test]
    fn status_groups() {
        assert!(Status::Merging.is_running());
        assert!(Status::Scheduled.can_pause());
        assert!(Status::Review.can_resume());
        assert!(!Status::Completed.can_pause());
        assert_eq!("WAITING_NETWORK".parse::<Status>(), Ok(Status::WaitingNetwork));
    }

    #[test]
    fn own_network_rule_replaces_settings_and_avoid_metered_adds_to_it() {
        let settings = NetworkRule::default();
        let wired = NetworkRule {
            types: BTreeSet::from([NetType::Wired]),
            ..NetworkRule::default()
        };
        assert_eq!(NetworkChoice::Own(wired.clone()).effective(&settings), wired);
        assert!(
            NetworkChoice::Settings { avoid_metered: true }
                .effective(&settings)
                .avoid_metered
        );
    }

    #[test]
    fn fraction_is_clamped_and_zero_when_size_unknown() {
        let mut d = Download::new("https://x/a.mkv", "a.mkv", 0);
        assert!(d.fraction_done().abs() < f32::EPSILON);
        d.total_bytes = Some(100);
        d.downloaded_bytes = 150;
        assert!((d.fraction_done() - 1.0).abs() < f32::EPSILON);
        assert_eq!(d.category(), FileCategory::Video);
    }
}
