//! Offering a newer Sağanak: the check at start, the banner, and installing it.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use saganak_i18n::texts;
use saganak_net::DownloadError;
use saganak_service::{Installed, Release};
use slint::SharedString;

use super::{Presenter, later};
use crate::version;

thread_local! {
    static OFFER: RefCell<Option<Release>> = const { RefCell::new(None) };
}

fn installed() -> Installed {
    Installed {
        version: version::NUMBER.to_owned(),
        build: version::build(),
        reference: version::reference(),
    }
}

impl Presenter {
    /// Looks for a newer release; `quiet` checks at start say nothing when there is none.
    pub(super) fn check_update(self: &Rc<Self>, quiet: bool) {
        let service = self.service.clone();
        self.rt.spawn(async move {
            let found = service
                .check_update(&installed(), crate::os::update::EXTENSION)
                .await
                .map(|answer| answer.offer);
            later(move |p| {
                let status = match &found {
                    Ok(Some(r)) => texts().get("update_found", &[&r.version]),
                    Ok(None) => texts().get("update_none", &[&version::name()]),
                    Err(e) => texts().get("update_failed", &[&e.to_string()]),
                };
                if !quiet || matches!(found, Ok(Some(_))) {
                    p.with_settings(|st| st.set_update_status(status.into()));
                }
                if let (Ok(Some(r)), Some(w)) = (&found, p.window()) {
                    w.set_update_version(r.version.as_str().into());
                    w.set_update_by_hand(!crate::os::update::can_install());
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
            w.set_update_error(SharedString::new());
        }
    }

    /// Fetches the installer, starts it and quits so it can replace the running files; opens the release's page where
    /// that can't work.
    pub(super) fn update_install(self: &Rc<Self>) {
        let Some(release) = OFFER.with(|o| o.borrow().clone()) else {
            return;
        };
        if !crate::os::update::can_install() {
            crate::platform::open_url(&release.page);
            return;
        }
        if let Some(w) = self.window() {
            w.set_update_error(SharedString::new());
            w.set_update_progress(0.0);
        }
        let service = self.service.clone();
        let dir = crate::platform::data_dir().join("cache").join("updates");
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
            later(move |p| p.update_fetched(result));
        });
    }

    fn update_fetched(&self, result: Result<PathBuf, DownloadError>) {
        let error = match result {
            Ok(path) if crate::os::update::install(&path) => {
                crate::os::tray::remove();
                let _ = slint::quit_event_loop();
                return;
            }
            Ok(_) => texts().get("update_install_failed", &[]),
            Err(e) => texts().get("update_download_failed", &[&e]),
        };
        if let Some(w) = self.window() {
            w.set_update_progress(-1.0);
            w.set_update_error(error.as_str().into());
        }
        self.with_settings(|st| st.set_update_status(error.into()));
    }
}
