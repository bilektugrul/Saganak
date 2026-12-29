//! What the network rules hold: the reasons the list and the details show, and what to do about them.

use std::collections::HashMap;
use std::rc::Rc;

use saganak_domain::download::{Download, DownloadId, NetworkChoice, Status};
use saganak_domain::network::{NetworkRule, TransferKind};
use saganak_domain::torrent::SeedStop;
use saganak_service::{Hold, kind_of};
use slint::Global;

use super::Presenter;
use super::settings_page::cat;
use crate::network_text::{hold_text, own_rule, row_name};
use crate::{DetailState, SettingsJump};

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
            let waits = self.download(id).is_some_and(|d| d.status == Status::WaitingNetwork);
            if action == "follow-rule" || waits {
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
