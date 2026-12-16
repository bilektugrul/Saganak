//! The connection Windows uses for the internet: whether there is one, its type, and whether it is metered.

use saganak_domain::network::{NetType, NetworkState};
use tokio::sync::watch;
use windows::Networking::Connectivity::{
    NetworkConnectivityLevel, NetworkCostType, NetworkInformation, NetworkStatusChangedEventHandler,
};

pub fn current() -> NetworkState {
    let Ok(profile) = NetworkInformation::GetInternetConnectionProfile() else {
        return NetworkState {
            connected: false,
            unmetered: true,
            kind: None,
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
