use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

text_enum! {
    /// The kind of connection; downloads run only on the kinds a rule allows.
    pub enum NetType {
        Wired = "WIRED",
        Wifi = "WIFI",
        Cellular = "CELLULAR",
    }
}

text_enum! {
    /// What the network rules tell apart.
    pub enum TransferKind {
        Web = "WEB",
        Torrent = "TORRENT",
        Share = "SHARE",
        Receive = "RECEIVE",
        Send = "SEND",
    }
}

impl TransferKind {
    /// The rows of the rules table; the others have nothing to rule over yet.
    pub const SHOWN: &'static [Self] = &[Self::Web, Self::Torrent, Self::Share];
}

text_enum! {
    /// What can fit a network: one of the first three, and any of the others.
    pub enum NetColumn {
        Wired = "WIRED",
        Wifi = "WIFI",
        Cellular = "CELLULAR",
        Public = "PUBLIC",
        Metered = "METERED",
    }
}

impl From<NetType> for NetColumn {
    fn from(kind: NetType) -> Self {
        match kind {
            NetType::Wired => Self::Wired,
            NetType::Wifi => Self::Wifi,
            NetType::Cellular => Self::Cellular,
        }
    }
}

impl NetColumn {
    const fn net_type(self) -> Option<NetType> {
        match self {
            Self::Wired => Some(NetType::Wired),
            Self::Wifi => Some(NetType::Wifi),
            Self::Cellular => Some(NetType::Cellular),
            Self::Public | Self::Metered => None,
        }
    }
}

/// Which connections a transfer may use.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NetworkRule {
    /// Wait on metered (capped) connections.
    pub avoid_metered: bool,
    /// Wait on networks the system calls public.
    pub avoid_public: bool,
    pub types: BTreeSet<NetType>,
}

impl Default for NetworkRule {
    fn default() -> Self {
        Self {
            avoid_metered: false,
            avoid_public: false,
            types: NetType::ALL.iter().copied().collect(),
        }
    }
}

impl NetworkRule {
    pub fn allows(&self, column: NetColumn) -> bool {
        match column.net_type() {
            Some(kind) => self.types.contains(&kind),
            None if column == NetColumn::Metered => !self.avoid_metered,
            None => !self.avoid_public,
        }
    }

    pub fn set(&mut self, column: NetColumn, on: bool) {
        match column.net_type() {
            Some(kind) if on => {
                self.types.insert(kind);
            }
            Some(kind) => {
                self.types.remove(&kind);
            }
            None if column == NetColumn::Metered => self.avoid_metered = !on,
            None => self.avoid_public = !on,
        }
    }

    /// Whether it lets everything through.
    pub fn everywhere(&self) -> bool {
        *self == Self::default()
    }
}

/// The connection right now, as the platform reports it. `kind` is `None` when it can't be told (a VPN, for example).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NetworkState {
    pub connected: bool,
    pub unmetered: bool,
    pub kind: Option<NetType>,
    /// The system calls it a public network; `false` where it can't be told.
    pub public: bool,
}

impl NetworkState {
    /// The columns that fit it, connected or not. An unknown kind fits none.
    pub fn columns(&self) -> Vec<NetColumn> {
        let public = self.public.then_some(NetColumn::Public);
        let metered = (!self.unmetered).then_some(NetColumn::Metered);
        self.kind
            .map(NetColumn::from)
            .into_iter()
            .chain(public)
            .chain(metered)
            .collect()
    }

    /// The columns of `rule` that keep a transfer waiting here.
    pub fn blocked_by(&self, rule: &NetworkRule) -> Vec<NetColumn> {
        self.columns().into_iter().filter(|c| !rule.allows(*c)).collect()
    }

    pub fn allows(&self, rule: &NetworkRule) -> bool {
        self.connected && self.blocked_by(rule).is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(kind: Option<NetType>, unmetered: bool) -> NetworkState {
        NetworkState {
            connected: true,
            unmetered,
            kind,
            public: false,
        }
    }

    #[test]
    fn metered_connection_waits_only_when_avoided() {
        let avoid = NetworkRule {
            avoid_metered: true,
            ..NetworkRule::default()
        };
        assert!(state(Some(NetType::Wifi), false).allows(&NetworkRule::default()));
        assert!(!state(Some(NetType::Wifi), false).allows(&avoid));
        assert!(state(Some(NetType::Wifi), true).allows(&avoid));
    }

    #[test]
    fn unchecked_kind_waits_and_unknown_kind_passes() {
        let wired_only = NetworkRule {
            types: BTreeSet::from([NetType::Wired]),
            ..NetworkRule::default()
        };
        assert!(state(Some(NetType::Wired), true).allows(&wired_only));
        assert!(!state(Some(NetType::Wifi), true).allows(&wired_only));
        assert!(state(None, true).allows(&wired_only));
        let offline = NetworkState {
            connected: false,
            unmetered: true,
            kind: Some(NetType::Wired),
            public: false,
        };
        assert!(!offline.allows(&wired_only));
    }

    #[test]
    fn every_fitting_column_must_be_on() {
        let here = NetworkState {
            public: true,
            ..state(Some(NetType::Wifi), false)
        };
        assert_eq!(here.columns(), [NetColumn::Wifi, NetColumn::Public, NetColumn::Metered]);
        for column in NetColumn::ALL.iter().copied() {
            let mut rule = NetworkRule::default();
            assert!(rule.allows(column) && here.allows(&rule));
            rule.set(column, false);
            let blocked: Vec<NetColumn> = here.columns().into_iter().filter(|c| *c == column).collect();
            assert!(!rule.allows(column) && !rule.everywhere());
            assert_eq!(here.blocked_by(&rule), blocked, "{column:?}");
            rule.set(column, true);
            assert!(rule.everywhere());
        }
    }

    #[test]
    fn columns_need_no_connection() {
        let gone = NetworkState {
            connected: false,
            ..state(None, false)
        };
        assert_eq!(gone.columns(), [NetColumn::Metered], "an unknown kind fits none");
        assert!(!gone.allows(&NetworkRule::default()));
    }
}
