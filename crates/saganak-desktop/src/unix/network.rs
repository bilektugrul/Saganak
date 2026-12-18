//! The network state: not watched on Linux and macOS yet, so downloads treat the connection as always there.

use saganak_domain::network::NetworkState;
use tokio::sync::watch;

pub fn watch(_tx: watch::Sender<NetworkState>) -> Option<i64> {
    None
}
