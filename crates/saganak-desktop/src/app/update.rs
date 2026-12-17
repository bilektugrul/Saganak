//! Offering a newer Sağanak: the check at start, the banner, and installing it with Windows Installer.

use std::cell::RefCell;
use std::os::windows::process::CommandExt;
use std::rc::Rc;

use saganak_service::Release;
use slint::{ComponentHandle, SharedString};

use super::{Presenter, later};
use crate::SettingsState;

const VERSION: &str = env!("CARGO_PKG_VERSION");
const DETACHED: u32 = 0x0000_0008;

thread_local! {
    static OFFER: RefCell<Option<Release>> = const { RefCell::new(None) };
}

impl Presenter {
    /// Looks for a newer release; `quiet` checks at start say nothing when there is none.
    pub(super) fn check_update(self: &Rc<Self>, quiet: bool) {
        let service = self.service.clone();
        self.rt.spawn(async move {
            let found = service.check_update(VERSION, ".msi").await;
            later(move |p| {
                let status = match &found {
                    Ok(Some(r)) => p.texts.get("update_found", &[&r.version]),
                    Ok(None) => p.texts.get("update_none", &[&VERSION]),
                    Err(e) => p.texts.get("update_failed", &[&e.to_string()]),
                };
                if let Some(w) = p.window() {
                    if !quiet || matches!(found, Ok(Some(_))) {
                        w.global::<SettingsState>().set_update_status(status.into());
                    }
                    if let Ok(Some(r)) = &found {
                        w.set_update_version(r.version.as_str().into());
                    }
                }
                if let Ok(Some(r)) = found {
                    OFFER.with(|o| *o.borrow_mut() = Some(r));
                }
            });
        });
    }

    pub(super) fn update_later(&self) {
        if let Some(w) = self.window() {
            w.set_update_version(SharedString::new());
        }
    }

    /// Fetches the installer, starts it and quits so it can replace the running files.
    pub(super) fn update_install(self: &Rc<Self>) {
        let Some(release) = OFFER.with(|o| o.borrow().clone()) else {
            return;
        };
        if let Some(w) = self.window() {
            w.set_update_progress(0.0);
        }
        let service = self.service.clone();
        let dir = std::env::temp_dir();
        self.rt.spawn(async move {
            let result = service
                .download_update(&release, &dir, |done, total| {
                    #[allow(clippy::cast_precision_loss)]
                    let f = if total > 0 { done as f32 / total as f32 } else { 0.0 };
                    later(move |p| {
                        if let Some(w) = p.window() {
                            w.set_update_progress(f.min(1.0));
                        }
                    });
                })
                .await;
            later(move |p| match result {
                Ok(path) => {
                    let started = std::process::Command::new("msiexec")
                        .arg("/i")
                        .arg(&path)
                        .arg("/passive")
                        .creation_flags(DETACHED)
                        .spawn();
                    if started.is_ok() {
                        crate::win::tray::remove();
                        let _ = slint::quit_event_loop();
                    } else if let Some(w) = p.window() {
                        w.set_update_progress(-1.0);
                    }
                }
                Err(e) => {
                    if let Some(w) = p.window() {
                        w.set_update_progress(-1.0);
                        w.global::<SettingsState>()
                            .set_update_status(p.texts.get("update_failed", &[&e.to_string()]).into());
                    }
                }
            });
        });
    }
}
