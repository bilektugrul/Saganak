//! Where a torrent's file comes from: a file, a link, a magnet or a bare hash.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use saganak_domain::request::RequestOptions;
use saganak_domain::torrent::magnet::{self, Magnet};
use saganak_engine::now_ms;
use saganak_torrent::LeaseKind;
use saganak_torrent::command::Command;
use saganak_torrent::lookup::LookupProgress;
use saganak_torrent::status::HashKey;
use tokio::sync::{oneshot, watch};

use super::add::TorrentAddError;
use crate::service::{Inner, lock};

pub enum TorrentSource {
    File(Vec<u8>),
    Url { url: String, options: RequestOptions },
    Magnet(String),
    Hash(String),
}

pub struct LookupHandle {
    pub request: u64,
    pub progress: watch::Receiver<LookupProgress>,
    pub result: oneshot::Receiver<Result<Arc<Vec<u8>>, TorrentAddError>>,
}

/// Forgets a looked-up torrent's trackers when dropped, unless another lookup or the torrent itself uses them.
struct LookupRoutes {
    inner: Arc<Inner>,
    key: HashKey,
}

impl Drop for LookupRoutes {
    fn drop(&mut self) {
        let hub = &self.inner.torrent;
        let shared = lock(&hub.lookups).values().any(|(key, _)| *key == Some(self.key));
        if !shared
            && hub.id_of(&self.key).is_none()
            && let Some(announcer) = hub.announcer.get()
        {
            announcer.forget_lookup(self.key);
        }
    }
}

static NEXT_LOOKUP: AtomicU64 = AtomicU64::new(1);

const KEPT: usize = 32;
const KEPT_BYTES: usize = 64 << 20;

/// Drops torrent files until one of `more` bytes fits; a larger one is kept alone.
fn make_room(kept: &mut HashMap<String, Arc<Vec<u8>>>, more: usize) {
    while kept.len() >= KEPT || kept.values().map(|b| b.len()).sum::<usize>() + more > KEPT_BYTES {
        let Some(old) = kept.keys().next().cloned() else { break };
        kept.remove(&old);
    }
}

pub fn parse_magnet(text: &str) -> Result<Magnet, TorrentAddError> {
    magnet::parse(text)
        .ok()
        .or_else(|| magnet::from_bare_hash(text))
        .ok_or_else(|| TorrentAddError::Lookup("not a magnet link".into()))
}

impl Inner {
    /// A torrent's file seen before: fetched in this run or kept in the database.
    pub(crate) fn known_torrent(&self, key: &str) -> Option<Arc<Vec<u8>>> {
        if let Some(bytes) = lock(&self.torrent.blobs).get(key) {
            return Some(Arc::clone(bytes));
        }
        self.db.torrents().blob(key).ok().flatten().map(Arc::new)
    }

    pub(crate) fn remember_torrent(&self, key: String, bytes: Arc<Vec<u8>>) {
        let mut blobs = lock(&self.torrent.blobs);
        blobs.remove(&key);
        make_room(&mut blobs, bytes.len());
        blobs.insert(key, bytes);
    }

    /// Saves a listed torrent's file; the copy in memory is no longer needed then.
    pub(crate) fn save_torrent(&self, key: &str, v2: Option<&str>, bytes: &[u8]) {
        if self.db.torrents().put_blob(key, v2, bytes, now_ms()).is_ok() {
            lock(&self.torrent.blobs).remove(key);
        }
    }

    pub(crate) async fn fetch_torrent(&self, url: &str, options: &RequestOptions) -> Result<Vec<u8>, TorrentAddError> {
        let most = self.read_limits().max_bytes;
        let client = self.client();
        let response = client
            .send(client.get(url, options, None))
            .await
            .map_err(|e| TorrentAddError::Fetch(e.to_string()))?;
        if !response.status().is_success() {
            return Err(TorrentAddError::Fetch(format!("HTTP {}", response.status().as_u16())));
        }
        if response.content_length().is_some_and(|n| n > most as u64) {
            return Err(TorrentAddError::TooLarge);
        }
        let bytes = response
            .bytes()
            .await
            .map_err(|e| TorrentAddError::Fetch(e.to_string()))?;
        if bytes.len() > most {
            return Err(TorrentAddError::TooLarge);
        }
        if !bytes.starts_with(b"d") {
            return Err(TorrentAddError::Fetch("the link didn't give a torrent file".into()));
        }
        Ok(bytes)
    }

    pub(crate) fn torrent_lookup(self: &Arc<Self>, text: &str) -> Result<LookupHandle, TorrentAddError> {
        if !self.settings().torrent_enabled {
            return Err(TorrentAddError::Disabled);
        }
        let magnet = parse_magnet(text)?;
        let key = magnet.hash.key();
        let request = NEXT_LOOKUP.fetch_add(1, Ordering::Relaxed);
        let (progress_tx, progress) = watch::channel(LookupProgress::default());
        let (tx, result) = oneshot::channel();
        if let Some(bytes) = self.known_torrent(&key) {
            let _ = tx.send(Ok(bytes));
            return Ok(LookupHandle {
                request,
                progress,
                result,
            });
        }
        if let Err(reason) = self.torrent_gate() {
            return Err(TorrentAddError::Lookup(
                self.log.text(super::gate::wait_key(reason), &[]),
            ));
        }
        let engine = self.torrent_engine().clone();
        let lease = engine.lease(LeaseKind::Lookup(request));
        let inner = Arc::clone(self);
        let hash = magnet.hash.v1;
        let task = tokio::spawn(async move {
            let routes = hash.map(|key| LookupRoutes {
                inner: Arc::clone(&inner),
                key,
            });
            let trackers = magnet.trackers.clone();
            let magnet = inner.ask_for_magnet(magnet).await;
            let found = engine
                .call(|reply| Command::Lookup {
                    request,
                    magnet: Box::new(magnet),
                    progress: progress_tx,
                    reply,
                })
                .await;
            drop(lease);
            lock(&inner.torrent.lookups).remove(&request);
            drop(routes);
            let answer = found
                .map(|bytes| super::trackers::with_trackers(&bytes, &trackers))
                .map_err(|e| TorrentAddError::Lookup(e.to_string()));
            if let Ok(bytes) = &answer {
                inner.remember_torrent(key, Arc::clone(bytes));
            }
            let _ = tx.send(answer);
        });
        lock(&self.torrent.lookups).insert(request, (hash, task.abort_handle()));
        Ok(LookupHandle {
            request,
            progress,
            result,
        })
    }

    pub(crate) async fn cancel_torrent_lookup(self: &Arc<Self>, request: u64) {
        if let Some((_, task)) = lock(&self.torrent.lookups).remove(&request) {
            task.abort();
        }
        self.torrent_engine().send(Command::CancelLookup { request }).await;
    }

    /// The torrent's file for a source; a magnet whose file isn't known yet needs a lookup first.
    pub(crate) async fn torrent_bytes(&self, source: &TorrentSource) -> Result<Arc<Vec<u8>>, TorrentAddError> {
        match source {
            TorrentSource::File(bytes) => Ok(Arc::new(bytes.clone())),
            TorrentSource::Url { url, options } => self.fetch_torrent(url, options).await.map(Arc::new),
            TorrentSource::Magnet(text) | TorrentSource::Hash(text) => {
                let key = parse_magnet(text)?.hash.key();
                self.known_torrent(&key)
                    .ok_or_else(|| TorrentAddError::Lookup("look the magnet up first".into()))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::Duration;

    use saganak_domain::download::DownloadId;
    use saganak_domain::network::NetworkState;
    use saganak_domain::torrent::SeedCounters;

    use super::*;
    use crate::{DownloadService, NoNotifier, PathStorage, Platform, ServiceConfig};

    struct Quiet(PathBuf);

    impl Platform for Quiet {
        fn ffmpeg(&self) -> Option<PathBuf> {
            None
        }

        fn cache_dir(&self) -> PathBuf {
            self.0.clone()
        }

        fn name(&self) -> &'static str {
            "Windows"
        }

        fn loopback_torrents(&self) -> bool {
            true
        }
    }

    #[test]
    fn kept_torrents_stay_within_their_limits() {
        let mut kept = HashMap::new();
        for i in 0..100 {
            make_room(&mut kept, 1000);
            kept.insert(i.to_string(), Arc::new(vec![0; 1000]));
        }
        assert_eq!(kept.len(), KEPT);
        make_room(&mut kept, KEPT_BYTES + 1);
        assert!(kept.is_empty());
    }

    fn service(dir: &std::path::Path) -> DownloadService {
        let (sender, network) = watch::channel(NetworkState {
            connected: true,
            unmetered: true,
            kind: None,
            public: false,
        });
        std::mem::forget(sender);
        DownloadService::start(ServiceConfig {
            db: Arc::new(saganak_store::Database::open_in_memory().unwrap()),
            storage: Arc::new(PathStorage::new(dir.join("out"))),
            notifier: Arc::new(NoNotifier),
            platform: Arc::new(Quiet(dir.to_owned())),
            network,
        })
        .unwrap()
    }

    async fn routed(service: &DownloadService, key: [u8; 20], count: usize) {
        let there = async {
            loop {
                let announcer = service.inner.torrent.announcer.get();
                if announcer.is_some_and(|a| a.trackers_of(key).len() == count) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(20), there)
            .await
            .unwrap_or_else(|_| panic!("{count} trackers"));
    }

    fn magnet(key: [u8; 20]) -> String {
        format!(
            "magnet:?xt=urn:btih:{}&tr=http://tracker.invalid/announce",
            saganak_torrent::bitv::hex(&key)
        )
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_cancelled_magnet_leaves_no_trackers() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let service = service(dir.path());
        let first = service.torrent_lookup(&magnet([1; 20])).unwrap();
        let second = service.torrent_lookup(&magnet([1; 20])).unwrap();
        let other = service.torrent_lookup(&magnet([2; 20])).unwrap();
        routed(&service, [1; 20], 1).await;
        routed(&service, [2; 20], 1).await;
        service.cancel_torrent_lookup(first.request).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        routed(&service, [1; 20], 1).await;
        service.cancel_torrent_lookup(second.request).await;
        routed(&service, [1; 20], 0).await;

        let hub = &service.inner.torrent;
        hub.bind(DownloadId(1), [2; 20], Arc::default(), SeedCounters::default());
        service.cancel_torrent_lookup(other.request).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        routed(&service, [2; 20], 1).await;
        service.shutdown().await;
    }
}
