//! The window that asks what to delete while Windows removes the app.

use std::cell::Cell;

use slint::platform::Key;

use super::*;
use crate::UninstallWindow;

fn open_uninstall(theme_mode: ThemeMode, firewall: bool) -> (Rc<MinimalSoftwareWindow>, UninstallWindow, u32) {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    SECOND.set(Some(Rc::clone(&window)));
    let w = UninstallWindow::new().unwrap();
    crate::locale::dress(&w.global());
    let s = desktop(theme_mode);
    let scheme = crate::theme::scheme(s.theme_mode, s.accent, false);
    crate::app::paint_theme(&w.global(), &scheme, &s);
    w.set_folder(r"C:\Users\Ali\AppData\Local\Saganak\UserData".into());
    w.set_firewall(firewall);
    w.show().unwrap();
    window.set_size(slint::PhysicalSize::new(480, 480));
    settle(&window, 50);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let height = w.get_needed().ceil() as u32;
    window.set_size(slint::PhysicalSize::new(480, height));
    settle(&window, 50);
    (window, w, height)
}

#[test]
fn renders_the_uninstall_window() {
    let _main = open();
    language("tr");
    let draw = |name: &str, theme_mode, firewall| {
        let (window, _w, height) = open_uninstall(theme_mode, firewall);
        assert!((300..700).contains(&height), "{name} is {height} high");
        (save(&window, name, 480, height), height)
    };
    let (_, plain) = draw("uninstall.png", ThemeMode::Dark, false);
    let (_, rule) = draw("uninstall-firewall.png", ThemeMode::Amoled, true);
    draw("uninstall-light.png", ThemeMode::Light, true);
    assert!(rule > plain, "the line about the rule has room");
}

#[test]
fn the_uninstall_window_answers_keys() {
    let _main = open();
    let answered = Rc::new(Cell::new(0));
    let open = || {
        let (window, w, _) = open_uninstall(ThemeMode::Dark, true);
        let count = Rc::clone(&answered);
        w.on_answered(move || count.set(count.get() + 1));
        (window, w)
    };

    let (window, w) = open();
    assert!(!w.get_settings() && !w.get_history() && !w.get_logs() && !w.get_helpers());
    tab_until(&window, Key::Space, || w.get_logs());
    assert!(w.get_settings() && w.get_history() && !w.get_helpers());
    press(&window, Key::Escape);
    assert_eq!((answered.get(), w.get_answer()), (1, false), "Escape keeps everything");

    let (window, w) = open();
    tab_until(&window, Key::Return, || answered.get() > 1);
    assert!(w.get_answer());
}
