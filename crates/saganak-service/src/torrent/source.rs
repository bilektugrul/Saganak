//! Where a torrent's file comes from: a file, a link, a magnet or a bare hash.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use saganak_domain::request::RequestOptions;
use saganak_domain::torrent::magnet::{self, Magnet};
use saganak_torrent::LeaseKind;
use saganak_torrent::command::Command;
use saganak_torrent::lookup::LookupProgress;
use saganak_torrent::meta::ReadLimits;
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

static NEXT_LOOKUP: AtomicU64 = AtomicU64::new(1);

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
        if blobs.len() >= 32
            && let Some(old) = blobs.keys().next().cloned()
        {
            blobs.remove(&old);
        }
        blobs.insert(key, bytes);
    }

    pub(crate) async fn fetch_torrent(&self, url: &str, options: &RequestOptions) -> Result<Vec<u8>, TorrentAddError> {
        let client = self.client();
        let response = client
            .send(client.get(url, options, None))
            .await
            .map_err(|e| TorrentAddError::Fetch(e.to_string()))?;
        if !response.status().is_success() {
            return Err(TorrentAddError::Fetch(format!("HTTP {}", response.status().as_u16())));
        }
        if response
            .content_length()
            .is_some_and(|n| n > ReadLimits::default().max_bytes as u64)
        {
            return Err(TorrentAddError::TooLarge);
        }
        let bytes = response
            .bytes()
            .await
            .map_err(|e| TorrentAddError::Fetch(e.to_string()))?;
        if bytes.len() > ReadLimits::default().max_bytes {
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
        let task = tokio::spawn(async move {
            let hash = magnet.hash.v1;
            let trackers = magnet.trackers.clone();
            let magnet = inner.relayed_magnet(magnet).await;
            let found = engine
                .call(|reply| Command::Lookup {
                    request,
                    magnet: Box::new(magnet),
                    progress: progress_tx,
                    reply,
                })
                .await;
            drop(lease);
            if let (Some(hash), Some(relay)) = (hash, inner.torrent.relay.get()) {
                relay.forget(hash);
            }
            lock(&inner.torrent.lookups).remove(&request);
            let answer = found
                .map(|bytes| super::trackers::with_trackers(&bytes, &trackers))
                .map_err(|e| TorrentAddError::Lookup(e.to_string()));
            if let Ok(bytes) = &answer {
                inner.remember_torrent(key, Arc::clone(bytes));
            }
            let _ = tx.send(answer);
        });
        lock(&self.torrent.lookups).insert(request, task.abort_handle());
        Ok(LookupHandle {
            request,
            progress,
            result,
        })
    }

    pub(crate) async fn cancel_torrent_lookup(self: &Arc<Self>, request: u64) {
        if let Some(task) = lock(&self.torrent.lookups).remove(&request) {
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
