//! Keeps the torrent port open on the router with NAT-PMP or PCP while the engine listens. `UPnP` is the engine's own.

use std::net::SocketAddr;
use std::sync::{Mutex, Weak};
use std::time::Duration;

use ring::rand::SecureRandom as _;
use saganak_domain::log::{LogCategory, LogLevel};
use saganak_net::natpmp::{self, MapError, Protocol};
use tokio::time::Instant;

use crate::ports::Router;
use crate::service::{DownloadService, Inner, lock};

const LOOK_EVERY: Duration = Duration::from_secs(5);
const LOOK_EVERY_IN_TESTS: Duration = Duration::from_secs(1);
const LIFETIME: Duration = Duration::from_hours(2);
const SHORTEST: Duration = Duration::from_secs(60);
const RETRY: Duration = Duration::from_mins(10);

/// Whether the router was asked to open the torrent port, and what came of it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PortMapping {
    #[default]
    Off,
    Trying,
    Open,
    Failed,
    /// Not asked, because the system calls the network a public one.
    PublicNetwork,
}

#[derive(Default)]
pub(crate) struct Opened {
    state: Mutex<PortMapping>,
    held: tokio::sync::Mutex<Option<Held>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Wanted {
    router: SocketAddr,
    port: u16,
    udp: bool,
}

struct Held {
    wanted: Wanted,
    nonce: [u8; 12],
    protocol: Protocol,
}

impl Held {
    fn mappings(&self) -> impl Iterator<Item = natpmp::PortMapping> {
        mappings(self.wanted, self.nonce)
    }
}

fn mappings(wanted: Wanted, nonce: [u8; 12]) -> impl Iterator<Item = natpmp::PortMapping> {
    [false, true]
        .into_iter()
        .filter(move |udp| !udp || wanted.udp)
        .map(move |udp| natpmp::PortMapping {
            port: wanted.port,
            udp,
            nonce,
        })
}

/// What became of asking: until when it holds, or why it doesn't.
async fn open(wanted: Wanted, nonce: [u8; 12]) -> Result<(Held, Duration), Option<MapError>> {
    let mut shortest = LIFETIME;
    let mut held = Held {
        wanted,
        nonce,
        protocol: Protocol::Pcp,
    };
    for mapping in mappings(wanted, nonce) {
        let granted = match natpmp::map(wanted.router, &mapping, LIFETIME).await {
            Ok(granted) => granted,
            Err(e) => {
                if mapping.udp {
                    close(&held).await;
                }
                return Err(Some(e));
            }
        };
        held.protocol = granted.protocol;
        shortest = shortest.min(granted.lifetime);
        // Peers and trackers are told the port the engine listens on, so another one is of no use.
        if granted.external != wanted.port {
            close(&held).await;
            return Err(None);
        }
    }
    Ok((held, shortest))
}

async fn close(held: &Held) {
    for mapping in held.mappings() {
        natpmp::unmap(held.wanted.router, &mapping, held.protocol).await;
    }
}

pub(super) fn watch_mapping(inner: Weak<Inner>) {
    tokio::spawn(async move {
        let mut last: Option<Wanted> = None;
        let mut again = Instant::now();
        let mut public = None;
        loop {
            let Some(service) = inner.upgrade() else { break };
            let router = service.platform.router();
            if public
                .replace(router.public)
                .is_some_and(|before| before != router.public)
            {
                service.reconfigure_torrents(false);
            }
            let wanted = service.mapping_wanted(router);
            if wanted != last || wanted.is_none() || Instant::now() >= again {
                if wanted != last {
                    service.close_port().await;
                }
                last = wanted;
                again = Instant::now() + service.open_port(wanted, router).await;
            }
            let every = if service.platform.loopback_torrents() {
                LOOK_EVERY_IN_TESTS
            } else {
                LOOK_EVERY
            };
            drop(service);
            tokio::time::sleep(every).await;
        }
    });
}

impl Inner {
    fn mapping_wanted(&self, router: Router) -> Option<Wanted> {
        let settings = self.settings();
        let status = self.torrent.engine()?.status().borrow().clone();
        let port = status.listen.filter(|_| status.running)?.port();
        if !settings.torrent_natpmp
            || settings.torrent_anonymous
            || self.torrent_device().is_some()
            || (router.public && !settings.torrent_map_public_networks)
        {
            return None;
        }
        Some(Wanted {
            router: router.mapper?,
            port,
            udp: status.utp,
        })
    }

    /// Opens or renews the port; how long until it has to be done again.
    async fn open_port(&self, wanted: Option<Wanted>, router: Router) -> Duration {
        let settings = self.settings();
        let Some(wanted) = wanted else {
            let asked = (settings.torrent_natpmp || settings.torrent_upnp)
                && !settings.torrent_anonymous
                && self.torrent_device().is_none();
            let held_back = asked && router.public && !settings.torrent_map_public_networks;
            self.set_mapping(if held_back {
                PortMapping::PublicNetwork
            } else {
                PortMapping::Off
            });
            return RETRY;
        };
        let mut slot = self.torrent.opened.held.lock().await;
        let nonce = slot.as_ref().map_or_else(
            || {
                let mut nonce = [0; 12];
                let _ = ring::rand::SystemRandom::new().fill(&mut nonce);
                nonce
            },
            |held| held.nonce,
        );
        if slot.is_none() {
            self.set_mapping(PortMapping::Trying);
        }
        match open(wanted, nonce).await {
            Ok((held, lifetime)) => {
                *slot = Some(held);
                if self.set_mapping(PortMapping::Open) {
                    self.say_mapping(LogLevel::Info, "log_torrent_port_open", wanted.port, None);
                }
                (lifetime / 2).max(SHORTEST)
            }
            Err(why) => {
                *slot = None;
                if self.set_mapping(PortMapping::Failed) {
                    let detail = why.map(|e| e.to_string());
                    self.say_mapping(
                        LogLevel::Warn,
                        "log_torrent_port_not_open",
                        wanted.port,
                        detail.as_deref(),
                    );
                }
                RETRY
            }
        }
    }

    fn say_mapping(&self, level: LogLevel, key: &str, port: u16, detail: Option<&str>) {
        self.log.say(level, LogCategory::Torrent, None, key, &[&port], detail);
    }

    /// Whether this is news.
    fn set_mapping(&self, now: PortMapping) -> bool {
        std::mem::replace(&mut *lock(&self.torrent.opened.state), now) != now
    }

    pub(super) async fn close_port(&self) {
        let held = self.torrent.opened.held.lock().await.take();
        if let Some(held) = held {
            close(&held).await;
            self.set_mapping(PortMapping::Off);
        }
    }
}

impl DownloadService {
    pub fn port_mapping(&self) -> PortMapping {
        *lock(&self.inner.torrent.opened.state)
    }
}
