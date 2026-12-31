//! The setup's window and what its buttons do.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use saganak_domain::settings::{Settings, ThemeMode};
use saganak_ipc::place;
use saganak_msi::Step;
use slint::ComponentHandle;

use crate::work::{self, Failure, Plan};
use crate::{InstallPage, InstallStep, SetupWindow, folder, locale, paint, theme, title_bar};

const VERSION: &str = match option_env!("SAGANAK_VERSION") {
    Some(name) => name,
    None => env!("CARGO_PKG_VERSION"),
};

/// The code of the product in the package.
const PRODUCT: Option<&str> = option_env!("SAGANAK_PRODUCT");

fn shown_step(step: Step) -> InstallStep {
    match step {
        Step::CheckingSpace => InstallStep::CheckingSpace,
        Step::Closing => InstallStep::Closing,
        Step::CopyingApp => InstallStep::CopyingApp,
        Step::CopyingHelper => InstallStep::CopyingHelper,
        Step::Shortcuts => InstallStep::Shortcuts,
        Step::Registering => InstallStep::Registering,
        Step::RemovingOld => InstallStep::RemovingOld,
        Step::Moving => InstallStep::Moving,
        Step::Finishing => InstallStep::Finishing,
        // The others belong to uninstalling.
        _ => InstallStep::Preparing,
    }
}

/// As in the app.
const RENDERER: &str = if cfg!(target_pointer_width = "64") {
    "skia"
} else {
    "software"
};

pub fn dress(w: &SetupWindow, theme: ThemeMode) {
    let scheme = theme::scheme(theme, Settings::default().accent, w.get_system_dark());
    paint::colors(&w.global(), &scheme);
    locale::dress(&w.global());
    if let Some(hwnd) = title_bar::hwnd(w.window()) {
        title_bar::set_dark_title_bar(hwnd, scheme.dark, Some(paint::caption(&scheme)));
    }
}

pub fn run() -> Result<(), slint::PlatformError> {
    let language = saganak_i18n::tiers::for_system(sys_locale::get_locales()).code;
    saganak_i18n::set_language(language);
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name(RENDERER.into())
        .select()?;
    let w = SetupWindow::new()?;
    locale::select(language);
    let present = saganak_msi::installed();
    w.set_version(VERSION.into());
    w.set_same(present.as_ref().is_some_and(|p| Some(p.product.as_str()) == PRODUCT));
    w.set_installed(present.map_or_default(|p| p.version).into());
    let dir = place::installed_in().unwrap_or_else(folder::usual);
    let dir = folder::parse(&dir.to_string_lossy()).unwrap_or(dir);
    w.set_folder(dir.to_string_lossy().as_ref().into());
    w.set_log(work::log_file().to_string_lossy().as_ref().into());
    dress(&w, ThemeMode::System);
    let weak = w.as_weak();
    let again = Rc::new(move || {
        if let Some(w) = weak.upgrade() {
            dress(&w, ThemeMode::System);
        }
    });
    let shown = Rc::clone(&again);
    w.on_system_theme_changed(move || again());
    // The title bar is there only once the window is.
    slint::Timer::single_shot(Duration::ZERO, move || shown());
    connect(&w);
    w.run()?;
    if w.get_page() == InstallPage::Done
        && w.get_open_after()
        && let Some(folder) = folder::parse(&w.get_folder())
    {
        work::open(&folder);
    }
    Ok(())
}

fn connect(w: &SetupWindow) {
    let on = |f: fn(&SetupWindow)| {
        let weak = w.as_weak();
        move || {
            if let Some(w) = weak.upgrade() {
                f(&w);
            }
        }
    };
    w.on_folder_edited(on(|w| w.set_folder_ready(folder::parse(&w.get_folder()).is_some())));
    w.on_browse(on(browse));
    w.on_again(on(|w| w.set_page(InstallPage::Start)));
    w.on_leave(|| {
        let _ = slint::quit_event_loop();
    });
    let stop: Rc<RefCell<Arc<AtomicBool>>> = Rc::default();
    let (weak, flag) = (w.as_weak(), Rc::clone(&stop));
    w.on_install(move || {
        if let Some(w) = weak.upgrade() {
            let stop = Arc::new(AtomicBool::new(false));
            flag.replace(Arc::clone(&stop));
            install(&w, stop);
        }
    });
    let weak = w.as_weak();
    w.on_stop(move || {
        stop.borrow().store(true, Ordering::Relaxed);
        if let Some(w) = weak.upgrade() {
            w.set_stopping(true);
        }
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

fn browse(w: &SetupWindow) {
    let mut start: Option<PathBuf> = folder::parse(&w.get_folder());
    while start.as_ref().is_some_and(|dir| !dir.is_dir()) {
        start = start.and_then(|dir| dir.parent().map(PathBuf::from));
    }
    let mut dialog = rfd::AsyncFileDialog::new().set_parent(&w.window().window_handle());
    if let Some(dir) = start {
        dialog = dialog.set_directory(dir);
    }
    let weak = w.as_weak();
    let _ = slint::spawn_local(async move {
        let picked = dialog.pick_folder().await;
        if let (Some(picked), Some(w)) = (picked, weak.upgrade()) {
            w.set_folder(folder::inside(picked.path()).to_string_lossy().as_ref().into());
            w.invoke_folder_edited();
        }
    });
}

fn install(w: &SetupWindow, stop: Arc<AtomicBool>) {
    let Some(folder) = folder::parse(&w.get_folder()) else {
        return;
    };
    let plan = Plan {
        folder,
        update: !w.get_installed().is_empty(),
        same: w.get_same(),
        shortcut: w.get_shortcut(),
        autostart: w.get_autostart(),
    };
    w.set_stopping(false);
    w.set_percent(0);
    w.set_step(InstallStep::Preparing);
    w.set_page(InstallPage::Progress);
    let weak = w.as_weak();
    std::thread::spawn(move || {
        let mut pace = saganak_msi::Pace::default();
        let told = weak.clone();
        let end = work::install(&plan, &stop, &mut |step, percent| {
            pace.wait_before(step);
            let _ = told.upgrade_in_event_loop(move |w| {
                w.set_step(shown_step(step));
                w.set_percent(i32::from(percent).max(w.get_percent()));
            });
        });
        let _ = weak.upgrade_in_event_loop(move |w| finish(&w, end));
    });
}

pub fn finish(w: &SetupWindow, end: Result<(), Failure>) {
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
