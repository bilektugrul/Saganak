//! Taking a torrent into the list: read it, check names, duplicates, the folder and free space, then save it.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use saganak_domain::download::{Download, DownloadId, Status, StorageKind, StorageTarget};
use saganak_domain::log::{LogCategory, LogLevel};

use saganak_domain::torrent::filter::initial_priorities;
use saganak_domain::torrent::magnet;
use saganak_domain::torrent::names::{self, NameProblem, NameRules, NameWarning};
use saganak_domain::torrent::{
    ContentLayout, FilePriority, StopCondition, TorrentFiles, TorrentMeta, TorrentOrigin, TorrentSpec, layout,
};
use saganak_engine::now_ms;
use saganak_torrent::TorrentError;

pub use super::checks::Existing;
use super::checks::{claimed, duplicate, existing_files, space_needed, writable};
use super::run::on_disk;
use super::source::TorrentSource;
use crate::service::{Inner, lock};

/// Longest full path the target system takes without trouble.
const LONG_PATH: usize = 260;

const SAVE_HISTORY: &str = "torrent.save_history";

#[derive(Debug, Clone, thiserror::Error)]
pub enum TorrentAddError {
    #[error("torrents are turned off")]
    Disabled,
    #[error("the torrent file is too large")]
    TooLarge,
    #[error("damaged torrent: {0}")]
    Damaged(String),
    #[error("BitTorrent v2-only torrents aren't supported yet")]
    V2Only,
    #[error("unsafe file name: {}", .0.path)]
    UnsafeName(NameProblem),
    #[error("this torrent is already in the list")]
    Duplicate(Existing),
    #[error("another torrent uses {0}")]
    DestinationClaimed(String),
    #[error("the folder doesn't exist: {0}")]
    FolderMissing(String),
    #[error("the folder can't be written: {0}")]
    NotWritable(String),
    #[error("not enough free space")]
    NoSpace { needed: u64, free: u64 },
    #[error("{total} files already exist")]
    ExistingFiles { found: Vec<String>, total: usize },
    #[error("{0}")]
    Fetch(String),
    #[error("{0}")]
    Lookup(String),
}

impl From<TorrentError> for TorrentAddError {
    fn from(e: TorrentError) -> Self {
        match e {
            TorrentError::V2Only => Self::V2Only,
            other => Self::Damaged(other.to_string()),
        }
    }
}

pub struct TorrentPreview {
    pub meta: Arc<TorrentMeta>,
    pub magnet: String,
    pub existing: Option<Existing>,
    pub warnings: Vec<NameWarning>,
    /// What is downloaded unless the user chooses otherwise, one per file.
    pub priorities: Vec<FilePriority>,
}

#[allow(clippy::struct_excessive_bools)]
pub struct AddTorrent {
    pub source: TorrentSource,
    /// One per file; empty selects every file.
    pub priorities: Vec<FilePriority>,
    pub renamed: BTreeMap<u32, String>,
    pub root_name: Option<String>,
    pub layout: ContentLayout,
    pub storage: StorageTarget,
    /// The folder it stays in until it is finished.
    pub incomplete_dir: Option<String>,
    pub queue: Option<String>,
    pub start: bool,
    pub top_of_queue: bool,
    pub use_existing: bool,
    pub create_folder: bool,
    pub scheduled_at: Option<i64>,
    pub origin: TorrentOrigin,
    pub stop_after: StopCondition,
}

/// The deleted record a new torrent takes the place of; one still in the list is refused.
fn replaceable(existing: Option<Existing>) -> Result<Option<DownloadId>, TorrentAddError> {
    match existing {
        Some(listed @ Existing::Listed(_)) => Err(TorrentAddError::Duplicate(listed)),
        Some(Existing::Deleted(id)) => Ok(Some(id)),
        None => Ok(None),
    }
}

impl Inner {
    pub(crate) fn preview_torrent(&self, bytes: &[u8]) -> Result<TorrentPreview, TorrentAddError> {
        let limits = self.read_limits();
        if bytes.len() > limits.max_bytes {
            return Err(TorrentAddError::TooLarge);
        }
        let meta = saganak_torrent::meta::read(bytes, &limits)?;
        let warnings = names::check(&meta.files, &NameRules::for_this_system()).map_err(TorrentAddError::UnsafeName)?;
        let existing = duplicate(&self.repo.all(), &self.repo.deleted(), &meta.hash);
        Ok(TorrentPreview {
            magnet: magnet::bare(&meta.hash, Some(&meta.name)),
            priorities: initial_priorities(&meta, &self.settings().torrent_excluded_names),
            meta: Arc::new(meta),
            existing,
            warnings,
        })
    }

    pub(super) fn torrent_dir(&self, target: &StorageTarget) -> (StorageTarget, Option<PathBuf>) {
        let mut target = target.clone();
        if target.kind == StorageKind::Default
            && let Some(dir) = self.settings().torrent_dir.filter(|d| !d.trim().is_empty())
        {
            target = StorageTarget::folder(&dir);
        }
        let dir = self.storage.local_dir(&target);
        (target, dir)
    }

    fn running_torrents_left(&self) -> u64 {
        self.repo
            .all()
            .iter()
            .filter(|d| d.torrent.is_some() && d.status.is_running())
            .map(|d| d.total_bytes.unwrap_or(0).saturating_sub(d.downloaded_bytes))
            .sum()
    }

    fn check_folder(
        &self,
        dir: &std::path::Path,
        create: bool,
        paths: &[Option<saganak_domain::torrent::RelPath>],
        wanted: &dyn Fn(usize) -> bool,
        meta: &TorrentMeta,
    ) -> Result<(), TorrentAddError> {
        let shown = dir.to_string_lossy().into_owned();
        if !dir.is_dir() {
            if !create {
                return Err(TorrentAddError::FolderMissing(shown));
            }
            std::fs::create_dir_all(dir).map_err(|_| TorrentAddError::NotWritable(shown.clone()))?;
        }
        if let Some(path) = claimed(&self.repo.all(), &shown, paths) {
            return Err(TorrentAddError::DestinationClaimed(path));
        }
        if !writable(dir) {
            return Err(TorrentAddError::NotWritable(shown));
        }
        let selected: u64 = meta
            .files
            .iter()
            .enumerate()
            .filter(|(i, _)| wanted(*i))
            .map(|(_, f)| f.size)
            .sum();
        let needed = space_needed(selected, self.running_torrents_left());
        if let Ok(free) = saganak_engine::available_space(dir)
            && free < needed
        {
            return Err(TorrentAddError::NoSpace { needed, free });
        }
        Ok(())
    }

    fn check_existing(
        &self,
        storage: &StorageTarget,
        paths: &[Option<saganak_domain::torrent::RelPath>],
        wanted: &dyn Fn(usize) -> bool,
    ) -> Result<(), TorrentAddError> {
        let Ok(backend) = self.storage.torrent_backend(storage) else {
            return Ok(());
        };
        let (found, total) = existing_files(paths, wanted, &|p| on_disk(&*backend, p));
        if total > 0 {
            return Err(TorrentAddError::ExistingFiles { found, total });
        }
        Ok(())
    }

    /// Where the torrent is until it is finished, when that is another folder and its files can be there.
    fn apart(
        &self,
        add: &AddTorrent,
        storage: &StorageTarget,
        paths: &[Option<saganak_domain::torrent::RelPath>],
        wanted: &dyn Fn(usize) -> bool,
        meta: &TorrentMeta,
    ) -> Result<Option<StorageTarget>, TorrentAddError> {
        let dir = add.incomplete_dir.as_deref().map(str::trim).filter(|d| !d.is_empty());
        let Some(dir) = dir.filter(|_| !add.use_existing) else {
            return Ok(None);
        };
        let apart = StorageTarget::folder(dir);
        let local = self.storage.local_dir(&apart);
        if apart.dir_ref == storage.dir_ref || (local.is_some() && local == self.storage.local_dir(storage)) {
            return Ok(None);
        }
        let taken = claimed(&self.repo.all(), dir, paths).is_some();
        if taken || self.check_existing(&apart, paths, wanted).is_err() {
            return Ok(None);
        }
        if let Some(local) = local {
            self.check_folder(&local, true, paths, wanted, meta)?;
        }
        Ok(Some(apart))
    }

    fn log_added(&self, saved: &Download, meta: &TorrentMeta, selected: u64, warnings: &[NameWarning]) {
        for warning in warnings {
            self.log.say(
                LogLevel::Warn,
                LogCategory::Torrent,
                Some(saved),
                "log_torrent_bad_name",
                &[&format!("{warning:?}")],
                None,
            );
        }
        let count = meta.files.iter().filter(|f| !f.padding).count();
        self.log.say(
            LogLevel::Info,
            LogCategory::Torrent,
            Some(saved),
            "log_torrent_added",
            &[&count, &self.log.bytes(selected)],
            Some(&magnet::redact(&saved.url)),
        );
    }

    fn drop_deleted(&self, id: Option<DownloadId>) {
        let gone: Vec<Download> = self.repo.deleted().into_iter().filter(|d| Some(d.id) == id).collect();
        for d in &gone {
            self.repo.purge(&[d.id]);
        }
        self.forget_torrent_files(&gone);
    }

    pub(crate) async fn add_torrent(self: &Arc<Self>, add: AddTorrent) -> Result<Download, TorrentAddError> {
        let settings = self.settings();
        if !settings.torrent_enabled {
            return Err(TorrentAddError::Disabled);
        }
        let bytes = self.torrent_bytes(&add.source).await?;
        let preview = self.preview_torrent(&bytes)?;
        let replaced = replaceable(preview.existing)?;
        let meta = &preview.meta;
        let priorities = if add.priorities.len() == meta.files.len() {
            add.priorities.clone()
        } else {
            preview.priorities.clone()
        };
        let spec = TorrentSpec {
            hash: Some(meta.hash),
            name: meta.name.clone(),
            private: meta.private,
            piece_length: meta.piece_length,
            pieces: meta.pieces,
            files: u32::try_from(meta.files.len()).unwrap_or(u32::MAX),
            root_name: add.root_name.clone(),
            layout: add.layout,
            stop_after: if add.stop_after == StopCondition::Metadata {
                StopCondition::Nothing
            } else {
                add.stop_after
            },
            origin: add.origin,
            comment: meta.comment.clone(),
            use_existing: add.use_existing,
            ..TorrentSpec::default()
        };
        let paths = layout::paths(meta, &spec, &add.renamed);
        let wanted = |i: usize| priorities.get(i).is_none_or(|p| *p != FilePriority::Skip);
        let (storage, dir) = self.torrent_dir(&add.storage);
        if let Some(dir) = &dir {
            self.check_folder(dir, add.create_folder, &paths, &wanted, meta)?;
        }
        if !add.use_existing {
            self.check_existing(&storage, &paths, &wanted)?;
        }
        let apart = self.apart(&add, &storage, &paths, &wanted, meta)?;
        let mut warnings = preview.warnings.clone();
        if let Some(dir) = &dir {
            warnings.extend(names::long_paths(&dir.to_string_lossy(), &paths, LONG_PATH));
        }
        let listed = add.stop_after == StopCondition::Metadata;
        let start = add.start && !listed && add.origin != TorrentOrigin::Remote;
        let selected: u64 = meta
            .files
            .iter()
            .enumerate()
            .filter(|(i, _)| wanted(*i))
            .map(|(_, f)| f.size)
            .sum();
        let now = now_ms();
        let root = layout::content_root(meta, &spec, &add.renamed)
            .map_or_else(|| meta.name.clone(), |r| r.as_str().to_owned());
        let mut download = Download::new(magnet::bare(&meta.hash, Some(&meta.name)), root, now);
        download.mime_type = Some("application/x-bittorrent".into());
        download.total_bytes = Some(selected);
        let move_to = apart.is_some().then(|| storage.clone());
        download.storage = apart.unwrap_or(storage);
        download.queue = add.queue.clone().or_else(|| settings.torrent_queue.clone());
        download.scheduled_at = add.scheduled_at;
        download.status = match (add.scheduled_at, start) {
            (Some(_), _) => Status::Scheduled,
            (None, true) => Status::Queued,
            (None, false) => Status::Paused,
        };
        if add.top_of_queue {
            let first = self.repo.all().iter().filter_map(|d| d.queue_pos).min().unwrap_or(0);
            download.queue_pos = Some(first - 1);
        }
        download.torrent = Some(TorrentSpec { move_to, ..spec });
        self.drop_deleted(replaced);
        let hash = meta.hash;
        let v2 = hash.v2.map(|_| hash.key());
        let _ = self.db.torrents().put_blob(&hash.key(), v2.as_deref(), &bytes, now);
        let files = TorrentFiles {
            priorities,
            renamed: add.renamed.clone(),
            done: Vec::new(),
        };
        let saved = {
            // Held so the torrent can't start before its file choices are saved.
            let _guard = lock(&self.pump_lock);
            let saved = self
                .repo
                .insert(vec![download])
                .pop()
                .ok_or_else(|| TorrentAddError::Fetch("not saved".into()))?;
            let _ = self.db.torrents().put_files(saved.id, &files);
            saved
        };
        self.log_added(&saved, meta, selected, &warnings);
        if settings.torrent_notify_added {
            self.notifier.torrent_added(&saved);
        }
        self.pump();
        Ok(saved)
    }
}

impl crate::DownloadService {
    pub fn torrent_lookup(&self, magnet: &str) -> Result<super::source::LookupHandle, TorrentAddError> {
        self.inner.torrent_lookup(magnet)
    }

    pub async fn cancel_torrent_lookup(&self, request: u64) {
        self.inner.cancel_torrent_lookup(request).await;
    }

    /// # Errors
    /// The link failed or didn't give a torrent file.
    pub async fn fetch_torrent(
        &self,
        url: &str,
        options: &saganak_domain::request::RequestOptions,
    ) -> Result<Vec<u8>, TorrentAddError> {
        self.inner.fetch_torrent(url, options).await
    }

    /// # Errors
    /// The torrent is damaged or has an unsafe name.
    pub fn preview_torrent(&self, bytes: &[u8]) -> Result<TorrentPreview, TorrentAddError> {
        self.inner.preview_torrent(bytes)
    }

    /// # Errors
    /// One of the checks failed; nothing was saved.
    pub async fn add_torrent(&self, add: AddTorrent) -> Result<Download, TorrentAddError> {
        self.inner.add_torrent(add).await
    }

    /// The folders torrents were last saved to, newest first.
    pub fn torrent_save_history(&self) -> Vec<String> {
        self.inner
            .db
            .values()
            .get(SAVE_HISTORY)
            .ok()
            .flatten()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub fn remember_torrent_dir(&self, dir: &str) {
        let mut list = self.torrent_save_history();
        list.retain(|d| d != dir);
        list.insert(0, dir.to_owned());
        list.truncate(usize::from(self.inner.settings().torrent_save_history_len));
        if let Ok(text) = serde_json::to_string(&list) {
            let _ = self.inner.db.values().set(SAVE_HISTORY, &text);
        }
    }

    /// Free bytes where new torrents go.
    pub fn torrent_free_space(&self) -> Option<u64> {
        let (_, dir) = self.inner.torrent_dir(&StorageTarget::default());
        self.free_space(&dir?)
    }

    /// Free bytes where `dir` is, or on its nearest existing parent.
    pub fn free_space(&self, dir: &std::path::Path) -> Option<u64> {
        dir.ancestors()
            .find(|d| d.exists())
            .and_then(|d| saganak_engine::available_space(d).ok())
    }
}
