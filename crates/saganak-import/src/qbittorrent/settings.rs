use std::net::IpAddr;

use saganak_domain::import::{SecretKind, SettingKey as Key, Unsupported};
use saganak_domain::proxy::{ProxyKind, ProxyParts};
use saganak_domain::settings::ProxyMode;
use saganak_domain::torrent::{ContentLayout, Encryption, PeerProtocol, ShareLimits};
use serde_json::Value as Json;

use super::ini::Ini;
use super::resume::{action, match_all, percent};
use super::{Profile, local};
use crate::input;
use crate::{Bundle, Secret, SecretItem};

const SESSION: &str = "BitTorrent/Session/";

/// The settings of the torrent session.
struct Session<'a>(&'a Ini);

impl Session<'_> {
    fn text(&self, name: &str) -> Option<String> {
        self.0.text(&format!("{SESSION}{name}"))
    }

    fn flag(&self, name: &str) -> Option<bool> {
        self.0.flag(&format!("{SESSION}{name}"))
    }

    fn on(&self, name: &str) -> bool {
        self.flag(name) == Some(true)
    }

    fn int(&self, name: &str) -> Option<i64> {
        self.0.int(&format!("{SESSION}{name}"))
    }

    fn lines(&self, name: &str) -> Vec<String> {
        let parts = self.0.list(&format!("{SESSION}{name}"));
        let lines = parts.iter().flat_map(|p| p.lines()).map(str::trim);
        lines.filter(|l| !l.is_empty()).map(str::to_owned).collect()
    }
}

/// The limits every torrent without its own follows.
pub fn share(ini: &Ini) -> ShareLimits {
    let limit = |name: &str| {
        let minutes = ini.int(&format!("{SESSION}{name}")).filter(|n| *n >= 0)?;
        Some(u32::try_from(minutes).unwrap_or(u32::MAX))
    };
    let text = |name: &str| ini.text(&format!("{SESSION}{name}")).unwrap_or_default();
    ShareLimits {
        ratio_percent: ini
            .float(&format!("{SESSION}GlobalMaxRatio"))
            .filter(|n| *n >= 0.0)
            .map(percent),
        seeding_minutes: limit("GlobalMaxSeedingMinutes"),
        inactive_minutes: limit("GlobalMaxInactiveSeedingMinutes"),
        action: action(&text("ShareLimitAction")).map_or_default(|(a, _)| a),
        match_all: match_all(&text("ShareLimitsMode")).unwrap_or_default(),
        ..ShareLimits::default()
    }
}

pub fn read(ini: &Ini, from: &Profile<'_>, out: &mut Bundle) {
    let session = Session(ini);
    adding(&session, from, out);
    limits(ini, &session, out);
    peers(ini, &session, from, out);
    proxy(ini, out);
    lost(ini, &session, from, out);
}

/// Where torrents go and how they are added.
fn adding(session: &Session<'_>, from: &Profile<'_>, out: &mut Bundle) {
    let folder = session.text("DefaultSavePath").map(|p| local(from.base, &p));
    if let Some(folder) = &folder {
        out.set(Key::TorrentDir, folder);
    }
    if session.on("TempPathEnabled") {
        let own = session.text("TempPath").map(|p| local(from.base, &p));
        let under = || {
            let folder = std::path::Path::new(folder.as_deref()?).join("temp");
            Some(folder.to_string_lossy().into_owned())
        };
        if let Some(path) = own.or_else(under) {
            out.set(Key::IncompleteDir, path);
        }
    }
    let layout = match session.text("TorrentContentLayout").as_deref() {
        Some("Original") => Some(ContentLayout::Original),
        Some("Subfolder") => Some(ContentLayout::Subfolder),
        Some("NoSubfolder") => Some(ContentLayout::NoSubfolder),
        _ => None,
    };
    if let Some(layout) = layout {
        out.set(Key::Layout, layout);
    }
    if let Some(stopped) = session.flag("AddTorrentStopped") {
        out.set(Key::StartNow, !stopped);
    }
    if session.on("ExcludedFileNamesEnabled") {
        let names = session.lines("ExcludedFileNames");
        if !names.is_empty() {
            out.set(Key::ExcludedNames, names);
        }
    }
    for (key, name) in [
        (Key::Preallocate, "Preallocation"),
        (Key::PartExtension, "AddExtensionToIncompleteFiles"),
    ] {
        if let Some(on) = session.flag(name) {
            out.set(key, on);
        }
    }
}

/// Adds a number, held to what Sağanak allows; `endless` stands for the other app's "no limit".
fn number(out: &mut Bundle, key: Key, value: Option<i64>, allowed: (i64, i64), endless: Option<i64>) {
    let value = match value {
        Some(..=-1) => endless,
        other => other.map(|n| n.clamp(allowed.0, allowed.1)),
    };
    if let Some(value) = value {
        out.set(key, value);
    }
}

fn limits(ini: &Ini, session: &Session<'_>, out: &mut Bundle) {
    for (key, name) in [
        (Key::DownLimit, "GlobalDLSpeedLimit"),
        (Key::UpLimit, "GlobalUPSpeedLimit"),
    ] {
        if let Some(kib) = session.int(name) {
            out.set(key, u64::try_from(kib).unwrap_or(0).saturating_mul(1024));
        }
    }
    if session.on("QueueingSystemEnabled") {
        let get = |name: &str| session.int(name);
        number(out, Key::MaxDownloads, get("MaxActiveDownloads"), (1, 20), Some(20));
        number(out, Key::MaxSeeds, get("MaxActiveUploads"), (1, 50), Some(0));
        number(out, Key::MaxActive, get("MaxActiveTorrents"), (1, 50), Some(0));
        if let Some(on) = session.flag("IgnoreSlowTorrentsForQueueing") {
            out.set(Key::IgnoreSlow, on);
        }
        number(out, Key::SlowDown, get("SlowTorrentsDownloadRate"), (1, 100), None);
        number(out, Key::SlowUp, get("SlowTorrentsUploadRate"), (1, 100), None);
        number(out, Key::SlowSecs, get("SlowTorrentsInactivityTimer"), (10, 600), None);
    }
    let named = [
        "GlobalMaxRatio",
        "GlobalMaxSeedingMinutes",
        "GlobalMaxInactiveSeedingMinutes",
        "ShareLimitAction",
    ];
    if named.iter().any(|name| session.text(name).is_some()) {
        out.set(Key::ShareLimits, share(ini));
    }
    let last = session.text("ShareLimitAction").as_deref().and_then(action);
    if let Some((_, Some(lost))) = last {
        out.leave_out(lost, 1);
    }
}

fn peers(ini: &Ini, session: &Session<'_>, from: &Profile<'_>, out: &mut Bundle) {
    for (key, name) in [
        (Key::Dht, "DHTEnabled"),
        (Key::Lsd, "LSDEnabled"),
        (Key::Anonymous, "AnonymousModeEnabled"),
        (Key::ValidateHttps, "ValidateHTTPSTrackerCertificate"),
    ] {
        if let Some(on) = session.flag(name) {
            out.set(key, on);
        }
    }
    let protocol = match session.text("BTProtocol").as_deref() {
        Some("Both") => Some(PeerProtocol::TcpAndUtp),
        Some("TCP") => Some(PeerProtocol::Tcp),
        Some("UTP") => Some(PeerProtocol::Utp),
        _ => None,
    };
    if let Some(protocol) = protocol {
        out.set(Key::Protocol, protocol);
    }
    let encryption = match session.int("Encryption") {
        Some(0) => Some(Encryption::Prefer),
        Some(1) => Some(Encryption::Require),
        Some(2) => Some(Encryption::Off),
        _ => None,
    };
    if let Some(encryption) = encryption {
        out.set(Key::Encryption, encryption);
    }
    for (key, name, allowed) in [
        (Key::MaxPeers, "MaxConnectionsPerTorrent", (10, 500)),
        (Key::MaxChecking, "MaxActiveCheckingTorrents", (1, 4)),
        (Key::HashThreads, "HashingThreadsCount", (0, 16)),
        (Key::OpenFiles, "FilePoolSize", (0, 1024)),
        (Key::HttpAnnounces, "MaxConcurrentHTTPAnnounces", (8, 256)),
        (Key::TrackerTimeout, "StopTrackerTimeout", (1, 30)),
    ] {
        number(out, key, session.int(name), allowed, None);
    }
    if let Some(ip) = session.text("AnnounceIP") {
        out.set(Key::AnnounceIp, ip);
    }
    if session.on("AddTrackersEnabled") {
        let lines = session.lines("AdditionalTrackers");
        if !lines.is_empty() {
            out.set(Key::ExtraTrackers, lines.join("\n"));
        }
    }
    if session.on("AddTrackersFromURLEnabled")
        && let Some(url) = session.text("AdditionalTrackersURL")
    {
        out.set_with(Key::PublicTrackers, |s| {
            s.torrent_public_trackers = true;
            s.torrent_public_trackers_url = url;
        });
    }
    if session.on("IPFilteringEnabled") {
        let file = session.text("IPFilter").map(|p| local(from.base, &p));
        if let Some(file) = file.filter(|f| std::path::Path::new(f).is_file()) {
            out.set(Key::IpFilter, file);
        }
        if let Some(on) = session.flag("TrackerFilteringEnabled") {
            out.set(Key::FilterTrackers, on);
        }
    }
    let banned = ini.list("State/BannedIPs").iter();
    out.banned = banned.filter_map(|ip| ip.trim().parse::<IpAddr>().ok()).collect();
    if let Some(port) = session.int("Port").filter(|p| (1024..=65_535).contains(p)) {
        out.set(Key::Port, port);
    }
    if let Some(on) = ini.flag("Network/PortForwardingEnabled") {
        out.set_with(Key::PortForwarding, |s| {
            s.torrent_upnp = on;
            s.torrent_natpmp = on;
        });
    }
    if let Some(adapter) = session.text("InterfaceName").filter(|name| !name.is_empty()) {
        out.set(Key::Adapter, adapter);
    }
}

fn proxy(ini: &Ini, out: &mut Bundle) {
    let text = |name: &str| ini.text(&format!("Network/Proxy/{name}"));
    let kind = match text("Type").as_deref() {
        Some("HTTP") => ProxyKind::Http,
        Some("SOCKS5") => ProxyKind::Socks5,
        Some("SOCKS4") => ProxyKind::Socks4,
        _ => return,
    };
    let Some(host) = text("IP") else {
        return;
    };
    let parts = ProxyParts {
        kind,
        host,
        port: text("Port").unwrap_or_else(|| "8080".to_owned()),
        ..ProxyParts::default()
    };
    let remote_dns = ini.flag("Network/Proxy/HostnameLookupEnabled").unwrap_or(true);
    out.set_with(Key::Proxy, |s| {
        s.proxy_mode = ProxyMode::Manual;
        s.proxy_url = parts.address();
        s.proxy_remote_dns = remote_dns;
    });
    if ini.flag("Network/Proxy/AuthEnabled") == Some(true)
        && let Some(password) = text("Password")
    {
        out.secrets.push(SecretItem {
            kind: SecretKind::ProxyPassword,
            of: text("Username").unwrap_or_default(),
            value: Secret::new(password),
        });
    }
}

/// What is used there and has no counterpart here.
fn lost(ini: &Ini, session: &Session<'_>, from: &Profile<'_>, out: &mut Bundle) {
    let limited = ["AlternativeGlobalDLSpeedLimit", "AlternativeGlobalUPSpeedLimit"]
        .iter()
        .any(|name| session.int(name).is_some_and(|n| n > 0));
    let scheduled = session.on("BandwidthSchedulerEnabled");
    out.leave_out(Unsupported::AltLimits, usize::from(limited || scheduled));
    let entries = |name: &str| match input::json(&from.state.join(name)) {
        Some(Json::Object(all)) => all.len(),
        _ => 0,
    };
    out.leave_out(Unsupported::WatchFolders, entries("watched_folders.json"));
    out.leave_out(Unsupported::Rss, entries("rss/feeds.json"));
    let cookies = !ini.list("Network/Cookies").is_empty();
    out.leave_out(Unsupported::Cookies, usize::from(cookies));
}
