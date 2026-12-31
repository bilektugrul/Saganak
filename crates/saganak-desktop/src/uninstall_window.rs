//! The window that asks what to delete while Windows removes the app. It has no app behind it.

use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use saganak_domain::settings::Settings;
use saganak_store::Database;
use slint::ComponentHandle;

use crate::{UninstallWindow, app, locale};

/// What Sağanak keeps, as the window offers it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Settings,
    History,
    Logs,
    /// yt-dlp, ffmpeg and temporary files.
    Helpers,
}

impl Part {
    #[cfg(test)]
    pub const ALL: [Self; 4] = [Self::Settings, Self::History, Self::Logs, Self::Helpers];
}

fn paint(w: &UninstallWindow, s: &Settings) {
    let scheme = crate::theme::scheme(s.theme_mode, s.accent, w.get_system_dark());
    app::paint_theme(&w.global(), &scheme, s);
    locale::dress(&w.global());
    if let Some(hwnd) = crate::os::hwnd(w.window()) {
        let c = scheme.surface;
        let caption = u32::from(c.2) << 16 | u32::from(c.1) << 8 | u32::from(c.0);
        crate::os::set_dark_title_bar(hwnd, scheme.dark, Some(caption));
    }
}

/// The parts to delete; none when the window is closed or can't be shown.
pub fn ask(folder: &Path, firewall: bool) -> Vec<Part> {
    let file = folder.join(saganak_ipc::place::DATABASE);
    let settings = file
        .is_file()
        .then(|| Database::open(file).ok()?.values().settings().ok())
        .flatten()
        .unwrap_or_default();
    app::load_translations();
    let lang = crate::language(&settings);
    saganak_i18n::set_language(&lang);
    crate::select_renderer();
    show(folder, firewall, settings, &lang).unwrap_or_default()
}

fn show(folder: &Path, firewall: bool, settings: Settings, lang: &str) -> Result<Vec<Part>, slint::PlatformError> {
    let w = UninstallWindow::new()?;
    locale::select(lang);
    w.set_folder(folder.to_string_lossy().as_ref().into());
    w.set_firewall(firewall);
    w.invoke_paint_widgets(app::widget_scheme(settings.theme_mode));
    paint(&w, &settings);
    let weak = w.as_weak();
    let again = Rc::new(move || {
        if let Some(w) = weak.upgrade() {
            paint(&w, &settings);
        }
    });
    let shown = Rc::clone(&again);
    w.on_system_theme_changed(move || again());
    // The title bar is there only once the window is.
    slint::Timer::single_shot(Duration::ZERO, move || shown());
    w.on_answered(|| {
        let _ = slint::quit_event_loop();
    });
    w.run()?;
    Ok(if w.get_answer() { chosen(&w) } else { Vec::new() })
}

pub fn chosen(w: &UninstallWindow) -> Vec<Part> {
    [
        (w.get_settings(), Part::Settings),
        (w.get_history(), Part::History),
        (w.get_logs(), Part::Logs),
        (w.get_helpers(), Part::Helpers),
    ]
    .into_iter()
    .filter_map(|(on, part)| on.then_some(part))
    .collect()
}
