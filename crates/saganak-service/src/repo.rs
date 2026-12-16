use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use saganak_domain::download::{Download, DownloadId};
use saganak_domain::log::{LogCategory, LogLevel};
use saganak_store::Database;
use tokio::sync::broadcast;

use crate::events::ServiceEvent;
use crate::logger::Logger;

/// The downloads in memory, written through to the database; every change is announced.
pub(crate) struct Repo {
    db: Arc<Database>,
    items: Mutex<BTreeMap<DownloadId, Download>>,
    events: broadcast::Sender<ServiceEvent>,
    log: Logger,
}

impl Repo {
    pub fn load(
        db: Arc<Database>,
        events: broadcast::Sender<ServiceEvent>,
        log: Logger,
    ) -> saganak_store::Result<Self> {
        let items = db.downloads().all()?.into_iter().map(|d| (d.id, d)).collect();
        Ok(Self {
            db,
            items: Mutex::new(items),
            events,
            log,
        })
    }

    fn items(&self) -> MutexGuard<'_, BTreeMap<DownloadId, Download>> {
        self.items.lock().unwrap_or_else(PoisonError::into_inner)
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
}
