use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, PoisonError, TryLockError};

use saganak_domain::download::{Download, Status};
use saganak_domain::import::SecretKind;
use saganak_domain::log::{LogCategory, LogLevel};
use saganak_domain::queues::{NAME_MAX, NameProblem, Queue, name_problem};
use saganak_domain::settings::Settings;
use saganak_engine::now_ms;
use saganak_import::Bundle;
use saganak_store::ImportChange;

use super::plan::{Planner, entries};
use super::{Choices, Import, ImportReport, LeftOut, Outcome, Part, Ready, Why, settings};
use crate::service::{Inner, lock};
use crate::{DownloadService, ServiceEvent};

/// Entries written together.
const GROUP: usize = 200;

/// Told how many entries are done, of how many.
pub type Progress = Box<dyn Fn(usize, usize) + Send>;

fn change(kind: &str, key: impl Into<String>) -> ImportChange {
    ImportChange {
        kind: kind.to_owned(),
        key: key.into(),
        ..ImportChange::default()
    }
}

/// The queues of the other app that come in, by their names there.
fn queues(
    bundle: &Bundle,
    choices: &Choices,
    s: &mut Settings,
    added: &mut Vec<ImportChange>,
) -> HashMap<String, String> {
    let mut names = HashMap::new();
    for theirs in &bundle.queues {
        let part = if theirs.from_category {
            Part::Categories
        } else {
            Part::Queues
        };
        let name: String = theirs.name.trim().chars().take(NAME_MAX).collect();
        let name = name.trim();
        if !choices.parts.contains(&part) || name.is_empty() {
            continue;
        }
        let same = |q: &&Queue| q.name.to_lowercase() == name.to_lowercase();
        let known = match name_problem(name, &s.queues, None) {
            Some(NameProblem::Taken) => s.queues.iter().find(same).map(|q| q.name.clone()),
            Some(_) => None,
            None => {
                s.queues.push(Queue {
                    max_concurrent: theirs.max.unwrap_or(s.torrent_max_downloads).max(1),
                    ..Queue::new(name)
                });
                added.push(change("queue", name));
                Some(name.to_owned())
            }
        };
        if let Some(known) = known {
            names.insert(theirs.name.clone(), known);
        }
    }
    names
}

impl DownloadService {
    /// Adds what was chosen, paused. `None` while another import runs.
    pub async fn import_apply(
        &self,
        import: Arc<Import>,
        choices: Choices,
        stop: Arc<AtomicBool>,
        progress: Progress,
    ) -> Option<ImportReport> {
        let service = self.clone();
        tokio::task::spawn_blocking(move || service.apply_import(&import, &choices, &stop, &progress))
            .await
            .ok()
            .flatten()
    }

    fn apply_import(
        &self,
        import: &Import,
        choices: &Choices,
        stop: &AtomicBool,
        progress: &Progress,
    ) -> Option<ImportReport> {
        let inner = &self.inner;
        let _one = match inner.importing.try_lock() {
            Ok(guard) => guard,
            Err(TryLockError::Poisoned(e)) => PoisonError::into_inner(e),
            Err(TryLockError::WouldBlock) => return None,
        };
        let place = import.found.place.shown();
        let id = inner
            .db
            .imports()
            .start(import.app().as_str(), &place, now_ms())
            .unwrap_or_default();
        let mut report = ImportReport {
            damaged: import.bundle.damaged.clone(),
            unsupported: import.bundle.unsupported.clone(),
            ..ImportReport::default()
        };
        let queues = self.import_settings(import, choices, id, &mut report);
        let all = entries(import);
        let mut planner = Planner::new(inner, import, choices);
        let mut place = inner.repo.all().iter().filter_map(|d| d.queue_pos).max().unwrap_or(0);
        let mut done = 0;
        for group in all.chunks(GROUP) {
            if stop.load(Ordering::Relaxed) {
                report.stopped = true;
                break;
            }
            let mut ready = Vec::with_capacity(group.len());
            for entry in group {
                let planned = planner.plan(*entry);
                if let Outcome::Skipped(why) = planned.item.outcome
                    && choices.parts.contains(&planned.item.part)
                    && !choices.skip.contains(&planned.item.key)
                {
                    let name = if planned.item.private {
                        String::new()
                    } else {
                        planned.item.name.clone()
                    };
                    report.left_out.push(LeftOut { name, why });
                }
                if let Some(mut one) = planned.ready.filter(|_| planned.item.chosen(choices)) {
                    let theirs = import.queue_of(*entry);
                    one.download.queue = theirs.and_then(|q| queues.get(q).cloned());
                    if one.download.status == Status::Paused {
                        place += 1;
                        one.download.queue_pos = Some(place);
                    }
                    ready.push(one);
                }
            }
            inner.write_imported(import, id, ready, &mut report);
            done += group.len();
            progress(done, all.len());
        }
        let text = serde_json::to_string(&report).unwrap_or_default();
        let _ = inner.db.imports().end(id, !report.stopped, &text);
        let _ = inner.events.send(ServiceEvent::Imported);
        let key = if report.stopped {
            "log_import_stopped"
        } else {
            "log_import_finished"
        };
        inner.log.say(
            LogLevel::Info,
            LogCategory::System,
            None,
            key,
            &[&import.app().label(), &report.added(), &report.left_out.len()],
            None,
        );
        Some(report)
    }

    /// Brings in the settings, queues, site rules and banned peers. Returns the queues by their names there.
    fn import_settings(
        &self,
        import: &Import,
        choices: &Choices,
        id: i64,
        report: &mut ImportReport,
    ) -> HashMap<String, String> {
        let bundle = &import.bundle;
        let mut changes = Vec::new();
        let mut names = HashMap::new();
        self.update_settings(|s| {
            for (key, before, after) in settings::chosen(s, bundle, choices) {
                let hidden = settings::secret(&before) || settings::secret(&after);
                let written = |fields: &settings::Fields| serde_json::to_string(fields).ok().filter(|_| !hidden);
                let (was, is) = (written(&before), written(&after));
                if settings::put(s, after) {
                    report.settings += 1;
                    changes.push(ImportChange {
                        before: was,
                        after: is,
                        ..change("setting", key.as_str())
                    });
                }
            }
            names = queues(bundle, choices, s, &mut changes);
            report.queues = changes.iter().filter(|c| c.kind == "queue").count();
            if choices.parts.contains(&Part::Rules) {
                for rule in &bundle.rules {
                    if !s.site_rules.iter().any(|r| r.site == rule.site) {
                        s.site_rules.push(rule.clone());
                        report.rules += 1;
                        changes.push(ImportChange {
                            after: serde_json::to_string(rule).ok(),
                            ..change("rule", rule.site.as_str())
                        });
                    }
                }
            }
        });
        #[cfg(feature = "torrent")]
        if choices.parts.contains(&Part::Banned) {
            let known = self.banned_peers();
            let new: Vec<std::net::IpAddr> = bundle.banned.iter().filter(|ip| !known.contains(ip)).copied().collect();
            if !new.is_empty() {
                self.ban_peers(&new);
                changes.extend(new.iter().map(|ip| change("banned", ip.to_string())));
            }
        }
        let _ = self.inner.db.imports().add(id, &changes);
        names
    }
}

impl Inner {
    /// Writes a group: what the records need first, then the records, then what hangs on them.
    fn write_imported(&self, import: &Import, id: i64, ready: Vec<Ready>, report: &mut ImportReport) {
        #[cfg(feature = "torrent")]
        let (ready, lost): (Vec<Ready>, Vec<Ready>) = ready.into_iter().partition(|r| {
            r.torrent
                .as_ref()
                .is_none_or(|parts| self.keep_imported(import, &r.download, parts))
        });
        #[cfg(not(feature = "torrent"))]
        let (lost, _) = (Vec::<Ready>::new(), import);
        let unsaved = |d: &Download| LeftOut {
            name: d.file_name.clone(),
            why: Why::NotSaved,
        };
        report.left_out.extend(lost.iter().map(|r| unsaved(&r.download)));
        // Held so nothing starts before its file choices are saved.
        let _guard = lock(&self.pump_lock);
        let saved = self.repo.insert_all(ready.iter().map(|r| r.download.clone()).collect());
        let mut added = Vec::with_capacity(saved.len());
        #[cfg(feature = "torrent")]
        let mut torrents = Vec::new();
        for (one, saved) in ready.into_iter().zip(saved) {
            let Some(saved) = saved else {
                report.left_out.push(unsaved(&one.download));
                continue;
            };
            added.push(change("download", saved.id.0.to_string()));
            if saved.status == Status::Paused {
                report.unfinished.push(saved.id);
            }
            if saved.torrent.is_some() {
                report.torrents += 1;
            } else {
                report.downloads += 1;
            }
            #[cfg(feature = "torrent")]
            if let Some(parts) = one.torrent {
                torrents.push((saved.id, parts));
            }
        }
        #[cfg(feature = "torrent")]
        self.save_imported(&torrents);
        let _ = self.db.imports().add(id, &added);
    }
}

impl Import {
    /// Whether the user can be asked about secrets of this kind.
    pub fn has_secret(&self, kind: SecretKind) -> bool {
        self.bundle.secrets.iter().any(|s| s.kind == kind)
    }
}
