//! Files for paired devices: whether they may go now, offering them and taking them back.

use std::net::Ipv4Addr;

use saganak_domain::network::TransferKind;

use crate::service::Inner;

impl Inner {
    /// Whether files may go to or come from the device at `peer` on this network.
    pub(crate) fn device_files_allowed(&self, kind: TransferKind, peer: Option<Ipv4Addr>) -> bool {
        self.network_permits(kind)
            || (self.settings.borrow().local_over_hotspot && peer.is_some_and(|ip| self.platform.on_hotspot(ip)))
    }
}
