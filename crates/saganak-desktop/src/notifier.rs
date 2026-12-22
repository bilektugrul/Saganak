//! Download notifications from the tray icon.

use std::sync::{Arc, Mutex};

use saganak_domain::download::{Download, DownloadId};
use saganak_i18n::Texts;
use saganak_service::{Notifier, TorrentProblem};
use saganak_store::Database;

/// The download the last notification was about, for a click on it.
static LAST: Mutex<Option<DownloadId>> = Mutex::new(None);

pub fn last_notified() -> Option<DownloadId> {
    LAST.lock().ok().and_then(|l| *l)
}

fn remember(d: &Download) {
    if let Ok(mut last) = LAST.lock() {
        *last = Some(d.id);
    }
}

pub struct TrayNotifier {
    db: Arc<Database>,
}

impl TrayNotifier {
    pub fn new(db: Arc<Database>) -> Self {
        Self { db }
    }

    /// The texts of the chosen language when notifications per download are on.
    fn texts(&self) -> Option<Texts> {
        let s = self.db.values().settings().ok()?;
        s.notify_per_download.then(|| Texts::new(&crate::language(&s)))
    }

    /// A torrent notification, which has its own settings.
    fn tell(&self, d: &Download, key: &str) {
        if let Ok(s) = self.db.values().settings() {
            remember(d);
            let t = Texts::new(&crate::language(&s));
            crate::os::tray::notify("Sağanak", &t.get(key, &[&d.file_name]));
        }
    }
}

impl Notifier for TrayNotifier {
    fn completed(&self, d: &Download) {
        if let Some(t) = self.texts() {
            remember(d);
            crate::os::tray::notify("Sağanak", &t.get("notify_completed", &[&d.file_name]));
        }
    }

    fn failed(&self, d: &Download) {
        if let Some(t) = self.texts() {
            remember(d);
            crate::os::tray::notify("Sağanak", &t.get("notify_failed", &[&d.file_name]));
        }
    }

    fn review_needed(&self, d: &Download, missing: usize) {
        if let Some(t) = self.texts() {
            remember(d);
            crate::os::tray::notify("Sağanak", &t.get("notify_review", &[&d.file_name, &missing]));
        }
    }

    fn torrent_added(&self, d: &Download) {
        self.tell(d, "notify_torrent_added");
    }

    fn seeding_done(&self, d: &Download) {
        self.tell(d, "notify_seeding_done");
    }

    fn torrent_error(&self, d: &Download, problem: TorrentProblem) {
        self.tell(
            d,
            match problem {
                TorrentProblem::NoSpace => "notify_torrent_no_space",
                TorrentProblem::DiskGone => "notify_torrent_disk_gone",
                TorrentProblem::MissingFiles => "notify_torrent_missing",
            },
        );
    }

    fn resume_needed(&self, _timeout: bool) {
        if let Some(t) = self.texts() {
            if let Ok(mut last) = LAST.lock() {
                *last = None;
            }
            crate::os::tray::notify(&t.get("notify_paused", &[]), &t.get("notify_paused_text", &[]));
        }
    }
}
