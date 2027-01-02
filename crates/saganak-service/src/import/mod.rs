//! Importing what another download manager holds: finding it, showing what would come in, and adding it paused. Files
//! of the other app stay as they are until the user starts a download.

mod apply;
mod folders;
mod http;
mod plan;
mod roots;
mod settings;
mod texts;
mod undo;
mod values;

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use saganak_domain::download::{DownloadId, StorageTarget};
use saganak_domain::import::{App, SecretKind, SettingKey, Unsupported};
pub use saganak_import::{Bundle, Found, Place, ReadError};
use serde::{Deserialize, Serialize};

pub use self::apply::Progress;
pub(crate) use self::folders::Folders;
pub use self::folders::MissingFolder;
#[cfg(feature = "torrent")]
pub(crate) use self::folders::reachable;
pub(crate) use self::plan::Ready;
#[cfg(feature = "torrent")]
pub(crate) use self::plan::{Planned, Seen, ticked};
pub use self::settings::SettingChange;
pub use self::texts::{read_error_text, unsupported_text};
pub use self::undo::UndoReport;
use crate::DownloadService;

/// What can be left out as a whole.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Part {
    UnfinishedTorrents,
    FinishedTorrents,
    UnfinishedDownloads,
    FinishedDownloads,
    Queues,
    /// Queues made from categories.
    Categories,
    Rules,
    Banned,
}

/// What the user chose to import.
#[derive(Clone, Debug, Default)]
pub struct Choices {
    pub parts: BTreeSet<Part>,
    pub settings: BTreeSet<SettingKey>,
    pub secrets: BTreeSet<SecretKind>,
    /// Entries turned off although they are on at first, and the other way around.
    pub skip: HashSet<String>,
    pub take: HashSet<String>,
    /// Folders that are somewhere else now: there, here.
    pub folders: Vec<(String, String)>,
    /// Check every file before going on, whatever the app says is there.
    pub check_all: bool,
    /// Where the files of torrents are that don't say so themselves.
    pub place: Option<StorageTarget>,
    /// Torrents whose files that weren't found aren't downloaded.
    pub skip_absent: HashSet<String>,
}

/// What becomes of an entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Goes on from this percentage.
    Resumes(u8),
    /// Its files are checked first: `found` of `wanted` are there.
    Checked {
        found: u32,
        wanted: u32,
    },
    StartsOver,
    Finished,
    /// Finished, but its file is gone.
    RecordOnly,
    Skipped(Why),
}

/// Why an entry can't be imported.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Why {
    Listed,
    InDeleted,
    SamePlace,
    Larger,
    NoFolder,
    BadName,
    V2Only,
    Damaged,
    Unsupported,
    NotSaved,
}

#[derive(Clone, Debug)]
pub struct PlanItem {
    pub key: String,
    pub name: String,
    pub part: Part,
    pub size: Option<u64>,
    pub outcome: Outcome,
    /// Whether it is on at first.
    pub ticked: bool,
    pub private: bool,
    /// Files of a torrent that aren't in its folder, the first hundred.
    pub absent: Vec<String>,
}

impl PlanItem {
    /// Whether it comes in with these choices.
    pub fn chosen(&self, choices: &Choices) -> bool {
        !matches!(self.outcome, Outcome::Skipped(_))
            && choices.parts.contains(&self.part)
            && if self.ticked {
                !choices.skip.contains(&self.key)
            } else {
                choices.take.contains(&self.key)
            }
    }
}

#[derive(Clone, Debug, Default)]
pub struct ImportPlan {
    pub items: Vec<PlanItem>,
    pub missing: Vec<MissingFolder>,
    /// Settings that would change.
    pub settings: Vec<SettingChange>,
    /// Some torrents belong to private trackers.
    pub private_trackers: bool,
}

/// An entry that stayed behind.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeftOut {
    /// Empty for one from a private window.
    pub name: String,
    pub why: Why,
}

/// What an import did; kept to be shown and saved later, so it holds no address and nothing secret.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ImportReport {
    pub torrents: usize,
    pub downloads: usize,
    pub queues: usize,
    pub settings: usize,
    pub rules: usize,
    pub left_out: Vec<LeftOut>,
    pub damaged: Vec<String>,
    pub unsupported: BTreeMap<Unsupported, u32>,
    pub stopped: bool,
    /// The unfinished ones, to start them together.
    #[serde(skip)]
    pub unfinished: Vec<DownloadId>,
}

impl ImportReport {
    pub fn added(&self) -> usize {
        self.torrents + self.downloads
    }
}

pub struct LastImport {
    pub app: App,
    pub place: String,
    pub at: i64,
    pub finished: bool,
    pub report: ImportReport,
}

/// An app's data as it was read, with what its torrents turned out to hold.
pub struct Import {
    pub found: Found,
    pub bundle: Bundle,
    #[cfg(feature = "torrent")]
    pub(crate) metas: Vec<std::sync::OnceLock<Result<Arc<saganak_domain::torrent::TorrentMeta>, Why>>>,
}

impl Import {
    pub fn new(found: Found, bundle: Bundle) -> Self {
        #[cfg(feature = "torrent")]
        let metas = std::iter::repeat_with(std::sync::OnceLock::new)
            .take(bundle.torrents.len())
            .collect();
        Self {
            found,
            bundle,
            #[cfg(feature = "torrent")]
            metas,
        }
    }

    pub fn app(&self) -> App {
        self.found.app
    }
}

/// What the user picked, read already.
fn picked(app: App, name: String, bundle: Bundle) -> Arc<Import> {
    let found = Found {
        app,
        place: Place::File(name.into()),
    };
    Arc::new(Import::new(found, bundle))
}

/// These read other apps' folders, which takes a while: not for the interface's thread.
impl DownloadService {
    /// The apps on this computer whose data can be read.
    pub fn import_sources(&self) -> Vec<Found> {
        saganak_import::find(&roots::roots())
    }

    /// What a folder or file the user picked is.
    pub fn import_recognise(&self, path: &Path) -> Option<Found> {
        saganak_import::recognise(path, &roots::roots())
    }

    pub fn import_read(&self, found: &Found, stop: &AtomicBool) -> Result<Arc<Import>, ReadError> {
        let scratch = self.inner.platform.cache_dir();
        let bundle = saganak_import::read(found, &scratch, &|| stop.load(Ordering::Relaxed))?;
        Ok(Arc::new(Import::new(found.clone(), bundle)))
    }

    /// A list, a torrent file or an app's exported list by its name and content.
    pub fn import_bytes(&self, name: &str, bytes: Vec<u8>) -> Result<Arc<Import>, ReadError> {
        let bundle = saganak_import::read_bytes(name, bytes, &|| false)?;
        Ok(picked(bundle.app, name.to_owned(), bundle))
    }

    /// Torrent files taken out of an app that keeps the rest to itself.
    pub fn import_torrents(&self, app: App, files: Vec<(String, Vec<u8>)>) -> Arc<Import> {
        picked(app, String::new(), saganak_import::torrents(app, files))
    }

    /// Whether the app is running, so that its files may still change.
    pub fn import_source_running(&self, app: App) -> bool {
        self.inner.platform.running(app.programs())
    }

    pub fn last_import(&self) -> Option<LastImport> {
        let row = self.inner.db.imports().last().ok().flatten()?;
        Some(LastImport {
            app: row.app.parse().unwrap_or_default(),
            place: row.place,
            at: row.at,
            finished: row.finished,
            report: serde_json::from_str(&row.report).unwrap_or_default(),
        })
    }
}
