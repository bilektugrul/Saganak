//! Making an imported torrent's files Sağanak's own when it first starts. Until then nothing here changes them.

use std::collections::HashMap;
use std::sync::Arc;

use saganak_domain::download::{Download, DownloadId, Status, StorageTarget};
use saganak_domain::import::Adopt;
use saganak_domain::torrent::names::{self, NameRules};
use saganak_domain::torrent::{RelPath, TorrentMeta, WaitReason, layout};
use saganak_net::DownloadError;
use saganak_torrent::sample::sample;
use saganak_torrent::storage::{FileBackend, part_name};

use super::TorrentCallError;
use super::checks::claimed;
use super::run::wanted_files;
use crate::DownloadService;
use crate::service::{Inner, lock};

/// Where libtorrent's apps keep the files that weren't selected.
const UNWANTED: &str = ".unwanted";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Takeover {
    Done,
    Waits(WaitReason),
    /// It was paused or deleted meanwhile.
    Stopped,
}

fn rel(path: &str) -> RelPath {
    RelPath::from_parts(&[path])
}

/// Each file's path as it is on the disk now: still the other app's name, or the one it gets here.
fn names_now(
    paths: &[Option<RelPath>],
    renames: &[(String, String)],
    backend: &dyn FileBackend,
) -> Vec<Option<RelPath>> {
    let before: HashMap<&str, &str> = renames
        .iter()
        .map(|(now, then)| (then.as_str(), now.as_str()))
        .collect();
    let on_disk = |path: &RelPath| {
        let part = part_name(path);
        let old = [path, &part].map(|p| before.get(p.as_str()).map(|now| rel(now)));
        let mut names = old.into_iter().flatten().chain([path.clone(), part]);
        names.find(|p| backend.exists(p)).unwrap_or_else(|| path.clone())
    };
    paths.iter().map(|p| p.as_ref().map(on_disk)).collect()
}

/// Gives the files their new names. Nothing changes when one of those is taken; what an earlier try did is skipped.
fn rename_all(backend: &dyn FileBackend, renames: &[(String, String)]) -> Result<(), DownloadError> {
    let pairs: Vec<(RelPath, RelPath)> = renames.iter().map(|(now, then)| (rel(now), rel(then))).collect();
    let left: Vec<&(RelPath, RelPath)> = pairs.iter().filter(|(now, _)| backend.exists(now)).collect();
    if let Some((_, taken)) = left.iter().find(|(_, then)| backend.exists(then)) {
        return Err(refused("import_name_taken", taken));
    }
    for (now, then) in left {
        backend
            .rename(now, then)
            .map_err(|e| DownloadError::Storage(format!("{}: {e}", now.as_str())))?;
        if let Some(folder) = now.parent().filter(|f| f.rsplit('/').next() == Some(UNWANTED)) {
            let _ = backend.remove_dir_if_empty(folder);
        }
    }
    Ok(())
}

fn refused(key: &str, path: &RelPath) -> DownloadError {
    DownloadError::Storage(saganak_i18n::texts().get(key, &[&path.as_str()]))
}

impl DownloadService {
    /// Notes that the app imported torrents came from has let go of their files, as the user says.
    pub fn release_imported(&self, ids: &[DownloadId]) {
        for id in ids {
            self.inner.repo.update(*id, |d| {
                if let Some(adopt) = d.adopt.as_mut() {
                    adopt.released = true;
                }
            });
        }
    }

    /// Says where an imported torrent's files are when the ones that were found aren't its own, and starts it. Nothing
    /// is moved.
    pub fn point_import(&self, id: DownloadId, to: &StorageTarget) -> Result<(), TorrentCallError> {
        let inner = &self.inner;
        let d = inner.repo.get(id).ok_or(TorrentCallError::NotTorrent)?;
        if d.adopt.is_none() || d.torrent.is_none() {
            return Err(TorrentCallError::NotTorrent);
        }
        if d.status.is_running() {
            return Err(TorrentCallError::Busy);
        }
        let (to, _) = inner.torrent_dir(to);
        let paths = inner.torrent_layout(&d).ok_or(TorrentCallError::NoMetadata)?.0;
        let others: Vec<Download> = inner.repo.all().into_iter().filter(|d| d.id != id).collect();
        if let Some(taken) = to.dir_ref.as_deref().and_then(|dir| claimed(&others, dir, &paths)) {
            return Err(TorrentCallError::Taken(taken));
        }
        inner.repo.update(id, |d| {
            d.storage = to;
            if let Some(t) = d.torrent.as_mut() {
                t.wait = None;
                t.use_existing = false;
            }
            if let Some(adopt) = d.adopt.as_mut() {
                adopt.accepted = false;
            }
        });
        self.resume(&[id]);
        Ok(())
    }
}

impl Inner {
    /// Whether the other app may still write to the files it was imported with.
    fn still_used(&self, adopt: &Adopt) -> bool {
        if adopt.app.is_out_of_sight() {
            !adopt.released
        } else {
            self.platform.running(adopt.app.programs())
        }
    }

    /// Takes over an imported torrent's files unless that is done already. `None` when it can't start yet or was
    /// stopped meanwhile.
    pub(super) async fn adopted(
        self: &Arc<Self>,
        d: Download,
        meta: &TorrentMeta,
        bytes: &Arc<Vec<u8>>,
    ) -> Result<Option<Download>, DownloadError> {
        let d = self.with_details(d, meta)?;
        if d.adopt.is_none() {
            return Ok(Some(d));
        }
        match self.take_over_torrent(d.id, meta, bytes, false).await? {
            Takeover::Done => Ok(self.repo.get(d.id)),
            Takeover::Stopped => Ok(None),
            Takeover::Waits(reason) => {
                self.wait_torrent(&d, reason);
                Ok(None)
            }
        }
    }

    /// An imported magnet link's record says what is in the torrent once that is known.
    fn with_details(&self, d: Download, meta: &TorrentMeta) -> Result<Download, DownloadError> {
        let Some(mut spec) = d.torrent.clone().filter(|t| t.pieces == 0) else {
            return Ok(d);
        };
        names::check(&meta.files, &NameRules::for_this_system())
            .map_err(|problem| DownloadError::Torrent(format!("unsafe file name: {}", problem.path)))?;
        spec.name.clone_from(&meta.name);
        spec.private = meta.private;
        spec.piece_length = meta.piece_length;
        spec.pieces = meta.pieces;
        spec.files = u32::try_from(meta.files.len()).unwrap_or(u32::MAX);
        let files = self.stored_files(d.id);
        let name = layout::content_root(meta, &spec, &files.renamed);
        let total = wanted_files(meta, &files.priorities)
            .iter()
            .filter_map(|i| meta.files.get(*i as usize))
            .map(|f| f.size)
            .sum();
        let changed = self.repo.update(d.id, |d| {
            d.file_name = name.map_or_else(|| meta.name.clone(), |n| n.as_str().to_owned());
            d.total_bytes = Some(total);
            d.torrent = Some(spec);
        });
        Ok(changed.unwrap_or(d))
    }

    /// `sharing` a finished torrent only reads its files, so the other app may stay open unless some get new names.
    pub(super) async fn take_over_torrent(
        self: &Arc<Self>,
        id: DownloadId,
        meta: &TorrentMeta,
        bytes: &Arc<Vec<u8>>,
        sharing: bool,
    ) -> Result<Takeover, DownloadError> {
        let (inner, meta, bytes) = (Arc::clone(self), meta.clone(), Arc::clone(bytes));
        tokio::task::spawn_blocking(move || inner.take_over_now(id, &meta, &bytes, sharing))
            .await
            .map_err(|e| DownloadError::Storage(e.to_string()))?
    }

    /// Every step can be repeated, so a start that was cut short goes on with the next one.
    fn take_over_now(
        &self,
        id: DownloadId,
        meta: &TorrentMeta,
        bytes: &[u8],
        sharing: bool,
    ) -> Result<Takeover, DownloadError> {
        let _one = lock(&self.torrent.adopting);
        let Some(d) = self.repo.get(id) else {
            return Ok(Takeover::Stopped);
        };
        let Some(adopt) = d.adopt.as_deref() else {
            return Ok(Takeover::Done);
        };
        if (!sharing || !adopt.renames.is_empty()) && self.still_used(adopt) {
            return Ok(Takeover::Waits(WaitReason::OtherAppOpen));
        }
        let spec = d.torrent.clone().unwrap_or_default();
        let paths = layout::paths(meta, &spec, &self.stored_files(id).renamed);
        let backend = self
            .storage
            .torrent_backend(&d.storage)
            .map_err(|e| DownloadError::Storage(e.to_string()))?;
        let now = names_now(&paths, &adopt.renames, &*backend);
        for (path, file) in now.iter().zip(&meta.files) {
            let Some(path) = path.as_ref().filter(|p| backend.exists(p)) else {
                continue;
            };
            if backend.len_and_modified(path).is_ok_and(|(len, _)| len > file.size) {
                return Err(refused("import_file_larger", path));
            }
        }
        if adopt.accepted {
            // What the other app said is there doesn't count for these files: all of them are checked.
            if let Some(hash) = spec.hash {
                let _ = std::fs::remove_file(self.session_map(&hash.key()));
            }
        } else {
            let have = spec.hash.and_then(|h| std::fs::read(self.session_map(&h.key())).ok());
            let compared = sample(bytes, meta, &now, have.as_deref(), &*backend)
                .map_err(|e| DownloadError::Torrent(e.to_string()))?;
            if !compared.fits(have.is_some()) {
                return Ok(Takeover::Waits(WaitReason::ForeignFiles));
            }
        }
        let goes_on = |s: Status| s.is_running() || (sharing && s.is_seeding());
        if !self.repo.with(id, |d| goes_on(d.status)).unwrap_or(false) {
            return Ok(Takeover::Stopped);
        }
        rename_all(&*backend, &adopt.renames)?;
        self.repo.update(id, |d| d.adopt = None);
        Ok(Takeover::Done)
    }

    /// Where the engine keeps which pieces of a torrent are here.
    pub(crate) fn session_map(&self, hex: &str) -> std::path::PathBuf {
        let session = self.platform.data_dir().join("torrent").join("session");
        session.join(format!("{hex}.bitv"))
    }
}
