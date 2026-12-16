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

/// Which connections a download may use.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NetworkRule {
    /// Wait on metered (capped) connections.
    pub avoid_metered: bool,
    pub types: BTreeSet<NetType>,
}

impl Default for NetworkRule {
    fn default() -> Self {
        Self {
            avoid_metered: false,
            types: NetType::ALL.iter().copied().collect(),
        }
    }
}

/// The connection right now, as the platform reports it. `kind` is `None` when it can't be told (a VPN, for example).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NetworkState {
    pub connected: bool,
    pub unmetered: bool,
    pub kind: Option<NetType>,
}

impl NetworkState {
    /// An unknown kind passes the kind check.
    pub fn allows(&self, rule: &NetworkRule) -> bool {
        self.connected
            && (!rule.avoid_metered || self.unmetered)
            && self.kind.is_none_or(|kind| rule.types.contains(&kind))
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
            avoid_metered: false,
            types: BTreeSet::from([NetType::Wired]),
        };
        assert!(state(Some(NetType::Wired), true).allows(&wired_only));
        assert!(!state(Some(NetType::Wifi), true).allows(&wired_only));
        assert!(state(None, true).allows(&wired_only));
        let offline = NetworkState {
            connected: false,
            unmetered: true,
            kind: Some(NetType::Wired),
        };
        assert!(!offline.allows(&wired_only));
    }
}
