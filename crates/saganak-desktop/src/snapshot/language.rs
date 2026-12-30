//! The open window after its language changes.

use super::*;

fn first_setting(w: &SettingsWindow) -> SharedString {
    let entries = w.global::<crate::SettingsIndex>().get_entries();
    entries.row_data(0).unwrap().title
}

#[test]
fn an_open_window_follows_the_language() {
    let _main = open();
    let (window, w) = open_settings(ThemeMode::Light, |_| {});

    crate::locale::select("tr");
    assert_eq!(first_setting(&w), "Dil");
    let turkish = save(&window, "language-tr.png", 1000, 720);

    crate::locale::select("en");
    assert_eq!(first_setting(&w), "Language");
    let english = save(&window, "language-en.png", 1000, 720);
    assert_ne!(turkish, english);

    let before = std::time::Instant::now();
    crate::locale::select("tr");
    render_once(&window, 1000, 720);
    let took = before.elapsed();
    let again = save(&window, "language-tr-again.png", 1000, 720);
    let differing = again.iter().zip(&turkish).filter(|(a, b)| a != b).count();
    if std::env::var_os("CI").is_none() {
        std::fs::write(out_dir().join("language-switch.txt"), format!("{took:?}")).unwrap();
    }
    assert_eq!(differing, 0, "a text kept its old language");
}

fn language_row(code: &str, name: &str, english: &str, share: i32, machine: bool) -> crate::LanguageRow {
    crate::LanguageRow {
        code: code.into(),
        name: name.into(),
        english: english.into(),
        share,
        complete: share >= 95 && !machine,
        machine,
        selected: code == "tr",
    }
}

#[test]
fn renders_the_language_list() {
    let _main = open();
    let (window, w) = open_settings(ThemeMode::Light, |_| {});
    language("tr");
    let st = w.global::<crate::LanguageState>();
    st.set_name("Türkçe".into());
    save(&window, "settings-language.png", 1000, 720);
    let rows = [
        language_row("", "Türkçe", "Turkish", 100, false),
        language_row("xa", "Made up", "Made up", 40, false),
        language_row("xb", "Made up too", "Second", 100, true),
        language_row("en", "English", "English", 100, false),
        language_row("tr", "Türkçe", "Turkish", 100, false),
    ];
    st.set_rows(ModelRc::new(VecModel::from(rows.to_vec())));
    st.set_open(true);
    save(&window, "language-dialog.png", 1000, 720);
    let picked = std::rc::Rc::new(std::cell::RefCell::new(String::new()));
    let log = std::rc::Rc::clone(&picked);
    st.on_pick(move |code| *log.borrow_mut() = code.into());
    for key in [
        slint::platform::Key::DownArrow,
        slint::platform::Key::DownArrow,
        slint::platform::Key::Return,
    ] {
        super::press(&window, key);
    }
    assert_eq!(*picked.borrow(), "xa", "the arrows go from the search into the list");
    st.set_own(true);
    st.set_marking(true);
    save(&window, "language-dialog-translator.png", 720, 600);
    st.set_rows(ModelRc::default());
    save(&window, "language-dialog-none.png", 1000, 720);
}

/// The screens from right to left with long texts, to look at; the first is also checked.
#[test]
fn renders_mirrored_screens() {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(Headless(Rc::clone(&window)))).unwrap();
    MIRRORED.set(true);
    let app = AppWindow::new().unwrap();
    app.show().unwrap();
    language("en");
    dress(&app, &super::desktop(ThemeMode::System));
    let left_to_right = save(&window, "main-ltr.png", 1180, 760);
    saganak_i18n::own::show_missing(saganak_i18n::own::Missing::Pseudo);
    language("en");
    app.global::<crate::Locale>().set_rtl(true);
    let mirrored = save(&window, "main.png", 1180, 760);
    assert_ne!(left_to_right[0], left_to_right[1179], "the sidebar has its own colour");
    assert_eq!(
        (mirrored[1179], mirrored[0]),
        (left_to_right[0], left_to_right[1179]),
        "the sidebar is at the right"
    );
    if std::env::var_os("CI").is_some() {
        return;
    }
    let (surface, w) = open_settings(ThemeMode::Light, fill_settings);
    let st = w.global::<SettingsState>();
    for category in 0..i32::try_from(cat::COUNT).unwrap() {
        st.set_category(category);
        save(&surface, &format!("settings-{category}.png"), 1000, 900);
    }
    let units = tr_units();
    let rows = [
        (item(1, "file.bin", Status::Completed, 8 << 20, 8 << 20), None),
        (item(2, "disk.iso", Status::Paused, 90 << 20, 40 << 20), None),
        (item(3, "photos.7z", Status::Queued, 23 << 20, 0), None),
    ];
    show(&app, &rows, '.', units);
    save(&window, "list.png", 1180, 760);
    render_compact(&app, &window);
    render_details(&app, &window);
    let (surface, w) = open_logs(ThemeMode::Light);
    render_logs(&w, &surface);
    let (surface, _stats) = open_stats(ThemeMode::Light);
    save(&surface, "stats.png", 980, 740);
    let (surface, w) = open_requests(ThemeMode::Light);
    requests::render(&w, &surface);
    render_collector();
    render_extension_offer(&app, &window);
    render_add(&app);
    update::render_update();
}
