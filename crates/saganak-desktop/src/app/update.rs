//! Offering a newer Sağanak: the check at start, the banner, and installing it.

use std::cell::RefCell;
use std::rc::Rc;

use saganak_i18n::texts;
use saganak_service::Release;
use slint::{ComponentHandle, SharedString};

use super::{Presenter, later};
use crate::{SettingsState, version};

thread_local! {
    static OFFER: RefCell<Option<Release>> = const { RefCell::new(None) };
}

impl Presenter {
    /// Looks for a newer release; `quiet` checks at start say nothing when there is none.
    pub(super) fn check_update(self: &Rc<Self>, quiet: bool) {
        let service = self.service.clone();
        self.rt.spawn(async move {
            let found = service
                .check_update(version::NUMBER, crate::os::update::EXTENSION)
                .await;
            later(move |p| {
                let status = match &found {
                    Ok(Some(r)) => texts().get("update_found", &[&r.version]),
                    Ok(None) => texts().get("update_none", &[&version::name()]),
                    Err(e) => texts().get("update_failed", &[&e.to_string()]),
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
                    if crate::os::update::install(&path) {
                        crate::os::tray::remove();
                        let _ = slint::quit_event_loop();
                    } else if let Some(w) = p.window() {
                        w.set_update_progress(-1.0);
                    }
                }
                Err(e) => {
                    if let Some(w) = p.window() {
                        w.set_update_progress(-1.0);
                        w.global::<SettingsState>()
                            .set_update_status(texts().get("update_failed", &[&e.to_string()]).into());
                    }
                }
            });
        });
    }
}
