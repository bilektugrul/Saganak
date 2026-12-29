//! Offering a newer Sağanak: the check at start, the banner, and installing it.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

use saganak_domain::settings::UpdateChannel;
use saganak_i18n::texts;
use saganak_net::DownloadError;
use saganak_service::{Installed, Release, UpdateAnswer, UpdateNote};
use slint::SharedString;

use super::{Presenter, later};
use crate::version;

thread_local! {
    static OFFER: RefCell<Option<Release>> = const { RefCell::new(None) };
    /// Counts the looks for updates, so that only the answer of the last one counts.
    static ROUND: Cell<u64> = const { Cell::new(0) };
}

fn installed() -> Installed {
    Installed {
        version: version::NUMBER.to_owned(),
        build: version::build(),
        reference: version::reference(),
    }
}

/// What to call the offer: the release's version, or the short commit of a Latest Build.
fn offer_name(release: &Release) -> &str {
    let build = release.build.as_ref();
    build.map_or(release.version.as_str(), |b| b.commit.get(..7).unwrap_or(&b.commit))
}

/// What the settings say about a finished look; `own` is this build's name and `development` whether it is no release.
fn status_text(
    found: &Result<UpdateAnswer, DownloadError>,
    channel: UpdateChannel,
    own: &str,
    development: bool,
) -> String {
    let answer = match found {
        Ok(answer) => answer,
        Err(e) => return texts().get("update_failed", &[e]),
    };
    if let Some(release) = &answer.offer {
        let key = if release.build.is_some() {
            "update_build_found"
        } else {
            "update_found"
        };
        return texts().get(key, &[&offer_name(release)]);
    }
    match (answer.note, channel) {
        (Some(UpdateNote::NoBuild), _) => texts().get("update_no_build", &[]),
        (Some(UpdateNote::Unnumbered), _) => texts().get("update_unnumbered", &[]),
        (None, UpdateChannel::Latest) => texts().get("update_build_none", &[&own]),
        (None, UpdateChannel::Release) if development => texts().get("update_stay", &[]),
        (None, UpdateChannel::Release) => texts().get("update_none", &[&own]),
    }
}

impl Presenter {
    /// Looks for something newer on the chosen channel; `quiet` checks at start say nothing when there is nothing.
    pub(super) fn check_update(self: &Rc<Self>, quiet: bool) {
        let round = ROUND.get() + 1;
        ROUND.set(round);
        let channel = self.settings.borrow().update_channel;
        let service = self.service.clone();
        self.rt.spawn(async move {
            let found = service.check_update(&installed(), crate::os::update::EXTENSION).await;
            later(move |p| {
                if ROUND.get() != round {
                    return;
                }
                if !quiet || matches!(&found, Ok(answer) if answer.offer.is_some()) {
                    let status = status_text(&found, channel, version::name(), version::is_development());
                    p.with_settings(|st| st.set_update_status(status.into()));
                }
                if let Ok(answer) = found {
                    p.show_offer(answer.offer);
                }
            });
        });
    }

    fn show_offer(&self, offer: Option<Release>) {
        let same = OFFER.with_borrow(|o| *o == offer);
        if let Some(w) = self.window() {
            w.set_update_version(offer.as_ref().map(offer_name).unwrap_or_default().into());
            w.set_update_by_hand(!crate::os::update::can_install());
            if !same {
                w.set_update_error(SharedString::new());
            }
        }
        OFFER.set(offer);
    }

    /// Forgets what the other channel offered and looks at the chosen one.
    pub(super) fn channel_changed(self: &Rc<Self>) {
        self.show_offer(None);
        self.with_settings(|st| st.set_update_status(SharedString::new()));
        self.check_update(false);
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

#[cfg(test)]
mod tests {
    use saganak_service::UpdateBuild;

    use super::*;

    fn release(build: Option<UpdateBuild>) -> Release {
        Release {
            version: "0.9.0".into(),
            notes: String::new(),
            page: String::new(),
            asset_name: String::new(),
            asset_url: String::new(),
            size: 0,
            sha256: None,
            build,
        }
    }

    #[test]
    fn the_status_says_what_was_found() {
        use UpdateChannel::{Latest, Release as Releases};
        let build = UpdateBuild {
            number: 110,
            commit: "0123456789".repeat(4),
        };
        let offer = |release| UpdateAnswer {
            offer: Some(release),
            note: None,
        };
        let nothing = |note| UpdateAnswer { offer: None, note };
        let told = |answer: UpdateAnswer, channel, development| status_text(&Ok(answer), channel, "own", development);
        let failed = status_text(&Err(DownloadError::Unknown("no net".into())), Latest, "own", true);
        let got = [
            told(offer(release(Some(build))), Latest, true),
            told(offer(release(None)), Latest, true),
            told(offer(release(None)), Releases, false),
            told(nothing(None), Latest, true),
            told(nothing(Some(UpdateNote::NoBuild)), Latest, false),
            told(nothing(Some(UpdateNote::Unnumbered)), Latest, true),
            told(nothing(None), Releases, true),
            told(nothing(None), Releases, false),
            failed,
        ];
        let text = |key: &str, arg: &str| texts().get(key, &[&arg]);
        let expected = [
            text("update_build_found", "0123456"),
            text("update_found", "0.9.0"),
            text("update_found", "0.9.0"),
            text("update_build_none", "own"),
            text("update_no_build", ""),
            text("update_unnumbered", ""),
            text("update_stay", ""),
            text("update_none", "own"),
            text("update_failed", "no net"),
        ];
        assert_eq!(got, expected);
        let different: std::collections::BTreeSet<&String> = got.iter().collect();
        assert_eq!(different.len(), 8, "only the two releases read the same: {got:#?}");
    }
}
