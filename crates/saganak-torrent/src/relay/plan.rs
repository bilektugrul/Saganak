//! Which trackers librqbit is given, and how: HTTP ones through the relay, UDP ones pinned to a public address.

use std::net::IpAddr;

use saganak_domain::torrent::trackers::{TrackerScheme, scheme};
use saganak_net::addr::{is_local_host_name, is_public};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrackerPlan {
    Relay(String),
    UdpLiteral(String),
    Drop(DropReason),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropReason {
    LocalHost,
    LocalAddress,
    UdpBehindProxy,
    Unsupported,
}

/// Whether a host may be contacted; names are checked again when they resolve.
pub fn host_allowed(host: &str, lan_allowed: bool) -> Result<(), DropReason> {
    if lan_allowed {
        return Ok(());
    }
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = bare.parse::<IpAddr>() {
        return if is_public(ip) {
            Ok(())
        } else {
            Err(DropReason::LocalAddress)
        };
    }
    if is_local_host_name(bare) {
        Err(DropReason::LocalHost)
    } else {
        Ok(())
    }
}

pub fn plan(url: &str, lan_allowed: bool, proxy: bool, resolve: &dyn Fn(&str) -> Vec<IpAddr>) -> TrackerPlan {
    let Ok(parsed) = url::Url::parse(url.trim()) else {
        return TrackerPlan::Drop(DropReason::Unsupported);
    };
    let Some(host) = parsed.host_str().map(str::to_owned) else {
        return TrackerPlan::Drop(DropReason::Unsupported);
    };
    if let Err(reason) = host_allowed(&host, lan_allowed) {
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
            let ip = match bare.parse::<IpAddr>() {
                Ok(ip) => ip,
                Err(_) => match resolve(bare).into_iter().find(|ip| lan_allowed || is_public(*ip)) {
                    Some(ip) => ip,
                    None => return TrackerPlan::Drop(DropReason::LocalAddress),
                },
            };
            let address = match ip {
                IpAddr::V4(v4) => format!("{v4}:{port}"),
                IpAddr::V6(v6) => format!("[{v6}]:{port}"),
            };
            let query = parsed.query().map_or_else(String::new, |q| format!("?{q}"));
            TrackerPlan::UdpLiteral(format!("udp://{address}{}{query}", parsed.path()))
        }
        TrackerScheme::Other => TrackerPlan::Drop(DropReason::Unsupported),
    }
}

/// librqbit's announce query appended to the tracker's own address, untouched so binary values stay as sent.
pub fn forward_url(target: &str, incoming_query: &str, inject: Option<&str>) -> String {
    let target = target.split('#').next().unwrap_or(target);
    let mut out = target.to_owned();
    let mut sep = if target.contains('?') { '&' } else { '?' };
    for part in [Some(incoming_query), inject]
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
            plan("http://t.example/a?passkey=x", false, false, &none),
            TrackerPlan::Relay("http://t.example/a?passkey=x".into())
        );
        assert_eq!(
            plan("http://localhost:80/a", false, false, &none),
            TrackerPlan::Drop(DropReason::LocalHost)
        );
        assert_eq!(
            plan("http://router.lan/a", false, false, &none),
            TrackerPlan::Drop(DropReason::LocalHost)
        );
        assert_eq!(
            plan("http://127.0.0.1:80/a", false, false, &none),
            TrackerPlan::Drop(DropReason::LocalAddress)
        );
        assert_eq!(
            plan("http://127.0.0.1:80/a", true, false, &none),
            TrackerPlan::Relay("http://127.0.0.1:80/a".into())
        );
        assert_eq!(
            plan("udp://t.example:6969/announce", false, false, &public),
            TrackerPlan::UdpLiteral("udp://1.2.3.4:6969/announce".into())
        );
        assert_eq!(
            plan("udp://t.example:6969/announce", false, false, &local),
            TrackerPlan::Drop(DropReason::LocalAddress)
        );
        assert_eq!(
            plan("udp://t.example:6969/announce", false, true, &public),
            TrackerPlan::Drop(DropReason::UdpBehindProxy)
        );
        assert_eq!(
            plan("udp://t.example:6969/x", false, false, &six),
            TrackerPlan::UdpLiteral("udp://[2606:4700::1]:6969/x".into())
        );
        assert_eq!(
            plan("wss://t.example/", false, false, &none),
            TrackerPlan::Drop(DropReason::Unsupported)
        );
        assert_eq!(
            plan("not a url", false, false, &none),
            TrackerPlan::Drop(DropReason::Unsupported)
        );
    }

    #[test]
    fn queries_are_appended_untouched() {
        let q = "info_hash=%12%AB&peer_id=-SG0600-x&left=0";
        assert_eq!(forward_url("http://t/a", q, None), format!("http://t/a?{q}"));
        assert_eq!(
            forward_url("http://t/a?passkey=x", q, None),
            format!("http://t/a?passkey=x&{q}")
        );
        assert_eq!(
            forward_url("http://t/a?passkey=x", q, Some("event=completed")),
            format!("http://t/a?passkey=x&{q}&event=completed")
        );
        assert_eq!(forward_url("http://t/a?", q, None), format!("http://t/a?{q}"));
        assert_eq!(
            forward_url("http://t/a#frag", "", Some("event=stopped")),
            "http://t/a?event=stopped"
        );
    }
}
