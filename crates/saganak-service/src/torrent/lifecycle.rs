//! Torrents at the edges of the app's life: opening, closing, deleting and bringing back.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Duration;

use saganak_domain::download::{Download, Status};
use saganak_domain::log::{LogCategory, LogLevel};
use saganak_domain::settings::DeleteMode;
use saganak_domain::torrent::{FileReceipt, RelPath, layout};
use saganak_torrent::command::Command;
use saganak_torrent::storage::{FileBackend, part_name};

use super::machine;
use super::run::wanted_files;
use crate::service::{Inner, lock};

/// All stopped torrents together keep the app from closing this long.
const LEAST_STOP: Duration = Duration::from_secs(2);
const MOST_STOP: Duration = Duration::from_secs(5);
/// It writes what it knows of every torrent first.
const ENGINE_STOP: Duration = Duration::from_secs(15);
/// Longer than the engine waits for the disk.
const REMOVE_WAIT: Duration = Duration::from_secs(35);

/// A file may be deleted only if it is still the one Sağanak created: same creation time, give or take 2 s, where the
/// folder told one.
pub fn deletable(receipt: &FileReceipt, created_now: Option<i64>) -> bool {
    receipt.created_ms == 0 || created_now.is_some_and(|now| (now - receipt.created_ms).abs() <= 2000)
}

pub(super) fn full_path(dir: &Path, path: &RelPath) -> PathBuf {
    path.parts().fold(dir.to_owned(), |p, part| p.join(part))
}

fn same_torrent(a: &Download, b: &Download) -> bool {
    let hash = |d: &Download| d.torrent.as_ref().and_then(|t| t.hash);
    matches!((hash(a), hash(b)), (Some(x), Some(y)) if (x.v1.is_some() && x.v1 == y.v1) || (x.v2.is_some() && x.v2 == y.v2))
}

impl Inner {
    /// Torrents that were running are queued or paused like every other download; a missing clean-exit mark is noted.
    pub(crate) fn reconcile_torrents_at_start(&self) {
        let ran = self.repo.any(|d| d.torrent.is_some() && d.status.is_running());
        let unclean = !machine::flag(&self.db, machine::CLEAN_EXIT);
        self.torrent.doubted.store(unclean, Ordering::Relaxed);
        if ran && unclean {
            self.log.say(
                LogLevel::Warn,
                LogCategory::Torrent,
                None,
                "log_torrent_unclean_exit",
                &[],
                None,
            );
            self.accept_files_of_running_torrents();
        }
        machine::set_flag(&self.db, machine::CLEAN_EXIT, false);
        self.settle_moves_at_start();
        for id in self
            .repo
            .ids_where(|d| d.torrent.as_ref().is_some_and(|t| t.pause_after_check))
        {
            self.repo.update(id, |d| {
                d.status = Status::Paused;
                if let Some(t) = d.torrent.as_mut() {
                    t.pause_after_check = false;
                }
            });
        }
    }

    /// The app closed before it could note every file it had made, so files there count as its own.
    fn accept_files_of_running_torrents(&self) {
        for id in self
            .repo
            .ids_where(|d| d.torrent.is_some() && matches!(d.status, Status::Checking | Status::Downloading))
        {
            self.repo.update(id, |d| {
                if let Some(t) = d.torrent.as_mut() {
                    t.use_existing = true;
                }
            });
        }
    }

    pub(crate) async fn shutdown_torrents(&self) {
        for (_, (_, task)) in lock(&self.torrent.lookups).drain() {
            task.abort();
        }
        self.flush_torrent_counters();
        self.report_finished_files();
        let each = self.stop_time();
        let all = each.clamp(LEAST_STOP, MOST_STOP);
        if let Some(announcer) = self.torrent.announcer.get() {
            let keys = self.torrent.bound_keys();
            let announces = keys.into_iter().map(|k| announcer.announce_stopped(k, each));
            let _ = tokio::time::timeout(all, futures_util::future::join_all(announces)).await;
        }
        let _ = tokio::time::timeout(LEAST_STOP, self.close_port()).await;
        if let Some(engine) = self.torrent.engine() {
            let _ = tokio::time::timeout(ENGINE_STOP, engine.call(Command::Stop)).await;
        }
        self.take_storage_notes();
        machine::set_flag(&self.db, machine::CLEAN_EXIT, true);
    }

    pub(super) fn torrent_paths(&self, d: &Download) -> Option<(PathBuf, Vec<Option<RelPath>>)> {
        Some((self.storage.local_dir(&d.storage)?, self.torrent_layout(d)?.0))
    }

    /// Every file's path in the torrent's folder, and which of them are wanted.
    pub(super) fn torrent_layout(&self, d: &Download) -> Option<(Vec<Option<RelPath>>, BTreeSet<u32>)> {
        let spec = d.torrent.as_ref()?;
        let hash = spec.hash?;
        let bytes = self.known_torrent(&hash.key())?;
        let meta = saganak_torrent::meta::read(&bytes, &self.read_limits()).ok()?;
        let (files, _) = self.db.torrents().state(d.id).ok().flatten().unwrap_or_default();
        Some((
            layout::paths(&meta, spec, &files.renamed),
            wanted_files(&meta, &files.priorities),
        ))
    }

    /// The files Sağanak created, and the ones the person told it to use. Older versions kept no receipts on folders
    /// that don't tell when files were created.
    pub(super) fn own_files(
        &self,
        d: &Download,
        paths: &[Option<RelPath>],
        wanted: &BTreeSet<u32>,
        backend: &dyn FileBackend,
    ) -> Vec<FileReceipt> {
        if d.adopt.is_some() {
            return Vec::new();
        }
        let mut own = self.db.torrents().receipts(d.id).unwrap_or_default();
        let accepted = d.torrent.as_ref().is_some_and(|t| t.use_existing);
        if !accepted && (!own.is_empty() || d.downloaded_bytes == 0) {
            return own;
        }
        let noted: BTreeSet<u32> = own.iter().map(|r| r.index).collect();
        own.extend(
            (0u32..)
                .zip(paths)
                .filter(|(i, _)| wanted.contains(i) && !noted.contains(i))
                .filter_map(|(index, path)| Some((index, path.as_ref()?)))
                .filter(|(_, p)| {
                    [(*p).clone(), part_name(p)]
                        .iter()
                        .any(|p| backend.exists(p) && (accepted || backend.created(p).is_none()))
                })
                .map(|(index, _)| FileReceipt { index, created_ms: 0 }),
        );
        own
    }

    /// Deletes the files Sağanak created and the folders that leaves empty. Returns the files it couldn't delete;
    /// all of them while the engine still holds them.
    fn delete_own_files(&self, d: &Download, released: bool) -> Vec<String> {
        let mut left = Vec::new();
        let Some((paths, wanted)) = self.torrent_layout(d) else {
            return left;
        };
        let Ok(backend) = self.storage.torrent_backend(&d.storage) else {
            return left;
        };
        let dir = self.storage.local_dir(&d.storage);
        let mut folders = BTreeSet::new();
        for r in self.own_files(d, &paths, &wanted, &*backend) {
            let Some(rel) = usize::try_from(r.index)
                .ok()
                .and_then(|i| paths.get(i))
                .and_then(Option::as_ref)
            else {
                continue;
            };
            for path in [rel.clone(), part_name(rel)] {
                if !backend.exists(&path) {
                    continue;
                }
                let local = dir
                    .as_ref()
                    .map(|dir| full_path(dir, &path).to_string_lossy().into_owned());
                let deleted = released
                    && deletable(&r, backend.created(&path))
                    && match &local {
                        Some(file) => self.storage.delete(&d.storage, file).is_ok(),
                        None => backend.remove(&path).is_ok(),
                    };
                if !deleted {
                    left.push(local.unwrap_or_else(|| path.as_str().to_owned()));
                }
            }
            let mut parent = rel.as_str();
            while let Some((up, _)) = parent.rsplit_once('/') {
                folders.insert(up.to_owned());
                parent = up;
            }
        }
        // A folder comes before what is in it, so the other way round empties the inner ones first.
        for folder in folders.iter().rev() {
            let _ = backend.remove_dir_if_empty(folder);
        }
        left
    }

    /// Takes the torrent out of the engine and deletes what it may: its working data always, its files only when
    /// asked and only those Sağanak created. Returns the files it couldn't delete.
    pub(crate) async fn delete_torrent(&self, d: &Download, mode: DeleteMode) -> Vec<String> {
        let Some(hash) = d.torrent.as_ref().and_then(|t| t.hash) else {
            return Vec::new();
        };
        lock(&self.torrent.seeding).remove(&d.id);
        let key = hash.key();
        let removed = match (hash.v1, self.torrent.engine()) {
            (Some(k), Some(engine)) => {
                let removal = engine.call(|r| Command::Remove(k, r));
                matches!(tokio::time::timeout(REMOVE_WAIT, removal).await, Ok(Ok(())))
            }
            _ => true,
        };
        self.take_storage_notes();
        if let Some(k) = hash.v1 {
            self.torrent.unbind(d.id);
            if let Some(announcer) = self.torrent.announcer.get() {
                announcer.forget(k);
            }
            saganak_torrent::forget_map(&self.platform.data_dir(), &k);
        }
        let _ = std::fs::remove_dir_all(self.torrent_parts_dir(&key));
        let left = if mode == DeleteMode::Record {
            Vec::new()
        } else {
            self.delete_own_files(d, removed)
        };
        let _ = self.db.torrents().clear_receipts(d.id);
        if let Ok(Some((mut files, _))) = self.db.torrents().state(d.id) {
            files.done.clear();
            let _ = self.db.torrents().put_files(d.id, &files);
        }
        left
    }

    /// Whether a deleted torrent may come back: not while the same torrent is in the list.
    pub(crate) fn torrent_restorable(&self, d: &Download) -> bool {
        d.torrent.is_none() || !self.repo.any(|live| live.torrent.is_some() && same_torrent(live, d))
    }

    /// Forgets torrent files no longer used by any record.
    pub(crate) fn forget_torrent_files(&self, gone: &[Download]) {
        for d in gone {
            let Some(hash) = d.torrent.as_ref().and_then(|t| t.hash) else {
                continue;
            };
            let still = self.repo.any(|o| o.id != d.id && same_torrent(o, d))
                || self.repo.deleted().iter().any(|o| o.id != d.id && same_torrent(o, d));
            if !still {
                let _ = self.db.torrents().delete_blob(&hash.key());
                lock(&self.torrent.blobs).remove(&hash.key());
            }
            let _ = self.db.torrents().delete_state(d.id);
            self.torrent.forget_session(d.id);
        }
    }
}

impl crate::DownloadService {
    /// The torrents' files on disk that deleting leaves, because Sağanak neither created nor used them or another app
    /// still owns them.
    pub fn torrent_files_spared(&self, ids: &[saganak_domain::download::DownloadId]) -> Vec<String> {
        let mut spared = Vec::new();
        for d in ids.iter().filter_map(|id| self.inner.repo.get(*id)) {
            if let Some(adopt) = d.adopt.as_ref().filter(|_| d.torrent.is_none()) {
                spared.push(adopt.part.as_ref().map_or(d.file_name, |part| part.from.clone()));
                continue;
            }
            let Some((paths, wanted)) = self.inner.torrent_layout(&d) else {
                continue;
            };
            if d.adopt.is_none() && self.inner.storage.local_dir(&d.storage).is_none() {
                continue;
            }
            let Ok(backend) = self.inner.storage.torrent_backend(&d.storage) else {
                continue;
            };
            let own = self.inner.own_files(&d, &paths, &wanted, &*backend);
            let ours: BTreeSet<u32> = own.iter().map(|r| r.index).collect();
            let files = (0u32..).zip(&paths).filter(|(i, _)| !ours.contains(i));
            let working = d.adopt.iter().flat_map(|a| &a.renames);
            let working: Vec<RelPath> = working.map(|(now, _)| RelPath::from_parts(&[now.as_str()])).collect();
            spared.extend(
                files
                    .filter_map(|(_, p)| p.as_ref())
                    .chain(&working)
                    .filter(|p| backend.exists(p))
                    .map(|p| p.as_str().to_owned()),
            );
        }
        spared
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_files_with_their_creation_time_are_deletable() {
        let r = FileReceipt {
            index: 0,
            created_ms: 10_000,
        };
        assert!(deletable(&r, Some(11_500)));
        assert!(deletable(&r, Some(8_000)));
        assert!(!deletable(&r, Some(12_500)));
        assert!(!deletable(&r, None));
        let undated = FileReceipt {
            index: 0,
            created_ms: 0,
        };
        assert!(deletable(&undated, None));
    }
}
