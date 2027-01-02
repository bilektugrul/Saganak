//! Which trackers may be asked, and with which address.

use std::net::IpAddr;
use std::sync::Arc;

use saganak_domain::torrent::trackers::{TrackerScheme, scheme};
use saganak_net::addr::{is_local_host_name, is_public};

use crate::blocklist::Ranges;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropReason {
    LocalHost,
    LocalAddress,
    BlockedAddress,
    UdpBehindProxy,
    Unsupported,
}

/// Which addresses trackers may have.
#[derive(Clone, Debug, Default)]
pub struct Reach {
    /// The local network is allowed.
    pub lan: bool,
    pub blocked: Option<Arc<Ranges>>,
}

impl Reach {
    pub fn lan(lan: bool) -> Self {
        Self { lan, blocked: None }
    }

    /// # Errors
    /// Why the address may not be contacted.
    pub fn check(&self, ip: IpAddr) -> Result<(), DropReason> {
        if !self.lan && !is_public(ip) {
            return Err(DropReason::LocalAddress);
        }
        match &self.blocked {
            Some(ranges) if ranges.contains(ip.to_canonical()) => Err(DropReason::BlockedAddress),
            _ => Ok(()),
        }
    }
}

/// Whether a host may be contacted; names are checked again when they resolve.
pub fn host_allowed(host: &str, reach: &Reach) -> Result<(), DropReason> {
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = bare.parse::<IpAddr>() {
        return reach.check(ip);
    }
    if !reach.lan && is_local_host_name(bare) {
        Err(DropReason::LocalHost)
    } else {
        Ok(())
    }
}

/// Why a tracker is never asked; where a name leads is looked at when it is asked.
pub fn refusal(url: &str, reach: &Reach, udp: bool) -> Option<DropReason> {
    let Ok(parsed) = url::Url::parse(url.trim()) else {
        return Some(DropReason::Unsupported);
    };
    let Some(host) = parsed.host_str() else {
        return Some(DropReason::Unsupported);
    };
    if let Err(reason) = host_allowed(host, reach) {
        return Some(reason);
    }
    match scheme(url) {
        TrackerScheme::Http | TrackerScheme::Https => None,
        TrackerScheme::Udp if !udp => Some(DropReason::UdpBehindProxy),
        TrackerScheme::Udp if parsed.port().is_some() => None,
        TrackerScheme::Udp | TrackerScheme::Other => Some(DropReason::Unsupported),
    }
}

fn names(target: &str, query: &str, parameter: &str) -> bool {
    let own = target.split_once('?').map_or("", |(_, q)| q);
    own.split('&').chain(query.split('&')).any(|p| p.starts_with(parameter))
}

/// The announce's query appended to the tracker's own address, untouched so binary values stay as sent. `ip` is
/// told to the tracker unless its address already names one.
pub fn forward_url(target: &str, query: &str, ip: Option<&str>) -> String {
    let ip = ip.filter(|_| !names(target, query, "ip=")).map(|ip| format!("ip={ip}"));
    let target = target.split('#').next().unwrap_or(target);
    let mut out = target.to_owned();
    let mut sep = if target.contains('?') { '&' } else { '?' };
    for part in [Some(query), ip.as_deref()]
        .into_iter()
        .flatten()
        .filter(|p| !p.is_empty())
    {
        if !(out.ends_with('?') || out.ends_with('&')) {
            out.push(sep);
        }
        out.push_str(part);
        sep = '&';
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn some_trackers_are_never_asked() {
        let reach = Reach::lan(false);
        for (url, udp, expected) in [
            ("http://t.example/announce", false, None),
            ("udp://t.example:6969", true, None),
            ("udp://t.example", true, Some(DropReason::Unsupported)),
            ("udp://t.example:6969", false, Some(DropReason::UdpBehindProxy)),
            ("http://t.example/a?passkey=x", true, None),
            ("not a url", true, Some(DropReason::Unsupported)),
            ("http://router.lan/a", true, Some(DropReason::LocalHost)),
            ("http://localhost/announce", true, Some(DropReason::LocalHost)),
            ("http://10.0.0.1/announce", true, Some(DropReason::LocalAddress)),
            ("wss://t.example/announce", true, Some(DropReason::Unsupported)),
        ] {
            assert_eq!(refusal(url, &reach, udp), expected, "{url}");
        }
        assert_eq!(refusal("http://127.0.0.1:80/a", &Reach::lan(true), true), None);
    }

    #[test]
    fn blocked_addresses_are_left_out() {
        let (ranges, _) = crate::blocklist_file::parse(b"1.2.3.0/24").unwrap();
        let reach = Reach {
            lan: false,
            blocked: Some(Arc::new(ranges)),
        };
        let blocked = Some(DropReason::BlockedAddress);
        assert_eq!(refusal("http://1.2.3.4/a", &reach, true), blocked);
        assert_eq!(refusal("udp://[::ffff:1.2.3.4]:80/a", &reach, true), blocked);
        assert_eq!(refusal("udp://8.8.8.8:80/a", &reach, true), None);
    }

    #[test]
    fn queries_are_appended_untouched() {
        let q = "info_hash=%12%AB&peer_id=-SG0600-x&left=0";
        assert_eq!(forward_url("http://t/a", q, None), format!("http://t/a?{q}"));
        assert_eq!(
            forward_url("http://t/a?passkey=x", q, None),
            format!("http://t/a?passkey=x&{q}")
        );
        assert_eq!(forward_url("http://t/a?", q, None), format!("http://t/a?{q}"));
        assert_eq!(
            forward_url("http://t/a#frag", "event=stopped", None),
            "http://t/a?event=stopped"
        );
        let told = |target: &str| forward_url(target, "left=0", Some("2001:db8::1"));
        assert_eq!(told("http://t/a"), "http://t/a?left=0&ip=2001:db8::1");
        assert_eq!(told("http://t/a?ip=9.9.9.9"), "http://t/a?ip=9.9.9.9&left=0");
    }
}
