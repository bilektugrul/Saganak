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

pub const fn may_start_seeding(counts: &TorrentCounts, caps: &TorrentCaps, force: bool) -> bool {
    force
        || (below(counts.seeding, caps.max_seeds)
            && below(counts.downloading + counts.seeding + counts.checking, caps.max_active))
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
        let open = TorrentCaps {
            max_downloads: 0,
            max_seeds: 0,
            max_active: 0,
        };
        assert!(may_start_download(&counts(1000, 1000, 10), &open, false));
    }
}
