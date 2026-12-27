//! Torrents connect to peers directly, so a VPN adapter or proxy set for downloads would be bypassed: they wait
//! instead, unless the user allows direct connections. An HTTP or SOCKS proxy can carry them.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use saganak_domain::download::Status;
use saganak_domain::log::{LogCategory, LogLevel};
use saganak_domain::proxy::{self as domain_proxy, ProxyParts};
use saganak_domain::settings::{ProxyMode, Settings};
use saganak_domain::torrent::{TorrentProxy, WaitReason};
use saganak_net::ProxyChoice;
use saganak_torrent::splitter::{Splitter, Upstream, UpstreamKind};

use crate::run::StopReason;
use crate::service::{Inner, proxy_for};

const NOWHERE: &str = "socks5h://127.0.0.1:1";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GateCaps {
    pub bind: bool,
}

/// What the engine can honour in this build; binding also needs the adapter's device, see [`bind_device`].
pub const CAPS: GateCaps = GateCaps { bind: false };

/// The network device torrents are held to: the one with the address set for downloads, found on Linux only.
pub fn bind_device(s: &Settings) -> Option<String> {
    saganak_net::iface::device_for_address(s.bind_address.trim().parse().ok()?)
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
pub fn privacy_gate(s: &Settings, proxy: ProxyKind, caps: GateCaps) -> Result<GateNote, WaitReason> {
    let note = if proxy == ProxyKind::SystemDetected {
        GateNote::SystemProxyIgnored
    } else {
        GateNote::Clear
    };
    if !s.torrent_allow_direct && !s.bind_address.trim().is_empty() && !caps.bind {
        return Err(WaitReason::BindUnsupported);
    }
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
        WaitReason::ProxyMissing => "log_torrent_proxy_missing",
        _ => "log_torrent_proxy_wait",
    }
}

impl Inner {
    pub(crate) fn torrent_gate(&self) -> Result<GateNote, WaitReason> {
        let settings = self.settings();
        let proxy = effective_proxy(&settings, &proxy_for(&settings, self.platform.as_ref()));
        let caps = GateCaps {
            bind: CAPS.bind || bind_device(&settings).is_some(),
        };
        privacy_gate(&settings, proxy, caps)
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

    /// The address the engine sends everything through while torrents are proxied. Without the splitter it is one
    /// that leads nowhere, so nothing goes out directly.
    pub(super) fn torrent_proxy_address(&self) -> Option<String> {
        if !self.torrents_proxied() {
            return None;
        }
        let parts = ProxyParts::parse(&self.settings().proxy_url);
        let (kind, port) = match parts.kind {
            domain_proxy::ProxyKind::Socks5 => (UpstreamKind::Socks5, 1080),
            domain_proxy::ProxyKind::Socks4 => (UpstreamKind::Socks4, 1080),
            domain_proxy::ProxyKind::Http | domain_proxy::ProxyKind::Https => (UpstreamKind::Http, 8080),
        };
        let upstream = Upstream {
            kind,
            port: parts.port.parse().unwrap_or(port),
            login: (!parts.user.is_empty()).then_some((parts.user, parts.password)),
            host: parts.host.trim_matches(['[', ']']).to_owned(),
        };
        let splitter = self.torrent.splitter.get().or_else(|| {
            let _ = self.torrent.splitter.set(Splitter::start().ok()?);
            self.torrent.splitter.get()
        });
        self.link_relay();
        Some(splitter.map_or_else(|| NOWHERE.to_owned(), |s| s.through(&upstream)))
    }

    /// Tells the splitter where the relay is, whichever of the two came last.
    pub(super) fn link_relay(&self) {
        if let (Some(splitter), Some(relay)) = (self.torrent.splitter.get(), self.torrent.relay.get()) {
            splitter.reach_directly(relay.addr());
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
                Some(WaitReason::BindUnsupported | WaitReason::ProxyUnsupported | WaitReason::ProxyMissing)
            );
            match &gate {
                Err(reason) if d.status.is_running() && !waits => self.gate_hold(d.id, *reason),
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
        let open = GateCaps { bind: true };
        let s = Settings::default();
        assert_eq!(privacy_gate(&s, ProxyKind::None, CAPS), Ok(GateNote::Clear));
        assert_eq!(
            privacy_gate(&s, ProxyKind::SystemDetected, CAPS),
            Ok(GateNote::SystemProxyIgnored)
        );
        assert_eq!(
            privacy_gate(&s, ProxyKind::Tls, open),
            Err(WaitReason::ProxyUnsupported)
        );
        assert_eq!(privacy_gate(&s, ProxyKind::Carrier, CAPS), Ok(GateNote::Clear));
        let bound = Settings {
            bind_address: "10.8.0.2".into(),
            ..Settings::default()
        };
        assert_eq!(
            privacy_gate(&bound, ProxyKind::None, CAPS),
            Err(WaitReason::BindUnsupported)
        );
        assert_eq!(privacy_gate(&bound, ProxyKind::None, open), Ok(GateNote::Clear));
        let direct = Settings {
            torrent_allow_direct: true,
            ..bound
        };
        assert_eq!(privacy_gate(&direct, ProxyKind::Tls, CAPS), Ok(GateNote::Clear));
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
