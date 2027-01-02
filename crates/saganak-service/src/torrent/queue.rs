//! Which torrents count toward the queue's limits: slow ones give up their place, forced ones never take one.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use saganak_domain::download::{DownloadId, Status};
use saganak_domain::settings::Settings;
use saganak_domain::torrent::WaitReason;
use saganak_domain::torrent::queue::{SlowRule, TorrentCaps, TorrentCounts, is_slow, may_go_on_after_check};

use super::live::TorrentLive;
use crate::service::{DownloadService, Inner, lock};

/// How long a torrent has been slow.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Pace {
    below_since: Option<Instant>,
    pub slow: bool,
}

impl Pace {
    /// `live` is `None` while the file list is still being looked up.
    fn next(self, live: Option<&TorrentLive>, rule: &SlowRule, now: Instant) -> Self {
        if live.is_some_and(|l| l.checking.is_some()) {
            return Self::default();
        }
        let (down, up) = live.map_or((0, 0), |l| (l.down, l.up));
        let below = down < rule.down_bps && up < rule.up_bps;
        let below_since = below.then(|| self.below_since.unwrap_or(now));
        let below_ms = below_since.map_or(0, |at| {
            u64::try_from(now.duration_since(at).as_millis()).unwrap_or(u64::MAX)
        });
        Self {
            below_since,
            slow: is_slow(down, up, below_ms, self.slow, rule),
        }
    }
}

fn slow_rule(s: &Settings) -> Option<SlowRule> {
    s.torrent_ignore_slow.then(|| SlowRule {
        down_bps: u64::from(s.torrent_slow_down_kib) * 1024,
        up_bps: u64::from(s.torrent_slow_up_kib) * 1024,
        grace_ms: u64::from(s.torrent_slow_secs) * 1000,
    })
}

pub(super) fn caps(s: &Settings) -> TorrentCaps {
    TorrentCaps {
        max_downloads: usize::from(s.torrent_max_downloads.max(1)),
        max_seeds: usize::from(s.torrent_max_seeds),
        max_active: usize::from(s.torrent_max_active),
    }
}

impl Inner {
    /// The running and shared torrents that hold a place in the queue.
    pub(super) fn torrent_counts(&self) -> TorrentCounts {
        let running: Vec<DownloadId> = lock(&self.running).keys().copied().collect();
        let seeding: Vec<DownloadId> = lock(&self.torrent.seeding).keys().copied().collect();
        let pace = lock(&self.torrent.pace);
        let slow = |id: &DownloadId| pace.get(id).is_some_and(|p| p.slow);
        let forced = |id: &DownloadId| {
            self.repo
                .with(*id, |d| d.torrent.as_ref().is_some_and(|t| t.force_start))
                .unwrap_or(true)
        };
        let mut counts = TorrentCounts {
            seeding: seeding.iter().filter(|id| !slow(id) && !forced(id)).count(),
            ..TorrentCounts::default()
        };
        for id in running.iter().filter(|id| !slow(id) && !forced(id)) {
            match self
                .repo
                .with(*id, |d| d.torrent.is_some().then_some(d.status))
                .flatten()
            {
                None | Some(Status::Completed | Status::Seeding) => {}
                Some(Status::Checking) => counts.checking += 1,
                Some(_) => counts.downloading += 1,
            }
        }
        counts
    }

    pub(super) fn goes_on_after_check(&self, id: DownloadId) -> bool {
        let force = self
            .repo
            .with(id, |d| d.torrent.as_ref().is_some_and(|t| t.force_start))
            .unwrap_or(true);
        may_go_on_after_check(&self.torrent_counts(), &caps(&self.settings()), force)
    }

    /// Every torrent in the engine, whether it counts or not.
    pub(super) fn active_torrents(&self) -> Vec<DownloadId> {
        let running: Vec<DownloadId> = lock(&self.running).keys().copied().collect();
        let mut ids: Vec<DownloadId> = lock(&self.torrent.seeding).keys().copied().collect();
        ids.extend(
            running
                .into_iter()
                .filter(|id| self.repo.with(*id, |d| d.torrent.is_some()) == Some(true)),
        );
        ids.sort_unstable();
        ids.dedup();
        ids
    }

    /// Looks at every torrent's speed; when one has become slow, the next in the queue may start.
    pub(super) fn watch_pace(self: &Arc<Self>) {
        let rule = slow_rule(&self.settings());
        let active = self.active_torrents();
        let live = self.torrent.live.borrow().clone();
        let now = Instant::now();
        let freed = {
            let mut pace = lock(&self.torrent.pace);
            let next: HashMap<DownloadId, Pace> = rule.map_or_default(|rule| {
                active
                    .into_iter()
                    .map(|id| {
                        let old = pace.get(&id).copied().unwrap_or_default();
                        (id, old.next(live.get(&id).map(AsRef::as_ref), &rule, now))
                    })
                    .collect()
            });
            let freed = next
                .iter()
                .any(|(id, p)| p.slow && !pace.get(id).is_some_and(|old| old.slow));
            *pace = next;
            freed
        };
        if freed {
            self.pump();
        }
    }
}

impl DownloadService {
    /// Starts torrents, or shares finished ones, past every limit until they are paused.
    pub fn force_torrents(&self, ids: &[DownloadId]) {
        for id in ids {
            self.inner.repo.update(*id, |d| {
                if let Some(t) = d.torrent.as_mut() {
                    t.force_start = true;
                }
            });
        }
        self.resume(ids);
        self.inner.pump();
    }

    /// Starts torrents that wait because of files already in their place, checking and keeping what fits.
    pub fn use_existing_files(&self, ids: &[DownloadId]) {
        let mut accepted = Vec::new();
        for id in ids {
            self.inner.repo.update(*id, |d| {
                if let Some(t) = d.torrent.as_mut().filter(|t| t.wait == Some(WaitReason::ForeignFiles)) {
                    t.use_existing = true;
                    if let Some(adopt) = d.adopt.as_mut() {
                        adopt.accepted = true;
                    }
                    accepted.push(*id);
                }
            });
        }
        self.resume(&accepted);
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn live(down: u64, checking: Option<u16>) -> TorrentLive {
        TorrentLive {
            down,
            up: 0,
            uploaded: 0,
            ratio_percent: 0,
            peers: 0,
            seeds: 0,
            buckets: None,
            stalled: false,
            waiting: None,
            checking,
            pause_after_check: false,
            seed_eta: None,
        }
    }

    #[test]
    fn a_torrent_is_slow_only_after_a_while() {
        let rule = SlowRule {
            down_bps: 2000,
            up_bps: 1000,
            grace_ms: 60_000,
        };
        let start = Instant::now();
        let at = |s| start + Duration::from_secs(s);
        let fast = live(9000, None);
        let idle = live(10, None);
        let p = Pace::default().next(Some(&idle), &rule, at(0));
        assert!(!p.next(Some(&idle), &rule, at(59)).slow);
        let slow = p.next(Some(&idle), &rule, at(60));
        assert!(slow.slow);
        assert!(!slow.next(Some(&fast), &rule, at(65)).slow);
        let again = p.next(Some(&fast), &rule, at(30)).next(Some(&idle), &rule, at(61));
        assert!(!again.slow, "a fast moment starts the wait anew");
        assert!(
            !p.next(Some(&live(0, Some(400))), &rule, at(90)).slow,
            "checking isn't slow"
        );
        assert!(p.next(None, &rule, at(90)).slow, "a magnet nobody answers is");
    }
}
