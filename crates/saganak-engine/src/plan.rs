use std::time::Instant;

use saganak_domain::download::ResumeSupport;
use saganak_domain::segments::SegmentState;

/// One part of the file and what its connection is doing. A part is known by its first byte, which never changes.
#[allow(clippy::struct_excessive_bools)]
#[derive(Clone, Debug)]
pub struct Seg {
    pub start: u64,
    /// Inclusive; `None` while the size is unknown.
    pub end: Option<u64>,
    pub pos: u64,
    pub active: bool,
    pub connected: bool,
    /// Its reply runs to the end of the file, so a grown end is read from the same reply.
    pub streaming: bool,
    pub last_error: Option<String>,
    pub retry_at: Option<Instant>,
    pub worker: Option<usize>,
    /// Downloaded with a plain request from the start of the file, without a range.
    pub plain: bool,
    pub first_data: Option<Instant>,
    pub last_data: Option<Instant>,
    pub measured: u64,
}

impl Seg {
    pub const fn new(start: u64, end: Option<u64>, pos: u64) -> Self {
        Self {
            start,
            end,
            pos,
            active: false,
            connected: false,
            streaming: false,
            last_error: None,
            retry_at: None,
            worker: None,
            plain: false,
            first_data: None,
            last_data: None,
            measured: 0,
        }
    }

    pub fn is_done(&self) -> bool {
        self.end.is_some_and(|end| self.pos > end)
    }

    /// `u64::MAX` while the end is unknown.
    pub fn remaining(&self) -> u64 {
        self.end.map_or(u64::MAX, |end| (end + 1).saturating_sub(self.pos))
    }

    pub const fn state(&self) -> SegmentState {
        SegmentState {
            start: self.start,
            end: self.end,
            position: self.pos,
        }
    }

    /// Whether handing half of it to another connection saves time: each half keeps at least `min_split` bytes, and
    /// at its own measured speed it has more than [`SPLIT_SECONDS`] left, so a new request isn't spent on a tail that
    /// would be done before the new connection gets going.
    pub fn worth_splitting(&self, min_split: u64) -> bool {
        let remaining = self.remaining();
        if self.end.is_none() || remaining < 2 * min_split {
            return false;
        }
        let rate = self.rate();
        rate == 0 || remaining / rate >= SPLIT_SECONDS
    }

    /// This connection's own speed while it was measured.
    pub fn rate(&self) -> u64 {
        match (self.first_data, self.last_data) {
            (Some(first), Some(last)) if last > first => {
                let ms = u64::try_from(last.duration_since(first).as_millis())
                    .unwrap_or(u64::MAX)
                    .max(1);
                self.measured * 1000 / ms
            }
            _ => 0,
        }
    }
}

/// A busy part is split only if it would still take this many seconds at its own speed.
pub const SPLIT_SECONDS: u64 = 4;

/// The parts of a file. Pure bookkeeping: which part a connection takes, how parts split and join.
#[derive(Debug, Default)]
pub struct Plan {
    pub segs: Vec<Seg>,
}

impl Plan {
    /// Continues from saved parts when they fit the file, else starts over.
    pub fn new(
        initial: &[SegmentState],
        total: Option<u64>,
        resume: ResumeSupport,
        can_segment: bool,
        connections: u16,
        min_split: u64,
    ) -> Self {
        let usable: Vec<&SegmentState> = initial.iter().filter(|s| s.position >= s.start).collect();
        let segs = if !usable.is_empty() && can_segment {
            usable.iter().map(|s| Seg::new(s.start, s.end, s.position)).collect()
        } else if usable.len() == 1 && resume != ResumeSupport::NotSupported {
            vec![Seg::new(0, total.map(|t| t.saturating_sub(1)), usable[0].position)]
        } else {
            Self::fresh(total, can_segment, connections, min_split)
        };
        Self { segs }
    }

    fn fresh(total: Option<u64>, can_segment: bool, connections: u16, min_split: u64) -> Vec<Seg> {
        let Some(total) = total.filter(|_| can_segment) else {
            return vec![Seg::new(0, total.map(|t| t.saturating_sub(1)), 0)];
        };
        let count = u64::from(connections.max(1)).min((total / min_split.max(1)).max(1));
        let size = total / count;
        let mut start = 0;
        (0..count)
            .map(|i| {
                let end = if i == count - 1 { total - 1 } else { start + size - 1 };
                let seg = Seg::new(start, Some(end), start);
                start = end + 1;
                seg
            })
            .collect()
    }

    pub fn get(&self, start: u64) -> Option<&Seg> {
        self.segs.iter().find(|s| s.start == start)
    }

    pub fn get_mut(&mut self, start: u64) -> Option<&mut Seg> {
        self.segs.iter_mut().find(|s| s.start == start)
    }

    pub fn snapshot(&self) -> Vec<SegmentState> {
        self.segs.iter().map(Seg::state).collect()
    }

    pub fn downloaded(&self) -> u64 {
        self.segs.iter().map(|s| s.pos - s.start).sum()
    }

    pub fn all_done(&self) -> bool {
        self.segs.iter().all(Seg::is_done)
    }

    /// The idle unfinished part closest to finishing, so half-done parts don't wait long.
    pub fn claim_idle(&mut self) -> Option<u64> {
        let seg = self
            .segs
            .iter_mut()
            .filter(|s| !s.active && !s.is_done())
            .min_by_key(|s| s.remaining())?;
        seg.active = true;
        Some(seg.start)
    }

    /// Splits the busy part that will finish last and claims its tail, unless that would leave pieces smaller than
    /// `min_split`. When both speeds are known the tail is sized so the two finish together, so a fast connection
    /// takes most of a slow one's work; otherwise the part is halved. Returns the split part and the new one.
    pub fn split_slowest(&mut self, min_split: u64, thief_rate: u64) -> Option<(u64, Seg)> {
        let victim = self
            .segs
            .iter_mut()
            .filter(|s| s.active && !s.is_done() && s.worth_splitting(min_split))
            .max_by_key(|s| {
                let eta = s
                    .remaining()
                    .saturating_mul(1000)
                    .checked_div(s.rate())
                    .unwrap_or(u64::MAX);
                (eta, s.remaining())
            })?;
        let remaining = victim.remaining();
        let rate = victim.rate();
        let kept = if rate > 0 && thief_rate > 0 {
            let share = u128::from(remaining) * u128::from(rate) / (u128::from(rate) + u128::from(thief_rate));
            u64::try_from(share)
                .unwrap_or(remaining / 2)
                .clamp(min_split, remaining - min_split)
        } else {
            remaining / 2
        };
        let at = victim.pos + kept;
        let mut fresh = Seg::new(at, victim.end, at);
        fresh.active = true;
        victim.end = Some(at - 1);
        let split = victim.start;
        self.segs.push(fresh.clone());
        Some((split, fresh))
    }

    /// The speed `worker` reached on the parts it finished, 0 when unknown.
    pub fn rate_of(&self, worker: usize) -> u64 {
        self.segs
            .iter()
            .filter(|s| s.worker == Some(worker))
            .map(Seg::rate)
            .max()
            .unwrap_or(0)
    }

    pub fn has_unclaimed_work(&self, can_split: bool, min_split: u64) -> bool {
        self.segs.iter().any(|s| !s.active && !s.is_done())
            || (can_split
                && self
                    .segs
                    .iter()
                    .any(|s| s.active && !s.is_done() && s.worth_splitting(min_split)))
    }

    /// Lets the part at `start` take over the idle part right behind it. `take_done` also takes one that already has
    /// bytes, which a stream can't skip; those bytes are read again. Returns the bytes taken back from the count.
    pub fn absorb_next(&mut self, start: u64, take_done: bool) -> Option<u64> {
        let end = self.get(start)?.end?;
        let index = self
            .segs
            .iter()
            .position(|s| !s.active && s.start == end + 1 && (take_done || (!s.is_done() && s.pos == s.start)))?;
        let next = self.segs.remove(index);
        if let Some(seg) = self.get_mut(start) {
            seg.end = next.end;
        }
        Some(next.pos - next.start)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_fast_connection_takes_most_of_the_slowest_part() {
        use std::time::{Duration, Instant};
        let mut p = plan(200 * 1024 * 1024, 2);
        let now = Instant::now();
        let measure = |seg: &mut super::Seg, bytes: u64| {
            seg.first_data = Some(now);
            seg.last_data = Some(now + Duration::from_secs(1));
            seg.measured = bytes;
        };
        let (fast, slow) = (p.segs[0].start, p.segs[1].start);
        let seg = p.get_mut(fast).unwrap();
        seg.pos = seg.end.unwrap() + 1;
        seg.worker = Some(0);
        measure(seg, 9 * 1024 * 1024);
        let seg = p.get_mut(slow).unwrap();
        seg.active = true;
        seg.worker = Some(1);
        measure(seg, 1024 * 1024);
        let remaining = p.get(slow).unwrap().remaining();
        assert_eq!(p.rate_of(0), 9 * 1024 * 1024);
        let (split, fresh) = p.split_slowest(512 * 1024, p.rate_of(0)).unwrap();
        assert_eq!(split, slow);
        let kept = p.get(slow).unwrap().remaining();
        assert_eq!(kept + fresh.remaining(), remaining);
        assert_eq!(kept, remaining / 10, "the slow part keeps a tenth, as fast as it goes");
    }

    #[test]
    fn leaves_parts_that_finish_soon() {
        use std::time::{Duration, Instant};
        let mut p = plan(100 * 1024 * 1024, 2);
        let now = Instant::now();
        for seg in &mut p.segs {
            seg.active = true;
        }
        let (fast, slow) = (p.segs[0].start, p.segs[1].start);
        let seg = p.get_mut(fast).unwrap();
        seg.pos = seg.end.unwrap() - 2 * 1024 * 1024;
        seg.first_data = Some(now);
        seg.last_data = Some(now + Duration::from_secs(1));
        seg.measured = 10 * 1024 * 1024;
        let seg = p.get_mut(slow).unwrap();
        seg.pos = seg.end.unwrap() - 2 * 1024 * 1024;
        seg.first_data = Some(now);
        seg.last_data = Some(now + Duration::from_secs(1));
        seg.measured = 100 * 1024;
        let (split, _) = p.split_slowest(512 * 1024, 0).unwrap();
        assert_eq!(split, slow, "only the slow part has seconds left");
        for seg in p.segs.iter_mut().filter(|s| s.start != fast) {
            seg.pos = seg.end.unwrap() + 1;
        }
        assert!(
            p.split_slowest(512 * 1024, 0).is_none(),
            "a 2 MB tail at 10 MB/s is not split"
        );
    }

    use super::*;

    const KB: u64 = 1024;

    fn plan(total: u64, connections: u16) -> Plan {
        Plan::new(&[], Some(total), ResumeSupport::Supported, true, connections, 64 * KB)
    }

    fn covers_exactly(plan: &Plan, total: u64) -> bool {
        let mut segs: Vec<&Seg> = plan.segs.iter().collect();
        segs.sort_by_key(|s| s.start);
        let mut next = 0;
        for s in segs {
            if s.start != next {
                return false;
            }
            next = s.end.unwrap() + 1;
        }
        next == total
    }

    #[test]
    fn fresh_plans_split_evenly_but_not_below_the_minimum() {
        let p = plan(1000 * KB, 8);
        assert_eq!(p.segs.len(), 8);
        assert!(covers_exactly(&p, 1000 * KB));
        assert_eq!(plan(100 * KB, 8).segs.len(), 1);
        let single = Plan::new(&[], None, ResumeSupport::NotSupported, false, 8, 64 * KB);
        assert_eq!(single.segs.len(), 1);
        assert_eq!(single.segs[0].end, None);
    }

    #[test]
    fn resumes_saved_parts_or_starts_over() {
        let saved = [
            SegmentState {
                start: 0,
                end: Some(99),
                position: 50,
            },
            SegmentState {
                start: 100,
                end: Some(199),
                position: 100,
            },
        ];
        let p = Plan::new(&saved, Some(200), ResumeSupport::Supported, true, 8, 1);
        assert_eq!(p.downloaded(), 50);
        let one = [SegmentState {
            start: 0,
            end: None,
            position: 70,
        }];
        let single = Plan::new(&one, Some(200), ResumeSupport::Unknown, false, 8, 1);
        assert_eq!((single.segs[0].pos, single.segs[0].end), (70, Some(199)));
        let restart = Plan::new(&one, Some(200), ResumeSupport::NotSupported, false, 8, 1);
        assert_eq!(restart.segs[0].pos, 0);
    }

    #[test]
    fn idle_parts_closest_to_finishing_go_first_then_busy_ones_split() {
        let mut p = plan(1000 * KB, 4);
        p.segs[1].pos = p.segs[1].end.unwrap() - 10;
        assert_eq!(p.claim_idle(), Some(250 * KB));
        while p.claim_idle().is_some() {}
        let (split, fresh) = p.split_slowest(64 * KB, 0).unwrap();
        assert_eq!(fresh.start, split + 125 * KB);
        while p.split_slowest(64 * KB, 0).is_some() {}
        assert!(covers_exactly(&p, 1000 * KB));
        assert!(
            p.segs.iter().all(|s| s.remaining() < 128 * KB),
            "halves under 64 KB aren't split"
        );
    }

    #[test]
    fn a_part_takes_over_the_untouched_one_behind_it() {
        let mut p = plan(300 * KB, 3);
        p.segs[0].active = true;
        assert_eq!(p.absorb_next(0, false), Some(0));
        assert_eq!(p.segs.len(), 2);
        assert_eq!(p.get(0).unwrap().end, Some(200 * KB - 1));
        p.segs[1].pos += 5;
        assert_eq!(
            p.absorb_next(0, false),
            None,
            "a started part isn't taken without take_done"
        );
        assert_eq!(p.absorb_next(0, true), Some(5));
        assert!(covers_exactly(&p, 300 * KB));
    }

    #[test]
    fn random_splitting_keeps_the_file_covered() {
        let total = 10_000 * KB;
        let mut p = plan(total, 8);
        let mut state: u64 = 7;
        for _ in 0..2_000 {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            match state >> 62 {
                0 => {
                    p.claim_idle();
                }
                1 => {
                    p.split_slowest(16 * KB, 0);
                }
                2 => {
                    let i = usize::try_from(state % p.segs.len() as u64).unwrap();
                    let s = &mut p.segs[i];
                    s.pos = (s.pos + (state >> 40) % (200 * KB)).min(s.end.unwrap() + 1);
                }
                _ => {
                    let i = usize::try_from(state % p.segs.len() as u64).unwrap();
                    p.segs[i].active = false;
                }
            }
            assert!(covers_exactly(&p, total));
            assert!(p.segs.iter().all(|s| s.pos >= s.start && s.pos <= s.end.unwrap() + 1));
        }
    }
}
