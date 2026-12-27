//! Renaming a torrent's files and folders, on disk and in the app's records.

use std::collections::BTreeSet;
use std::io;
use std::sync::Arc;

use saganak_domain::download::DownloadId;
use saganak_domain::log::{LogCategory, LogLevel};
use saganak_domain::torrent::names::{NameRules, check_component};
use saganak_domain::torrent::{RelPath, TorrentSpec, layout};
use saganak_torrent::storage::{FileBackend, part_name};

use super::api::TorrentCallError;
use super::checks::claimed;
use crate::service::{DownloadService, Inner};

/// Every folder the paths are in, the inner ones last.
pub(super) fn folders(paths: &[Option<RelPath>]) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for path in paths.iter().flatten() {
        let mut at = path.as_str();
        while let Some((up, _)) = at.rsplit_once('/') {
            if !out.insert(up.to_owned()) {
                break;
            }
            at = up;
        }
    }
    out
}

/// The files that get another name, under the name they have now: finished or not.
fn changes(before: &[Option<RelPath>], after: &[Option<RelPath>]) -> Vec<(RelPath, RelPath)> {
    let pairs = before
        .iter()
        .zip(after)
        .filter_map(|(a, b)| Some((a.as_ref()?, b.as_ref()?)));
    pairs
        .filter(|(a, b)| a != b)
        .flat_map(|(a, b)| [(a.clone(), b.clone()), (part_name(a), part_name(b))])
        .collect()
}

fn same_but_for_case(a: &RelPath, b: &RelPath) -> bool {
    a.as_str().to_lowercase() == b.as_str().to_lowercase()
}

/// A name that differs only in upper and lower case is there already where those are the same.
fn rename_one(backend: &dyn FileBackend, from: &RelPath, to: &RelPath) -> io::Result<()> {
    if !same_but_for_case(from, to) || !backend.exists(to) {
        return backend.rename(from, to);
    }
    let between = RelPath::from_parts(&[format!("{}.renaming", from.as_str())]);
    backend.rename(from, &between)?;
    backend.rename(&between, to).inspect_err(|_| {
        let _ = backend.rename(&between, from);
    })
}

/// Renames all files or none.
fn rename_files(backend: &dyn FileBackend, list: &[(RelPath, RelPath)]) -> io::Result<()> {
    let mut done: Vec<&(RelPath, RelPath)> = Vec::new();
    for pair in list.iter().filter(|(from, _)| backend.exists(from)) {
        if let Err(e) = rename_one(backend, &pair.0, &pair.1) {
            for (from, to) in done.into_iter().rev() {
                let _ = rename_one(backend, to, from);
            }
            return Err(e);
        }
        done.push(pair);
    }
    Ok(())
}

/// The folder that gets another name, when a folder does: its path before and its new name.
fn renamed_folder(before: &[Option<RelPath>], path: &str, name: &str) -> Option<(String, String)> {
    let is_file = before.iter().flatten().any(|p| p.as_str() == path);
    (!is_file).then(|| (path.to_owned(), name.to_owned()))
}

impl Inner {
    async fn rename_in_torrent(
        self: &Arc<Self>,
        id: DownloadId,
        path: Option<&str>,
        name: &str,
    ) -> Result<(), TorrentCallError> {
        let name = name.trim();
        check_component(name, &NameRules::for_this_system()).map_err(|_| TorrentCallError::BadName)?;
        let parts = self.torrent_parts(id)?;
        let mut files = self.stored_files(id);
        let before = layout::paths(&parts.meta, &parts.spec, &files.renamed);
        let root = layout::content_root(&parts.meta, &parts.spec, &files.renamed);
        let path = path
            .map(str::to_owned)
            .or_else(|| root.as_ref().map(|r| r.as_str().to_owned()));
        let path = path.ok_or(TorrentCallError::NoFolder)?;
        let names =
            layout::rename(&parts.meta, &parts.spec, &files.renamed, &path, name).ok_or(TorrentCallError::BadName)?;
        let spec = TorrentSpec {
            root_name: names.root_name.clone(),
            ..parts.spec.clone()
        };
        let after = layout::paths(&parts.meta, &spec, &names.renamed);
        if after == before {
            return Ok(());
        }
        if let Some(taken) = layout::clash(&after) {
            return Err(TorrentCallError::Taken(taken.as_str().to_owned()));
        }
        let new_root = layout::content_root(&parts.meta, &spec, &names.renamed);
        if new_root != root
            && let Some(dir) = parts.d.storage.dir_ref.as_deref()
        {
            let others: Vec<_> = self.repo.all().into_iter().filter(|d| d.id != id).collect();
            if let Some(taken) = claimed(&others, dir, &after) {
                return Err(TorrentCallError::Taken(taken));
            }
        }
        let backend = self
            .storage
            .torrent_backend(&parts.d.storage)
            .map_err(|e| TorrentCallError::Disk(e.to_string()))?;
        let list = changes(&before, &after);
        let folder = renamed_folder(&before, &path, name);
        let (d, hold) = self.take_out(id).await?;
        let renamed = tokio::task::spawn_blocking(move || {
            on_disk(&*backend, &list, folder.as_ref(), &folders(&before), &folders(&after))
        });
        let renamed = renamed
            .await
            .unwrap_or_else(|e| Err(TorrentCallError::Disk(e.to_string())));
        if renamed.is_ok() {
            files = self.stored_files(id);
            files.renamed = names.renamed;
            let _ = self.db.torrents().put_files(id, &files);
            let place = self.content_ref(&d, &parts.meta, &spec, &files);
            self.repo.update(id, |d| {
                if let Some(root) = &new_root {
                    root.as_str().clone_into(&mut d.file_name);
                }
                if d.file_ref.is_some() {
                    d.file_ref = place;
                }
                if let Some(t) = d.torrent.as_mut() {
                    t.root_name = names.root_name;
                }
            });
            let now = self.repo.get(id);
            self.log.say(
                LogLevel::Info,
                LogCategory::Storage,
                now.as_ref(),
                "log_torrent_renamed",
                &[&path, &name],
                None,
            );
        }
        hold.put_back(d.status);
        renamed
    }
}

fn on_disk(
    backend: &dyn FileBackend,
    list: &[(RelPath, RelPath)],
    folder: Option<&(String, String)>,
    before: &BTreeSet<String>,
    after: &BTreeSet<String>,
) -> Result<(), TorrentCallError> {
    if let Some((_, taken)) = list
        .iter()
        .find(|(from, to)| !same_but_for_case(from, to) && backend.exists(from) && backend.exists(to))
    {
        return Err(TorrentCallError::Taken(taken.as_str().to_owned()));
    }
    let failed = |e: io::Error| TorrentCallError::Disk(e.to_string());
    match folder {
        // Such folders can't move files between them, but take another name whole.
        Some((path, name)) if backend.local_root().is_none() => {
            if list.iter().any(|(from, _)| backend.exists(from)) {
                backend.rename_dir(path, name).map_err(failed)?;
            }
        }
        _ => rename_files(backend, list).map_err(failed)?,
    }
    for gone in before.difference(after).collect::<Vec<_>>().into_iter().rev() {
        let _ = backend.remove_dir_if_empty(gone);
    }
    Ok(())
}

impl DownloadService {
    /// Gives a torrent's file or folder another name; `path` is where [`Self::torrent_files`] shows it, `None` the
    /// torrent's own folder or file.
    ///
    /// # Errors
    /// The name can't be used or is taken, the files are being checked or moved, or the disk refused; nothing changed
    /// then.
    pub async fn rename_in_torrent(
        &self,
        id: DownloadId,
        path: Option<&str>,
        name: &str,
    ) -> Result<(), TorrentCallError> {
        self.inner.rename_in_torrent(id, path, name).await
    }
}

#[cfg(test)]
mod tests {
    use saganak_torrent::storage::PathBackend;

    use super::*;

    fn rel(path: &str) -> RelPath {
        RelPath::from_parts(&[path])
    }

    #[test]
    fn a_failed_rename_leaves_every_name_as_it_was() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let write = |name: &str| {
            let path = dir.path().join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, name).unwrap();
        };
        write("p/a");
        write("p/b.part");
        write("q/b.part");
        let backend = PathBackend::new(dir.path());
        let list = [
            (rel("p/a"), rel("q/a")),
            (rel("p/b"), rel("q/b")),
            (rel("p/b.part"), rel("q/b.part")),
        ];
        assert!(rename_files(&backend, &list).is_err());
        assert!(backend.exists(&rel("p/a")) && backend.exists(&rel("p/b.part")));
        std::fs::remove_file(dir.path().join("q/b.part")).unwrap();
        rename_files(&backend, &list).unwrap();
        assert!(backend.exists(&rel("q/a")) && backend.exists(&rel("q/b.part")));
        rename_files(&backend, &[(rel("q/a"), rel("q/A"))]).unwrap();
        let names: Vec<String> = std::fs::read_dir(dir.path().join("q"))
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        assert!(names.contains(&"A".to_owned()), "{names:?}");
    }

    #[test]
    fn folders_come_with_their_parents() {
        let paths = [Some(rel("p/a/x")), None, Some(rel("p/y")), Some(rel("z"))];
        assert_eq!(folders(&paths), BTreeSet::from(["p".to_owned(), "p/a".to_owned()]));
    }
}
