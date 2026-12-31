//! The window that removes the app.

use std::cell::Cell;

use slint::platform::Key;

use super::*;
use crate::{InstallPage, InstallStep, UninstallWindow};

fn open_uninstall(theme_mode: ThemeMode, page: InstallPage) -> (Rc<MinimalSoftwareWindow>, UninstallWindow) {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    SECOND.set(Some(Rc::clone(&window)));
    let w = UninstallWindow::new().unwrap();
    crate::locale::dress(&w.global());
    let s = desktop(theme_mode);
    let scheme = crate::theme::scheme(s.theme_mode, s.accent, false);
    crate::app::paint_theme(&w.global(), &scheme, &s);
    w.set_folder(r"C:\Users\Ali\AppData\Local\Saganak\UserData".into());
    w.set_log(r"C:\Users\Ali\AppData\Local\Temp\Saganak-uninstall.log".into());
    w.set_firewall(true);
    w.set_page(page);
    w.show().unwrap();
    let height = height(&w);
    window.set_size(slint::PhysicalSize::new(560, height));
    render(&window, 560, height);
    settle(&window, 50);
    (window, w)
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn height(w: &UninstallWindow) -> u32 {
    w.get_needed().ceil() as u32
}

#[test]
fn renders_the_uninstall_window() {
    let _main = open();
    language("tr");
    let draw = |name: &str, theme_mode, page, set: &dyn Fn(&UninstallWindow)| {
        let (window, w) = open_uninstall(theme_mode, page);
        set(&w);
        settle(&window, 50);
        let height = height(&w);
        assert!((440..700).contains(&height), "{name} is {height} high");
        save(&window, &format!("{name}.png"), 560, height);
        height
    };
    let asked = draw("uninstall", ThemeMode::Dark, InstallPage::Start, &|_| {});
    assert!(asked >= 560);
    draw("uninstall-light", ThemeMode::Light, InstallPage::Start, &|w| {
        w.set_settings(true);
        w.set_history(true);
        w.set_logs(true);
        w.set_helpers(true);
    });
    let going = draw("uninstall-progress", ThemeMode::Amoled, InstallPage::Progress, &|w| {
        w.set_step(InstallStep::RemovingShortcuts);
        w.set_percent(55);
    });
    assert_eq!(going, 440);
    draw("uninstall-done", ThemeMode::Dark, InstallPage::Done, &|w| {
        w.set_kept(true);
    });
    draw("uninstall-failed", ThemeMode::Dark, InstallPage::Failed, &|w| {
        w.set_stayed_open(true);
    });
}

#[test]
fn the_uninstall_window_answers_keys() {
    let _main = open();
    let (left, started) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let (window, w) = open_uninstall(ThemeMode::Dark, InstallPage::Start);
    let count = Rc::clone(&left);
    w.on_leave(move || count.set(count.get() + 1));
    let count = Rc::clone(&started);
    w.on_uninstall(move || count.set(count.get() + 1));

    assert!(!w.get_settings() && !w.get_history() && !w.get_logs() && !w.get_helpers());
    press(&window, Key::Return);
    assert_eq!(started.get(), 0, "Enter alone removes nothing");
    tab_until(&window, Key::Space, || w.get_logs());
    assert!(w.get_settings() && w.get_history() && !w.get_helpers());
    press(&window, Key::Escape);
    assert_eq!((left.get(), started.get()), (1, 0));
    // Past the last box and Cancel.
    for _ in 0..3 {
        press(&window, Key::Tab);
    }
    press(&window, Key::Return);
    assert_eq!((left.get(), started.get()), (1, 1));
}

#[test]
fn an_uninstall_is_stopped_only_while_the_app_is_there() {
    let _main = open();
    let stopped = Rc::new(Cell::new(0));
    let (window, w) = open_uninstall(ThemeMode::Dark, InstallPage::Progress);
    let count = Rc::clone(&stopped);
    w.on_stop(move || count.set(count.get() + 1));
    w.on_leave(|| panic!("the window stays while it works"));
    w.set_step(InstallStep::Firewall);
    press(&window, Key::Escape);
    assert_eq!(stopped.get(), 0);
    w.set_step(InstallStep::RemovingApp);
    press(&window, Key::Escape);
    assert_eq!(stopped.get(), 1);
    w.set_stopping(true);
    press(&window, Key::Escape);
    assert_eq!(stopped.get(), 1, "once is enough");
}

#[cfg(windows)]
#[test]
fn the_uninstall_window_says_how_it_ended() {
    use crate::uninstall_window::{Failure, finish};

    let _main = open();
    let (_window, w) = open_uninstall(ThemeMode::Dark, InstallPage::Progress);
    finish(&w, Err(Failure::Cancelled), true);
    assert_eq!(w.get_page(), InstallPage::Start);
    finish(&w, Err(Failure::StayedOpen), true);
    assert_eq!((w.get_page(), w.get_stayed_open()), (InstallPage::Failed, true));
    finish(&w, Err(Failure::Installer("Error 1603".into())), true);
    assert_eq!((w.get_stayed_open(), w.get_reason().as_str()), (false, "Error 1603"));
    finish(&w, Ok(()), false);
    assert_eq!((w.get_page(), w.get_kept()), (InstallPage::Done, false));
}
