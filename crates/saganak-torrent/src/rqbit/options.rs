//! The engine's session options, every field set on purpose rather than left to the engine's defaults.

use std::collections::HashSet;
use std::time::Duration;

use librqbit::dht::DhtPersistenceConfig;
use librqbit::storage::BoxStorageFactory;
use librqbit::{
    ConnectionOptions, DhtSessionConfig, ListenerMode, ListenerOptions, PeerConnectionOptions, SessionOptions,
    SessionPersistenceConfig,
};
use saganak_domain::torrent::PeerProtocol;

use crate::config::EngineConfig;

fn peer_id(prefix: &str) -> librqbit::dht::Id20 {
    if prefix.is_empty() {
        let mut id = [0; 20];
        let _ = getrandom::fill(&mut id);
        return librqbit::dht::Id20::new(id);
    }
    let mut fingerprint = [b'-'; 8];
    for (slot, byte) in fingerprint.iter_mut().zip(prefix.bytes()) {
        *slot = byte;
    }
    librqbit_core::peer_id::generate_peer_id(&fingerprint)
}

/// A peer that is being connected to takes one of the `peer_limit` places, and in a crowded swarm most never answer.
/// Long enough for the third try of a system that repeats after one and three seconds; proxies get librqbit's own time.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(4);

pub fn session_options(c: &EngineConfig, factory: BoxStorageFactory) -> SessionOptions {
    let dir = c.data_dir.join("torrent");
    let mode = match c.protocol {
        PeerProtocol::Tcp => ListenerMode::TcpOnly,
        PeerProtocol::Utp => ListenerMode::UtpOnly,
        PeerProtocol::TcpAndUtp => ListenerMode::TcpAndUtp,
    };
    SessionOptions {
        dht: c.dht.then(|| DhtSessionConfig {
            bootstrap_addrs: None,
            port: c.dht_port,
            persistence: Some(DhtPersistenceConfig {
                dump_interval: None,
                config_filename: Some(dir.join("dht.json")),
            }),
        }),
        bind_device_name: c.bind_device.as_ref().map(|d| d.name.clone()),
        disable_trackers: false,
        fastresume: true,
        persistence: Some(SessionPersistenceConfig::Json {
            folder: Some(dir.join("session")),
        }),
        peer_id: Some(peer_id(&c.peer_id_prefix)),
        listen: c.listen.map(|addr| ListenerOptions {
            mode,
            listen_addr: addr,
            enable_upnp_port_forwarding: c.upnp,
            ipv4_only: c.ipv4_only,
            // On a loopback address, as in tests, librqbit would announce a port nobody listens on.
            announce_port: Some(addr.port()).filter(|p| *p != 0),
            ..ListenerOptions::default()
        }),
        connect: Some(ConnectionOptions {
            proxy_url: c.proxy.clone(),
            enable_tcp: c.protocol != PeerProtocol::Utp,
            peer_opts: Some(PeerConnectionOptions {
                connect_timeout: c.proxy.is_none().then_some(CONNECT_TIMEOUT),
                ..PeerConnectionOptions::default()
            }),
        }),
        default_storage_factory: Some(factory),
        cancellation_token: None,
        concurrent_init_limit: Some(usize::from(c.max_checking)),
        runtime_worker_threads: Some(usize::from(c.blocking_permits)),
        root_span: None,
        ratelimits: librqbit::limits::LimitsConfig::default(),
        blocklist_url: url::Url::from_file_path(&c.blocklist).ok().map(String::from),
        allowlist_url: None,
        trackers: HashSet::new(),
        peer_limit: Some(usize::from(c.peer_limit)),
        disable_local_service_discovery: !c.lsd,
        ipv4_only: c.ipv4_only,
        client_name_and_version: Some(c.client.clone()),
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use librqbit::storage::StorageFactoryExt as _;
    use librqbit::storage::filesystem::FilesystemStorageFactory;
    use saganak_domain::settings::Settings;

    use super::*;
    use crate::config::{NetFacts, config_from};

    #[test]
    fn options_keep_everything_under_the_data_folder() {
        let dir = std::env::temp_dir().join("sg-options");
        let facts = NetFacts {
            port: Some(30_000),
            firewall_answered: true,
            ..NetFacts::default()
        };
        let c = config_from(&Settings::default(), &facts, &dir);
        let o = session_options(&c, FilesystemStorageFactory::default().boxed());
        assert!(o.fastresume);
        assert!(o.trackers.is_empty());
        let wait = |o: &SessionOptions| o.connect.as_ref().unwrap().peer_opts.unwrap().connect_timeout;
        assert_eq!(wait(&o), Some(CONNECT_TIMEOUT));
        let proxied = EngineConfig {
            proxy: Some("socks5://127.0.0.1:1080".into()),
            ..c.clone()
        };
        let o_proxied = session_options(&proxied, FilesystemStorageFactory::default().boxed());
        assert_eq!(wait(&o_proxied), None, "a proxy takes its own time");
        let Some(SessionPersistenceConfig::Json { folder: Some(folder) }) = &o.persistence else {
            panic!("json persistence");
        };
        assert!(folder.starts_with(&dir));
        let dht = o.dht.as_ref().unwrap().persistence.as_ref().unwrap();
        assert!(dht.config_filename.as_deref().is_some_and(|p| p.starts_with(&dir)));
        assert!(o.blocklist_url.as_deref().is_some_and(|u| u.starts_with("file://")));
        assert_eq!(o.peer_id.unwrap().0[..4], *b"-SG0");
        assert!(o.disable_local_service_discovery);
        let (one, other) = (peer_id(""), peer_id(""));
        assert!(one.0 != other.0 && !one.0.starts_with(b"-SG"));
        let _ = Path::new("");
    }
}
