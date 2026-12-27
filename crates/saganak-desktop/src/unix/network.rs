//! The network state: not watched on Linux and macOS yet, so downloads treat the connection as always there. Nobody
//! says there whether a network is a public one.

use saganak_domain::network::NetworkState;
use tokio::sync::watch;

pub fn watch(_tx: watch::Sender<NetworkState>) -> Option<i64> {
    None
}

pub fn router() -> saganak_service::Router {
    saganak_net::iface::gateway().map_or_else(Default::default, saganak_service::Router::at)
}
