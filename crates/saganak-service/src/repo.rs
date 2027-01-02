use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use saganak_domain::download::{Download, DownloadId};
use saganak_domain::log::{LogCategory, LogLevel};
use saganak_store::Database;
use tokio::sync::broadcast;

use crate::events::ServiceEvent;
use crate::logger::Logger;

/// The downloads in memory, written through to the database; every change is announced. Deleted records are kept
/// apart, so nothing that reads or changes the live list ever sees them.
pub(crate) struct Repo {
    db: Arc<Database>,
    items: Mutex<BTreeMap<DownloadId, Download>>,
    deleted: Mutex<BTreeMap<DownloadId, Download>>,
    events: broadcast::Sender<ServiceEvent>,
    log: Logger,
}

impl Repo {
    pub fn load(
        db: Arc<Database>,
        events: broadcast::Sender<ServiceEvent>,
        log: Logger,
    ) -> saganak_store::Result<Self> {
        let (all, unknown) = db.downloads().all()?;
        for download in all.iter().filter(|d| unknown.contains(&d.id)) {
            log.say(
                LogLevel::Warn,
                LogCategory::Storage,
                Some(download),
                "log_unknown_status",
                &[],
                None,
            );
        }
        let (items, deleted): (Vec<_>, Vec<_>) = all.into_iter().partition(|d| d.deleted_at.is_none());
        Ok(Self {
            db,
            items: Mutex::new(items.into_iter().map(|d| (d.id, d)).collect()),
            deleted: Mutex::new(deleted.into_iter().map(|d| (d.id, d)).collect()),
            events,
            log,
        })
    }

    fn items(&self) -> MutexGuard<'_, BTreeMap<DownloadId, Download>> {
        self.items.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn deleted_items(&self) -> MutexGuard<'_, BTreeMap<DownloadId, Download>> {
        self.deleted.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn failed(&self, error: &saganak_store::Error) {
        self.log.log(
            LogLevel::Error,
            LogCategory::Storage,
            None,
            "Could not save the download list",
            Some(&error.to_string()),
        );
    }

    fn announce(&self, download: &Download) {
        let _ = self.events.send(ServiceEvent::Changed(Arc::new(download.clone())));
    }

    pub fn get(&self, id: DownloadId) -> Option<Download> {
        self.items().get(&id).cloned()
    }

    pub fn all(&self) -> Vec<Download> {
        self.items().values().cloned().collect()
    }

    /// Ids of downloads matching `keep`, in the map's order, without cloning the downloads.
    pub fn ids_where(&self, keep: impl Fn(&Download) -> bool) -> Vec<DownloadId> {
        self.items().values().filter(|d| keep(d)).map(|d| d.id).collect()
    }

    pub fn any(&self, keep: impl Fn(&Download) -> bool) -> bool {
        self.items().values().any(keep)
    }

    /// Runs `f` on one download under the lock; for reads that need a few fields.
    pub fn with<R>(&self, id: DownloadId, f: impl FnOnce(&Download) -> R) -> Option<R> {
        self.items().get(&id).map(f)
    }

    pub fn insert(&self, downloads: Vec<Download>) -> Vec<Download> {
        let mut saved = Vec::with_capacity(downloads.len());
        let mut items = self.items();
        for mut d in downloads {
            match self.db.downloads().insert(&d) {
                Ok(id) => {
                    d.id = id;
                    items.insert(id, d.clone());
                    self.announce(&d);
                    saved.push(d);
                }
                Err(e) => self.failed(&e),
            }
        }
        saved
    }

    /// Adds many at once without announcing each; the caller says so when all are in. `None` for one that couldn't be
    /// saved.
    pub fn insert_all(&self, downloads: Vec<Download>) -> Vec<Option<Download>> {
        let mut items = self.items();
        let ids: Vec<Option<DownloadId>> = match self.db.downloads().insert_all(&downloads) {
            Ok(ids) => ids.into_iter().map(Some).collect(),
            Err(_) => downloads
                .iter()
                .map(|d| self.db.downloads().insert(d).map_err(|e| self.failed(&e)).ok())
                .collect(),
        };
        downloads
            .into_iter()
            .zip(ids)
            .map(|(mut d, id)| {
                d.id = id?;
                items.insert(d.id, d.clone());
                Some(d)
            })
            .collect()
    }

    /// Applies `change` and saves the result when it differs; `None` when there is no such download.
    pub fn update(&self, id: DownloadId, change: impl FnOnce(&mut Download)) -> Option<Download> {
        let mut items = self.items();
        let current = items.get_mut(&id)?;
        let before = current.clone();
        change(current);
        if *current != before {
            if let Err(e) = self.db.downloads().update(current) {
                self.failed(&e);
            }
            self.announce(current);
        }
        Some(current.clone())
    }

    #[cfg(feature = "torrent")]
    /// Like [`Self::update`] but announces nothing; the caller announces later with [`Self::announce_ids`].
    pub fn update_quiet(&self, id: DownloadId, change: impl FnOnce(&mut Download)) -> Option<bool> {
        let mut items = self.items();
        let current = items.get_mut(&id)?;
        let before = current.clone();
        change(current);
        let changed = *current != before;
        if changed && let Err(e) = self.db.downloads().update(current) {
            self.failed(&e);
        }
        Some(changed)
    }

    #[cfg(feature = "torrent")]
    pub fn announce_ids(&self, ids: impl IntoIterator<Item = DownloadId>) {
        let items = self.items();
        for id in ids {
            if let Some(d) = items.get(&id) {
                self.announce(d);
            }
        }
    }

    pub fn set_queue_pos(&self, changed: &[(DownloadId, i64)]) {
        let mut items = self.items();
        if let Err(e) = self.db.downloads().set_queue_pos(changed) {
            self.failed(&e);
        }
        for (id, at) in changed {
            if let Some(d) = items.get_mut(id) {
                d.queue_pos = Some(*at);
                self.announce(d);
            }
        }
    }

    /// Saves progress that is safely on disk.
    pub fn save_progress(
        &self,
        id: DownloadId,
        downloaded: u64,
        state: Option<String>,
        total: Option<u64>,
        active_ms: u64,
    ) {
        let mut items = self.items();
        let Some(d) = items.get_mut(&id) else { return };
        d.downloaded_bytes = downloaded;
        d.progress_state = state;
        d.active_ms = active_ms;
        let total_changed = total.is_some() && d.total_bytes != total;
        if total_changed {
            d.total_bytes = total;
            if let Err(e) = self.db.downloads().update(d) {
                self.failed(&e);
            }
        } else if let Err(e) = self
            .db
            .downloads()
            .save_progress(id, downloaded, d.progress_state.as_deref(), active_ms)
        {
            self.failed(&e);
        }
        self.announce(d);
    }

    pub fn delete(&self, ids: &[DownloadId]) {
        let mut items = self.items();
        if let Err(e) = self.db.downloads().delete(ids) {
            self.failed(&e);
        }
        for id in ids {
            items.remove(id);
        }
        let _ = self.events.send(ServiceEvent::Removed(ids.to_vec()));
    }

    /// The deleted records, the most recently deleted first.
    pub fn deleted(&self) -> Vec<Download> {
        let mut all: Vec<Download> = self.deleted_items().values().cloned().collect();
        all.sort_by_key(|d| (std::cmp::Reverse(d.deleted_at), std::cmp::Reverse(d.id)));
        all
    }

    /// Moves downloads from the list to Deleted, changed by `change`.
    pub fn discard(&self, ids: &[DownloadId], change: impl Fn(&mut Download)) {
        let mut items = self.items();
        let mut deleted = self.deleted_items();
        for id in ids {
            let Some(mut d) = items.remove(id) else { continue };
            change(&mut d);
            if let Err(e) = self.db.downloads().update(&d) {
                self.failed(&e);
            }
            deleted.insert(*id, d);
        }
        let _ = self.events.send(ServiceEvent::Removed(ids.to_vec()));
        let _ = self.events.send(ServiceEvent::DeletedChanged);
    }

    /// Brings a deleted record back to the list, changed by `change`.
    pub fn restore(&self, id: DownloadId, change: impl FnOnce(&mut Download)) -> Option<Download> {
        let mut items = self.items();
        let mut d = self.deleted_items().remove(&id)?;
        change(&mut d);
        d.deleted_at = None;
        if let Err(e) = self.db.downloads().update(&d) {
            self.failed(&e);
        }
        items.insert(id, d.clone());
        self.announce(&d);
        let _ = self.events.send(ServiceEvent::DeletedChanged);
        Some(d)
    }

    /// Deletes records in Deleted for good.
    pub fn purge(&self, ids: &[DownloadId]) {
        let mut deleted = self.deleted_items();
        let ids: Vec<DownloadId> = ids.iter().copied().filter(|id| deleted.contains_key(id)).collect();
        if ids.is_empty() {
            return;
        }
        if let Err(e) = self.db.downloads().delete(&ids) {
            self.failed(&e);
        }
        for id in &ids {
            deleted.remove(id);
        }
        let _ = self.events.send(ServiceEvent::DeletedChanged);
    }
}
