//! The connection Windows uses for the internet: whether there is one, its type, whether it is metered, its router
//! and whether Windows calls the network a public one.

use saganak_domain::network::{NetType, NetworkState};
use saganak_service::Router;
use tokio::sync::watch;
use windows::Networking::Connectivity::{
    NetworkConnectivityLevel, NetworkCostType, NetworkInformation, NetworkStatusChangedEventHandler,
};
use windows::Win32::Networking::NetworkListManager::{
    INetworkListManager, NLM_NETWORK_CATEGORY_PUBLIC, NetworkListManager,
};
use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};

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

/// The router with the best route. Any adapter with a router on a public network makes the whole answer public, since
/// `UPnP` searches on all of them.
pub fn router() -> Router {
    let mut adapters = super::proxy::adapters_with_router();
    adapters.sort_by_key(|a| a.metric);
    let Some(first) = adapters.first() else {
        return Router::default();
    };
    let public = public_adapters().unwrap_or_default();
    let is_public = |id: &str| {
        public
            .iter()
            .any(|p| id.trim_matches(['{', '}']).eq_ignore_ascii_case(p))
    };
    Router {
        public: adapters.iter().any(|a| is_public(&a.id)),
        ..Router::at(first.router)
    }
}

pub fn current() -> NetworkState {
    let Ok(profile) = NetworkInformation::GetInternetConnectionProfile() else {
        return NetworkState {
            connected: false,
            unmetered: true,
            kind: None,
            public: false,
        };
    };
    let connected = profile
        .GetNetworkConnectivityLevel()
        .is_ok_and(|level| level != NetworkConnectivityLevel::None);
    let unmetered = profile
        .GetConnectionCost()
        .and_then(|cost| cost.NetworkCostType())
        .map_or(true, |t| {
            t == NetworkCostType::Unrestricted || t == NetworkCostType::Unknown
        });
    let kind = if profile.IsWlanConnectionProfile().unwrap_or(false) {
        NetType::Wifi
    } else if profile.IsWwanConnectionProfile().unwrap_or(false) {
        NetType::Cellular
    } else {
        NetType::Wired
    };
    NetworkState {
        connected,
        unmetered,
        kind: connected.then_some(kind),
        public: false,
    }
}

/// Keeps `tx` up to date as the connection changes; the returned token keeps the subscription.
pub fn watch(tx: watch::Sender<NetworkState>) -> Option<i64> {
    tx.send_replace(current());
    let handler = NetworkStatusChangedEventHandler::new(move |_| {
        let now = current();
        tx.send_if_modified(|state| {
            let changed = *state != now;
            *state = now;
            changed
        });
        Ok(())
    });
    NetworkInformation::NetworkStatusChanged(&handler).ok()
}
