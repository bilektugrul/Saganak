//! The window that imports from another app.

use std::cell::RefCell;
use std::rc::Rc;

use saganak_domain::settings::ThemeMode;
use slint::platform::Key;
use slint::platform::software_renderer::MinimalSoftwareWindow;
use slint::{ComponentHandle, ModelRc, VecModel};

use super::{open_dark, open_import, pick, press, save, settle};
use crate::{ImportLeft, ImportMissing, ImportPart, ImportSetting, ImportState, ImportWindow, TickRow};

fn model<T: Clone + 'static>(rows: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(rows))
}

fn parts() -> Vec<ImportPart> {
    let figures = [(0, "12 · 184 GB", true), (1, "31 · 402 GB", true), (5, "4", false)];
    figures
        .map(|(kind, detail, on)| ImportPart {
            kind,
            detail: detail.into(),
            on,
        })
        .into()
}

fn row(index: i32, name: &str, outcome: &str, available: bool) -> TickRow {
    TickRow {
        index,
        text: name.into(),
        second: "4.7 GB".into(),
        third: outcome.into(),
        available,
        checked: available,
        ..TickRow::default()
    }
}

fn setting(title: &str, now: &str, next: &str) -> ImportSetting {
    ImportSetting {
        title: title.into(),
        now: now.into(),
        next: next.into(),
        on: true,
    }
}

fn fill(st: &ImportState<'_>) {
    st.set_app("qBittorrent".into());
    st.set_running(true);
    st.set_parts(model(parts()));
    st.set_private_trackers(true);
    st.set_unsupported(pick("Etiketler, RSS akışları", "Tags, RSS feeds").into());
    st.set_can_next(true);
    st.set_rows(model(vec![
        row(
            0,
            "ubuntu-26.04-desktop-amd64.iso",
            pick("%61'den sürer", "Goes on from 61%"),
            true,
        ),
        row(
            1,
            "acik-kaynak-film",
            pick("Zaten listede", "Already in the list"),
            false,
        ),
    ]));
    st.set_filter_counts(model(vec![43, 12, 31, 1]));
    st.set_missing(model(vec![ImportMissing {
        root: "F:\\İndirilenler".into(),
        items: 3,
    }]));
    st.set_all(1);
    st.set_chosen(42);
    st.set_chosen_size("586 GB".into());
    let limit = pick("İndirme hız sınırı", "Download limit");
    st.set_settings(model(vec![setting(limit, "0", "10 MB/s")]));
    st.set_careful(model(vec![setting(
        pick("Dinleme portu", "Listening port"),
        "0",
        "51413",
    )]));
    st.set_done(120);
    st.set_total(430);
    st.set_added(42);
    st.set_changed(2);
    st.set_left_out(1);
    st.set_unfinished(12);
    st.set_has_torrents(true);
    st.set_left(model(vec![ImportLeft {
        why: pick("Zaten listede", "Already in the list").into(),
        names: "acik-kaynak-film".into(),
    }]));
}

fn render(w: &ImportWindow, window: &MinimalSoftwareWindow, ending: &str) {
    let st = w.global::<ImportState>();
    let mut last = Vec::new();
    for (step, name) in (0..).zip(["what", "downloads", "settings", "progress", "result"]) {
        st.set_step(step);
        let now = save(window, &format!("import-{name}{ending}.png"), 860, 640);
        assert!(now != last, "{name}");
        last = now;
    }
    st.set_step(0);
}

#[test]
fn renders_the_import() {
    let _main = open_dark();
    let (window, w) = open_import(ThemeMode::Light);
    fill(&w.global());
    render(&w, &window, "");
    let st = w.global::<ImportState>();
    st.set_step(1);
    save(&window, "import-downloads-narrow.png", 560, 420);
    let (window, w) = open_import(ThemeMode::Dark);
    fill(&w.global());
    render(&w, &window, "-dark");
}

#[test]
fn the_import_window_answers_keys() {
    let _main = open_dark();
    let (window, w) = open_import(ThemeMode::Dark);
    let st = w.global::<ImportState>();
    let calls = Rc::new(RefCell::new(Vec::<String>::new()));
    let log = Rc::clone(&calls);
    w.on_cancelled(move || log.borrow_mut().push("close".into()));
    let log = Rc::clone(&calls);
    st.on_next(move || log.borrow_mut().push("next".into()));
    let log = Rc::clone(&calls);
    st.on_toggle_part(move |kind, on| log.borrow_mut().push(format!("part {kind} {on}")));
    fill(&st);
    st.set_can_next(false);
    settle(&window, 50);
    press(&window, Key::Space);
    press(&window, Key::Return);
    assert_eq!(
        *calls.borrow(),
        ["part 0 false"],
        "nothing is chosen, so there is no next step"
    );
    st.set_can_next(true);
    settle(&window, 50);
    press(&window, Key::Return);
    assert_eq!(calls.borrow()[1..], ["next"]);

    st.set_step(4);
    settle(&window, 50);
    st.set_confirm_undo(true);
    settle(&window, 50);
    press(&window, Key::Escape);
    assert!(!st.get_confirm_undo());
    assert_eq!(calls.borrow().len(), 2, "Escape only closes the question");
    press(&window, Key::Escape);
    assert_eq!(calls.borrow()[2..], ["close"]);
}
