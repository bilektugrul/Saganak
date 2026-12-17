//! A backup file: the settings and the download list, so both can be carried to another install.

use saganak_domain::download::{Download, Status, StorageKind, StorageTarget};
use saganak_domain::output::OutputSpec;
use saganak_domain::request::{RequestOptions, StreamChoice};
use saganak_domain::settings::Settings;
use serde::{Deserialize, Serialize};

const APP: &str = "saganak";
const VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
struct File {
    app: String,
    version: u32,
    settings: Option<Settings>,
    #[serde(default)]
    downloads: Vec<Item>,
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
        }
    }
}

impl From<&Download> for Item {
    fn from(d: &Download) -> Self {
        Self {
            url: d.url.clone(),
            file_name: d.file_name.clone(),
            user_named: d.user_named,
            finished: d.status == Status::Completed,
            total_bytes: d.total_bytes,
            mime_type: d.mime_type.clone(),
            connections: d.connections,
            speed_limit: d.speed_limit,
            stream: d.stream.clone(),
            storage_kind: d.storage.kind.as_str().to_owned(),
            dir_ref: d.storage.dir_ref.clone(),
            category_subfolder: d.storage.category_subfolder,
            own_folder: d.storage.own_folder,
            file_ref: d.file_ref.clone().filter(|_| d.status == Status::Completed),
            options: d.options.clone(),
            created_at: d.created_at,
            finished_at: d.finished_at,
            mirrors: d.mirrors.clone(),
            queue: d.queue.clone(),
            output: d.output.clone(),
        }
    }
}

impl Item {
    /// A finished one comes back as a record; an unfinished one paused, to start over from the beginning.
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

pub fn write(settings: Option<&Settings>, downloads: &[Download]) -> String {
    let file = File {
        app: APP.to_owned(),
        version: VERSION,
        settings: settings.cloned(),
        downloads: downloads.iter().map(Item::from).collect(),
    };
    serde_json::to_string_pretty(&file).unwrap_or_default()
}

/// What a backup holds, read without changing anything.
pub struct Contents {
    pub settings: Option<Settings>,
    pub downloads: Vec<Download>,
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
            .filter(|i| !i.url.is_empty())
            .map(|i| i.into_download(now))
            .collect(),
    })
}
