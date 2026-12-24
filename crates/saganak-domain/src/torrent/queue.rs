//! How many torrents may download, share and run at once.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TorrentCounts {
    pub downloading: usize,
    pub seeding: usize,
    /// Checking files counts as downloading work but not toward the download limit.
    pub checking: usize,
}

/// 0 means no limit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TorrentCaps {
    pub max_downloads: usize,
    pub max_seeds: usize,
    pub max_active: usize,
}

const fn below(count: usize, cap: usize) -> bool {
    cap == 0 || count < cap
}

/// A forced start ignores every limit.
pub const fn may_start_download(counts: &TorrentCounts, caps: &TorrentCaps, force: bool) -> bool {
    force
        || (below(counts.downloading, caps.max_downloads)
            && below(counts.downloading + counts.seeding + counts.checking, caps.max_active))
}

/// Whether a torrent whose check just ended may go on; `counts` includes it. Another may have started meanwhile, as
/// checking doesn't count toward the download limit.
pub const fn may_go_on_after_check(counts: &TorrentCounts, caps: &TorrentCaps, force: bool) -> bool {
    force || caps.max_downloads == 0 || counts.downloading <= caps.max_downloads
}

pub const fn may_start_seeding(counts: &TorrentCounts, caps: &TorrentCaps, force: bool) -> bool {
    force
        || (below(counts.seeding, caps.max_seeds)
            && below(counts.downloading + counts.seeding + counts.checking, caps.max_active))
}

/// The speeds below which a torrent counts as slow, and for how long it must stay there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SlowRule {
    pub down_bps: u64,
    pub up_bps: u64,
    pub grace_ms: u64,
}

const fn clearly_above(limit: u64) -> u64 {
    limit.saturating_add(limit / 2)
}

/// A slow torrent doesn't hold its place in the queue. It must be clearly faster to count again, so it doesn't go back
/// and forth.
pub const fn is_slow(down_bps: u64, up_bps: u64, below_ms: u64, was_slow: bool, rule: &SlowRule) -> bool {
    if was_slow {
        down_bps <= clearly_above(rule.down_bps) && up_bps <= clearly_above(rule.up_bps)
    } else {
        down_bps < rule.down_bps && up_bps < rule.up_bps && below_ms >= rule.grace_ms
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn counts(downloading: usize, seeding: usize, checking: usize) -> TorrentCounts {
        TorrentCounts {
            downloading,
            seeding,
            checking,
        }
    }

    #[test]
    fn slow_torrents() {
        let rule = SlowRule {
            down_bps: 2000,
            up_bps: 1000,
            grace_ms: 60_000,
        };
        let table = [
            (1999, 999, 60_000, false, true),
            (1999, 999, 59_999, false, false),
            (2000, 0, 90_000, false, false),
            (0, 1000, 90_000, false, false),
            (3000, 1500, 0, true, true),
            (3001, 0, 0, true, false),
            (0, 1501, 0, true, false),
        ];
        for (down, up, below, was, slow) in table {
            assert_eq!(is_slow(down, up, below, was, &rule), slow, "{down} {up} {below} {was}");
        }
    }

    #[test]
    fn limits() {
        let caps = TorrentCaps {
            max_downloads: 3,
            max_seeds: 2,
            max_active: 5,
        };
        let table = [
            (counts(0, 0, 0), false, true, true),
            (counts(3, 0, 0), false, false, true),
            (counts(2, 2, 0), false, true, false),
            (counts(2, 1, 2), false, false, false),
            (counts(3, 2, 0), true, true, true),
        ];
        for (c, force, download, seed) in table {
            assert_eq!(may_start_download(&c, &caps, force), download, "{c:?}");
            assert_eq!(may_start_seeding(&c, &caps, force), seed, "{c:?}");
        }
        assert!(may_go_on_after_check(&counts(3, 0, 0), &caps, false));
        assert!(!may_go_on_after_check(&counts(4, 0, 0), &caps, false));
        assert!(may_go_on_after_check(&counts(4, 0, 0), &caps, true));
        let open = TorrentCaps {
            max_downloads: 0,
            max_seeds: 0,
            max_active: 0,
        };
        assert!(may_start_download(&counts(1000, 1000, 10), &open, false));
    }
}
