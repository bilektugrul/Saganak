//! Download notifications from the tray icon.

use std::sync::{Arc, Mutex};

use saganak_domain::download::{Download, DownloadId};
use saganak_i18n::Texts;
use saganak_service::Notifier;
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

    fn resume_needed(&self, _timeout: bool) {
        if let Some(t) = self.texts() {
            if let Ok(mut last) = LAST.lock() {
                *last = None;
            }
            crate::os::tray::notify(&t.get("notify_paused", &[]), &t.get("notify_paused_text", &[]));
        }
    }
}
