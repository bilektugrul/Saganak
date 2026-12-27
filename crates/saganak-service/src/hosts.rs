use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use saganak_engine::{HostLimits, KnownLimit, RateGate, now_ms};
use saganak_store::Database;

/// What servers taught earlier downloads: request limits, connection limits and servers that serve only slices.
pub(crate) struct Hosts {
    db: Arc<Database>,
    gates: Mutex<HashMap<String, Arc<RateGate>>>,
}

/// What Sağanak remembers about one server, for showing and forgetting.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ServerRecord {
    pub host: String,
    /// The request limit and pace it set, as it stands now.
    pub rate: Option<HostLimits>,
    /// The most connections it allowed.
    pub connections: Option<u16>,
    /// It serves files only in bounded ranges.
    pub bounded: bool,
}

const PREFIXES: [&str; 3] = ["host_rate.", "host_conns.", "host_bounded."];
/// A connection limit learned longer ago than this may have changed.
const LIMIT_FRESH_MS: i64 = 24 * 3_600_000;

/// A connection limit saved as `limit:at`, `at` in epoch milliseconds. Older versions wrote only the limit, which
/// counts as learned long ago.
fn decode_limit(text: &str) -> Option<(u16, i64)> {
    let (limit, at) = text.split_once(':').unwrap_or((text, "0"));
    let limit = limit.parse().ok().filter(|n| *n > 0)?;
    Some((limit, at.parse().unwrap_or(0)))
}

pub(crate) fn host_of(url: &str) -> Option<String> {
    url::Url::parse(url).ok()?.host_str().map(str::to_ascii_lowercase)
}

/// The server's domain: a.b.example.com → example.com, x.example.co.uk → example.co.uk.
pub(crate) fn zone_of(host: &str) -> String {
    let labels: Vec<&str> = host.split('.').collect();
    if labels.len() <= 2 || host.chars().all(|c| c.is_ascii_digit() || c == '.') {
        return host.to_owned();
    }
    let n = labels.len();
    let country = labels[n - 1].len() == 2 && labels[n - 2].len() <= 3;
    let keep = if country && n > 3 {
        3
    } else if country {
        n
    } else {
        2
    };
    labels[n - keep..].join(".")
}

impl Hosts {
    pub fn new(db: Arc<Database>) -> Self {
        Self {
            db,
            gates: Mutex::default(),
        }
    }

    fn value(&self, key: &str) -> Option<String> {
        self.db.values().get(key).ok().flatten()
    }

    /// The request gate of a segment server, shared by every download from its domain: bans are per domain and
    /// segment servers fall under the same ban even when their subdomain changes from episode to episode. Without a
    /// record, the rate learned for the playlist server is used, but not its ban.
    pub fn rate_gate(&self, segment_url: &str, playlist_url: &str, connections: u16) -> Arc<RateGate> {
        let Some(zone) = host_of(segment_url).map(|h| zone_of(&h)) else {
            return Arc::new(RateGate::new(connections, None));
        };
        let mut gates = self.gates.lock().unwrap_or_else(PoisonError::into_inner);
        let gate = Arc::clone(gates.entry(zone.clone()).or_insert_with(|| {
            let initial = self
                .value(&format!("host_rate.{zone}"))
                .and_then(|v| HostLimits::decode(&v))
                .or_else(|| {
                    let playlist = host_of(playlist_url)?;
                    let limits = HostLimits::decode(&self.value(&format!("host_rate.{playlist}"))?)?;
                    Some(HostLimits {
                        banned_until: 0,
                        ..limits
                    })
                })
                .map(|l| l.aged(now_ms()));
            let db = Arc::clone(&self.db);
            let key = format!("host_rate.{zone}");
            Arc::new(RateGate::with(
                connections,
                initial,
                10_000,
                20,
                Box::new(move |limits| {
                    let _ = db.values().set(&key, &limits.encode());
                }),
            ))
        }));
        gate.raise_max(connections);
        gate
    }

    /// The most connections the server allowed before.
    pub fn known_limit(&self, url: &str) -> Option<KnownLimit> {
        let host = host_of(url)?;
        let (most, at) = decode_limit(&self.value(&format!("host_conns.{host}"))?)?;
        Some(KnownLimit {
            most,
            old: !(0..LIMIT_FRESH_MS).contains(&(now_ms().saturating_sub(at))),
        })
    }

    pub fn remember_limit(&self, url: &str, limit: u16) {
        if let Some(host) = host_of(url) {
            self.remember_host_limit(&host, limit);
        }
    }

    /// Keeps the latest limit seen and when it was.
    pub fn remember_host_limit(&self, host: &str, limit: u16) {
        self.write_limit(host, limit, now_ms());
    }

    /// The server allowed more than an old limit said. `Some(n)` is still old, so the next download goes on from
    /// there; `None` forgets the limit.
    pub fn raise_host_limit(&self, host: &str, limit: Option<u16>) {
        match limit {
            Some(limit) => self.write_limit(host, limit, 0),
            None => {
                let _ = self
                    .db
                    .values()
                    .remove(&format!("host_conns.{}", host.to_ascii_lowercase()));
            }
        }
    }

    fn write_limit(&self, host: &str, limit: u16, at: i64) {
        let host = host.to_ascii_lowercase();
        if host.is_empty() || limit == 0 {
            return;
        }
        let _ = self
            .db
            .values()
            .set(&format!("host_conns.{host}"), &format!("{limit}:{at}"));
    }

    /// Every server something is remembered about, by name.
    pub fn records(&self) -> Vec<ServerRecord> {
        let mut by_host: std::collections::BTreeMap<String, ServerRecord> = std::collections::BTreeMap::new();
        let values = self.db.values();
        for prefix in PREFIXES {
            for (key, value) in values.with_prefix(prefix).unwrap_or_default() {
                let host = key[prefix.len()..].to_owned();
                let record = by_host.entry(host.clone()).or_insert_with(|| ServerRecord {
                    host,
                    ..ServerRecord::default()
                });
                match prefix {
                    "host_rate." => record.rate = HostLimits::decode(&value).map(|l| l.aged(now_ms())),
                    "host_conns." => record.connections = decode_limit(&value).map(|(limit, _)| limit),
                    _ => record.bounded = true,
                }
            }
        }
        by_host.into_values().collect()
    }

    /// Forgets what was learned about `host`; `None` forgets every server. Downloads already running keep their pace.
    pub fn forget(&self, host: Option<&str>) {
        let values = self.db.values();
        for prefix in PREFIXES {
            match host {
                Some(h) => {
                    let _ = values.remove(&format!("{prefix}{h}"));
                }
                None => {
                    for (key, _) in values.with_prefix(prefix).unwrap_or_default() {
                        let _ = values.remove(&key);
                    }
                }
            }
        }
        let mut gates = self.gates.lock().unwrap_or_else(PoisonError::into_inner);
        match host {
            Some(h) => {
                gates.remove(h);
            }
            None => gates.clear(),
        }
    }

    /// The server serves the file only in bounded ranges.
    pub fn bounded(&self, url: &str) -> bool {
        host_of(url).is_some_and(|h| self.value(&format!("host_bounded.{h}")).is_some())
    }

    pub fn set_bounded(&self, url: &str) {
        if let Some(host) = host_of(url) {
            let _ = self.db.values().set(&format!("host_bounded.{host}"), "1");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zones() {
        assert_eq!(zone_of("a.b.example.com"), "example.com");
        assert_eq!(zone_of("x.example.co.uk"), "example.co.uk");
        assert_eq!(zone_of("example.co.uk"), "example.co.uk");
        assert_eq!(zone_of("192.168.1.10"), "192.168.1.10");
        assert_eq!(zone_of("localhost"), "localhost");
    }

    #[test]
    fn remembers_limits_and_bounded_servers() {
        let hosts = Hosts::new(Arc::new(Database::open_in_memory().unwrap()));
        assert_eq!(hosts.known_limit("https://a.example/x"), None);
        hosts.remember_limit("https://a.example/x", 4);
        hosts.remember_limit("https://a.example/y", 6);
        assert_eq!(
            hosts.known_limit("https://A.example/z"),
            Some(KnownLimit { most: 6, old: false })
        );
        assert!(!hosts.bounded("https://b.example/"));
        hosts.set_bounded("https://b.example/f");
        assert!(hosts.bounded("https://b.example/g"));
        let records = hosts.records();
        assert_eq!(records.len(), 2);
        assert_eq!(
            (records[0].host.as_str(), records[0].connections),
            ("a.example", Some(6))
        );
        assert!(records[1].bounded);
        hosts.forget(Some("a.example"));
        assert_eq!(hosts.known_limit("https://a.example/x"), None);
        assert_eq!(hosts.records().len(), 1);
        hosts.forget(None);
        assert_eq!(hosts.records(), Vec::<ServerRecord>::new());
    }

    #[test]
    fn a_servers_gate_opens_for_the_download_with_the_most_connections() {
        let hosts = Hosts::new(Arc::new(Database::open_in_memory().unwrap()));
        let list = "https://a.example/list.m3u8";
        let first = hosts.rate_gate("https://s1.a.example/1.ts", list, 2);
        let second = hosts.rate_gate("https://s2.a.example/1.ts", list, 8);
        assert!(Arc::ptr_eq(&first, &second));
        (0..64).for_each(|_| first.succeeded());
        assert_eq!(first.limit(), 8);
    }

    #[test]
    fn connection_limits_grow_old() {
        let hosts = Hosts::new(Arc::new(Database::open_in_memory().unwrap()));
        let day = LIMIT_FRESH_MS;
        for (saved, known) in [
            ("4".to_owned(), Some((4, true))),
            (format!("4:{}", now_ms()), Some((4, false))),
            (format!("4:{}", now_ms() - 2 * day), Some((4, true))),
            (format!("4:{}", now_ms() + day), Some((4, true))),
            ("0".to_owned(), None),
            ("x:1".to_owned(), None),
        ] {
            hosts.db.values().set("host_conns.a.example", &saved).unwrap();
            assert_eq!(
                hosts.known_limit("https://a.example/f").map(|k| (k.most, k.old)),
                known,
                "{saved}"
            );
            assert_eq!(hosts.records()[0].connections, known.map(|(most, _)| most), "{saved}");
        }
        hosts.raise_host_limit("A.example", Some(5));
        assert_eq!(
            hosts.known_limit("https://a.example/f"),
            Some(KnownLimit { most: 5, old: true })
        );
        hosts.raise_host_limit("a.example", None);
        assert_eq!(hosts.known_limit("https://a.example/f"), None);
    }
}
