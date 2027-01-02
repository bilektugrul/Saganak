//! Which trackers librqbit is given, and how: HTTP ones through the relay, UDP ones pinned to a public address.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

use saganak_domain::torrent::trackers::{TrackerScheme, scheme};
use saganak_net::addr::{is_local_host_name, is_public};

use crate::blocklist::Ranges;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrackerPlan {
    Relay(String),
    /// One address of each family, since a tracker hands out peers of the family it is asked over.
    UdpLiterals(Vec<String>),
    Drop(DropReason),
}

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
pub(super) fn refusal(url: &str, reach: &Reach, udp: bool) -> Option<DropReason> {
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

pub fn plan(url: &str, reach: &Reach, proxy: bool, resolve: &dyn Fn(&str) -> Vec<IpAddr>) -> TrackerPlan {
    let Ok(parsed) = url::Url::parse(url.trim()) else {
        return TrackerPlan::Drop(DropReason::Unsupported);
    };
    let Some(host) = parsed.host_str().map(str::to_owned) else {
        return TrackerPlan::Drop(DropReason::Unsupported);
    };
    if let Err(reason) = host_allowed(&host, reach) {
        return TrackerPlan::Drop(reason);
    }
    match scheme(url) {
        TrackerScheme::Http | TrackerScheme::Https => TrackerPlan::Relay(url.trim().to_owned()),
        TrackerScheme::Udp if proxy => TrackerPlan::Drop(DropReason::UdpBehindProxy),
        TrackerScheme::Udp => {
            let Some(port) = parsed.port() else {
                return TrackerPlan::Drop(DropReason::Unsupported);
            };
            let bare = host.trim_start_matches('[').trim_end_matches(']');
            let found = bare.parse::<IpAddr>().map_or_else(|_| resolve(bare), |ip| vec![ip]);
            let query = parsed.query().map_or_else(String::new, |q| format!("?{q}"));
            let literals: Vec<String> = [false, true]
                .into_iter()
                .filter_map(|six| found.iter().find(|ip| ip.is_ipv6() == six && reach.check(**ip).is_ok()))
                .map(|ip| format!("udp://{}{}{query}", SocketAddr::new(*ip, port), parsed.path()))
                .collect();
            if literals.is_empty() {
                let why = found.first().and_then(|ip| reach.check(*ip).err());
                return TrackerPlan::Drop(why.unwrap_or(DropReason::LocalAddress));
            }
            TrackerPlan::UdpLiterals(literals)
        }
        TrackerScheme::Other => TrackerPlan::Drop(DropReason::Unsupported),
    }
}

/// Trackers give fifty or fewer peers when they aren't told how many, and most at most this many.
const PEERS_WANTED: &str = "numwant=200";

fn names(target: &str, query: &str, parameter: &str) -> bool {
    let own = target.split_once('?').map_or("", |(_, q)| q);
    own.split('&').chain(query.split('&')).any(|p| p.starts_with(parameter))
}

/// The announce asking for as many peers as trackers give, unless it or the tracker's address says how many.
pub fn wanting_peers(target: &str, query: &str) -> String {
    if query.is_empty() || names(target, query, "numwant=") {
        query.to_owned()
    } else {
        format!("{query}&{PEERS_WANTED}")
    }
}

/// librqbit's announce query appended to the tracker's own address, untouched so binary values stay as sent. `ip` is
/// told to the tracker unless its address already names one.
pub fn forward_url(target: &str, incoming_query: &str, inject: Option<&str>, ip: Option<&str>) -> String {
    let ip = ip
        .filter(|_| !names(target, incoming_query, "ip="))
        .map(|ip| format!("ip={ip}"));
    let target = target.split('#').next().unwrap_or(target);
    let mut out = target.to_owned();
    let mut sep = if target.contains('?') { '&' } else { '?' };
    for part in [Some(incoming_query), inject, ip.as_deref()]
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

    fn none(_: &str) -> Vec<IpAddr> {
        Vec::new()
    }

    #[test]
    fn some_trackers_are_never_asked() {
        let reach = Reach::lan(false);
        for (url, udp, expected) in [
            ("http://t.example/announce", false, None),
            ("udp://t.example:6969", true, None),
            ("udp://t.example", true, Some(DropReason::Unsupported)),
            ("udp://t.example:6969", false, Some(DropReason::UdpBehindProxy)),
            ("http://localhost/announce", true, Some(DropReason::LocalHost)),
            ("http://10.0.0.1/announce", true, Some(DropReason::LocalAddress)),
            ("wss://t.example/announce", true, Some(DropReason::Unsupported)),
        ] {
            assert_eq!(refusal(url, &reach, udp), expected, "{url}");
        }
    }

    #[test]
    fn trackers_are_planned() {
        let local = |_: &str| vec!["192.168.1.5".parse().unwrap()];
        let public = |_: &str| vec!["10.0.0.1".parse().unwrap(), "1.2.3.4".parse().unwrap()];
        let six = |_: &str| {
            vec![
                "2001:db8::1".parse::<IpAddr>().unwrap(),
                "2606:4700::1".parse().unwrap(),
            ]
        };
        assert_eq!(
            plan("http://t.example/a?passkey=x", &Reach::lan(false), false, &none),
            TrackerPlan::Relay("http://t.example/a?passkey=x".into())
        );
        assert_eq!(
            plan("http://localhost:80/a", &Reach::lan(false), false, &none),
            TrackerPlan::Drop(DropReason::LocalHost)
        );
        assert_eq!(
            plan("http://router.lan/a", &Reach::lan(false), false, &none),
            TrackerPlan::Drop(DropReason::LocalHost)
        );
        assert_eq!(
            plan("http://127.0.0.1:80/a", &Reach::lan(false), false, &none),
            TrackerPlan::Drop(DropReason::LocalAddress)
        );
        assert_eq!(
            plan("http://127.0.0.1:80/a", &Reach::lan(true), false, &none),
            TrackerPlan::Relay("http://127.0.0.1:80/a".into())
        );
        assert_eq!(
            plan("udp://t.example:6969/announce", &Reach::lan(false), false, &public),
            TrackerPlan::UdpLiterals(vec!["udp://1.2.3.4:6969/announce".into()])
        );
        assert_eq!(
            plan("udp://t.example:6969/announce", &Reach::lan(false), false, &local),
            TrackerPlan::Drop(DropReason::LocalAddress)
        );
        assert_eq!(
            plan("udp://t.example:6969/announce", &Reach::lan(false), true, &public),
            TrackerPlan::Drop(DropReason::UdpBehindProxy)
        );
        assert_eq!(
            plan("udp://t.example:6969/x", &Reach::lan(false), false, &six),
            TrackerPlan::UdpLiterals(vec!["udp://[2606:4700::1]:6969/x".into()])
        );
        assert_eq!(
            plan("wss://t.example/", &Reach::lan(false), false, &none),
            TrackerPlan::Drop(DropReason::Unsupported)
        );
        assert_eq!(
            plan("not a url", &Reach::lan(false), false, &none),
            TrackerPlan::Drop(DropReason::Unsupported)
        );
    }

    #[test]
    fn blocked_addresses_are_left_out() {
        let (ranges, _) = crate::blocklist_file::parse(b"1.2.3.0/24").unwrap();
        let reach = Reach {
            lan: false,
            blocked: Some(Arc::new(ranges)),
        };
        let one = |_: &str| vec!["1.2.3.4".parse().unwrap()];
        let two = |_: &str| vec!["1.2.3.4".parse().unwrap(), "8.8.8.8".parse().unwrap()];
        let blocked = TrackerPlan::Drop(DropReason::BlockedAddress);
        assert_eq!(plan("http://1.2.3.4/a", &reach, false, &none), blocked);
        assert_eq!(plan("udp://[::ffff:1.2.3.4]:80/a", &reach, false, &none), blocked);
        assert_eq!(plan("udp://t.example:80/a", &reach, false, &one), blocked);
        assert_eq!(
            plan("udp://t.example:80/a", &reach, false, &two),
            TrackerPlan::UdpLiterals(vec!["udp://8.8.8.8:80/a".into()])
        );
    }

    #[test]
    fn a_udp_tracker_is_asked_over_both_families() {
        let found = |_: &str| {
            ["2606:4700::1", "1.2.3.4", "2606:4700::2", "8.8.8.8"]
                .iter()
                .map(|ip| ip.parse().unwrap())
                .collect()
        };
        assert_eq!(
            plan("udp://t.example:80/a?x=1", &Reach::lan(false), false, &found),
            TrackerPlan::UdpLiterals(vec![
                "udp://1.2.3.4:80/a?x=1".into(),
                "udp://[2606:4700::1]:80/a?x=1".into()
            ])
        );
    }

    #[test]
    fn trackers_are_asked_for_many_peers() {
        assert_eq!(wanting_peers("http://t/a", "left=0"), "left=0&numwant=200");
        assert_eq!(wanting_peers("http://t/a", "left=0&numwant=5"), "left=0&numwant=5");
        assert_eq!(wanting_peers("http://t/a?numwant=5", "left=0"), "left=0");
        assert_eq!(wanting_peers("http://t/a", ""), "");
    }

    #[test]
    fn queries_are_appended_untouched() {
        let q = "info_hash=%12%AB&peer_id=-SG0600-x&left=0";
        assert_eq!(forward_url("http://t/a", q, None, None), format!("http://t/a?{q}"));
        assert_eq!(
            forward_url("http://t/a?passkey=x", q, None, None),
            format!("http://t/a?passkey=x&{q}")
        );
        assert_eq!(
            forward_url("http://t/a?passkey=x", q, Some("event=completed"), None),
            format!("http://t/a?passkey=x&{q}&event=completed")
        );
        assert_eq!(forward_url("http://t/a?", q, None, None), format!("http://t/a?{q}"));
        assert_eq!(
            forward_url("http://t/a#frag", "", Some("event=stopped"), None),
            "http://t/a?event=stopped"
        );
        let told = |target: &str| forward_url(target, "left=0", Some("event=completed"), Some("2001:db8::1"));
        assert_eq!(told("http://t/a"), "http://t/a?left=0&event=completed&ip=2001:db8::1");
        assert_eq!(
            told("http://t/a?ip=9.9.9.9"),
            "http://t/a?ip=9.9.9.9&left=0&event=completed"
        );
    }
}
