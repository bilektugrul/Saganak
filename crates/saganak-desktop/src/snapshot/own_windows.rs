//! The windows of the statistics, the logs and the requests: their keys, and how the main window opens them.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use saganak_domain::settings::ThemeMode;
use slint::ComponentHandle;
use slint::platform::Key;
use slint::private_unstable_api::re_exports::{AccessibilityAction, AccessibleRole, AccessibleStringProperty};

use super::{
    chord, fill_settings, open_dark, open_logs, open_requests, open_settings, open_stats, pick, press, settle, spoken,
};
use crate::{ExtensionState, LanguageState, LogRow, LogState, RequestsState, SettingsState, StatsState};

/// The keys of the frame around a page, first while its question is open.
macro_rules! check_frame {
    ($open:ident, $state:ident, $ask:ident, $asks:ident) => {{
        let (window, w) = $open(ThemeMode::Dark);
        let calls = Rc::new(RefCell::new(Vec::<String>::new()));
        let log = Rc::clone(&calls);
        w.on_cancelled(move || log.borrow_mut().push("close".into()));
        let log = Rc::clone(&calls);
        w.on_window_key(move |key| log.borrow_mut().push(key.into()));
        w.global::<$state>().$ask(true);
        settle(&window, 50);
        chord(&window, &[Key::Control], "2");
        press(&window, Key::Escape);
        assert!(!w.global::<$state>().$asks());
        press(&window, Key::Tab);
        press(&window, Key::Escape);
        assert_eq!(
            calls.borrow().len(),
            0,
            "Escape closes the question, then leaves the bar: {:?}",
            calls.borrow()
        );
        press(&window, Key::Escape);
        for key in ["1", "2", "3", "4", ",", "5", "w"] {
            chord(&window, &[Key::Control], key);
        }
        assert_eq!(
            *calls.borrow(),
            [
                "close",
                "show-main",
                "show-stats",
                "show-logs",
                "show-settings",
                "show-settings",
                "show-requests",
                "close"
            ]
        );
    }};
}

#[test]
fn the_statistics_window_answers_keys() {
    let _main = open_dark();
    check_frame!(open_stats, StatsState, set_confirm_clear, get_confirm_clear);
}

#[test]
fn the_logs_window_answers_keys() {
    let _main = open_dark();
    check_frame!(open_logs, LogState, set_confirm_clear, get_confirm_clear);
}

#[test]
fn the_requests_window_answers_keys() {
    let _main = open_dark();
    check_frame!(
        open_requests,
        RequestsState,
        set_confirm_reject_all,
        get_confirm_reject_all
    );
}

#[test]
fn a_window_that_goes_to_the_tray_answers_no_question() {
    let _main = open_dark();
    let answered = Rc::new(Cell::new(0));
    let count = || {
        let answered = Rc::clone(&answered);
        move || answered.set(answered.get() + 1)
    };

    let (window, w) = open_stats(ThemeMode::Dark);
    let st = w.global::<StatsState>();
    st.on_clear(count());
    st.on_remove(count());
    st.set_period(3);
    st.set_picking(true);
    st.set_confirm_clear(true);
    st.set_confirm_remove(true);
    settle(&window, 50);
    w.invoke_leave_questions();
    settle(&window, 50);
    assert!(!w.get_boxed());
    assert_eq!(st.get_period(), 3);

    let (window, w) = open_logs(ThemeMode::Dark);
    let st = w.global::<LogState>();
    st.on_clear(count());
    st.set_query("reset".into());
    st.set_confirm_clear(true);
    settle(&window, 50);
    w.invoke_leave_questions();
    settle(&window, 50);
    assert!(!w.get_boxed());
    assert_eq!(st.get_query(), "reset");

    let (window, w) = open_requests(ThemeMode::Dark);
    let st = w.global::<RequestsState>();
    st.on_reject_all(count());
    st.on_options_accept(count());
    st.set_options_open(true);
    st.set_confirm_reject_all(true);
    settle(&window, 50);
    w.invoke_leave_questions();
    settle(&window, 50);
    assert!(!w.get_boxed());
    assert_eq!(answered.get(), 0);
}

#[test]
fn settings_that_go_to_the_tray_answer_no_question() {
    let _main = open_dark();
    let (window, w) = open_settings(ThemeMode::Dark, fill_settings);
    let st = w.global::<SettingsState>();
    let category = st.get_category();
    assert!(!w.get_boxed());
    for ask in [
        SettingsState::set_editing_queue,
        SettingsState::set_deleting_queue,
        SettingsState::set_confirm_reset,
        SettingsState::set_confirm_stats,
        SettingsState::set_confirm_places,
        SettingsState::set_showing_libraries,
        SettingsState::set_editing_agent,
        SettingsState::set_editing_rule,
    ] {
        ask(&st, true);
        assert!(w.get_boxed());
        w.invoke_leave_questions();
        assert!(!w.get_boxed());
    }
    w.global::<LanguageState>().set_open(true);
    w.global::<ExtensionState>().set_open(true);
    w.set_firewall_ask(true);
    w.invoke_leave_questions();
    settle(&window, 50);
    assert!(!w.get_boxed());
    assert_eq!(st.get_category(), category);
}

#[test]
fn a_license_goes_back_to_the_libraries() {
    let _main = open_dark();
    let (window, w) = open_settings(ThemeMode::Dark, fill_settings);
    let st = w.global::<SettingsState>();
    st.set_showing_libraries(true);
    settle(&window, 50);
    st.set_library_index(0);
    settle(&window, 50);
    press(&window, Key::Escape);
    settle(&window, 50);
    assert_eq!((st.get_library_index(), st.get_showing_libraries()), (-1, true));
    press(&window, Key::Escape);
    settle(&window, 50);
    assert!(!st.get_showing_libraries(), "the list has the focus again");
}

#[test]
fn the_sidebar_opens_the_windows() {
    let (window, app) = open_dark();
    let calls = Rc::new(RefCell::new(Vec::<String>::new()));
    let log = Rc::clone(&calls);
    app.on_window_key(move |key| log.borrow_mut().push(key.into()));
    settle(&window, 50);
    let buttons = spoken::all(app.window(), AccessibleRole::Button);
    for name in [
        pick("İstekler", "Requests"),
        pick("İstatistikler", "Statistics"),
        pick("Günlükler", "Logs"),
    ] {
        let found: Vec<_> = buttons
            .iter()
            .filter(|b| spoken::text(b, AccessibleStringProperty::Label) == name)
            .collect();
        assert_eq!(found.len(), 1, "{name}");
        found[0].accessible_action(&AccessibilityAction::Default);
    }
    assert_eq!(*calls.borrow(), ["show-requests", "show-stats", "show-logs"]);
}

#[test]
fn a_record_of_the_details_opens_the_logs_of_its_download() {
    let (window, app) = open_dark();
    let st = app.global::<LogState>();
    let calls = Rc::new(RefCell::new(Vec::<String>::new()));
    let log = Rc::clone(&calls);
    st.on_copy(move |id, _| log.borrow_mut().push(format!("copy {id}")));
    let log = Rc::clone(&calls);
    st.on_only_download(move |id| log.borrow_mut().push(format!("only {id}")));
    st.set_menu_row(LogRow {
        id: 7,
        message: "Download finished".into(),
        of_download: true,
        ..LogRow::default()
    });
    st.set_menu_by_keys(true);
    for downs in 0..2 {
        st.set_menu_asked(st.get_menu_asked() + 1);
        settle(&window, 50);
        for _ in 0..downs {
            press(&window, Key::DownArrow);
        }
        press(&window, Key::Return);
    }
    assert_eq!(*calls.borrow(), ["copy 7", "only 7"]);
}
