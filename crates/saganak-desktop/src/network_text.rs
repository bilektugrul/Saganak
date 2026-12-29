//! The words for the network rules: transfers, networks and what waits for which.

use saganak_domain::network::{NetColumn, NetworkRule, TransferKind};
use saganak_i18n::texts;

/// The networks that keep something waiting.
pub fn hold_text(columns: &[NetColumn]) -> String {
    let names: Vec<String> = columns
        .iter()
        .map(|c| texts().get(saganak_service::column_key(*c), &[]))
        .collect();
    names.join(", ")
}

pub fn row_name(kind: TransferKind) -> String {
    let key = match kind {
        TransferKind::Web => "rule_web",
        TransferKind::Torrent => "rule_torrent",
        TransferKind::Share => "rule_share",
        TransferKind::Receive => "rule_receive",
        TransferKind::Send => "rule_send",
    };
    texts().get(key, &[])
}

pub fn column_title(column: NetColumn) -> String {
    let key = match column {
        NetColumn::Wired => "rule_column_wired",
        NetColumn::Wifi => "rule_column_wifi",
        NetColumn::Cellular => "rule_column_cellular",
        NetColumn::Public => "rule_column_public",
        NetColumn::Metered => "rule_column_metered",
    };
    texts().get(key, &[])
}

/// A download's own rule in a few words.
pub fn own_rule(rule: &NetworkRule) -> String {
    if rule.everywhere() {
        return texts().get("rule_everywhere", &[]);
    }
    let names: Vec<String> = NetColumn::ALL
        .iter()
        .filter(|c| rule.allows(**c))
        .map(|c| column_title(*c))
        .collect();
    names.join(", ")
}
