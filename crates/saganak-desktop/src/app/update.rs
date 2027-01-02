//! Offering a newer Sağanak: the check at start, the banner, and installing it.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

use saganak_domain::settings::UpdateChannel;
use saganak_i18n::texts;
use saganak_net::DownloadError;
use saganak_service::{Installed, LATEST_BUILD_PAGE, Release, UpdateAnswer, UpdateNote, VersionNotes};
use slint::{ComponentHandle, SharedString};

use super::update_window::note_lines;
use super::{Presenter, later};
use crate::{UpdateState, version};

/// What is offered and how far it has come.
struct Offered {
    release: Release,
    notes: Vec<VersionNotes>,
    changes: Option<u32>,
    /// "Later" hides it until it is found again.
    put_off: bool,
    error: String,
    percent: Option<u8>,
    fetching: Option<tokio::task::AbortHandle>,
}

thread_local! {
    static OFFER: RefCell<Option<Offered>> = const { RefCell::new(None) };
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

/// Shows the offer in the window of `to`.
fn paint(offered: Option<&Offered>, to: &UpdateState<'_>) {
    let shown = offered.filter(|o| !o.put_off);
    to.set_version(shown.map_or("", |o| offer_name(&o.release)).into());
    to.set_is_build(shown.is_some_and(|o| o.release.build.is_some()));
    let changes = shown.and_then(|o| o.changes);
    to.set_changes(changes.map_or(-1, |n| i32::try_from(n).unwrap_or(i32::MAX)));
    let percent = shown.and_then(|o| o.percent);
    to.set_progress(percent.map_or(-1.0, |p| f32::from(p) / 100.0));
    to.set_error(shown.map_or("", |o| o.error.as_str()).into());
    to.set_by_hand(!crate::os::update::can_install());
}

/// Whether a finished look offers what it found: one nobody asked for keeps quiet about what is ignored and about a
/// build with nothing to list.
fn offers(answer: &UpdateAnswer, quiet: bool) -> bool {
    answer.offer.is_some() && !(quiet && (answer.ignored || answer.changes == Some(0)))
}

fn percent_of(done: u64, total: u64) -> u8 {
    if total == 0 {
        return 0;
    }
    u8::try_from((done.saturating_mul(100) / total).min(100)).unwrap_or(100)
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
                if quiet && !found.as_ref().is_ok_and(|answer| offers(answer, quiet)) {
                    return;
                }
                let status = status_text(&found, channel, version::name(), version::is_development());
                p.with_settings(|st| st.set_update_status(status.into()));
                if let Ok(answer) = found {
                    p.show_offer(answer);
                }
            });
        });
    }

    /// Offers what a look found. The same offer found again stays as far as it is, and keeps its notes when they can't
    /// be read any more; anything else ends its download.
    fn show_offer(&self, answer: UpdateAnswer) {
        let id = answer.offer.as_ref().map(Release::id);
        let another = OFFER.with_borrow(|o| o.as_ref().map(|o| o.release.id()) != id);
        let renewed = OFFER.with_borrow_mut(|offered| {
            let kept = offered.take();
            if another && let Some(task) = kept.as_ref().and_then(|o| o.fetching.as_ref()) {
                task.abort();
            }
            let Some(release) = answer.offer else { return false };
            let mut fresh = Offered {
                release,
                notes: answer.notes,
                changes: answer.changes,
                put_off: false,
                error: String::new(),
                percent: None,
                fetching: None,
            };
            let mut renewed = true;
            if let Some(o) = kept.filter(|_| !another) {
                renewed = !fresh.notes.is_empty() && fresh.notes != o.notes;
                if fresh.notes.is_empty() && !o.notes.is_empty() {
                    fresh.release = o.release;
                    fresh.notes = o.notes;
                    fresh.changes = o.changes;
                }
                fresh.error = o.error;
                fresh.percent = o.percent;
                fresh.fetching = o.fetching;
            }
            *offered = Some(fresh);
            renewed
        });
        self.paint_update();
        if renewed {
            self.paint_notes(another);
        }
    }

    pub(super) fn paint_update(&self) {
        if !Self::update_offered() {
            self.close_update();
        }
        OFFER.with_borrow(|o| {
            if let Some(w) = self.window() {
                paint(o.as_ref(), &w.global());
            }
            if let Some(w) = self.update_window() {
                paint(o.as_ref(), &w.global());
            }
        });
    }

    pub(super) fn update_notes() -> Vec<crate::NoteLine> {
        OFFER.with_borrow(|o| o.as_ref().map_or_else(Vec::new, |o| note_lines(&o.notes)))
    }

    pub(super) fn update_offered() -> bool {
        OFFER.with_borrow(|o| o.as_ref().is_some_and(|o| !o.put_off))
    }

    fn change_offer(&self, change: impl FnOnce(&mut Offered)) {
        OFFER.with_borrow_mut(|o| {
            if let Some(o) = o {
                change(o);
            }
        });
        self.paint_update();
    }

    /// Forgets what the other channel offered and looks at the chosen one.
    pub(super) fn channel_changed(self: &Rc<Self>) {
        self.show_offer(UpdateAnswer::default());
        self.with_settings(|st| st.set_update_status(SharedString::new()));
        self.check_update(false);
    }

    pub(super) fn update_later(&self) {
        self.change_offer(|o| o.put_off = true);
    }

    /// Hides the offer for good; only a look somebody asks for finds it again.
    pub(super) fn update_ignore(&self) {
        let id = OFFER.with_borrow(|o| {
            let o = o.as_ref().filter(|o| o.fetching.is_none())?;
            Some(o.release.id())
        });
        if let Some(id) = id {
            self.service.ignore_update(&id);
            self.show_offer(UpdateAnswer::default());
        }
    }

    /// Opens the page that lists what is new in the offer.
    pub(super) fn update_page() {
        if let Some(page) = OFFER.with_borrow(|o| o.as_ref().map(|o| o.release.page.clone())) {
            crate::platform::open_url(&page);
        }
    }

    /// Fetches the installer, starts it and quits so it can replace the running files; opens the release's page where
    /// that can't work.
    pub(super) fn update_install(self: &Rc<Self>) {
        let idle = OFFER.with_borrow(|o| {
            let o = o.as_ref().filter(|o| o.fetching.is_none())?;
            Some(o.release.clone())
        });
        let Some(release) = idle else { return };
        if !crate::os::update::can_install() {
            let page = if release.build.is_some() {
                LATEST_BUILD_PAGE
            } else {
                &release.page
            };
            crate::platform::open_url(page);
            return;
        }
        let service = self.service.clone();
        let dir = crate::platform::data_dir().join("cache").join("updates");
        let told = Cell::new(0);
        let progress = move |done, total| {
            let percent = percent_of(done, total);
            if told.replace(percent) != percent {
                later(move |p| p.update_progress(percent));
            }
        };
        let task = self.rt.spawn(async move {
            let result = service.download_update(&release, &dir, progress).await;
            later(move |p| p.update_fetched(&release.id(), result));
        });
        self.change_offer(|o| {
            o.error.clear();
            o.percent = Some(0);
            o.fetching = Some(task.abort_handle());
        });
    }

    fn update_progress(&self, percent: u8) {
        self.change_offer(|o| {
            if o.fetching.is_some() {
                o.percent = Some(percent);
            }
        });
    }

    /// Installs what was fetched for the offer called `id`, unless something else is offered by now.
    fn update_fetched(self: &Rc<Self>, id: &str, result: Result<PathBuf, DownloadError>) {
        let awaited = OFFER.with_borrow(|o| o.as_ref().is_some_and(|o| o.fetching.is_some() && o.release.id() == id));
        if !awaited {
            return;
        }
        let gone = matches!(result, Err(DownloadError::Http { code: 404, .. }));
        let error = match result {
            Ok(path) if crate::os::update::install(&path, &self.settings.borrow()) => {
                crate::os::tray::remove();
                let _ = slint::quit_event_loop();
                return;
            }
            Ok(_) => texts().get("update_install_failed", &[]),
            Err(e) => texts().get("update_download_failed", &[&e]),
        };
        self.with_settings(|st| st.set_update_status(error.as_str().into()));
        self.change_offer(|o| {
            o.fetching = None;
            o.percent = None;
            o.error = error;
        });
        if gone {
            self.check_update(false);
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
    fn a_quiet_look_keeps_what_nobody_wants_to_itself() {
        let answer = |ignored, changes| UpdateAnswer {
            offer: Some(release(None)),
            ignored,
            changes,
            ..UpdateAnswer::default()
        };
        let mut shown = Vec::new();
        for ignored in [false, true] {
            for changes in [None, Some(0), Some(3)] {
                let answer = answer(ignored, changes);
                assert!(offers(&answer, false), "a look somebody asked for");
                if offers(&answer, true) {
                    shown.push((ignored, changes));
                }
            }
        }
        assert_eq!(shown, [(false, None), (false, Some(3))]);
        assert!([true, false].iter().all(|q| !offers(&UpdateAnswer::default(), *q)));
    }

    #[test]
    fn the_progress_stays_within_a_hundred() {
        let cases = [(0, 0), (5, 0), (0, 10), (1, 3), (10, 10), (20, 10), (u64::MAX, 1)];
        let percents = cases.map(|(done, total)| percent_of(done, total));
        assert_eq!(percents, [0, 0, 0, 33, 100, 100, 100]);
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
