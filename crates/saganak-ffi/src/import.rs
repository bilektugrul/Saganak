//! Importing what another app holds, from files the user picks: Android lets no app read another one's data.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use saganak_domain::download::StorageTarget;
use saganak_domain::import::{App, SecretKind, SettingKey};
use saganak_service::DownloadService;
use saganak_service::import::{
    Choices, Import, ImportPlan, Outcome, Part, PlanItem, Why, read_error_text, unsupported_text,
};

use crate::{Core, HostError};

/// The settings that mean the same on a phone as on the computer they come from.
const HERE: [SettingKey; 16] = [
    SettingKey::SpeedLimit,
    SettingKey::Connections,
    SettingKey::UserAgent,
    SettingKey::Clipboard,
    SettingKey::Dns,
    SettingKey::UpLimit,
    SettingKey::ShareLimits,
    SettingKey::ExcludedNames,
    SettingKey::ExtraTrackers,
    SettingKey::PublicTrackers,
    SettingKey::IpFilterUrl,
    SettingKey::Incoming,
    SettingKey::Dht,
    SettingKey::Lsd,
    SettingKey::Protocol,
    SettingKey::Encryption,
];

/// Torrent files on their way to an import, handed over one at a time so that Kotlin never holds them all.
#[derive(Default, uniffi::Object)]
pub struct ImportFiles {
    all: Mutex<Vec<(String, Vec<u8>)>>,
}

#[uniffi::export]
impl ImportFiles {
    #[uniffi::constructor]
    pub fn new() -> Arc<Self> {
        Arc::default()
    }

    pub fn add(&self, name: String, bytes: Vec<u8>) {
        lock(&self.all).push((name, bytes));
    }
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct FfiImportItem {
    pub key: String,
    pub name: String,
    /// -1 when unknown.
    pub size: i64,
    pub torrent: bool,
    /// What becomes of it, in the app's language.
    pub outcome: String,
    /// It can come in at all.
    pub able: bool,
    /// Something about it isn't as it should be.
    pub problem: bool,
    pub ticked: bool,
    /// Files of a torrent that aren't in the folder, the first hundred.
    pub absent: Vec<String>,
    pub skips_absent: bool,
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct FfiImportSetting {
    /// As in the core's `SettingKey`.
    pub key: String,
    pub now: String,
    pub next: String,
    pub on: bool,
    pub risky: bool,
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct FfiImportPlan {
    pub items: Vec<FfiImportItem>,
    pub settings: Vec<FfiImportSetting>,
    /// Downloads with cookies, which only come along when that is asked for.
    pub cookies: u32,
    pub with_cookies: bool,
    /// Torrents can't be kept in the folder that was shown.
    pub folder_unusable: bool,
    pub private_trackers: bool,
    /// What the app holds and can't be imported, in the app's language.
    pub unsupported: Vec<String>,
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct FfiLeftOut {
    /// Empty for one from a private window.
    pub name: String,
    pub why: String,
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct FfiImportResult {
    pub torrents: u32,
    pub downloads: u32,
    pub settings: u32,
    pub left_out: Vec<FfiLeftOut>,
    pub stopped: bool,
    /// The unfinished ones, to start them together.
    pub unfinished: Vec<i64>,
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct FfiImportProgress {
    pub done: u32,
    pub total: u32,
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct FfiLastImport {
    /// Empty for plain files.
    pub app: String,
    /// Unix milliseconds.
    pub at: i64,
    pub torrents: u32,
    pub downloads: u32,
    pub settings: u32,
    pub finished: bool,
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct FfiUndo {
    pub removed: u32,
    /// How many stayed since they have started here.
    pub kept: u32,
}

fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// What the user picked, with what they chose of it so far.
#[derive(uniffi::Object)]
pub struct ImportDraft {
    service: DownloadService,
    rt: tokio::runtime::Handle,
    import: Arc<Import>,
    choices: Mutex<Choices>,
    /// Which entries are on at first, as the last plan had them.
    at_first: Mutex<HashMap<String, bool>>,
    planned: AtomicBool,
    stop: Arc<AtomicBool>,
    done: Arc<[AtomicU32; 2]>,
}

fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(PoisonError::into_inner)
}

fn item_of(item: &PlanItem, choices: &Choices) -> FfiImportItem {
    FfiImportItem {
        key: item.key.clone(),
        name: item.name.clone(),
        size: item.size.map_or(-1, crate::records::int),
        torrent: matches!(item.part, Part::UnfinishedTorrents | Part::FinishedTorrents),
        outcome: item.outcome.text(),
        able: !matches!(item.outcome, Outcome::Skipped(_)),
        problem: match item.outcome {
            Outcome::Skipped(_) => true,
            Outcome::Checked { found, wanted } => found < wanted,
            _ => false,
        },
        ticked: item.chosen(choices),
        absent: item.absent.clone(),
        skips_absent: choices.skip_absent.contains(&item.key),
    }
}

impl ImportDraft {
    fn new(core: &Core, import: Arc<Import>) -> Arc<Self> {
        let choices = Choices {
            parts: [
                Part::UnfinishedTorrents,
                Part::FinishedTorrents,
                Part::UnfinishedDownloads,
                Part::FinishedDownloads,
                Part::Queues,
                Part::Rules,
                Part::Banned,
            ]
            .into(),
            ..Choices::default()
        };
        Arc::new(Self {
            service: core.service.clone(),
            rt: core.rt.handle().clone(),
            import,
            choices: Mutex::new(choices),
            at_first: Mutex::default(),
            planned: AtomicBool::new(false),
            stop: Arc::default(),
            done: Arc::default(),
        })
    }

    fn shown(&self, plan: &ImportPlan, choices: &Choices) -> FfiImportPlan {
        let secrets = self.import.bundle.secrets.iter();
        let unsupported = self.import.bundle.unsupported.keys();
        let no_folder = |item: &PlanItem| item.outcome == Outcome::Skipped(Why::NoFolder);
        FfiImportPlan {
            items: plan.items.iter().map(|item| item_of(item, choices)).collect(),
            settings: plan
                .settings
                .iter()
                .filter(|s| HERE.contains(&s.key))
                .map(|s| FfiImportSetting {
                    key: s.key.as_str().to_owned(),
                    now: s.now_text(),
                    next: s.next_text(),
                    on: choices.settings.contains(&s.key),
                    risky: s.risky,
                })
                .collect(),
            cookies: count(secrets.filter(|s| s.kind == SecretKind::Cookies).count()),
            with_cookies: choices.secrets.contains(&SecretKind::Cookies),
            folder_unusable: choices.place.is_some() && plan.items.iter().any(no_folder),
            private_trackers: plan.private_trackers,
            unsupported: unsupported.map(|what| unsupported_text(*what)).collect(),
        }
    }
}

#[uniffi::export]
impl ImportDraft {
    /// The app's name; empty for plain files.
    pub fn app(&self) -> String {
        self.import.app().label().to_owned()
    }

    /// Where the torrents' files are; an empty `kind` for nowhere, so that they start over.
    pub fn set_folder(&self, kind: String, dir: String) {
        lock(&self.choices).place = kind.parse().ok().map(|kind| StorageTarget {
            kind,
            dir_ref: (!dir.is_empty()).then_some(dir),
            ..StorageTarget::default()
        });
    }

    pub fn set_ticked(&self, key: String, on: bool) {
        let first = lock(&self.at_first).get(&key).copied().unwrap_or(false);
        let mut choices = lock(&self.choices);
        let (list, adds) = if first {
            (&mut choices.skip, !on)
        } else {
            (&mut choices.take, on)
        };
        if adds {
            list.insert(key);
        } else {
            list.remove(&key);
        }
    }

    /// Whether the files of this torrent that weren't found are left out rather than downloaded.
    pub fn leave_out_missing(&self, key: String, on: bool) {
        let mut choices = lock(&self.choices);
        if on {
            choices.skip_absent.insert(key);
        } else {
            choices.skip_absent.remove(&key);
        }
    }

    pub fn set_setting(&self, key: String, on: bool) {
        let Ok(key) = key.parse::<SettingKey>() else { return };
        let mut choices = lock(&self.choices);
        if on {
            choices.settings.insert(key);
        } else {
            choices.settings.remove(&key);
        }
    }

    pub fn set_cookies(&self, on: bool) {
        let secrets = if on {
            BTreeSet::from([SecretKind::Cookies])
        } else {
            BTreeSet::new()
        };
        lock(&self.choices).secrets = secrets;
    }

    /// What would come in. It looks at the disk, so not for the interface's thread.
    pub fn plan(&self) -> FfiImportPlan {
        let asked = lock(&self.choices).clone();
        let plan = self.service.import_plan(&self.import, &asked);
        *lock(&self.at_first) = plan.items.iter().map(|i| (i.key.clone(), i.ticked)).collect();
        let mut choices = lock(&self.choices);
        if !self.planned.swap(true, Ordering::Relaxed) {
            let safe = plan.settings.iter().filter(|s| !s.risky && HERE.contains(&s.key));
            choices.settings = safe.map(|s| s.key).collect();
        }
        // Ticks belong to what was on at first, which another folder may have changed.
        let keys: HashSet<&str> = plan.items.iter().filter(|i| i.ticked).map(|i| i.key.as_str()).collect();
        choices.skip.retain(|key| keys.contains(key.as_str()));
        choices.take.retain(|key| !keys.contains(key.as_str()));
        self.shown(&plan, &choices)
    }

    /// Adds what was chosen, paused, and returns when that is done; null while another import runs.
    pub fn apply(&self) -> Option<FfiImportResult> {
        let choices = lock(&self.choices).clone();
        self.stop.store(false, Ordering::Relaxed);
        let done = Arc::clone(&self.done);
        let progress = move |now: usize, all: usize| {
            done[0].store(count(now), Ordering::Relaxed);
            done[1].store(count(all), Ordering::Relaxed);
        };
        let work = self.service.import_apply(
            Arc::clone(&self.import),
            choices,
            Arc::clone(&self.stop),
            Box::new(progress),
        );
        let report = self.rt.block_on(work)?;
        Some(FfiImportResult {
            torrents: count(report.torrents),
            downloads: count(report.downloads),
            settings: count(report.settings),
            left_out: report
                .left_out
                .into_iter()
                .map(|l| FfiLeftOut {
                    name: l.name,
                    why: l.why.text(),
                })
                .collect(),
            stopped: report.stopped,
            unfinished: report.unfinished.iter().map(|id| id.0).collect(),
        })
    }

    pub fn progress(&self) -> FfiImportProgress {
        FfiImportProgress {
            done: self.done[0].load(Ordering::Relaxed),
            total: self.done[1].load(Ordering::Relaxed),
        }
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[uniffi::export]
impl Core {
    /// Torrent files taken out of `app`, which keeps everything else to itself. `files` is empty afterwards.
    pub fn import_torrents(&self, app: String, files: Arc<ImportFiles>) -> Arc<ImportDraft> {
        let files = std::mem::take(&mut *lock(&files.all));
        let app = app.parse().unwrap_or(App::Files);
        ImportDraft::new(self, self.service.import_torrents(app, files))
    }

    /// A list of links or an app's exported list.
    ///
    /// # Errors
    /// The file isn't one of those, or can't be read.
    pub fn import_file(&self, name: String, bytes: Vec<u8>) -> Result<Arc<ImportDraft>, HostError> {
        let import = self.service.import_bytes(&name, bytes).map_err(|e| HostError::Failed {
            reason: read_error_text(&e, App::Files),
        })?;
        Ok(ImportDraft::new(self, import))
    }

    /// Takes the last import back; null when there is none or one is running.
    pub fn undo_import(&self) -> Option<FfiUndo> {
        let report = self.rt.block_on(self.service.undo_import())?;
        Some(FfiUndo {
            removed: count(report.removed),
            kept: count(report.kept.len()),
        })
    }

    pub fn last_import(&self) -> Option<FfiLastImport> {
        let last = self.service.last_import()?;
        Some(FfiLastImport {
            app: last.app.label().to_owned(),
            at: last.at,
            torrents: count(last.report.torrents),
            downloads: count(last.report.downloads),
            settings: count(last.report.settings),
            finished: last.finished,
        })
    }
}
