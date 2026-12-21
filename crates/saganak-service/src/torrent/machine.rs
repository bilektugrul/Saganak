//! Values the app keeps for this machine only, not in the settings: ports, the last layout, whether the last exit
//! was clean.

use saganak_store::{Database, keys};

pub fn port(db: &Database, key: &str) -> Option<u16> {
    db.values().get(key).ok().flatten().and_then(|v| v.parse().ok())
}

pub fn set_port(db: &Database, key: &str, port: u16) {
    let _ = db.values().set(key, &port.to_string());
}

pub fn flag(db: &Database, key: &str) -> bool {
    db.values().get(key).ok().flatten().is_some_and(|v| v == "1")
}

pub fn set_flag(db: &Database, key: &str, on: bool) {
    let _ = db.values().set(key, if on { "1" } else { "0" });
}

pub const PORT: &str = keys::TORRENT_PORT;
pub const DHT_PORT: &str = keys::TORRENT_DHT_PORT;
pub const CLEAN_EXIT: &str = keys::TORRENT_CLEAN_EXIT;
pub const FIREWALL_ASKED: &str = keys::TORRENT_FIREWALL_ASKED;
