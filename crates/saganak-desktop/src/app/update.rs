//! Offering a newer Sağanak: the check at start, the banner, and installing it.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

use saganak_domain::settings::UpdateChannel;
use saganak_i18n::texts;
use saganak_net::DownloadError;
use saganak_service::{Installed, LATEST_BUILD_PAGE, Release, UpdateAnswer, UpdateNote};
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

/// How many commits a Latest Build is ahead of the running one; 0 for a release.
fn changes(release: &Release, own: Option<u32>) -> i32 {
    let ahead = release
        .build
        .as_ref()
        .zip(own)
        .map(|(b, own)| b.number.saturating_sub(own));
    ahead.map_or(0, |n| i32::try_from(n).unwrap_or(i32::MAX))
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
            w.set_update_version(offer.as_ref().map_or("", offer_name).into());
            w.set_update_changes(offer.as_ref().map_or(0, |r| changes(r, version::build())));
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

    /// Opens the page that lists what is new in the offer.
    pub(super) fn update_page() {
        if let Some(release) = OFFER.with_borrow(Clone::clone) {
            crate::platform::open_url(&release.page);
        }
    }

    /// Fetches the installer, starts it and quits so it can replace the running files; opens the release's page where
    /// that can't work.
    pub(super) fn update_install(self: &Rc<Self>) {
        let Some(release) = OFFER.with_borrow(Clone::clone) else {
            return;
        };
        if !crate::os::update::can_install() {
            let page = if release.build.is_some() {
                LATEST_BUILD_PAGE
            } else {
                &release.page
            };
            crate::platform::open_url(page);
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
            later(move |p| p.update_fetched(&release, result));
        });
    }

    /// Installs what was fetched for `release`, unless something else is offered by now.
    fn update_fetched(self: &Rc<Self>, release: &Release, result: Result<PathBuf, DownloadError>) {
        if OFFER.with_borrow(|o| o.as_ref() != Some(release)) {
            if let Some(w) = self.window() {
                w.set_update_progress(-1.0);
            }
            return;
        }
        let gone = matches!(result, Err(DownloadError::Http { code: 404, .. }));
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
        if gone {
            self.check_update(true);
        }
    }
}

#[cfg(test)]
mod tests {
    use saganak_service::UpdateBuild;

    use super::*;

    fn release(build: Option<UpdateBuild>) -> Release {
        Release {
            version: "0.9.0".into(),
            page: String::new(),
            asset_name: String::new(),
            asset_url: String::new(),
            size: 0,
            sha256: None,
            build,
        }
    }

    #[test]
    fn counts_the_changes_of_a_build() {
        let build = |number| {
            release(Some(UpdateBuild {
                number,
                commit: String::new(),
            }))
        };
        let counted = [
            changes(&build(114), Some(100)),
            changes(&build(u32::MAX), Some(1)),
            changes(&build(114), None),
            changes(&release(None), Some(100)),
        ];
        assert_eq!(counted, [14, i32::MAX, 0, 0]);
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
            ..UpdateAnswer::default()
        };
        let nothing = |note| UpdateAnswer {
            note,
            ..UpdateAnswer::default()
        };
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
