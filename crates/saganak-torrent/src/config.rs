//! What the engine runs with, derived from the settings, and which changes need a restart.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use saganak_domain::settings::Settings;
use saganak_domain::torrent::{Encryption, PeerProtocol};

use crate::blocklist::Ranges;
use crate::meta::ReadLimits;

#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)]
pub struct EngineConfig {
    pub data_dir: PathBuf,
    /// `None` takes no incoming connections.
    pub listen: Option<SocketAddr>,
    pub dht_port: Option<u16>,
    pub protocol: PeerProtocol,
    pub encryption: Encryption,
    pub upnp: bool,
    pub dht: bool,
    pub lsd: bool,
    pub ipv4_only: bool,
    /// The local SOCKS5 proxy peers are reached through.
    pub proxy: Option<String>,
    pub bind_device: Option<BoundDevice>,
    pub blocklist: PathBuf,
    /// Peers in the local network are never connected to.
    pub block_local: bool,
    pub banned: Vec<IpAddr>,
    /// The user's own block list.
    pub filter: Option<Arc<Ranges>>,
    pub peer_limit: u16,
    pub max_checking: u8,
    /// The engine's limit on blocking work at once, adding torrents included; not the runtime's thread count.
    pub blocking_permits: u8,
    /// Told to peers; empty in anonymous mode.
    pub client: String,
    /// Empty for a wholly random id.
    pub peer_id_prefix: String,
    pub workers: usize,
    /// How long the engine stays up with nothing to do.
    pub idle: Duration,
    /// How long the first attempt of a lookup runs.
    pub first_attempt: Duration,
    pub read_limits: ReadLimits,
    pub android: bool,
    pub test: bool,
    /// The app didn't end properly last time, so what is remembered of the files may not hold.
    pub doubted: bool,
}

/// A network device by name, and by the index that tells it from an earlier one of the same name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoundDevice {
    pub name: String,
    pub index: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)]
pub struct NetFacts {
    /// The port kept from an earlier run.
    pub port: Option<u16>,
    pub dht_port: Option<u16>,
    pub bind_device: Option<BoundDevice>,
    pub proxy: Option<String>,
    /// `proxy` leads to a proxy of the user's, so nothing that can't use one runs beside it; otherwise it only
    /// holds connections to `bind_device`.
    pub proxied: bool,
    pub banned: Vec<IpAddr>,
    pub filter: Option<Arc<Ranges>>,
    pub android: bool,
    pub test: bool,
    /// The network is a public one, whose router isn't asked for anything.
    pub no_mapping: bool,
    /// The Windows firewall question was answered, so listening won't pop it up unexpectedly.
    pub firewall_answered: bool,
    /// The app didn't end properly last time.
    pub doubted: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfigChange {
    Unchanged,
    RestartNow,
    WhenIdle,
}

/// `"0.6.0"` → `"-SG0600-"`.
pub fn peer_id_prefix(version: &str) -> String {
    let mut digits: Vec<char> = version
        .split(['.', '-', '+'])
        .take(3)
        .map(|p| {
            p.parse::<u32>()
                .ok()
                .and_then(|n| char::from_digit(n.min(35), 36))
                .unwrap_or('0')
        })
        .map(|c| c.to_ascii_uppercase())
        .collect();
    digits.resize(4, '0');
    format!("-SG{}-", digits.into_iter().collect::<String>())
}

pub fn config_from(s: &Settings, facts: &NetFacts, data_dir: &Path) -> EngineConfig {
    let direct = !facts.proxied;
    let open = direct && !s.torrent_anonymous && !facts.test;
    let incoming =
        direct && s.torrent_incoming && (facts.android || facts.firewall_answered || !cfg!(windows) || facts.test);
    let port = if s.torrent_port != 0 {
        Some(s.torrent_port)
    } else {
        facts.port
    };
    let listen = incoming.then(|| {
        let ip = if facts.test {
            Ipv4Addr::LOCALHOST.into()
        } else if s.torrent_ipv4_only {
            Ipv4Addr::UNSPECIFIED.into()
        } else {
            Ipv6Addr::UNSPECIFIED.into()
        };
        SocketAddr::new(ip, port.unwrap_or(0))
    });
    let workers = if facts.android { 2 } else { 4 };
    let version = env!("CARGO_PKG_VERSION");
    EngineConfig {
        data_dir: data_dir.to_path_buf(),
        listen,
        dht_port: if facts.test { None } else { facts.dht_port },
        protocol: if facts.bind_device.is_some() || !direct {
            PeerProtocol::Tcp
        } else {
            s.torrent_protocol
        },
        encryption: Encryption::default(),
        upnp: s.torrent_upnp && open && listen.is_some() && facts.bind_device.is_none() && !facts.no_mapping,
        dht: s.torrent_dht && open,
        lsd: s.torrent_lsd && open,
        ipv4_only: s.torrent_ipv4_only || facts.test,
        proxy: facts.proxy.clone(),
        bind_device: facts.bind_device.clone(),
        blocklist: data_dir.join("torrent").join("blocklist.p2p"),
        block_local: !s.torrent_lan_peers && !facts.test,
        banned: facts.banned.clone(),
        filter: facts.filter.clone(),
        peer_limit: s.torrent_max_peers_per_torrent.max(1),
        max_checking: s.torrent_max_checking.max(1),
        blocking_permits: match s.torrent_hashing_threads {
            0 => u8::try_from(workers).unwrap_or(2),
            threads => threads.min(16),
        },
        client: if s.torrent_anonymous {
            String::new()
        } else {
            format!("Saganak/{version}")
        },
        peer_id_prefix: if s.torrent_anonymous {
            String::new()
        } else {
            peer_id_prefix(version)
        },
        workers,
        idle: if facts.test {
            Duration::from_millis(200)
        } else if s.torrent_stop_engine_idle {
            Duration::from_secs(60)
        } else {
            Duration::MAX
        },
        first_attempt: if facts.test {
            Duration::from_secs(2)
        } else {
            crate::lookup::FIRST_ATTEMPT
        },
        read_limits: ReadLimits::from_settings(s),
        android: facts.android,
        test: facts.test,
        doubted: facts.doubted,
    }
}

/// Anything that changes what other peers or the network learn about the user needs a restart now; the rest waits
/// until the engine is idle.
pub fn classify(old: &EngineConfig, new: &EngineConfig) -> ConfigChange {
    if old == new {
        return ConfigChange::Unchanged;
    }
    let privacy = old.proxy != new.proxy
        || old.bind_device != new.bind_device
        || old.dht != new.dht
        || old.lsd != new.lsd
        || old.upnp != new.upnp
        || old.listen != new.listen
        || old.protocol != new.protocol
        || old.ipv4_only != new.ipv4_only
        || old.blocklist != new.blocklist
        || old.block_local != new.block_local
        || old.banned != new.banned
        || old.filter != new.filter
        || old.client != new.client
        || old.peer_id_prefix != new.peer_id_prefix;
    if privacy {
        ConfigChange::RestartNow
    } else {
        ConfigChange::WhenIdle
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts() -> NetFacts {
        NetFacts {
            port: Some(30_000),
            dht_port: Some(30_001),
            firewall_answered: true,
            ..NetFacts::default()
        }
    }

    fn tunnel() -> BoundDevice {
        BoundDevice {
            name: "tun0".into(),
            index: 7,
        }
    }

    #[test]
    fn prefixes() {
        assert_eq!(peer_id_prefix("0.6.0"), "-SG0600-");
        assert_eq!(peer_id_prefix("1.12.3-beta"), "-SG1C30-");
    }

    #[test]
    fn configs_from_settings() {
        let dir = Path::new("/data");
        let s = Settings::default();
        let c = config_from(&s, &facts(), dir);
        assert_eq!(c.listen, Some(SocketAddr::new(Ipv6Addr::UNSPECIFIED.into(), 30_000)));
        assert!(c.dht && !c.lsd && !c.upnp && !c.ipv4_only && c.block_local);
        let asks = Settings {
            torrent_upnp: true,
            ..Settings::default()
        };
        assert!(config_from(&asks, &facts(), dir).upnp);
        let public = NetFacts {
            no_mapping: true,
            ..facts()
        };
        assert!(!config_from(&asks, &public, dir).upnp);
        assert_eq!(c.blocklist, dir.join("torrent").join("blocklist.p2p"));
        assert_eq!(c.idle, Duration::from_secs(60));

        let own = Settings {
            torrent_port: 41_000,
            torrent_ipv4_only: true,
            torrent_lsd: true,
            torrent_dht: false,
            torrent_lan_peers: true,
            torrent_hashing_threads: 40,
            ..Settings::default()
        };
        let c = config_from(&own, &facts(), dir);
        assert_eq!(c.listen, Some(SocketAddr::new(Ipv4Addr::UNSPECIFIED.into(), 41_000)));
        assert!(!c.dht && c.lsd && c.ipv4_only && !c.block_local);
        assert_eq!(c.blocking_permits, 16);

        let closed = Settings {
            torrent_incoming: false,
            torrent_upnp: true,
            ..Settings::default()
        };
        let c = config_from(&closed, &facts(), dir);
        assert_eq!(c.listen, None);
        assert!(!c.upnp);

        let unanswered = NetFacts {
            firewall_answered: false,
            ..facts()
        };
        assert_eq!(config_from(&s, &unanswered, dir).listen.is_none(), cfg!(windows));

        let test = NetFacts { test: true, ..facts() };
        let c = config_from(&s, &test, dir);
        assert_eq!(c.listen, Some(SocketAddr::new(Ipv4Addr::LOCALHOST.into(), 30_000)));
        assert!(!c.dht && !c.lsd && !c.upnp);
        assert_eq!(c.idle, Duration::from_millis(200));

        let android = NetFacts {
            android: true,
            firewall_answered: false,
            ..facts()
        };
        let c = config_from(&s, &android, dir);
        assert!(c.listen.is_some());
        assert_eq!((c.workers, c.blocking_permits), (2, 2));
    }

    #[test]
    fn an_anonymous_engine_names_nobody() {
        let s = Settings {
            torrent_anonymous: true,
            torrent_lsd: true,
            torrent_upnp: true,
            ..Settings::default()
        };
        let c = config_from(&s, &facts(), Path::new("/d"));
        assert!(!c.dht && !c.lsd && !c.upnp && c.listen.is_some());
        assert_eq!((c.client.as_str(), c.peer_id_prefix.as_str()), ("", ""));
        let named = config_from(&Settings::default(), &facts(), Path::new("/d"));
        assert_eq!(classify(&named, &c), ConfigChange::RestartNow);
    }

    #[test]
    fn a_bound_engine_speaks_tcp_only() {
        let bound = NetFacts {
            bind_device: Some(tunnel()),
            proxy: Some("socks5h://127.0.0.1:9".into()),
            ..facts()
        };
        let s = Settings {
            torrent_protocol: PeerProtocol::TcpAndUtp,
            ..Settings::default()
        };
        assert_eq!(
            config_from(&s, &facts(), Path::new("/d")).protocol,
            PeerProtocol::TcpAndUtp
        );
        let c = config_from(&s, &bound, Path::new("/d"));
        assert_eq!((c.bind_device.clone(), c.protocol), (Some(tunnel()), PeerProtocol::Tcp));
        assert!(c.listen.is_some() && c.dht && !c.upnp);
        let proxied = NetFacts { proxied: true, ..bound };
        let c = config_from(&s, &proxied, Path::new("/d"));
        assert!(c.listen.is_none() && !c.dht);
        let back = EngineConfig {
            bind_device: Some(BoundDevice { index: 8, ..tunnel() }),
            ..c.clone()
        };
        assert_eq!(classify(&c, &back), ConfigChange::RestartNow);
    }

    #[test]
    fn which_changes_restart() {
        let base = config_from(&Settings::default(), &facts(), Path::new("/d"));
        assert_eq!(classify(&base, &base.clone()), ConfigChange::Unchanged);
        let quiet = EngineConfig {
            peer_limit: 7,
            max_checking: 3,
            ..base.clone()
        };
        assert_eq!(classify(&base, &quiet), ConfigChange::WhenIdle);
        for changed in [
            EngineConfig {
                dht: false,
                ..base.clone()
            },
            EngineConfig {
                lsd: true,
                ..base.clone()
            },
            EngineConfig {
                upnp: true,
                ..base.clone()
            },
            EngineConfig {
                listen: None,
                ..base.clone()
            },
            EngineConfig {
                protocol: PeerProtocol::TcpAndUtp,
                ..base.clone()
            },
            EngineConfig {
                block_local: false,
                ..base.clone()
            },
            EngineConfig {
                banned: vec![Ipv4Addr::new(9, 9, 9, 9).into()],
                ..base.clone()
            },
            EngineConfig {
                filter: Some(Arc::default()),
                ..base.clone()
            },
            EngineConfig {
                ipv4_only: true,
                ..base.clone()
            },
            EngineConfig {
                proxy: Some("socks5://x".into()),
                ..base.clone()
            },
            EngineConfig {
                bind_device: Some(tunnel()),
                ..base.clone()
            },
        ] {
            assert_eq!(classify(&base, &changed), ConfigChange::RestartNow, "{changed:?}");
        }
    }
}
