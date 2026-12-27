use std::time::{Duration, Instant};

use saganak_domain::download::ResumeSupport;
use saganak_domain::segments::{self, SegmentState};

use crate::downloader::FAIR_MEASURE;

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
    /// The address it was last asked from.
    pub source: Option<usize>,
    /// Its connection should stop here and go on from another address.
    pub moving: bool,
    /// The last byte its current ranged reply holds.
    pub reply_last: Option<u64>,
    /// Failed tries in a row.
    pub attempts: u32,
    pub asked_at: Option<Instant>,
    /// Its request went out after ranges turned out to be slow, so it isn't let go for that.
    pub asked_slowed: bool,
    /// Requests let go lately because they went quiet.
    pub quiets: u32,
    /// Times it was asked for again because it crawled.
    pub crawls: u32,
    /// Downloaded with a plain request from the start of the file, without a range.
    pub plain: bool,
    pub first_data: Option<Instant>,
    pub last_data: Option<Instant>,
    pub measured: u64,
    recent: Recent,
}

/// How long one mark of [`Recent`] counts before the next begins.
const MARK: Duration = Duration::from_millis(1500);

/// The speed of the last few seconds, counted in two marks.
#[derive(Clone, Copy, Debug, Default)]
struct Recent {
    since: Option<Instant>,
    bytes: u64,
    /// The mark before: how long it was and what came in it.
    before: (Duration, u64),
}

impl Recent {
    const NONE: Self = Self {
        since: None,
        bytes: 0,
        before: (Duration::ZERO, 0),
    };

    fn add(&mut self, now: Instant, len: u64) {
        let age = now.saturating_duration_since(*self.since.get_or_insert(now));
        if age >= MARK {
            self.before = (age, self.bytes);
            self.since = Some(now);
            self.bytes = 0;
        }
        self.bytes += len;
    }

    fn window(&self, now: Instant) -> Duration {
        self.since.map_or(Duration::ZERO, |since| {
            self.before.0 + now.saturating_duration_since(since)
        })
    }

    /// Bytes per second; 0 until there's enough to tell. Falls while nothing arrives.
    fn rate(&self, now: Instant) -> u64 {
        let window = self.window(now);
        if window < MIN_RATE_WINDOW {
            return 0;
        }
        (self.before.1 + self.bytes) * 1000 / u64::try_from(window.as_millis()).unwrap_or(u64::MAX)
    }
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
            source: None,
            moving: false,
            reply_last: None,
            attempts: 0,
            asked_at: None,
            asked_slowed: false,
            quiets: 0,
            crawls: 0,
            plain: false,
            first_data: None,
            last_data: None,
            measured: 0,
            recent: Recent::NONE,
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

    /// Whether handing half of it to another connection saves time: each half keeps at least `smallest` bytes, and
    /// at its own measured speed it has at least `after` left, so a new request isn't spent on a tail that
    /// would be done before the new connection gets going.
    fn worth_splitting(&self, smallest: u64, after: Duration) -> bool {
        self.end.is_some() && self.remaining() >= 2 * smallest && self.takes_long(after)
    }

    fn can_give(&self, rule: SplitRule, thief_rate: u64) -> bool {
        let smallest = self.smallest_split(rule.smallest, thief_rate);
        self.active && !self.is_done() && self.worth_splitting(smallest, rule.after)
    }

    /// The smallest piece worth cutting off for a connection as fast as `thief_rate`.
    fn smallest_split(&self, min_split: u64, thief_rate: u64) -> u64 {
        let rate = self.live_rate();
        if rate > 0 && thief_rate / rate >= MUCH_FASTER {
            min_split.min(SMALL_SPLIT)
        } else {
            min_split
        }
    }

    fn takes_long(&self, after: Duration) -> bool {
        self.remaining()
            .saturating_mul(1000)
            .checked_div(self.live_rate())
            .is_none_or(|millis| Duration::from_millis(millis) >= after)
    }

    /// Notes which address is asked now with a new request; the speed measured at another one no longer counts.
    pub const fn read_from(&mut self, source: usize) {
        if !matches!(self.source, Some(s) if s == source) {
            self.source = Some(source);
            self.first_data = None;
            self.last_data = None;
            self.measured = 0;
        }
        self.recent = Recent::NONE;
    }

    /// Counts data that arrived.
    pub fn got(&mut self, now: Instant, len: u64) {
        self.first_data.get_or_insert(now);
        self.last_data = Some(now);
        self.measured += len;
        self.recent.add(now, len);
    }

    /// This address's speed over the whole part; 0 until there's enough to tell.
    pub fn rate(&self) -> u64 {
        let (Some(first), Some(last)) = (self.first_data, self.last_data) else {
            return 0;
        };
        let window = last.duration_since(first);
        if window < MIN_RATE_WINDOW {
            return 0;
        }
        self.measured * 1000 / u64::try_from(window.as_millis()).unwrap_or(u64::MAX)
    }

    /// This connection's speed over the last seconds; falls while no data arrives.
    pub fn live_rate(&self) -> u64 {
        self.last_data
            .map_or(0, |last| self.recent.rate(last.max(Instant::now())))
    }

    /// How long this connection's speed has been measured.
    pub fn measured_for(&self) -> Duration {
        self.recent.window(Instant::now())
    }

    /// Whether it's too small to split but goes on far slower than `fastest` could, so a new request pays off.
    pub fn crawls_beside(&self, fastest: u64) -> bool {
        let rate = self.live_rate();
        rate > 0
            && self.connected
            && !self.plain
            && self.crawls < MOST_CRAWLS
            && self.asked_at.is_some_and(|t| t.elapsed() >= CRAWL_MEASURE)
            && self.remaining() < 2 * SMALL_SPLIT
            && self.remaining() / rate >= CRAWL_SECONDS
            && fastest / rate >= CRAWL_FACTOR
    }

    /// The seconds it still needs, when its connection may be moved to another address and that's worth a new request.
    pub fn movable(&self) -> Option<u64> {
        let left = self.remaining().checked_div(self.live_rate()).unwrap_or(u64::MAX);
        (self.connected && !self.plain && self.measured_for() >= FAIR_MEASURE && left >= 2).then_some(left)
    }
}

/// A speed measured over less time says little.
const MIN_RATE_WINDOW: Duration = Duration::from_millis(100);
/// A part this much slower than the connection taking work from it may be cut into smaller pieces.
const MUCH_FASTER: u64 = 3;
const SMALL_SPLIT: u64 = 64 * 1024;
/// A small tail is asked for again when it would still take this many seconds and another connection was this many
/// times faster; only after its request had this long to get going, and not over and over.
const CRAWL_SECONDS: u64 = 5;
const CRAWL_FACTOR: u64 = 8;
const CRAWL_MEASURE: Duration = Duration::from_secs(5);
const MOST_CRAWLS: u32 = 2;

/// When a busy part is split.
#[derive(Clone, Copy, Debug)]
pub struct SplitRule {
    /// Pieces aren't smaller than this.
    pub smallest: u64,
    /// At its own speed the part would still take this long.
    pub after: Duration,
}

impl SplitRule {
    /// For servers that limit connections, or when nothing is known about them yet.
    pub const fn careful(smallest: u64) -> Self {
        Self {
            smallest,
            after: MOST_SPLIT_AFTER,
        }
    }

    /// Splits closer to the end the sooner new connections get going; `opening` is how long one takes.
    pub fn quick(smallest: u64, opening: Duration) -> Self {
        Self {
            smallest: smallest / 2,
            after: (opening * OPENINGS).clamp(LEAST_SPLIT_AFTER, MOST_SPLIT_AFTER),
        }
    }
}

const LEAST_SPLIT_AFTER: Duration = Duration::from_secs(1);
const MOST_SPLIT_AFTER: Duration = Duration::from_secs(4);
const OPENINGS: u32 = 6;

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
        let single = |s: &SegmentState| {
            (!can_segment || s.end.is_none())
                && resume != ResumeSupport::NotSupported
                && total.is_none_or(|total| s.position <= total)
        };
        let segs = if can_segment && total.is_some_and(|total| segments::cover(initial, total)) {
            initial.iter().map(|s| Seg::new(s.start, s.end, s.position)).collect()
        } else if usable.len() == 1 && single(usable[0]) {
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
    /// the `rule` allows. When both speeds are known the tail is sized so the two finish together, so a fast connection
    /// takes most of a slow one's work; otherwise the part is halved. A much faster connection also takes from a small
    /// slow part. With `choosy`, one too slow to help takes nothing. Returns the split part and the new one.
    pub fn split_slowest(&mut self, rule: SplitRule, thief_rate: u64, choosy: bool) -> Option<(u64, Seg)> {
        let victim = self
            .segs
            .iter_mut()
            .filter(|s| s.can_give(rule, thief_rate))
            .max_by_key(|s| {
                let eta = s
                    .remaining()
                    .saturating_mul(1000)
                    .checked_div(s.live_rate())
                    .unwrap_or(u64::MAX);
                (eta, s.remaining())
            })?;
        let least = victim.smallest_split(rule.smallest, thief_rate);
        let remaining = victim.remaining();
        let rate = victim.live_rate();
        let kept = if rate > 0 && thief_rate > 0 {
            let share = u128::from(remaining) * u128::from(rate) / (u128::from(rate) + u128::from(thief_rate));
            let share = u64::try_from(share).unwrap_or(remaining / 2);
            if choosy && remaining - share < least {
                return None;
            }
            share.clamp(least, remaining - least)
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

    /// Whether a part waits, or a busy one is worth splitting for a connection as fast as `thief_rate`.
    pub fn has_unclaimed_work(&self, can_split: bool, rule: SplitRule, thief_rate: u64) -> bool {
        self.segs.iter().any(|s| !s.active && !s.is_done())
            || (can_split && self.segs.iter().any(|s| s.can_give(rule, thief_rate)))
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
            seg.got(now, 0);
            seg.got(now + Duration::from_secs(1), bytes);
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
        let rate = p.get(fast).unwrap().rate();
        assert_eq!(rate, 9 * 1024 * 1024);
        let (split, fresh) = p.split_slowest(careful(512), rate, false).unwrap();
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
        seg.got(now, 0);
        seg.got(now + Duration::from_secs(1), 10 * 1024 * 1024);
        let seg = p.get_mut(slow).unwrap();
        seg.pos = seg.end.unwrap() - 2 * 1024 * 1024;
        seg.got(now, 0);
        seg.got(now + Duration::from_secs(1), 100 * 1024);
        let (split, _) = p.split_slowest(careful(512), 0, false).unwrap();
        assert_eq!(split, slow, "only the slow part has seconds left");
        for seg in p.segs.iter_mut().filter(|s| s.start != fast) {
            seg.pos = seg.end.unwrap() + 1;
        }
        assert!(
            p.split_slowest(careful(512), 0, false).is_none(),
            "a 2 MB tail at 10 MB/s is not split"
        );
        p.get_mut(fast).unwrap().pos -= 13 * 1024 * 1024;
        assert!(p.split_slowest(careful(512), 0, false).is_none(), "1.5 s are left");
        let far = SplitRule::quick(512 * KB, Duration::from_millis(600));
        assert!(
            p.split_slowest(far, 0, false).is_none(),
            "a new connection takes too long"
        );
        let near = SplitRule::quick(512 * KB, Duration::from_millis(10));
        assert!(p.split_slowest(near, 0, false).is_some());
    }

    #[test]
    fn only_small_tails_far_slower_than_the_rest_crawl() {
        let now = Instant::now();
        let tail = |left: u64, bytes: u64| {
            let mut seg = Seg::new(0, Some(left - 1), 0);
            seg.connected = true;
            seg.asked_at = now.checked_sub(CRAWL_MEASURE);
            seg.got(now, 0);
            seg.got(now + Duration::from_secs(1), bytes);
            seg
        };
        let crawling = tail(100 * KB, 5 * KB);
        assert!(crawling.crawls_beside(40 * KB));
        assert!(!crawling.crawls_beside(30 * KB), "nothing is much faster");
        assert!(!tail(200 * KB, 5 * KB).crawls_beside(400 * KB), "it can be split");
        assert!(!tail(20 * KB, 5 * KB).crawls_beside(400 * KB), "it ends soon");
        let mut young = tail(100 * KB, 5 * KB);
        young.asked_at = Some(now);
        assert!(!young.crawls_beside(400 * KB));
        let mut again = tail(100 * KB, 5 * KB);
        again.crawls = MOST_CRAWLS;
        assert!(!again.crawls_beside(400 * KB));
    }

    #[test]
    fn the_recent_speed_follows_a_slowdown_and_silence() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut recent = Recent::default();
        recent.add(at(0), 1000);
        assert_eq!(recent.rate(at(50)), 0, "too short to tell");
        for i in 1..1000 {
            recent.add(at(i * 100), 1024 * KB);
        }
        let fast = recent.rate(at(99_900));
        assert!(fast > 9 * 1024 * KB, "{fast}");
        assert!(recent.rate(at(110_000)) < fast * 3 / 10, "silence shows");
        for i in 0..40 {
            recent.add(at(100_000 + i * 100), 5 * KB);
        }
        let slow = recent.rate(at(104_000));
        assert!(slow < 200 * KB, "{slow}");
    }

    use super::*;

    const KB: u64 = 1024;

    fn careful(kb: u64) -> SplitRule {
        SplitRule::careful(kb * KB)
    }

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
        let gap = Plan::new(&saved[1..], Some(200), ResumeSupport::Supported, true, 4, 1);
        assert_eq!((gap.segs.len(), gap.downloaded()), (4, 0));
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
        let (split, fresh) = p.split_slowest(careful(64), 0, false).unwrap();
        assert_eq!(fresh.start, split + 125 * KB);
        while p.split_slowest(careful(64), 0, false).is_some() {}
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
                    p.split_slowest(careful(16), 0, false);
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
