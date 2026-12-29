//! Files that go from one device to another: the box that sends them, their offers and how far they are, drawn without
//! a screen.

use std::cell::RefCell;
use std::rc::Rc;

use saganak_domain::requests::{
    IncomingRequest, RequestId, RequestKind, RequestState, Sender, SenderKind, SentOffer, SentRequest, SentState,
};
use saganak_domain::settings::ThemeMode;
use saganak_service::{Device, DeviceKind, SendingStats};
use slint::platform::Key;
use slint::private_unstable_api::re_exports::{AccessibilityAction, AccessibleRole, AccessibleStringProperty};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::{comma, forced_language, open_dark, pick, press, save, settle, spoken, tr_units};
use crate::app::requests::{Links, RowTexts, request_row};
use crate::app::send_files::device_choice;
use crate::app::sent::{Going, sent_row};
use crate::calendar::Names;
use crate::list::Formats;
use crate::{AppWindow, RequestRow, RequestsState, SendDeviceRow, SendFileRow, SendFilesState, SentRow};

const NOW: i64 = 1_798_300_000_000;

fn with_texts<T>(make: impl FnOnce(&RowTexts<'_>) -> T) -> T {
    let texts = saganak_i18n::Texts::new(forced_language().as_deref().unwrap_or("tr"));
    let names = Names::new(&texts);
    make(&RowTexts {
        texts: &texts,
        names: &names,
        now: NOW + 1000,
    })
}

const OFFER: SentOffer = SentOffer {
    files: 3,
    size: 4_000_000_000,
    done: 0,
    paused: false,
    failed: false,
};

fn sent(id: i64, state: SentState, offer: Option<SentOffer>, going: Going, error: Option<&str>) -> SentRow {
    let request = SentRequest {
        id,
        uid: id.to_string(),
        device_id: "a".into(),
        device_name: "Pixel 9".into(),
        created_at: NOW - 120_000,
        title: "holiday.mp4".into(),
        items: 3,
        state,
        tries: 0,
        next_try: None,
        error: error.map(str::to_owned),
        offer,
    };
    let formats = Formats {
        decimal: comma(),
        bits: false,
        units: tr_units(),
    };
    with_texts(|t| sent_row(&request, going, t, &formats))
}

fn going(connected: bool) -> Going {
    Going {
        stats: Some(SendingStats {
            done: 1_000_000_000,
            total: OFFER.size,
            speed: 100_000_000,
            connected,
        }),
        held: false,
    }
}

/// A row for everything that can become of offered files.
fn every_state() -> Vec<SentRow> {
    let accepted = |id, offer, going| sent(id, SentState::Accepted, Some(offer), going, None);
    let still = Going::default();
    let begun = SentOffer {
        done: 1_000_000_000,
        ..OFFER
    };
    let plain = |id, state, error| sent(id, state, Some(OFFER), still, error);
    let paused = SentOffer { paused: true, ..begun };
    let failed = SentOffer { failed: true, ..begun };
    let held = Going { held: true, ..still };
    vec![
        accepted(1, OFFER, going(true)),
        accepted(2, OFFER, still),
        accepted(3, begun, still),
        accepted(4, paused, still),
        accepted(5, begun, held),
        accepted(6, failed, still),
        plain(7, SentState::Queued, None),
        plain(8, SentState::Delivered, None),
        plain(9, SentState::Rejected, None),
        plain(10, SentState::Expired, None),
        plain(11, SentState::Failed, Some("changed")),
        plain(12, SentState::Done, None),
        plain(13, SentState::Stopped, None),
    ]
}

#[test]
fn a_row_tells_how_offered_files_go_and_what_can_be_done() {
    let told: Vec<_> = every_state()
        .iter()
        .map(|r| (r.state, r.can_cancel, r.can_stop, r.can_repeat, r.progress >= 0.0))
        .collect();
    assert_eq!(
        told,
        [
            (7, false, true, false, true),
            (0, false, true, false, true),
            (8, false, true, false, true),
            (9, false, true, false, true),
            (10, false, true, false, true),
            (13, false, false, true, false),
            (0, false, false, false, false),
            (2, true, false, false, false),
            (4, false, false, false, false),
            (5, false, false, false, false),
            (6, false, false, true, false),
            (11, false, false, false, false),
            (12, false, false, false, false),
        ]
    );
    let running = sent(1, SentState::Accepted, Some(OFFER), going(true), None);
    assert!((running.progress - 0.25).abs() < 0.001);
    assert_eq!(
        (running.more, running.left.is_empty(), running.speed.is_empty()),
        (2, false, false)
    );
    let links = sent(1, SentState::Accepted, None, Going::default(), None);
    assert_eq!((links.state, links.more, links.can_stop), (3, 0, false));
    assert_eq!((links.amount.as_str(), links.progress), ("", -1.0));
}

fn show_sent(app: &AppWindow, rows: Vec<SentRow>) {
    let st = app.global::<RequestsState>();
    st.set_history(true);
    st.set_sent(ModelRc::new(VecModel::from(rows)));
    app.set_section(4);
}

#[test]
fn a_sent_row_has_the_buttons_it_needs() {
    let (window, app) = open_dark();
    let calls = Rc::new(RefCell::new(Vec::<String>::new()));
    let st = app.global::<RequestsState>();
    let log = Rc::clone(&calls);
    st.on_stop_sent(move |id| log.borrow_mut().push(format!("stop {id}")));
    let log = Rc::clone(&calls);
    st.on_send_again(move |id| log.borrow_mut().push(format!("again {id}")));
    let log = Rc::clone(&calls);
    st.on_cancel_sent(move |id| log.borrow_mut().push(format!("cancel {id}")));
    let buttons = || {
        settle(&window, 50);
        spoken::all(app.window(), AccessibleRole::Button)
    };
    let label = |b: &_| spoken::text(b, AccessibleStringProperty::Label);
    let rows = every_state();
    show_sent(&app, vec![rows[11].clone()]);
    let before: Vec<String> = buttons().iter().map(label).collect();
    for place in [0, 5, 7] {
        show_sent(&app, vec![rows[place].clone()]);
        let added: Vec<_> = buttons().into_iter().filter(|b| !before.contains(&label(b))).collect();
        assert_eq!(added.len(), 1, "row {place}");
        added[0].accessible_action(&AccessibilityAction::Default);
    }
    assert_eq!(*calls.borrow(), ["stop 1", "again 6", "cancel 8"]);
}

#[test]
fn renders_the_files_being_sent() {
    let (window, app) = open_dark();
    show_sent(&app, Vec::new());
    let empty = save(&window, "files-sent-none.png", 1180, 900);
    show_sent(&app, every_state());
    assert_ne!(empty, save(&window, "files-sent.png", 1180, 900));
    save(&window, "files-sent-narrow.png", 720, 900);
    super::dress(&app, &super::desktop(ThemeMode::Light));
    let quiet = save(&window, "files-sent-light.png", 1180, 760);
    app.set_status_sending(2);
    let open = save(&window, "files-status-bar.png", 1180, 760);
    assert_ne!(quiet, open);

    let st = app.global::<RequestsState>();
    st.set_blocked_name("Pixel 9".into());
    let unreached = save(&window, "files-unreached.png", 1180, 760);
    st.set_blocked_firewall(true);
    let firewall = save(&window, "files-firewall.png", 1180, 760);
    assert!(
        open != unreached && unreached != firewall,
        "each has a strip of its own"
    );
    st.set_blocked_name(SharedString::new());

    app.set_drop_hover(true);
    let links = save(&window, "drop-links.png", 1180, 760);
    app.set_drop_files(3);
    assert_ne!(links, save(&window, "drop-files.png", 1180, 760));
    app.set_drop_hover(false);
    app.set_quit_sending(1);
    assert_ne!(open, save(&window, "quit-sending.png", 1180, 760));
}

fn offered(id: i64, count: usize) -> RequestRow {
    let request = IncomingRequest {
        id: RequestId(id),
        sender: Sender {
            kind: SenderKind::Device,
            key: "dev:a".into(),
            name: "Pixel 9".into(),
        },
        uid: Some("ab12".into()),
        received_at: NOW,
        answered_at: None,
        state: RequestState::Waiting,
        kind: RequestKind::Files,
        title: "holiday-1.mp4".into(),
        hosts: String::new(),
        items: u32::try_from(count).unwrap(),
        cookies: false,
        choose: false,
    };
    let links = Links {
        names: (1..=count).map(|n| format!("holiday-{n}.mp4 · 1 GB")).collect(),
        size: Some(format!("{count} GB")),
        ..Links::default()
    };
    with_texts(|t| request_row(&request, &links, false, false, t))
}

#[test]
fn renders_offered_files() {
    let (window, app) = open_dark();
    let row = offered(1, 40);
    assert_eq!((row.files, row.size.as_str(), row.browser), (40, "40 GB", false));
    assert_ne!(row.offer, "");
    let st = app.global::<RequestsState>();
    let show = |row: &RequestRow| {
        st.set_shown(row.clone());
        st.set_waiting(ModelRc::new(VecModel::from(vec![
            RequestRow {
                selected: true,
                ..row.clone()
            },
            offered(2, 1),
        ])));
    };
    st.set_count(2);
    st.set_selected_count(1);
    st.set_focused(1);
    st.set_place(r"D:\Downloads".into());
    st.set_free("212 GB".into());
    app.set_section(4);
    show(&row);
    let room = save(&window, "files-offered.png", 1180, 760);
    let full = RequestRow {
        no_room: pick("12 GB daha yer gerekiyor", "12 GB more room is needed").into(),
        ..row
    };
    show(&full);
    assert_ne!(room, save(&window, "files-no-room.png", 1180, 760));
    save(&window, "files-offered-narrow.png", 720, 760);
    super::dress(&app, &super::desktop(ThemeMode::Light));
    let closed = save(&window, "files-offered-light.png", 1180, 760);
    st.set_options_open(true);
    assert_ne!(closed, save(&window, "files-options.png", 1180, 760));
}

fn devices() -> Vec<SendDeviceRow> {
    let device = |id: &str, name: &str, files, seen_at| Device {
        id: id.into(),
        name: name.into(),
        kind: DeviceKind::Phone,
        address: None,
        seen_at,
        renamed: false,
        files,
    };
    [
        (device("a", "Pixel 9", Some(true), NOW - 1000), true),
        (device("b", "Tablet", None, NOW - 3_600_000), false),
        (device("c", "Galaxy", Some(false), NOW - 1000), true),
    ]
    .iter()
    .map(|(d, chosen)| device_choice(d, *chosen, "14:32".into(), NOW))
    .collect()
}

#[test]
fn the_box_sends_files_to_the_chosen_devices() {
    let rows = devices();
    let told: Vec<_> = rows.iter().map(|d| (d.near, d.old, d.chosen)).collect();
    assert_eq!(
        told,
        [(true, false, true), (false, false, false), (true, true, false)],
        "one with an older version can't be chosen"
    );
    let (window, app) = open_dark();
    let st = app.global::<SendFilesState>();
    let calls = Rc::new(RefCell::new(Vec::<String>::new()));
    let log = Rc::clone(&calls);
    st.on_toggle(move |id| log.borrow_mut().push(format!("toggle {id}")));
    let log = Rc::clone(&calls);
    st.on_send(move || log.borrow_mut().push("send".into()));
    let log = Rc::clone(&calls);
    st.on_cancel(move || log.borrow_mut().push("cancel".into()));
    st.set_devices(ModelRc::new(VecModel::from(rows)));
    st.set_open(true);
    save(&window, "send-files-empty.png", 1180, 760);
    press(&window, Key::Return);
    assert_eq!(calls.borrow().len(), 0, "there is nothing to send yet");

    let file = |name: &str, category| SendFileRow {
        name: name.into(),
        size: "1 GB".into(),
        category,
    };
    st.set_files(ModelRc::new(VecModel::from(vec![
        file("holiday.mp4", 1),
        file(&format!("{}.pdf", "a-very-long-name-".repeat(8)), 4),
    ])));
    st.set_size("2 GB".into());
    st.set_any_chosen(true);
    save(&window, "send-files.png", 1180, 760);
    save(&window, "send-files-narrow.png", 720, 560);
    let names = ["Pixel 9", "Tablet", "Galaxy"];
    let boxes: Vec<_> = spoken::all(app.window(), AccessibleRole::Checkbox)
        .into_iter()
        .filter(|b| {
            let label = spoken::text(b, AccessibleStringProperty::Label);
            names.iter().any(|n| label.starts_with(n))
        })
        .collect();
    assert_eq!(boxes.len(), 3);
    for b in &boxes {
        b.accessible_action(&AccessibilityAction::Default);
    }
    press(&window, Key::Return);
    st.set_too_many(true);
    settle(&window, 50);
    press(&window, Key::Return);
    press(&window, Key::Escape);
    assert_eq!(*calls.borrow(), ["toggle a", "toggle b", "send", "cancel"]);
    save(&window, "send-files-too-many.png", 1180, 760);
}
