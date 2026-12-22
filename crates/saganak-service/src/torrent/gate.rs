//! Torrents connect to peers directly, so a VPN adapter or proxy set for downloads would be bypassed: they wait
//! instead, unless the user allows direct connections.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use saganak_domain::download::Status;
use saganak_domain::log::{LogCategory, LogLevel};
use saganak_domain::settings::{ProxyMode, Settings};
use saganak_domain::torrent::WaitReason;
use saganak_net::ProxyChoice;

use crate::run::StopReason;
use crate::service::{Inner, proxy_for};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GateCaps {
    pub bind: bool,
    pub socks5: bool,
}

/// What the engine can honour in this build; binding also needs the adapter's device, see [`bind_device`].
pub const CAPS: GateCaps = GateCaps {
    bind: false,
    socks5: false,
};

/// The network device torrents are held to: the one with the address set for downloads, found on Linux only.
pub fn bind_device(s: &Settings) -> Option<String> {
    saganak_net::iface::device_for_address(s.bind_address.trim().parse().ok()?)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProxyKind {
    None,
    Socks5,
    Http,
    SystemDetected,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GateNote {
    Clear,
    SystemProxyIgnored,
}

pub fn effective_proxy(s: &Settings, choice: &ProxyChoice) -> ProxyKind {
    let by_scheme = |url: &str| {
        if url.trim().to_ascii_lowercase().starts_with("socks5") {
            ProxyKind::Socks5
        } else {
            ProxyKind::Http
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
    if s.torrent_allow_direct {
        return Ok(note);
    }
    if !s.bind_address.trim().is_empty() && !caps.bind {
        return Err(WaitReason::BindUnsupported);
    }
    match proxy {
        ProxyKind::Socks5 if caps.socks5 => Ok(note),
        ProxyKind::Socks5 | ProxyKind::Http => Err(WaitReason::ProxyUnsupported),
        ProxyKind::None | ProxyKind::SystemDetected => Ok(note),
    }
}

/// The text saying why torrents wait.
pub const fn wait_key(reason: WaitReason) -> &'static str {
    if matches!(reason, WaitReason::BindUnsupported) {
        "log_torrent_bind_wait"
    } else {
        "log_torrent_proxy_wait"
    }
}

impl Inner {
    pub(crate) fn torrent_gate(&self) -> Result<GateNote, WaitReason> {
        let settings = self.settings();
        let proxy = effective_proxy(&settings, &proxy_for(&settings, self.platform.as_ref()));
        let caps = GateCaps {
            bind: CAPS.bind || bind_device(&settings).is_some(),
            ..CAPS
        };
        privacy_gate(&settings, proxy, caps)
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
                Some(WaitReason::BindUnsupported | WaitReason::ProxyUnsupported)
            );
            match &gate {
                Err(reason) if d.status.is_running() && !waits => self.gate_hold(d.id, *reason),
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
        let open = GateCaps {
            bind: true,
            socks5: true,
        };
        let s = Settings::default();
        assert_eq!(privacy_gate(&s, ProxyKind::None, CAPS), Ok(GateNote::Clear));
        assert_eq!(
            privacy_gate(&s, ProxyKind::SystemDetected, CAPS),
            Ok(GateNote::SystemProxyIgnored)
        );
        assert_eq!(
            privacy_gate(&s, ProxyKind::Http, open),
            Err(WaitReason::ProxyUnsupported)
        );
        assert_eq!(
            privacy_gate(&s, ProxyKind::Socks5, CAPS),
            Err(WaitReason::ProxyUnsupported)
        );
        assert_eq!(privacy_gate(&s, ProxyKind::Socks5, open), Ok(GateNote::Clear));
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
        assert_eq!(privacy_gate(&direct, ProxyKind::Http, CAPS), Ok(GateNote::Clear));
    }

    #[test]
    fn the_proxy_kind_comes_from_the_choice_and_settings() {
        let s = Settings::default();
        assert_eq!(effective_proxy(&s, &ProxyChoice::Direct), ProxyKind::None);
        assert_eq!(
            effective_proxy(&s, &ProxyChoice::Fixed("socks5://h:1".into())),
            ProxyKind::Socks5
        );
        assert_eq!(
            effective_proxy(&s, &ProxyChoice::Fixed("http://h:1".into())),
            ProxyKind::Http
        );
        let lookup = ProxyChoice::Lookup(Arc::new(|_: &str| None));
        assert_eq!(effective_proxy(&s, &lookup), ProxyKind::SystemDetected);
        let manual = Settings {
            proxy_mode: ProxyMode::Manual,
            proxy_url: "socks5://h:1".into(),
            ..Settings::default()
        };
        assert_eq!(effective_proxy(&manual, &lookup), ProxyKind::Socks5);
    }
}
