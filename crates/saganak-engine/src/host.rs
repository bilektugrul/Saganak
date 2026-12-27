use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const HOUR_MS: i64 = 3_600_000;
/// An unknown server starts with this many connections and earns more as requests succeed: a sudden burst of
/// requests brings bans.
pub const SLOW_START: u16 = 2;
pub const SLOW_START_STEP: u32 = 4;
pub const RECOVER_EVERY: u32 = 50;
pub const LONG_BAN_RECOVER_EVERY: u32 = 20;
/// On servers with long bans, at most one request per second until an hour has passed without one.
pub const LONG_BAN_INTERVAL_MS: u64 = 1_000;
const MAX_INTERVAL_MS: u64 = 60_000;
const MAX_BACKOFF_MS: u64 = 3_600_000;

/// What was learned about a server's request limit; kept between runs. `banned_until` and `at` are epoch
/// milliseconds: when the ban ends, and when this was learned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HostLimits {
    pub concurrent: u16,
    pub interval_ms: u64,
    pub long_ban: bool,
    pub banned_until: i64,
    pub at: i64,
}

impl HostLimits {
    pub const fn new(concurrent: u16, interval_ms: u64) -> Self {
        Self {
            concurrent,
            interval_ms,
            long_ban: false,
            banned_until: 0,
            at: 0,
        }
    }

    /// `concurrent:interval:long_ban:banned_until:at`.
    pub fn encode(&self) -> String {
        format!(
            "{}:{}:{}:{}:{}",
            self.concurrent,
            self.interval_ms,
            u8::from(self.long_ban),
            self.banned_until,
            self.at
        )
    }

    /// Also reads the shorter forms older versions wrote.
    pub fn decode(text: &str) -> Option<Self> {
        let parts: Vec<&str> = text.split(':').collect();
        if !(2..=5).contains(&parts.len()) {
            return None;
        }
        let field = |i: usize| parts.get(i).and_then(|p| p.parse::<i64>().ok()).unwrap_or(0);
        Some(Self {
            concurrent: parts[0].parse().ok()?,
            interval_ms: parts[1].parse().ok()?,
            long_ban: parts.get(2) == Some(&"1"),
            banned_until: field(3),
            at: field(4),
        })
    }

    /// Servers lift limits over time: the learned gap halves for every hour since, and goes once it's tiny. The
    /// connection limit stays.
    #[must_use]
    pub fn aged(self, now_ms: i64) -> Self {
        let hours = (now_ms - self.at.max(self.banned_until)) / HOUR_MS;
        if hours <= 0 {
            return self;
        }
        let interval = self.interval_ms >> hours.min(62);
        Self {
            interval_ms: if interval < 20 { 0 } else { interval },
            ..self
        }
    }
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

type LearnedHook = Box<dyn Fn(&HostLimits) + Send + Sync>;

/// A gate shared by everything downloading from one server, for its request limit (HTTP 429 or 503). On a limit the
/// gap between requests grows to twice the pace at that moment (eight times on servers with long bans), connections
/// halve, and nothing is sent until the ban ends. Every so many successes a connection comes back, and on servers with
/// short bans the gap shrinks by a tenth. What it learns goes to `on_learned` and seeds later downloads.
pub struct RateGate {
    base_backoff_ms: u64,
    min_interval_ms: u64,
    on_learned: LearnedHook,
    state: Mutex<GateState>,
}

struct GateState {
    max: u16,
    allowed: u16,
    ever_limited: bool,
    interval_ms: u64,
    long_ban: bool,
    next_start: i64,
    running: u16,
    pause_until: i64,
    ban_announced: bool,
    strikes: u32,
    successes: u32,
    /// Requests sent since the last ban.
    since_ban: u32,
    starts: Vec<i64>,
    /// Waiting priorities and how many wait at each; the smallest goes first.
    waiting: BTreeMap<u64, usize>,
}

/// A connection slot; given back when dropped.
pub struct GatePermit<'a> {
    gate: &'a RateGate,
}

impl Drop for GatePermit<'_> {
    fn drop(&mut self) {
        self.gate.lock().running -= 1;
    }
}

/// Takes a waiter off the list however the wait ends.
struct Waiting<'a> {
    gate: &'a RateGate,
    priority: u64,
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        let mut st = self.gate.lock();
        if let Some(n) = st.waiting.get_mut(&self.priority) {
            *n -= 1;
            if *n == 0 {
                st.waiting.remove(&self.priority);
            }
        }
    }
}

impl RateGate {
    pub fn new(max: u16, initial: Option<HostLimits>) -> Self {
        Self::with(max, initial, 10_000, 20, Box::new(|_| {}))
    }

    pub fn with(
        max: u16,
        initial: Option<HostLimits>,
        base_backoff_ms: u64,
        min_interval_ms: u64,
        on_learned: LearnedHook,
    ) -> Self {
        let max = max.max(1);
        let state = GateState {
            max,
            allowed: initial.map_or(SLOW_START, |l| l.concurrent).clamp(1, max),
            ever_limited: initial.is_some(),
            interval_ms: initial.map_or(0, |l| l.interval_ms),
            long_ban: initial.is_some_and(|l| l.long_ban),
            next_start: 0,
            running: 0,
            pause_until: initial.map_or(0, |l| l.banned_until),
            ban_announced: false,
            strikes: 0,
            successes: 0,
            since_ban: 0,
            starts: Vec::new(),
            waiting: BTreeMap::new(),
        };
        Self {
            base_backoff_ms,
            min_interval_ms,
            on_learned,
            state: Mutex::new(state),
        }
    }

    fn lock(&self) -> MutexGuard<'_, GateState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Lets up to `max` connections through when a download asks for more than those before it.
    pub fn raise_max(&self, max: u16) {
        let mut st = self.lock();
        st.max = st.max.max(max);
    }

    pub fn limit(&self) -> u16 {
        self.lock().allowed
    }

    pub fn is_limited(&self) -> bool {
        let st = self.lock();
        st.interval_ms > 0 || st.allowed < st.max
    }

    pub fn interval_ms(&self) -> u64 {
        self.lock().interval_ms
    }

    pub fn waiting_until(&self) -> i64 {
        self.lock().pause_until
    }

    pub fn waiting_ms(&self) -> u64 {
        u64::try_from(self.lock().pause_until - now_ms()).unwrap_or(0)
    }

    /// Takes a slot. Slots go to the smallest `priority` first: segments are written in order, so one falling behind
    /// holds the whole download up.
    pub async fn acquire(&self, priority: u64) -> GatePermit<'_> {
        *self.lock().waiting.entry(priority).or_default() += 1;
        let _waiting = Waiting { gate: self, priority };
        loop {
            let wait = {
                let mut st = self.lock();
                let now = now_ms();
                if now < st.pause_until {
                    st.pause_until - now
                } else if st.waiting.keys().next().is_some_and(|first| priority > *first) {
                    20
                } else if now < st.next_start {
                    st.next_start - now
                } else if st.running < st.allowed {
                    st.running += 1;
                    st.since_ban += 1;
                    st.next_start = now + i64::try_from(st.interval_ms).unwrap_or(i64::MAX);
                    st.starts.push(now);
                    if st.starts.len() > 20 {
                        st.starts.remove(0);
                    }
                    0
                } else {
                    20
                }
            };
            if wait <= 0 {
                return GatePermit { gate: self };
            }
            let wait = u64::try_from(wait).unwrap_or(0).min(1_000);
            tokio::time::sleep(Duration::from_millis(wait)).await;
        }
    }

    /// `true` once after an announced ban has ended.
    pub fn take_recovered(&self) -> bool {
        let mut st = self.lock();
        if !st.ban_announced || now_ms() < st.pause_until {
            return false;
        }
        st.ban_announced = false;
        true
    }

    pub fn succeeded(&self) {
        let learned = {
            let mut st = self.lock();
            st.successes += 1;
            if !st.ever_limited {
                if st.successes.is_multiple_of(SLOW_START_STEP) && st.allowed < st.max {
                    st.allowed += 1;
                }
                return;
            }
            let floor = if st.long_ban && now_ms() - st.pause_until < HOUR_MS {
                self.min_interval_ms.max(LONG_BAN_INTERVAL_MS)
            } else {
                0
            };
            let at_best = st.allowed >= st.max && st.interval_ms <= floor;
            let every = if st.long_ban {
                LONG_BAN_RECOVER_EVERY
            } else {
                RECOVER_EVERY
            };
            if st.successes < every || at_best {
                return;
            }
            st.successes = 0;
            if st.allowed < st.max {
                st.allowed += 1;
            }
            st.interval_ms = if st.interval_ms <= floor {
                st.interval_ms
            } else if st.long_ban {
                let next = floor.max(st.interval_ms * 8 / 10);
                if next < self.min_interval_ms { 0 } else { next }
            } else {
                let next = st.interval_ms * 9 / 10;
                if next < self.min_interval_ms { 0 } else { next }
            };
            HostLimits {
                concurrent: st.allowed,
                interval_ms: st.interval_ms,
                long_ban: st.long_ban,
                banned_until: st.pause_until,
                at: now_ms(),
            }
        };
        (self.on_learned)(&learned);
    }

    /// The server limited requests. Returns the wait when this is a new limit, `None` during a wait already running.
    pub fn limited(&self, retry_after_ms: u64) -> Option<u64> {
        let (backoff, learned) = {
            let mut st = self.lock();
            let now = now_ms();
            if now < st.pause_until {
                return None;
            }
            st.successes = 0;
            let backoff = if retry_after_ms > 0 {
                retry_after_ms.min(MAX_BACKOFF_MS)
            } else {
                (self.base_backoff_ms * 12).min(self.base_backoff_ms << st.strikes.min(4))
            };
            st.long_ban |= backoff >= 60_000;
            st.pause_until = now + i64::try_from(backoff).unwrap_or(i64::MAX);
            st.ban_announced = true;
            // When the first wave was refused, the ban was already running (while the app was closed, or from the
            // browser); our pace isn't to blame, so nothing changes.
            let leftover = st.since_ban <= u32::from(st.allowed);
            st.since_ban = 0;
            if !leftover {
                st.ever_limited = true;
                st.strikes += 1;
                let observed = match (st.starts.first(), st.starts.last()) {
                    (Some(first), Some(last)) if st.starts.len() >= 2 => {
                        u64::try_from(last - first).unwrap_or(0) / (st.starts.len() as u64 - 1)
                    }
                    _ => 0,
                };
                let floor = if st.long_ban {
                    self.min_interval_ms.max(LONG_BAN_INTERVAL_MS)
                } else {
                    self.min_interval_ms
                };
                let factor = if st.long_ban { 8 } else { 2 };
                st.interval_ms = (st.interval_ms * 2)
                    .max(observed * factor)
                    .max(floor)
                    .min(MAX_INTERVAL_MS);
                st.allowed = (st.allowed / 2).max(1);
            }
            st.starts.clear();
            let learned = HostLimits {
                concurrent: st.allowed,
                interval_ms: st.interval_ms,
                long_ban: st.long_ban,
                banned_until: st.pause_until,
                at: now,
            };
            (backoff, learned)
        };
        (self.on_learned)(&learned);
        Some(backoff)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;

    async fn pace(gate: &RateGate, times: usize) {
        for _ in 0..times {
            drop(gate.acquire(u64::MAX).await);
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    #[tokio::test]
    async fn slows_on_a_limit_and_recovers() {
        let fresh = RateGate::new(8, None);
        assert_eq!(
            fresh.limit(),
            SLOW_START,
            "an unknown server starts with two connections"
        );
        (0..SLOW_START_STEP).for_each(|_| fresh.succeeded());
        assert_eq!(fresh.limit(), SLOW_START + 1);

        let learned: Arc<Mutex<Vec<HostLimits>>> = Arc::default();
        let sink = Arc::clone(&learned);
        let gate = RateGate::with(
            8,
            Some(HostLimits::new(8, 0)),
            1,
            1,
            Box::new(move |l| sink.lock().unwrap().push(*l)),
        );
        pace(&gate, 20).await;
        gate.limited(0);
        assert_eq!(gate.limit(), 4);
        assert!(
            (18..=60).contains(&gate.interval_ms()),
            "half the pace: {}",
            gate.interval_ms()
        );
        let slowed = gate.interval_ms();
        tokio::time::sleep(Duration::from_millis(5)).await;
        (0..RECOVER_EVERY).for_each(|_| gate.succeeded());
        assert_eq!(gate.limit(), 5);
        assert!(gate.interval_ms() < slowed);
        assert!(!learned.lock().unwrap().is_empty());

        let banned = RateGate::with(8, None, 10_000, 1, Box::new(|_| {}));
        pace(&banned, 20).await;
        assert_eq!(banned.limited(5 * 60_000), Some(5 * 60_000));
        assert!(
            banned.interval_ms() >= LONG_BAN_INTERVAL_MS,
            "long bans allow one request a second"
        );
        assert_eq!(
            RateGate::with(8, None, 10_000, 1, Box::new(|_| {})).limited(30 * 60_000),
            Some(30 * 60_000)
        );
        let before = banned.interval_ms();
        (0..RECOVER_EVERY).for_each(|_| banned.succeeded());
        assert_eq!(
            banned.interval_ms(),
            before,
            "the gap doesn't shrink on a server with long bans"
        );
        assert!(banned.waiting_ms() > 4 * 60_000);
    }

    #[test]
    fn a_later_download_can_raise_the_most() {
        let gate = RateGate::new(2, None);
        (0..SLOW_START_STEP * 8).for_each(|_| gate.succeeded());
        assert_eq!(gate.limit(), 2);
        gate.raise_max(8);
        assert_eq!(gate.limit(), 2, "it still has to be earned");
        (0..SLOW_START_STEP * 8).for_each(|_| gate.succeeded());
        assert_eq!(gate.limit(), 8);
        gate.raise_max(4);
        assert_eq!(gate.limit(), 8);
    }

    #[test]
    fn the_long_ban_pace_lifts_an_hour_after_the_ban() {
        let old = HostLimits {
            long_ban: true,
            banned_until: now_ms() - 2 * HOUR_MS,
            at: now_ms(),
            ..HostLimits::new(8, 1_000)
        };
        let gate = RateGate::with(8, Some(old), 10_000, 20, Box::new(|_| {}));
        (0..LONG_BAN_RECOVER_EVERY).for_each(|_| gate.succeeded());
        assert_eq!(gate.interval_ms(), 800);
        for _ in 0..40 {
            (0..LONG_BAN_RECOVER_EVERY).for_each(|_| gate.succeeded());
        }
        assert_eq!(gate.interval_ms(), 0, "the gap goes away");
    }

    #[tokio::test]
    async fn a_leftover_ban_doesnt_slow_down_and_long_ban_gaps_recover() {
        let long = HostLimits {
            long_ban: true,
            ..HostLimits::new(3, 1_000)
        };
        let gate = RateGate::with(8, Some(long), 10_000, 1, Box::new(|_| {}));
        drop(gate.acquire(0).await);
        gate.limited(5 * 60_000);
        assert_eq!(
            gate.interval_ms(),
            1_000,
            "a ban already running doesn't change the pace"
        );
        assert_eq!(gate.limit(), 3);

        let slow = RateGate::with(
            8,
            Some(HostLimits {
                interval_ms: 8_000,
                banned_until: now_ms(),
                ..long
            }),
            10_000,
            1,
            Box::new(|_| {}),
        );
        (0..LONG_BAN_RECOVER_EVERY).for_each(|_| slow.succeeded());
        assert_eq!(slow.interval_ms(), 6_400);
        (0..LONG_BAN_RECOVER_EVERY * 20).for_each(|_| slow.succeeded());
        assert_eq!(
            slow.interval_ms(),
            LONG_BAN_INTERVAL_MS,
            "never below one a second within an hour of the ban"
        );
    }

    #[test]
    fn a_ban_outlives_a_restart() {
        let saved: Arc<Mutex<Vec<HostLimits>>> = Arc::default();
        let sink = Arc::clone(&saved);
        let before = RateGate::with(8, None, 10_000, 20, Box::new(move |l| sink.lock().unwrap().push(*l)));
        before.limited(10 * 60_000);
        let stored = HostLimits::decode(&saved.lock().unwrap().last().unwrap().encode()).unwrap();
        assert!(stored.long_ban && stored.at > 0);
        let after = RateGate::new(8, Some(stored));
        assert!(after.waiting_ms() > 9 * 60_000);
        assert_eq!(
            HostLimits::decode("6:1000:1"),
            Some(HostLimits {
                long_ban: true,
                ..HostLimits::new(6, 1000)
            })
        );
    }

    #[test]
    fn the_learned_gap_fades_with_time() {
        let hour = HOUR_MS;
        let learned = HostLimits {
            long_ban: true,
            banned_until: 10 * hour,
            at: 9 * hour,
            ..HostLimits::new(3, 8_000)
        };
        assert_eq!(learned.aged(10 * hour + 30 * 60_000), learned);
        assert_eq!(learned.aged(11 * hour).interval_ms, 4_000);
        assert_eq!(learned.aged(13 * hour).interval_ms, 1_000);
        let old = learned.aged(20 * hour);
        assert_eq!((old.interval_ms, old.concurrent), (0, 3), "the connection limit stays");
        assert_eq!(
            HostLimits::decode("3:8008:1").unwrap().aged(now_ms()).interval_ms,
            0,
            "undated records lose their gap"
        );
    }

    #[tokio::test]
    async fn slots_go_to_the_smallest_priority_first() {
        let gate = Arc::new(RateGate::new(1, Some(HostLimits::new(1, 0))));
        let held = gate.acquire(0).await;
        let order: Arc<Mutex<Vec<u64>>> = Arc::default();
        let mut tasks = Vec::new();
        for priority in [30, 10, 20] {
            let (gate, order) = (Arc::clone(&gate), Arc::clone(&order));
            tasks.push(tokio::spawn(async move {
                let _permit = gate.acquire(priority).await;
                order.lock().unwrap().push(priority);
                tokio::time::sleep(Duration::from_millis(30)).await;
            }));
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        drop(held);
        for task in tasks {
            task.await.unwrap();
        }
        assert_eq!(*order.lock().unwrap(), [10, 20, 30]);
    }
}
