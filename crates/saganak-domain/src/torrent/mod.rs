//! Torrent downloads: what is stored about them and what is read from a `.torrent` file.

pub mod budget;
mod files;
pub mod filter;
mod hash;
pub mod layout;
pub mod magnet;
mod meta;
pub mod names;
mod path;
pub mod queue;
pub mod share;
pub mod tiers;
pub mod trackers;
pub mod transition;
pub mod upload_cap;

use serde::{Deserialize, Serialize};

pub use files::{FileDone, FileReceipt, SeedCounters, TorrentFiles};
pub use hash::{InfoHash, hex};
pub use meta::{TorrentFile, TorrentMeta};
pub use path::RelPath;

use crate::download::{Status, StorageTarget};
use crate::files::{FileCategory, category_of};

text_enum! {
    #[derive(Default)]
    pub enum FilePriority {
        Skip = "SKIP",
        #[default]
        Normal = "NORMAL",
        High = "HIGH",
        Maximum = "MAXIMUM",
    }
}

text_enum! {
    /// Whether a torrent's files go in a folder named after it.
    #[derive(Default)]
    pub enum ContentLayout {
        Original = "ORIGINAL",
        #[default]
        Subfolder = "SUBFOLDER",
        NoSubfolder = "NO_SUBFOLDER",
    }
}

text_enum! {
    /// What happens when a sharing limit is reached.
    #[derive(Default)]
    pub enum LimitAction {
        #[default]
        StopSeeding = "STOP_SEEDING",
        Remove = "REMOVE",
        RemoveWithFiles = "REMOVE_WITH_FILES",
        SuperSeed = "SUPER_SEED",
    }
}

text_enum! {
    /// Where a newly added torrent stops by itself.
    #[derive(Default)]
    pub enum StopCondition {
        #[default]
        Nothing = "NONE",
        Metadata = "METADATA",
        Checked = "CHECKED",
    }
}

text_enum! {
    /// How a torrent came in.
    #[derive(Default)]
    pub enum TorrentOrigin {
        #[default]
        File = "FILE",
        Url = "URL",
        Magnet = "MAGNET",
        Rss = "RSS",
        Watch = "WATCH",
        Created = "CREATED",
        Extension = "EXTENSION",
        Remote = "REMOTE",
        Search = "SEARCH",
        Import = "IMPORT",
        Api = "API",
    }
}

text_enum! {
    /// Encrypting connections to other peers.
    #[derive(Default)]
    pub enum Encryption {
        #[default]
        Prefer = "PREFER",
        Require = "REQUIRE",
        Off = "OFF",
    }
}

text_enum! {
    /// How peers are reached; the UDP-based protocol is offered but not the default.
    #[derive(Default)]
    pub enum PeerProtocol {
        #[default]
        Tcp = "TCP",
        TcpAndUtp = "TCP_AND_UTP",
        Utp = "UTP",
    }
}

text_enum! {
    /// How torrents use the proxy: when it can carry them, always (waiting when there is none), only for trackers,
    /// or never.
    #[derive(Default)]
    pub enum TorrentProxy {
        #[default]
        IfSocks = "IF_SOCKS",
        Required = "REQUIRED",
        TrackersOnly = "TRACKERS_ONLY",
        Never = "NEVER",
    }
}

text_enum! {
    /// Adding a torrent that is already in the list: merge its trackers into the existing one or not.
    #[derive(Default)]
    pub enum MergeTrackers {
        #[default]
        Ask = "ASK",
        Always = "ALWAYS",
        Never = "NEVER",
    }
}

text_enum! {
    /// Whether a finished torrent is shared with others.
    #[derive(Default)]
    pub enum ShareAfter {
        #[default]
        Ask = "ASK",
        Always = "ALWAYS",
        Never = "NEVER",
    }
}

text_enum! {
    /// What "this session" counts from in a torrent's details.
    #[derive(Default)]
    pub enum SessionFrom {
        #[default]
        Opened = "OPENED",
        /// Pausing and resuming starts it over.
        Started = "STARTED",
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PieceOrder {
    #[default]
    Default,
    /// From the start, for watching while downloading; `first_last` fetches the first and last pieces first.
    Sequential { first_last: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShareLimits {
    pub ratio_percent: Option<u32>,
    pub seeding_minutes: Option<u32>,
    pub inactive_minutes: Option<u32>,
    pub other_seeds: Option<u32>,
    #[serde(deserialize_with = "crate::lenient::or_default")]
    pub action: LimitAction,
    /// Stop only when every set limit is reached; off, the first one reached stops it.
    pub match_all: bool,
}

impl Default for ShareLimits {
    fn default() -> Self {
        Self {
            ratio_percent: None,
            seeding_minutes: None,
            inactive_minutes: None,
            other_seeds: None,
            action: LimitAction::StopSeeding,
            match_all: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ShareChoice {
    #[default]
    Global,
    Unlimited,
    Own(ShareLimits),
}

/// Why a finished torrent isn't being shared.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SeedStop {
    AwaitingConsent,
    Declined,
    User,
    PauseAll,
    Limit(LimitHit),
    /// The network rule for sharing is closed here.
    Metered,
    Background,
    Waiting,
    FilesChanged,
    /// The app it was imported from is open, and its files would get new names.
    OtherAppOpen,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LimitHit {
    Ratio,
    SeedingTime,
    Inactive,
    OtherSeeds,
}

/// Why a torrent waits instead of running; kept so the card says the same after a restart.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum WaitReason {
    Network,
    BindUnsupported,
    ProxyUnsupported,
    ProxyMissing,
    AdapterGone,
    PortBusy,
    DiskAlmostFull,
    DiskGone,
    NoFilesSelected,
    ForeignFiles,
    NeedsCertificate,
    I2pMissing,
    /// The app it was imported from still has its files open.
    OtherAppOpen,
}

/// Where a torrent's files are being moved, and what it goes back to afterwards.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Moving {
    pub to: StorageTarget,
    pub before: Status,
    /// The download is only told as finished once its files are there.
    #[serde(default)]
    pub finishing: bool,
}

/// A file or folder that is getting another name, kept so that a rename the app's end interrupts goes on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Renaming {
    pub path: String,
    pub name: String,
}

/// What is kept about a torrent download: small and rarely changing. Per-file state lives in [`TorrentFiles`].
#[allow(clippy::struct_excessive_bools)]
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TorrentSpec {
    #[serde(deserialize_with = "crate::lenient::value_or_default")]
    pub hash: Option<InfoHash>,
    pub name: String,
    pub private: bool,
    pub piece_length: u32,
    pub pieces: u32,
    pub files: u32,
    pub root_name: Option<String>,
    #[serde(deserialize_with = "crate::lenient::or_default")]
    pub layout: ContentLayout,
    #[serde(deserialize_with = "crate::lenient::value_or_default")]
    pub order: PieceOrder,
    #[serde(deserialize_with = "crate::lenient::or_default")]
    pub stop_after: StopCondition,
    pub extra_trackers: Vec<Vec<String>>,
    pub removed_trackers: Vec<String>,
    pub web_seeds: Vec<String>,
    pub peers: Vec<String>,
    /// Bytes per second; 0 for no limit. The download limit is the download's own `speed_limit`.
    pub upload_limit: u64,
    /// 0 follows the settings.
    pub peer_limit: u16,
    #[serde(deserialize_with = "crate::lenient::value_or_default")]
    pub share: ShareChoice,
    #[serde(deserialize_with = "crate::lenient::value_or_default")]
    pub seed_stop: Option<SeedStop>,
    #[serde(deserialize_with = "crate::lenient::value_or_default")]
    pub wait: Option<WaitReason>,
    pub force_start: bool,
    pub pause_after_check: bool,
    pub files_unverified: bool,
    #[serde(deserialize_with = "crate::lenient::or_default")]
    pub origin: TorrentOrigin,
    pub comment: Option<String>,
    pub created_by: Option<String>,
    pub creation_date: Option<i64>,
    /// The user accepted files already on disk as the torrent's.
    pub use_existing: bool,
    /// Whether its unfinished files end with `.part`; set when it first starts.
    pub part_ext: Option<bool>,
    /// Added with "Skip hash check".
    pub assume_complete: bool,
    pub super_seed: bool,
    /// Where its files go once they are all here; until then they are in the folder for unfinished torrents.
    #[serde(deserialize_with = "crate::lenient::value_or_default")]
    pub move_to: Option<StorageTarget>,
    /// Its files are on the way to another folder.
    #[serde(deserialize_with = "crate::lenient::value_or_default")]
    pub moving: Option<Moving>,
    #[serde(deserialize_with = "crate::lenient::value_or_default")]
    pub renaming: Option<Renaming>,
    /// When the files last came to another folder, which may have dated them anew.
    pub moved_at: Option<i64>,
}

/// The category of the largest selected file, for the list's icon and filters.
pub fn torrent_category(meta: &TorrentMeta, priorities: &[FilePriority]) -> FileCategory {
    meta.files
        .iter()
        .enumerate()
        .filter(|(i, f)| !f.padding && priorities.get(*i).is_none_or(|p| *p != FilePriority::Skip))
        .max_by_key(|(_, f)| f.size)
        .map_or(FileCategory::Other, |(_, f)| category_of(f.path.file_name(), None))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn info_hash_hex_and_base32_round_trip() {
        let bytes: [u8; 20] = std::array::from_fn(|i| u8::try_from(i * 13).unwrap_or(0));
        let hash = InfoHash::v1(bytes);
        assert_eq!(InfoHash::from_hex(&hash.key()), Some(hash));
        assert_eq!(hash.key().len(), 40);
        assert_eq!(
            InfoHash::from_base32("MFRGGZDFMZTWQ2LKNNWG23TPOBYXE43U"),
            InfoHash::from_hex("6162636465666768696a6b6c6d6e6f7071727374")
        );
        assert_eq!(InfoHash::from_base32("not base32"), None);
        assert_eq!(InfoHash::from_hex("zz"), None);
        let hybrid = InfoHash {
            v1: Some(bytes),
            v2: Some([7; 32]),
        };
        let json = serde_json::to_string(&hybrid).expect("it writes");
        assert!(json.starts_with('"') && json.contains(':'));
        assert_eq!(serde_json::from_str::<InfoHash>(&json).ok(), Some(hybrid));
        assert_eq!(hybrid.key(), hash.key());
    }

    #[test]
    fn rel_path_parts_round_trip() {
        let path = RelPath::from_parts(&["Show", "Season 1", "e01.mkv"]);
        assert_eq!(path.as_str(), "Show/Season 1/e01.mkv");
        assert_eq!(path.parts().collect::<Vec<_>>(), ["Show", "Season 1", "e01.mkv"]);
        assert_eq!(path.parent(), Some("Show/Season 1"));
        assert_eq!(path.file_name(), "e01.mkv");
        assert_eq!(RelPath::from_parts(&["a.bin"]).parent(), None);
        assert_eq!(
            serde_json::to_string(&path).expect("it writes"),
            "\"Show/Season 1/e01.mkv\""
        );
    }

    #[test]
    fn spec_defaults_and_unknown_values() {
        let spec: TorrentSpec = serde_json::from_str("{}").expect("it reads");
        assert_eq!(spec, TorrentSpec::default());
        assert_eq!(spec.layout, ContentLayout::Subfolder);
        let spec: TorrentSpec = serde_json::from_str(
            r#"{"name":"x","layout":"WEIRD","order":"Shuffled","share":{"Own":{"action":"EXPLODE"}},
                "seed_stop":"Bored","wait":"Moon","origin":"SPACE","hash":"nope"}"#,
        )
        .expect("it reads");
        assert_eq!(spec.name, "x");
        assert_eq!(spec.layout, ContentLayout::Subfolder);
        assert_eq!(spec.order, PieceOrder::Default);
        assert_eq!(
            spec.share,
            ShareChoice::Own(ShareLimits {
                action: LimitAction::StopSeeding,
                ..ShareLimits::default()
            })
        );
        assert_eq!((spec.seed_stop, spec.wait, spec.hash), (None, None, None));
        assert_eq!(spec.origin, TorrentOrigin::File);
        let written = TorrentSpec {
            order: PieceOrder::Sequential { first_last: true },
            seed_stop: Some(SeedStop::Limit(LimitHit::Ratio)),
            ..TorrentSpec::default()
        };
        let json = serde_json::to_string(&written).expect("it writes");
        assert_eq!(serde_json::from_str::<TorrentSpec>(&json).ok(), Some(written));
    }

    #[test]
    fn per_file_lists_keep_their_positions() {
        let files: TorrentFiles =
            serde_json::from_str(r#"{"priorities":["HIGH","LATER","SKIP"],"done":["DONE","SOON"]}"#).expect("it reads");
        assert_eq!(
            files.priorities,
            [FilePriority::High, FilePriority::Normal, FilePriority::Skip]
        );
        assert_eq!(files.done, [FileDone::Done, FileDone::NotDone]);
    }

    #[test]
    fn category_follows_the_largest_selected_file() {
        let file = |name: &str, size| TorrentFile {
            path: RelPath::from_parts(&["pack", name]),
            size,
            offset: 0,
            padding: false,
            attr: None,
        };
        let meta = TorrentMeta {
            hash: InfoHash::v1([0; 20]),
            name: "pack".into(),
            total: 0,
            piece_length: 16_384,
            pieces: 1,
            private: false,
            files: vec![file("movie.mkv", 900), file("song.mp3", 100)],
            trackers: Vec::new(),
            web_seeds: Vec::new(),
            comment: None,
            created_by: None,
            creation_date: None,
            source: None,
        };
        assert_eq!(torrent_category(&meta, &[]), FileCategory::Video);
        assert_eq!(
            torrent_category(&meta, &[FilePriority::Skip, FilePriority::Normal]),
            FileCategory::Music
        );
    }
}
