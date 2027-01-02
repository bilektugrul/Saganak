//! Which of a torrent's trackers are asked, when, and what they are told. Knows neither the clock nor the network.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use super::{Event, Heard};
use crate::scrape::ScrapeRow;

const MINUTE: Duration = Duration::from_secs(60);
const DAY: Duration = Duration::from_hours(24);
/// When a tracker doesn't say how long to wait.
const USUAL_INTERVAL: Duration = Duration::from_mins(30);
/// How soon a tracker that failed may be asked again by hand.
const AFTER_FAILURE: Duration = Duration::from_secs(15);
const PEERS_WANTED: i32 = 200;
/// Told while only the description is wanted, as nobody knows yet how much there is.
const UNKNOWN_LEFT: u64 = 16_384;

/// What a torrent is doing now, as its trackers are told it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Facts {
    pub running: bool,
    pub uploaded: u64,
    pub downloaded: u64,
    /// Of the whole torrent, not of the chosen files.
    pub left: u64,
    /// The chosen files are here and others aren't (BEP 21).
    pub partial: bool,
}

impl Facts {
    /// Of a magnet whose description is looked for.
    pub const fn lookup() -> Self {
        Self {
            running: true,
            uploaded: 0,
            downloaded: 0,
            left: UNKNOWN_LEFT,
            partial: false,
        }
    }
}

/// One tracker to ask.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ask {
    pub url: String,
    pub event: Event,
    /// Counted since `Started`.
    pub facts: Facts,
    pub tracker_id: Option<String>,
    pub want: i32,
    pub(super) round: u32,
}

/// What an answer said besides its peers.
#[derive(Clone, Debug, Default)]
pub struct Said {
    pub heard: Heard,
    pub interval: Option<Duration>,
    pub min_interval: Option<Duration>,
    pub tracker_id: Option<String>,
}

struct Tracker {
    url: String,
    /// Never asked.
    dropped: bool,
    due: Instant,
    /// Not even the user gets it asked before this.
    earliest: Instant,
    /// It was told `Started`.
    started: bool,
    pending: Option<Event>,
    asking: bool,
    failures: u32,
    id: Option<String>,
    heard: Option<Heard>,
}

impl Tracker {
    const fn new(url: String, now: Instant) -> Self {
        Self {
            url,
            dropped: false,
            due: now,
            earliest: now,
            started: false,
            pending: None,
            asking: false,
            failures: 0,
            id: None,
            heard: None,
        }
    }
}

/// A torrent's trackers.
#[allow(clippy::struct_excessive_bools)]
pub struct Swarm {
    tiers: Vec<Vec<usize>>,
    trackers: Vec<Tracker>,
    private: bool,
    lookup: bool,
    /// What the counts are told from; none before the first announce.
    base: Option<Facts>,
    complete: bool,
    running: bool,
    /// Its trackers are being told goodbye.
    stopping: bool,
    /// It was told to stop, though the engine may still say that it runs.
    resting: bool,
    /// Goes up with every goodbye; what was asked before it says nothing about the time after.
    round: u32,
}

impl Swarm {
    pub fn new(private: bool, lookup: bool) -> Self {
        Self {
            tiers: Vec::new(),
            trackers: Vec::new(),
            private,
            lookup,
            base: None,
            complete: false,
            running: false,
            stopping: false,
            resting: false,
            round: 0,
        }
    }

    /// The torrent of a lookup has come; its trackers don't hear `Started` twice.
    pub fn becomes_torrent(&mut self, private: bool) {
        self.private = private;
        if std::mem::take(&mut self.lookup) {
            self.base = None;
        }
    }

    pub const fn is_lookup(&self) -> bool {
        self.lookup
    }

    /// Keeps what is known of trackers that stay.
    pub fn set_tiers(&mut self, tiers: &[Vec<String>], dropped: impl Fn(&str) -> bool, now: Instant) {
        let mut old: HashMap<String, Tracker> = self.trackers.drain(..).map(|t| (t.url.clone(), t)).collect();
        self.tiers.clear();
        for tier in tiers {
            let mut places = Vec::with_capacity(tier.len());
            for url in tier {
                if self.trackers.iter().any(|t| t.url == *url) {
                    continue;
                }
                let new = || {
                    let mut tracker = Tracker::new(url.clone(), now);
                    tracker.pending = self.base.map(|_| Event::Started);
                    tracker
                };
                let mut tracker = old.remove(url).unwrap_or_else(new);
                tracker.dropped = dropped(url);
                places.push(self.trackers.len());
                self.trackers.push(tracker);
            }
            self.tiers.push(places);
        }
    }

    /// What to ask now; each of them counts as being asked until `answered`.
    pub fn due(&mut self, now: Instant, facts: Facts) -> Vec<Ask> {
        self.running = facts.running;
        self.resting &= facts.running;
        if !facts.running || self.stopping || self.resting {
            return Vec::new();
        }
        let base = self.begin(now, facts);
        if facts.left == 0 && !std::mem::replace(&mut self.complete, true) {
            for t in self.trackers.iter_mut().filter(|t| t.started) {
                t.pending = Some(Event::Completed);
                t.due = now;
            }
        }
        let asks: Vec<usize> = self.candidates(now);
        let ready = asks.into_iter().filter(|i| self.trackers[*i].due <= now);
        let ready: Vec<usize> = ready.collect();
        ready.into_iter().map(|i| self.ask(i, facts, base)).collect()
    }

    /// The counts to tell from. They go back to zero when the torrent was out of the engine meanwhile.
    fn begin(&mut self, now: Instant, facts: Facts) -> Facts {
        let base = if let Some(base) = self.base {
            Facts {
                uploaded: if facts.uploaded < base.uploaded {
                    0
                } else {
                    base.uploaded
                },
                downloaded: if facts.downloaded < base.downloaded {
                    0
                } else {
                    base.downloaded
                },
                ..base
            }
        } else {
            self.complete = facts.left == 0;
            for t in self.trackers.iter_mut().filter(|t| !t.started) {
                t.pending = Some(Event::Started);
                t.due = now;
            }
            facts
        };
        self.base = Some(base);
        base
    }

    fn ask(&mut self, at: usize, facts: Facts, base: Facts) -> Ask {
        let t = &mut self.trackers[at];
        t.asking = true;
        Ask {
            url: t.url.clone(),
            event: t.pending.unwrap_or_default(),
            facts: Facts {
                uploaded: facts.uploaded - base.uploaded,
                downloaded: facts.downloaded - base.downloaded,
                ..facts
            },
            tracker_id: t.id.clone(),
            want: PEERS_WANTED,
            round: self.round,
        }
    }

    /// Those that may be asked once their time has come. A private torrent has one tracker at a time: the first that
    /// isn't waiting after a failure.
    fn candidates(&self, now: Instant) -> Vec<usize> {
        let usable = self
            .tiers
            .iter()
            .flatten()
            .copied()
            .filter(|i| !self.trackers[*i].dropped);
        if !self.private {
            return usable.filter(|i| !self.trackers[*i].asking).collect();
        }
        if self.trackers.iter().any(|t| t.asking) {
            return Vec::new();
        }
        let waits = |t: &Tracker| t.failures > 0 && t.due > now;
        usable.filter(|i| !waits(&self.trackers[*i])).take(1).collect()
    }

    /// When `due` has something to say again, if nothing else happens.
    pub fn next(&self, now: Instant) -> Option<Instant> {
        if !self.running || self.stopping || self.resting {
            return None;
        }
        let first = self.candidates(now).into_iter().map(|i| self.trackers[i].due).min();
        let failed = self
            .trackers
            .iter()
            .filter(|t| !t.dropped && !t.asking && t.failures > 0);
        let failed = failed.map(|t| t.due).filter(|due| *due > now).min();
        first.into_iter().chain(failed).min()
    }

    /// `shift` moves the next time by that part of the interval, so that not everybody asks at once.
    pub fn answered(&mut self, ask: &Ask, said: Result<Said, Heard>, now: Instant, shift: f32) {
        let Some(at) = self.trackers.iter().position(|t| t.url == ask.url) else {
            return;
        };
        let t = &mut self.trackers[at];
        let current = ask.round == self.round && ask.event != Event::Stopped;
        let mut heard = match said {
            Ok(said) => {
                if current {
                    t.asking = false;
                    t.failures = 0;
                    t.started = true;
                    t.id = said.tracker_id.or(t.id.take());
                    let interval = said.interval.unwrap_or(USUAL_INTERVAL).clamp(MINUTE, DAY);
                    let least = said.min_interval.unwrap_or(interval / 2).clamp(MINUTE, DAY);
                    t.earliest = now + least;
                    t.due = (now + interval.mul_f32(1.0 + shift)).max(t.earliest);
                    if t.pending == Some(ask.event) {
                        t.pending = None;
                    } else if t.pending.is_some() {
                        t.due = now;
                    }
                    if ask.event == Event::Started && ask.facts.left > 0 && self.complete {
                        t.pending = Some(Event::Completed);
                        t.due = now;
                    }
                }
                said.heard
            }
            Err(heard) => {
                if current {
                    t.asking = false;
                    t.failures += 1;
                    t.due = now + MINUTE * (1 << (t.failures - 1).min(6)).min(60);
                    t.earliest = now + AFTER_FAILURE;
                }
                heard
            }
        };
        if !current {
            return;
        }
        let wait = i64::try_from(t.due.saturating_duration_since(now).as_millis()).unwrap_or(i64::MAX);
        heard.next_ms = Some(heard.at_ms.saturating_add(wait));
        heard.downloaded = heard
            .downloaded
            .or_else(|| t.heard.as_ref().and_then(|before| before.downloaded));
        let works = heard.failure.is_none();
        t.heard = Some(heard);
        if works && self.private {
            self.prefer(at);
        }
    }

    /// The tracker that answers is asked first from now on, as BEP 12 says.
    fn prefer(&mut self, at: usize) {
        if let Some(tier) = self.tiers.iter_mut().find(|tier| tier.contains(&at)) {
            tier.retain(|i| *i != at);
            tier.insert(0, at);
        }
    }

    /// It couldn't be asked after all.
    pub fn put_off(&mut self, ask: &Ask, until: Instant) {
        if let Some(t) = self.trackers.iter_mut().find(|t| t.url == ask.url)
            && ask.round == self.round
        {
            t.asking = false;
            t.due = until;
        }
    }

    /// Goodbye to everyone who may have heard `Started`. Nobody is asked before `stopped`, nor before the torrent has
    /// stopped or `goes_on`.
    pub fn stop(&mut self, facts: Facts) -> Vec<Ask> {
        self.stopping = true;
        self.resting = true;
        self.running = false;
        self.round += 1;
        let base = self.base.take().unwrap_or(facts);
        let round = self.round;
        let mut asks = Vec::new();
        for t in &mut self.trackers {
            let knows = std::mem::take(&mut t.started) || t.asking;
            if knows && !self.lookup && !t.dropped {
                asks.push(Ask {
                    url: t.url.clone(),
                    event: Event::Stopped,
                    facts: Facts {
                        uploaded: facts.uploaded.saturating_sub(base.uploaded),
                        downloaded: facts.downloaded.saturating_sub(base.downloaded),
                        ..facts
                    },
                    tracker_id: t.id.clone(),
                    want: 0,
                    round,
                });
            }
            t.asking = false;
            t.pending = None;
            t.failures = 0;
        }
        asks
    }

    pub const fn stopped(&mut self) {
        self.stopping = false;
    }

    /// It was started again, perhaps before the engine said that it had stopped.
    pub const fn goes_on(&mut self) {
        self.resting = false;
    }

    /// The user wants the trackers asked now; whether any of them may be.
    pub fn again(&mut self, now: Instant) -> bool {
        let mut any = false;
        for t in &mut self.trackers {
            if !t.dropped && !t.asking && t.earliest <= now {
                t.due = now;
                any = true;
            }
        }
        any && self.running
    }

    /// Our address changed: everyone hears of it at once, as they do when a torrent is stopped and started.
    pub fn moved(&mut self, now: Instant) {
        for t in self.trackers.iter_mut().filter(|t| t.started) {
            t.due = now;
        }
    }

    pub fn heard(&self) -> HashMap<String, Heard> {
        let heard = |t: &Tracker| Some((t.url.clone(), t.heard.clone()?));
        self.trackers.iter().filter_map(heard).collect()
    }

    /// The trackers that may be asked.
    pub fn urls(&self) -> Vec<String> {
        let usable = self.trackers.iter().filter(|t| !t.dropped);
        usable.map(|t| t.url.clone()).collect()
    }

    pub fn counted(&mut self, url: &str, row: ScrapeRow) {
        let tracker = self.trackers.iter_mut().find(|t| t.url == url);
        if let Some(heard) = tracker.and_then(|t| t.heard.as_mut()) {
            heard.seeds = Some(row.complete);
            heard.leechers = Some(row.incomplete);
            heard.downloaded = Some(row.downloaded);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: Duration = Duration::from_secs(3600);

    fn urls(tiers: &[&[&str]]) -> Vec<Vec<String>> {
        let tier = |t: &&[&str]| t.iter().map(|u| (*u).to_owned()).collect();
        tiers.iter().map(tier).collect()
    }

    fn swarm(tiers: &[&[&str]], private: bool, now: Instant) -> Swarm {
        let mut swarm = Swarm::new(private, false);
        swarm.set_tiers(&urls(tiers), |u| u.starts_with("dropped"), now);
        swarm
    }

    fn going(left: u64) -> Facts {
        Facts {
            running: true,
            left,
            ..Facts::default()
        }
    }

    fn said(interval: u64) -> Said {
        Said {
            interval: Some(Duration::from_secs(interval)),
            ..Said::default()
        }
    }

    fn failed() -> Result<Said, Heard> {
        Err(Heard {
            failure: Some("no answer".into()),
            ..Heard::default()
        })
    }

    fn names(asks: &[Ask]) -> Vec<(&str, Event)> {
        asks.iter().map(|a| (a.url.as_str(), a.event)).collect()
    }

    /// Asks what is due and has everyone answer.
    fn round(s: &mut Swarm, now: Instant, facts: Facts) -> Vec<(String, Event)> {
        let asks = s.due(now, facts);
        for ask in &asks {
            s.answered(ask, Ok(said(1800)), now, 0.0);
        }
        asks.into_iter().map(|a| (a.url, a.event)).collect()
    }

    #[test]
    fn a_public_torrent_asks_everyone_from_start_to_stop() {
        let now = Instant::now();
        let mut s = swarm(&[&["a", "dropped"], &["b"]], false, now);
        assert!(s.due(now, Facts::default()).is_empty(), "not while it rests");
        let began = Facts {
            uploaded: 100,
            downloaded: 50,
            ..going(10)
        };
        let asks = s.due(now, began);
        assert_eq!(names(&asks), [("a", Event::Started), ("b", Event::Started)]);
        assert_eq!(
            (asks[0].facts.uploaded, asks[0].facts.downloaded, asks[0].want),
            (0, 0, 200)
        );
        assert!(s.due(now, began).is_empty(), "they are being asked");
        for ask in &asks {
            s.answered(ask, Ok(said(1800)), now, 0.0);
        }
        let later = now + Duration::from_secs(1799);
        assert_eq!(s.due(later, began).len(), 0);
        let done = Facts {
            uploaded: 130,
            downloaded: 60,
            ..going(0)
        };
        let asks = s.due(later, done);
        assert_eq!(names(&asks), [("a", Event::Completed), ("b", Event::Completed)]);
        assert_eq!((asks[0].facts.uploaded, asks[0].facts.downloaded), (30, 10));
        s.answered(&asks[0], Ok(said(1800)), later, 0.0);
        s.answered(&asks[1], failed(), later, 0.0);
        let asks = s.due(later + MINUTE, done);
        assert_eq!(names(&asks), [("b", Event::Completed)], "an event isn't lost");
        s.answered(&asks[0], Ok(said(1800)), later + MINUTE, 0.0);

        let bye = s.stop(done);
        assert_eq!(names(&bye), [("a", Event::Stopped), ("b", Event::Stopped)]);
        assert_eq!((bye[0].facts.uploaded, bye[0].want), (30, 0));
        assert!(
            s.due(later + HOUR, done).is_empty(),
            "nobody is asked before the goodbye is over"
        );
        s.stopped();
        assert!(
            s.due(later + HOUR, done).is_empty(),
            "the engine hasn't said yet that it stopped"
        );
        assert_eq!(s.next(later + HOUR), None);
        assert_eq!(s.due(later + HOUR, Facts::default()).len(), 0);
        let asks = s.due(later + HOUR, done);
        assert_eq!(names(&asks), [("a", Event::Started), ("b", Event::Started)]);
        assert_eq!(asks[0].facts.uploaded, 0, "counted anew");
    }

    #[test]
    fn a_torrent_that_was_complete_never_says_completed() {
        let now = Instant::now();
        let mut s = swarm(&[&["a"]], false, now);
        assert_eq!(round(&mut s, now, going(0)), [("a".into(), Event::Started)]);
        assert_eq!(round(&mut s, now + HOUR, going(0)), [("a".into(), Event::None)]);
    }

    #[test]
    fn completing_during_an_announce_is_told_after_it() {
        let now = Instant::now();
        let mut s = swarm(&[&["a"]], false, now);
        round(&mut s, now, going(5));
        let asks = s.due(now + HOUR, going(5));
        assert_eq!(s.due(now + HOUR, going(0)).len(), 0);
        s.answered(&asks[0], Ok(said(1800)), now + HOUR, 0.0);
        assert_eq!(names(&s.due(now + HOUR, going(0))), [("a", Event::Completed)]);
    }

    #[test]
    fn completing_during_the_first_announce_is_told_after_it() {
        let now = Instant::now();
        let mut s = swarm(&[&["a"]], false, now);
        let asks = s.due(now, going(5));
        assert_eq!(s.due(now, going(0)).len(), 0);
        s.answered(&asks[0], Ok(said(1800)), now, 0.0);
        assert_eq!(names(&s.due(now, going(0))), [("a", Event::Completed)]);

        let mut s = swarm(&[&["a"]], false, now);
        let asks = s.due(now, going(5));
        assert_eq!(s.due(now, going(0)).len(), 0);
        s.answered(&asks[0], failed(), now, 0.0);
        let asks = s.due(now + MINUTE, going(0));
        assert_eq!(names(&asks), [("a", Event::Started)]);
        s.answered(&asks[0], Ok(said(1800)), now + MINUTE, 0.0);
        assert!(
            s.due(now + MINUTE, going(0)).is_empty(),
            "it heard of a complete torrent"
        );
    }

    #[test]
    fn an_ask_put_off_comes_again_as_it_was() {
        let now = Instant::now();
        let mut s = swarm(&[&["a"]], false, now);
        let asks = s.due(now, going(5));
        s.put_off(&asks[0], now + MINUTE);
        assert_eq!(s.due(now, going(5)).len(), 0);
        assert_eq!(s.next(now), Some(now + MINUTE));
        assert_eq!(names(&s.due(now + MINUTE, going(5))), [("a", Event::Started)]);
    }

    #[test]
    fn a_private_torrent_has_one_tracker_at_a_time() {
        let now = Instant::now();
        let mut s = swarm(&[&["a", "b"], &["c"]], true, now);
        let asks = s.due(now, going(5));
        assert_eq!(names(&asks), [("a", Event::Started)]);
        assert!(s.due(now, going(5)).is_empty(), "not two at once");
        s.answered(&asks[0], failed(), now, 0.0);
        let asks = s.due(now, going(5));
        assert_eq!(names(&asks), [("b", Event::Started)]);
        s.answered(&asks[0], Ok(said(1800)), now, 0.0);
        let later = now + MINUTE;
        assert!(s.due(later, going(5)).is_empty(), "b works, so a and c are left alone");
        assert_eq!(s.next(later), Some(now + USUAL_INTERVAL));
        assert_eq!(names(&s.stop(going(5))), [("b", Event::Stopped)]);
        s.goes_on();
        assert!(s.due(later, going(5)).is_empty(), "the goodbye comes first");
        s.stopped();
        assert_eq!(
            names(&s.due(later, going(5))),
            [("b", Event::Started)],
            "b stays the first"
        );
    }

    #[test]
    fn a_private_torrent_goes_on_to_the_next_tier() {
        let now = Instant::now();
        let mut s = swarm(&[&["a"], &["c"]], true, now);
        for (name, wait) in [("a", 0), ("c", 0), ("a", 60), ("c", 60)] {
            let at = now + Duration::from_secs(wait);
            let asks = s.due(at, going(5));
            assert_eq!(names(&asks), [(name, Event::Started)]);
            s.answered(&asks[0], failed(), at, 0.0);
        }
        assert_eq!(s.next(now + MINUTE), Some(now + 3 * MINUTE));
    }

    #[test]
    fn failures_are_waited_out_longer_and_longer() {
        let now = Instant::now();
        let mut s = swarm(&[&["a"]], false, now);
        let mut at = now;
        for minutes in [1, 2, 4, 8, 16, 32, 60, 60, 60] {
            let asks = s.due(at, going(5));
            assert_eq!(asks.len(), 1);
            s.answered(&asks[0], failed(), at, 0.0);
            let next = s.next(at).unwrap();
            assert_eq!(next, at + MINUTE * minutes);
            let just_before = at + Duration::from_secs(u64::from(minutes) * 60 - 1);
            assert_eq!(s.due(just_before, going(5)).len(), 0);
            at = next;
        }
    }

    #[test]
    fn intervals_are_kept_within_reason() {
        let now = Instant::now();
        let next = |interval, min_interval, shift| {
            let mut s = swarm(&[&["a"]], false, now);
            let asks = s.due(now, going(5));
            let said = Said {
                interval,
                min_interval,
                ..Said::default()
            };
            s.answered(&asks[0], Ok(said), now, shift);
            (s.next(now).unwrap() - now).as_secs()
        };
        let secs = |s| Some(Duration::from_secs(s));
        assert_eq!(next(secs(5), None, 0.0), 60);
        assert_eq!(next(secs(60), None, -0.05), 60, "never sooner than a minute");
        assert_eq!(next(None, None, 0.0), 1800);
        assert_eq!(next(secs(10_000_000), None, 0.0), 86_400);
        assert_eq!(next(secs(600), secs(900), 0.0), 900);
        assert!((1889..=1891).contains(&next(secs(1800), None, 0.05)));
    }

    #[test]
    fn the_user_may_ask_as_soon_as_the_tracker_allows() {
        let now = Instant::now();
        let mut s = swarm(&[&["a"]], false, now);
        round(&mut s, now, going(5));
        assert!(!s.again(now + Duration::from_secs(899)));
        assert!(s.again(now + Duration::from_mins(15)));
        assert_eq!(s.due(now + Duration::from_mins(15), going(5)).len(), 1);
    }

    #[test]
    fn a_new_address_is_told_at_once() {
        let now = Instant::now();
        let mut s = swarm(&[&["a"]], false, now);
        round(&mut s, now, going(5));
        let soon = now + Duration::from_secs(1);
        assert_eq!(s.due(soon, going(5)), []);
        s.moved(soon);
        assert_eq!(names(&s.due(soon, going(5))), [("a", Event::None)]);
    }

    #[test]
    fn new_trackers_join_and_old_ones_keep_their_time() {
        let now = Instant::now();
        let mut s = swarm(&[&["a"]], false, now);
        round(&mut s, now, going(5));
        s.set_tiers(&urls(&[&["b"], &["a"]]), |_| false, now + MINUTE);
        assert_eq!(names(&s.due(now + MINUTE, going(5))), [("b", Event::Started)]);
        assert_eq!(s.heard().len(), 1);
        s.set_tiers(&urls(&[&["b"]]), |_| false, now + MINUTE);
        assert_eq!(s.urls(), ["b"]);
    }

    #[test]
    fn an_answer_from_before_the_goodbye_changes_nothing() {
        let now = Instant::now();
        let mut s = swarm(&[&["a"]], false, now);
        let early = s.due(now, going(5));
        assert_eq!(s.stop(going(5)).len(), 1, "it may have heard the start");
        s.answered(&early[0], Ok(said(1800)), now, 0.0);
        s.stopped();
        s.due(now, Facts::default());
        assert_eq!(names(&s.due(now, going(5))), [("a", Event::Started)]);
    }

    #[test]
    fn a_lookup_becomes_a_torrent_without_a_second_start() {
        let now = Instant::now();
        let mut s = Swarm::new(false, true);
        s.set_tiers(&urls(&[&["a", "b"]]), |_| false, now);
        let asks = s.due(now, Facts::lookup());
        assert_eq!(asks[0].facts.left, UNKNOWN_LEFT);
        s.answered(&asks[0], Ok(said(1800)), now, 0.0);
        s.answered(&asks[1], failed(), now, 0.0);
        s.becomes_torrent(false);
        let facts = going(9);
        assert_eq!(names(&s.due(now + MINUTE, facts)), [("b", Event::Started)]);
        assert_eq!(names(&s.stop(facts)), [("a", Event::Stopped), ("b", Event::Stopped)]);

        let mut alone = Swarm::new(false, true);
        alone.set_tiers(&urls(&[&["a"]]), |_| false, now);
        round(&mut alone, now, Facts::lookup());
        assert!(alone.stop(Facts::lookup()).is_empty(), "a lookup doesn't say goodbye");
    }

    #[test]
    fn the_row_shows_when_it_is_asked_next() {
        let now = Instant::now();
        let mut s = swarm(&[&["a"]], false, now);
        let asks = s.due(now, going(5));
        let heard = Heard {
            at_ms: 1000,
            downloaded: Some(7),
            ..Heard::default()
        };
        let first = Said {
            heard,
            interval: Some(MINUTE),
            ..Said::default()
        };
        s.answered(&asks[0], Ok(first), now, 0.0);
        assert_eq!(s.heard()["a"].next_ms, Some(61_000));
        let row = ScrapeRow {
            complete: 4,
            incomplete: 2,
            downloaded: 9,
        };
        s.counted("a", row);
        let asks = s.due(now + MINUTE, going(5));
        s.answered(&asks[0], failed(), now + MINUTE, 0.0);
        let heard = &s.heard()["a"];
        assert_eq!((heard.downloaded, heard.next_ms), (Some(9), Some(60_000)));
        assert!(heard.failure.is_some());
    }
}
