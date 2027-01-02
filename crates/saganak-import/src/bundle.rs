use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt;
use std::net::IpAddr;
use std::path::PathBuf;

use saganak_domain::checksum::Checksum;
use saganak_domain::import::{App, SecretKind, SettingKey, Unsupported};
use saganak_domain::request::RequestOptions;
use saganak_domain::segments::SegmentState;
use saganak_domain::settings::Settings;
use saganak_domain::site_rules::SiteRule;
use saganak_domain::torrent::{FilePriority, PieceOrder, SeedCounters, ShareChoice, StopCondition};
use serde::Serialize;

use crate::{ReadError, input};

/// Everything one app holds. It has no `Debug`: addresses may carry keys.
#[derive(Default)]
pub struct Bundle {
    pub app: App,
    pub torrents: Vec<TorrentItem>,
    pub downloads: Vec<HttpItem>,
    pub queues: Vec<QueueItem>,
    pub settings: Vec<SettingItem>,
    pub rules: Vec<SiteRule>,
    pub banned: Vec<IpAddr>,
    pub secrets: Vec<SecretItem>,
    pub unsupported: BTreeMap<Unsupported, u32>,
    /// Entries that couldn't be read, by file or entry name; never an address.
    pub damaged: Vec<String>,
}

impl Bundle {
    pub fn new(app: App) -> Self {
        Self { app, ..Self::default() }
    }

    pub(crate) fn leave_out(&mut self, what: Unsupported, count: usize) {
        if count > 0 {
            let sum = self.unsupported.entry(what).or_default();
            *sum = sum.saturating_add(u32::try_from(count).unwrap_or(u32::MAX));
        }
    }

    /// How a torrent's pieces are fetched; the ends first is only possible together with an order.
    pub(crate) fn piece_order(&mut self, in_order: bool, ends_first: bool) -> PieceOrder {
        if in_order {
            PieceOrder::Sequential { first_last: ends_first }
        } else {
            self.leave_out(Unsupported::EndsFirst, usize::from(ends_first));
            PieceOrder::Default
        }
    }

    /// Adds a setting whose only field gets `value`.
    pub(crate) fn set(&mut self, key: SettingKey, value: impl Serialize) {
        if let (Some(field), Ok(value)) = (key.fields().first(), serde_json::to_value(value)) {
            self.settings.push(SettingItem {
                key,
                fields: [((*field).to_owned(), value)].into_iter().collect(),
            });
        }
    }

    /// Adds a setting of several fields, with what `change` makes of the defaults.
    pub(crate) fn set_with(&mut self, key: SettingKey, change: impl FnOnce(&mut Settings)) {
        let mut settings = Settings::default();
        change(&mut settings);
        let Ok(serde_json::Value::Object(mut all)) = serde_json::to_value(&settings) else {
            return;
        };
        all.retain(|name, _| key.fields().contains(&name.as_str()));
        self.settings.push(SettingItem { key, fields: all });
    }
}

pub enum TorrentSource {
    /// A file of the app's, read when it is needed: thousands of them would fill the memory.
    File(PathBuf),
    Bytes(Vec<u8>),
    Magnet(String),
}

impl TorrentSource {
    /// The torrent file; `None` for a magnet link.
    pub fn read(&self) -> Result<Option<Cow<'_, [u8]>>, ReadError> {
        Ok(match self {
            Self::File(path) => Some(Cow::Owned(input::bytes(path, input::MOST)?)),
            Self::Bytes(bytes) => Some(Cow::Borrowed(bytes)),
            Self::Magnet(_) => None,
        })
    }
}

pub struct TorrentItem {
    /// The app's own id for it.
    pub key: String,
    pub name: String,
    pub source: TorrentSource,
    /// The trackers it has now; `None` for the ones in its file.
    pub trackers: Option<Vec<Vec<String>>>,
    pub web_seeds: Vec<String>,
    /// The folder its files are in now.
    pub folder: Option<String>,
    /// The folder they go to once finished, when that is another one.
    pub later: Option<String>,
    /// Names the files have now, by their place in the torrent, relative to the folder.
    pub on_disk: BTreeMap<u32, String>,
    /// Nothing tells where its files are: they are looked for by their names in the folder the user shows.
    pub loose: bool,
    /// The folder is the torrent's own, so its files are in it directly.
    pub own_folder: bool,
    /// Which pieces are there as the app noted it, one bit each, the first one highest.
    pub have: Option<Vec<u8>>,
    pub priorities: Vec<FilePriority>,
    /// What the files past those get.
    pub rest: FilePriority,
    pub counters: SeedCounters,
    /// Bytes per second; 0 for no limit.
    pub down_limit: u64,
    pub up_limit: u64,
    pub peer_limit: u16,
    pub share: ShareChoice,
    pub stop_after: StopCondition,
    pub pieces: PieceOrder,
    pub comment: Option<String>,
    /// Unix milliseconds.
    pub added: Option<i64>,
    pub finished: Option<i64>,
    pub order: Option<i64>,
    pub queue: Option<String>,
    /// From a private window; its name stays out of reports.
    pub private: bool,
}

impl TorrentItem {
    pub fn new(key: String, name: String, source: TorrentSource) -> Self {
        Self {
            key,
            name,
            source,
            trackers: None,
            web_seeds: Vec::new(),
            folder: None,
            later: None,
            on_disk: BTreeMap::new(),
            loose: false,
            own_folder: false,
            have: None,
            priorities: Vec::new(),
            rest: FilePriority::Normal,
            counters: SeedCounters::default(),
            down_limit: 0,
            up_limit: 0,
            peer_limit: 0,
            share: ShareChoice::Global,
            stop_after: StopCondition::Nothing,
            pieces: PieceOrder::Default,
            comment: None,
            added: None,
            finished: None,
            order: None,
            queue: None,
            private: false,
        }
    }
}

pub enum HttpState {
    Finished,
    /// Finished, but the user moved the file away.
    MovedAway,
    Unfinished(Option<Partial>),
}

pub struct Partial {
    pub file: PathBuf,
    pub segments: Vec<SegmentState>,
}

pub struct HttpItem {
    pub key: String,
    pub url: String,
    pub final_url: Option<String>,
    /// Where the finished file is or will be; only a name when the app's folder isn't known.
    pub path: String,
    pub size: Option<u64>,
    pub state: HttpState,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    /// Without cookies and credentials, which are among the secrets.
    pub options: RequestOptions,
    pub connections: Option<u16>,
    pub speed_limit: u64,
    pub mirrors: Vec<String>,
    pub checksum: Option<Checksum>,
    pub added: Option<i64>,
    pub finished: Option<i64>,
    pub active_ms: u64,
    pub order: Option<i64>,
    pub queue: Option<String>,
    /// From a private window; its name stays out of reports.
    pub private: bool,
}

impl HttpItem {
    pub fn new(key: String, url: String, path: String) -> Self {
        Self {
            key,
            url,
            final_url: None,
            path,
            size: None,
            state: HttpState::Unfinished(None),
            etag: None,
            last_modified: None,
            options: RequestOptions::default(),
            connections: None,
            speed_limit: 0,
            mirrors: Vec::new(),
            checksum: None,
            added: None,
            finished: None,
            active_ms: 0,
            order: None,
            queue: None,
            private: false,
        }
    }
}

pub struct QueueItem {
    pub name: String,
    pub max: Option<u8>,
    /// Made from a category rather than a queue.
    pub from_category: bool,
}

/// New values for a setting's fields, under their names in [`Settings`].
pub struct SettingItem {
    pub key: SettingKey,
    pub fields: serde_json::Map<String, serde_json::Value>,
}

/// A password or cookies; never printed or stored with the import's records.
#[derive(Clone)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn reveal(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("***")
    }
}

pub struct SecretItem {
    pub kind: SecretKind,
    /// The download's key for cookies, the user name for a proxy.
    pub of: String,
    pub value: Secret,
}
