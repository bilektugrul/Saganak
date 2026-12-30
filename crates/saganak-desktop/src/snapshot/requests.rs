//! The incoming requests window, drawn without a screen, and its keys.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use saganak_domain::requests::{IncomingRequest, RequestId, RequestKind, RequestState, Sender, SenderKind};
use saganak_domain::settings::ThemeMode;
use slint::platform::Key;
use slint::platform::software_renderer::MinimalSoftwareWindow;
use slint::private_unstable_api::re_exports::{AccessibilityAction, AccessibleRole, AccessibleStringProperty};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::{chord, forced_language, open_dark, open_requests, pick, press, right_click, row_at, save, settle, spoken};
use crate::app::requests::{Links, RowTexts, answered_row, request_row};
use crate::calendar::Names;
use crate::{RequestRow, RequestsState, RequestsWindow};

const NOW: i64 = 1_798_300_000_000;

fn request(id: i64, title: &str, hosts: &str) -> IncomingRequest {
    IncomingRequest {
        id: RequestId(id),
        sender: Sender {
            kind: SenderKind::Extension,
            key: "ext:firefox".into(),
            name: "Firefox".into(),
        },
        uid: None,
        received_at: NOW,
        answered_at: None,
        state: RequestState::Waiting,
        kind: RequestKind::Links,
        title: title.into(),
        hosts: hosts.into(),
        items: 1,
        cookies: false,
        choose: false,
    }
}

fn fill(w: &RequestsWindow) {
    let texts = saganak_i18n::Texts::new(forced_language().as_deref().unwrap_or("tr"));
    let names = Names::new(&texts);
    let t = RowTexts {
        texts: &texts,
        names: &names,
        now: NOW + 1000,
    };
    let one = Links::default();
    let photos = Links {
        names: (1..=20).map(|n| format!("holiday-{n:02}.jpg")).collect(),
        ..Links::default()
    };
    let mut rows = vec![
        request_row(
            &IncomingRequest {
                cookies: true,
                ..request(4, "ubuntu-26.04-desktop-amd64.iso", "releases.ubuntu.com")
            },
            &one,
            false,
            true,
            &t,
        ),
        request_row(
            &IncomingRequest {
                items: 20,
                ..request(3, "Holiday photos", "photos.example.com")
            },
            &photos,
            false,
            false,
            &t,
        ),
        request_row(
            &IncomingRequest {
                kind: RequestKind::Torrent,
                choose: true,
                ..request(2, "Open Movie Pack", "")
            },
            &one,
            false,
            false,
            &t,
        ),
        request_row(
            &request(1, &format!("{}.zip", "a-very-long-name-".repeat(14)), "192.168.1.20"),
            &one,
            false,
            false,
            &t,
        ),
    ];
    let answered = |id, title: &str, state| {
        answered_row(
            &IncomingRequest {
                state,
                answered_at: Some(NOW - 120_000),
                ..request(id, title, "example.com")
            },
            &t,
        )
    };
    let st = w.global::<RequestsState>();
    rows[0].selected = true;
    st.set_shown(rows[0].clone());
    st.set_selected_count(1);
    st.set_count(4);
    st.set_focused(4);
    st.set_waiting(ModelRc::new(VecModel::from(rows)));
    st.set_answered(ModelRc::new(VecModel::from(vec![
        answered(6, "photo.zip", RequestState::Accepted),
        answered(5, "clip.mp4", RequestState::Rejected),
    ])));
}

fn theme(w: &RequestsWindow, theme_mode: ThemeMode) {
    w.invoke_paint_widgets(super::dress_own(&w.global(), &w.global(), theme_mode));
}

#[test]
fn renders_the_requests() {
    let _main = open_dark();
    let (window, w) = open_requests(ThemeMode::Dark);
    render(&w, &window);
}

#[test]
fn what_became_of_an_answer_lies_above_the_facts() {
    let _main = open_dark();
    let (window, w) = open_requests(ThemeMode::Dark);
    fill(&w);
    let st = w.global::<RequestsState>();
    let undone = Rc::new(Cell::new(0));
    let count = Rc::clone(&undone);
    st.on_notice_clicked(move || count.set(count.get() + 1));
    let before = save(&window, "requests-no-notice.png", 900, 560);
    st.set_notice(pick("1 istek reddedildi", "1 request rejected").into());
    st.set_notice_action("Undo it".into());
    st.set_notice_shown(true);
    let after = save(&window, "requests-notice.png", 900, 560);
    let changed: Vec<usize> = (0..before.len())
        .filter(|i| before[*i] != after[*i])
        .map(|i| i / 900)
        .collect();
    let facts = 560 - 136;
    assert_ne!(changed.len(), 0);
    assert!(changed.iter().all(|y| (44..facts).contains(y)));
    let buttons = spoken::all(w.window(), AccessibleRole::Button);
    let undo: Vec<_> = buttons
        .iter()
        .filter(|b| spoken::text(b, AccessibleStringProperty::Label) == "Undo it")
        .collect();
    assert_eq!(undo.len(), 1);
    undo[0].accessible_action(&AccessibilityAction::Default);
    assert_eq!(undone.get(), 1);
}

#[test]
fn the_titles_ask_for_an_order() {
    let _main = open_dark();
    let (window, w) = open_requests(ThemeMode::Dark);
    fill(&w);
    let st = w.global::<RequestsState>();
    st.set_sort(0);
    st.set_sort_descending(false);
    save(&window, "requests-sorted.png", 900, 560);
    let asked = Rc::new(RefCell::new(Vec::new()));
    let log = Rc::clone(&asked);
    st.on_sort_by(move |column| log.borrow_mut().push(column));
    for x in [100.0, 375.0, 535.0, 710.0, 850.0] {
        super::click(&window, x, row_at(0) - 30.0, 1);
    }
    assert_eq!(*asked.borrow(), [0, 1, 2, 4], "notes have no order");
}

#[test]
fn the_requests_answer_keys() {
    let _main = open_dark();
    let (window, w) = open_requests(ThemeMode::Dark);
    check_keys(&w, &window);
    check_menu(&w, &window);
}

pub(super) fn render(w: &RequestsWindow, window: &MinimalSoftwareWindow) {
    let empty = save(window, "requests-empty.png", 900, 560);
    fill(w);
    let full = save(window, "requests.png", 900, 560);
    assert_ne!(empty, full);
    let chosen = w.global::<crate::Theme>().get_secondary_container();
    assert!(
        full.iter()
            .filter(|p| (p.r, p.g, p.b) == (chosen.red(), chosen.green(), chosen.blue()))
            .count()
            > 10_000,
        "the chosen request is filled"
    );
    theme(w, ThemeMode::Dark);
    save(window, "requests-dark.png", 900, 560);
    theme(w, ThemeMode::Light);
    save(window, "requests-narrow.png", 560, 400);
    let st = w.global::<RequestsState>();
    st.set_confirm_reject_all(true);
    save(window, "requests-reject-all.png", 900, 560);
    st.set_confirm_reject_all(false);
    st.set_history(true);
    save(window, "requests-history.png", 900, 560);
    st.set_history(false);
    st.set_selected_count(0);
    st.set_shown(RequestRow::default());
    st.set_count(0);
    st.set_focused(-1);
    st.set_waiting(ModelRc::default());
    st.set_answered(ModelRc::default());
}

/// The keys act on the requests on show, and none does while a dialog is open.
fn check_keys(w: &RequestsWindow, window: &MinimalSoftwareWindow) {
    let calls = Rc::new(RefCell::new(Vec::<String>::new()));
    let st = w.global::<RequestsState>();
    let log = Rc::clone(&calls);
    st.on_key(move |k| {
        if k != "other" {
            log.borrow_mut().push(k.into());
        }
    });
    press(window, Key::DownArrow);
    press(window, Key::Return);
    press(window, Key::Delete);
    let enter = SharedString::from(Key::Return);
    chord(window, &[Key::Control], &enter);
    chord(window, &[Key::Control, Key::Shift], &enter);
    chord(window, &[Key::Control], "z");
    assert_eq!(
        *calls.borrow(),
        ["down", "accept", "reject", "options", "accept-all", "undo"]
    );
    calls.borrow_mut().clear();
    chord(window, &[Key::Shift], &SharedString::from(Key::DownArrow));
    chord(window, &[Key::Control], "a");
    assert_eq!(*calls.borrow(), ["down-extend", "all"]);
    calls.borrow_mut().clear();
    st.set_history(true);
    press(window, Key::Return);
    press(window, Key::Delete);
    chord(window, &[Key::Control, Key::Shift], &enter);
    assert!(calls.borrow().is_empty(), "no answer to requests out of sight");
    st.set_history(false);
    st.set_confirm_reject_all(true);
    settle(window, 50);
    press(window, Key::Delete);
    assert!(st.get_confirm_reject_all());
    press(window, Key::Return);
    assert!(!st.get_confirm_reject_all(), "Enter answers the dialog");
    assert_eq!(calls.borrow().len(), 0, "dialog: {:?}", calls.borrow());
    settle(window, 50);
}

/// The menu of a request starts with the bar's Accept and Reject, for the keys as for the mouse.
fn check_menu(w: &RequestsWindow, window: &MinimalSoftwareWindow) {
    fill(w);
    settle(window, 50);
    let st = w.global::<RequestsState>();
    st.set_focused_row(0);
    let calls = Rc::new(RefCell::new(Vec::<String>::new()));
    let log = Rc::clone(&calls);
    st.on_act(move |what| log.borrow_mut().push(what.into()));
    let log = Rc::clone(&calls);
    st.on_clicked(move |id, _, _| log.borrow_mut().push(format!("click {id}")));
    press(window, Key::Menu);
    save(window, "requests-menu.png", 900, 560);
    press(window, Key::Return);
    chord(window, &[Key::Shift], &SharedString::from(Key::F10));
    press(window, Key::DownArrow);
    press(window, Key::Return);
    let by_keys = std::mem::take(&mut *calls.borrow_mut());
    right_click(window, 500.0, row_at(0));
    press(window, Key::Home);
    press(window, Key::Return);
    let on_chosen = std::mem::take(&mut *calls.borrow_mut());
    right_click(window, 500.0, row_at(1));
    press(window, Key::End);
    press(window, Key::Escape);
    assert_eq!(
        (by_keys, on_chosen, calls.borrow().clone()),
        (
            vec!["accept".to_owned(), "reject".to_owned()],
            vec!["accept".to_owned()],
            vec!["click 3".to_owned()]
        ),
        "by the keys, on the chosen request, on another one"
    );
}
