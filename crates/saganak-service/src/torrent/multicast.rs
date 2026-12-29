//! Local peer discovery needs multicast, which a phone's Wi-Fi drops unless the app asks for it.

use std::sync::Weak;

use saganak_domain::network::{NetType, NetworkState};
use saganak_domain::settings::Settings;

use crate::service::Inner;

/// Whether multicast has to be let through now; it costs battery, so only while the engine looks for local peers.
fn wanted(settings: &Settings, running: bool, network: NetworkState) -> bool {
    settings.torrent_lsd && running && network.connected && network.kind == Some(NetType::Wifi)
}

pub(crate) fn watch_multicast(inner: &std::sync::Arc<Inner>, engine: &saganak_torrent::EngineHandle) {
    let mut status = engine.status();
    let mut settings = inner.settings.subscribe();
    let mut network = inner.network.clone();
    let platform = std::sync::Arc::clone(&inner.platform);
    let inner: Weak<Inner> = std::sync::Arc::downgrade(inner);
    tokio::spawn(async move {
        let mut held = false;
        while inner.strong_count() > 0 {
            let now = wanted(
                &settings.borrow_and_update(),
                status.borrow_and_update().running,
                *network.borrow_and_update(),
            );
            if now != held {
                platform.multicast(now);
                held = now;
            }
            let more = tokio::select! {
                r = status.changed() => r.is_ok(),
                r = settings.changed() => r.is_ok(),
                Ok(()) = network.changed() => true,
            };
            if !more {
                break;
            }
        }
        if held {
            platform.multicast(false);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_running_engine_on_wifi_with_local_discovery_wants_multicast() {
        let on = Settings {
            torrent_lsd: true,
            ..Settings::default()
        };
        let network = |kind| NetworkState {
            connected: true,
            unmetered: true,
            kind: Some(kind),
            public: false,
        };
        assert!(wanted(&on, true, network(NetType::Wifi)));
        assert!(!wanted(&on, false, network(NetType::Wifi)));
        assert!(!wanted(&on, true, network(NetType::Cellular)));
        assert!(!wanted(&Settings::default(), true, network(NetType::Wifi)));
    }
}
