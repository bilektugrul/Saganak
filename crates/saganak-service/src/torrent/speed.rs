//! Keeps torrents within the speed limits: the app's limit is shared with file downloads, and uploads get a cap of
//! their own that is measured when the user set none.

use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use saganak_domain::download::Download;
use saganak_domain::network::{NetType, NetworkState, TransferKind};
use saganak_domain::settings::Settings;
use saganak_domain::torrent::budget::{Pool, share};
use saganak_domain::torrent::upload_cap::{CapInput, Measure, ProbeAction, next_probe, note_measure, upload_cap};
use saganak_engine::now_ms;
use saganak_torrent::command::Command;
use saganak_torrent::limits::LOWEST_LIMIT;

use super::machine;
use crate::service::{Inner, lock};

const TICK: Duration = Duration::from_secs(1);
const PROBE: Duration = Duration::from_secs(30);
#[allow(clippy::cast_possible_truncation)]
const LOWEST_METERED_KIB: u32 = (LOWEST_LIMIT / 1024) as u32;

/// Where the app is connected, as far as an upload measurement is concerned: the kind and the local network's address.
fn network_id(state: NetworkState) -> u64 {
    let kind = match state.kind {
        None => 0,
        Some(NetType::Wired) => 1,
        Some(NetType::Wifi) => 2,
        Some(NetType::Cellular) => 3,
    };
    // Connecting a UDP socket sends nothing; it only picks the address the system would use.
    let local =
        std::net::UdpSocket::bind("0.0.0.0:0").and_then(|s| s.connect("192.0.2.1:9").and_then(|()| s.local_addr()));
    let subnet = match local.map(|a| a.ip()) {
        Ok(std::net::IpAddr::V4(ip)) => u32::from(ip) & 0xffff_ff00,
        _ => 0,
    };
    u64::from(subnet) << 8 | kind
}

/// What one look at the torrents and the network found.
#[derive(Clone, Copy)]
struct Seen {
    now: Instant,
    now_ms: i64,
    network: u64,
    /// Only as much is uploaded as metered connections allow.
    capped: bool,
    down: u64,
    up: u64,
}

/// Finds out how much the line can upload.
#[derive(Default)]
struct Uploads {
    measures: Vec<Measure>,
    network: u64,
    best_down: u64,
    at_cap_since: Option<Instant>,
    probe: Option<Probe>,
}

struct Probe {
    since: Instant,
    best: u64,
}

impl Uploads {
    /// The upload cap for now, and whether there is a new measurement to keep.
    fn next(&mut self, seen: Seen, settings: &Settings) -> (Option<u64>, bool) {
        if seen.network != self.network {
            *self = Self {
                measures: std::mem::take(&mut self.measures),
                network: seen.network,
                ..Self::default()
            };
        }
        self.best_down = self.best_down.max(seen.down);
        let automatic = settings.torrent_upload_limit.is_none() && !seen.capped;
        if !automatic {
            self.probe = None;
        }
        let mut measured = false;
        if let Some(probe) = &mut self.probe {
            probe.best = probe.best.max(seen.up);
            if seen.now.duration_since(probe.since) < PROBE {
                return (None, false);
            }
            let found = Measure {
                network: seen.network,
                best_bps: probe.best,
                at_ms: seen.now_ms,
                settled: false,
            };
            note_measure(&mut self.measures, found);
            self.probe = None;
            self.at_cap_since = None;
            measured = true;
        }
        let known = self
            .measures
            .iter()
            .find(|m| m.network == seen.network && m.valid(seen.now_ms));
        let cap = upload_cap(&CapInput {
            measured_up_bps: known.map(|m| m.best_bps),
            measured_down_bps: Some(self.best_down),
            metered: seen.capped,
            user_cap: settings.torrent_upload_limit,
            metered_cap_kib: settings.torrent_metered_upload_kib.max(LOWEST_METERED_KIB),
        });
        let at_cap = cap.is_some_and(|cap| seen.up >= cap / 10 * 9);
        self.at_cap_since = at_cap.then(|| self.at_cap_since.unwrap_or(seen.now));
        let at_cap_ms = self.at_cap_since.map_or(0, |at| {
            u64::try_from(seen.now.duration_since(at).as_millis()).unwrap_or(u64::MAX)
        });
        if automatic && seen.up > 0 && next_probe(known, at_cap_ms, seen.now_ms) == ProbeAction::Probe30s {
            self.probe = Some(Probe {
                since: seen.now,
                best: seen.up,
            });
            return (None, measured);
        }
        (cap, measured)
    }
}

/// Holds the download limit of each side between looks.
#[derive(Default)]
struct Shares {
    files: u64,
    torrents: u64,
}

/// The torrents' own limit within what the app's limit leaves them; 0 is no limit.
const fn stricter(a: u64, b: u64) -> u64 {
    match (a, b) {
        (0, x) | (x, 0) => x,
        (a, b) => {
            if a < b {
                a
            } else {
                b
            }
        }
    }
}

impl Inner {
    fn limit_files(&self, bytes_per_second: u64) {
        if self.global_throttle.rate() != bytes_per_second {
            self.global_throttle.set_rate(bytes_per_second);
        }
    }

    /// Shares the limits out once; `false` when no torrent is active.
    async fn share_speed(&self, shares: &mut Shares, uploads: &mut Uploads) -> bool {
        let settings = self.settings();
        let total = settings.global_speed_limit;
        let active = self.active_torrents();
        let Some(engine) = self.torrent.engine().filter(|_| !active.is_empty()) else {
            self.limit_files(total);
            *shares = Shares::default();
            return false;
        };
        let (down, up) = {
            let live = self.torrent.live.borrow();
            active
                .iter()
                .filter_map(|id| live.get(id))
                .fold((0, 0), |(down, up), l| (down + l.down, up + l.up))
        };
        let own = settings.torrent_download_limit;
        let torrents_down = if total == 0 {
            self.limit_files(0);
            own
        } else {
            let files: Vec<u64> = self
                .live
                .borrow()
                .iter()
                .filter(|(id, _)| !active.contains(id) && self.repo.with(**id, Download::from_device) != Some(true))
                .map(|(_, l)| l.speed)
                .collect();
            let downloading = active.len() > lock(&self.torrent.seeding).len();
            let (for_files, for_torrents) = share(
                total,
                Pool {
                    active: !files.is_empty(),
                    now_bps: files.iter().sum(),
                    share_bps: shares.files,
                },
                Pool {
                    active: downloading,
                    now_bps: down,
                    share_bps: shares.torrents,
                },
                LOWEST_LIMIT,
            );
            *shares = Shares {
                files: for_files,
                torrents: for_torrents,
            };
            self.limit_files(for_files);
            stricter(own, for_torrents)
        };
        let network = *self.network.borrow();
        let seen = Seen {
            now: Instant::now(),
            now_ms: now_ms(),
            network: network_id(network),
            capped: network.connected && (!network.unmetered || !self.network_permits(TransferKind::Share)),
            down,
            up,
        };
        let (cap, measured) = uploads.next(seen, &settings);
        if measured {
            machine::set_measures(&self.db, &uploads.measures);
        }
        engine
            .send(Command::SetSessionLimits {
                down: torrents_down,
                up: cap.unwrap_or(0),
            })
            .await;
        true
    }
}

pub(crate) fn watch_speed(inner: Weak<Inner>, engine: &saganak_torrent::EngineHandle) {
    let mut snapshots = engine.snapshots();
    tokio::spawn(async move {
        let mut shares = Shares::default();
        let mut uploads = Uploads {
            measures: inner.upgrade().map_or_default(|i: Arc<Inner>| machine::measures(&i.db)),
            ..Uploads::default()
        };
        loop {
            let Some(strong) = inner.upgrade() else { break };
            let active = strong.share_speed(&mut shares, &mut uploads).await;
            drop(strong);
            if active {
                tokio::time::sleep(TICK).await;
            } else if snapshots.changed().await.is_err() {
                break;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_line_is_measured_and_then_capped() {
        let settings = Settings::default();
        let start = Instant::now();
        let at = |secs: u64, up| Seen {
            now: start + Duration::from_secs(secs),
            now_ms: i64::try_from(secs).unwrap() * 1000,
            network: 5,
            capped: false,
            down: 0,
            up,
        };
        let mut uploads = Uploads::default();
        assert_eq!(
            uploads.next(at(0, 0), &settings),
            (Some(32 * 1024), false),
            "nobody asks yet"
        );
        assert_eq!(uploads.next(at(1, 20_000), &settings), (None, false));
        assert_eq!(uploads.next(at(20, 1_000_000), &settings), (None, false));
        assert_eq!(uploads.next(at(31, 900_000), &settings), (Some(800_000), true));
        assert_eq!(uploads.next(at(40, 790_000), &settings), (Some(800_000), false));
        assert_eq!(
            uploads.next(at(47, 790_000), &settings),
            (None, false),
            "the line may take more"
        );
        assert_eq!(uploads.next(at(78, 950_000), &settings), (Some(800_000), true));
        assert_eq!(
            uploads.next(at(160, 790_000), &settings).0,
            Some(800_000),
            "it doesn't, so not again that soon"
        );
        let elsewhere = Seen {
            network: 6,
            ..at(161, 0)
        };
        assert_eq!(uploads.next(elsewhere, &settings).0, Some(32 * 1024));
        let metered = Seen {
            capped: true,
            ..at(162, 90_000)
        };
        assert_eq!(
            uploads.next(metered, &settings),
            (Some(16 * 1024), false),
            "no probing there"
        );
        let own = Settings {
            torrent_upload_limit: Some(0),
            ..Settings::default()
        };
        assert_eq!(uploads.next(at(163, 90_000), &own), (None, false));
    }

    #[test]
    fn uploads_keep_a_little_where_the_rules_stop_sharing() {
        for (kib, expected) in [(0, 16), (32, 32)] {
            let settings = Settings {
                torrent_metered_upload_kib: kib,
                ..Settings::default()
            };
            let held = Seen {
                now: Instant::now(),
                now_ms: 0,
                network: 5,
                capped: true,
                down: 0,
                up: 0,
            };
            assert_eq!(Uploads::default().next(held, &settings).0, Some(expected * 1024));
        }
    }

    #[test]
    fn the_stricter_limit_counts() {
        assert_eq!(stricter(0, 5), 5);
        assert_eq!(stricter(5, 0), 5);
        assert_eq!(stricter(3, 5), 3);
        assert_eq!(stricter(0, 0), 0);
    }
}
