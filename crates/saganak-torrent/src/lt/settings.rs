//! What libtorrent is told: every setting that matters, by the name libtorrent has for it.

use std::net::IpAddr;
use std::time::Duration;

use saganak_domain::proxy::{ProxyKind, ProxyParts};
use saganak_domain::torrent::{Encryption, PeerProtocol};
use saganak_lt::{LtBool, LtInt, LtRange, LtSettings, LtText};

use crate::blocklist;
use crate::config::EngineConfig;
use crate::limits::LOWEST_LIMIT;

const ALERTS: i32 = ERRORS | PORT_MAPPING | STORAGE | STATUS | IP_BLOCK | FILE_PROGRESS | PIECE_PROGRESS;
const ERRORS: i32 = 1;
const PORT_MAPPING: i32 = 1 << 2;
const STORAGE: i32 = 1 << 3;
const STATUS: i32 = 1 << 6;
const IP_BLOCK: i32 = 1 << 8;
const FILE_PROGRESS: i32 = 1 << 21;
const PIECE_PROGRESS: i32 = 1 << 22;

const BOOTSTRAP: &str = "dht.libtorrent.org:25401,router.bittorrent.com:6881,dht.transmissionbt.com:6881,\
                         router.utorrent.com:6881";
/// What one peer should get at least when uploading is limited.
const SLOT: u64 = 12 * 1024;

/// How long a torrent that starts is helped to find its first peers.
pub(crate) const HURRY: Duration = Duration::from_secs(10);

/// Places for addresses that are only being tried; most of a crowded swarm's never answer.
pub(crate) const fn half_open_room(android: bool) -> i32 {
    if android { 60 } else { 150 }
}

/// The places a torrent for so many peers starts with. A small limit gets fewer more, as peers over it are thrown out.
pub(crate) const fn with_tries(peers: i32, android: bool) -> i32 {
    let (room, twice) = (half_open_room(android), 2 * peers);
    peers + if twice < room { twice } else { room }
}

/// What may wait to be written before peers are asked to wait.
pub(crate) const fn most_queued(android: bool) -> i32 {
    if android { 16 << 20 } else { 64 << 20 }
}

/// 0 is no limit; a lower one than a block would let nothing through.
pub(crate) fn limit(bytes_per_second: u64) -> i32 {
    if bytes_per_second == 0 {
        0
    } else {
        i32::try_from(bytes_per_second.max(LOWEST_LIMIT)).unwrap_or(i32::MAX)
    }
}

/// libtorrent takes it as text, so the random part is letters and digits.
pub(crate) fn peer_id(prefix: &str) -> [u8; 20] {
    const SIGNS: &[u8; 62] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
    let mut id = [0; 20];
    let _ = getrandom::fill(&mut id);
    for byte in &mut id {
        *byte = SIGNS[usize::from(*byte) % SIGNS.len()];
    }
    for (slot, byte) in id.iter_mut().zip(prefix.bytes()) {
        *slot = byte;
    }
    id
}

pub(crate) fn blocked(c: &EngineConfig) -> Vec<LtRange> {
    let bits = |ip: IpAddr| match ip {
        IpAddr::V4(a) => {
            let mut bits = [0; 16];
            bits[..4].copy_from_slice(&a.octets());
            bits
        }
        IpAddr::V6(a) => a.octets(),
    };
    blocklist::build(c.block_local, &c.banned, c.filter.as_deref())
        .each()
        .map(|(first, last)| LtRange {
            first: bits(first),
            last: bits(last),
            v6: first.is_ipv6(),
        })
        .collect()
}

#[derive(Default)]
struct Pack(LtSettings);

impl Pack {
    fn int(&mut self, name: &str, value: i32) {
        self.0.ints.push(LtInt {
            name: name.into(),
            value,
        });
    }

    fn on(&mut self, name: &str, value: bool) {
        self.0.bools.push(LtBool {
            name: name.into(),
            value,
        });
    }

    fn text(&mut self, name: &str, value: impl Into<String>) {
        self.0.texts.push(LtText {
            name: name.into(),
            value: value.into(),
        });
    }
}

fn incoming_tcp(c: &EngineConfig) -> bool {
    c.listen.is_some() && c.protocol != PeerProtocol::Utp
}

/// The interfaces to listen on; without incoming connections they still carry the DHT and outgoing `µTP`.
fn interfaces(c: &EngineConfig) -> String {
    let port = c.listen.map_or(0, |a| a.port());
    match (&c.proxy, &c.bind_device, c.listen) {
        (Some(_), ..) => "0.0.0.0:0".into(),
        (None, Some(device), _) => format!("{}:{port}", device.name),
        (None, None, Some(addr)) if addr.ip().is_loopback() => addr.to_string(),
        (None, None, None) if c.test => "127.0.0.1:0".into(),
        _ if c.ipv4_only => format!("0.0.0.0:{port}"),
        _ => format!("0.0.0.0:{port},[::]:{port}"),
    }
}

/// libtorrent's numbers: SOCKS4 1, SOCKS5 2 and with a password 3, HTTP 4 and with a password 5.
fn proxy(c: &EngineConfig, pack: &mut Pack) {
    let parts = ProxyParts::parse(c.proxy.as_deref().unwrap_or_default());
    let named = i32::from(!parts.user.is_empty());
    let kind = match parts.kind {
        _ if c.proxy.is_none() => 0,
        ProxyKind::Socks4 => 1,
        ProxyKind::Socks5 => 2 + named,
        ProxyKind::Http | ProxyKind::Https => 4 + named,
    };
    pack.int("proxy_type", kind);
    pack.int("proxy_port", parts.port.parse::<u16>().unwrap_or(1080).into());
    pack.text("proxy_hostname", parts.host.trim_matches(['[', ']']));
    pack.text("proxy_username", parts.user);
    pack.text("proxy_password", parts.password);
    for name in ["proxy_hostnames", "proxy_peer_connections", "proxy_tracker_connections"] {
        pack.on(name, true);
    }
}

/// The session's own speed limits, which change more often than the rest.
fn speed(c: &EngineConfig, (down, up): (u64, u64), pack: &mut Pack) {
    let most = if c.android { 4 } else { 8 };
    let slots = if up == 0 { most } else { (up / SLOT).clamp(2, most) };
    pack.int("download_rate_limit", limit(down));
    pack.int("upload_rate_limit", limit(up));
    pack.int("unchoke_slots_limit", i32::try_from(slots).unwrap_or(4));
}

pub(crate) fn speed_limits(c: &EngineConfig, limits: (u64, u64)) -> LtSettings {
    let mut pack = Pack::default();
    speed(c, limits, &mut pack);
    pack.0
}

const fn goes_over_utp(c: &EngineConfig) -> bool {
    !matches!(c.protocol, PeerProtocol::Tcp) && c.proxy.is_none()
}

/// How new connections are made. In a hurry many addresses are tried at once and only over TCP, which most peers
/// answer sooner; those that didn't get their try over `µTP` afterwards.
pub(crate) fn dialling(c: &EngineConfig, hurry: bool) -> LtSettings {
    let mut pack = Pack::default();
    let speed = match (hurry, c.android) {
        (true, false) => 200,
        (true, true) => 80,
        (false, false) => 30,
        (false, true) => 15,
    };
    pack.int("connection_speed", speed);
    let only_tcp = hurry && c.protocol == PeerProtocol::TcpAndUtp;
    pack.on("enable_outgoing_utp", goes_over_utp(c) && !only_tcp);
    pack.0
}

fn sizes(c: &EngineConfig, pack: &mut Pack) {
    let by_device = |desktop: i32, android: i32| if c.android { android } else { desktop };
    pack.int("connections_limit", by_device(500, 200) + half_open_room(c.android));
    pack.int("peer_connect_timeout", if c.proxy.is_some() { 15 } else { 4 });
    // Most addresses of a swarm don't answer over µTP, and TCP has its turn only after that.
    pack.int("utp_connect_timeout", by_device(1000, 1500));
    pack.int("utp_syn_resends", 1);
    // With 3, three losses of one packet in a row end a µTP connection, and the other side isn't told.
    pack.int("utp_num_resends", 4);
    pack.int("min_reconnect_time", 30);
    pack.int("torrent_connect_boost", by_device(60, 30));
    pack.int("choking_algorithm", 0);
    pack.int("request_queue_time", 3);
    pack.int("max_out_request_queue", by_device(1500, 500));
    pack.int("max_queued_disk_bytes", most_queued(c.android));
    pack.int("hashing_threads", c.blocking_permits.into());
    pack.int("checking_mem_usage", by_device(1024, 256));
    pack.int("alert_queue_size", by_device(10_000, 4_000));
    pack.int("alert_mask", ALERTS);
    for name in [
        "active_downloads",
        "active_seeds",
        "active_checking",
        "active_dht_limit",
        "active_tracker_limit",
        "active_lsd_limit",
        "active_limit",
    ] {
        pack.int(name, -1);
    }
    pack.int("max_retry_port_bind", 0);
    pack.int("mixed_mode_algorithm", 1);
    pack.int("dht_upload_rate_limit", 8000);
    pack.int("max_piece_count", 2 << 20);
    pack.int("max_peerlist_size", by_device(3000, 1000));
    let most = |wanted: usize, most: usize| i32::try_from(wanted.min(most)).unwrap_or(i32::MAX);
    pack.int("max_metadata_size", most(c.read_limits.max_bytes, 30 << 20));
    let tokens = usize::try_from(c.read_limits.max_tokens).unwrap_or(usize::MAX);
    pack.int("metadata_token_limit", most(tokens, 2_500_000));
}

pub(crate) fn settings(c: &EngineConfig, limits: (u64, u64), peer_id: &[u8; 20]) -> LtSettings {
    let mut pack = Pack::default();
    pack.text("user_agent", c.client.clone());
    pack.text("handshake_client_version", c.client.clone());
    pack.text("peer_fingerprint", String::from_utf8_lossy(peer_id));
    pack.text("listen_interfaces", interfaces(c));
    let device = c.bind_device.as_ref().filter(|_| c.proxy.is_none());
    pack.text("outgoing_interfaces", device.map_or("", |d| &d.name));
    pack.text("dht_bootstrap_nodes", BOOTSTRAP);

    sizes(c, &mut pack);
    speed(c, limits, &mut pack);
    proxy(c, &mut pack);

    let direct = c.proxy.is_none();
    pack.on("enable_dht", c.dht && direct);
    pack.on("enable_lsd", c.lsd && direct && c.bind_device.is_none());
    pack.on("enable_upnp", c.upnp);
    pack.on("enable_outgoing_tcp", c.protocol != PeerProtocol::Utp);
    pack.on("enable_incoming_tcp", incoming_tcp(c));
    pack.on("enable_incoming_utp", goes_over_utp(c) && c.listen.is_some());
    pack.on("allow_multiple_connections_per_ip", c.test);
    for name in [
        "upnp_ignore_nonrouters",
        "no_connect_privileged_ports",
        "ssrf_mitigation",
        "close_redundant_connections",
        "validate_https_trackers",
    ] {
        pack.on(name, true);
    }
    for name in [
        "enable_natpmp",
        "enable_ip_notifier",
        "auto_sequential",
        "announce_to_all_trackers",
        "announce_to_all_tiers",
        "listen_system_port_fallback",
        // It closes the listening sockets and the DHT by rules of its own; the names are empty already.
        "anonymous_mode",
    ] {
        pack.on(name, false);
    }

    let required = c.encryption == Encryption::Require;
    let policy = match c.encryption {
        Encryption::Require => 0,
        Encryption::Prefer => 1,
        Encryption::Off => 2,
    };
    pack.int("in_enc_policy", policy);
    pack.int("out_enc_policy", policy);
    pack.int("allowed_enc_level", if required { 2 } else { 3 });
    pack.on("prefer_rc4", required);
    pack.0
}

/// What a change of the configuration takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Plan {
    Same,
    Live,
    /// The sockets open anew; torrents stay.
    Sockets,
    /// The session ends and another one starts.
    Reopen,
}

pub fn plan(old: &EngineConfig, new: &EngineConfig) -> Plan {
    if old == new {
        Plan::Same
    } else if old.peer_id_prefix != new.peer_id_prefix || old.android != new.android || old.data_dir != new.data_dir {
        Plan::Reopen
    } else if old.listen != new.listen
        || old.ipv4_only != new.ipv4_only
        || old.bind_device != new.bind_device
        || old.proxy != new.proxy
        || incoming_tcp(old) != incoming_tcp(new)
    {
        Plan::Sockets
    } else {
        Plan::Live
    }
}
