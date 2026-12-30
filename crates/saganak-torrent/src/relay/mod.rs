//! A local relay librqbit sends HTTP tracker requests to, so they get the app's proxy and DNS, never reach the
//! local network, keep a tracker's passkey out of librqbit's files, and carry the `completed` and `stopped` events
//! librqbit leaves out.

mod events;
mod heard;
mod plan;
mod server;

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::Duration;

pub use events::{has_event, with_event};
pub use heard::Heard;
pub use plan::{DropReason, Reach, TrackerPlan, forward_url, host_allowed, plan};
use saganak_domain::request::RequestOptions;
use saganak_net::{AddressFilter, ClientConfig, HttpClient};
use tokio::net::TcpListener;
use tokio::sync::Semaphore;

use crate::status::HashKey;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RouteId(pub [u8; 16]);

impl RouteId {
    fn random() -> Self {
        let mut bytes = [0; 16];
        let _ = getrandom::fill(&mut bytes);
        Self(bytes)
    }

    pub fn hex(&self) -> String {
        crate::bitv::hex_bytes(&self.0)
    }

    pub fn from_hex(text: &str) -> Option<Self> {
        if text.len() != 32 {
            return None;
        }
        let mut out = [0; 16];
        for (i, byte) in out.iter_mut().enumerate() {
            *byte = u8::from_str_radix(text.get(i * 2..i * 2 + 2)?, 16).ok()?;
        }
        Some(Self(out))
    }
}

pub struct Route {
    pub target: String,
    pub key: HashKey,
    pub last_query: Mutex<Option<String>>,
    pub completed_pending: AtomicBool,
    pub heard: Mutex<Option<Heard>>,
}

pub struct Relay {
    addr: SocketAddr,
    routes: RwLock<HashMap<RouteId, Arc<Route>>>,
    client: RwLock<HttpClient>,
    reach: RwLock<Reach>,
    /// Our addresses as trackers and the DHT see them, one of each kind.
    external: Mutex<(Option<Ipv4Addr>, Option<Ipv6Addr>)>,
    /// What trackers are told instead of the address they see.
    announce_ip: Mutex<Option<String>>,
    /// How many requests are served at once, and what counts them.
    busy: Mutex<(usize, Arc<Semaphore>)>,
}

pub const MAX_REDIRECTS: usize = 3;
const MOST_AT_ONCE: usize = 64;

impl Relay {
    /// The client settings the relay needs on top of the app's: no automatic redirects and only addresses within
    /// reach.
    pub fn client_config(base: &ClientConfig, reach: &Reach) -> ClientConfig {
        ClientConfig {
            redirects: false,
            resolve_filter: (!reach.lan || reach.blocked.is_some()).then(|| {
                let reach = reach.clone();
                Arc::new(move |ip| reach.check(ip).is_ok()) as AddressFilter
            }),
            ..base.clone()
        }
    }

    /// # Errors
    /// No local port could be opened.
    pub async fn start(client: HttpClient, reach: Reach) -> std::io::Result<Arc<Self>> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let relay = Arc::new(Self {
            addr: listener.local_addr()?,
            routes: RwLock::new(HashMap::new()),
            client: RwLock::new(client),
            reach: RwLock::new(reach),
            external: Mutex::default(),
            announce_ip: Mutex::default(),
            busy: Mutex::new((MOST_AT_ONCE, Arc::new(Semaphore::new(MOST_AT_ONCE)))),
        });
        let weak = Arc::downgrade(&relay);
        tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                let Some(relay) = weak.upgrade() else { break };
                let Ok(permit) = relay.permits().try_acquire_owned() else {
                    continue;
                };
                tokio::spawn(async move {
                    server::serve(relay, socket).await;
                    drop(permit);
                });
            }
        });
        Ok(relay)
    }

    /// Our addresses as whoever told them last sees them, IPv4 first.
    pub fn external_ips(&self) -> Vec<IpAddr> {
        let (v4, v6) = *self.external.lock().unwrap_or_else(PoisonError::into_inner);
        v4.map(IpAddr::V4).into_iter().chain(v6.map(IpAddr::V6)).collect()
    }

    /// The network changed, so they may no longer be ours.
    pub fn forget_us(&self) {
        *self.external.lock().unwrap_or_else(PoisonError::into_inner) = (None, None);
    }

    pub fn saw_us_as(&self, ip: IpAddr) {
        let mut external = self.external.lock().unwrap_or_else(PoisonError::into_inner);
        match ip.to_canonical() {
            IpAddr::V4(ip) => external.0 = Some(ip),
            IpAddr::V6(ip) => external.1 = Some(ip),
        }
    }

    pub fn set_most_at_once(&self, most: usize) {
        let mut busy = self.busy.lock().unwrap_or_else(PoisonError::into_inner);
        if busy.0 != most.max(1) {
            *busy = (most.max(1), Arc::new(Semaphore::new(most.max(1))));
        }
    }

    fn permits(&self) -> Arc<Semaphore> {
        Arc::clone(&self.busy.lock().unwrap_or_else(PoisonError::into_inner).1)
    }

    pub fn set_announce_ip(&self, ip: Option<String>) {
        *self.announce_ip.lock().unwrap_or_else(PoisonError::into_inner) = ip;
    }

    fn announce_ip(&self) -> Option<String> {
        self.announce_ip.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn host(&self) -> String {
        self.addr.to_string()
    }

    /// The local address librqbit announces to instead of `tracker`.
    pub fn route(&self, key: HashKey, tracker: &str) -> String {
        let mut routes = self.routes.write().unwrap_or_else(PoisonError::into_inner);
        let kept = routes.iter().find(|(_, r)| r.key == key && r.target == tracker);
        if let Some((id, _)) = kept {
            return format!("http://{}/t/{}", self.addr, id.hex());
        }
        let id = RouteId::random();
        let route = Route {
            target: tracker.to_owned(),
            key,
            last_query: Mutex::new(None),
            completed_pending: AtomicBool::new(false),
            heard: Mutex::default(),
        };
        routes.insert(id, Arc::new(route));
        format!("http://{}/t/{}", self.addr, id.hex())
    }

    /// The tiers librqbit gets for a torrent, and the trackers left out.
    pub fn plan_tiers(
        &self,
        key: HashKey,
        tiers: &[Vec<String>],
        proxy: bool,
        resolve: &dyn Fn(&str) -> Vec<IpAddr>,
    ) -> (Vec<Vec<String>>, Vec<(String, DropReason)>) {
        let reach = self.reach();
        let mut dropped = Vec::new();
        let planned = tiers
            .iter()
            .map(|tier| {
                tier.iter()
                    .filter_map(|url| match plan(url, &reach, proxy, resolve) {
                        TrackerPlan::Relay(target) => Some(self.route(key, &target)),
                        TrackerPlan::UdpLiteral(literal) => Some(literal),
                        TrackerPlan::Drop(reason) => {
                            dropped.push((url.clone(), reason));
                            None
                        }
                    })
                    .collect::<Vec<_>>()
            })
            .filter(|tier| !tier.is_empty())
            .collect();
        (planned, dropped)
    }

    pub fn forget(&self, key: HashKey) {
        self.routes
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|_, r| r.key != key);
    }

    pub fn set_client(&self, client: HttpClient, reach: Reach) {
        *self.client.write().unwrap_or_else(PoisonError::into_inner) = client;
        *self.reach.write().unwrap_or_else(PoisonError::into_inner) = reach;
    }

    fn reach(&self) -> Reach {
        self.reach.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    pub fn mark_completed(&self, key: HashKey) {
        for route in self.routes_of(key) {
            route.completed_pending.store(true, Ordering::Release);
        }
    }

    fn routes_of(&self, key: HashKey) -> Vec<Arc<Route>> {
        self.routes
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .filter(|r| r.key == key)
            .cloned()
            .collect()
    }

    /// Tells the torrent's HTTP trackers it stopped, repeating its last announce; failures are ignored.
    pub async fn announce_stopped(&self, key: HashKey, timeout: Duration) {
        let sends = self.routes_of(key).into_iter().filter_map(|route| {
            let query = route
                .last_query
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone()?;
            let url = forward_url(
                &route.target,
                &with_event(&query, "stopped"),
                None,
                self.announce_ip().as_deref(),
            );
            Some(async move {
                let _ = tokio::time::timeout(timeout, self.fetch(&url)).await;
            })
        });
        futures_util::future::join_all(sends).await;
    }

    /// The last answer of each tracker of a torrent, by the tracker's address.
    pub fn heard(&self, key: HashKey) -> HashMap<String, Heard> {
        let mut out: HashMap<String, Heard> = HashMap::new();
        for route in self.routes_of(key) {
            let Some(heard) = route.heard.lock().unwrap_or_else(PoisonError::into_inner).clone() else {
                continue;
            };
            if out.get(&route.target).is_none_or(|h| h.at_ms < heard.at_ms) {
                out.insert(route.target.clone(), heard);
            }
        }
        out
    }

    /// Asks the torrent's trackers for their counts without announcing.
    pub async fn refresh_counts(&self, key: HashKey) {
        for (_, tracker, row) in self.scrape(&[key]).await {
            for route in self.routes_of(key).into_iter().filter(|r| r.target == tracker) {
                let mut last = route.heard.lock().unwrap_or_else(PoisonError::into_inner);
                if let Some(heard) = last.as_mut() {
                    heard.seeds = Some(row.complete);
                    heard.leechers = Some(row.incomplete);
                    heard.downloaded = Some(row.downloaded);
                }
            }
        }
    }

    pub fn trackers_of(&self, key: HashKey) -> Vec<String> {
        self.routes_of(key).iter().map(|r| r.target.clone()).collect()
    }

    fn route_of(&self, id: &RouteId) -> Option<Arc<Route>> {
        self.routes
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(id)
            .cloned()
    }

    async fn forward(&self, route: &Route, query: &str) -> Option<(u16, Vec<u8>)> {
        let inject =
            (!has_event(query) && route.completed_pending.swap(false, Ordering::AcqRel)).then_some("event=completed");
        let url = forward_url(&route.target, query, inject, self.announce_ip().as_deref());
        let answer = self.fetch(&url).await;
        let mut heard = heard::read(answer.as_ref(), saganak_engine::now_ms());
        if let Some(ip) = heard.external_ip {
            self.saw_us_as(ip);
        }
        {
            let mut last = route.heard.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(before) = last.take() {
                heard.downloaded = heard.downloaded.or(before.downloaded);
            }
            *last = Some(heard);
        }
        if answer.is_some() {
            let sent = inject.map_or_else(|| query.to_owned(), |e| format!("{query}&{e}"));
            *route.last_query.lock().unwrap_or_else(PoisonError::into_inner) = Some(sent);
        } else if inject.is_some() {
            route.completed_pending.store(true, Ordering::Release);
        }
        answer
    }

    /// Follows at most three redirects by hand, checking every host on the way.
    pub(crate) async fn fetch(&self, url: &str) -> Option<(u16, Vec<u8>)> {
        let client = self.client.read().unwrap_or_else(PoisonError::into_inner).clone();
        let reach = self.reach();
        let mut current = url::Url::parse(url).ok()?;
        for _ in 0..=MAX_REDIRECTS {
            host_allowed(current.host_str()?, &reach).ok()?;
            let request = client.get(current.as_str(), &RequestOptions::default(), None);
            let mut response = client.send(request).await.ok()?;
            let status = response.status();
            if status.is_redirection() {
                let location = response.headers().get("location")?.to_str().ok()?;
                current = current.join(location).ok()?;
                continue;
            }
            let mut body = Vec::new();
            while let Some(chunk) = response.chunk().await.ok()? {
                body.extend_from_slice(&chunk);
                if body.len() > server::MAX_BODY {
                    return None;
                }
            }
            return Some((status.as_u16(), body));
        }
        None
    }
}
