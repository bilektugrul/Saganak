//! Which trackers the engine is given: never the local network's, and HTTP ones only through the relay.

use std::collections::{BTreeSet, HashMap};
use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use saganak_domain::torrent::magnet::Magnet;
use saganak_domain::torrent::trackers::{TrackerScheme, host, merge, scheme};
use saganak_domain::torrent::{TorrentMeta, TorrentSpec};
use saganak_net::{DnsConfig, FallbackResolver};
use saganak_torrent::meta::{Rewrite, rewrite};
use saganak_torrent::relay::{DropReason, Reach, Relay};
use saganak_torrent::status::HashKey;

use crate::service::Inner;

const RESOLVE_WAIT: Duration = Duration::from_secs(5);

/// The hosts of UDP trackers that have to be resolved before their address can be checked.
fn udp_hosts(tiers: &[Vec<String>]) -> BTreeSet<String> {
    tiers
        .iter()
        .flatten()
        .filter(|url| scheme(url) == TrackerScheme::Udp)
        .filter_map(|url| host(url))
        .filter(|host| host.parse::<IpAddr>().is_err())
        .collect()
}

/// The torrent's own trackers and those the user added, without the ones they removed.
pub(super) fn tiers_of(meta: &TorrentMeta, spec: &TorrentSpec) -> Vec<Vec<String>> {
    let all: Vec<Vec<String>> = meta.trackers.iter().chain(&spec.extra_trackers).cloned().collect();
    merge(&all, &[], &spec.removed_trackers, spec.private)
}

/// Leaves the IPv4 addresses that may be asked, or the IPv6 ones where there are no others; IPv4 comes first in
/// `found`.
fn one_family(found: &mut Vec<IpAddr>, reach: &Reach) {
    let allowed = |ip: &IpAddr| reach.check(*ip).is_ok();
    if found.iter().any(allowed) {
        found.retain(allowed);
    }
    let six = found.first().is_some_and(IpAddr::is_ipv6);
    found.retain(|ip| ip.is_ipv6() == six);
}

impl Inner {
    /// The engine asks only one tracker of a private torrent, so that one is given a single address.
    pub(super) async fn plan_trackers(
        &self,
        relay: &Relay,
        key: HashKey,
        tiers: &[Vec<String>],
        private: bool,
    ) -> (Vec<Vec<String>>, Vec<(String, DropReason)>) {
        let settings = self.settings();
        let single = private || settings.torrent_ipv4_only;
        let resolver = FallbackResolver::with_config(DnsConfig::from_settings(&settings));
        let proxied = self.udp_trackers_left_out();
        let reach = self.relay_reach();
        let names = if proxied { BTreeSet::new() } else { udp_hosts(tiers) };
        let lookups = names.into_iter().map(|host| {
            let (resolver, reach) = (&resolver, &reach);
            async move {
                let mut found = match tokio::time::timeout(RESOLVE_WAIT, resolver.lookup(&host)).await {
                    Ok(Ok(ips)) => ips,
                    _ => Vec::new(),
                };
                found.sort_by_key(IpAddr::is_ipv6);
                if single {
                    one_family(&mut found, reach);
                }
                (host, found)
            }
        });
        let found: HashMap<String, Vec<IpAddr>> = futures_util::future::join_all(lookups).await.into_iter().collect();
        relay.plan_tiers(key, tiers, proxied, &|host| {
            found.get(&host.to_ascii_lowercase()).cloned().unwrap_or_default()
        })
    }

    /// The magnet with only trackers and peers that may be asked.
    pub(super) async fn relayed_magnet(&self, mut magnet: Magnet) -> Magnet {
        if !self.settings().torrent_lan_peers {
            magnet.peers.retain(|p| saganak_net::addr::is_public(p.ip()));
        }
        let tiers: Vec<Vec<String>> = magnet.trackers.iter().map(|t| vec![t.clone()]).collect();
        let trackers = match (magnet.hash.v1, self.torrent_relay().await) {
            (Some(key), Some(relay)) if !tiers.is_empty() => self
                .plan_trackers(&relay, key, &tiers, false)
                .await
                .0
                .into_iter()
                .flatten()
                .collect(),
            _ => Vec::new(),
        };
        Magnet { trackers, ..magnet }
    }
}

/// A looked-up torrent file names the relay's addresses; it is kept with the magnet's own trackers instead.
pub(super) fn with_trackers(bytes: &Arc<Vec<u8>>, trackers: &[String]) -> Arc<Vec<u8>> {
    let tiers: Vec<Vec<String>> = trackers.iter().map(|t| vec![t.clone()]).collect();
    let own = Rewrite {
        trackers: &tiers,
        web_seeds: &[],
    };
    rewrite(bytes, &own).map_or_else(|_| Arc::clone(bytes), Arc::new)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_single_address_is_ipv4_where_there_is_one() {
        let left = |all: &[&str]| {
            let mut found: Vec<IpAddr> = all.iter().map(|ip| ip.parse().unwrap()).collect();
            one_family(&mut found, &Reach::lan(false));
            found.iter().map(ToString::to_string).collect::<Vec<_>>()
        };
        assert_eq!(left(&["1.2.3.4", "8.8.8.8", "2606:4700::1"]), ["1.2.3.4", "8.8.8.8"]);
        assert_eq!(left(&["2606:4700::1"]), ["2606:4700::1"]);
        assert_eq!(left(&["10.0.0.1", "2606:4700::1"]), ["2606:4700::1"], "not a local one");
        assert_eq!(left(&["10.0.0.1"]), ["10.0.0.1"], "the reason it is left out stays");
    }

    #[test]
    fn only_named_udp_trackers_are_resolved() {
        let tiers = vec![
            vec!["udp://T.example:6969/announce".into(), "udp://1.2.3.4:80".into()],
            vec!["https://web.example/a".into(), "udp://t.example:1337".into()],
        ];
        assert_eq!(udp_hosts(&tiers).into_iter().collect::<Vec<_>>(), ["t.example"]);
    }
}
