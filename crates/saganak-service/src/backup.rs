//! A backup file: the settings, the download list and the statistics, to be carried to another install.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use saganak_domain::download::{DEVICE_SCHEME, Download, Status, StorageKind, StorageTarget};
use saganak_domain::import::Adopt;
use saganak_domain::output::OutputSpec;
use saganak_domain::request::{RequestOptions, StreamChoice};
use saganak_domain::settings::Settings;
use saganak_domain::stats::{FileRow, TrafficRow};
use saganak_domain::torrent::{SeedStop, TorrentSpec};
use serde::{Deserialize, Serialize};

const APP: &str = "saganak";
const VERSION: u32 = 1;
/// Torrent files past this total are left out; their downloads get the list from peers again.
const MAX_TORRENT_BYTES: usize = 10 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
struct Blob {
    hash: String,
    bytes: String,
}

/// Everything the statistics are made of.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct StatsRows {
    pub traffic: Vec<TrafficRow>,
    pub files: Vec<FileRow>,
}

#[derive(Serialize, Deserialize)]
struct File {
    app: String,
    version: u32,
    settings: Option<Settings>,
    #[serde(default)]
    downloads: Vec<Item>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    torrents: Vec<Blob>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    stats: Option<StatsRows>,
}

/// What is kept of a download: enough to list a finished one and to start an unfinished one again.
#[allow(clippy::struct_excessive_bools)]
#[derive(Serialize, Deserialize)]
#[serde(default)]
struct Item {
    url: String,
    file_name: String,
    user_named: bool,
    finished: bool,
    total_bytes: Option<u64>,
    mime_type: Option<String>,
    connections: u16,
    speed_limit: u64,
    stream: Option<StreamChoice>,
    storage_kind: String,
    dir_ref: Option<String>,
    category_subfolder: bool,
    own_folder: bool,
    file_ref: Option<String>,
    options: RequestOptions,
    created_at: i64,
    finished_at: Option<i64>,
    mirrors: Vec<String>,
    queue: Option<String>,
    #[serde(default, skip_serializing_if = "OutputSpec::is_default")]
    output: OutputSpec,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    torrent: Option<TorrentSpec>,
    /// Its files still belong to another app, whoever brings the record back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    adopt: Option<Box<Adopt>>,
}

impl Default for Item {
    fn default() -> Self {
        Self {
            url: String::new(),
            file_name: String::new(),
            user_named: false,
            finished: false,
            total_bytes: None,
            mime_type: None,
            connections: Download::DEFAULT_CONNECTIONS,
            speed_limit: 0,
            stream: None,
            storage_kind: StorageKind::Default.as_str().to_owned(),
            dir_ref: None,
            category_subfolder: false,
            own_folder: false,
            file_ref: None,
            options: RequestOptions::default(),
            created_at: 0,
            finished_at: None,
            mirrors: Vec::new(),
            queue: None,
            output: OutputSpec::default(),
            torrent: None,
            adopt: None,
        }
    }
}

impl From<&Download> for Item {
    fn from(d: &Download) -> Self {
        Self {
            url: d.url.clone(),
            file_name: d.file_name.clone(),
            user_named: d.user_named,
            finished: matches!(d.status, Status::Completed | Status::Seeding),
            total_bytes: d.total_bytes,
            mime_type: d.mime_type.clone(),
            connections: d.connections,
            speed_limit: d.speed_limit,
            stream: d.stream.clone(),
            storage_kind: d.storage.kind.as_str().to_owned(),
            dir_ref: d.storage.dir_ref.clone(),
            category_subfolder: d.storage.category_subfolder,
            own_folder: d.storage.own_folder,
            file_ref: d
                .file_ref
                .clone()
                .filter(|_| matches!(d.status, Status::Completed | Status::Seeding)),
            options: d.options.clone(),
            created_at: d.created_at,
            finished_at: d.finished_at,
            mirrors: d.mirrors.clone(),
            queue: d.queue.clone(),
            output: d.output.clone(),
            torrent: d.torrent.clone(),
            adopt: d.adopt.clone().filter(|a| a.part.is_none()),
        }
    }
}

impl Item {
    /// The rest of a file from a device can only be fetched by the install it was offered to.
    fn can_return(&self) -> bool {
        self.finished || !self.url.starts_with(DEVICE_SCHEME)
    }

    /// A finished one comes back as a record; an unfinished one paused, to start over from the beginning. A finished
    /// torrent doesn't share until its files are checked on this machine.
    fn into_download(self, now: i64) -> Download {
        let mut d = Download::new(
            self.url,
            self.file_name,
            if self.created_at > 0 { self.created_at } else { now },
        );
        d.user_named = self.user_named;
        d.total_bytes = self.total_bytes;
        d.mime_type = self.mime_type;
        d.connections = self.connections.clamp(1, 32);
        d.speed_limit = self.speed_limit;
        d.stream = self.stream;
        d.storage = StorageTarget {
            kind: self.storage_kind.parse().unwrap_or(StorageKind::Default),
            dir_ref: self.dir_ref,
            sub_dir: None,
            category_subfolder: self.category_subfolder,
            own_folder: self.own_folder,
        };
        d.options = self.options;
        d.mirrors = self.mirrors;
        d.queue = self.queue;
        d.output = self.output;
        d.adopt = self.adopt;
        d.torrent = self.torrent.map(|mut t| {
            t.wait = None;
            t.force_start = false;
            t.seed_stop = self.finished.then_some(SeedStop::User);
            t.files_unverified = self.finished;
            t.moving = None;
            t.renaming = None;
            t
        });
        if self.finished {
            d.status = Status::Completed;
            d.downloaded_bytes = self.total_bytes.unwrap_or(0);
            d.file_ref = self.file_ref;
            d.finished_at = self.finished_at;
        } else {
            d.status = Status::Paused;
        }
        d
    }
}

/// `torrents` holds each torrent file by its hash key.
pub fn write(
    settings: Option<&Settings>,
    downloads: &[Download],
    torrents: &[(String, Vec<u8>)],
    stats: Option<StatsRows>,
) -> String {
    let mut total = 0;
    let blobs = torrents
        .iter()
        .filter(|(_, bytes)| {
            total += bytes.len();
            total <= MAX_TORRENT_BYTES
        })
        .map(|(hash, bytes)| Blob {
            hash: hash.clone(),
            bytes: STANDARD.encode(bytes),
        })
        .collect();
    let file = File {
        app: APP.to_owned(),
        version: VERSION,
        settings: settings.cloned(),
        downloads: downloads.iter().map(Item::from).filter(Item::can_return).collect(),
        torrents: blobs,
        stats,
    };
    serde_json::to_string(&file).unwrap_or_default()
}

/// What a backup holds, read without changing anything.
pub struct Contents {
    pub settings: Option<Settings>,
    pub downloads: Vec<Download>,
    /// Torrent files by hash key.
    pub torrents: Vec<(String, Vec<u8>)>,
    /// `None` in a backup made before it carried them.
    pub stats: Option<StatsRows>,
}

#[derive(Debug, thiserror::Error)]
pub enum BackupError {
    #[error("not a Sağanak backup")]
    NotABackup,
    #[error("made by a newer Sağanak (version {0})")]
    TooNew(u32),
}

pub fn read(text: &str, now: i64) -> Result<Contents, BackupError> {
    let file: File = serde_json::from_str(text).map_err(|_| BackupError::NotABackup)?;
    if file.app != APP {
        return Err(BackupError::NotABackup);
    }
    if file.version > VERSION {
        return Err(BackupError::TooNew(file.version));
    }
    Ok(Contents {
        settings: file.settings,
        downloads: file
            .downloads
            .into_iter()
            .filter(|i| !i.url.is_empty() && i.can_return())
            .map(|i| i.into_download(now))
            .collect(),
        torrents: file
            .torrents
            .into_iter()
            .filter_map(|b| STANDARD.decode(b.bytes).ok().map(|bytes| (b.hash, bytes)))
            .collect(),
        stats: file.stats,
    })
}

#[cfg(test)]
mod tests {
    use saganak_domain::torrent::{InfoHash, SeedStop, TorrentSpec};

    use super::*;

    #[test]
    fn torrents_come_back_unverified_and_without_their_state() {
        let mut done = Download::new("magnet:?xt=urn:btih:aa", "Pack", 1);
        done.status = Status::Seeding;
        done.torrent = Some(TorrentSpec {
            hash: Some(InfoHash::v1([1; 20])),
            force_start: true,
            ..TorrentSpec::default()
        });
        let mut half = Download::new("magnet:?xt=urn:btih:bb", "Half", 2);
        half.status = Status::Downloading;
        half.torrent = Some(TorrentSpec {
            hash: Some(InfoHash::v1([2; 20])),
            seed_stop: Some(SeedStop::Metered),
            ..TorrentSpec::default()
        });
        let blobs = vec![("01".repeat(20), b"d4:infoe".to_vec())];
        let text = write(None, &[done, half], &blobs, None);
        let back = read(&text, 10).unwrap();
        assert_eq!(back.torrents, blobs);
        let (done, half) = (&back.downloads[0], &back.downloads[1]);
        assert_eq!(done.status, Status::Completed);
        let spec = done.torrent.as_ref().unwrap();
        assert!(spec.files_unverified && !spec.force_start);
        assert_eq!(spec.seed_stop, Some(SeedStop::User));
        assert_eq!(half.status, Status::Paused);
        let spec = half.torrent.as_ref().unwrap();
        assert!(!spec.files_unverified);
        assert_eq!(spec.seed_stop, None);
    }

    #[test]
    fn large_torrent_files_are_left_out() {
        let big = vec![0_u8; MAX_TORRENT_BYTES - 10];
        let blobs = vec![("a".into(), big), ("b".into(), vec![1; 100])];
        let back = read(&write(None, &[], &blobs, None), 0).unwrap();
        assert_eq!(back.torrents.len(), 1);
    }
}
