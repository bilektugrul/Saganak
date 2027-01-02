//! Another app's torrent as one of Sağanak's: where its files are, which pieces of it are there, and its record.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use saganak_domain::download::{Download, DownloadId, Status, StorageTarget};
use saganak_domain::import::{Adopt, App};
use saganak_domain::torrent::names::{self, NameRules, check_component};
use saganak_domain::torrent::{
    ContentLayout, FileDone, FilePriority, RelPath, SeedCounters, SeedStop, TorrentFile, TorrentFiles, TorrentMeta,
    TorrentOrigin, TorrentSpec, layout, magnet,
};
use saganak_engine::now_ms;
use saganak_import::{TorrentItem, TorrentSource};
use saganak_torrent::TorrentError;
use saganak_torrent::meta::{Rewrite, rewrite};
use saganak_torrent::storage::{FileBackend, part_name};

use crate::import::{Choices, Folders, Import, Outcome, Part, PlanItem, Planned, Ready, Seen, Why, reachable, ticked};
use crate::service::Inner;

/// What qBittorrent adds to the names of unfinished files.
const UNFINISHED: &str = ".!qB";
/// The folder libtorrent's apps keep files in that weren't selected.
const UNWANTED: &str = ".unwanted";
/// Names of missing files kept for each torrent at most.
const MOST_ABSENT: usize = 100;

/// What is saved of a torrent besides its record.
pub(crate) struct TorrentParts {
    /// Its place among the torrents that were read.
    pub index: usize,
    pub files: TorrentFiles,
    pub counters: SeedCounters,
    /// Which pieces are there; `None` when its files have to be checked.
    pub have: Option<Vec<u8>>,
}

/// How a torrent's files are laid out, told from the names they have.
#[derive(Debug, PartialEq, Eq)]
struct Placed {
    layout: ContentLayout,
    root_name: Option<String>,
    renamed: BTreeMap<u32, String>,
    /// Names to change on the first start: now, then.
    renames: Vec<(String, String)>,
    part_ext: bool,
}

/// The name without what the other app adds to it until the file is finished.
fn clean(path: &str) -> String {
    let path = path.strip_suffix(UNFINISHED).unwrap_or(path);
    match path.rsplit_once('/') {
        Some((folder, name)) if folder == UNWANTED => name.to_owned(),
        Some((folder, name)) => match folder.strip_suffix(UNWANTED).and_then(|f| f.strip_suffix('/')) {
            Some(folder) => format!("{folder}/{name}"),
            None => path.to_owned(),
        },
        None => path.to_owned(),
    }
}

/// The name other apps give a file whose own can't be used here.
pub(super) fn usable(path: &str) -> String {
    let rules = NameRules::for_this_system();
    let part = |part: &str| {
        if check_component(part, &rules).is_ok() {
            return part.to_owned();
        }
        let bad = |c: char| c.is_control() || matches!(c, '"' | '*' | ':' | '<' | '>' | '?' | '|' | '\\');
        part.replace(bad, "_")
    };
    path.split('/').map(part).collect::<Vec<_>>().join("/")
}

/// A torrent of one file without a folder, as opposed to one of a folder with a single file in it.
fn is_one_file(meta: &TorrentMeta) -> bool {
    let mut files = meta.files.iter().filter(|f| !f.padding);
    matches!((files.next(), files.next()), (Some(only), None) if only.path.as_str() == meta.name)
}

/// The names the torrent itself gives its files.
pub(super) fn own_name(meta: &TorrentMeta, file: &TorrentFile, in_folder: bool) -> String {
    if in_folder || is_one_file(meta) {
        file.path.as_str().to_owned()
    } else {
        format!("{}/{}", meta.name, file.path.as_str())
    }
}

/// `now` holds each file's name on the disk, `None` for padding. `None` when the names can't be used here.
fn place(meta: &TorrentMeta, now: &[Option<String>]) -> Option<Placed> {
    let clean: Vec<Option<String>> = now.iter().map(|n| n.as_deref().map(clean)).collect();
    let files: Vec<TorrentFile> = meta
        .files
        .iter()
        .zip(&clean)
        .map(|(file, path)| TorrentFile {
            path: path
                .as_ref()
                .map_or_else(|| file.path.clone(), |p| RelPath::from_parts(&[p])),
            ..file.clone()
        })
        .collect();
    names::check(&files, &NameRules::for_this_system()).ok()?;
    let mut folders = clean
        .iter()
        .flatten()
        .map(|p| p.split_once('/').map(|(first, _)| first));
    let root = folders
        .next()
        .flatten()
        .filter(|root| folders.all(|other| other == Some(*root)));
    let single = meta.files.iter().filter(|f| !f.padding).count() == 1;
    let layout = match root {
        None => ContentLayout::NoSubfolder,
        Some(_) if single => ContentLayout::Subfolder,
        Some(_) => ContentLayout::Original,
    };
    let mut placed = Placed {
        layout,
        root_name: root.map(str::to_owned),
        renamed: BTreeMap::new(),
        renames: Vec::new(),
        part_ext: now.iter().flatten().any(|n| n.ends_with(UNFINISHED)),
    };
    for (i, ((now, clean), file)) in (0..).zip(now.iter().zip(&clean).zip(&meta.files)) {
        let (Some(now), Some(clean)) = (now, clean) else {
            continue;
        };
        let inner = root.map_or(clean.as_str(), |root| &clean[root.len() + 1..]);
        if inner != file.path.as_str() {
            placed.renamed.insert(i, inner.to_owned());
        }
        let then = if now.ends_with(UNFINISHED) {
            part_name(&RelPath::from_parts(&[clean])).as_str().to_owned()
        } else {
            clean.clone()
        };
        if *now != then {
            placed.renames.push((now.clone(), then));
        }
    }
    Some(placed)
}

/// What is on the disk of a torrent.
pub(super) struct OnDisk {
    /// Each file's name now and its size, 0 when it isn't there.
    pub names: Vec<Option<String>>,
    pub sizes: Vec<u64>,
    here: Vec<bool>,
    pub found: u32,
}

impl OnDisk {
    pub fn with_room(files: usize) -> Self {
        Self {
            names: Vec::with_capacity(files),
            sizes: Vec::with_capacity(files),
            here: Vec::with_capacity(files),
            found: 0,
        }
    }

    /// The next file's name, `None` for padding, and its size when it is there.
    pub fn add(&mut self, name: Option<String>, len: Option<u64>) {
        self.names.push(name);
        self.sizes.push(len.unwrap_or(0));
        self.here.push(len.is_some());
        self.found += u32::from(len.is_some());
    }

    fn forget(&mut self) {
        self.here.fill(false);
        self.sizes.fill(0);
        self.found = 0;
    }
}

/// Looks for each file under the name the other app noted, then with and without its ending for unfinished files.
pub(super) fn look(meta: &TorrentMeta, item: Option<&TorrentItem>, backend: &dyn FileBackend) -> OnDisk {
    let mut out = OnDisk::with_room(meta.files.len());
    let own_folder = item.is_some_and(|item| item.own_folder);
    for (i, file) in (0..).zip(&meta.files) {
        if file.padding {
            out.add(None, None);
            continue;
        }
        let noted = item
            .and_then(|item| item.on_disk.get(&i))
            .map_or_else(|| usable(&own_name(meta, file, own_folder)), |n| n.replace('\\', "/"));
        let other = match noted.strip_suffix(UNFINISHED) {
            Some(finished) => finished.to_owned(),
            None => format!("{noted}{UNFINISHED}"),
        };
        let size = |name: &str| {
            let path = RelPath::from_parts(&[name]);
            let safe =
                path.parts().all(|p| !p.is_empty() && p != "." && p != "..") && !(cfg!(windows) && name.contains(':'));
            let len = safe.then(|| backend.len_and_modified(&path)).and_then(Result::ok);
            len.map(|(len, _)| len)
        };
        let (name, len) = match (size(&noted), &other) {
            (Some(len), _) => (noted, Some(len)),
            (None, other) => match size(other) {
                Some(len) => (other.clone(), Some(len)),
                None => (noted, None),
            },
        };
        out.add(Some(name), len);
    }
    out
}

fn is_set(have: &[u8], piece: u64) -> bool {
    usize::try_from(piece / 8)
        .ok()
        .and_then(|at| have.get(at))
        .is_some_and(|byte| byte & (0x80 >> (piece % 8)) != 0)
}

fn clear(have: &mut [u8], piece: u64) {
    if let Some(byte) = usize::try_from(piece / 8).ok().and_then(|at| have.get_mut(at)) {
        *byte &= !(0x80 >> (piece % 8));
    }
}

/// The other app's map of pieces, without the ones whose data isn't on the disk; `None` when it isn't this torrent's.
fn pieces_there(
    meta: &TorrentMeta,
    have: Option<&[u8]>,
    sizes: &[u64],
    wanted: &dyn Fn(usize) -> bool,
) -> Option<Vec<u8>> {
    let mut have = have?.to_vec();
    if have.len() != (meta.pieces as usize).div_ceil(8) {
        return None;
    }
    for spare in u64::from(meta.pieces)..(have.len() as u64 * 8) {
        clear(&mut have, spare);
    }
    let length = u64::from(meta.piece_length);
    for (i, (file, size)) in meta.files.iter().zip(sizes).enumerate() {
        if file.padding || *size >= file.size {
            continue;
        }
        let first = (file.offset + size) / length;
        let last = (file.offset + file.size - 1) / length;
        for piece in first..=last {
            // The app keeps the edges of files that weren't selected elsewhere, for the pieces they share.
            let inside = piece * length >= file.offset && (piece + 1) * length <= file.offset + file.size;
            if wanted(i) || inside {
                clear(&mut have, piece);
            }
        }
    }
    Some(have)
}

/// Bytes of the wanted files in the pieces that are there.
fn bytes_there(meta: &TorrentMeta, have: &[u8], wanted: &dyn Fn(usize) -> bool) -> u64 {
    let length = u64::from(meta.piece_length);
    let files = meta.files.iter().enumerate();
    files
        .filter(|(i, f)| !f.padding && f.size > 0 && wanted(*i))
        .map(|(_, f)| {
            let (start, end) = (f.offset, f.offset + f.size);
            (start / length..=(end - 1) / length)
                .filter(|p| is_set(have, *p))
                .map(|p| ((p + 1) * length).min(end) - (p * length).max(start))
                .sum::<u64>()
        })
        .sum()
}

fn percent(done: u64, all: u64) -> u8 {
    let share = u128::from(done) * 100 / u128::from(all.max(1));
    u8::try_from(share).unwrap_or(100).min(100)
}

/// Whether the app had something of the torrent already.
fn had_something(item: &TorrentItem) -> bool {
    item.finished.is_some() || item.have.as_ref().is_some_and(|h| h.iter().any(|b| *b != 0))
}

/// A torrent of the other app, and whether its own word on what is there counts.
struct Ask<'a> {
    app: App,
    index: usize,
    item: &'a TorrentItem,
    check_all: bool,
    /// Files that weren't found aren't downloaded.
    skip_absent: bool,
    /// The folder the user showed for torrents that don't say where their files are.
    place: Option<&'a StorageTarget>,
}

/// How much of a torrent is there.
struct There {
    priorities: Vec<FilePriority>,
    have: Option<Vec<u8>>,
    selected: u64,
    bytes: u64,
    outcome: Outcome,
}

fn is_wanted(priorities: &[FilePriority], file: usize) -> bool {
    priorities.get(file).is_none_or(|p| *p != FilePriority::Skip)
}

impl There {
    fn done(&self, meta: &TorrentMeta) -> Vec<FileDone> {
        if self.outcome != Outcome::Finished {
            return Vec::new();
        }
        let done = |i: usize| {
            if is_wanted(&self.priorities, i) {
                FileDone::Done
            } else {
                FileDone::NotDone
            }
        };
        (0..meta.files.len()).map(done).collect()
    }
}

/// Finished is only what has every piece and every file in full, whatever the other app says.
fn there(meta: &TorrentMeta, ask: &Ask<'_>, disk: &OnDisk) -> Result<There, Why> {
    let item = ask.item;
    let mut priorities = item.priorities.clone();
    if !priorities.is_empty() || item.rest != FilePriority::Normal {
        priorities.resize(meta.files.len(), item.rest);
    }
    if ask.skip_absent && disk.found > 0 {
        priorities.resize(meta.files.len(), FilePriority::Normal);
        for (priority, name) in priorities.iter_mut().zip(disk.names.iter().zip(&disk.here)) {
            if let (Some(_), false) = name {
                *priority = FilePriority::Skip;
            }
        }
    }
    let wanted = |i: usize| is_wanted(&priorities, i);
    let mut files = meta.files.iter().zip(&disk.sizes).enumerate();
    if disk.found > 0 && files.any(|(i, (f, size))| wanted(i) && !f.padding && *size > f.size) {
        return Err(Why::Larger);
    }
    let have = item.have.as_deref().filter(|_| !ask.check_all && disk.found > 0);
    let have = pieces_there(meta, have, &disk.sizes, &wanted);
    let files = meta.files.iter().enumerate();
    let selected: u64 = files
        .filter(|(i, f)| !f.padding && wanted(*i))
        .map(|(_, f)| f.size)
        .sum();
    let bytes = have.as_ref().map_or(0, |h| bytes_there(meta, h, &wanted));
    let files = (0..meta.files.len()).filter(|i| !meta.files[*i].padding && wanted(*i));
    let (found, count) = files.fold((0_u32, 0_u32), |(found, all), i| {
        (found + u32::from(disk.here[i]), all + 1)
    });
    let outcome = match (&have, disk.found) {
        (Some(_), _) if bytes == selected && selected > 0 => Outcome::Finished,
        (_, 0) => Outcome::StartsOver,
        (Some(_), _) => Outcome::Resumes(percent(bytes, selected)),
        (None, _) => Outcome::Checked { found, wanted: count },
    };
    Ok(There {
        have,
        selected,
        bytes,
        outcome,
        priorities,
    })
}

/// A torrent that can be imported.
struct Known {
    outcome: Outcome,
    size: Option<u64>,
    absent: Vec<String>,
    ready: Ready,
}

/// The names of files that aren't there, as many as anybody would look through.
fn absent(disk: &OnDisk, has_place: bool) -> Vec<String> {
    let gone = disk.names.iter().zip(&disk.here).filter(|(_, here)| !**here);
    let names = gone.filter_map(|(name, _)| name.clone());
    names.take(if has_place { MOST_ABSENT } else { 0 }).collect()
}

fn described(meta: &TorrentMeta, item: &TorrentItem, placed: &Placed) -> TorrentSpec {
    TorrentSpec {
        hash: Some(meta.hash),
        name: meta.name.clone(),
        private: meta.private,
        piece_length: meta.piece_length,
        pieces: meta.pieces,
        files: u32::try_from(meta.files.len()).unwrap_or(u32::MAX),
        root_name: placed.root_name.clone(),
        layout: placed.layout,
        comment: item.comment.clone().or_else(|| meta.comment.clone()),
        ..limited(item)
    }
}

/// The folder its files are in; none where the path comes from another system.
fn folder_of(item: &TorrentItem, folders: &Folders<'_>) -> Option<String> {
    let folder = folders.here(item.folder.as_ref()?);
    Path::new(&folder).is_absolute().then_some(folder)
}

fn limited(item: &TorrentItem) -> TorrentSpec {
    TorrentSpec {
        upload_limit: item.up_limit,
        peer_limit: item.peer_limit,
        share: item.share,
        stop_after: item.stop_after,
        comment: item.comment.clone(),
        origin: TorrentOrigin::Import,
        ..TorrentSpec::default()
    }
}

impl Inner {
    pub(crate) fn plan_torrent(
        &self,
        import: &Import,
        index: usize,
        choices: &Choices,
        seen: &Seen,
        folders: &mut Folders<'_>,
    ) -> Planned {
        let item = &import.bundle.torrents[index];
        let planned = match &item.source {
            TorrentSource::Magnet(link) => self.plan_magnet(import.app(), item, link, seen, folders),
            _ => {
                let ask = Ask {
                    app: import.app(),
                    index,
                    item,
                    check_all: choices.check_all,
                    skip_absent: choices.skip_absent.contains(&item.key),
                    place: choices.place.as_ref().filter(|_| item.loose),
                };
                self.torrent_meta(import, index)
                    .and_then(|meta| self.plan_known(&ask, &meta, seen, folders))
            }
        };
        let finished = planned.as_ref().is_ok_and(|known| known.outcome == Outcome::Finished);
        let (outcome, size, absent, ready) = match planned {
            Ok(Known {
                outcome,
                size,
                absent,
                ready,
            }) => (outcome, size, absent, Some(ready)),
            Err(why) => (Outcome::Skipped(why), None, Vec::new(), None),
        };
        Planned {
            item: PlanItem {
                key: item.key.clone(),
                name: ready
                    .as_ref()
                    .map(|r| r.download.file_name.clone())
                    .or_else(|| Some(item.name.clone()).filter(|n| !n.is_empty()))
                    .unwrap_or_else(|| item.key.clone()),
                part: if finished || (ready.is_none() && item.finished.is_some()) {
                    Part::FinishedTorrents
                } else {
                    Part::UnfinishedTorrents
                },
                size,
                outcome,
                ticked: ticked(outcome, had_something(item)),
                private: item.private,
                absent,
            },
            ready,
        }
    }

    /// What the torrent's file says; read once, however often the plan is made.
    fn torrent_meta(&self, import: &Import, index: usize) -> Result<Arc<TorrentMeta>, Why> {
        let read = || {
            let bytes = import.bundle.torrents[index].source.read().ok().flatten();
            let bytes = bytes.ok_or(Why::Damaged)?;
            match saganak_torrent::meta::read(&bytes, &self.read_limits()) {
                Ok(meta) => Ok(Arc::new(meta)),
                Err(TorrentError::V2Only) => Err(Why::V2Only),
                Err(_) => Err(Why::Damaged),
            }
        };
        import.metas[index].get_or_init(read).clone()
    }

    fn plan_magnet(
        &self,
        app: App,
        item: &TorrentItem,
        link: &str,
        seen: &Seen,
        folders: &mut Folders<'_>,
    ) -> Result<Known, Why> {
        let found = magnet::parse(link).map_err(|_| Why::Damaged)?;
        if found.hash.v1.is_none() {
            return Err(Why::V2Only);
        }
        unlisted(&found.hash, seen)?;
        let folder = folder_of(item, folders);
        let storage = match &folder {
            Some(dir) if Path::new(dir).is_dir() || reachable(Path::new(dir)) => StorageTarget::folder(dir),
            Some(dir) => {
                folders.miss(dir);
                return Err(Why::NoFolder);
            }
            None => self.torrent_dir(&StorageTarget::default()).0,
        };
        let name = [Some(item.name.as_str()), found.name.as_deref()]
            .into_iter()
            .flatten()
            .find(|n| !n.is_empty())
            .map_or_else(|| found.hash.key(), str::to_owned);
        let mut d = Download::new(link, name.clone(), item.added.unwrap_or_else(now_ms));
        d.mime_type = Some("application/x-bittorrent".into());
        d.status = Status::Paused;
        d.storage = storage;
        d.speed_limit = item.down_limit;
        d.adopt = folder.is_some().then(|| {
            Box::new(Adopt {
                app,
                ..Adopt::default()
            })
        });
        d.torrent = Some(TorrentSpec {
            hash: Some(found.hash),
            name,
            web_seeds: found.web_seeds,
            use_existing: folder.is_some(),
            layout: self.settings().torrent_content_layout,
            ..limited(item)
        });
        let parts = TorrentParts {
            index: usize::MAX,
            files: TorrentFiles {
                priorities: item.priorities.clone(),
                ..TorrentFiles::default()
            },
            counters: item.counters,
            have: None,
        };
        let ready = Ready {
            download: d,
            torrent: Some(parts),
        };
        Ok(Known {
            outcome: Outcome::StartsOver,
            size: None,
            absent: Vec::new(),
            ready,
        })
    }

    fn plan_known(
        &self,
        ask: &Ask<'_>,
        meta: &TorrentMeta,
        seen: &Seen,
        folders: &mut Folders<'_>,
    ) -> Result<Known, Why> {
        let item = ask.item;
        unlisted(&meta.hash, seen)?;
        let folder = folder_of(item, folders);
        let storage = match (&folder, ask.place) {
            (Some(dir), _) => StorageTarget::folder(dir),
            (None, Some(place)) => self.torrent_dir(place).0,
            (None, None) => self.torrent_dir(&StorageTarget::default()).0,
        };
        let has_place = folder.is_some() || ask.place.is_some();
        if let (Some(dir), Some(local)) = (&folder, self.storage.local_dir(&storage))
            && !local.is_dir()
            && (had_something(item) || !reachable(&local))
        {
            folders.miss(dir);
            return Err(Why::NoFolder);
        }
        let open = || self.storage.torrent_backend(&storage);
        let mut disk = if ask.place.is_some() {
            folders.place(open).ok_or(Why::NoFolder)?.find(meta)
        } else {
            look(meta, Some(item), &*open().map_err(|_| Why::NoFolder)?)
        };
        if !has_place {
            disk.forget();
        }
        let placed = place(meta, &disk.names).ok_or(Why::BadName)?;
        let there = there(meta, ask, &disk)?;
        let absent = absent(&disk, has_place);
        let finished = there.outcome == Outcome::Finished;
        let now = now_ms();
        let spec = TorrentSpec {
            part_ext: has_place.then_some(placed.part_ext),
            use_existing: has_place,
            files_unverified: there.have.is_none() && disk.found > 0,
            seed_stop: finished.then_some(SeedStop::User),
            moved_at: finished.then_some(now),
            move_to: item
                .later
                .as_ref()
                .map(|l| folders.here(l))
                .filter(|l| {
                    !finished && reachable(Path::new(l)) && folder.as_deref().map(Path::new) != Some(Path::new(l))
                })
                .map(|l| StorageTarget::folder(&l)),
            ..described(meta, item, &placed)
        };
        let paths = layout::paths(meta, &spec, &placed.renamed);
        let roots = paths.iter().flatten().filter_map(|p| p.parts().next());
        if let Some(dir) = &storage.dir_ref
            && seen.claims(dir, roots)
        {
            return Err(Why::SamePlace);
        }
        let name = layout::content_root(meta, &spec, &placed.renamed)
            .map_or_else(|| meta.name.clone(), |r| r.as_str().to_owned());
        let url = magnet::bare(&meta.hash, Some(&meta.name));
        let mut d = Download::new(url, name, item.added.unwrap_or(now));
        d.mime_type = Some("application/x-bittorrent".into());
        d.total_bytes = Some(there.selected);
        d.downloaded_bytes = there.bytes;
        d.speed_limit = item.down_limit;
        d.storage = storage;
        d.status = if finished { Status::Completed } else { Status::Paused };
        d.finished_at = finished.then(|| item.finished.unwrap_or(now));
        d.adopt = has_place.then(|| {
            Box::new(Adopt {
                app: ask.app,
                renames: placed.renames,
                ..Adopt::default()
            })
        });
        d.torrent = Some(spec);
        let parts = TorrentParts {
            index: ask.index,
            files: TorrentFiles {
                done: there.done(meta),
                priorities: there.priorities,
                renamed: placed.renamed,
            },
            counters: item.counters,
            have: there.have,
        };
        let ready = Ready {
            download: d,
            torrent: Some(parts),
        };
        Ok(Known {
            outcome: there.outcome,
            size: Some(there.selected),
            absent,
            ready,
        })
    }

    /// Saves the torrent file and the map of its pieces, before its record. `false` when they can't be.
    pub(crate) fn keep_imported(&self, import: &Import, d: &Download, parts: &TorrentParts) -> bool {
        let Some(item) = import.bundle.torrents.get(parts.index) else {
            return true;
        };
        let (Ok(Some(bytes)), Ok(meta), Some(hash)) = (
            item.source.read(),
            self.torrent_meta(import, parts.index),
            d.torrent.as_ref().and_then(|t| t.hash),
        ) else {
            return false;
        };
        let trackers = item.trackers.as_deref().unwrap_or(&meta.trackers);
        let web_seeds = if item.web_seeds.is_empty() {
            &meta.web_seeds
        } else {
            &item.web_seeds
        };
        let Ok(bytes) = rewrite(&bytes, &Rewrite { trackers, web_seeds }) else {
            return false;
        };
        let key = hash.key();
        let map = self.session_map(&key);
        let saved = match (&parts.have, map.parent()) {
            (Some(have), Some(folder)) => {
                let new = map.with_extension("bitv.new");
                std::fs::create_dir_all(folder)
                    .and_then(|()| std::fs::write(&new, have))
                    .and_then(|()| std::fs::rename(&new, &map))
                    .is_ok()
            }
            _ => match std::fs::remove_file(&map) {
                Err(e) => e.kind() == std::io::ErrorKind::NotFound,
                Ok(()) => true,
            },
        };
        if saved {
            self.save_torrent(&key, hash.v2.map(|_| key.as_str()), &bytes);
        }
        saved
    }

    pub(crate) fn save_imported(&self, parts: &[(DownloadId, TorrentParts)]) {
        for (id, parts) in parts {
            let _ = self.db.torrents().put_files(*id, &parts.files);
        }
        let counters: Vec<(DownloadId, SeedCounters)> = parts.iter().map(|(id, p)| (*id, p.counters)).collect();
        let _ = self.db.torrents().put_counters(&counters);
    }
}

fn unlisted(hash: &saganak_domain::torrent::InfoHash, seen: &Seen) -> Result<(), Why> {
    let hashes = [
        hash.v1.map(|h| saganak_domain::torrent::hex(&h)),
        hash.v2.map(|h| saganak_domain::torrent::hex(&h)),
    ];
    if hashes.iter().flatten().any(|h| seen.listed.contains(h)) {
        return Err(Why::Listed);
    }
    if hashes.iter().flatten().any(|h| seen.deleted.contains(h)) {
        return Err(Why::InDeleted);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta(name: &str, files: &[(&str, u64)]) -> TorrentMeta {
        let mut offset = 0;
        let files: Vec<TorrentFile> = files
            .iter()
            .map(|(path, size)| {
                let file = TorrentFile {
                    path: RelPath::from_parts(&[path]),
                    size: *size,
                    offset,
                    padding: false,
                    attr: None,
                };
                offset += size;
                file
            })
            .collect();
        TorrentMeta {
            hash: saganak_domain::torrent::InfoHash {
                v1: Some([1; 20]),
                v2: None,
            },
            name: name.to_owned(),
            total: offset,
            piece_length: 100,
            pieces: u32::try_from(offset.div_ceil(100)).unwrap(),
            private: false,
            files,
            trackers: Vec::new(),
            web_seeds: Vec::new(),
            comment: None,
            created_by: None,
            creation_date: None,
            source: None,
        }
    }

    fn placed(meta: &TorrentMeta, now: &[&str]) -> Placed {
        let now: Vec<Option<String>> = now.iter().map(|n| Some((*n).to_owned())).collect();
        place(meta, &now).unwrap()
    }

    fn pairs(all: &[(&str, &str)]) -> Vec<(String, String)> {
        all.iter().map(|(a, b)| ((*a).to_owned(), (*b).to_owned())).collect()
    }

    #[test]
    fn the_layout_is_told_from_the_names_on_the_disk() {
        let pack = meta("Pack", &[("a.bin", 10), ("sub/b.bin", 10)]);

        let plain = placed(&pack, &["Pack/a.bin", "Pack/sub/b.bin"]);
        assert_eq!(plain.layout, ContentLayout::Original);
        assert_eq!(plain.root_name.as_deref(), Some("Pack"));
        assert_eq!((plain.renamed.len(), plain.renames.len()), (0, 0));
        assert!(!plain.part_ext);

        let unfinished = placed(&pack, &["Pack/a.bin.!qB", "Pack/.unwanted/b.bin"]);
        assert!(unfinished.part_ext);
        assert_eq!(unfinished.renamed, BTreeMap::from([(1, "b.bin".to_owned())]));
        assert_eq!(
            unfinished.renames,
            pairs(&[
                ("Pack/a.bin.!qB", "Pack/a.bin.part"),
                ("Pack/.unwanted/b.bin", "Pack/b.bin")
            ])
        );

        let renamed = placed(&pack, &["Arşiv/a.bin", "Arşiv/sub/c.bin"]);
        assert_eq!(renamed.root_name.as_deref(), Some("Arşiv"));
        assert_eq!(renamed.renamed, BTreeMap::from([(1, "sub/c.bin".to_owned())]));
        assert_eq!(renamed.renames.len(), 0, "the names on the disk stay");

        let flat = placed(&pack, &["a.bin", "sub/b.bin"]);
        assert_eq!((flat.layout, flat.root_name), (ContentLayout::NoSubfolder, None));

        let one = meta("film.mkv", &[("film.mkv", 10)]);
        let bare = placed(&one, &["film.mkv"]);
        assert_eq!((bare.layout, bare.root_name), (ContentLayout::NoSubfolder, None));
        let inside = placed(&one, &["Film/film.mkv"]);
        assert_eq!(inside.layout, ContentLayout::Subfolder);
        assert_eq!(inside.root_name.as_deref(), Some("Film"));
    }

    #[test]
    fn names_that_lead_out_of_the_folder_are_refused() {
        let one = meta("film.mkv", &[("film.mkv", 10)]);
        assert_eq!(place(&one, &[Some("../film.mkv".to_owned())]), None);
    }

    #[test]
    fn pieces_of_files_that_are_gone_dont_count() {
        // Pieces 0 to 2 are in the first file, piece 2 also in the second one, which goes on to piece 4.
        let pack = meta("Pack", &[("a.bin", 250), ("b.bin", 250)]);
        let all = [0b1111_1111];
        let everything = |_: usize| true;
        assert_eq!(
            pieces_there(&pack, Some(&all), &[250, 250], &everything),
            Some(vec![0b1111_1000]),
            "only the torrent's own pieces"
        );
        assert_eq!(
            pieces_there(&pack, Some(&all), &[250, 0], &everything),
            Some(vec![0b1100_0000])
        );
        assert_eq!(
            pieces_there(&pack, Some(&all), &[120, 250], &everything),
            Some(vec![0b1001_1000])
        );
        let only_first = |i: usize| i == 0;
        let first = pieces_there(&pack, Some(&all), &[250, 0], &only_first).unwrap();
        assert_eq!(first, [0b1110_0000], "the app keeps the shared piece elsewhere");
        assert_eq!(bytes_there(&pack, &first, &only_first), 250);
        assert_eq!(pieces_there(&pack, Some(&[0; 2]), &[250, 250], &everything), None);
    }
}
