//! How fast torrents may upload when the user set no limit: enough to be a good peer without filling the line.

use serde::{Deserialize, Serialize};

const LEAST: u64 = 32 * 1024;
const HOUR_MS: i64 = 3_600_000;
/// How long uploads stay at the cap before it is tried again: while the line's best isn't found, and afterwards.
const AT_CAP_GROWING_MS: u64 = 15_000;
const AT_CAP_MS: u64 = 60_000;
/// The least time between two probes once the line's best is found.
const PROBE_GAP_MS: i64 = 600_000;
/// Networks a measurement is kept for.
const MOST_NETWORKS: usize = 8;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CapInput {
    pub measured_up_bps: Option<u64>,
    pub measured_down_bps: Option<u64>,
    pub metered: bool,
    /// `None` picks one automatically, 0 is no limit.
    pub user_cap: Option<u64>,
    pub metered_cap_kib: u32,
}

/// Bytes per second torrents may upload together; `None` for no limit.
pub fn upload_cap(i: &CapInput) -> Option<u64> {
    let metered = i.metered.then(|| u64::from(i.metered_cap_kib) * 1024);
    let usual = match i.user_cap {
        Some(0) => None,
        Some(cap) => Some(cap),
        None => {
            let guess = i
                .measured_up_bps
                .map_or_else(|| i.measured_down_bps.unwrap_or(0) / 10, |up| up / 5 * 4);
            Some(guess.max(LEAST))
        }
    };
    match (usual, metered) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

/// The best upload speed seen on a network, which is known only by a fingerprint.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Measure {
    pub network: u64,
    pub best_bps: u64,
    pub at_ms: i64,
    /// A later probe found hardly more, so this is what the line takes and not what the first few peers asked for.
    #[serde(default)]
    pub settled: bool,
}

impl Measure {
    const fn age_ms(&self, now_ms: i64) -> i64 {
        now_ms - self.at_ms
    }

    /// Counts for a day; one from the future means the clock was changed.
    pub const fn valid(&self, now_ms: i64) -> bool {
        self.age_ms(now_ms) >= 0 && self.age_ms(now_ms) < 24 * HOUR_MS
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProbeAction {
    None,
    /// Upload without a cap for 30 seconds to see what the line takes.
    Probe30s,
}

/// Measures a new network, and again when uploads stay at the cap: soon while every probe finds more, rarely once
/// one didn't.
pub fn next_probe(m: Option<&Measure>, at_cap_ms: u64, now_ms: i64) -> ProbeAction {
    match m.filter(|m| m.valid(now_ms)) {
        None => ProbeAction::Probe30s,
        Some(m) if !m.settled && at_cap_ms >= AT_CAP_GROWING_MS => ProbeAction::Probe30s,
        Some(m) if at_cap_ms >= AT_CAP_MS && m.age_ms(now_ms) >= PROBE_GAP_MS => ProbeAction::Probe30s,
        Some(_) => ProbeAction::None,
    }
}

/// Notes what a probe reached. A valid earlier result is only replaced by a higher one, since a probe can be slow for
/// lack of peers; the oldest networks go first when there are too many.
pub fn note_measure(measures: &mut Vec<Measure>, seen: Measure) {
    let mut kept = Measure { settled: false, ..seen };
    if let Some(i) = measures.iter().position(|m| m.network == seen.network) {
        let old = measures.swap_remove(i);
        if old.valid(seen.at_ms) {
            kept.settled = seen.best_bps <= old.best_bps + old.best_bps / 10;
            kept.best_bps = seen.best_bps.max(old.best_bps);
        }
    }
    measures.push(kept);
    measures.sort_by_key(|m| std::cmp::Reverse(m.at_ms));
    measures.truncate(MOST_NETWORKS);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caps() {
        let auto = CapInput {
            metered_cap_kib: 16,
            ..CapInput::default()
        };
        let table = [
            (auto, Some(LEAST)),
            (
                CapInput {
                    measured_up_bps: Some(1_000_000),
                    measured_down_bps: Some(50_000_000),
                    ..auto
                },
                Some(800_000),
            ),
            (
                CapInput {
                    measured_down_bps: Some(5_000_000),
                    ..auto
                },
                Some(500_000),
            ),
            (
                CapInput {
                    measured_up_bps: Some(1000),
                    ..auto
                },
                Some(LEAST),
            ),
            (
                CapInput {
                    user_cap: Some(0),
                    ..auto
                },
                None,
            ),
            (
                CapInput {
                    user_cap: Some(20_000),
                    ..auto
                },
                Some(20_000),
            ),
            (
                CapInput {
                    user_cap: Some(0),
                    metered: true,
                    ..auto
                },
                Some(16 * 1024),
            ),
            (
                CapInput {
                    user_cap: Some(10_000),
                    metered: true,
                    ..auto
                },
                Some(10_000),
            ),
        ];
        for (input, cap) in table {
            assert_eq!(upload_cap(&input), cap, "{input:?}");
        }
    }

    #[test]
    fn probes() {
        let m = Measure {
            network: 1,
            best_bps: 1000,
            at_ms: 0,
            settled: true,
        };
        let growing = Measure { settled: false, ..m };
        assert_eq!(next_probe(Some(&growing), 14_999, 20_000), ProbeAction::None);
        assert_eq!(next_probe(Some(&growing), 15_000, 20_000), ProbeAction::Probe30s);
        assert_eq!(next_probe(None, 0, 0), ProbeAction::Probe30s);
        assert_eq!(next_probe(Some(&m), 0, 2 * HOUR_MS), ProbeAction::None);
        assert_eq!(next_probe(Some(&m), 60_000, 2 * HOUR_MS), ProbeAction::Probe30s);
        assert_eq!(next_probe(Some(&m), 60_000, PROBE_GAP_MS - 1), ProbeAction::None);
        assert_eq!(next_probe(Some(&m), 0, 24 * HOUR_MS), ProbeAction::Probe30s);
        assert_eq!(
            next_probe(Some(&m), 0, -1),
            ProbeAction::Probe30s,
            "the clock went back"
        );
    }

    #[test]
    fn measures_only_grow_within_a_day() {
        let measure = |network, best_bps, at_ms| Measure {
            network,
            best_bps,
            at_ms,
            settled: false,
        };
        let mut all = Vec::new();
        note_measure(&mut all, measure(1, 900, 0));
        note_measure(&mut all, measure(1, 500, HOUR_MS));
        let settled = Measure {
            settled: true,
            ..measure(1, 900, HOUR_MS)
        };
        assert_eq!(all, [settled]);
        note_measure(&mut all, measure(1, 1200, 2 * HOUR_MS));
        assert_eq!(all, [measure(1, 1200, 2 * HOUR_MS)], "there was more to find");
        note_measure(&mut all, measure(1, 500, 30 * HOUR_MS));
        assert_eq!(all, [measure(1, 500, 30 * HOUR_MS)]);
        for i in 2..20 {
            note_measure(&mut all, measure(i, 1, 31 * HOUR_MS + i64::try_from(i).unwrap()));
        }
        assert_eq!(all.len(), MOST_NETWORKS);
        assert_eq!(all[0].network, 19);
    }
}
