use saganak_domain::download::{Download, DownloadId, Status};
use saganak_domain::import::SettingKey;
use saganak_domain::log::{LogCategory, LogLevel};
use saganak_domain::settings::Settings;
use saganak_domain::site_rules::SiteRule;
use saganak_store::ImportChange;

use super::settings::{self, Fields};
use crate::service::{Inner, lock};
use crate::{DownloadService, ServiceEvent};

/// What undoing an import did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UndoReport {
    pub removed: usize,
    /// Downloads that stayed since they have started here.
    pub kept: Vec<String>,
    pub settings_back: usize,
    /// Settings that stayed: changed since, or with a password that isn't kept twice.
    pub settings_kept: Vec<SettingKey>,
}

/// Whether nothing of the download is Sağanak's own yet.
fn is_as_imported(d: &Download) -> bool {
    let idle = matches!(d.status, Status::Paused | Status::Completed | Status::Failed);
    idle && (d.adopt.is_some() || (d.downloaded_bytes == 0 && d.part_ref.is_none()))
}

fn put_back(s: &mut Settings, change: &ImportChange) -> Option<(SettingKey, bool)> {
    let key: SettingKey = change.key.parse().ok()?;
    let read = |text: Option<&str>| serde_json::from_str::<Fields>(text?).ok();
    let (Some(before), Some(after)) = (read(change.before.as_deref()), read(change.after.as_deref())) else {
        return Some((key, false));
    };
    Some((key, settings::current(s, key) == after && settings::put(s, before)))
}

impl DownloadService {
    /// Takes the last import back: what has started since stays, and no file is touched. `None` when there is none, or
    /// one is running.
    pub async fn undo_import(&self) -> Option<UndoReport> {
        let service = self.clone();
        tokio::task::spawn_blocking(move || service.take_back())
            .await
            .ok()
            .flatten()
    }

    fn take_back(&self) -> Option<UndoReport> {
        let inner = &self.inner;
        let _one = inner.importing.try_lock().ok()?;
        let row = inner.db.imports().last().ok().flatten()?;
        let changes = inner.db.imports().changes(row.id).ok()?;
        let of = |kind: &'static str| changes.iter().filter(move |c| c.kind == kind);
        let mut report = UndoReport::default();
        let ids: Vec<DownloadId> = of("download")
            .filter_map(|c| c.key.parse().ok().map(DownloadId))
            .collect();
        inner.remove_imported(&ids, &mut report);
        self.update_settings(|s| {
            for (key, back) in of("setting").filter_map(|c| put_back(s, c)).collect::<Vec<_>>() {
                if back {
                    report.settings_back += 1;
                } else {
                    report.settings_kept.push(key);
                }
            }
            for change in of("rule") {
                let rule = change
                    .after
                    .as_deref()
                    .and_then(|t| serde_json::from_str::<SiteRule>(t).ok());
                s.site_rules.retain(|r| Some(r) != rule.as_ref());
            }
            for change in of("queue") {
                let used = |d: &Download| d.queue.as_deref() == Some(change.key.as_str());
                let chosen = [&s.default_queue, &s.torrent_queue]
                    .iter()
                    .any(|q| q.as_deref() == Some(change.key.as_str()));
                if !chosen && !inner.repo.any(used) && !inner.repo.deleted().iter().any(used) {
                    s.queues.retain(|q| q.name != change.key);
                }
            }
        });
        #[cfg(feature = "torrent")]
        {
            let banned: Vec<std::net::IpAddr> = of("banned").filter_map(|c| c.key.parse().ok()).collect();
            if !banned.is_empty() {
                self.unban_peers(&banned);
            }
        }
        let _ = inner.db.imports().forget();
        let _ = inner.events.send(ServiceEvent::Imported);
        inner.log.say(
            LogLevel::Info,
            LogCategory::System,
            None,
            "log_import_undone",
            &[&report.removed, &report.kept.len()],
            None,
        );
        Some(report)
    }
}

impl Inner {
    /// Forgets the records that are as they came in, in the list and in Deleted. Their files stay.
    fn remove_imported(&self, ids: &[DownloadId], report: &mut UndoReport) {
        // Held so none of them starts meanwhile.
        let _guard = lock(&self.pump_lock);
        let (mut live, mut gone) = (Vec::new(), Vec::new());
        for d in ids.iter().filter_map(|id| self.repo.get(*id)) {
            if is_as_imported(&d) {
                live.push(d.id);
                gone.push(d);
            } else {
                report.kept.push(d.file_name);
            }
        }
        let deleted: Vec<Download> = self.repo.deleted();
        let deleted = deleted.into_iter().filter(|d| ids.contains(&d.id));
        gone.extend(deleted);
        self.repo.delete(&live);
        self.repo.purge(ids);
        report.removed = live.len();
        #[cfg(feature = "torrent")]
        {
            self.forget_torrent_files(&gone);
            for hash in gone.iter().filter_map(|d| d.torrent.as_ref()?.hash) {
                let still = |d: &Download| d.torrent.as_ref().and_then(|t| t.hash) == Some(hash);
                if !self.repo.any(still) {
                    if let Some(key) = hash.v1 {
                        saganak_torrent::forget_map(&self.platform.data_dir(), &key);
                    }
                }
            }
        }
    }
}
