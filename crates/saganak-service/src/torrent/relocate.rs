//! Moving a torrent's files to another folder. Where they go is noted first, so a move the app's end interrupts goes on
//! at the next start.

use std::io::{self, Read as _, Write as _};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use saganak_domain::download::{DownloadId, Status, StorageTarget};
use saganak_domain::log::{LogCategory, LogLevel};
use saganak_domain::torrent::{FileReceipt, Moving, RelPath, SeedStop};
use saganak_engine::now_ms;
use saganak_torrent::storage::{FileBackend, OpenMode, part_name};

use super::api::TorrentCallError;
use super::checks::{claimed, writable};
use super::hold::{Hold, HoldState};
use super::lifecycle::{deletable, full_path};
use super::rename::folders;
use crate::ports::TorrentProblem;
use crate::service::{DownloadService, Inner};

const COPY_PART: usize = 1024 * 1024;

#[derive(Debug)]
enum MoveError {
    Cancelled,
    /// The app ends; the next start goes on.
    Closing,
    Failed(String),
}

impl From<io::Error> for MoveError {
    fn from(e: io::Error) -> Self {
        Self::Failed(e.to_string())
    }
}

/// A file to move, under the name it has on disk.
struct Step {
    index: u32,
    name: RelPath,
    size: u64,
    /// It is still the one Sağanak made or was told to use, so the old one may go.
    ours: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum How {
    Renamed,
    Copied,
}

struct Mover<'a> {
    from: &'a dyn FileBackend,
    to: &'a dyn FileBackend,
    state: &'a HoldState,
    closing: &'a dyn Fn() -> bool,
    tell: &'a dyn Fn(u16),
}

impl Mover<'_> {
    fn go_on(&self) -> Result<(), MoveError> {
        if (self.closing)() {
            return Err(MoveError::Closing);
        }
        if self.state.cancelled.load(Ordering::Relaxed) {
            return Err(MoveError::Cancelled);
        }
        Ok(())
    }

    fn advance(&self, bytes: u64) {
        let done = self.state.done.fetch_add(bytes, Ordering::Relaxed) + bytes;
        let total = self.state.total.load(Ordering::Relaxed).max(1);
        (self.tell)(u16::try_from(done.min(total) * 1000 / total).unwrap_or(1000));
    }

    fn copy(&self, name: &RelPath, size: u64) -> Result<(), MoveError> {
        let working = RelPath::from_parts(&[format!("{}.moving", name.as_str())]);
        let copied = self.copy_as(name, &working, size);
        if matches!(copied, Err(MoveError::Cancelled | MoveError::Failed(_))) {
            let _ = self.to.remove(&working);
        }
        copied
    }

    fn copy_as(&self, name: &RelPath, working: &RelPath, size: u64) -> Result<(), MoveError> {
        let mut from = self.from.open(name, OpenMode::Read)?;
        let mut to = self.to.open(working, OpenMode::Create)?;
        to.set_len(0)?;
        let mut part = vec![0; COPY_PART];
        let mut copied = 0;
        loop {
            self.go_on()?;
            let read = from.read(&mut part)?;
            if read == 0 {
                break;
            }
            to.write_all(&part[..read])?;
            copied += read as u64;
            self.advance(read as u64);
        }
        if copied != size {
            return Err(MoveError::Failed(format!("{} changed meanwhile", name.as_str())));
        }
        to.sync_all()?;
        if let Ok(modified) = from.metadata().and_then(|m| m.modified()) {
            let _ = to.set_modified(modified);
        }
        drop(to);
        self.to.rename(working, name)?;
        Ok(())
    }

    /// Renaming works within one disk only.
    fn rename(&self, name: &RelPath) -> bool {
        let (Some(from), Some(to)) = (self.from.local_root(), self.to.local_root()) else {
            return false;
        };
        let to = full_path(&to, name);
        to.parent().is_some_and(|dir| std::fs::create_dir_all(dir).is_ok())
            && std::fs::rename(full_path(&from, name), to).is_ok()
    }

    fn one(&self, step: &Step) -> Result<How, MoveError> {
        self.go_on()?;
        if self.to.exists(&step.name) {
            // Moved before the app ended.
            let same = self.to.len_and_modified(&step.name)?.0 == step.size;
            self.advance(step.size);
            return match (self.from.exists(&step.name), same) {
                (false, _) => Ok(How::Renamed),
                (true, true) => Ok(How::Copied),
                (true, false) => Err(MoveError::Failed(format!("{} already exists", step.name.as_str()))),
            };
        }
        if step.ours && self.rename(&step.name) {
            self.advance(step.size);
            return Ok(How::Renamed);
        }
        self.copy(&step.name, step.size)?;
        Ok(How::Copied)
    }

    /// Brings back what was moved, so the torrent's files are together again.
    fn undo(&self, done: &[(&Step, How)]) {
        let back = Mover {
            from: self.to,
            to: self.from,
            state: &HoldState::default(),
            closing: &|| false,
            tell: &|_| {},
        };
        for (step, how) in done.iter().rev() {
            let twice = *how == How::Copied || (!back.rename(&step.name) && back.copy(&step.name, step.size).is_ok());
            if twice {
                let _ = self.to.remove(&step.name);
            }
        }
    }

    /// Moves all files or none. The old ones of those that were copied stay.
    fn run<'s>(&self, steps: &'s [Step]) -> Result<Vec<(&'s Step, How)>, MoveError> {
        let mut done = Vec::with_capacity(steps.len());
        for step in steps {
            match self.one(step) {
                Ok(how) => done.push((step, how)),
                Err(MoveError::Closing) => return Err(MoveError::Closing),
                Err(e) => {
                    self.undo(&done);
                    return Err(e);
                }
            }
        }
        Ok(done)
    }
}

fn remove_empty(backend: &dyn FileBackend, paths: &[Option<RelPath>]) {
    for folder in folders(paths).iter().rev() {
        let _ = backend.remove_dir_if_empty(folder);
    }
}

fn existing(dir: &Path) -> &Path {
    dir.ancestors().find(|d| d.exists()).unwrap_or(dir)
}

fn same_disk(a: &Path, b: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        let disk = |dir: &Path| std::fs::metadata(existing(dir)).map(|m| m.dev()).ok();
        disk(a).is_some() && disk(a) == disk(b)
    }
    #[cfg(not(unix))]
    {
        super::disk::volume(existing(a)) == super::disk::volume(existing(b))
    }
}

struct Work {
    from: Arc<dyn FileBackend>,
    to: Arc<dyn FileBackend>,
    paths: Vec<Option<RelPath>>,
    steps: Vec<Step>,
    receipts: Vec<FileReceipt>,
}

fn on_disk_now(backend: &dyn FileBackend, path: &RelPath) -> impl Iterator<Item = RelPath> {
    [path.clone(), part_name(path)]
        .into_iter()
        .filter(|p| backend.exists(p))
}

impl Inner {
    /// The torrent's own files as they are on either side of the move.
    fn move_work(&self, id: DownloadId, to: &StorageTarget) -> Result<Work, TorrentCallError> {
        let disk = |e: io::Error| TorrentCallError::Disk(e.to_string());
        let d = self.repo.get(id).ok_or(TorrentCallError::NotTorrent)?;
        let (paths, wanted) = self.torrent_layout(&d).ok_or(TorrentCallError::NoMetadata)?;
        let from = self.storage.torrent_backend(&d.storage).map_err(disk)?;
        let to = self.storage.torrent_backend(to).map_err(disk)?;
        let mut steps = Vec::new();
        let receipts = self.own_files(&d, &paths, &wanted, &*from);
        for receipt in &receipts {
            let Some(path) = paths.get(receipt.index as usize).and_then(Option::as_ref) else {
                continue;
            };
            let here: Vec<RelPath> = on_disk_now(&*from, path).collect();
            let moved = on_disk_now(&*to, path).filter(|p| !here.contains(p));
            let moved: Vec<(RelPath, bool)> = moved.map(|p| (p, false)).collect();
            for (name, is_here) in here.into_iter().map(|p| (p, true)).chain(moved) {
                let side = if is_here { &from } else { &to };
                steps.push(Step {
                    index: receipt.index,
                    size: side.len_and_modified(&name).map_err(disk)?.0,
                    ours: !is_here || deletable(receipt, from.created(&name)),
                    name,
                });
            }
        }
        Ok(Work {
            from,
            to,
            paths,
            steps,
            receipts,
        })
    }

    /// Whether the files can go there: nothing in the way, and room for them.
    fn check_move(&self, id: DownloadId, to: &StorageTarget) -> Result<(), TorrentCallError> {
        let from = self.repo.get(id).ok_or(TorrentCallError::NotTorrent)?.storage;
        let (from_dir, to_dir) = (self.storage.local_dir(&from), self.storage.local_dir(to));
        if let Some(dir) = &to_dir {
            let shown = dir.to_string_lossy().into_owned();
            std::fs::create_dir_all(dir).map_err(|e| TorrentCallError::Disk(e.to_string()))?;
            if !writable(dir) {
                return Err(TorrentCallError::Disk(shown));
            }
        }
        let work = self.move_work(id, to)?;
        let others: Vec<_> = self.repo.all().into_iter().filter(|d| d.id != id).collect();
        if let Some(taken) = to.dir_ref.as_deref().and_then(|dir| claimed(&others, dir, &work.paths)) {
            return Err(TorrentCallError::Taken(taken));
        }
        if let Some(step) = work.steps.iter().find(|s| work.to.exists(&s.name)) {
            return Err(TorrentCallError::Taken(step.name.as_str().to_owned()));
        }
        if matches!((&from_dir, &to_dir), (Some(a), Some(b)) if same_disk(a, b)) {
            return Ok(());
        }
        let needed: u64 = work.steps.iter().map(|s| s.size).sum();
        match self.storage.free_space(to) {
            Some(free) if free < needed => Err(TorrentCallError::NoSpace { needed, free }),
            _ => Ok(()),
        }
    }

    pub(super) async fn move_torrent(
        self: &Arc<Self>,
        id: DownloadId,
        to: &StorageTarget,
    ) -> Result<(), TorrentCallError> {
        let d = self.repo.get(id).ok_or(TorrentCallError::NotTorrent)?;
        let hash = d
            .torrent
            .as_ref()
            .and_then(|t| t.hash)
            .ok_or(TorrentCallError::NotTorrent)?;
        if d.adopt.is_some() {
            return Err(TorrentCallError::Borrowed);
        }
        let (to, dir) = self.torrent_dir(to);
        if to == d.storage || (dir.is_some() && dir == self.storage.local_dir(&d.storage)) {
            return Ok(());
        }
        if self.known_torrent(&hash.key()).is_none() {
            // Nothing is there to move yet.
            self.repo.update(id, |d| d.storage = to);
            return Ok(());
        }
        if d.torrent.as_ref().is_some_and(|t| t.move_to.is_some()) {
            // It stays with the unfinished ones until it is finished.
            let paths = self.torrent_layout(&d).ok_or(TorrentCallError::NoMetadata)?.0;
            let others: Vec<_> = self.repo.all().into_iter().filter(|d| d.id != id).collect();
            if let Some(taken) = to.dir_ref.as_deref().and_then(|dir| claimed(&others, dir, &paths)) {
                return Err(TorrentCallError::Taken(taken));
            }
            self.repo.update(id, |d| {
                if let Some(t) = d.torrent.as_mut() {
                    t.move_to = Some(to);
                }
            });
            return Ok(());
        }
        self.check_move_apart(id, &to).await?;
        let (d, hold) = self.take_out(id).await?;
        self.repo.update(id, |now| {
            now.status = Status::Moving;
            if let Some(t) = now.torrent.as_mut() {
                t.moving = Some(Moving {
                    to,
                    before: d.status,
                    finishing: false,
                });
            }
        });
        self.start_move(id, hold);
        Ok(())
    }

    async fn check_move_apart(self: &Arc<Self>, id: DownloadId, to: &StorageTarget) -> Result<(), TorrentCallError> {
        let (inner, target) = (Arc::clone(self), to.clone());
        tokio::task::spawn_blocking(move || inner.check_move(id, &target))
            .await
            .map_err(|e| TorrentCallError::Disk(e.to_string()))?
    }

    /// Moves a torrent that just finished out of the folder for unfinished ones; `false` when it isn't there.
    pub(super) fn move_finished(self: &Arc<Self>, id: DownloadId) -> bool {
        let to = self.repo.with(id, |d| {
            let to = d.torrent.as_ref().and_then(|t| t.move_to.clone());
            to.filter(|_| d.status == Status::Completed)
        });
        let Some(Some(to)) = to else { return false };
        // Whoever has it calls this again when done.
        let Some(hold) = Hold::new(self, id) else { return true };
        let moving = Moving {
            to: to.clone(),
            before: Status::Completed,
            finishing: true,
        };
        let d = self.repo.update(id, |d| {
            d.status = Status::Moving;
            if let Some(t) = d.torrent.as_mut() {
                t.move_to = None;
                t.moving = Some(moving.clone());
                t.seed_stop = Some(SeedStop::Waiting);
            }
        });
        let Some(d) = d else { return false };
        let inner = Arc::clone(self);
        tokio::spawn(async move {
            if let Some(run) = inner.running(id) {
                run.wait_finished().await;
            }
            inner.release_torrent(&d).await;
            match inner.check_move_apart(id, &to).await {
                Ok(()) => inner.start_move(id, hold),
                Err(e) => inner.end_move(id, &moving, &Err(MoveError::Failed(e.to_string())), hold),
            }
        });
        true
    }

    fn end_move(self: &Arc<Self>, id: DownloadId, moving: &Moving, moved: &Result<(), MoveError>, hold: Hold) {
        let stopped = matches!(moved, Err(MoveError::Cancelled));
        self.repo.update(id, |d| {
            if let Some(t) = d.torrent.as_mut() {
                t.moving = None;
                if moving.finishing && !stopped {
                    // Whether it is shared is decided below.
                    t.seed_stop = None;
                }
            }
        });
        self.tell_moved(id, moving, moved);
        hold.put_back(moving.before);
        if !moving.finishing || stopped {
            return;
        }
        let Some(d) = self.repo.get(id) else { return };
        if let Some(key) = d.torrent.as_ref().and_then(|t| t.hash).and_then(|h| h.v1) {
            self.share_or_stop(id, key, false);
        }
        self.notifier.completed(&d);
    }

    fn start_move(self: &Arc<Self>, id: DownloadId, hold: Hold) {
        let inner = Arc::clone(self);
        tokio::spawn(async move {
            let Some(Some(moving)) = inner
                .repo
                .with(id, |d| d.torrent.as_ref().and_then(|t| t.moving.clone()))
            else {
                return;
            };
            let (work, state, to) = (Arc::clone(&inner), Arc::clone(&hold.state), moving.to.clone());
            let moved = tokio::task::spawn_blocking(move || work.move_files(id, &to, &state));
            let moved = moved.await.unwrap_or_else(|e| Err(MoveError::Failed(e.to_string())));
            if matches!(moved, Err(MoveError::Closing)) {
                return;
            }
            inner.end_move(id, &moving, &moved, hold);
        });
    }

    fn move_files(&self, id: DownloadId, to: &StorageTarget, state: &HoldState) -> Result<(), MoveError> {
        let failed = |e: TorrentCallError| MoveError::Failed(e.to_string());
        let work = self.move_work(id, to).map_err(failed)?;
        state
            .total
            .store(work.steps.iter().map(|s| s.size).sum(), Ordering::Relaxed);
        // An interrupted move has to know them all again.
        let _ = self.db.torrents().add_receipts(id, &work.receipts);
        let mover = Mover {
            from: &*work.from,
            to: &*work.to,
            state,
            closing: &|| self.closing.load(Ordering::Relaxed),
            tell: &|thousandths| self.torrent.show_moved(id, thousandths),
        };
        (mover.tell)(0);
        let done = mover.run(&work.steps).inspect_err(|e| {
            if !matches!(e, MoveError::Closing) {
                remove_empty(&*work.to, &work.paths);
            }
        })?;
        let receipts: Vec<FileReceipt> = done
            .iter()
            .map(|(step, _)| FileReceipt {
                index: step.index,
                created_ms: work.to.created(&step.name).unwrap_or(0),
            })
            .collect();
        let _ = self.db.torrents().add_receipts(id, &receipts);
        self.now_in(id, to);
        for (step, how) in &done {
            if step.ours && *how == How::Copied {
                let _ = work.from.remove(&step.name);
            }
        }
        remove_empty(&*work.from, &work.paths);
        Ok(())
    }

    fn now_in(&self, id: DownloadId, to: &StorageTarget) {
        let place = self.torrent_parts(id).ok().and_then(|mut parts| {
            parts.d.storage = to.clone();
            self.content_ref(&parts.d, &parts.meta, &parts.spec, &self.stored_files(id))
        });
        self.repo.update(id, |d| {
            d.storage = to.clone();
            if d.file_ref.is_some() {
                d.file_ref = place;
            }
            if let Some(t) = d.torrent.as_mut() {
                t.moved_at = Some(now_ms());
                // The old files may be gone from here on, so an interrupted move doesn't start over.
                t.moving = None;
            }
        });
    }

    fn tell_moved(&self, id: DownloadId, moving: &Moving, moved: &Result<(), MoveError>) {
        let Some(d) = self.repo.get(id) else { return };
        let place = self.storage.local_dir(&moving.to);
        let place = place.map_or_else(|| "…".to_owned(), |dir| dir.to_string_lossy().into_owned());
        let (level, key, detail) = match moved {
            Ok(()) => (LogLevel::Info, "log_torrent_moved", None),
            Err(MoveError::Failed(e)) => (LogLevel::Error, "log_torrent_not_moved", Some(e.as_str())),
            Err(MoveError::Cancelled | MoveError::Closing) => (LogLevel::Info, "log_torrent_move_cancelled", None),
        };
        self.log
            .say(level, LogCategory::Storage, Some(&d), key, &[&place], detail);
        if detail.is_some() {
            self.notifier.torrent_error(&d, TorrentProblem::NotMoved);
        }
    }

    /// Torrents whose files were being moved get back the status they had; [`Self::go_on_moving`] follows.
    pub(super) fn settle_moves_at_start(&self) {
        for id in self
            .repo
            .ids_where(|d| d.torrent.is_some() && d.status == Status::Moving)
        {
            self.repo.update(id, |d| {
                let before = d.torrent.as_ref().and_then(|t| t.moving.as_ref()).map(|m| m.before);
                d.status = before.unwrap_or(if d.finished_at.is_some() {
                    Status::Completed
                } else {
                    Status::Paused
                });
            });
        }
    }

    /// Goes on with the moves the app's end interrupted.
    pub(crate) fn go_on_moving(self: &Arc<Self>) {
        let resume = self.settings().auto_resume;
        for id in self
            .repo
            .ids_where(|d| d.torrent.as_ref().is_some_and(|t| t.moving.is_some()))
        {
            let Some(hold) = Hold::new(self, id) else { continue };
            self.repo.update(id, |d| {
                d.status = Status::Moving;
                if let Some(moving) = d.torrent.as_mut().and_then(|t| t.moving.as_mut())
                    && moving.before == Status::Queued
                    && !resume
                {
                    moving.before = Status::Paused;
                }
            });
            self.start_move(id, hold);
        }
    }
}

impl DownloadService {
    /// Moves a torrent's files to another folder; the call returns once moving began. Pausing the torrent meanwhile
    /// brings them back.
    ///
    /// # Errors
    /// Something is in the way there, there is no room, or the files are being checked or changed; nothing was moved
    /// then.
    pub async fn move_torrent(&self, id: DownloadId, to: &StorageTarget) -> Result<(), TorrentCallError> {
        self.inner.move_torrent(id, to).await
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use saganak_torrent::storage::PathBackend;

    use super::*;

    fn rel(path: &str) -> RelPath {
        RelPath::from_parts(&[path])
    }

    fn step(name: &str, ours: bool) -> Step {
        Step {
            index: 0,
            name: rel(name),
            size: 3,
            ours,
        }
    }

    fn write(dir: &Path, name: &str, text: &[u8]) {
        let path = full_path(dir, &rel(name));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn all_files_move_or_none() {
        let (a, b) = (saganak_tempdir::tempdir().unwrap(), saganak_tempdir::tempdir().unwrap());
        for name in ["p/1", "p/2", "p/q/3"] {
            write(a.path(), name, b"abc");
        }
        let (from, to) = (PathBackend::new(a.path()), PathBackend::new(b.path()));
        let (state, told) = (HoldState::default(), Cell::new(0));
        state.total.store(9, Ordering::Relaxed);
        let closing = Cell::new(false);
        let mover = Mover {
            from: &from,
            to: &to,
            state: &state,
            closing: &|| closing.get(),
            tell: &|t| told.set(t),
        };
        let steps = [step("p/1", true), step("p/2", false), step("p/q/3", true)];
        write(b.path(), "p/q/3", b"other");
        assert!(matches!(mover.run(&steps), Err(MoveError::Failed(_))));
        for s in &steps {
            assert!(from.exists(&s.name), "{}", s.name.as_str());
        }
        assert!(!to.exists(&rel("p/1")) && !to.exists(&rel("p/2")));

        std::fs::remove_file(b.path().join("p/q/3")).unwrap();
        state.done.store(0, Ordering::Relaxed);
        let done = mover.run(&steps).unwrap();
        assert!(matches!(
            done[..],
            [(_, How::Renamed), (_, How::Copied), (_, How::Renamed)]
        ));
        assert!(!from.exists(&rel("p/1")) && from.exists(&rel("p/2")));
        assert_eq!(told.get(), 1000);
        assert!(mover.run(&steps).is_ok(), "a second run finds them moved");

        closing.set(true);
        assert!(matches!(mover.run(&steps), Err(MoveError::Closing)));
        assert!(to.exists(&rel("p/1")), "the next start goes on from here");
        closing.set(false);
        state.cancelled.store(true, Ordering::Relaxed);
        assert!(matches!(mover.run(&steps), Err(MoveError::Cancelled)));
    }

    #[test]
    fn a_copy_keeps_the_date_and_leaves_no_working_file() {
        let (a, b) = (saganak_tempdir::tempdir().unwrap(), saganak_tempdir::tempdir().unwrap());
        write(a.path(), "x", b"abc");
        let (from, to) = (PathBackend::new(a.path()), PathBackend::new(b.path()));
        let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
        std::fs::File::options()
            .write(true)
            .open(a.path().join("x"))
            .unwrap()
            .set_modified(old)
            .unwrap();
        let state = HoldState::default();
        let mover = Mover {
            from: &from,
            to: &to,
            state: &state,
            closing: &|| false,
            tell: &|_| {},
        };
        mover.copy(&rel("x"), 3).unwrap();
        assert_eq!(to.len_and_modified(&rel("x")).unwrap(), (3, 1_000_000_000_000));
        assert!(mover.copy(&rel("x"), 9).is_err());
        assert_eq!(std::fs::read_dir(b.path()).unwrap().count(), 1);
    }
}
