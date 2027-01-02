//! Reading and writing a torrent's files wherever their data is now.

use std::collections::BTreeSet;
use std::fs::File;
use std::io;
use std::sync::{Arc, PoisonError, RwLockReadGuard};

use saganak_domain::torrent::{FileDone, FileReceipt, RelPath};

use super::{OpenMode, StorageNote, StorageRegistry, TorrentPlacement};
use crate::status::HashKey;

fn selection(p: &TorrentPlacement) -> RwLockReadGuard<'_, BTreeSet<u32>> {
    p.wanted.read().unwrap_or_else(PoisonError::into_inner)
}

fn is_among(p: &TorrentPlacement, wanted: &BTreeSet<u32>, file: u32) -> bool {
    p.paths.get(file as usize).is_some_and(Option::is_some) && wanted.contains(&file)
}

fn is_wanted(p: &TorrentPlacement, file: u32) -> bool {
    is_among(p, &selection(p), file)
}

fn is_finished(p: &TorrentPlacement, file: u32) -> bool {
    let files = p.files.lock().unwrap_or_else(PoisonError::into_inner);
    files.done.get(file as usize) == Some(&FileDone::Done)
}

/// The name an engine reads and writes the file under.
pub(crate) fn name_in_use(p: &TorrentPlacement, file: u32) -> Option<RelPath> {
    name(p, file, is_finished(p, file))
}

fn name(p: &TorrentPlacement, file: u32, finished: bool) -> Option<RelPath> {
    let rel = p.paths.get(file as usize).and_then(Option::as_ref)?;
    Some(if !p.part_ext || finished {
        rel.clone()
    } else if p.use_existing {
        super::current_name(rel, FileDone::NotDone, true, p.backend.as_ref())
    } else {
        super::part_name(rel)
    })
}

/// Whether the file's own place has its data, as far as the disk tells.
fn lies_in_place(p: &TorrentPlacement, file: u32) -> bool {
    let Some(name) = name_in_use(p, file) else {
        return false;
    };
    let named_as_ever = p
        .paths
        .get(file as usize)
        .is_some_and(|rel| rel.as_ref() == Some(&name));
    is_finished(p, file) || p.backend.exists(&name) && (!named_as_ever || p.own.contains(&file))
}

impl StorageRegistry {
    /// Whether a file nobody wants has its data in its own place, as one does that was deselected halfway.
    fn in_place(&self, key: &HashKey, p: &TorrentPlacement, file: u32) -> bool {
        let mut here = self.here.lock().unwrap_or_else(PoisonError::into_inner);
        *here.entry((*key, file)).or_insert_with(|| lies_in_place(p, file))
    }

    /// Whether the file's own place is where its data belongs, and not the parts folder.
    #[cfg(feature = "libtorrent")]
    fn at_home(&self, key: &HashKey, p: &TorrentPlacement, file: u32) -> bool {
        self.is_home(key, p, &selection(p), file)
    }

    fn is_home(&self, key: &HashKey, p: &TorrentPlacement, wanted: &BTreeSet<u32>, file: u32) -> bool {
        is_among(p, wanted, file) || self.in_place(key, p, file)
    }

    /// The files with something in the parts folder that belongs in their own place, when `wanted` are wanted.
    #[cfg(feature = "libtorrent")]
    fn misplaced(&self, key: &HashKey, p: &TorrentPlacement, wanted: &BTreeSet<u32>) -> Vec<u32> {
        let here = self.here.lock().unwrap_or_else(PoisonError::into_inner);
        let at_home = |file: &u32| {
            wanted.contains(file)
                || here
                    .get(&(*key, *file))
                    .copied()
                    .unwrap_or_else(|| lies_in_place(p, *file))
        };
        p.parts.kept().into_iter().filter(at_home).collect()
    }

    /// Whether the data of a file is in both places, as older versions left it when it was deselected halfway. Which
    /// bytes hold then only a check can tell.
    #[cfg(feature = "libtorrent")]
    pub(crate) fn torn(&self, key: &HashKey, p: &TorrentPlacement, wanted: &BTreeSet<u32>) -> bool {
        let there = |file| name_in_use(p, file).is_some_and(|name| p.backend.exists(&name));
        self.misplaced(key, p, wanted).into_iter().any(there)
    }

    /// Moves everything to its own place that belongs there.
    ///
    /// # Errors
    /// Something couldn't be moved.
    #[cfg(feature = "libtorrent")]
    pub(crate) fn gather(&self, key: &HashKey, p: &TorrentPlacement, wanted: &BTreeSet<u32>) -> io::Result<()> {
        let misplaced = self.misplaced(key, p, wanted);
        misplaced
            .into_iter()
            .try_for_each(|file| self.take_over_parts(*key, p, file))
    }

    /// Whether something else has the name of a file whose data is in the parts folder, if anywhere.
    #[cfg(feature = "libtorrent")]
    pub(crate) fn elsewhere(&self, key: &HashKey, p: &TorrentPlacement, file: u32) -> bool {
        let rel = p.paths.get(file as usize).and_then(Option::as_ref);
        rel.is_some_and(|rel| !self.at_home(key, p, file) && p.backend.exists(rel))
    }

    /// Changes which files are wanted. Those selected now first take over what the parts folder kept for them.
    ///
    /// # Errors
    /// Somebody else's file has the name of one, or something couldn't be moved to its place; the selection stays as
    /// it was.
    pub(crate) fn select(&self, key: &HashKey, wanted: &BTreeSet<u32>) -> io::Result<()> {
        let Some(p) = self.get(key) else {
            return Ok(());
        };
        let mut current = p.wanted.write().unwrap_or_else(PoisonError::into_inner);
        let strange = |file: &u32| {
            let name = name_in_use(&p, *file).filter(|_| !p.part_ext && !p.use_existing);
            name.is_some_and(|name| !self.in_place(key, &p, *file) && p.backend.exists(&name))
        };
        if wanted.difference(&current).any(strange) {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        for &file in wanted.difference(&current) {
            self.take_over_parts(*key, &p, file)?;
        }
        let mut here = self.here.lock().unwrap_or_else(PoisonError::into_inner);
        for &file in current.difference(wanted) {
            if let Some(rel) = p.paths.get(file as usize).and_then(Option::as_ref) {
                let backend = p.backend.as_ref();
                let done = if is_finished(&p, file) {
                    FileDone::Done
                } else {
                    FileDone::NotDone
                };
                let name = super::current_name(rel, done, p.part_ext, backend);
                here.insert((*key, file), backend.exists(&name));
            }
        }
        drop(here);
        current.clone_from(wanted);
        Ok(())
    }

    /// Whether nothing was ever kept of a file nobody wants.
    #[cfg(feature = "libtorrent")]
    pub(crate) fn nowhere(&self, key: &HashKey, p: &TorrentPlacement, file: u32) -> bool {
        !self.at_home(key, p, file) && !p.parts.has(file)
    }

    /// # Errors
    /// The file is missing, ends before the buffer is full, or reading failed.
    pub(crate) fn read_at(
        &self,
        key: &HashKey,
        p: &TorrentPlacement,
        file: u32,
        offset: u64,
        buf: &mut [u8],
    ) -> io::Result<()> {
        // Held until the end, or the data could move to its place meanwhile.
        let wanted = selection(p);
        if self.is_home(key, p, &wanted, file) {
            let handle = match self.handle(key, p, file, false) {
                // It may have got its final name just now.
                Err(e) if e.kind() == io::ErrorKind::NotFound && is_finished(p, file) => {
                    self.handle(key, p, file, false)?
                }
                other => other?,
            };
            return p.backend.read(&handle, buf, offset);
        }
        p.parts.read(file, offset, buf);
        Ok(())
    }

    /// # Errors
    /// The disk is full or gone, or writing failed.
    pub(crate) fn write_at(
        &self,
        key: &HashKey,
        p: &TorrentPlacement,
        file: u32,
        offset: u64,
        buf: &[u8],
    ) -> io::Result<()> {
        // Held until the end, or this could go to the parts folder after its data moved away.
        let wanted = selection(p);
        if self.is_home(key, p, &wanted, file) {
            let handle = self.handle(key, p, file, true)?;
            return p.backend.write(&handle, buf, offset);
        }
        p.parts.write(file, offset, buf)
    }

    /// Gives a wanted file its length, and its room when that is taken beforehand.
    ///
    /// # Errors
    /// The disk is full or gone, or the file can't be written.
    pub(crate) fn fit(&self, key: &HashKey, p: &TorrentPlacement, file: u32, length: u64) -> io::Result<()> {
        if !is_wanted(p, file) || is_finished(p, file) && self.handle(key, p, file, false)?.metadata()?.len() >= length
        {
            return Ok(());
        }
        let handle = self.handle(key, p, file, true)?;
        if handle.metadata()?.len() < length {
            if p.preallocate {
                use fs4::fs_std::FileExt as _;
                if handle.allocate(length).is_err() {
                    handle.set_len(length)?;
                }
            } else {
                handle.set_len(length)?;
            }
        }
        Ok(())
    }

    /// The file's handle: read-only once it is finished. A finished file is written again only when a check found it
    /// damaged.
    fn handle(&self, key: &HashKey, p: &TorrentPlacement, file: u32, write: bool) -> io::Result<Arc<File>> {
        let mut finished = is_finished(p, file);
        if finished && write {
            self.reopen_file(key, p, file)?;
            finished = false;
        }
        let mode = if finished { OpenMode::Read } else { OpenMode::Create };
        self.handles.get((*key, file as usize, !finished), || {
            let backend = p.backend.as_ref();
            let path = name(p, file, finished).ok_or_else(|| io::Error::other("no such file"))?;
            let created = !backend.exists(&path);
            if created && !write {
                return Err(io::ErrorKind::NotFound.into());
            }
            let opened = backend.open(&path, mode)?;
            if created {
                if !p.preallocate {
                    saganak_engine::mark_sparse(&opened);
                }
                let receipt = FileReceipt {
                    index: file,
                    created_ms: backend.created(&path).unwrap_or(0),
                };
                self.notes.push(*key, StorageNote::Created(receipt));
            }
            Ok(opened)
        })
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::storage::{HandleBudget, Parts, PathBackend};

    const KEY: HashKey = [3; 20];

    fn placement(root: &Path, wanted: &[u32]) -> TorrentPlacement {
        let path = |name| Some(RelPath::from_parts(&[name]));
        TorrentPlacement {
            backend: Arc::new(PathBackend::new(root.join("out"))),
            paths: vec![path("a.bin"), path("b.bin")],
            wanted: Arc::new(wanted.iter().copied().collect::<BTreeSet<_>>().into()),
            files: Arc::default(),
            own: BTreeSet::new(),
            parts: Parts::new(root.join("parts")),
            part_ext: true,
            use_existing: false,
            preallocate: false,
        }
    }

    fn with(placement: TorrentPlacement) -> (Arc<StorageRegistry>, Arc<TorrentPlacement>) {
        let registry = StorageRegistry::new(HandleBudget::new(8));
        registry.register(KEY, placement);
        let p = registry.get(&KEY).unwrap();
        (registry, p)
    }

    fn registered(root: &Path, wanted: &[u32]) -> (Arc<StorageRegistry>, Arc<TorrentPlacement>) {
        with(placement(root, wanted))
    }

    fn read(registry: &StorageRegistry, p: &TorrentPlacement, file: u32) -> [u8; 4] {
        let mut buf = [0; 4];
        registry.read_at(&KEY, p, file, 0, &mut buf).unwrap();
        buf
    }

    #[test]
    fn a_file_deselected_halfway_stays_where_it_is() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let (registry, p) = registered(dir.path(), &[0, 1]);
        registry.write_at(&KEY, &p, 0, 0, b"abcd").unwrap();
        registry.select(&KEY, &BTreeSet::from([1])).unwrap();
        assert_eq!(&read(&registry, &p, 0), b"abcd");
        registry.write_at(&KEY, &p, 0, 4, b"efgh").unwrap();
        assert_eq!(std::fs::read(dir.path().join("out/a.bin.part")).unwrap(), b"abcdefgh");
        assert!(!dir.path().join("parts/0").exists());
        registry.select(&KEY, &BTreeSet::from([0, 1])).unwrap();
        let mut all = [0; 8];
        registry.read_at(&KEY, &p, 0, 0, &mut all).unwrap();
        assert_eq!(&all, b"abcdefgh", "what came after it was deselected counts too");
    }

    #[cfg(feature = "libtorrent")]
    #[test]
    fn a_file_an_older_version_tore_apart_is_put_together() {
        for wanted in [[0, 1].as_slice(), &[1]] {
            let dir = saganak_tempdir::tempdir().unwrap();
            let place = dir.path().join("out/a.bin.part");
            std::fs::create_dir_all(dir.path().join("out")).unwrap();
            std::fs::write(&place, b"abcd\0\0\0\0ijkl").unwrap();
            let p = placement(dir.path(), wanted);
            p.parts.write(0, 4, b"efgh").unwrap();
            p.parts.write(1, 0, b"other").unwrap();
            let registry = StorageRegistry::new(HandleBudget::new(8));
            let wanted: BTreeSet<u32> = wanted.iter().copied().collect();
            assert!(registry.torn(&KEY, &p, &wanted));
            registry.gather(&KEY, &p, &wanted).unwrap();
            assert_eq!(std::fs::read(&place).unwrap(), b"abcdefghijkl");
            assert_eq!(std::fs::read(dir.path().join("out/b.bin.part")).unwrap(), b"other");
            assert_eq!(p.parts.kept().len(), 0);
            assert!(!registry.torn(&KEY, &p, &wanted));
        }
    }

    #[test]
    fn without_working_names_only_own_files_are_touched() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let place = dir.path().join("out/a.bin");
        std::fs::create_dir_all(dir.path().join("out")).unwrap();
        std::fs::write(&place, b"mine").unwrap();
        let plain = || TorrentPlacement {
            part_ext: false,
            ..placement(dir.path(), &[1])
        };
        let (registry, p) = with(plain());
        registry.write_at(&KEY, &p, 0, 0, b"abcd").unwrap();
        assert_eq!(&read(&registry, &p, 0), b"abcd");
        let refused = registry.select(&KEY, &BTreeSet::from([0, 1])).unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&place).unwrap(), b"mine");
        assert_eq!(&read(&registry, &p, 0), b"abcd");
        registry.unregister(&KEY);
        std::fs::remove_dir_all(dir.path().join("parts")).unwrap();

        let (registry, p) = with(TorrentPlacement {
            own: BTreeSet::from([0]),
            ..plain()
        });
        assert_eq!(
            &read(&registry, &p, 0),
            b"mine",
            "the app made it before it was deselected"
        );
        registry.select(&KEY, &BTreeSet::from([0, 1])).unwrap();
        assert_eq!(std::fs::read(&place).unwrap(), b"mine");
    }

    #[cfg(feature = "libtorrent")]
    #[test]
    fn a_name_taken_by_something_else_is_noticed() {
        let dir = saganak_tempdir::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("out")).unwrap();
        for (name, own, wanted, expected) in [
            ("nothing", false, 1, false),
            ("a.bin", false, 1, true),
            ("a.bin", false, 0, false),
            ("a.bin", true, 1, false),
        ] {
            std::fs::write(dir.path().join("out").join(name), b"mine").unwrap();
            let (registry, p) = with(TorrentPlacement {
                part_ext: false,
                own: own.then_some(0).into_iter().collect(),
                ..placement(dir.path(), &[wanted])
            });
            assert_eq!(registry.elsewhere(&KEY, &p, 0), expected, "{name} {own} {wanted}");
        }
    }

    #[test]
    fn a_file_selected_later_takes_over_what_was_kept_for_it() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let (registry, p) = registered(dir.path(), &[1]);
        registry.write_at(&KEY, &p, 0, 0, b"abcd").unwrap();
        assert!(dir.path().join("parts/0").exists());
        assert!(!dir.path().join("out/a.bin.part").exists());
        registry.select(&KEY, &BTreeSet::from([0, 1])).unwrap();
        assert_eq!(&read(&registry, &p, 0), b"abcd");
        assert!(!dir.path().join("parts/0").exists());
    }

    #[test]
    fn a_missing_file_is_not_made_by_reading_it() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let (registry, p) = registered(dir.path(), &[0, 1]);
        let read = registry.read_at(&KEY, &p, 0, 0, &mut [0; 4]);
        assert_eq!(read.unwrap_err().kind(), io::ErrorKind::NotFound);
        assert!(!dir.path().join("out/a.bin.part").exists());
    }

    #[test]
    fn kept_pieces_never_go_into_somebody_elses_file() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let out = dir.path().join("out");
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("b.bin"), b"mine").unwrap();
        let p = placement(dir.path(), &[]);
        p.parts.write(1, 0, b"abcd").unwrap();
        let registry = StorageRegistry::new(HandleBudget::new(8));
        registry.take_over_parts(KEY, &p, 1).unwrap();
        assert_eq!(std::fs::read(out.join("b.bin")).unwrap(), b"mine");
        assert_eq!(std::fs::read(out.join("b.bin.part")).unwrap(), b"abcd");
        assert!(!dir.path().join("parts/1").exists());
    }
}
