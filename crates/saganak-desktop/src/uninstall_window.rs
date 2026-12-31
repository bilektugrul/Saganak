//! The window that removes the app. It runs from a copy, with no app behind it.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use saganak_domain::settings::Settings;
use saganak_msi::Step;
use saganak_store::Database;
use slint::ComponentHandle;

use crate::{InstallPage, InstallStep, UninstallWindow, app, locale, paint};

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

/// Why the app is still there.
#[derive(Debug)]
pub enum Failure {
    /// Stopped by the user, and everything was put back.
    Cancelled,
    StayedOpen,
    Installer(String),
}

/// Removes the app and the chosen parts, telling each step; raising the flag stops it while it can be stopped.
pub type Work = dyn Fn(&[Part], &AtomicBool, &mut dyn FnMut(Step, u8)) -> Result<(), Failure> + Send + Sync;

pub fn shown_step(step: Step) -> InstallStep {
    match step {
        Step::Preparing => InstallStep::Preparing,
        Step::CheckingSpace => InstallStep::CheckingSpace,
        Step::Closing => InstallStep::Closing,
        Step::CopyingApp => InstallStep::CopyingApp,
        Step::CopyingHelper => InstallStep::CopyingHelper,
        Step::Shortcuts => InstallStep::Shortcuts,
        Step::Registering => InstallStep::Registering,
        Step::RemovingOld => InstallStep::RemovingOld,
        Step::Moving => InstallStep::Moving,
        Step::Finishing => InstallStep::Finishing,
        Step::Browsers => InstallStep::Browsers,
        Step::Unregistering => InstallStep::Unregistering,
        Step::RemovingShortcuts => InstallStep::RemovingShortcuts,
        Step::RemovingApp => InstallStep::RemovingApp,
        Step::RemovingHelper => InstallStep::RemovingHelper,
        Step::Firewall => InstallStep::Firewall,
        Step::Data => InstallStep::Data,
    }
}

fn dress(w: &UninstallWindow, s: &Settings) {
    let scheme = crate::theme::scheme(s.theme_mode, s.accent, w.get_system_dark());
    app::paint_theme(&w.global(), &scheme, s);
    locale::dress(&w.global());
    if let Some(hwnd) = crate::os::hwnd(w.window()) {
        crate::os::set_dark_title_bar(hwnd, scheme.dark, Some(paint::caption(&scheme)));
    }
}

/// Shows the window until it is closed. `folder` is where the data is.
pub fn show(folder: &Path, firewall: bool, log: &Path, work: Arc<Work>) -> Result<(), slint::PlatformError> {
    let file = folder.join(saganak_ipc::place::DATABASE);
    let settings = file
        .is_file()
        .then(|| Database::open(file).ok()?.values().settings().ok())
        .flatten()
        .unwrap_or_default();
    saganak_i18n::own::load(&folder.join("translations"));
    let lang = crate::language(&settings);
    saganak_i18n::set_language(&lang);
    crate::select_renderer();
    let w = UninstallWindow::new()?;
    locale::select(&lang);
    w.set_folder(folder.to_string_lossy().as_ref().into());
    w.set_firewall(firewall);
    w.set_log(log.to_string_lossy().as_ref().into());
    w.invoke_paint_widgets(app::widget_scheme(settings.theme_mode));
    dress(&w, &settings);
    let weak = w.as_weak();
    let again = Rc::new(move || {
        if let Some(w) = weak.upgrade() {
            dress(&w, &settings);
        }
    });
    let shown = Rc::clone(&again);
    w.on_system_theme_changed(move || again());
    // The title bar is there only once the window is.
    slint::Timer::single_shot(Duration::ZERO, move || shown());
    connect(&w, folder, work);
    w.run()
}

fn connect(w: &UninstallWindow, folder: &Path, work: Arc<Work>) {
    let stop: Rc<RefCell<Arc<AtomicBool>>> = Rc::default();
    let (weak, flag, data) = (w.as_weak(), Rc::clone(&stop), folder.to_owned());
    w.on_uninstall(move || {
        let Some(w) = weak.upgrade() else { return };
        let stop = Arc::new(AtomicBool::new(false));
        flag.replace(Arc::clone(&stop));
        w.set_stopping(false);
        w.set_percent(0);
        w.set_step(InstallStep::Closing);
        w.set_page(InstallPage::Progress);
        let (parts, weak, work, data) = (chosen(&w), w.as_weak(), Arc::clone(&work), data.clone());
        std::thread::spawn(move || {
            let mut pace = saganak_msi::Pace::default();
            let told = weak.clone();
            let end = work(&parts, &stop, &mut |step, percent| {
                pace.wait_before(step);
                let _ = told.upgrade_in_event_loop(move |w| {
                    w.set_step(shown_step(step));
                    w.set_percent(i32::from(percent).max(w.get_percent()));
                });
            });
            let kept = data.exists();
            let _ = weak.upgrade_in_event_loop(move |w| finish(&w, end, kept));
        });
    });
    let weak = w.as_weak();
    w.on_stop(move || {
        stop.borrow().store(true, Ordering::Relaxed);
        if let Some(w) = weak.upgrade() {
            w.set_stopping(true);
        }
    });
    let weak = w.as_weak();
    w.on_again(move || {
        if let Some(w) = weak.upgrade() {
            w.set_page(InstallPage::Start);
        }
    });
    let folder = folder.to_owned();
    w.on_open_folder(move || crate::platform::open_file(&folder));
    w.on_leave(|| {
        let _ = slint::quit_event_loop();
    });
    let weak = w.as_weak();
    w.window().on_close_requested(move || {
        if weak.upgrade().is_some_and(|w| w.get_page() == InstallPage::Progress) {
            slint::CloseRequestResponse::KeepWindowShown
        } else {
            slint::CloseRequestResponse::HideWindow
        }
    });
}

pub fn finish(w: &UninstallWindow, end: Result<(), Failure>, kept: bool) {
    w.set_kept(kept);
    w.set_page(match end {
        Ok(()) => InstallPage::Done,
        Err(Failure::Cancelled) => InstallPage::Start,
        Err(failure) => {
            w.set_stayed_open(matches!(failure, Failure::StayedOpen));
            w.set_reason(match failure {
                Failure::Installer(reason) => reason.into(),
                _ => slint::SharedString::default(),
            });
            InstallPage::Failed
        }
    });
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
