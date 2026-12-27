//! Download notifications from the tray icon.

use std::sync::{Arc, Mutex};

use saganak_domain::download::{Download, DownloadId};
use saganak_domain::requests::IncomingRequest;
use saganak_i18n::Texts;
use saganak_service::{Notifier, TorrentProblem};
use saganak_store::Database;

/// What a click on a notification shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Subject {
    Download(DownloadId),
    Requests,
}

/// What the last notification was about.
static LAST: Mutex<Option<Subject>> = Mutex::new(None);

pub fn last_notified() -> Option<Subject> {
    LAST.lock().ok().and_then(|l| *l)
}

fn remember(d: &Download) {
    if let Ok(mut last) = LAST.lock() {
        *last = Some(Subject::Download(d.id));
    }
}

/// Says that a request waits, or how many do.
pub fn tell_request(t: &Texts, request: &IncomingRequest, waiting: usize) {
    if let Ok(mut last) = LAST.lock() {
        *last = Some(Subject::Requests);
    }
    let text = if waiting > 1 {
        t.get("notify_requests", &[&waiting])
    } else {
        t.get("notify_request", &[&request.sender.name, &request.title])
    };
    crate::os::tray::notify("Sağanak", &text);
}

pub struct TrayNotifier {
    db: Arc<Database>,
}

impl TrayNotifier {
    pub fn new(db: Arc<Database>) -> Self {
        Self { db }
    }

    /// The texts of the chosen language when notifications per download are on.
    fn texts(&self) -> Option<Arc<Texts>> {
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

    fn request_waiting(&self, request: &IncomingRequest, waiting: usize) {
        if let Ok(s) = self.db.values().settings() {
            tell_request(&Texts::new(&crate::language(&s)), request, waiting);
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
