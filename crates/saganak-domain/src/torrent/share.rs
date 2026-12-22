//! When a finished torrent is shared and when sharing ends.

use super::{LimitHit, SeedStop, ShareAfter, ShareChoice, ShareLimits};

const MINUTE_MS: u64 = 60_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShareFacts {
    pub uploaded: u64,
    pub downloaded: u64,
    pub size: u64,
    pub seeding_ms: u64,
    pub idle_ms: u64,
    /// Complete copies others share, when known.
    pub other_seeds: Option<u32>,
    pub private: bool,
}

#[allow(clippy::struct_excessive_bools)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SharePolicy {
    pub after: ShareAfter,
    /// The user's answer when asked.
    pub consented: Option<bool>,
    pub metered: bool,
    pub metered_seed: bool,
    /// The app is visible, or may share while it isn't.
    pub background_ok: bool,
    pub global: ShareLimits,
    pub at_startup: bool,
    pub auto_resume: bool,
}

/// The limits that count for a torrent; `None` shares without end.
pub const fn effective_limits(choice: &ShareChoice, global: &ShareLimits) -> Option<ShareLimits> {
    match choice {
        ShareChoice::Global => Some(*global),
        ShareChoice::Unlimited => None,
        ShareChoice::Own(own) => Some(*own),
    }
}

/// Uploaded against the torrent's size, or against what was downloaded when that's more; files that were already there
/// don't make the ratio endless.
pub fn ratio_percent(uploaded: u64, downloaded: u64, size: u64) -> u32 {
    let base = u128::from(downloaded.max(size));
    (u128::from(uploaded) * 100)
        .checked_div(base)
        .map_or(0, |p| u32::try_from(p).unwrap_or(u32::MAX))
}

/// Each limit that is set, and whether it is reached.
fn reached(f: &ShareFacts, l: &ShareLimits) -> [Option<(LimitHit, bool)>; 4] {
    let minutes = |ms: u64, limit: u32| ms >= u64::from(limit) * MINUTE_MS;
    [
        l.ratio_percent.map(|limit| {
            let ratio = ratio_percent(f.uploaded, f.downloaded, f.size);
            (LimitHit::Ratio, ratio >= limit)
        }),
        l.seeding_minutes
            .map(|limit| (LimitHit::SeedingTime, minutes(f.seeding_ms, limit))),
        l.inactive_minutes
            .map(|limit| (LimitHit::Inactive, minutes(f.idle_ms, limit))),
        // Private trackers count sharing itself, however many others share.
        l.other_seeds
            .filter(|_| !f.private)
            .map(|limit| (LimitHit::OtherSeeds, f.other_seeds.is_some_and(|n| n >= limit))),
    ]
}

/// The limit that ends sharing: the first one reached, or with `match_all` the last once all are.
pub fn limit_hit(f: &ShareFacts, l: &ShareLimits) -> Option<LimitHit> {
    let set = reached(f, l).into_iter().flatten();
    if l.match_all {
        let mut last = None;
        for (hit, done) in set {
            if !done {
                return None;
            }
            last = Some(hit);
        }
        last
    } else {
        set.filter(|(_, done)| *done).map(|(hit, _)| hit).next()
    }
}

/// Why a finished torrent isn't shared; `None` shares it.
pub fn seed_decision(f: &ShareFacts, p: &SharePolicy, choice: &ShareChoice) -> Option<SeedStop> {
    match (p.after, p.consented) {
        (ShareAfter::Never, _) | (ShareAfter::Ask, Some(false)) => return Some(SeedStop::Declined),
        (ShareAfter::Ask, None) => return Some(SeedStop::AwaitingConsent),
        (ShareAfter::Ask, Some(true)) | (ShareAfter::Always, _) => {}
    }
    if p.metered && !p.metered_seed {
        return Some(SeedStop::Metered);
    }
    if !p.background_ok {
        return Some(SeedStop::Background);
    }
    if let Some(hit) = effective_limits(choice, &p.global).and_then(|l| limit_hit(f, &l)) {
        return Some(SeedStop::Limit(hit));
    }
    (p.at_startup && !p.auto_resume).then_some(SeedStop::User)
}

/// How long sharing goes on at this upload speed; `None` when that can't be told.
pub fn seed_eta_ms(f: &ShareFacts, l: &ShareLimits, up_bps: u64) -> Option<u64> {
    let ratio = |limit: u32| {
        let goal = u128::from(f.downloaded.max(f.size)) * u128::from(limit);
        let left = goal.div_ceil(100).saturating_sub(u128::from(f.uploaded));
        (left * 1000)
            .checked_div(u128::from(up_bps))
            .map(|ms| u64::try_from(ms).unwrap_or(u64::MAX))
    };
    let left: Vec<Option<u64>> = reached(f, l)
        .into_iter()
        .flatten()
        .map(|(hit, done)| {
            if done {
                return Some(0);
            }
            match hit {
                LimitHit::Ratio => l.ratio_percent.and_then(ratio),
                LimitHit::SeedingTime => l
                    .seeding_minutes
                    .map(|m| (u64::from(m) * MINUTE_MS).saturating_sub(f.seeding_ms)),
                LimitHit::Inactive if up_bps == 0 => l
                    .inactive_minutes
                    .map(|m| (u64::from(m) * MINUTE_MS).saturating_sub(f.idle_ms)),
                LimitHit::Inactive | LimitHit::OtherSeeds => None,
            }
        })
        .collect();
    if l.match_all {
        left.into_iter().collect::<Option<Vec<_>>>()?.into_iter().max()
    } else {
        left.into_iter().flatten().min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FACTS: ShareFacts = ShareFacts {
        uploaded: 500,
        downloaded: 1000,
        size: 1000,
        seeding_ms: 10 * MINUTE_MS,
        idle_ms: 5 * MINUTE_MS,
        other_seeds: Some(4),
        private: false,
    };

    fn limits(ratio: Option<u32>, minutes: Option<u32>, idle: Option<u32>, seeds: Option<u32>) -> ShareLimits {
        ShareLimits {
            ratio_percent: ratio,
            seeding_minutes: minutes,
            inactive_minutes: idle,
            other_seeds: seeds,
            ..ShareLimits::default()
        }
    }

    const fn policy() -> SharePolicy {
        SharePolicy {
            after: ShareAfter::Always,
            consented: None,
            metered: false,
            metered_seed: false,
            background_ok: true,
            global: ShareLimits {
                ratio_percent: Some(100),
                seeding_minutes: Some(24 * 60),
                inactive_minutes: None,
                other_seeds: None,
                action: crate::torrent::LimitAction::StopSeeding,
                match_all: false,
            },
            at_startup: false,
            auto_resume: true,
        }
    }

    #[test]
    fn ratios() {
        assert_eq!(ratio_percent(500, 1000, 1000), 50);
        assert_eq!(ratio_percent(500, 0, 1000), 50, "files already there");
        assert_eq!(ratio_percent(3000, 2000, 1000), 150, "downloaded twice");
        assert_eq!(ratio_percent(10, 0, 0), 0);
        assert_eq!(ratio_percent(u64::MAX, 1, 1), u32::MAX);
    }

    #[test]
    fn any_limit_or_all_of_them() {
        let table = [
            (limits(None, None, None, None), None, None),
            (
                limits(Some(50), None, None, None),
                Some(LimitHit::Ratio),
                Some(LimitHit::Ratio),
            ),
            (limits(Some(51), None, None, None), None, None),
            (
                limits(Some(51), Some(10), None, None),
                Some(LimitHit::SeedingTime),
                None,
            ),
            (
                limits(Some(50), Some(10), Some(5), None),
                Some(LimitHit::Ratio),
                Some(LimitHit::Inactive),
            ),
            (limits(None, None, Some(6), Some(4)), Some(LimitHit::OtherSeeds), None),
            (limits(None, None, None, Some(5)), None, None),
        ];
        for (set, any, all) in table {
            assert_eq!(limit_hit(&FACTS, &set), any, "{set:?}");
            let set = ShareLimits { match_all: true, ..set };
            assert_eq!(limit_hit(&FACTS, &set), all, "{set:?}");
        }
        let private = ShareFacts { private: true, ..FACTS };
        assert_eq!(limit_hit(&private, &limits(None, None, None, Some(1))), None);
        let unknown = ShareFacts {
            other_seeds: None,
            ..FACTS
        };
        assert_eq!(limit_hit(&unknown, &limits(None, None, None, Some(1))), None);
    }

    #[test]
    fn a_reached_limit_stays_reached() {
        for match_all in [false, true] {
            let set = ShareLimits {
                match_all,
                ..limits(Some(120), Some(30), None, None)
            };
            let mut hit = false;
            for step in 0..200u64 {
                let facts = ShareFacts {
                    uploaded: step * 13,
                    seeding_ms: step * 17_000,
                    ..FACTS
                };
                let now = limit_hit(&facts, &set).is_some();
                assert!(now || !hit, "step {step}, all {match_all}");
                hit = now;
            }
            assert!(hit);
        }
    }

    #[test]
    fn decisions() {
        let decide = |p: SharePolicy| seed_decision(&FACTS, &p, &ShareChoice::Global);
        let ask = |consented| SharePolicy {
            after: ShareAfter::Ask,
            consented,
            ..policy()
        };
        assert_eq!(decide(policy()), None);
        assert_eq!(decide(ask(None)), Some(SeedStop::AwaitingConsent));
        assert_eq!(decide(ask(Some(false))), Some(SeedStop::Declined));
        assert_eq!(decide(ask(Some(true))), None);
        let never = SharePolicy {
            after: ShareAfter::Never,
            consented: Some(true),
            ..policy()
        };
        assert_eq!(decide(never), Some(SeedStop::Declined));
        let metered = SharePolicy {
            metered: true,
            background_ok: false,
            ..policy()
        };
        assert_eq!(decide(metered), Some(SeedStop::Metered));
        let allowed = SharePolicy {
            metered_seed: true,
            ..metered
        };
        assert_eq!(decide(allowed), Some(SeedStop::Background));
        let startup = SharePolicy {
            at_startup: true,
            auto_resume: false,
            ..policy()
        };
        assert_eq!(decide(startup), Some(SeedStop::User));
        let done = ShareFacts {
            uploaded: 1000,
            ..FACTS
        };
        assert_eq!(
            seed_decision(&done, &startup, &ShareChoice::Global),
            Some(SeedStop::Limit(LimitHit::Ratio))
        );
        assert_eq!(seed_decision(&done, &policy(), &ShareChoice::Unlimited), None);
        let own = ShareChoice::Own(limits(Some(200), None, None, None));
        assert_eq!(seed_decision(&done, &policy(), &own), None);
    }

    #[test]
    fn time_left() {
        let both = limits(Some(100), Some(20), None, None);
        assert_eq!(seed_eta_ms(&FACTS, &both, 100), Some(5000));
        assert_eq!(seed_eta_ms(&FACTS, &both, 0), Some(10 * MINUTE_MS));
        let all = ShareLimits {
            match_all: true,
            ..both
        };
        assert_eq!(seed_eta_ms(&FACTS, &all, 100), Some(10 * MINUTE_MS));
        assert_eq!(seed_eta_ms(&FACTS, &all, 0), None, "the ratio never gets there");
        assert_eq!(
            seed_eta_ms(&FACTS, &limits(None, None, Some(6), None), 0),
            Some(MINUTE_MS)
        );
        assert_eq!(seed_eta_ms(&FACTS, &limits(None, None, None, None), 100), None);
        assert_eq!(seed_eta_ms(&FACTS, &limits(Some(50), None, None, None), 0), Some(0));
    }
}
