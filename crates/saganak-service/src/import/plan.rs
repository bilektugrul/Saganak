use std::collections::HashSet;

use saganak_domain::download::Download;

use super::{Choices, Folders, Import, ImportPlan, Outcome, PlanItem, settings};
use crate::DownloadService;
use crate::service::Inner;

/// An entry as it would be added, paused.
pub(crate) struct Ready {
    pub download: Download,
    #[cfg(feature = "torrent")]
    pub torrent: Option<crate::torrent::import::TorrentParts>,
}

/// An entry of the plan; `ready` unless it can't be imported.
pub(crate) struct Planned {
    pub item: PlanItem,
    pub ready: Option<Ready>,
}

/// What is in the list already, so that nothing comes in twice.
#[derive(Default)]
pub(crate) struct Seen {
    pub listed: HashSet<String>,
    pub deleted: HashSet<String>,
    /// Folder and name of what the torrents in the list hold.
    places: HashSet<(String, String)>,
    /// Address and folder of other downloads.
    addresses: HashSet<(String, String)>,
}

/// The form two spellings of one place share.
fn folded(text: &str) -> String {
    let text = text.trim_end_matches(['/', '\\']);
    if cfg!(windows) {
        text.replace('/', "\\").to_lowercase()
    } else if cfg!(target_os = "macos") {
        text.to_lowercase()
    } else {
        text.to_owned()
    }
}

impl Seen {
    fn of(inner: &Inner) -> Self {
        let mut seen = Self::default();
        for d in inner.repo.all() {
            seen.add(&d);
        }
        for d in inner.repo.deleted() {
            seen.deleted.extend(hashes(&d));
        }
        seen
    }

    pub fn add(&mut self, d: &Download) {
        self.listed.extend(hashes(d));
        let Some(t) = &d.torrent else {
            let folder = d.storage.dir_ref.as_deref().unwrap_or_default();
            self.addresses.insert((d.url.clone(), folded(folder)));
            return;
        };
        let later = [t.move_to.as_ref(), t.moving.as_ref().map(|m| &m.to)];
        for target in later.into_iter().flatten().chain([&d.storage]) {
            if let Some(dir) = &target.dir_ref {
                self.places.insert((folded(dir), folded(&d.file_name)));
            }
        }
    }

    pub fn claims<'n>(&self, dir: &str, mut names: impl Iterator<Item = &'n str>) -> bool {
        let dir = folded(dir);
        names.any(|name| self.places.contains(&(dir.clone(), folded(name))))
    }

    pub fn downloads_from(&self, url: &str, dir: &str) -> bool {
        self.addresses.contains(&(url.to_owned(), folded(dir)))
    }
}

fn hashes(d: &Download) -> impl Iterator<Item = String> {
    let hash = d.torrent.as_ref().and_then(|t| t.hash);
    let v1 = hash.and_then(|h| h.v1).map(|h| saganak_domain::torrent::hex(&h));
    let v2 = hash.and_then(|h| h.v2).map(|h| saganak_domain::torrent::hex(&h));
    [v1, v2].into_iter().flatten()
}

/// The place of an entry in what was read.
#[derive(Clone, Copy)]
pub(super) enum Entry {
    #[cfg(feature = "torrent")]
    Torrent(usize),
    Download(usize),
}

impl Import {
    /// Known once the torrents were planned, which reads them.
    fn has_private_trackers(&self) -> bool {
        #[cfg(feature = "torrent")]
        {
            self.metas
                .iter()
                .any(|m| matches!(m.get(), Some(Ok(meta)) if meta.private))
        }
        #[cfg(not(feature = "torrent"))]
        {
            false
        }
    }

    /// The other app's queue an entry is in.
    pub(super) fn queue_of(&self, entry: Entry) -> Option<&String> {
        match entry {
            #[cfg(feature = "torrent")]
            Entry::Torrent(i) => self.bundle.torrents[i].queue.as_ref(),
            Entry::Download(i) => self.bundle.downloads[i].queue.as_ref(),
        }
    }
}

/// The entries in the order they stood in the other app's queue, torrents first.
pub(super) fn entries(import: &Import) -> Vec<Entry> {
    type Place = (bool, Option<i64>, Option<i64>);
    fn sorted(places: impl Iterator<Item = Place>) -> impl Iterator<Item = usize> {
        let mut all: Vec<(Place, usize)> = places.zip(0..).collect();
        all.sort_unstable();
        all.into_iter().map(|(_, i)| i)
    }
    let bundle = &import.bundle;
    let downloads = bundle.downloads.iter().map(|d| (d.order.is_none(), d.order, d.added));
    let downloads = sorted(downloads).map(Entry::Download);
    #[cfg(feature = "torrent")]
    {
        let torrents = bundle.torrents.iter().map(|t| (t.order.is_none(), t.order, t.added));
        sorted(torrents).map(Entry::Torrent).chain(downloads).collect()
    }
    #[cfg(not(feature = "torrent"))]
    {
        downloads.collect()
    }
}

/// Plans one entry after the other, each against the ones before it.
pub(super) struct Planner<'a> {
    inner: &'a Inner,
    import: &'a Import,
    choices: &'a Choices,
    seen: Seen,
    pub folders: Folders<'a>,
}

impl<'a> Planner<'a> {
    pub fn new(inner: &'a Inner, import: &'a Import, choices: &'a Choices) -> Self {
        Self {
            inner,
            import,
            choices,
            seen: Seen::of(inner),
            folders: Folders::new(&choices.folders),
        }
    }

    pub fn plan(&mut self, entry: Entry) -> Planned {
        let (inner, import, choices) = (self.inner, self.import, self.choices);
        let planned = match entry {
            #[cfg(feature = "torrent")]
            Entry::Torrent(i) => inner.plan_torrent(import, i, choices, &self.seen, &mut self.folders),
            Entry::Download(i) => inner.plan_download(import, i, choices, &self.seen, &mut self.folders),
        };
        if let Some(ready) = &planned.ready {
            self.seen.add(&ready.download);
        }
        planned
    }
}

impl DownloadService {
    /// What an import would bring in. Nothing is written.
    pub fn import_plan(&self, import: &Import, choices: &Choices) -> ImportPlan {
        let mut planner = Planner::new(&self.inner, import, choices);
        let items = entries(import).into_iter().map(|e| planner.plan(e).item).collect();
        ImportPlan {
            items,
            missing: planner.folders.missing(),
            settings: settings::changes(&self.inner.settings(), &import.bundle),
            private_trackers: import.has_private_trackers(),
        }
    }
}

/// Whether an entry is on at first: not when it would lose what the other app had of it.
pub(crate) fn ticked(outcome: Outcome, had_something: bool) -> bool {
    match outcome {
        Outcome::Skipped(_) | Outcome::RecordOnly => false,
        Outcome::StartsOver => !had_something,
        Outcome::Resumes(_) | Outcome::Checked { .. } | Outcome::Finished => true,
    }
}
