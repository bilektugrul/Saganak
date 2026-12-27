//! Torrent calls for Kotlin: reading a torrent, finding a magnet's file list and adding it.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use saganak_domain::download::{StorageKind, StorageTarget};
use saganak_domain::torrent::{ContentLayout, FilePriority, StopCondition, TorrentOrigin};
use saganak_service::DownloadService;
use saganak_service::torrent::{AddTorrent, ShareAnswer, TorrentAddError, TorrentSource};
use tokio::sync::{oneshot, watch};

use crate::Core;
use crate::records::FfiDownload;
use crate::torrent_records::{
    FfiAddTorrent, FfiEngineStatus, FfiLookup, FfiTorrentAddError, FfiTorrentPreview, preview,
};

fn parse<T: std::str::FromStr>(text: &str, fallback: T) -> T {
    text.parse().unwrap_or(fallback)
}

type Found = oneshot::Receiver<Result<Arc<Vec<u8>>, TorrentAddError>>;

/// A magnet's file list being looked up; `wait` blocks until it is found, fails or is cancelled.
#[derive(uniffi::Object)]
pub struct FfiLookupHandle {
    rt: tokio::runtime::Handle,
    service: DownloadService,
    request: u64,
    progress: watch::Receiver<saganak_torrent::lookup::LookupProgress>,
    result: Mutex<Option<Found>>,
}

#[uniffi::export]
impl FfiLookupHandle {
    pub fn progress(&self) -> FfiLookup {
        (&*self.progress.borrow()).into()
    }

    pub fn cancel(&self) {
        let service = self.service.clone();
        let request = self.request;
        self.rt
            .spawn(async move { service.cancel_torrent_lookup(request).await });
    }

    /// # Errors
    /// The lookup failed, was cancelled or found a torrent that can't be added.
    pub fn wait(&self) -> Result<FfiTorrentPreview, FfiTorrentAddError> {
        let Some(result) = self.result.lock().unwrap_or_else(PoisonError::into_inner).take() else {
            return Err(TorrentAddError::Lookup("already waited".into()).into());
        };
        let bytes = self
            .rt
            .block_on(result)
            .map_err(|_| TorrentAddError::Lookup("cancelled".into()))??;
        let p = self.service.preview_torrent(&bytes)?;
        Ok(preview(&p, bytes.to_vec()))
    }
}

impl Core {
    fn add_from(f: FfiAddTorrent) -> AddTorrent {
        let source = match (f.file, f.magnet) {
            (Some(bytes), _) => TorrentSource::File(bytes),
            (None, magnet) => TorrentSource::Magnet(magnet.unwrap_or_default()),
        };
        AddTorrent {
            source,
            priorities: f.priorities.iter().map(|p| parse(p, FilePriority::Normal)).collect(),
            renamed: f
                .renamed
                .into_iter()
                .map(|r| (r.index, r.path))
                .collect::<BTreeMap<_, _>>(),
            root_name: f.root_name.filter(|n| !n.trim().is_empty()),
            layout: parse(&f.layout, ContentLayout::default()),
            storage: StorageTarget {
                kind: parse(&f.storage_kind, StorageKind::Default),
                dir_ref: f.dir_ref,
                sub_dir: None,
                category_subfolder: false,
                own_folder: false,
            },
            incomplete_dir: f.incomplete_dir,
            queue: f.queue,
            start: f.start,
            top_of_queue: false,
            use_existing: f.use_existing,
            create_folder: f.create_folder,
            scheduled_at: (f.scheduled_at > 0).then_some(f.scheduled_at),
            origin: parse(&f.origin, TorrentOrigin::default()),
            stop_after: StopCondition::default(),
        }
    }
}

#[uniffi::export]
impl Core {
    /// # Errors
    /// The file isn't a torrent Sağanak can add.
    pub fn preview_torrent(&self, bytes: Vec<u8>) -> Result<FfiTorrentPreview, FfiTorrentAddError> {
        let p = self.service.preview_torrent(&bytes)?;
        Ok(preview(&p, bytes))
    }

    /// Downloads a .torrent link and reads it; blocks, so call it off the main thread.
    /// # Errors
    /// The link failed or didn't give a torrent.
    pub fn fetch_torrent(&self, url: String) -> Result<FfiTorrentPreview, FfiTorrentAddError> {
        let options = saganak_domain::request::RequestOptions::default();
        let bytes = self.rt.block_on(self.service.fetch_torrent(&url, &options))?;
        self.preview_torrent(bytes)
    }

    /// # Errors
    /// Torrents are off or the magnet can't be read.
    pub fn torrent_lookup(&self, magnet: String) -> Result<Arc<FfiLookupHandle>, FfiTorrentAddError> {
        let _guard = self.rt.enter();
        let handle = self.service.torrent_lookup(&magnet)?;
        Ok(Arc::new(FfiLookupHandle {
            rt: self.rt.handle().clone(),
            service: self.service.clone(),
            request: handle.request,
            progress: handle.progress,
            result: Mutex::new(Some(handle.result)),
        }))
    }

    /// # Errors
    /// One of the checks failed; nothing was saved.
    pub fn add_torrent(&self, add: FfiAddTorrent) -> Result<FfiDownload, FfiTorrentAddError> {
        let add = Self::add_from(add);
        let d = self.rt.block_on(self.service.add_torrent(add))?;
        Ok((&d).into())
    }

    /// The download holding the torrent with this info hash, listed or deleted.
    pub fn find_torrent(&self, hash: String) -> Option<FfiDownload> {
        let hash = hash.to_ascii_lowercase();
        self.service
            .downloads()
            .into_iter()
            .chain(self.service.deleted())
            .find(|d| {
                d.torrent
                    .as_ref()
                    .and_then(|t| t.hash.as_ref())
                    .is_some_and(|h| h.key() == hash)
            })
            .map(|d| (&d).into())
    }

    pub fn torrent_engine_status(&self) -> Option<FfiEngineStatus> {
        self.service.torrent_status().as_ref().map(Into::into)
    }

    /// Finished torrents waiting for the user to say whether they are shared.
    pub fn share_asks(&self) -> Vec<i64> {
        self.service.share_asks().iter().map(|i| i.0).collect()
    }

    /// `answer` is `LIMITS`, `ALWAYS` or `NEVER`; it counts for every torrent still waiting.
    pub fn answer_share(&self, answer: String, remember: bool) {
        if let Some(answer) = ShareAnswer::parse(&answer) {
            let _in_runtime = self.rt.enter();
            self.service.answer_share(&self.service.share_asks(), answer, remember);
        }
    }

    pub fn torrent_save_history(&self) -> Vec<String> {
        self.service.torrent_save_history()
    }
}

/// Whether a torrent's file or folder can be given this name.
#[uniffi::export]
pub fn torrent_name_allowed(name: String) -> bool {
    use saganak_domain::torrent::names::{NameRules, check_component};
    check_component(&name, &NameRules::for_this_system()).is_ok()
}

/// Sends changed torrents to Kotlin at most twice a second, and nothing while the app is in the background.
pub fn forward_live(
    rt: &tokio::runtime::Runtime,
    service: &DownloadService,
    listener: &Arc<dyn crate::Listener>,
    visible: &Arc<crate::Visible>,
) -> tokio::task::JoinHandle<()> {
    let mut live = service.torrent_live();
    let to = Arc::clone(listener);
    let visible = Arc::clone(visible);
    rt.spawn(async move {
        let mut sent = saganak_service::torrent::LiveMap::new();
        while live.changed().await.is_ok() {
            if !visible.shown() {
                sent.clear();
                continue;
            }
            let now = live.borrow_and_update().clone();
            let changed: Vec<_> = now
                .iter()
                .filter(|(id, l)| sent.get(id).is_none_or(|old| !Arc::ptr_eq(old, l)))
                .map(|(id, l)| crate::torrent_records::FfiTorrentLive::new(id.0, l))
                .collect();
            let removed: Vec<i64> = sent.keys().filter(|id| !now.contains_key(id)).map(|id| id.0).collect();
            sent = now;
            if !changed.is_empty() || !removed.is_empty() {
                to.torrent_live(changed, removed);
            }
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        }
    })
}
