//! Files that go from one device to another: the window that sends them, their offers and how far they are, drawn without
//! a screen.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

use saganak_domain::requests::{
    FileState, IncomingRequest, RequestId, RequestKind, RequestState, Sender, SenderKind, SentFile, SentOffer,
    SentRequest, SentState,
};
use saganak_domain::settings::{Settings, ThemeMode};
use saganak_service::{Device, DeviceKind, SendingStats};
use slint::platform::Key;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::private_unstable_api::re_exports::{AccessibilityAction, AccessibleRole, AccessibleStringProperty};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use super::{
    SECOND, chord, comma, desktop, forced_language, language, open, open_dark, pick, press, save, settle, spoken,
    tr_units,
};
use crate::app::requests::{Links, RowTexts, request_row};
use crate::app::send_files::device_choice;
use crate::app::sends::row;
use crate::app::share_window::fill;
use crate::calendar::Names;
use crate::list::Formats;
use crate::list::sends::{Going, Sending};
use crate::{
    AppWindow, DevicesState, RequestRow, RequestsState, SendDeviceRow, SendFileRow, SendFilesState, SendState,
    ShareWindow,
};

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
    on_hold: false,
};

fn sending(id: i64, state: SentState, offer: SentOffer, going: Going, error: Option<&str>) -> Sending {
    let request = SentRequest {
        id,
        uid: id.to_string(),
        device_id: "a".into(),
        device_name: "Pixel 9".into(),
        created_at: NOW - 120_000,
        title: "holiday.mp4".into(),
        items: offer.files,
        state,
        tries: 0,
        next_try: None,
        error: error.map(str::to_owned),
        offer: Some(offer),
    };
    Sending::new(request, going)
}

fn formats() -> Formats<'static> {
    Formats {
        decimal: comma(),
        bits: false,
        units: tr_units(),
    }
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

/// Everything that can become of offered files.
fn every_state() -> Vec<Sending> {
    let accepted = |id, offer, going| sending(id, SentState::Accepted, offer, going, None);
    let still = Going::default();
    let begun = SentOffer {
        done: 1_000_000_000,
        ..OFFER
    };
    let plain = |id, state, error| sending(id, state, OFFER, still, error);
    let there = SentOffer { paused: true, ..begun };
    let here = SentOffer { on_hold: true, ..begun };
    let failed = SentOffer { failed: true, ..begun };
    let held = Going { held: true, ..still };
    vec![
        accepted(1, OFFER, going(true)),
        accepted(2, OFFER, still),
        accepted(3, begun, still),
        accepted(4, there, still),
        accepted(5, begun, held),
        accepted(6, failed, still),
        plain(7, SentState::Queued, None),
        plain(8, SentState::Delivered, None),
        plain(9, SentState::Rejected, None),
        plain(10, SentState::Expired, None),
        plain(11, SentState::Failed, Some("changed")),
        plain(12, SentState::Done, None),
        plain(13, SentState::Stopped, None),
        accepted(14, here, still),
    ]
}

#[test]
fn a_row_tells_what_is_sent_and_to_whom() {
    let (_window, _app) = open_dark();
    let running = row(&every_state()[0], false, &formats());
    assert_eq!(
        (running.id, running.between, running.files, running.device.as_str()),
        (-2, 1, 3, "Pixel 9")
    );
    assert_ne!(running.name, "holiday.mp4", "it tells of the other files");
    assert!(running.name.contains("holiday.mp4"));
    assert_eq!(running.speed, "", "nothing is downloaded");
    assert_ne!(running.up_speed, "");
    assert_ne!(running.eta, "");
    assert!((running.progress - 0.25).abs() < 0.001);
    let one = SentOffer { files: 1, ..OFFER };
    let one = sending(1, SentState::Delivered, one, Going::default(), None);
    let one = row(&one, true, &formats());
    assert_eq!(
        (one.name.as_str(), one.up_speed.as_str(), one.eta.as_str()),
        ("holiday.mp4", "", "")
    );
    assert!(one.selected);
}

/// Puts these in the list, as the presenter does.
fn show_sent(app: &AppWindow, sends: &[Sending]) {
    let rows: Vec<_> = sends.iter().map(|x| row(x, false, &formats())).collect();
    let counts = crate::list::counts(sends.iter().map(|x| &x.entry), &BTreeSet::new());
    app.set_rows(ModelRc::new(VecModel::from(rows)));
    crate::app::sidebar::paint_counts(app, &counts, &counts, 0, &[], None);
    app.set_section(0);
}

#[test]
fn a_screen_reader_hears_the_device_and_the_reason() {
    let (window, app) = open_dark();
    let told: Vec<String> = every_state()
        .iter()
        .map(|x| {
            show_sent(&app, std::slice::from_ref(x));
            settle(&window, 50);
            let rows = spoken::all(app.window(), AccessibleRole::ListItem);
            assert_eq!(rows.len(), 1);
            spoken::text(&rows[0], AccessibleStringProperty::Description)
        })
        .collect();
    for text in &told {
        assert!(text.contains("Pixel 9"), "{text}");
    }
    let parts = |n: usize| told[n].split(" · ").count();
    assert_eq!(parts(2), parts(3) + 1, "why it waits, which pausing there doesn't need");
    assert_eq!(parts(10), parts(8) + 1, "why it failed, which a rejection doesn't need");
}

#[test]
fn the_sidebar_shows_what_goes_between_devices() {
    let (window, app) = open_dark();
    let calls = Rc::new(RefCell::new(Vec::new()));
    let log = Rc::clone(&calls);
    app.on_set_between(move |i| log.borrow_mut().push(i));
    let tabs = || {
        settle(&window, 50);
        spoken::all(app.window(), AccessibleRole::Tab)
    };
    let count = |sent: i32, received: i32| {
        app.set_between_counts(ModelRc::new(VecModel::from(vec![sent, received])));
    };
    count(0, 0);
    let none = tabs().len();
    count(4, 0);
    assert_eq!(tabs().len(), none + 1);
    count(4, 7);
    let press = |ending: &str| {
        let found: Vec<_> = tabs()
            .into_iter()
            .filter(|t| spoken::text(t, AccessibleStringProperty::Label).ends_with(ending))
            .collect();
        assert_eq!(found.len(), 1, "{ending}");
        found[0].accessible_action(&AccessibilityAction::Default);
    };
    press(", 4");
    press(", 7");
    app.set_between_filter(1);
    press(", 7");
    assert_eq!(*calls.borrow(), [0, 1, -1]);
    count(0, 0);
    assert_eq!(tabs().len(), none + 1, "the chosen one stays");
}

#[test]
fn the_menu_of_what_is_sent_offers_what_can_be_done() {
    let (window, app) = open_dark();
    let picked = Rc::new(RefCell::new(Vec::<String>::new()));
    let log = Rc::clone(&picked);
    app.on_row_menu(move |id, action| log.borrow_mut().push(format!("{id} {action}")));
    app.set_selected_count(0);
    let all = every_state();
    let choose = |x: &Sending, downs: usize| {
        show_sent(&app, std::slice::from_ref(x));
        app.set_focused_row(0);
        app.invoke_restore_focus();
        press(&window, Key::Menu);
        for _ in 0..downs {
            press(&window, Key::DownArrow);
        }
        press(&window, Key::Return);
        std::mem::take(&mut *picked.borrow_mut())
    };
    // Those that can't be chosen are passed over, and several files have no "Open".
    assert_eq!(choose(&all[0], 0), ["-2 folder"]);
    assert_eq!(choose(&all[0], 1), ["-2 pause"]);
    assert_eq!(choose(&all[0], 2), ["-2 stop"]);
    assert_eq!(choose(&all[13], 1), ["-15 resume"]);
    assert_eq!(choose(&all[8], 1), ["-10 again"]);
    let one = SentOffer { files: 1, ..OFFER };
    let one = sending(1, SentState::Done, one, Going::default(), None);
    assert_eq!(choose(&one, 0), ["-2 open"]);
}

fn sent_files() -> Vec<SentFile> {
    [FileState::Done, FileState::Running, FileState::Waiting]
        .into_iter()
        .zip(0..)
        .map(|(state, no)| SentFile {
            no,
            name: format!("holiday-{no}.mp4"),
            size: 1_000,
            tag: String::new(),
            place: String::new(),
            state,
            done: 500,
            error: None,
        })
        .collect()
}

#[test]
fn the_details_show_each_of_the_files() {
    let (window, app) = open_dark();
    let st = app.global::<SendState>();
    app.set_rows(ModelRc::default());
    app.set_details_open(true);
    app.set_selected_id(-2);
    let missing = save(&window, "send-missing.png", 1180, 760);
    crate::app::sends::fill(&st, &every_state()[0], &sent_files(), &[10, 40, 20], &formats());
    assert_eq!((st.get_files(), st.get_arrived(), st.get_points()), (3, 1, 3));
    let rows: Vec<_> = st.get_rows().iter().map(|f| (f.state, f.progress)).collect();
    assert_eq!(rows, [(4, 1.0), (1, 0.5), (0, 0.5)]);
    let general = save(&window, "send-general.png", 1180, 760);
    assert_ne!(missing, general);
    save(&window, "send-general-narrow.png", 760, 760);
    window.set_size(slint::PhysicalSize::new(1180, 760));
    st.set_tab(1);
    settle(&window, 50);
    assert_eq!(spoken::all(app.window(), AccessibleRole::ListItem).len(), 3);
    assert_ne!(general, save(&window, "send-files.png", 1180, 760));
}

#[test]
fn renders_the_files_being_sent() {
    let (window, app) = open_dark();
    show_sent(&app, &[]);
    let empty = save(&window, "files-sent-none.png", 1180, 900);
    show_sent(&app, &every_state());
    assert_ne!(empty, save(&window, "files-sent.png", 1180, 900));
    save(&window, "files-sent-narrow.png", 720, 900);
    super::dress(&app, &super::desktop(ThemeMode::Light));
    let quiet = save(&window, "files-sent-light.png", 1180, 760);
    app.set_status_sending(2);
    let open = save(&window, "files-status-bar.png", 1180, 760);
    assert_ne!(quiet, open);

    let st = app.global::<DevicesState>();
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
    let _main = open_dark();
    let (window, w) = open_requests(ThemeMode::Dark);
    let row = offered(1, 40);
    assert_eq!((row.files, row.size.as_str(), row.browser), (40, "40 GB", false));
    assert_ne!(row.offer, "");
    let st = w.global::<RequestsState>();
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
    show(&row);
    let room = save(&window, "files-offered.png", 900, 560);
    let full = RequestRow {
        no_room: pick("12 GB daha yer gerekiyor", "12 GB more room is needed").into(),
        ..row
    };
    show(&full);
    assert_ne!(room, save(&window, "files-no-room.png", 900, 560));
    save(&window, "files-offered-narrow.png", 560, 400);
    w.invoke_paint_widgets(super::dress_own(&w.global(), &w.global(), ThemeMode::Light));
    let closed = save(&window, "files-offered-light.png", 900, 560);
    st.set_options_open(true);
    assert_ne!(closed, save(&window, "files-options.png", 900, 560));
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

/// The window that shares files without a presenter behind it.
fn open_share(
    theme_mode: ThemeMode,
    prepare: impl FnOnce(&SendFilesState<'_>),
) -> (Rc<MinimalSoftwareWindow>, ShareWindow) {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    SECOND.set(Some(Rc::clone(&window)));
    let w = ShareWindow::new().unwrap();
    crate::menu_keys::install(&w.global());
    crate::locale::dress(&w.global());
    let s = desktop(theme_mode);
    let scheme = crate::theme::scheme(s.theme_mode, s.accent, false);
    crate::app::paint_theme(&w.global(), &scheme, &s);
    w.invoke_paint_widgets(if theme_mode == ThemeMode::Light { 1 } else { 2 });
    let st = w.global::<SendFilesState>();
    st.set_drops(true);
    prepare(&st);
    w.show().unwrap();
    window.set_size(slint::PhysicalSize::new(600, 700));
    settle(&window, 50);
    (window, w)
}

type Calls = Rc<RefCell<Vec<String>>>;

/// Writes down everything the window asks for.
fn listen(w: &ShareWindow) -> Calls {
    let calls = Calls::default();
    let note = |text: &str| {
        let (log, text) = (Rc::clone(&calls), text.to_owned());
        move || log.borrow_mut().push(text.clone())
    };
    let st = w.global::<SendFilesState>();
    st.on_add_files(note("add files"));
    st.on_send(note("send"));
    st.on_add_device(note("add device"));
    st.on_show_sent(note("show sent"));
    st.on_all_settings(note("settings"));
    w.on_cancelled(note("close"));
    let log = Rc::clone(&calls);
    st.on_remove(move |i| log.borrow_mut().push(format!("remove {i}")));
    let log = Rc::clone(&calls);
    st.on_toggle(move |id| log.borrow_mut().push(format!("toggle {id}")));
    let log = Rc::clone(&calls);
    st.on_set_bool(move |key, v| log.borrow_mut().push(format!("{key} {v}")));
    let log = Rc::clone(&calls);
    w.on_window_key(move |key| log.borrow_mut().push(key.into()));
    calls
}

/// Presses everything with this role the way a screen reader does.
fn press_each(w: &ShareWindow, role: AccessibleRole) {
    for item in spoken::all(w.window(), role) {
        item.accessible_action(&AccessibilityAction::Default);
    }
}

fn two_files(st: &SendFilesState<'_>) {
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
}

#[test]
fn the_window_sends_files_to_the_chosen_devices() {
    let rows = devices();
    let told: Vec<_> = rows.iter().map(|d| (d.near, d.old, d.chosen)).collect();
    assert_eq!(
        told,
        [(true, false, true), (false, false, false), (true, true, false)],
        "one with an older version can't be chosen"
    );
    let _main = open();
    language("tr");
    let (window, w) = open_share(ThemeMode::Dark, |st| {
        st.set_devices(ModelRc::new(VecModel::from(rows)));
        st.set_any_chosen(true);
    });
    let calls = listen(&w);
    let taken = || std::mem::take(&mut *calls.borrow_mut());
    let st = w.global::<SendFilesState>();
    press(&window, Key::Return);
    assert_eq!(taken().len(), 0, "there is nothing to send yet");

    two_files(&st);
    save(&window, "share-files.png", 600, 700);
    press(&window, Key::Return);
    st.set_too_many(true);
    settle(&window, 50);
    press(&window, Key::Return);
    save(&window, "share-too-many.png", 600, 700);
    st.set_too_many(false);
    st.set_busy(true);
    settle(&window, 50);
    press(&window, Key::Return);
    st.set_busy(false);
    settle(&window, 50);
    for key in ["o", "=", "w"] {
        chord(&window, &[Key::Control], key);
    }
    press(&window, Key::Escape);
    assert_eq!(taken(), ["send", "add files", "zoom-in", "close", "close"]);

    press_each(&w, AccessibleRole::Checkbox);
    assert_eq!(taken(), ["toggle a", "toggle b"]);
    press_each(&w, AccessibleRole::Button);
    assert_eq!(
        taken(),
        [
            "add files",
            "remove 0",
            "remove 1",
            "add device",
            "settings",
            "send",
            "close"
        ]
    );
    save(&window, "share-files-small.png", 460, 360);
}

#[test]
fn the_window_offers_to_pair_a_device() {
    let _main = open();
    language("tr");
    let settings = Settings {
        receive_links: true,
        local_send_limit: 500 * 1024,
        ..Settings::default()
    };
    let (window, w) = open_share(ThemeMode::Light, |st| fill(st, &settings));
    let calls = listen(&w);
    let taken = || std::mem::take(&mut *calls.borrow_mut());
    let st = w.global::<SendFilesState>();
    assert_eq!(
        (
            st.get_local_send_limit().as_str(),
            st.get_local_receive_limit().as_str()
        ),
        ("500", "")
    );
    let nobody = save(&window, "share-no-device.png", 600, 700);
    press_each(&w, AccessibleRole::Button);
    assert_eq!(taken(), ["add files", "add device", "settings", "close"]);
    press_each(&w, AccessibleRole::Switch);
    assert_eq!(taken(), ["receive-links false", "accept-files true"]);

    st.set_sent("Sent".into());
    assert_ne!(nobody, save(&window, "share-sent.png", 600, 700));
    press_each(&w, AccessibleRole::Button);
    assert_eq!(taken(), ["add files", "show sent", "add device", "settings", "close"]);
    st.set_sent(SharedString::new());
    w.set_drop_files(3);
    w.set_drop_hover(true);
    assert_ne!(nobody, save(&window, "share-drop.png", 600, 700));
}
