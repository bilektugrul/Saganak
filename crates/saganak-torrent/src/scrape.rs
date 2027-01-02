//! Asking HTTP trackers how many share a torrent, through the relay like every other tracker request.

use std::collections::BTreeMap;

use saganak_domain::bencode;
use saganak_net::HttpClient;

use crate::announce::{Reach, http};
use crate::relay::Relay;
use crate::status::HashKey;

/// Torrents asked for in one request.
const TOGETHER: usize = 50;
const WINDOW_MS: u64 = 6 * 3_600_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScrapeRow {
    pub complete: u32,
    pub incomplete: u32,
    pub downloaded: u32,
}

/// A tracker supports it when the last part of its address starts with `announce`.
pub fn scrape_url(announce: &str) -> Option<String> {
    let mut url = url::Url::parse(announce).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let (folder, last) = url.path().rsplit_once('/')?;
    let rest = last.strip_prefix("announce")?;
    let path = format!("{folder}/scrape{rest}");
    url.set_path(&path);
    Some(url.into())
}

fn with_hashes(url: &str, hashes: &[HashKey]) -> String {
    use std::fmt::Write as _;
    let mut out = url.to_owned();
    for hash in hashes {
        out.push(if out.contains('?') { '&' } else { '?' });
        out.push_str("info_hash=");
        for byte in hash {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

fn read(body: &[u8]) -> Vec<(HashKey, ScrapeRow)> {
    let Ok(root) = bencode::parse(body, 8, 100_000) else {
        return Vec::new();
    };
    let Some(bencode::Value::Dict(files)) = root.get("files") else {
        return Vec::new();
    };
    let count = |v: &bencode::Value<'_>, key| {
        v.get(key)
            .and_then(bencode::Value::int)
            .and_then(|n| u32::try_from(n).ok())
            .unwrap_or(0)
    };
    files
        .iter()
        .filter_map(|e| {
            let row = ScrapeRow {
                complete: count(&e.value, "complete"),
                incomplete: count(&e.value, "incomplete"),
                downloaded: count(&e.value, "downloaded"),
            };
            Some((HashKey::try_from(e.key).ok()?, row))
        })
        .collect()
}

pub(crate) async fn over_http(
    client: &HttpClient,
    reach: &Reach,
    tracker: &str,
    keys: &[HashKey],
) -> Vec<(HashKey, ScrapeRow)> {
    let mut out = Vec::new();
    let Some(url) = scrape_url(tracker) else { return out };
    for some in keys.chunks(TOGETHER) {
        let Some((200, body)) = http::fetch(client, reach, &with_hashes(&url, some)).await else {
            break;
        };
        out.extend(read(&body).into_iter().filter(|(key, _)| some.contains(key)));
    }
    out
}

impl Relay {
    /// What each tracker of these torrents says, by the tracker's address. Trackers that can't be asked or don't
    /// answer are left out.
    pub async fn scrape(&self, keys: &[HashKey]) -> Vec<(HashKey, String, ScrapeRow)> {
        let mut by_tracker: BTreeMap<String, Vec<HashKey>> = BTreeMap::new();
        for key in keys {
            for tracker in self.trackers_of(*key) {
                let asked = by_tracker.entry(tracker).or_default();
                if !asked.contains(key) {
                    asked.push(*key);
                }
            }
        }
        let mut out = Vec::new();
        for (tracker, hashes) in by_tracker {
            let Some(url) = scrape_url(&tracker) else { continue };
            for some in hashes.chunks(TOGETHER) {
                let Some((200, body)) = self.fetch(&with_hashes(&url, some)).await else {
                    break;
                };
                let rows = read(&body).into_iter().filter(|(key, _)| some.contains(key));
                out.extend(rows.map(|(key, row)| (key, tracker.clone(), row)));
            }
        }
        out
    }
}

/// How many others share a torrent: the median of what trackers said in the last six hours, so one that is wrong
/// doesn't decide, or the complete peers seen when that's more. `history` holds when and how many.
pub fn other_seeds(history: &[(u64, u32)], complete_peers: u32, now_ms: u64) -> u32 {
    let mut counts: Vec<u32> = history
        .iter()
        .filter(|(at, _)| now_ms.saturating_sub(*at) <= WINDOW_MS)
        .map(|(_, n)| *n)
        .collect();
    counts.sort_unstable();
    let median = counts.get(counts.len() / 2).copied().unwrap_or(0);
    median.max(complete_peers)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrape_addresses() {
        let table = [
            ("http://t.example/announce", Some("http://t.example/scrape")),
            (
                "https://t.example/key/announce.php?passkey=x",
                Some("https://t.example/key/scrape.php?passkey=x"),
            ),
            ("http://t.example/a", None),
            ("http://t.example/announce/key", None),
            ("udp://t.example/announce", None),
            ("nonsense", None),
        ];
        for (announce, scrape) in table {
            assert_eq!(scrape_url(announce).as_deref(), scrape, "{announce}");
        }
        let asked = with_hashes("http://t.example/scrape?k=1", &[[0xab; 20]]);
        assert!(asked.starts_with("http://t.example/scrape?k=1&info_hash=%AB%AB"));
        assert!(with_hashes("http://t.example/scrape", &[[0; 20]]).contains("?info_hash=%00"));
    }

    #[test]
    fn one_wrong_tracker_does_not_decide() {
        let hour = 3_600_000;
        assert_eq!(other_seeds(&[], 0, 0), 0);
        assert_eq!(other_seeds(&[(0, 5), (1, 6), (2, 9000)], 0, hour), 6);
        assert_eq!(other_seeds(&[(0, 5), (1, 6), (2, 7)], 20, hour), 20);
        assert_eq!(
            other_seeds(&[(0, 500), (7 * hour, 3)], 0, 8 * hour),
            3,
            "old counts expire"
        );
    }
}
