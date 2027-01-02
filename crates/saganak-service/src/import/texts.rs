use std::fmt::Write as _;

use saganak_domain::import::Unsupported;
use saganak_i18n::texts;

use super::{App, ImportReport, LastImport, Outcome, ReadError, Why};
use crate::DownloadService;

impl Outcome {
    /// What becomes of the entry, in the app's language.
    pub fn text(self) -> String {
        match self {
            Self::Resumes(percent) => texts().get("import_resumes", &[&percent]),
            Self::Checked { found, wanted } if found < wanted => texts().get("import_some_found", &[&found, &wanted]),
            Self::Checked { .. } => texts().get("import_checked", &[]),
            Self::StartsOver => texts().get("import_starts_over", &[]),
            Self::Finished => texts().get("import_finished", &[]),
            Self::RecordOnly => texts().get("import_record_only", &[]),
            Self::Skipped(why) => why.text(),
        }
    }
}

impl Why {
    pub fn text(self) -> String {
        let key = match self {
            Self::Listed => "import_why_listed",
            Self::InDeleted => "import_why_in_deleted",
            Self::SamePlace => "import_why_same_place",
            Self::Larger => "import_why_larger",
            Self::NoFolder => "import_why_no_folder",
            Self::BadName => "import_why_bad_name",
            Self::V2Only => "import_why_v2_only",
            Self::Damaged => "import_why_damaged",
            Self::Unsupported => "import_why_unsupported",
            Self::NotSaved => "import_why_not_saved",
        };
        texts().get(key, &[])
    }
}

/// Why an app's data couldn't be read, in the app's language.
pub fn read_error_text(error: &ReadError, app: App) -> String {
    match error {
        ReadError::Io(e) => e.to_string(),
        ReadError::Damaged(file) => texts().get("import_err_damaged", &[file]),
        ReadError::TooNew(_) => texts().get("import_err_too_new", &[&app.label()]),
        ReadError::TooLarge(file) => texts().get("import_err_too_large", &[file]),
        ReadError::Stopped => texts().get("import_err_stopped", &[]),
    }
}

/// What can't be imported, in the app's language.
pub fn unsupported_text(what: Unsupported) -> String {
    let key = match what {
        Unsupported::Tags => "import_no_tags",
        Unsupported::Categories => "import_no_categories",
        Unsupported::Rss => "import_no_rss",
        Unsupported::WatchFolders => "import_no_watch_folders",
        Unsupported::Schedules => "import_no_schedules",
        Unsupported::AltLimits => "import_no_alt_limits",
        Unsupported::Ordered => "import_no_ordered",
        Unsupported::SuperSeeding => "import_no_super_seeding",
        Unsupported::RemoveWithFiles => "import_no_remove_with_files",
        Unsupported::CategoryFolders => "import_no_category_folders",
        Unsupported::Videos => "import_no_videos",
        Unsupported::Galleries => "import_no_galleries",
        Unsupported::Packages => "import_no_packages",
        Unsupported::OtherLinks => "import_no_other_links",
        Unsupported::Passwords => "import_no_passwords",
        Unsupported::Cookies => "import_no_cookies",
        Unsupported::Encryption => "import_no_encryption",
        Unsupported::Statistics => "import_no_statistics",
        Unsupported::Accounts => "import_no_accounts",
    };
    texts().get(key, &[])
}

impl ImportReport {
    /// The report as a text to save.
    fn written(&self, last: &LastImport) -> String {
        let t = texts();
        let when = jiff::Timestamp::from_millisecond(last.at).map_or_default(|at| {
            let zoned = at.to_zoned(jiff::tz::TimeZone::system());
            zoned.strftime("%Y-%m-%d %H:%M").to_string()
        });
        let mut out = String::new();
        let from = match last.app.label() {
            "" => t.get("import_report_files", &[]),
            app => t.get("import_report_app", &[&app]),
        };
        let _ = writeln!(out, "{from} · {when}\n");
        for (key, count) in [
            ("import_report_torrents", self.torrents),
            ("import_report_downloads", self.downloads),
            ("import_report_queues", self.queues),
            ("import_report_settings", self.settings),
            ("import_report_rules", self.rules),
        ] {
            if count > 0 {
                let _ = writeln!(out, "{}: {count}", t.get(key, &[]));
            }
        }
        if !self.left_out.is_empty() {
            let _ = writeln!(out, "\n{}", t.get("import_report_left_out", &[]));
            let private = t.get("import_report_private", &[]);
            for one in &self.left_out {
                let name = if one.name.is_empty() { &private } else { &one.name };
                let _ = writeln!(out, "- {name}: {}", one.why.text());
            }
        }
        if !self.damaged.is_empty() {
            let _ = writeln!(out, "\n{}", t.get("import_report_damaged", &[]));
            for name in &self.damaged {
                let name = if name.is_empty() {
                    t.get("import_report_private", &[])
                } else {
                    name.clone()
                };
                let _ = writeln!(out, "- {name}");
            }
        }
        if !self.unsupported.is_empty() {
            let _ = writeln!(out, "\n{}", t.get("import_report_unsupported", &[]));
            for (what, count) in &self.unsupported {
                let _ = writeln!(out, "- {}: {count}", unsupported_text(*what));
            }
        }
        out
    }
}

impl DownloadService {
    /// The last import's report as plain text. It names downloads, but no address.
    pub fn import_report(&self) -> Option<String> {
        let last = self.last_import()?;
        Some(last.report.written(&last))
    }
}
