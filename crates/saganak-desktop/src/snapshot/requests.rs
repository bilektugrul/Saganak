//! The incoming requests page, drawn without a screen, and its keys.

use std::cell::RefCell;
use std::rc::Rc;

use saganak_domain::requests::{IncomingRequest, RequestId, RequestKind, RequestState, Sender, SenderKind};
use saganak_domain::settings::ThemeMode;
use slint::platform::Key;
use slint::platform::software_renderer::MinimalSoftwareWindow;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::{chord, forced_language, open_dark, press, right_click, row_at, save, settle};
use crate::app::requests::{Links, RowTexts, answered_row, request_row};
use crate::calendar::Names;
use crate::{AppWindow, RequestRow, RequestsState};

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

fn fill(app: &AppWindow) {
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
    let st = app.global::<RequestsState>();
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

fn theme(app: &AppWindow, theme_mode: ThemeMode) {
    super::dress(app, &super::desktop(theme_mode));
}

#[test]
fn renders_the_requests() {
    let (window, app) = open_dark();
    render(&app, &window);
}

#[test]
fn the_requests_answer_keys() {
    let (window, app) = open_dark();
    check_keys(&app, &window);
    check_menu(&app, &window);
}

fn render(app: &AppWindow, window: &MinimalSoftwareWindow) {
    app.set_section(4);
    let empty = save(window, "requests-empty.png", 1180, 760);
    fill(app);
    let full = save(window, "requests.png", 1180, 760);
    assert_ne!(empty, full);
    let chosen = app.global::<crate::Theme>().get_secondary_container();
    assert!(
        full.iter()
            .filter(|p| (p.r, p.g, p.b) == (chosen.red(), chosen.green(), chosen.blue()))
            .count()
            > 10_000,
        "the chosen request is filled"
    );
    theme(app, ThemeMode::Dark);
    save(window, "requests-dark.png", 1180, 760);
    theme(app, ThemeMode::Light);
    save(window, "requests-narrow.png", 720, 760);
    let st = app.global::<RequestsState>();
    st.set_confirm_reject_all(true);
    save(window, "requests-reject-all.png", 1180, 760);
    st.set_confirm_reject_all(false);
    st.set_history(true);
    save(window, "requests-history.png", 1180, 760);
    st.set_history(false);
    st.set_selected_count(0);
    st.set_shown(RequestRow::default());
    st.set_count(0);
    st.set_focused(-1);
    st.set_waiting(ModelRc::default());
    st.set_answered(ModelRc::default());
    app.set_section(0);
    settle(window, 50);
}

/// The keys act on the requests only on their page, and none does while a dialog is open.
fn check_keys(app: &AppWindow, window: &MinimalSoftwareWindow) {
    let calls = Rc::new(RefCell::new(Vec::<String>::new()));
    let st = app.global::<RequestsState>();
    let log = Rc::clone(&calls);
    st.on_key(move |k| {
        if k != "other" {
            log.borrow_mut().push(k.into());
        }
    });
    app.set_section(0);
    settle(window, 50);
    app.invoke_restore_focus();
    chord(window, &[Key::Control], "5");
    assert_eq!(app.get_section(), 4, "Ctrl+5 opens Requests");
    let tab = SharedString::from(Key::Tab);
    let mut seen = Vec::new();
    for _ in 0..5 {
        chord(window, &[Key::Control], &tab);
        seen.push(app.get_section());
    }
    assert_eq!(seen, [1, 2, 3, 0, 4], "Ctrl+Tab follows the rail");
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
    app.set_delete_count(1);
    settle(window, 50);
    app.invoke_restore_focus();
    press(window, Key::Delete);
    assert_eq!(app.get_delete_count(), 1);
    press(window, Key::Return);
    assert_eq!(app.get_delete_count(), 0, "Enter answers the dialog");
    assert_eq!(calls.borrow().len(), 0, "dialog: {:?}", calls.borrow());
    app.set_delete_count(0);
    app.set_section(0);
    settle(window, 50);
    app.invoke_restore_focus();
}

/// The menu of a request starts with the bar's Accept and Reject, for the keys as for the mouse.
fn check_menu(app: &AppWindow, window: &MinimalSoftwareWindow) {
    fill(app);
    app.set_section(4);
    settle(window, 50);
    app.invoke_restore_focus();
    let st = app.global::<RequestsState>();
    st.set_focused_row(0);
    let calls = Rc::new(RefCell::new(Vec::<String>::new()));
    let log = Rc::clone(&calls);
    st.on_act(move |what| log.borrow_mut().push(what.into()));
    let log = Rc::clone(&calls);
    st.on_clicked(move |id, _, _| log.borrow_mut().push(format!("click {id}")));
    press(window, Key::Menu);
    save(window, "requests-menu.png", 1180, 760);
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
