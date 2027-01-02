//! After the network changes or the computer wakes up, trackers still know the old address, so torrents announce again.

use std::sync::{Arc, Weak};
use std::time::Duration;

use saganak_domain::network::NetworkState;
use saganak_engine::now_ms;
use saganak_torrent::command::Command;
use saganak_torrent::snapshot::EngineTorrentState;
use saganak_torrent::status::HashKey;

use crate::service::Inner;

const TICK: Duration = Duration::from_secs(10);
const SLEPT_MS: u64 = 30_000;

/// `late_ms` is how much longer than expected the wait since `prev` took; a lot means the computer slept.
pub fn should_reannounce(prev: NetworkState, now: NetworkState, late_ms: u64) -> bool {
    now.connected && (!prev.connected || prev.kind != now.kind || late_ms > SLEPT_MS)
}

pub(crate) fn watch_network(inner: Weak<Inner>, mut rx: tokio::sync::watch::Receiver<NetworkState>) {
    tokio::spawn(async move {
        let mut prev = *rx.borrow_and_update();
        loop {
            let started = now_ms();
            tokio::select! {
                changed = rx.changed() => if changed.is_err() { break },
                () = tokio::time::sleep(TICK) => {}
            }
            let waited = u64::try_from(now_ms() - started).unwrap_or(0);
            let late = waited.saturating_sub(u64::try_from(TICK.as_millis()).unwrap_or(0));
            let now = *rx.borrow_and_update();
            let Some(inner) = inner.upgrade() else { break };
            if should_reannounce(prev, now, late) {
                inner.reannounce_running().await;
            }
            prev = now;
        }
    });
}

impl Inner {
    pub(super) async fn ask_trackers_again(&self, key: HashKey) {
        if let Some(announcer) = self.torrent.announcer.get() {
            announcer.reannounce(key);
        }
        if let Some(engine) = self.torrent.engine() {
            let _ = engine.call(|reply| Command::Reannounce(key, reply)).await;
        }
    }

    async fn reannounce_running(self: &Arc<Self>) {
        let Some(engine) = self.torrent.engine() else { return };
        engine.send(Command::ReopenSockets).await;
        let snapshots = Arc::clone(&engine.snapshots().borrow());
        for key in self.torrent.bound_keys() {
            if snapshots.get(&key).is_some_and(|s| s.state == EngineTorrentState::Live) {
                self.ask_trackers_again(key).await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use saganak_domain::network::NetType;

    use super::*;

    #[test]
    fn announces_again_when_the_address_may_have_changed() {
        let on = |kind| NetworkState {
            connected: true,
            unmetered: true,
            kind,
            public: false,
        };
        let wired = on(Some(NetType::Wired));
        let off = NetworkState {
            connected: false,
            ..wired
        };
        let table = [
            (off, wired, 0, true),
            (wired, on(Some(NetType::Wifi)), 0, true),
            (wired, on(None), 0, true),
            (wired, wired, 0, false),
            (wired, wired, 30_000, false),
            (wired, wired, 30_001, true),
            (wired, off, 90_000, false),
            (off, off, 90_000, false),
        ];
        for (prev, now, late, expected) in table {
            assert_eq!(should_reannounce(prev, now, late), expected, "{prev:?} {now:?} {late}");
        }
    }
}
