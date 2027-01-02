//! Asks the trackers of every running torrent and gives the engine the peers they name.

use std::collections::{BTreeMap, HashMap};
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock, Weak};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use futures_util::stream::FuturesUnordered;
use saganak_domain::torrent::trackers::{TrackerScheme, scheme};
use saganak_engine::now_ms;
use saganak_net::{ClientConfig, FallbackResolver, HttpClient};
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore, watch};

use super::http::{self, Us};
use super::plan::refusal;
use super::swarm::{Ask, Facts, Said, Swarm};
use super::udp::{Announce, Udp};
use super::{DropReason, Event, Heard, Reach, forward_url};
use crate::command::Command;
use crate::engine::EngineHandle;
use crate::scrape::{self, ScrapeRow};
use crate::snapshot::{EngineTorrentState, Snapshots, TorrentSnapshot};
use crate::status::{EngineStatus, HashKey};

const MOST_AT_ONCE: usize = 64;
const MOST_UDP_AT_ONCE: usize = 64;
const HTTP_WAIT: Duration = Duration::from_secs(20);
const RESOLVE_WAIT: Duration = Duration::from_secs(5);
/// How long the other address of a tracker may still answer once one has.
const OTHER_ADDRESS: Duration = Duration::from_secs(3);
const LOOK_EVERY: Duration = Duration::from_secs(30);
const NO_PLACE: Duration = Duration::from_secs(1);
const SCRAPED_AT_ONCE: usize = 8;

/// How trackers are reached.
#[derive(Clone, Debug, Default)]
pub struct Way {
    pub reach: Reach,
    /// The network device UDP is held to; the HTTP client is held to it by its own settings.
    pub device: Option<String>,
    /// Trackers over UDP may be asked.
    pub udp: bool,
    pub ipv4_only: bool,
}

#[derive(Clone)]
struct Reached {
    client: HttpClient,
    way: Way,
    udp: Arc<Udp>,
}

impl Reached {
    fn new(client: HttpClient, way: Way) -> Self {
        Self {
            udp: Arc::new(Udp::new(way.device.clone())),
            client,
            way,
        }
    }
}

struct Member {
    swarm: Swarm,
    tiers: Vec<Vec<String>>,
    private: bool,
    secret: u32,
    /// What was last known of it; a torrent that just left the engine still has to say goodbye.
    last: Facts,
}

pub struct Announcer {
    engine: EngineHandle,
    members: Mutex<HashMap<HashKey, Member>>,
    reached: RwLock<Reached>,
    /// Goes up when the way changes, so nothing is asked the old way any more.
    ways: watch::Sender<u64>,
    /// What trackers are told instead of the address they see.
    announce_ip: Mutex<Option<String>>,
    mapped_port: Mutex<Option<u16>>,
    /// How many requests are under way at once, and what counts them.
    busy: Mutex<(usize, Arc<Semaphore>)>,
    udp_busy: Arc<Semaphore>,
    wake: Arc<Notify>,
}

/// Lets a torrent's trackers be asked again once they were told goodbye, or nobody waits for that any more.
struct Goodbye<'a> {
    announcer: &'a Announcer,
    key: HashKey,
}

impl Drop for Goodbye<'_> {
    fn drop(&mut self) {
        if let Some(member) = self.announcer.members().get_mut(&self.key) {
            member.swarm.stopped();
        }
        self.announcer.wake.notify_one();
    }
}

fn locked<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(PoisonError::into_inner)
}

fn facts(s: &TorrentSnapshot) -> Facts {
    let left = s.total.saturating_sub(s.done);
    Facts {
        running: s.state == EngineTorrentState::Live,
        uploaded: s.uploaded_session,
        downloaded: s.downloaded_session,
        left,
        partial: s.finished && left > 0,
    }
}

/// An IPv4 and an IPv6 address that may be asked, or only the first of them.
fn addresses(found: &[IpAddr], reach: &Reach, single: bool) -> Result<Vec<IpAddr>, DropReason> {
    let allowed = |six| {
        let mut family = found.iter().filter(move |ip| ip.is_ipv6() == six);
        family.find(|ip| reach.check(**ip).is_ok()).copied()
    };
    let kept: Vec<IpAddr> = [false, true]
        .into_iter()
        .filter_map(allowed)
        .take(if single { 1 } else { 2 })
        .collect();
    if kept.is_empty() {
        let why = found.first().and_then(|ip| reach.check(*ip).err());
        return Err(why.unwrap_or(DropReason::LocalAddress));
    }
    Ok(kept)
}

/// A UDP tracker's host, its port and what follows them.
fn udp_parts(url: &str) -> Option<(String, u16, String)> {
    let parsed = url::Url::parse(url.trim()).ok()?;
    let host = parsed.host_str()?.trim_matches(['[', ']']).to_ascii_lowercase();
    let query = parsed.query().map_or_else(String::new, |q| format!("?{q}"));
    Some((host, parsed.port()?, format!("{}{query}", parsed.path())))
}

async fn resolved(resolver: &FallbackResolver, host: &str, way: &Way, single: bool) -> Result<Vec<IpAddr>, String> {
    let found = match host.parse::<IpAddr>() {
        Ok(ip) => vec![ip],
        Err(_) => match tokio::time::timeout(RESOLVE_WAIT, resolver.lookup(host)).await {
            Ok(Ok(ips)) if !ips.is_empty() => ips,
            _ => return Err("its address wasn't found".into()),
        },
    };
    addresses(&found, &way.reach, single).map_err(|why| {
        match why {
            DropReason::BlockedAddress => "its address is blocked",
            _ => "its address is in the local network",
        }
        .into()
    })
}

fn random_shift() -> f32 {
    let [a, b, ..] = getrandom::u32().unwrap_or(u32::MAX / 2).to_le_bytes();
    (f32::from(u16::from_le_bytes([a, b])) / 65_535.0 - 0.5) / 10.0
}

impl Announcer {
    /// The client settings trackers need on top of the app's: no automatic redirects and only addresses within
    /// reach.
    pub fn client_config(base: &ClientConfig, reach: &Reach) -> ClientConfig {
        http::client_config(base, reach)
    }

    /// Has to be called on a runtime.
    pub fn start(engine: EngineHandle, client: HttpClient, way: Way) -> Arc<Self> {
        let (snapshots, status) = (engine.snapshots(), engine.status());
        let wake = Arc::new(Notify::new());
        let announcer = Arc::new(Self {
            engine,
            members: Mutex::default(),
            reached: RwLock::new(Reached::new(client, way)),
            ways: watch::channel(0).0,
            announce_ip: Mutex::default(),
            mapped_port: Mutex::default(),
            busy: Mutex::new((MOST_AT_ONCE, Arc::new(Semaphore::new(MOST_AT_ONCE)))),
            udp_busy: Arc::new(Semaphore::new(MOST_UDP_AT_ONCE)),
            wake: Arc::clone(&wake),
        });
        tokio::spawn(run(Arc::downgrade(&announcer), snapshots, status, wake));
        announcer
    }

    fn members(&self) -> MutexGuard<'_, HashMap<HashKey, Member>> {
        locked(&self.members)
    }

    fn reached(&self) -> Reached {
        self.reached.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn enter(&self, key: HashKey, tiers: &[Vec<String>], private: bool, lookup: bool) -> Vec<(String, DropReason)> {
        let mut members = self.members();
        let way = self.reached().way;
        let refused = |url: &str| refusal(url, &way.reach, way.udp);
        let member = members.entry(key).or_insert_with(|| Member {
            swarm: Swarm::new(private, lookup),
            tiers: Vec::new(),
            private,
            secret: getrandom::u32().unwrap_or_default(),
            last: Facts::default(),
        });
        if lookup && !member.swarm.is_lookup() {
            return Vec::new();
        }
        if !lookup {
            member.swarm.becomes_torrent(private);
            member.swarm.goes_on();
            member.private = private;
        }
        tiers.clone_into(&mut member.tiers);
        member
            .swarm
            .set_tiers(tiers, |url| refused(url).is_some(), Instant::now());
        drop(members);
        self.wake.notify_one();
        let named = tiers.iter().flatten();
        named.filter_map(|url| Some((url.clone(), refused(url)?))).collect()
    }

    /// Asks these trackers whenever the torrent runs, and gives those that are never asked with the reason.
    pub fn join(&self, key: HashKey, tiers: &[Vec<String>], private: bool) -> Vec<(String, DropReason)> {
        self.enter(key, tiers, private, false)
    }

    /// Asks them for peers that have a magnet's description, until `forget_lookup` or `join`.
    pub fn join_lookup(&self, key: HashKey, tiers: &[Vec<String>]) {
        self.enter(key, tiers, false, true);
    }

    pub fn forget(&self, key: HashKey) {
        self.members().remove(&key);
    }

    /// A lookup that became a torrent stays.
    pub fn forget_lookup(&self, key: HashKey) {
        let mut members = self.members();
        if members.get(&key).is_some_and(|m| m.swarm.is_lookup()) {
            members.remove(&key);
        }
    }

    /// Tells the torrent's trackers it stopped; failures are ignored.
    pub async fn announce_stopped(&self, key: HashKey, timeout: Duration) {
        let now = self.engine.snapshots().borrow().get(&key).map(facts);
        let asks = {
            let mut members = self.members();
            let Some(member) = members.get_mut(&key) else { return };
            let last = now.unwrap_or(member.last);
            member.swarm.stop(last)
        };
        let _goodbye = Goodbye { announcer: self, key };
        let told = asks.iter().map(|ask| self.ask(key, ask));
        let _ = tokio::time::timeout(timeout, futures_util::future::join_all(told)).await;
    }

    /// Asks as soon as the trackers allow it; `false` when none of them does yet.
    pub fn reannounce(&self, key: HashKey) -> bool {
        let asked = self
            .members()
            .get_mut(&key)
            .is_some_and(|m| m.swarm.again(Instant::now()));
        self.wake.notify_one();
        asked
    }

    /// The last answer of each tracker of a torrent, by the tracker's address.
    pub fn heard(&self, key: HashKey) -> HashMap<String, Heard> {
        self.members().get(&key).map_or_default(|m| m.swarm.heard())
    }

    pub fn trackers_of(&self, key: HashKey) -> Vec<String> {
        self.members().get(&key).map_or_default(|m| m.swarm.urls())
    }

    /// Asks the torrent's trackers for their counts without announcing.
    pub async fn refresh_counts(&self, key: HashKey) {
        let rows = self.scrape(&[key]).await;
        if let Some(member) = self.members().get_mut(&key) {
            for (_, tracker, row) in rows {
                member.swarm.counted(&tracker, row);
            }
        }
    }

    /// Asks the trackers of these torrents how many share each of them, several torrents per request.
    pub async fn scrape(&self, keys: &[HashKey]) -> Vec<(HashKey, String, ScrapeRow)> {
        let mut by_tracker: BTreeMap<String, Vec<HashKey>> = BTreeMap::new();
        for key in keys {
            for tracker in self.trackers_of(*key) {
                let asked = by_tracker.entry(tracker).or_default();
                if !asked.contains(key) {
                    asked.push(*key);
                }
            }
        }
        let asks = by_tracker.into_iter().map(|(tracker, keys)| async move {
            let mut moved = self.ways.subscribe();
            let reached = self.reached();
            let rows = tokio::select! {
                biased;
                _ = moved.changed() => Vec::new(),
                rows = counts(&reached, &tracker, &keys) => rows,
            };
            let named = rows.into_iter().map(|(key, row)| (key, tracker.clone(), row));
            named.collect::<Vec<_>>()
        });
        let asks: Vec<_> = asks.collect();
        let found = futures_util::stream::iter(asks).buffer_unordered(SCRAPED_AT_ONCE);
        found.collect::<Vec<_>>().await.concat()
    }

    /// Requests under way are dropped and made again the new way.
    pub fn set_client(&self, client: HttpClient, way: Way) {
        let (reach, udp) = (way.reach.clone(), way.udp);
        *self.reached.write().unwrap_or_else(PoisonError::into_inner) = Reached::new(client, way);
        self.ways.send_modify(|n| *n += 1);
        let now = Instant::now();
        for member in self.members().values_mut() {
            let dropped = |url: &str| refusal(url, &reach, udp).is_some();
            member.swarm.set_tiers(&member.tiers, dropped, now);
        }
        self.wake.notify_one();
    }

    pub fn set_announce_ip(&self, ip: Option<String>) {
        *locked(&self.announce_ip) = ip;
    }

    /// The router's port that leads here when the app itself asked for it.
    pub fn set_mapped_port(&self, port: Option<u16>) {
        *locked(&self.mapped_port) = port;
        self.wake.notify_one();
    }

    pub fn set_most_at_once(&self, most: usize) {
        let mut busy = locked(&self.busy);
        if busy.0 != most.max(1) {
            *busy = (most.max(1), Arc::new(Semaphore::new(most.max(1))));
        }
    }

    fn port(&self, status: &EngineStatus) -> u16 {
        let listening = status.listen.map(|a| a.port()).filter(|p| *p != 0);
        // Trackers refuse a port of zero; nobody reaches us then anyway.
        locked(&self.mapped_port)
            .or(status.external_port)
            .or(listening)
            .unwrap_or(1)
    }

    /// A place among the requests that may be under way at once.
    fn place(&self, url: &str) -> Option<OwnedSemaphorePermit> {
        let places = if scheme(url) == TrackerScheme::Udp {
            Arc::clone(&self.udp_busy)
        } else {
            Arc::clone(&locked(&self.busy).1)
        };
        places.try_acquire_owned().ok()
    }

    /// Our sockets or our port aren't what trackers were told.
    fn moved(&self) {
        {
            let mut reached = self.reached.write().unwrap_or_else(PoisonError::into_inner);
            reached.udp = Arc::new(Udp::new(reached.way.device.clone()));
        }
        let now = Instant::now();
        for member in self.members().values_mut() {
            member.swarm.moved(now);
        }
    }

    /// Asks whoever is due, and says when to look again.
    fn step(self: &Arc<Self>, snapshots: &Snapshots) -> Instant {
        let now = Instant::now();
        let mut next = now + LOOK_EVERY;
        for (key, member) in self.members().iter_mut() {
            let facts = if member.swarm.is_lookup() {
                Facts::lookup()
            } else {
                snapshots.get(key).map_or_default(facts)
            };
            if facts.running {
                member.last = facts;
            }
            for ask in member.swarm.due(now, facts) {
                let Some(place) = self.place(&ask.url) else {
                    member.swarm.put_off(&ask, now + NO_PLACE);
                    continue;
                };
                tokio::spawn(Arc::clone(self).carry(*key, ask, place));
            }
            next = member.swarm.next(now).map_or(next, |due| due.min(next));
        }
        next
    }

    async fn carry(self: Arc<Self>, key: HashKey, ask: Ask, place: OwnedSemaphorePermit) {
        let answer = self.ask(key, &ask).await;
        drop(place);
        let mut met = None;
        {
            let now = Instant::now();
            let mut members = self.members();
            if let Some(member) = members.get_mut(&key) {
                match answer {
                    None => member.swarm.put_off(&ask, now),
                    Some(Err(heard)) => member.swarm.answered(&ask, Err(heard), now, random_shift()),
                    Some(Ok((said, peers))) => {
                        member.swarm.answered(&ask, Ok(said), now, random_shift());
                        met = (!peers.is_empty()).then_some((peers, member.private));
                    }
                }
            }
        }
        self.wake.notify_one();
        if let Some((peers, private)) = met {
            self.engine.send(Command::AddPeers { key, peers, private }).await;
        }
    }

    /// `None` when the way changed meanwhile.
    async fn ask(&self, key: HashKey, ask: &Ask) -> Option<Result<(Said, Vec<SocketAddr>), Heard>> {
        let mut moved = self.ways.subscribe();
        let reached = self.reached();
        let (secret, private) = self.members().get(&key).map(|m| (m.secret, m.private))?;
        let status = self.engine.status().borrow().clone();
        let us = Us {
            peer_id: status.peer_id,
            port: self.port(&status),
            secret,
        };
        let asking = async {
            if scheme(&ask.url) == TrackerScheme::Udp {
                over_udp(&reached, key, ask, us, private).await
            } else {
                let ip = locked(&self.announce_ip).clone();
                let url = forward_url(&ask.url, &http::query(ask, &key, us), None, ip.as_deref());
                let fetched = http::fetch(&reached.client, &reached.way.reach, &url);
                let answer = tokio::time::timeout(HTTP_WAIT, fetched).await.ok().flatten();
                http::said(answer.as_ref(), now_ms())
            }
        };
        let answer = tokio::select! {
            biased;
            _ = moved.changed() => return None,
            answer = asking => answer,
        };
        Some(answer.map(|(said, mut peers)| {
            let own = |p: &SocketAddr| p.port() == us.port && Some(p.ip()) == status.external_ip;
            peers.retain(|p| reached.way.reach.check(p.ip()).is_ok() && !own(p));
            (said, peers)
        }))
    }
}

async fn run(
    announcer: Weak<Announcer>,
    mut snapshots: watch::Receiver<Arc<Snapshots>>,
    mut status: watch::Receiver<EngineStatus>,
    wake: Arc<Notify>,
) {
    let mut before = None;
    loop {
        let next = {
            let Some(announcer) = announcer.upgrade() else { return };
            let now = Arc::clone(&snapshots.borrow_and_update());
            let status = status.borrow_and_update().clone();
            if status.running {
                let known_by = (status.sockets, announcer.port(&status));
                if before.replace(known_by).is_some_and(|b| b != known_by) {
                    announcer.moved();
                }
                announcer.step(&now)
            } else {
                Instant::now() + LOOK_EVERY
            }
        };
        tokio::select! {
            () = wake.notified() => {}
            changed = snapshots.changed() => if changed.is_err() { return },
            changed = status.changed() => if changed.is_err() { return },
            () = tokio::time::sleep_until(next.into()) => {}
        }
    }
}

async fn over_udp(
    reached: &Reached,
    key: HashKey,
    ask: &Ask,
    us: Us,
    private: bool,
) -> Result<(Said, Vec<SocketAddr>), Heard> {
    let failed = |why: String| Heard {
        at_ms: now_ms(),
        failure: Some(why),
        ..Heard::default()
    };
    let (host, port, path) = udp_parts(&ask.url).ok_or_else(|| failed("not an address".into()))?;
    let single = private || reached.way.ipv4_only;
    let resolver = reached.client.resolver();
    let found = resolved(&resolver, &host, &reached.way, single).await;
    let found = found.map_err(failed)?;
    let what = Announce {
        key,
        peer_id: us.peer_id,
        downloaded: ask.facts.downloaded,
        left: ask.facts.left,
        uploaded: ask.facts.uploaded,
        event: ask.event,
        secret: us.secret,
        want: ask.want,
        port: us.port,
        path,
    };
    let asked = found
        .into_iter()
        .map(|ip| reached.udp.announce(SocketAddr::new(ip, port), &what));
    let mut asked: FuturesUnordered<_> = asked.collect();
    let mut failure = String::new();
    let (first, mut peers) = loop {
        match asked.next().await {
            Some(Ok(answer)) => break (Ok((answer.interval, answer.seeds, answer.leechers)), answer.peers),
            Some(Err(why)) => failure = why,
            None => break (Err(failure), Vec::new()),
        }
    };
    let (interval, seeds, leechers) = first.map_err(failed)?;
    if !asked.is_empty() && ask.event != Event::Stopped {
        let others = async {
            let mut more = Vec::new();
            while let Some(answer) = asked.next().await {
                more.extend(answer.map_or_default(|a| a.peers));
            }
            more
        };
        peers.extend(tokio::time::timeout(OTHER_ADDRESS, others).await.unwrap_or_default());
    }
    let said = Said {
        heard: Heard {
            at_ms: now_ms(),
            seeds: Some(seeds),
            leechers: Some(leechers),
            ..Heard::default()
        },
        interval: (interval > 0).then(|| Duration::from_secs(interval.into())),
        min_interval: None,
        tracker_id: None,
    };
    Ok((said, peers))
}

async fn counts(reached: &Reached, tracker: &str, keys: &[HashKey]) -> Vec<(HashKey, ScrapeRow)> {
    if scheme(tracker) != TrackerScheme::Udp {
        return scrape::over_http(&reached.client, &reached.way.reach, tracker, keys).await;
    }
    let Some((host, port, _)) = udp_parts(tracker) else {
        return Vec::new();
    };
    let resolver = reached.client.resolver();
    let Ok(found) = resolved(&resolver, &host, &reached.way, true).await else {
        return Vec::new();
    };
    let Some(ip) = found.first() else { return Vec::new() };
    reached
        .udp
        .scrape(SocketAddr::new(*ip, port), keys)
        .await
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_trackers_addresses_are_one_of_each_kind() {
        let kept = |all: &[&str], single| {
            let found: Vec<IpAddr> = all.iter().map(|ip| ip.parse().unwrap()).collect();
            addresses(&found, &Reach::lan(false), single)
                .map(|ips| ips.iter().map(ToString::to_string).collect::<Vec<_>>().join(" "))
        };
        let all = ["2606:4700::1", "1.2.3.4", "8.8.8.8"];
        assert_eq!(kept(&all, false), Ok("1.2.3.4 2606:4700::1".into()));
        assert_eq!(kept(&all, true), Ok("1.2.3.4".into()));
        assert_eq!(kept(&["10.0.0.1", "2606:4700::1"], true), Ok("2606:4700::1".into()));
        assert_eq!(kept(&["10.0.0.1"], false), Err(DropReason::LocalAddress));
    }

    #[test]
    fn a_udp_address_is_taken_apart() {
        let parts = udp_parts("udp://T.example:6969/announce?passkey=1");
        assert_eq!(parts, Some(("t.example".into(), 6969, "/announce?passkey=1".into())));
        let six = udp_parts("udp://[2606:4700::1]:80").unwrap();
        assert_eq!((six.0.as_str(), six.1), ("2606:4700::1", 80));
        assert_eq!(udp_parts("udp://t.example/announce"), None);
    }

    #[test]
    fn the_shift_is_at_most_a_twentieth() {
        for _ in 0..1000 {
            assert!(random_shift().abs() <= 0.05);
        }
    }
}
