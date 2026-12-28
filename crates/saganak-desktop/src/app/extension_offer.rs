//! The browser extension offer: which browsers are here and where the extension already talks to the app, the
//! window shown at start while no browser has it, and the buttons that set it up.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::SystemTime;

use saganak_i18n::texts;
use saganak_ipc::browsers::Family;
use saganak_ipc::seen;
use saganak_service::ExtensionRelease;
use slint::{ComponentHandle, ModelRc, VecModel};

use super::{Presenter, later};
use crate::browsers::{self, Installed, Row, RowState};
use crate::extension_install::{self, InstallError};
use crate::{ExtensionState, OfferRow};

const RELEASES_PAGE: &str = "https://github.com/bilektugrul/Saganak/releases";

#[derive(Default)]
struct Offer {
    installed: Option<Vec<Installed>>,
    latest: Option<ExtensionRelease>,
    shown: bool,
    decided: bool,
    rows: Vec<Row>,
    busy: Vec<String>,
    errors: HashMap<String, String>,
    manual: Vec<String>,
    timer: Option<slint::Timer>,
    seen_changed: Option<SystemTime>,
    chromium_folder: Option<PathBuf>,
}

thread_local! {
    static OFFER: RefCell<Offer> = RefCell::default();
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn address(row: &Row) -> &'static str {
    match row.key.as_str() {
        "edge" => "edge://extensions",
        "brave" => "brave://extensions",
        "opera" => "opera://extensions",
        "vivaldi" => "vivaldi://extensions",
        _ => "chrome://extensions",
    }
}

impl Presenter {
    /// The offer that is open, or would open: the one shown at start is over the main window; otherwise somebody picked a
    /// browser in the settings.
    fn with_offer(&self, change: impl FnOnce(&ExtensionState<'_>)) {
        let main = self.window();
        if let Some(main) = main.as_ref().filter(|w| w.global::<ExtensionState>().get_open()) {
            change(&main.global());
        } else if let Some(w) = self.settings_window() {
            change(&w.global());
        } else if let Some(main) = main {
            change(&main.global());
        }
    }

    /// Looks for the installed browsers and the newest extension off the interface thread.
    pub(super) fn start_extension_watch(self: &Rc<Self>) {
        self.rescan_browsers();
        if self.settings.borrow().check_updates {
            let service = self.service.clone();
            self.rt.spawn(async move {
                let latest = service.latest_extension().await;
                later(move |p| {
                    OFFER.with_borrow_mut(|o| o.latest = latest);
                    p.refresh_extension_rows();
                });
            });
        }
    }

    pub(super) fn rescan_browsers(&self) {
        self.rt.spawn(async move {
            let found = tokio::task::spawn_blocking(browsers::scan).await.unwrap_or_default();
            later(move |p| {
                OFFER.with_borrow_mut(|o| o.installed = Some(found));
                p.maybe_offer_extension();
                p.refresh_extension_rows();
            });
        });
    }

    /// The window was shown; the offer waits for it (a start in the tray shows it later).
    pub(super) fn extension_window_shown(&self) {
        OFFER.with_borrow_mut(|o| o.shown = true);
        self.maybe_offer_extension();
    }

    /// Decides once, when both the scan and the window are ready, whether to offer the extension.
    fn maybe_offer_extension(&self) {
        let ready = OFFER.with_borrow(|o| !o.decided && o.shown && o.installed.is_some());
        if !ready {
            return;
        }
        OFFER.with_borrow_mut(|o| o.decided = true);
        let data = saganak_ipc::data_dir();
        let seen_any = !seen::read(&data).is_empty() || seen::seen_before_upgrade(&data);
        let rows = Self::extension_rows();
        let wanted = self.settings.borrow().extension_offer_at_start;
        if browsers::worth_offering(&rows, seen_any, wanted, !saganak_ipc::default_data_dir()) {
            self.open_extension_offer();
        }
    }

    pub(super) fn open_extension_offer(&self) {
        let Some(w) = self.window() else { return };
        let st = w.global::<ExtensionState>();
        st.set_page(0);
        st.set_dont_ask(!self.settings.borrow().extension_offer_at_start);
        st.set_connected("".into());
        self.refresh_extension_rows();
        st.set_open(true);
        let timer = slint::Timer::default();
        timer.start(slint::TimerMode::Repeated, std::time::Duration::from_secs(1), || {
            super::with_presenter(|p| p.extension_seen_tick());
        });
        OFFER.with_borrow_mut(|o| {
            o.seen_changed = seen::changed_at(&saganak_ipc::data_dir());
            o.timer = Some(timer);
        });
    }

    /// While the window is open: a browser that connects shows up at once.
    fn extension_seen_tick(&self) {
        let changed = seen::changed_at(&saganak_ipc::data_dir());
        let before = OFFER.with_borrow_mut(|o| std::mem::replace(&mut o.seen_changed, changed));
        if changed == before {
            return;
        }
        let was: Vec<String> = OFFER.with_borrow(|o| {
            o.rows
                .iter()
                .filter(|r| matches!(r.state, RowState::Connected { .. }))
                .map(|r| r.key.clone())
                .collect()
        });
        self.refresh_extension_rows();
        let now_connected = OFFER.with_borrow(|o| {
            o.rows
                .iter()
                .find(|r| matches!(r.state, RowState::Connected { .. }) && !was.contains(&r.key))
                .map(|r| r.name.clone())
        });
        if let Some(name) = now_connected {
            self.with_offer(|st| st.set_connected(name.into()));
        }
    }

    fn extension_rows() -> Vec<Row> {
        let data = saganak_ipc::data_dir();
        let registered = crate::os::firefox::registered(&data);
        let (installed, latest) = OFFER.with_borrow(|o| {
            (
                o.installed.clone().unwrap_or_default(),
                o.latest.as_ref().map(|l| l.version.clone()),
            )
        });
        browsers::rows(&installed, &seen::read(&data), latest.as_deref(), now(), |_: Family| {
            registered
        })
    }

    fn detail(row: &Row) -> String {
        match &row.state {
            RowState::Connected { version } => {
                let mut parts = Vec::new();
                if let Some(v) = version {
                    parts.push(texts().get("ext_version", &[v]));
                }
                if row.stale {
                    parts.push(texts().get("ext_stale", &[]));
                }
                parts.join(" · ")
            }
            RowState::Outdated { version, latest } => texts().get("ext_update", &[version, latest]),
            RowState::Missing => String::new(),
            RowState::NeedsRepair => texts().get("ext_repair", &[]),
        }
    }

    pub(super) fn refresh_extension_rows(&self) {
        let rows = Self::extension_rows();
        let view: Vec<OfferRow> = OFFER.with_borrow(|o| {
            rows.iter()
                .map(|r| OfferRow {
                    name: r.name.as_str().into(),
                    initial: r
                        .name
                        .chars()
                        .next()
                        .map_or_else(String::new, |c| c.to_uppercase().to_string())
                        .into(),
                    gecko: r.family == Family::Gecko,
                    state: match r.state {
                        RowState::Connected { .. } => 0,
                        RowState::Outdated { .. } => 1,
                        RowState::Missing => 2,
                        RowState::NeedsRepair => 3,
                    },
                    detail: Self::detail(r).into(),
                    busy: o.busy.contains(&r.key),
                    error: o.errors.get(&r.key).cloned().unwrap_or_default().into(),
                    manual: o.manual.contains(&r.key),
                })
                .collect()
        });
        OFFER.with_borrow_mut(|o| o.rows = rows);
        let view = ModelRc::new(VecModel::from(view));
        if let Some(w) = self.window() {
            w.global::<ExtensionState>().set_rows(view.clone());
        }
        if let Some(w) = self.settings_window() {
            w.global::<ExtensionState>().set_rows(view);
        }
    }

    fn row_at(i: i32) -> Option<Row> {
        OFFER.with_borrow(|o| usize::try_from(i).ok().and_then(|i| o.rows.get(i).cloned()))
    }

    pub(super) fn extension_act(&self, i: i32) {
        let Some(row) = Self::row_at(i) else { return };
        if row.state == RowState::NeedsRepair {
            let _ = crate::os::firefox::register(&saganak_ipc::data_dir());
            self.refresh_extension_rows();
            return;
        }
        OFFER.with_borrow_mut(|o| {
            o.busy.push(row.key.clone());
            o.errors.remove(&row.key);
        });
        self.refresh_extension_rows();
        let service = self.service.clone();
        let cached = OFFER.with_borrow(|o| o.latest.clone());
        let data = saganak_ipc::data_dir();
        self.rt.spawn(async move {
            let latest = match cached {
                Some(l) => Some(l),
                None => service.latest_extension().await,
            };
            let result = match &latest {
                None => Err(InstallError::NotPublished),
                Some(release) if row.family == Family::Gecko => {
                    extension_install::firefox_file(&service, release, &data, row.program.as_deref()).await
                }
                Some(release) => extension_install::chromium_folder(&service, release, &data).await,
            };
            later(move |p| p.extension_installed(&row, latest, result));
        });
    }

    fn extension_installed(&self, row: &Row, latest: Option<ExtensionRelease>, result: Result<PathBuf, InstallError>) {
        OFFER.with_borrow_mut(|o| {
            o.busy.retain(|k| k != &row.key);
            if latest.is_some() {
                o.latest = latest;
            }
        });
        match result {
            Ok(path) if row.family == Family::Gecko => extension_install::open_with(row.program.as_deref(), &path),
            Ok(folder) => {
                self.with_offer(|st| {
                    if !st.get_open() {
                        st.set_dont_ask(!self.settings.borrow().extension_offer_at_start);
                    }
                    st.set_steps_browser(row.name.as_str().into());
                    st.set_steps_address(address(row).into());
                    st.set_steps_folder(folder.display().to_string().into());
                    st.set_page(1);
                    st.set_open(true);
                });
                OFFER.with_borrow_mut(|o| o.chromium_folder = Some(folder));
            }
            Err(InstallError::NotPublished) => OFFER.with_borrow_mut(|o| o.manual.push(row.key.clone())),
            Err(InstallError::Failed(e)) => {
                let text = texts().get("ext_failed", &[&e]);
                OFFER.with_borrow_mut(|o| {
                    o.errors.insert(row.key.clone(), text);
                    o.manual.push(row.key.clone());
                });
            }
        }
        self.refresh_extension_rows();
    }

    pub(super) fn extension_manual() {
        let page = OFFER
            .with_borrow(|o| o.latest.as_ref().map(|l| l.page.clone()))
            .filter(|p| !p.is_empty());
        crate::platform::open_url(page.as_deref().unwrap_or(RELEASES_PAGE));
    }

    pub(super) fn extension_not_now(&self) {
        self.with_offer(|st| {
            let ask = !st.get_dont_ask();
            if ask != self.settings.borrow().extension_offer_at_start {
                self.service.update_settings(|s| s.extension_offer_at_start = ask);
            }
            st.set_open(false);
        });
        OFFER.with_borrow_mut(|o| o.timer = None);
    }

    pub(super) fn extension_open_folder() {
        if let Some(folder) = OFFER.with_borrow(|o| o.chromium_folder.clone()) {
            crate::platform::open_file(&folder);
        }
    }
}
