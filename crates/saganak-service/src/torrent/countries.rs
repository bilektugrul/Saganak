//! The countries of the peers on screen, looked up only when an address is new among them.

use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, SocketAddr};
use std::sync::Mutex;

use saganak_net::countries::{Country, find};
use saganak_torrent::details::PeerRow;

use crate::service::lock;

#[derive(Default)]
pub(crate) struct Countries(Mutex<HashMap<IpAddr, Option<Country>>>);

impl Countries {
    pub(super) fn tell(&self, rows: &mut [PeerRow]) {
        let address = |row: &PeerRow| row.addr.parse::<SocketAddr>().ok().map(|at| at.ip());
        let shown: HashSet<IpAddr> = rows.iter().filter_map(address).collect();
        let mut known = lock(&self.0);
        known.retain(|ip, _| shown.contains(ip));
        let fresh: Vec<IpAddr> = shown.into_iter().filter(|ip| !known.contains_key(ip)).collect();
        if !fresh.is_empty() {
            let found = find(&fresh);
            known.extend(fresh.into_iter().zip(found));
        }
        for row in rows {
            row.country = address(row).and_then(|ip| known[&ip]);
        }
    }
}
