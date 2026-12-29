//! The connection Windows uses for the internet: whether there is one, its type, whether it is metered, its router
//! and whether Windows calls the network a public one.

use std::sync::Arc;
use std::time::Duration;

use saganak_domain::network::{NetType, NetworkState};
use saganak_service::Router;
use tokio::sync::watch;
use windows::Networking::Connectivity::{
    ConnectionProfile, NetworkConnectivityLevel, NetworkCostType, NetworkInformation, NetworkStatusChangedEventHandler,
};
use windows::Win32::Networking::NetworkListManager::{
    INetworkListManager, NLM_NETWORK_CATEGORY_PUBLIC, NetworkListManager,
};
use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};

const POLL: Duration = Duration::from_secs(10);
/// The numbers IANA gave these kinds of adapter.
const ETHERNET: u32 = 6;
const WIFI: u32 = 71;

/// The adapters of the networks Windows calls public, by their ids.
fn public_adapters() -> windows::core::Result<Vec<String>> {
    let mut out = Vec::new();
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let manager: INetworkListManager = CoCreateInstance(&NetworkListManager, None, CLSCTX_ALL)?;
        let connections = manager.GetNetworkConnections()?;
        loop {
            let mut next = [None];
            let mut found = 0;
            if connections.Next(&mut next, Some(&raw mut found)).is_err() || found == 0 {
                break;
            }
            let [Some(connection)] = next else { break };
            if connection.GetNetwork()?.GetCategory()? == NLM_NETWORK_CATEGORY_PUBLIC {
                out.push(format!("{:?}", connection.GetAdapterId()?));
            }
        }
    }
    Ok(out)
}

/// Whether this system tells public networks apart.
pub const fn tells_public() -> bool {
    true
}

/// Whether it says that a connection is metered.
pub const fn tells_metered() -> bool {
    true
}

/// The router with the best route. Any adapter with a router on a public network makes the whole answer public, since
/// `UPnP` searches on all of them.
pub fn router() -> Router {
    let mut adapters = super::proxy::adapters_with_router();
    adapters.sort_by_key(|a| a.metric);
    let Some(first) = adapters.first() else {
        return Router::default();
    };
    let public = public_adapters().unwrap_or_default();
    Router {
        public: adapters.iter().any(|a| is_among(&public, &a.id)),
        ..Router::at(first.router)
    }
}

fn is_among(adapters: &[String], id: &str) -> bool {
    let id = id.trim_matches(['{', '}']);
    adapters.iter().any(|a| id.eq_ignore_ascii_case(a))
}

/// One connection as Windows describes it. `kind` is `None` for a VPN.
#[derive(Clone, Copy)]
struct Link {
    kind: Option<NetType>,
    unmetered: bool,
    public: bool,
    /// It reaches the internet, not only the local network.
    internet: bool,
}

fn level_of(profile: &ConnectionProfile) -> NetworkConnectivityLevel {
    profile
        .GetNetworkConnectivityLevel()
        .unwrap_or(NetworkConnectivityLevel::None)
}

fn link_of(profile: &ConnectionProfile, public: &[String]) -> Link {
    let adapter = profile.NetworkAdapter().ok();
    let kind = if profile.IsWlanConnectionProfile().unwrap_or(false) {
        Some(NetType::Wifi)
    } else if profile.IsWwanConnectionProfile().unwrap_or(false) {
        Some(NetType::Cellular)
    } else {
        match adapter.as_ref().and_then(|a| a.IanaInterfaceType().ok()) {
            Some(ETHERNET) => Some(NetType::Wired),
            Some(WIFI) => Some(NetType::Wifi),
            _ => None,
        }
    };
    let id = adapter.and_then(|a| a.NetworkAdapterId().ok());
    let level = level_of(profile);
    Link {
        kind,
        unmetered: profile
            .GetConnectionCost()
            .and_then(|cost| cost.NetworkCostType())
            .map_or(true, |t| {
                t == NetworkCostType::Unrestricted || t == NetworkCostType::Unknown
            }),
        public: id.is_some_and(|id| is_among(public, &format!("{id:?}"))),
        internet: level != NetworkConnectivityLevel::None && level != NetworkConnectivityLevel::LocalAccess,
    }
}

/// The connection under a VPN, when only one can be it.
fn below(others: &[Link]) -> Option<Link> {
    let online: Vec<Link> = others.iter().copied().filter(|l| l.internet).collect();
    match (online.as_slice(), others) {
        ([one], _) | ([], [one]) => Some(*one),
        _ => None,
    }
}

/// `others` are the connections that aren't a VPN themselves.
fn state_of(internet: Link, others: &[Link]) -> NetworkState {
    let real = if internet.kind.is_some() {
        Some(internet)
    } else {
        below(others)
    };
    NetworkState {
        connected: true,
        unmetered: internet.unmetered && real.is_none_or(|l| l.unmetered),
        kind: real.and_then(|l| l.kind),
        public: real.is_some_and(|l| l.public),
    }
}

fn current() -> NetworkState {
    let profile = NetworkInformation::GetInternetConnectionProfile().ok();
    let Some(profile) = profile.filter(|p| level_of(p) != NetworkConnectivityLevel::None) else {
        return NetworkState {
            connected: false,
            unmetered: true,
            kind: None,
            public: false,
        };
    };
    let public = public_adapters().unwrap_or_default();
    let internet = link_of(&profile, &public);
    let mut others = Vec::new();
    if internet.kind.is_none()
        && let Ok(profiles) = NetworkInformation::GetConnectionProfiles()
    {
        others = profiles
            .into_iter()
            .filter(|p| level_of(p) != NetworkConnectivityLevel::None)
            .map(|p| link_of(&p, &public))
            .filter(|l| l.kind.is_some())
            .collect();
    }
    state_of(internet, &others)
}

fn tell(tx: &watch::Sender<NetworkState>) {
    let now = current();
    tx.send_if_modified(|state| {
        let changed = *state != now;
        *state = now;
        changed
    });
}

/// Keeps `tx` up to date as the connection changes; the returned token keeps the subscription.
pub fn watch(tx: watch::Sender<NetworkState>) -> Option<i64> {
    // Asking makes the thread a free-threaded COM one, which the window's thread must not be.
    if let Ok(now) = std::thread::spawn(current).join() {
        tx.send_replace(now);
    }
    let tx = Arc::new(tx);
    let polled = Arc::clone(&tx);
    // Windows doesn't promise to tell when a network becomes public or private.
    std::thread::spawn(move || {
        while !polled.is_closed() {
            std::thread::sleep(POLL);
            tell(&polled);
        }
    });
    let handler = NetworkStatusChangedEventHandler::new(move |_| {
        tell(&tx);
        Ok(())
    });
    NetworkInformation::NetworkStatusChanged(&handler).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn link(kind: Option<NetType>, unmetered: bool, public: bool, internet: bool) -> Link {
        Link {
            kind,
            unmetered,
            public,
            internet,
        }
    }

    fn facts(internet: Link, others: &[Link]) -> (Option<NetType>, bool, bool) {
        let state = state_of(internet, others);
        assert!(state.connected);
        (state.kind, state.unmetered, state.public)
    }

    #[test]
    fn the_connection_under_a_vpn_counts() {
        let vpn = link(None, true, true, true);
        let wired = link(Some(NetType::Wired), true, false, true);
        let cafe = link(Some(NetType::Wifi), false, true, true);
        let switch = link(Some(NetType::Wired), true, false, false);
        assert_eq!(facts(wired, &[]), (Some(NetType::Wired), true, false));
        assert_eq!(facts(vpn, &[cafe]), (Some(NetType::Wifi), false, true));
        assert_eq!(
            facts(vpn, &[switch, cafe]),
            (Some(NetType::Wifi), false, true),
            "a virtual switch reaches no internet"
        );
        assert_eq!(facts(vpn, &[wired, cafe]), (None, true, false), "either could be it");
        assert_eq!(facts(vpn, &[]), (None, true, false));
    }
}
