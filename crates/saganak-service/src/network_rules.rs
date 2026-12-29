//! Which transfers may run on the network the device is on, by the rules in settings.

use saganak_domain::network::{NetColumn, TransferKind};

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
        let blocked = state.blocked_by(&self.settings.borrow().rule(kind));
        if blocked.is_empty() {
            Hold::None
        } else {
            Hold::Rule(blocked)
        }
    }

    pub(crate) fn network_permits(&self, kind: TransferKind) -> bool {
        self.transfer_hold(kind) == Hold::None
    }
}
