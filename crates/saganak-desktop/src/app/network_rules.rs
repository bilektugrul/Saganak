//! The network rules: their table in the settings, and what they hold in the list and the details.

use std::collections::HashMap;
use std::rc::Rc;

use saganak_domain::download::{Download, DownloadId, NetworkChoice, Status};
use saganak_domain::network::{NetColumn, NetworkRule, NetworkState, TransferKind};
use saganak_domain::settings::Settings;
use saganak_domain::torrent::SeedStop;
use saganak_i18n::texts;
use saganak_service::{Hold, column_key, kind_of};
use slint::{Global, Model};

use super::settings_page::cat;
use super::{Presenter, keep_rows};
use crate::network_text::{column_title, hold_text, own_rule, row_name};
use crate::{DetailState, RuleCell, RuleColumn, RuleRow, SettingsJump, SettingsState};

/// What the system can tell about a network.
#[derive(Clone, Copy, Debug)]
pub struct System {
    pub public: bool,
    pub metered: bool,
}

/// One transfer's line of the table, with a tick for each shown column.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub kind: TransferKind,
    pub runs: bool,
    pub ticks: Vec<bool>,
}

fn shown() -> impl Iterator<Item = TransferKind> {
    let torrents = cfg!(feature = "torrent");
    TransferKind::SHOWN
        .iter()
        .copied()
        .filter(move |k| torrents || !matches!(k, TransferKind::Torrent | TransferKind::Share))
}

/// The columns worth showing. One with a changed cell always is: a rule nobody sees could hold downloads.
pub fn columns(s: &Settings, now: NetworkState, system: System) -> Vec<NetColumn> {
    let fresh = Settings::default();
    let fitting = now.columns();
    let changed = |c: NetColumn| shown().any(|k| s.rule(k).allows(c) != fresh.rule(k).allows(c));
    NetColumn::ALL
        .iter()
        .copied()
        .filter(|c| {
            let known = match c {
                NetColumn::Wired | NetColumn::Wifi => true,
                NetColumn::Cellular => false,
                NetColumn::Public => system.public,
                NetColumn::Metered => system.metered,
            };
            known || fitting.contains(c) || changed(*c)
        })
        .collect()
}

pub fn rows(s: &Settings, now: NetworkState, columns: &[NetColumn]) -> Vec<Row> {
    shown()
        .map(|kind| {
            let rule = s.rule(kind);
            // Files between devices need no internet.
            let local = matches!(kind, TransferKind::Receive | TransferKind::Send) && !now.connected;
            Row {
                kind,
                runs: local || now.allows(&rule),
                ticks: columns.iter().map(|c| rule.allows(*c)).collect(),
            }
        })
        .collect()
}

const fn is_connection(column: NetColumn) -> bool {
    matches!(column, NetColumn::Wired | NetColumn::Wifi | NetColumn::Cellular)
}

/// The rows that mobile data stops although it is ticked, as it is usually metered.
pub fn stopped_by_metered(rows: &[Row], columns: &[NetColumn]) -> Vec<TransferKind> {
    let place = |column| columns.iter().position(|c| *c == column);
    let (Some(mobile), Some(metered)) = (place(NetColumn::Cellular), place(NetColumn::Metered)) else {
        return Vec::new();
    };
    rows.iter()
        .filter(|r| r.ticks[mobile] && !r.ticks[metered])
        .map(|r| r.kind)
        .collect()
}

/// The rows without any connection ticked.
pub fn stopped_everywhere(rows: &[Row], columns: &[NetColumn]) -> Vec<TransferKind> {
    rows.iter()
        .filter(|r| !columns.iter().zip(&r.ticks).any(|(c, on)| is_connection(*c) && *on))
        .map(|r| r.kind)
        .collect()
}

fn note(rows: &[Row], columns: &[NetColumn]) -> String {
    let names = |kinds: Vec<TransferKind>| kinds.into_iter().map(row_name).collect::<Vec<_>>().join(", ");
    [
        ("rule_note_mobile", stopped_by_metered(rows, columns)),
        ("rule_note_nowhere", stopped_everywhere(rows, columns)),
    ]
    .into_iter()
    .filter(|(_, kinds)| !kinds.is_empty())
    .map(|(key, kinds)| texts().get(key, &[&names(kinds)]))
    .collect::<Vec<_>>()
    .join("\n")
}

fn now_text(now: NetworkState) -> String {
    let fitting = now.columns();
    if !now.connected {
        String::new()
    } else if fitting.is_empty() {
        texts().get("rule_now_unknown", &[])
    } else {
        let names: Vec<String> = fitting.iter().map(|c| texts().get(column_key(*c), &[])).collect();
        names.join(" · ")
    }
}

fn place<T: PartialEq>(all: &[T], item: &T) -> i32 {
    all.iter()
        .position(|x| x == item)
        .and_then(|i| i32::try_from(i).ok())
        .unwrap_or(0)
}

pub fn fill(st: &SettingsState<'_>, s: &Settings, now: NetworkState, system: System) {
    let columns = columns(s, now, system);
    let rows = rows(s, now, &columns);
    let fitting = if now.connected { now.columns() } else { Vec::new() };
    let shown: Vec<RuleColumn> = columns
        .iter()
        .map(|c| RuleColumn {
            title: column_title(*c).into(),
            fits: fitting.contains(c),
        })
        .collect();
    let kept = st.get_rule_rows();
    let lines: Vec<RuleRow> = rows
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let name = row_name(r.kind);
            let cells: Vec<RuleCell> = columns
                .iter()
                .zip(&r.ticks)
                .map(|(c, on)| RuleCell {
                    column: place(NetColumn::ALL, c),
                    on: *on,
                    label: texts().get("rule_cell", &[&name, &column_title(*c)]).into(),
                })
                .collect();
            let mut model = kept.row_data(i).map_or_default(|row| row.cells);
            let current = model.clone();
            keep_rows(&current, cells, |fresh| model = fresh);
            RuleRow {
                kind: place(TransferKind::ALL, &r.kind),
                name: name.into(),
                runs: r.runs,
                cells: model,
            }
        })
        .collect();
    let kinds = columns.iter().filter(|c| is_connection(**c)).count();
    st.set_rule_kinds(i32::try_from(kinds).unwrap_or(0));
    keep_rows(&st.get_rule_columns(), shown, |fresh| st.set_rule_columns(fresh));
    keep_rows(&kept, lines, |fresh| st.set_rule_rows(fresh));
    st.set_rule_now(now_text(now).into());
    st.set_rule_note(note(&rows, &columns).into());
}

const ANCHOR: &str = "speed-network-rules";

fn may_be_held(d: &Download) -> bool {
    d.status == Status::WaitingNetwork
        || d.torrent
            .as_ref()
            .is_some_and(|t| d.status == Status::Completed && t.seed_stop == Some(SeedStop::Metered))
}

impl Presenter {
    /// The networks whose rule holds a download, in words; empty when none does.
    fn hold_words(&self, id: DownloadId) -> String {
        match self.service.network_hold(id) {
            Hold::Rule(columns) => hold_text(&columns),
            Hold::None | Hold::Offline => String::new(),
        }
    }

    /// Works out what holds the waiting downloads before their rows are made.
    pub(super) fn note_holds(&self) {
        let waiting: Vec<DownloadId> = {
            let s = self.state.borrow();
            s.items.iter().filter(|d| may_be_held(d)).map(|d| d.id).collect()
        };
        let holds: HashMap<DownloadId, String> = waiting.into_iter().map(|id| (id, self.hold_words(id))).collect();
        self.state.borrow_mut().holds = holds;
    }

    pub(super) fn show_hold(&self, s: &DetailState<'_>, d: &Download) {
        let hold = self.hold_words(d.id);
        let finished = matches!(d.status, Status::Completed | Status::Seeding);
        let own = match &d.network {
            NetworkChoice::Own(rule) if !finished => Some(rule),
            _ => None,
        };
        let kind = if finished { TransferKind::Share } else { kind_of(d) };
        s.set_hold_kind(row_name(kind).into());
        s.set_hold_sharing(finished && !hold.is_empty());
        s.set_hold_own(own.is_some());
        s.set_own_rule(own.map_or_default(own_rule).into());
        s.set_hold(hold.into());
    }

    /// The reasons change with the network although the downloads go on waiting.
    pub(super) fn network_changed(self: &Rc<Self>) {
        self.queue_refresh();
        self.forget_external_ip();
        if let Some(w) = self.settings_window() {
            self.show_network_rules(&SettingsState::get(&w));
        }
    }

    pub(super) fn show_network_rules(&self, st: &SettingsState<'_>) {
        let system = System {
            public: crate::os::network::tells_public(),
            metered: crate::os::network::tells_metered(),
        };
        let now = *self.service.watch_network().borrow();
        fill(st, &self.settings.borrow(), now, system);
    }

    pub(super) fn set_rule_cell(&self, kind: i32, column: i32, on: bool) {
        let kind = usize::try_from(kind).ok().and_then(|i| TransferKind::ALL.get(i));
        let column = usize::try_from(column).ok().and_then(|i| NetColumn::ALL.get(i));
        if let (Some(kind), Some(column)) = (kind, column) {
            self.service.update_settings(|s| s.set_cell(*kind, *column, on));
        }
    }

    pub(super) fn rule_action(self: &Rc<Self>, ids: &[DownloadId], action: &str) {
        let choice = match action {
            "run-anyway" => NetworkChoice::Own(NetworkRule::default()),
            "follow-rule" => NetworkChoice::default(),
            "network-rules" => {
                self.open_network_rules();
                return;
            }
            _ => return,
        };
        for &id in ids {
            let held = matches!(self.service.network_hold(id), Hold::Rule(_))
                && self.download(id).is_some_and(|d| d.status == Status::WaitingNetwork);
            if action == "follow-rule" || held {
                self.service.set_network(id, choice.clone());
            }
        }
    }

    fn open_network_rules(self: &Rc<Self>) {
        self.open_settings(Some(cat::SPEED));
        if let Some(w) = self.settings_window().filter(|w| !w.get_boxed()) {
            SettingsJump::get(&w).invoke_open(cat::SPEED, ANCHOR.into(), "".into());
        }
    }
}

#[cfg(test)]
mod tests {
    use saganak_domain::network::NetType;

    use super::*;

    const WIRED: NetworkState = NetworkState {
        connected: true,
        unmetered: true,
        kind: Some(NetType::Wired),
        public: false,
    };
    const WINDOWS: System = System {
        public: true,
        metered: true,
    };
    const MACOS: System = System {
        public: false,
        metered: false,
    };

    #[test]
    fn columns_follow_the_system_the_network_and_the_changes() {
        use NetColumn::{Cellular, Metered, Public, Wifi, Wired};
        let mut s = Settings::default();
        assert_eq!(columns(&s, WIRED, WINDOWS), [Wired, Wifi, Public, Metered]);
        assert_eq!(columns(&s, WIRED, MACOS), [Wired, Wifi]);
        let mobile = NetworkState {
            kind: Some(NetType::Cellular),
            ..WIRED
        };
        assert_eq!(columns(&s, mobile, MACOS), [Wired, Wifi, Cellular]);
        s.set_cell(TransferKind::Web, Public, false);
        assert_eq!(columns(&s, WIRED, MACOS), [Wired, Wifi, Public]);
    }

    #[test]
    fn the_table_says_what_runs_and_what_cannot() {
        let mut s = Settings::default();
        s.set_cell(TransferKind::Web, NetColumn::Metered, false);
        s.set_cell(TransferKind::Web, NetColumn::Wired, false);
        let mobile = NetworkState {
            kind: Some(NetType::Cellular),
            ..WIRED
        };
        let shown = columns(&s, mobile, WINDOWS);
        let web = |now| rows(&s, now, &shown).swap_remove(0);
        assert_eq!(web(WIRED).ticks, [false, true, true, true, false]);
        assert!(!web(WIRED).runs && web(mobile).runs);
        let offline = NetworkState {
            connected: false,
            ..mobile
        };
        assert!(!web(offline).runs);
        assert_eq!(stopped_by_metered(&[web(mobile)], &shown), [TransferKind::Web]);
        assert_eq!(stopped_everywhere(&[web(mobile)], &shown), []);
        s.set_cell(TransferKind::Web, NetColumn::Wifi, false);
        let shown = columns(&s, WIRED, WINDOWS);
        let table = rows(&s, WIRED, &shown);
        assert_eq!(stopped_by_metered(&table, &shown), [], "mobile data isn't shown");
        assert_eq!(stopped_everywhere(&table, &shown), [TransferKind::Web]);
    }

    #[test]
    fn files_between_devices_need_no_internet() {
        let offline = NetworkState {
            connected: false,
            ..WIRED
        };
        let runs = |now| -> Vec<TransferKind> {
            let rows = rows(&Settings::default(), now, NetColumn::ALL);
            rows.iter().filter(|r| r.runs).map(|r| r.kind).collect()
        };
        assert_eq!(runs(offline), [TransferKind::Receive, TransferKind::Send]);
        assert!(runs(WIRED).ends_with(&[TransferKind::Receive, TransferKind::Send]));
    }
}
