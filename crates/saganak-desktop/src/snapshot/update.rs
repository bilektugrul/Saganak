//! The window with the notes of an offered update.

use std::cell::Cell;

use saganak_service::{VersionNotes, read_notes};
use slint::platform::Key;

use super::*;
use crate::app::update_window::note_lines;
use crate::{UpdateState, UpdateWindow};

const SIZE: (u32, u32) = (600, 616);
const NINE: &str = "This release brings a new desktop design: a real download table and details below the list.\n\n\
    **New design**\n- Click a title to **sort**, and choose the `columns`.\n- Tabs open below the list\n  - and remember their size\n\n\
    **Fixes**\n- See [the page](https://example.com/notes) for the rest.";

fn set_notes(w: &UpdateWindow, versions: &[(&str, &str)]) {
    let notes: Vec<VersionNotes> = versions
        .iter()
        .map(|(version, markdown)| VersionNotes {
            version: (*version).into(),
            blocks: read_notes(markdown),
        })
        .collect();
    w.set_notes(ModelRc::new(VecModel::from(note_lines(&notes))));
}

/// The update window without a presenter behind it, offering 0.9.0.
fn open_update(
    theme_mode: ThemeMode,
    (width, height): (u32, u32),
    prepare: impl FnOnce(&UpdateWindow, &UpdateState<'_>),
) -> (Rc<MinimalSoftwareWindow>, UpdateWindow) {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    SECOND.set(Some(Rc::clone(&window)));
    let w = UpdateWindow::new().unwrap();
    crate::menu_keys::install(&w.global());
    let locale = w.global::<crate::Locale>();
    crate::locale::dress(&locale);
    if MIRRORED.get() {
        locale.set_rtl(true);
    }
    let s = desktop(theme_mode);
    let scheme = crate::theme::scheme(s.theme_mode, s.accent, false);
    crate::app::paint_theme(&w.global(), &scheme, &s);
    w.invoke_paint_widgets(if theme_mode == ThemeMode::Light { 1 } else { 2 });
    w.set_own("0.8.0".into());
    let update = w.global::<UpdateState>();
    update.set_version("0.9.0".into());
    prepare(&w, &update);
    w.show().unwrap();
    window.set_size(slint::PhysicalSize::new(width, height));
    settle(&window, 50);
    (window, w)
}

fn draw(
    name: &str,
    theme_mode: ThemeMode,
    size: (u32, u32),
    prepare: impl FnOnce(&UpdateWindow, &UpdateState<'_>),
) -> Vec<Rgb8Pixel> {
    let (window, _w) = open_update(theme_mode, size, prepare);
    save(&window, name, size.0, size.1)
}

/// The update window from right to left, to look at.
pub(super) fn render_update() {
    draw("update.png", ThemeMode::Light, SIZE, |w, _| {
        set_notes(w, &[("0.9.0", NINE)]);
    });
}

#[test]
fn renders_the_update_window() {
    let _main = open();
    language("tr");
    let dark = ThemeMode::Dark;
    let notes = draw("update-notes.png", dark, SIZE, |w, _| set_notes(w, &[("0.9.0", NINE)]));
    let light = draw("update-notes-light.png", ThemeMode::Light, SIZE, |w, _| {
        set_notes(w, &[("0.9.0", NINE)]);
    });
    draw("update-versions.png", dark, SIZE, |w, _| {
        set_notes(w, &[("0.9.0", NINE), ("0.8.1", "- Fixes")]);
    });
    draw("update-build.png", dark, SIZE, |w, u| {
        u.set_version("1a2b3c4".into());
        u.set_is_build(true);
        u.set_changes(2);
        set_notes(w, &[("1a2b3c4", "- Add this\n- Fix that")]);
    });
    let empty = draw("update-no-notes.png", dark, SIZE, |_, _| {});
    let downloading = draw("update-downloading.png", dark, SIZE, |w, u| {
        u.set_progress(0.42);
        set_notes(w, &[("0.9.0", NINE)]);
    });
    let failed = draw("update-failed.png", dark, SIZE, |w, u| {
        let error = pick(
            "Güncelleme indirilemedi: İndirilen dosya bozuk; yeniden deneyin",
            "Could not download the update: The downloaded file is damaged; try again",
        );
        u.set_error(error.into());
        set_notes(w, &[("0.9.0", NINE)]);
    });
    draw("update-by-hand.png", dark, SIZE, |w, u| {
        u.set_by_hand(true);
        set_notes(w, &[("0.9.0", NINE)]);
    });
    draw("update-none-small.png", dark, (460, 360), |_, u| {
        u.set_version("1a2b3c4".into());
        u.set_is_build(true);
        u.set_changes(0);
    });
    assert!(notes != light && notes != empty && notes != downloading && notes != failed);
    // The row of the buttons lies in the last 40 px.
    let buttons = |pixels: &[Rgb8Pixel]| pixels[600 * (616 - 40)..].to_vec();
    assert!(buttons(&notes) == buttons(&failed), "the buttons stay where they are");
}

fn counter() -> (Rc<Cell<u32>>, impl Fn() + 'static) {
    let count = Rc::new(Cell::new(0));
    let up = Rc::clone(&count);
    (count, move || up.set(up.get() + 1))
}

#[test]
fn the_update_window_follows_the_keys() {
    let _main = open();
    language("tr");
    let many = "- A change\n".repeat(60);
    let (window, w) = open_update(ThemeMode::Dark, SIZE, |w, _| set_notes(w, &[("0.9.0", many.as_str())]));
    let update = w.global::<UpdateState>();
    let (page, up) = counter();
    update.on_page(up);
    let (installed, up) = counter();
    update.on_install(up);
    let (ignored, up) = counter();
    update.on_ignore(up);
    let (cancelled, up) = counter();
    w.on_cancelled(up);
    let counts = || (page.get(), installed.get(), ignored.get(), cancelled.get());

    press(&window, Key::Return);
    assert_eq!(counts(), (0, 0, 0, 0), "nothing has the focus at first");
    press(&window, Key::PageDown);
    assert!(w.get_scrolled() < 0.0);
    press(&window, Key::End);
    let end = w.get_scrolled();
    press(&window, Key::PageDown);
    assert!((w.get_scrolled() - end).abs() < 0.5, "the notes end there");
    press(&window, Key::Home);
    assert!(w.get_scrolled().abs() < 0.5);
    press(&window, Key::Escape);
    chord(&window, &[Key::Control], "w");
    assert_eq!(counts(), (0, 0, 0, 2));

    tab_until(&window, Key::Return, || installed.get() > 0);
    assert_eq!(counts(), (1, 1, 0, 2), "the page's button comes first");
    tab_until(&window, Key::Return, || ignored.get() > 0);
    assert_eq!(counts(), (1, 1, 1, 2), "ignoring comes last");
    update.set_progress(0.4);
    settle(&window, 50);
    press(&window, Key::Return);
    press(&window, Key::Backtab);
    press(&window, Key::Return);
    assert_eq!(
        (installed.get(), ignored.get()),
        (1, 1),
        "nothing to press while it downloads"
    );
    press(&window, Key::Escape);
    assert_eq!(cancelled.get(), 3);
}
