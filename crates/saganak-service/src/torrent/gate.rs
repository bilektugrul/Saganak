//! Torrents connect to peers directly, so a VPN adapter or proxy set for downloads would be bypassed: they wait
//! instead, unless the user allows direct connections. An HTTP or SOCKS proxy can carry them.

use std::collections::BTreeSet;
use std::net::IpAddr;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Weak};
use std::time::Duration;

use saganak_domain::download::Status;
use saganak_domain::log::{LogCategory, LogLevel};
use saganak_domain::proxy::{self as domain_proxy, ProxyParts};
use saganak_domain::settings::{ProxyMode, Settings};
use saganak_domain::torrent::{TorrentProxy, WaitReason};
use saganak_net::{ProxyChoice, iface};
use saganak_torrent::command::Command;
use saganak_torrent::config::BoundDevice;
use saganak_torrent::splitter::{Splitter, Upstream, UpstreamKind, Way};

use crate::run::StopReason;
use crate::service::{Inner, proxy_for};

/// How often a chosen adapter and this computer's addresses are looked for.
const ADAPTER_EVERY: Duration = Duration::from_secs(if cfg!(target_os = "android") { 15 } else { 5 });
const NOWHERE: &str = "socks5h://127.0.0.1:1";

/// What the system says about its network devices.
pub struct Devices<'a> {
    /// Connections can be held to a device; not on Android, where the system decides.
    pub can_bind: bool,
    pub named: &'a dyn Fn(&str) -> Option<iface::Device>,
    pub with_address: &'a dyn Fn(IpAddr) -> Option<String>,
}

impl Devices<'static> {
    pub fn of_this_system() -> Self {
        Self {
            can_bind: !cfg!(target_os = "android"),
            named: &iface::named,
            with_address: &iface::device_for_address,
        }
    }
}

/// The network device torrents are held to: the one chosen for them, else the one with the address set for
/// downloads. Allowing direct connections lets them around the second only.
///
/// # Errors
/// They have to be held to one and can't be.
pub fn bound_device(s: &Settings, devices: &Devices<'_>) -> Result<Option<BoundDevice>, WaitReason> {
    let named = |name: &str| {
        (devices.named)(name).map(|d| BoundDevice {
            name: d.id,
            index: d.index,
        })
    };
    if let Some(name) = s
        .torrent_bind_adapter
        .as_deref()
        .map(str::trim)
        .filter(|n| !n.is_empty())
    {
        if !devices.can_bind {
            return Err(WaitReason::BindUnsupported);
        }
        return named(name).map(Some).ok_or(WaitReason::AdapterGone);
    }
    let address = s.bind_address.trim();
    if address.is_empty() {
        return Ok(None);
    }
    let holder = address
        .parse()
        .ok()
        .filter(|_| devices.can_bind)
        .and_then(devices.with_address);
    match holder.as_deref().and_then(named) {
        Some(device) => Ok(Some(device)),
        None if s.torrent_allow_direct => Ok(None),
        None => Err(WaitReason::BindUnsupported),
    }
}

/// What torrents go out through, as far as the system decides it.
struct Network {
    /// Only when an adapter is chosen for torrents.
    chosen: Option<Result<Option<BoundDevice>, WaitReason>>,
    held: bool,
    addresses: BTreeSet<IpAddr>,
}

fn look_at_network(s: &Settings) -> Network {
    let devices = Devices::of_this_system();
    let bound = bound_device(s, &devices);
    let chosen = (devices.can_bind && s.torrent_bind_adapter.is_some()).then(|| bound.clone());
    let device = bound.ok().flatten();
    let ours = |d: &iface::Device| device.as_ref().map_or(d.up, |b| b.index == d.index);
    Network {
        chosen,
        held: device.is_some(),
        addresses: iface::list()
            .into_iter()
            .filter(ours)
            .flat_map(|d| d.addresses)
            .filter(|ip| !iface::is_link_local(*ip))
            .collect(),
    }
}

/// Whether sockets have to be opened anew: an address came, or one of the device they are held to went. Those IPv6
/// makes up for a day come and go, so elsewhere one that only went doesn't matter.
fn sockets_stale(before: &BTreeSet<IpAddr>, now: &BTreeSet<IpAddr>, held: bool) -> bool {
    !now.is_subset(before) || (held && !before.is_subset(now))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProxyKind {
    None,
    /// It can carry connections to peers.
    Carrier,
    /// It is itself reached over TLS, which the splitter doesn't speak.
    Tls,
    SystemDetected,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GateNote {
    Clear,
    SystemProxyIgnored,
}

pub fn effective_proxy(s: &Settings, choice: &ProxyChoice) -> ProxyKind {
    let by_scheme = |url: &str| {
        if ProxyParts::parse(url).kind == domain_proxy::ProxyKind::Https {
            ProxyKind::Tls
        } else {
            ProxyKind::Carrier
        }
    };
    match choice {
        ProxyChoice::Direct | ProxyChoice::System => ProxyKind::None,
        ProxyChoice::Fixed(url) => by_scheme(url),
        ProxyChoice::Lookup(_) if s.proxy_mode == ProxyMode::Manual => by_scheme(&s.proxy_url),
        ProxyChoice::Lookup(_) => ProxyKind::SystemDetected,
    }
}

/// # Errors
/// Why the torrent has to wait.
pub fn privacy_gate(s: &Settings, proxy: ProxyKind, devices: &Devices<'_>) -> Result<GateNote, WaitReason> {
    let note = if proxy == ProxyKind::SystemDetected {
        GateNote::SystemProxyIgnored
    } else {
        GateNote::Clear
    };
    bound_device(s, devices)?;
    peers_use_proxy(s, proxy).map(|_| note)
}

/// Whether peers are reached through the user's proxy.
///
/// # Errors
/// The proxy asked for can't carry them.
pub fn peers_use_proxy(s: &Settings, proxy: ProxyKind) -> Result<bool, WaitReason> {
    if matches!(s.torrent_proxy, TorrentProxy::Never | TorrentProxy::TrackersOnly) {
        return Ok(false);
    }
    let required = s.torrent_proxy == TorrentProxy::Required;
    match proxy {
        ProxyKind::Carrier => Ok(true),
        ProxyKind::None | ProxyKind::SystemDetected if required => Err(WaitReason::ProxyMissing),
        ProxyKind::None | ProxyKind::SystemDetected => Ok(false),
        ProxyKind::Tls if s.torrent_allow_direct && !required => Ok(false),
        ProxyKind::Tls => Err(WaitReason::ProxyUnsupported),
    }
}

/// The text saying why torrents wait.
pub const fn wait_key(reason: WaitReason) -> &'static str {
    match reason {
        WaitReason::BindUnsupported => "log_torrent_bind_wait",
        WaitReason::AdapterGone => "log_torrent_adapter_gone",
        WaitReason::ProxyMissing => "log_torrent_proxy_missing",
        _ => "log_torrent_proxy_wait",
    }
}

impl Inner {
    pub(crate) fn torrent_gate(&self) -> Result<GateNote, WaitReason> {
        let settings = self.settings();
        let proxy = effective_proxy(&settings, &proxy_for(&settings, self.platform.as_ref()));
        privacy_gate(&settings, proxy, &Devices::of_this_system())
    }

    pub(super) fn torrent_device(&self) -> Option<BoundDevice> {
        bound_device(&self.settings(), &Devices::of_this_system())
            .ok()
            .flatten()
    }

    /// Holds torrents while the adapter chosen for them is gone, and has the engine listen anew when it is back or
    /// this computer has another address.
    pub(crate) fn watch_torrent_adapter(self: &Arc<Self>) {
        let weak: Weak<Self> = Arc::downgrade(self);
        tokio::spawn(async move {
            let mut chosen = None;
            let mut addresses: Option<BTreeSet<IpAddr>> = None;
            while let Some(settings) = weak.upgrade().map(|inner| inner.settings()) {
                let look = tokio::task::spawn_blocking(move || look_at_network(&settings));
                let (Ok(now), Some(inner)) = (look.await, weak.upgrade()) else {
                    break;
                };
                let stale = addresses.is_some_and(|before| sockets_stale(&before, &now.addresses, now.held));
                if now.chosen != chosen && now.chosen.is_some() {
                    inner.recheck_torrent_gate();
                    inner.reconfigure_torrents(true);
                } else if stale && let Some(engine) = inner.torrent.engine() {
                    engine.send(Command::ReopenSockets).await;
                }
                chosen = now.chosen;
                addresses = Some(now.addresses);
                drop(inner);
                tokio::time::sleep(ADAPTER_EVERY).await;
            }
        });
    }

    pub(crate) fn torrents_proxied(&self) -> bool {
        let settings = self.settings();
        let proxy = effective_proxy(&settings, &proxy_for(&settings, self.platform.as_ref()));
        peers_use_proxy(&settings, proxy) == Ok(true)
    }

    /// UDP can't go through the proxy, so while trackers are asked through it those over UDP aren't asked at all.
    pub(crate) fn udp_trackers_left_out(&self) -> bool {
        let settings = self.settings();
        let proxy = effective_proxy(&settings, &proxy_for(&settings, self.platform.as_ref()));
        let trackers_only = settings.torrent_proxy == TorrentProxy::TrackersOnly
            && matches!(proxy, ProxyKind::Carrier | ProxyKind::Tls);
        trackers_only || peers_use_proxy(&settings, proxy) == Ok(true)
    }

    /// The proxy the engine reaches peers through. Held to a device it goes through the splitter, and without that
    /// through an address that leads nowhere, so nothing goes out directly.
    pub(super) fn torrent_proxy_address(&self) -> Option<String> {
        if !self.torrents_proxied() {
            return None;
        }
        let Some(device) = self.torrent_device() else {
            let mut parts = ProxyParts::parse(&self.settings().proxy_url);
            parts.port = self.torrent_upstream().port.to_string();
            return Some(parts.connect_address(true));
        };
        let splitter = self.torrent.splitter.get().or_else(|| {
            let _ = self.torrent.splitter.set(Splitter::start().ok()?);
            self.torrent.splitter.get()
        });
        let way = Way {
            proxy: Some(self.torrent_upstream()),
            device: Some(device.name),
        };
        Some(splitter.map_or_else(|| NOWHERE.to_owned(), |s| s.through(&way)))
    }

    /// What trackers are asked through on Windows, whose HTTP client can't hold its connections to `device` itself.
    pub(super) fn held_tracker_proxy(&self, device: String) -> String {
        let settings = self.settings();
        let proxy = effective_proxy(&settings, &proxy_for(&settings, self.platform.as_ref()));
        let proxied = self.udp_trackers_left_out();
        let splitter = self.torrent.tracker_splitter.get().or_else(|| {
            let _ = self.torrent.tracker_splitter.set(Splitter::start().ok()?);
            self.torrent.tracker_splitter.get()
        });
        let Some(splitter) = splitter.filter(|_| !(proxied && proxy == ProxyKind::Tls)) else {
            return NOWHERE.to_owned();
        };
        let through = splitter.through(&Way {
            proxy: proxied.then(|| self.torrent_upstream()),
            device: Some(device),
        });
        if proxied { through } else { splitter.plainly() }
    }

    fn torrent_upstream(&self) -> Upstream {
        let parts = ProxyParts::parse(&self.settings().proxy_url);
        let (kind, port) = match parts.kind {
            domain_proxy::ProxyKind::Socks5 => (UpstreamKind::Socks5, 1080),
            domain_proxy::ProxyKind::Socks4 => (UpstreamKind::Socks4, 1080),
            domain_proxy::ProxyKind::Http | domain_proxy::ProxyKind::Https => (UpstreamKind::Http, 8080),
        };
        Upstream {
            kind,
            port: parts.port.parse().unwrap_or(port),
            login: (!parts.user.is_empty()).then_some((parts.user, parts.password)),
            host: parts.host.trim_matches(['[', ']']).to_owned(),
        }
    }

    /// Passes the gate or keeps the torrent waiting for the network with the reason.
    pub(crate) fn pass_torrent_gate(&self, d: &saganak_domain::download::Download) -> bool {
        match self.torrent_gate() {
            Ok(note) => {
                if note == GateNote::SystemProxyIgnored && !self.torrent.proxy_noted.swap(true, Ordering::Relaxed) {
                    self.log.say(
                        LogLevel::Info,
                        LogCategory::Network,
                        Some(d),
                        "log_torrent_system_proxy",
                        &[],
                        None,
                    );
                }
                true
            }
            Err(reason) => {
                self.gate_hold(d.id, reason);
                false
            }
        }
    }

    fn gate_hold(&self, id: saganak_domain::download::DownloadId, reason: WaitReason) {
        let held = self.repo.update(id, |d| {
            d.status = Status::WaitingNetwork;
            if let Some(t) = d.torrent.as_mut() {
                t.wait = Some(reason);
            }
        });
        if let Some(run) = self.running(id) {
            run.stop(StopReason::Discard);
        }
        if let Some(d) = held {
            self.log.say(
                LogLevel::Warn,
                LogCategory::Network,
                Some(&d),
                wait_key(reason),
                &[],
                None,
            );
        }
    }

    /// After a settings change: running torrents behind a closed gate stop at once; waiting ones go on if it opened.
    pub(crate) fn recheck_torrent_gate(self: &Arc<Self>) {
        self.seed_tick();
        let gate = self.torrent_gate();
        let mut released = false;
        for d in self.repo.all().into_iter().filter(|d| d.torrent.is_some()) {
            let waits = matches!(
                d.torrent.as_ref().and_then(|t| t.wait),
                Some(
                    WaitReason::BindUnsupported
                        | WaitReason::AdapterGone
                        | WaitReason::ProxyUnsupported
                        | WaitReason::ProxyMissing
                )
            );
            match &gate {
                Err(reason) if d.status.is_running() && d.status != Status::Moving && !waits => {
                    self.gate_hold(d.id, *reason);
                }
                Err(reason) if waits => {
                    self.repo.update(d.id, |d| {
                        if let Some(t) = d.torrent.as_mut() {
                            t.wait = Some(*reason);
                        }
                    });
                }
                Ok(_) if waits && d.status == Status::WaitingNetwork => {
                    self.repo.update(d.id, |d| {
                        d.status = Status::Queued;
                        if let Some(t) = d.torrent.as_mut() {
                            t.wait = None;
                        }
                    });
                    released = true;
                }
                _ => {}
            }
        }
        if released {
            self.pump();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_gate_holds_torrents_behind_an_adapter_or_proxy() {
        let closed = Devices {
            can_bind: false,
            named: &|_| None,
            with_address: &|_| None,
        };
        let open = Devices {
            can_bind: true,
            named: &|name| {
                (name == "WireGuard").then(|| iface::Device {
                    id: "{4B5C}".into(),
                    name: name.to_owned(),
                    index: 4,
                    up: true,
                    loopback: false,
                    addresses: Vec::new(),
                })
            },
            with_address: &|ip| (ip.to_string() == "10.8.0.2").then(|| "WireGuard".to_owned()),
        };
        let s = Settings::default();
        assert_eq!(privacy_gate(&s, ProxyKind::None, &closed), Ok(GateNote::Clear));
        assert_eq!(
            privacy_gate(&s, ProxyKind::SystemDetected, &closed),
            Ok(GateNote::SystemProxyIgnored)
        );
        assert_eq!(
            privacy_gate(&s, ProxyKind::Tls, &open),
            Err(WaitReason::ProxyUnsupported)
        );
        assert_eq!(privacy_gate(&s, ProxyKind::Carrier, &closed), Ok(GateNote::Clear));
        let bound = Settings {
            bind_address: "10.8.0.2".into(),
            ..Settings::default()
        };
        assert_eq!(
            privacy_gate(&bound, ProxyKind::None, &closed),
            Err(WaitReason::BindUnsupported)
        );
        assert_eq!(privacy_gate(&bound, ProxyKind::None, &open), Ok(GateNote::Clear));
        let tunnel = BoundDevice {
            name: "{4B5C}".into(),
            index: 4,
        };
        assert_eq!(bound_device(&bound, &open), Ok(Some(tunnel.clone())));
        for direct in [false, true] {
            let chosen = |name: &str| Settings {
                torrent_bind_adapter: Some(name.into()),
                torrent_allow_direct: direct,
                ..Settings::default()
            };
            assert_eq!(bound_device(&chosen("WireGuard"), &open), Ok(Some(tunnel.clone())));
            assert_eq!(bound_device(&chosen("wg0"), &open), Err(WaitReason::AdapterGone));
            assert_eq!(
                bound_device(&chosen("WireGuard"), &closed),
                Err(WaitReason::BindUnsupported),
                "allowing direct connections doesn't leave an adapter chosen for torrents"
            );
        }
        let direct = Settings {
            torrent_allow_direct: true,
            ..bound
        };
        assert_eq!(privacy_gate(&direct, ProxyKind::Tls, &closed), Ok(GateNote::Clear));
    }

    #[test]
    fn sockets_follow_the_addresses() {
        let set = |ips: &[&str]| ips.iter().map(|ip| ip.parse().unwrap()).collect::<BTreeSet<IpAddr>>();
        let (one, two, other) = (
            set(&["10.0.0.5"]),
            set(&["10.0.0.5", "2001:db8::5"]),
            set(&["10.0.0.6"]),
        );
        for (before, now, held, expected) in [
            (&one, &one, true, false),
            (&one, &two, false, true),
            (&two, &one, false, false),
            (&two, &one, true, true),
            (&one, &other, false, true),
        ] {
            assert_eq!(sockets_stale(before, now, held), expected, "{before:?} {now:?} {held}");
        }
    }

    #[test]
    fn peers_use_the_proxy_as_chosen() {
        use ProxyKind::{Carrier, None, SystemDetected, Tls};
        use WaitReason::{ProxyMissing, ProxyUnsupported};
        let table = [
            (TorrentProxy::IfSocks, Carrier, Ok(true)),
            (TorrentProxy::IfSocks, None, Ok(false)),
            (TorrentProxy::IfSocks, SystemDetected, Ok(false)),
            (TorrentProxy::IfSocks, Tls, Err(ProxyUnsupported)),
            (TorrentProxy::Required, Carrier, Ok(true)),
            (TorrentProxy::Required, None, Err(ProxyMissing)),
            (TorrentProxy::Required, SystemDetected, Err(ProxyMissing)),
            (TorrentProxy::Required, Tls, Err(ProxyUnsupported)),
            (TorrentProxy::TrackersOnly, Carrier, Ok(false)),
            (TorrentProxy::Never, Tls, Ok(false)),
        ];
        for (choice, proxy, expected) in table {
            let mut s = Settings {
                torrent_proxy: choice,
                ..Settings::default()
            };
            assert_eq!(peers_use_proxy(&s, proxy), expected, "{choice:?} {proxy:?}");
            s.torrent_allow_direct = true;
            if choice == TorrentProxy::Required || proxy == Carrier {
                assert_eq!(
                    peers_use_proxy(&s, proxy),
                    expected,
                    "allowing direct ones doesn't leave a proxy"
                );
            } else {
                assert_eq!(peers_use_proxy(&s, proxy), Ok(false));
            }
        }
    }

    #[test]
    fn the_proxy_kind_comes_from_the_choice_and_settings() {
        let s = Settings::default();
        assert_eq!(effective_proxy(&s, &ProxyChoice::Direct), ProxyKind::None);
        assert_eq!(
            effective_proxy(&s, &ProxyChoice::Fixed("https://h:1".into())),
            ProxyKind::Tls
        );
        for url in [
            "http://h:1",
            "socks4://h:1",
            "socks4a://h:1",
            "socks5://h:1",
            "socks5h://h:1",
        ] {
            assert_eq!(
                effective_proxy(&s, &ProxyChoice::Fixed(url.into())),
                ProxyKind::Carrier,
                "{url}"
            );
        }
        let lookup = ProxyChoice::Lookup(Arc::new(|_: &str| None));
        assert_eq!(effective_proxy(&s, &lookup), ProxyKind::SystemDetected);
        let manual = Settings {
            proxy_mode: ProxyMode::Manual,
            proxy_url: "socks5://h:1".into(),
            ..Settings::default()
        };
        assert_eq!(effective_proxy(&manual, &lookup), ProxyKind::Carrier);
    }
}
