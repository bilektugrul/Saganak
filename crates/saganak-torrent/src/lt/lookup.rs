//! Fetching a magnet's metadata: a torrent of which only the description is wanted.

use std::collections::BTreeSet;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use saganak_domain::torrent::magnet::Magnet;
use saganak_lt::{LtAdd, LtPeer, LtState};
use tokio::sync::watch;
use tokio::time::Instant;

use super::actor::Actor;
use super::settings::half_open_room;
use crate::TorrentError;
use crate::command::Reply;
use crate::lookup::{DHT_AFTER, GIVE_UP_AFTER, LookupPhase, LookupProgress, PEER_RETRIES};
use crate::meta::ReadLimits;
use crate::status::HashKey;

const MOST_MET: usize = 200;

struct Asker {
    request: u64,
    progress: watch::Sender<LookupProgress>,
    reply: Reply<Arc<Vec<u8>>>,
}

pub(super) struct Looking {
    pub id: u32,
    pub key: HashKey,
    /// Nobody starts a second one for the same magnet.
    askers: Vec<Asker>,
    started: Instant,
    trackers: u32,
    /// The peers the magnet itself names.
    named: Vec<SocketAddr>,
    added_at: Instant,
    retries: u32,
    met: BTreeSet<SocketAddr>,
    connections: Option<i32>,
    known: u32,
}

impl Actor {
    pub(super) async fn lookup(
        &mut self,
        request: u64,
        magnet: Magnet,
        progress: watch::Sender<LookupProgress>,
        reply: Reply<Arc<Vec<u8>>>,
    ) {
        self.start_if_needed().await;
        let refuse = |reply: Reply<Arc<Vec<u8>>>, why| drop(reply.send(Err(why)));
        if self.open.is_none() {
            return refuse(reply, TorrentError::Engine("the engine didn't start".into()));
        }
        let Some(key) = magnet.hash.v1 else {
            return refuse(reply, TorrentError::V2Only);
        };
        if self.torrents.contains_key(&key) {
            return refuse(
                reply,
                TorrentError::Engine("the torrent is already in the engine".into()),
            );
        }
        let asker = Asker {
            request,
            progress,
            reply,
        };
        if let Some(same) = self.lookups.iter_mut().find(|l| l.key == key) {
            same.askers.push(asker);
            return;
        }
        let id = self.new_id();
        let looking = Looking {
            id,
            key,
            askers: vec![asker],
            started: Instant::now(),
            trackers: u32::try_from(magnet.trackers.len()).unwrap_or(u32::MAX),
            named: magnet.peers,
            added_at: Instant::now(),
            retries: 0,
            met: BTreeSet::new(),
            connections: None,
            known: 0,
        };
        self.lookups.push(looking);
        self.look(key);
    }

    /// Puts the lookup's torrent into the session.
    fn look(&mut self, key: HashKey) {
        let Some(l) = self.lookups.iter().find(|l| l.key == key) else {
            return;
        };
        let add = LtAdd {
            id: l.id,
            v1: key.to_vec(),
            listing: true,
            connections: i32::from(self.config.peer_limit) + half_open_room(self.config.android),
            ..LtAdd::default()
        };
        if let Err(e) = self.lt().and_then(|lt| lt.add(&add).map_err(TorrentError::from)) {
            self.looked(key, &Err(e.to_string()));
        }
    }

    /// libtorrent has it now, so it can be told the peers the magnet names.
    pub(super) fn lookup_added(&mut self, id: u32) {
        if let Some(l) = self.lookups.iter().find(|l| l.id == id) {
            let named = l.named.clone();
            self.hurry();
            self.connect(id, &named, false);
        }
    }

    /// Ends the lookup and answers everybody who asked for it.
    pub(super) fn looked(&mut self, key: HashKey, found: &Result<Arc<Vec<u8>>, String>) {
        let Some(at) = self.lookups.iter().position(|l| l.key == key) else {
            return;
        };
        let looking = self.lookups.swap_remove(at);
        if let Ok(lt) = self.lt() {
            let _ = lt.remove(looking.id);
        }
        for asker in looking.askers {
            let _ = asker.reply.send(found.clone().map_err(TorrentError::Engine));
        }
    }

    /// The description came; `info` is the torrent's `info` dictionary.
    pub(super) fn described(&mut self, id: u32, info: &[u8]) {
        let Some(l) = self.lookups.iter().find(|l| l.id == id) else {
            return;
        };
        let key = l.key;
        let bytes = [b"d4:info".as_slice(), info, b"e"].concat();
        let found = match crate::meta::read(&bytes, &ReadLimits::default()) {
            Ok(meta) => {
                if !meta.private {
                    self.met.keep(key, l.met.iter().copied().collect());
                }
                Ok(Arc::new(bytes))
            }
            Err(e) => Err(e.to_string()),
        };
        self.looked(key, &found);
    }

    pub(super) fn cancel_lookup(&mut self, request: u64) {
        for l in &mut self.lookups {
            l.askers.retain(|a| a.request != request);
        }
        self.end_lookups();
    }

    /// Those nobody waits for any more.
    fn end_lookups(&mut self) {
        for l in &mut self.lookups {
            l.askers.retain(|a| !a.reply.is_closed());
        }
        let left: Vec<HashKey> = self
            .lookups
            .iter()
            .filter(|l| l.askers.is_empty())
            .map(|l| l.key)
            .collect();
        for key in left {
            self.looked(key, &Err("cancelled".into()));
        }
    }

    pub(super) fn lookup_state(&mut self, state: &LtState) {
        if let Some(l) = self.lookups.iter_mut().find(|l| l.id == state.id) {
            l.connections = Some(state.connections);
            l.known = u32::try_from(state.known).unwrap_or(0);
        }
    }

    pub(super) fn lookup_peers(&mut self, id: u32, peers: &[LtPeer]) {
        if let Some(l) = self.lookups.iter_mut().find(|l| l.id == id) {
            let reached = peers.iter().filter(|p| !p.connecting && !p.incoming);
            for peer in reached {
                if l.met.len() < MOST_MET {
                    l.met.insert(peer.addr.addr());
                }
            }
        }
    }

    pub(super) fn tick_lookups(&mut self) {
        self.end_lookups();
        let late: Vec<HashKey> = self
            .lookups
            .iter()
            .filter(|l| l.started.elapsed() >= GIVE_UP_AFTER)
            .map(|l| l.key)
            .collect();
        for key in late {
            self.looked(key, &Err("no peer sent the metadata in time".into()));
        }
        let dht_on = self.config.dht;
        let dht_nodes = u32::try_from(self.mail.status.borrow().dht_nodes).unwrap_or(u32::MAX);
        let mut again = Vec::new();
        for l in &mut self.lookups {
            let elapsed = l.started.elapsed();
            let progress = LookupProgress {
                elapsed_ms: u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX),
                trackers: l.trackers,
                dht_on,
                dht_nodes,
                peers_seen: l.known,
                phase: if dht_on && elapsed >= DHT_AFTER {
                    LookupPhase::WithDht
                } else {
                    LookupPhase::TrackersFirst
                },
            };
            for asker in &l.askers {
                asker.progress.send_replace(progress);
            }
            // All the peers it names hung up at once; libtorrent would leave them alone for a minute.
            if !l.named.is_empty()
                && l.retries < PEER_RETRIES
                && l.connections == Some(0)
                && l.added_at.elapsed() >= Duration::from_secs(1 << l.retries)
            {
                again.push(l.key);
            }
        }
        let Ok(lt) = self.lt() else { return };
        for key in again {
            let id = self.new_id();
            if let Some(l) = self.lookups.iter_mut().find(|l| l.key == key) {
                let _ = lt.remove(l.id);
                l.id = id;
                l.retries += 1;
                l.added_at = Instant::now();
                l.connections = None;
            }
            self.look(key);
        }
        for l in &self.lookups {
            let _ = lt.post_peers(l.id);
        }
    }
}
