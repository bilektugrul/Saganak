//! The table of the network rules, and what a held download shows.

use std::cell::RefCell;
use std::rc::Rc;

use saganak_domain::network::{NetColumn, NetType, NetworkState, TransferKind};
use saganak_domain::settings::{Settings, ThemeMode};
use slint::private_unstable_api::re_exports::{AccessibilityAction, AccessibleRole, AccessibleStringProperty};
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use super::{fill_settings, item, open_dark, open_settings, save, settle, spoken};
use crate::app::network_rules::System;
use crate::app::settings_page::cat;
use crate::{DetailState, SettingsState};

pub(super) const HOME: NetworkState = NetworkState {
    connected: true,
    unmetered: true,
    kind: Some(NetType::Wifi),
    public: false,
};

pub(super) fn fill(st: &SettingsState<'_>, s: &Settings, now: NetworkState) {
    let windows = System {
        public: true,
        metered: true,
    };
    crate::app::network_rules::fill(st, s, now, windows);
}

#[test]
fn renders_the_network_rules() {
    let _main = open_dark();
    let (window, w) = open_settings(ThemeMode::Dark, fill_settings);
    let st = w.global::<SettingsState>();
    st.set_category(cat::SPEED);
    let mut s = Settings::default();
    s.set_cell(TransferKind::Web, NetColumn::Public, false);
    let cafe = NetworkState { public: true, ..HOME };
    fill(&st, &s, cafe);
    save(&window, "network-rules.png", 1000, 620);
    let phone = NetworkState {
        unmetered: false,
        kind: Some(NetType::Cellular),
        ..HOME
    };
    fill(&st, &s, phone);
    save(&window, "network-rules-mobile.png", 1000, 620);
    save(&window, "network-rules-narrow.png", 680, 720);
    w.global::<crate::Locale>().set_rtl(true);
    save(&window, "network-rules-rtl.png", 1000, 620);
}

#[cfg(feature = "torrent")]
#[test]
fn the_network_rules_answer_keys() {
    use slint::platform::Key;

    use super::press;

    let _main = open_dark();
    let (window, w) = open_settings(ThemeMode::Dark, fill_settings);
    let st = w.global::<SettingsState>();
    fill(&st, &Settings::default(), HOME);
    st.set_category(cat::SPEED);
    let calls = Rc::new(RefCell::new(Vec::new()));
    let log = Rc::clone(&calls);
    st.on_set_cell(move |kind, column, on| log.borrow_mut().push((kind, column, on)));
    settle(&window, 100);
    w.invoke_restore_focus();
    settle(&window, 50);
    // The search, Reset, the speed limit, then the table as a whole.
    for key in [
        Key::Tab,
        Key::Tab,
        Key::Tab,
        Key::Tab,
        Key::RightArrow,
        Key::DownArrow,
        Key::Space,
    ] {
        press(&window, key);
    }
    for key in [Key::End, Key::RightArrow, Key::Space, Key::DownArrow, Key::Space] {
        press(&window, key);
    }
    w.global::<crate::Locale>().set_rtl(true);
    for key in [Key::Home, Key::UpArrow, Key::LeftArrow, Key::Space] {
        press(&window, key);
    }
    save(&window, "network-rules-focus.png", 1000, 620);
    let metered = 4;
    assert_eq!(
        *calls.borrow(),
        [(1, 1, false), (1, metered, false), (2, metered, true), (1, 1, false)]
    );
}

#[test]
fn a_screen_reader_finds_every_cell_of_the_network_rules() {
    let _main = open_dark();
    let (window, w) = open_settings(ThemeMode::Dark, fill_settings);
    let st = w.global::<SettingsState>();
    fill(&st, &Settings::default(), HOME);
    st.set_category(cat::SPEED);
    let calls = Rc::new(RefCell::new(Vec::new()));
    let log = Rc::clone(&calls);
    st.on_set_cell(move |kind, column, on| log.borrow_mut().push((kind, column, on)));
    settle(&window, 100);
    let boxes = spoken::all(w.window(), AccessibleRole::Checkbox);
    let labels: Vec<String> = boxes
        .iter()
        .map(|b| spoken::text(b, AccessibleStringProperty::Label))
        .collect();
    let expected: Vec<String> = st
        .get_rule_rows()
        .iter()
        .flat_map(|r| r.cells.iter().map(|c| c.label.to_string()).collect::<Vec<_>>())
        .collect();
    assert_eq!(labels, expected);
    let here = |i: usize| spoken::text(&boxes[i], AccessibleStringProperty::Description);
    assert_eq!(here(0), "", "it isn't a wired network");
    assert_ne!(here(1), "", "it is a Wi-Fi");
    boxes[1].accessible_action(&AccessibilityAction::Default);
    assert_eq!(*calls.borrow(), [(0, 1, false)]);
}

#[test]
fn a_held_download_says_why_and_what_can_be_done() {
    let (window, app) = open_dark();
    let d = item(
        5,
        "held.bin",
        saganak_domain::download::Status::WaitingNetwork,
        8 << 20,
        4 << 20,
    );
    let f = crate::list::Formats {
        decimal: '.',
        bits: false,
        units: super::tr_units(),
    };
    let mut row = crate::app::ui_row(&d, None, false, true, &f);
    row.hold = "genel ağ".into();
    app.set_rows(ModelRc::new(VecModel::from(vec![row])));
    app.set_selected_id(5);
    let state = app.global::<DetailState>();
    crate::app::details::fill(&state, &d, None, &f, r"C:\Downloads");
    settle(&window, 50);
    let calls = Rc::new(RefCell::new(Vec::<String>::new()));
    let log = Rc::clone(&calls);
    state.on_act(move |action| log.borrow_mut().push(action.into()));
    let label = |b: &_| spoken::text(b, AccessibleStringProperty::Label);
    let before: Vec<String> = spoken::all(app.window(), AccessibleRole::Button)
        .iter()
        .map(label)
        .collect();
    let added = || {
        let mut buttons = spoken::all(app.window(), AccessibleRole::Button);
        buttons.retain(|b| !before.contains(&label(b)));
        buttons
    };
    let press_all = || {
        for b in added() {
            b.accessible_action(&AccessibilityAction::Default);
        }
    };
    state.set_hold("genel ağ".into());
    state.set_hold_kind("Web'den indirme".into());
    save(&window, "network-held.png", 1180, 760);
    press_all();
    assert_eq!(calls.take(), ["run-anyway", "network-rules"]);
    state.set_hold_own(true);
    state.set_own_rule("Wi-Fi".into());
    save(&window, "network-held-own.png", 1180, 760);
    press_all();
    assert_eq!(calls.take(), ["run-anyway", "follow-rule", "follow-rule"]);
    state.set_hold_own(false);
    state.set_own_rule("".into());
    state.set_hold_sharing(true);
    settle(&window, 50);
    press_all();
    assert_eq!(calls.take(), ["network-rules"], "sharing has no way around the rule");
}
