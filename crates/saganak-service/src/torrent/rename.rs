//! Renaming a torrent's files and folders, on disk and in the app's records.

use std::collections::BTreeSet;
use std::io;
use std::sync::Arc;

use saganak_domain::download::DownloadId;
use saganak_domain::log::{LogCategory, LogLevel};
use saganak_domain::torrent::names::{NameRules, check_component};
use saganak_domain::torrent::{RelPath, Renaming, TorrentFiles, TorrentMeta, TorrentSpec, layout};
use saganak_torrent::storage::{FileBackend, part_name};

use super::api::TorrentCallError;
use super::checks::claimed;
use super::hold::Hold;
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

/// Everything a rename changes on the disk.
struct OnDisk {
    files: Vec<(RelPath, RelPath)>,
    /// The path before and the new name, when a folder gets another one.
    folder: Option<(String, String)>,
    before: BTreeSet<String>,
    after: BTreeSet<String>,
}

impl OnDisk {
    fn back(&self) -> Self {
        let folder = self.folder.as_ref().map(|(path, name)| match path.rsplit_once('/') {
            Some((up, old)) => (format!("{up}/{name}"), old.to_owned()),
            None => (name.clone(), path.clone()),
        });
        Self {
            files: self.files.iter().map(|(from, to)| (to.clone(), from.clone())).collect(),
            folder,
            before: self.after.clone(),
            after: self.before.clone(),
        }
    }

    fn any_file(&self, backend: &dyn FileBackend) -> bool {
        self.files.iter().any(|(a, b)| backend.exists(a) || backend.exists(b))
    }

    fn run(&self, backend: &dyn FileBackend) -> Result<(), TorrentCallError> {
        if let Some((_, taken)) = self
            .files
            .iter()
            .find(|(from, to)| !same_but_for_case(from, to) && backend.exists(from) && backend.exists(to))
        {
            return Err(TorrentCallError::Taken(taken.as_str().to_owned()));
        }
        let failed = |e: io::Error| TorrentCallError::Disk(e.to_string());
        match &self.folder {
            // Such folders can't move files between them, but take another name whole.
            Some((path, name)) if backend.local_root().is_none() => {
                if self.files.iter().any(|(from, _)| backend.exists(from)) {
                    backend.rename_dir(path, name).map_err(failed)?;
                }
            }
            _ => rename_files(backend, &self.files).map_err(failed)?,
        }
        for gone in self
            .before
            .difference(&self.after)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
        {
            let _ = backend.remove_dir_if_empty(gone);
        }
        Ok(())
    }
}

struct Plan {
    renaming: Renaming,
    meta: TorrentMeta,
    spec: TorrentSpec,
    names: layout::Names,
    root: Option<RelPath>,
    backend: Arc<dyn FileBackend>,
    disk: OnDisk,
}

impl Inner {
    /// `None` when nothing changes.
    fn plan_rename(&self, id: DownloadId, path: Option<&str>, name: &str) -> Result<Option<Plan>, TorrentCallError> {
        let name = name.trim();
        check_component(name, &NameRules::for_this_system()).map_err(|_| TorrentCallError::BadName)?;
        let parts = self.torrent_parts(id)?;
        let files = self.stored_files(id);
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
            ..parts.spec
        };
        let after = layout::paths(&parts.meta, &spec, &names.renamed);
        if after == before {
            return Ok(None);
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
        let is_file = before.iter().flatten().any(|p| p.as_str() == path);
        Ok(Some(Plan {
            disk: OnDisk {
                files: changes(&before, &after),
                folder: (!is_file).then(|| (path.clone(), name.to_owned())),
                before: folders(&before),
                after: folders(&after),
            },
            renaming: Renaming {
                path,
                name: name.to_owned(),
            },
            meta: parts.meta,
            spec,
            names,
            root: new_root,
            backend,
        }))
    }

    async fn rename_in_torrent(
        self: &Arc<Self>,
        id: DownloadId,
        path: Option<&str>,
        name: &str,
    ) -> Result<(), TorrentCallError> {
        if self.repo.with(id, |d| d.adopt.is_some()) == Some(true) {
            return Err(TorrentCallError::Borrowed);
        }
        let Some(plan) = self.plan_rename(id, path, name)? else {
            return Ok(());
        };
        let (d, hold) = self.take_out(id).await?;
        self.note_renaming(id, Some(plan.renaming.clone()));
        let renamed = self.carry_out(id, plan).await;
        self.note_renaming(id, None);
        hold.put_back(d.status);
        renamed
    }

    fn note_renaming(&self, id: DownloadId, renaming: Option<Renaming>) {
        self.repo.update(id, |d| {
            if let Some(t) = d.torrent.as_mut() {
                t.renaming = renaming;
            }
        });
    }

    async fn carry_out(self: &Arc<Self>, id: DownloadId, plan: Plan) -> Result<(), TorrentCallError> {
        let (backend, disk) = (Arc::clone(&plan.backend), plan.disk);
        let inner = Arc::clone(self);
        let renamed = plan.names.renamed.clone();
        let work = tokio::task::spawn_blocking(move || {
            disk.run(&*backend)?;
            let files = TorrentFiles {
                renamed,
                ..inner.stored_files(id)
            };
            if let Err(e) = inner.db.torrents().put_files(id, &files) {
                let _ = disk.back().run(&*backend);
                return Err(TorrentCallError::Disk(e.to_string()));
            }
            Ok(files)
        });
        let files = work
            .await
            .unwrap_or_else(|e| Err(TorrentCallError::Disk(e.to_string())))?;
        let Some(d) = self.repo.get(id) else { return Ok(()) };
        let place = self.content_ref(&d, &plan.meta, &plan.spec, &files);
        self.repo.update(id, |d| {
            if let Some(root) = &plan.root {
                root.as_str().clone_into(&mut d.file_name);
            }
            if d.file_ref.is_some() {
                d.file_ref = place;
            }
            if let Some(t) = d.torrent.as_mut() {
                t.root_name = plan.names.root_name;
                t.renaming = None;
            }
        });
        self.log.say(
            LogLevel::Info,
            LogCategory::Storage,
            self.repo.get(id).as_ref(),
            "log_torrent_renamed",
            &[&plan.renaming.path, &plan.renaming.name],
            None,
        );
        Ok(())
    }

    /// Goes on with the renames the app's end interrupted, before anything else touches those torrents.
    pub(crate) fn go_on_renaming(self: &Arc<Self>) {
        for id in self
            .repo
            .ids_where(|d| d.torrent.as_ref().is_some_and(|t| t.renaming.is_some()))
        {
            let Some(hold) = Hold::new(self, id) else { continue };
            let inner = Arc::clone(self);
            tokio::spawn(async move {
                inner.finish_renaming(id).await;
                if let Some(status) = inner.repo.with(id, |d| d.status) {
                    hold.put_back(status);
                }
            });
        }
    }

    async fn finish_renaming(self: &Arc<Self>, id: DownloadId) {
        let renaming = self.repo.with(id, |d| d.torrent.as_ref()?.renaming.clone());
        let Some(Some(Renaming { path, name })) = renaming else {
            return;
        };
        // Without a plan the new name is noted already.
        if let Ok(Some(plan)) = self.plan_rename(id, Some(&path), &name) {
            if !plan.disk.any_file(&*plan.backend) {
                // The disk may be missing; the next start tries again.
                return;
            }
            let _ = self.carry_out(id, plan).await;
        }
        self.note_renaming(id, None);
    }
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
    fn a_rename_can_be_taken_back_and_repeated() {
        let dir = saganak_tempdir::tempdir().unwrap();
        for name in ["p/q/a", "p/q/b.part"] {
            std::fs::create_dir_all(dir.path().join("p/q")).unwrap();
            std::fs::write(dir.path().join(name), name).unwrap();
        }
        let backend = PathBackend::new(dir.path());
        let paths = |folder: &str| [Some(rel(&format!("p/{folder}/a"))), Some(rel(&format!("p/{folder}/b")))];
        let disk = OnDisk {
            files: changes(&paths("q"), &paths("r")),
            folder: Some(("p/q".into(), "r".into())),
            before: folders(&paths("q")),
            after: folders(&paths("r")),
        };
        std::fs::create_dir_all(dir.path().join("p/r")).unwrap();
        std::fs::rename(dir.path().join("p/q/a"), dir.path().join("p/r/a")).unwrap();
        disk.run(&backend).unwrap();
        disk.run(&backend).unwrap();
        assert!(backend.exists(&rel("p/r/a")) && backend.exists(&rel("p/r/b.part")));
        assert!(!dir.path().join("p/q").exists());

        let back = disk.back();
        assert_eq!(back.folder, Some(("p/r".to_owned(), "q".to_owned())));
        back.run(&backend).unwrap();
        assert!(backend.exists(&rel("p/q/a")) && backend.exists(&rel("p/q/b.part")));
        assert!(!dir.path().join("p/r").exists());
    }

    #[test]
    fn folders_come_with_their_parents() {
        let paths = [Some(rel("p/a/x")), None, Some(rel("p/y")), Some(rel("z"))];
        assert_eq!(folders(&paths), BTreeSet::from(["p".to_owned(), "p/a".to_owned()]));
    }
}
