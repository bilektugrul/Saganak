//! Which transfers may run on the network the device is on, by the rules in settings.

use saganak_domain::download::Download;
use saganak_domain::network::{NetColumn, NetworkRule, NetworkState, TransferKind};
use saganak_domain::settings::Settings;
use tokio::sync::watch;

use crate::service::Inner;

/// What keeps a transfer waiting.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Hold {
    #[default]
    None,
    Offline,
    /// The columns of its rule that fit the network and are off.
    Rule(Vec<NetColumn>),
}

impl Hold {
    fn by(state: NetworkState, rule: &NetworkRule) -> Self {
        let blocked = state.blocked_by(rule);
        if blocked.is_empty() {
            Self::None
        } else {
            Self::Rule(blocked)
        }
    }
}

/// Wakes when the answer to whether a transfer may run can have changed. Made before the answer is read, so no change
/// in between is missed.
pub(crate) struct RuleWatch {
    network: Option<watch::Receiver<NetworkState>>,
    settings: Option<watch::Receiver<Settings>>,
    edits: Option<watch::Receiver<u64>>,
}

impl RuleWatch {
    pub(crate) async fn changed(&mut self) {
        tokio::select! {
            () = changed(&mut self.network) => {}
            () = changed(&mut self.settings) => {}
            () = changed(&mut self.edits) => {}
        }
    }
}

/// One whose sender is gone never changes again, which must not wake the others over and over.
async fn changed<T>(receiver: &mut Option<watch::Receiver<T>>) {
    if let Some(r) = receiver
        && r.changed().await.is_ok()
    {
        return;
    }
    *receiver = None;
    std::future::pending().await
}

pub(crate) const fn kind_of(d: &Download) -> TransferKind {
    if d.torrent.is_some() {
        TransferKind::Torrent
    } else {
        TransferKind::Web
    }
}

pub(crate) const fn column_key(column: NetColumn) -> &'static str {
    match column {
        NetColumn::Wired => "net_hold_wired",
        NetColumn::Wifi => "net_hold_wifi",
        NetColumn::Cellular => "net_hold_cellular",
        NetColumn::Public => "net_hold_public",
        NetColumn::Metered => "net_hold_metered",
    }
}

impl Inner {
    pub(crate) fn watch_rules(&self) -> RuleWatch {
        RuleWatch {
            network: Some(self.network.clone()),
            settings: Some(self.settings.subscribe()),
            edits: Some(self.rule_edits.subscribe()),
        }
    }

    /// What keeps this download from running now.
    pub(crate) fn hold_of(&self, d: &Download) -> Hold {
        let state = *self.network.borrow();
        if !state.connected {
            return Hold::Offline;
        }
        Hold::by(state, &self.rule_for(d))
    }
}

#[cfg_attr(not(feature = "torrent"), allow(dead_code))]
impl Inner {
    /// Files between devices go over the local network, so they need no connection to the internet.
    pub(crate) fn transfer_hold(&self, kind: TransferKind) -> Hold {
        let state = *self.network.borrow();
        if !state.connected {
            match kind {
                TransferKind::Web | TransferKind::Torrent => return Hold::Offline,
                TransferKind::Receive | TransferKind::Send => return Hold::None,
                TransferKind::Share => {}
            }
        }
        Hold::by(state, &self.settings.borrow().rule(kind))
    }

    pub(crate) fn network_permits(&self, kind: TransferKind) -> bool {
        self.transfer_hold(kind) == Hold::None
    }
}
