//! Values the app keeps for this machine only, not in the settings: ports, the last layout, whether the last exit
//! was clean.

use saganak_domain::torrent::upload_cap::Measure;
use saganak_store::{Database, keys};

pub fn port(db: &Database, key: &str) -> Option<u16> {
    db.values().get(key).ok().flatten().and_then(|v| v.parse().ok())
}

pub fn set_port(db: &Database, key: &str, port: u16) {
    let _ = db.values().set(key, &port.to_string());
}

/// The port kept for this machine, picked anew when there is none or another program took it.
pub fn kept_port(db: &Database, key: &str) -> Option<u16> {
    if let Some(kept) = port(db, key).filter(|p| saganak_torrent::ports::port_free(*p, false)) {
        return Some(kept);
    }
    let picked = saganak_torrent::ports::pick_port(&[]).ok()?;
    set_port(db, key, picked);
    Some(picked)
}

pub fn flag(db: &Database, key: &str) -> bool {
    db.values().get(key).ok().flatten().is_some_and(|v| v == "1")
}

pub fn set_flag(db: &Database, key: &str, on: bool) {
    let _ = db.values().set(key, if on { "1" } else { "0" });
}

/// Peers the user banned, one address per line.
pub fn banned(db: &Database) -> Vec<std::net::IpAddr> {
    let kept = db.values().get(keys::TORRENT_BANNED).ok().flatten().unwrap_or_default();
    kept.lines().filter_map(|l| l.trim().parse().ok()).collect()
}

pub fn set_banned(db: &Database, ips: &[std::net::IpAddr]) {
    let lines: Vec<String> = ips.iter().map(ToString::to_string).collect();
    let _ = db.values().set(keys::TORRENT_BANNED, &lines.join("\n"));
}

/// How fast this computer could upload on the networks it was on.
pub fn measures(db: &Database) -> Vec<Measure> {
    let kept = db.values().get(keys::TORRENT_UPLOAD_MEASURES).ok().flatten();
    kept.and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default()
}

pub fn set_measures(db: &Database, measures: &[Measure]) {
    if let Ok(text) = serde_json::to_string(measures) {
        let _ = db.values().set(keys::TORRENT_UPLOAD_MEASURES, &text);
    }
}

pub const PORT: &str = keys::TORRENT_PORT;
pub const DHT_PORT: &str = keys::TORRENT_DHT_PORT;
pub const CLEAN_EXIT: &str = keys::TORRENT_CLEAN_EXIT;
pub const FIREWALL_ASKED: &str = keys::TORRENT_FIREWALL_ASKED;
pub const LINKS_ASKED: &str = keys::TORRENT_LINKS_ASKED;
pub const SHARE_CONSENT: &str = keys::TORRENT_SHARE_CONSENT;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_port_is_picked_once_and_replaced_when_taken() {
        let db = Database::open_in_memory().unwrap();
        let first = kept_port(&db, PORT).unwrap();
        assert_eq!(kept_port(&db, PORT), Some(first));
        let _taken = std::net::TcpListener::bind((std::net::Ipv4Addr::UNSPECIFIED, first)).unwrap();
        let second = kept_port(&db, PORT).unwrap();
        assert_ne!(first, second);
        assert_eq!(port(&db, PORT), Some(second));
    }
}
