//! Fetching a magnet's metadata from peers, with progress and a hint when it takes long.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use crate::status::HashKey;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LookupPhase {
    #[default]
    TrackersFirst,
    WithDht,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LookupProgress {
    pub elapsed_ms: u64,
    pub trackers: u32,
    pub dht_on: bool,
    pub dht_nodes: u32,
    pub peers_seen: u32,
    pub phase: LookupPhase,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HintFacts {
    pub dht: bool,
    pub proxy: bool,
    pub adapter_down: Option<String>,
    pub incoming_seen: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LookupHint {
    NoTrackersNoDht,
    ProxyNoDht,
    AdapterDown(String),
    NoIncoming,
    Blocked,
}

pub const HINT_AFTER: Duration = Duration::from_secs(30);
pub const DHT_AFTER: Duration = Duration::from_secs(10);
pub const GIVE_UP_AFTER: Duration = Duration::from_secs(600);

pub const FIRST_ATTEMPT: Duration = Duration::from_secs(10);

const MET_LOOKUPS: usize = 32;
const MET_PEERS: usize = 200;
const MET_FRESH: Duration = Duration::from_mins(10);

/// The peers a lookup heard of, so the torrent it becomes doesn't have to find them again.
#[derive(Default)]
pub(crate) struct Met(Mutex<HashMap<HashKey, (Instant, Vec<SocketAddr>)>>);

impl Met {
    pub(crate) fn keep(&self, key: HashKey, mut peers: Vec<SocketAddr>) {
        peers.truncate(MET_PEERS);
        let mut met = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        met.retain(|_, (at, _)| at.elapsed() < MET_FRESH);
        if met.len() < MET_LOOKUPS {
            met.insert(key, (Instant::now(), peers));
        }
    }

    pub(crate) fn take(&self, key: &HashKey) -> Vec<SocketAddr> {
        let found = self.0.lock().unwrap_or_else(PoisonError::into_inner).remove(key);
        found
            .filter(|(at, _)| at.elapsed() < MET_FRESH)
            .map_or_default(|(_, peers)| peers)
    }
}

/// How long the `n`th attempt runs. librqbit asks each peer only once in an attempt, so one that didn't answer
/// at first gets another chance in the next.
pub fn attempt_time(first: Duration, n: u32) -> Duration {
    first * (1 << n.min(4))
}

/// How often a magnet that names its peers is tried again when all of them failed at once.
pub const PEER_RETRIES: u32 = 3;

/// Why a lookup may be slow, once it has run for `after`.
pub fn lookup_hint(p: &LookupProgress, facts: &HintFacts, after: Duration) -> Option<LookupHint> {
    if u128::from(p.elapsed_ms) < after.as_millis() {
        return None;
    }
    if let Some(name) = &facts.adapter_down {
        return Some(LookupHint::AdapterDown(name.clone()));
    }
    if p.trackers == 0 && !facts.dht {
        return Some(if facts.proxy {
            LookupHint::ProxyNoDht
        } else {
            LookupHint::NoTrackersNoDht
        });
    }
    if p.peers_seen == 0 && p.dht_on && p.dht_nodes == 0 {
        return Some(LookupHint::Blocked);
    }
    (!facts.incoming_seen).then_some(LookupHint::NoIncoming)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attempts_grow_up_to_a_limit() {
        let seconds: Vec<u64> = (0..7).map(|n| attempt_time(FIRST_ATTEMPT, n).as_secs()).collect();
        assert_eq!(seconds, [10, 20, 40, 80, 160, 160, 160]);
    }

    #[test]
    fn hints_by_what_is_missing() {
        let late = LookupProgress {
            elapsed_ms: 31_000,
            ..LookupProgress::default()
        };
        let facts = HintFacts::default();
        assert_eq!(lookup_hint(&LookupProgress::default(), &facts, HINT_AFTER), None);
        assert_eq!(
            lookup_hint(&late, &facts, HINT_AFTER),
            Some(LookupHint::NoTrackersNoDht)
        );
        let proxied = HintFacts {
            proxy: true,
            ..facts.clone()
        };
        assert_eq!(lookup_hint(&late, &proxied, HINT_AFTER), Some(LookupHint::ProxyNoDht));
        let down = HintFacts {
            adapter_down: Some("VPN".into()),
            ..facts.clone()
        };
        assert_eq!(
            lookup_hint(&late, &down, HINT_AFTER),
            Some(LookupHint::AdapterDown("VPN".into()))
        );
        let dht_dead = LookupProgress {
            dht_on: true,
            trackers: 1,
            ..late
        };
        let with_dht = HintFacts {
            dht: true,
            ..facts.clone()
        };
        assert_eq!(lookup_hint(&dht_dead, &with_dht, HINT_AFTER), Some(LookupHint::Blocked));
        let ok = LookupProgress {
            dht_on: true,
            dht_nodes: 40,
            trackers: 1,
            ..late
        };
        assert_eq!(lookup_hint(&ok, &with_dht, HINT_AFTER), Some(LookupHint::NoIncoming));
        let open = HintFacts {
            incoming_seen: true,
            ..with_dht
        };
        assert_eq!(lookup_hint(&ok, &open, HINT_AFTER), None);
    }
}
