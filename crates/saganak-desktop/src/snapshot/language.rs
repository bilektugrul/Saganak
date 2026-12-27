//! The open window after its language changes.

use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};

use super::*;

fn first_setting(app: &AppWindow) -> SharedString {
    let entries = app.global::<crate::SettingsIndex>().get_entries();
    entries.row_data(0).unwrap().title
}

#[test]
fn an_open_window_follows_the_language() {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(Headless(Rc::clone(&window)))).unwrap();
    let app = AppWindow::new().unwrap();
    app.show().unwrap();
    app.set_section(3);
    apply_settings(&app, &Settings::default());

    crate::locale::select("tr");
    assert_eq!(first_setting(&app), "Dil");
    let turkish = save(&window, "language-tr.png", 1180, 760);

    crate::locale::select("en");
    assert_eq!(first_setting(&app), "Language");
    let english = save(&window, "language-en.png", 1180, 760);
    assert_ne!(turkish, english);

    let before = std::time::Instant::now();
    crate::locale::select("tr");
    render_once(&window, 1180, 760);
    let took = before.elapsed();
    let again = save(&window, "language-tr-again.png", 1180, 760);
    let differing = again.iter().zip(&turkish).filter(|(a, b)| a != b).count();
    if std::env::var_os("CI").is_none() {
        std::fs::write(out_dir().join("language-switch.txt"), format!("{took:?}")).unwrap();
    }
    assert_eq!(differing, 0, "a text kept its old language");
}
