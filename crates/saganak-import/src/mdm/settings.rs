use std::collections::BTreeMap;
use std::net::IpAddr;

use saganak_domain::download::StorageKind;
use saganak_domain::import::{SettingKey as Key, Unsupported};
use saganak_domain::proxy::{ProxyKind, ProxyParts};
use saganak_domain::settings::{DnsMode, DnsProtocol, DnsProvider, ProxyMode, UserAgentPreset};
use saganak_domain::site_rules::SiteRule;
use saganak_domain::torrent::{PeerProtocol, ShareLimits};
use serde_json::Value as Json;

use super::{array, flag, number, text};
use crate::Bundle;

/// Its name for the category everything else goes to.
const GENERAL: &str = "General";

/// The folder of each category.
fn folders(s: &Json) -> Vec<(String, String)> {
    match s.get("category_dirs") {
        Some(Json::Object(all)) => all
            .iter()
            .filter_map(|(name, dir)| Some((name.clone(), dir.as_str()?.to_owned())))
            .filter(|(_, dir)| !dir.is_empty())
            .collect(),
        Some(Json::Array(all)) => all
            .iter()
            .filter_map(|one| Some((one.get(0)?.as_str()?.to_owned(), one.get(1)?.as_str()?.to_owned())))
            .filter(|(_, dir)| !dir.is_empty())
            .collect(),
        _ => Vec::new(),
    }
}

pub fn general_folder(s: &Json) -> Option<String> {
    let found = folders(s).into_iter().find(|(name, _)| name == GENERAL);
    found.map(|(_, dir)| dir)
}

pub fn read(s: &Json, out: &mut Bundle) {
    if !s.is_object() {
        return;
    }
    general(s, out);
    connection(s, out);
    torrents(s, out);
    rules(s, out);
}

/// A limit in KB/s that has a switch of its own.
fn limit(s: &Json, key: &str, switch: &str) -> Option<u64> {
    let kib = number(s, key)?;
    Some(if flag(s, switch) == Some(false) {
        0
    } else {
        kib.saturating_mul(1024)
    })
}

fn general(s: &Json, out: &mut Bundle) {
    if let Some(bytes) = limit(s, "global_limit_kb", "global_limit_on") {
        out.set(Key::SpeedLimit, bytes);
    }
    if let Some(n) = number(s, "max_connections") {
        out.set(Key::Connections, n.clamp(1, 32));
    }
    if let Some(agent) = text(s, "user_agent") {
        out.set_with(Key::UserAgent, |d| {
            d.user_agents = vec![UserAgentPreset::new("MDM", agent)];
            d.default_user_agent = Some("MDM".to_owned());
        });
    }
    for (key, name) in [
        (Key::Clipboard, "clipboard_autostart"),
        (Key::CloseToTray, "close_to_tray"),
    ] {
        if let Some(on) = flag(s, name) {
            out.set(key, on);
        }
    }
    let folders = folders(s);
    if let Some((_, dir)) = folders.iter().find(|(name, _)| name == GENERAL) {
        out.set_with(Key::Folder, |d| {
            d.storage_kind = StorageKind::Path;
            d.storage_dir = Some(dir.clone());
        });
    }
    let others = folders.iter().filter(|(name, _)| name != GENERAL).count();
    out.leave_out(Unsupported::CategoryFolders, others);
}

fn connection(s: &Json, out: &mut Bundle) {
    if let Some(mode) = number(s, "dns_mode") {
        out.set_with(Key::Dns, |d| {
            d.dns_mode = if mode == 0 { DnsMode::System } else { DnsMode::Doh };
            d.dns_protocol = match mode {
                1 => DnsProtocol::Plain,
                2 => DnsProtocol::Tls,
                _ => DnsProtocol::Https,
            };
            let provider = text(s, "dns_provider").unwrap_or_default();
            let known = DnsProvider::ALL
                .iter()
                .find(|p| p.as_str().eq_ignore_ascii_case(&provider));
            d.dns_provider = known.copied().unwrap_or(DnsProvider::Custom);
            d.dns_servers = text(s, "dns_servers").unwrap_or_default();
            d.dns_tls_name = text(s, "dns_tls_name").unwrap_or_default();
            d.dns_doh_url = text(s, "dns_doh_url").unwrap_or_default();
            d.dns_nextdns_id = text(s, "dns_nextdns_id").unwrap_or_default();
            d.dns_fallback = flag(s, "dns_fallback").unwrap_or(true);
        });
    }
    let mode = match number(s, "proxy_mode") {
        Some(0) => ProxyMode::Direct,
        Some(1) => ProxyMode::System,
        Some(2) => ProxyMode::Pac,
        Some(3) => ProxyMode::Manual,
        _ => return,
    };
    let kind = match text(s, "proxy_kind").unwrap_or_default().to_ascii_lowercase().as_str() {
        "https" => ProxyKind::Https,
        "socks4" | "socks4a" => ProxyKind::Socks4,
        "socks5" | "socks5h" | "socks" => ProxyKind::Socks5,
        _ => ProxyKind::Http,
    };
    let parts = ProxyParts {
        kind,
        host: text(s, "proxy_host").unwrap_or_default(),
        port: number(s, "proxy_port").map_or_default(|p| p.to_string()),
        ..ProxyParts::default()
    };
    if mode == ProxyMode::Manual && parts.host.is_empty() {
        return;
    }
    out.set_with(Key::Proxy, |d| {
        d.proxy_mode = mode;
        d.proxy_url = parts.address();
        d.pac_url = text(s, "proxy_script").unwrap_or_default();
        d.proxy_http = flag(s, "proxy_http").unwrap_or(true);
        d.proxy_https = flag(s, "proxy_https").unwrap_or(true);
        d.proxy_remote_dns = flag(s, "proxy_remote_dns").unwrap_or(true);
    });
}

fn torrents(s: &Json, out: &mut Bundle) {
    for (key, name) in [
        (Key::Incoming, "torrent_incoming"),
        (Key::Dht, "torrent_dht"),
        (Key::Lsd, "torrent_lsd"),
    ] {
        if let Some(on) = flag(s, name) {
            out.set(key, on);
        }
    }
    if let Some(on) = flag(s, "torrent_upnp") {
        out.set_with(Key::PortForwarding, |d| {
            d.torrent_upnp = on;
            d.torrent_natpmp = on;
        });
    }
    if let Some(port) = number(s, "torrent_port").filter(|p| (1024..=65_535).contains(p)) {
        out.set(Key::Port, port);
    }
    if let Some(utp) = flag(s, "torrent_utp") {
        let protocol = if utp {
            PeerProtocol::TcpAndUtp
        } else {
            PeerProtocol::Tcp
        };
        out.set(Key::Protocol, protocol);
    }
    if let Some(bytes) = limit(s, "torrent_upload_kb", "torrent_upload_on") {
        out.set(Key::UpLimit, bytes);
    }
    let stop = |what: &str| {
        let on = flag(s, &format!("torrent_stop_{what}_on")) == Some(true);
        number(s, &format!("torrent_stop_{what}"))
            .filter(|n| on && *n > 0)
            .and_then(|n| u32::try_from(n).ok())
    };
    let limits = ShareLimits {
        ratio_percent: stop("ratio"),
        seeding_minutes: stop("minutes"),
        other_seeds: stop("seeds"),
        ..ShareLimits::default()
    };
    if limits != ShareLimits::default() {
        out.set(Key::ShareLimits, limits);
    }
    if let Some(lines) = lines(s, "torrent_extra_trackers") {
        out.set(Key::ExtraTrackers, lines.join("\n"));
    }
    if flag(s, "torrent_public_trackers") == Some(true)
        && let Some(url) = text(s, "torrent_public_trackers_url")
    {
        out.set_with(Key::PublicTrackers, |d| {
            d.torrent_public_trackers = true;
            d.torrent_public_trackers_url = url;
        });
    }
    if let Some(names) = lines(s, "torrent_excluded") {
        out.set(Key::ExcludedNames, names);
    }
    if let Some(url) = text(s, "torrent_blocklist").filter(|u| u.starts_with("http")) {
        out.set(Key::IpFilterUrl, url);
    }
    let banned = lines(s, "torrent_banned").unwrap_or_default();
    out.banned = banned.iter().filter_map(|ip| ip.parse::<IpAddr>().ok()).collect();
}

/// A list, or a text with one entry on each line; `None` when nothing is in it.
fn lines(s: &Json, key: &str) -> Option<Vec<String>> {
    let all: Vec<&str> = match s.get(key)? {
        Json::Array(all) => all.iter().filter_map(Json::as_str).collect(),
        Json::String(text) => text.lines().collect(),
        _ => return None,
    };
    let all = all.into_iter().map(str::trim).filter(|l| !l.is_empty());
    let all: Vec<String> = all.map(str::to_owned).collect();
    (!all.is_empty()).then_some(all)
}

fn rules(s: &Json, out: &mut Bundle) {
    let mut rules: BTreeMap<String, SiteRule> = BTreeMap::new();
    let mut of = |site: &str, change: &dyn Fn(&mut SiteRule)| {
        let new = SiteRule::new(site);
        if !new.site.is_empty() {
            change(rules.entry(new.site.clone()).or_insert(new));
        }
    };
    for rule in array(s, "site_rules") {
        if let (Some(site), Some(agent)) = (text(rule, "site"), text(rule, "user_agent")) {
            of(&site, &|r| r.user_agent = Some(agent.clone()));
        }
    }
    for pair in array(s, "conn_exceptions") {
        let site = pair.get(0).and_then(Json::as_str);
        let count = pair.get(1).and_then(Json::as_u64).filter(|n| *n > 0);
        if let (Some(site), Some(count)) = (site, count) {
            let count = u16::try_from(count.min(32)).unwrap_or(32);
            of(site, &|r| r.connections = Some(count));
        }
    }
    out.rules = rules.into_values().collect();
}
