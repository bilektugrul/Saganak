//! The checks a torrent passes before it joins the list, one small step each.

use std::collections::BTreeSet;
use std::path::Path;

use saganak_domain::download::Download;
use saganak_domain::torrent::{FileReceipt, InfoHash, RelPath};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Existing {
    Listed(saganak_domain::download::DownloadId),
    Deleted(saganak_domain::download::DownloadId),
}

fn same(a: &InfoHash, b: &InfoHash) -> bool {
    (a.v1.is_some() && a.v1 == b.v1) || (a.v2.is_some() && a.v2 == b.v2)
}

/// The listed or deleted download of the same torrent.
pub fn duplicate(listed: &[Download], deleted: &[Download], hash: &InfoHash) -> Option<Existing> {
    let find = |list: &[Download]| {
        list.iter()
            .find(|d| {
                d.torrent
                    .as_ref()
                    .and_then(|t| t.hash.as_ref())
                    .is_some_and(|h| same(h, hash))
            })
            .map(|d| d.id)
    };
    find(listed)
        .map(Existing::Listed)
        .or_else(|| find(deleted).map(Existing::Deleted))
}

/// The first path another listed torrent in the same folder uses or will use, selected or not.
pub fn claimed(listed: &[Download], dir: &str, paths: &[Option<RelPath>]) -> Option<String> {
    let roots: Vec<&str> = paths.iter().flatten().filter_map(|p| p.parts().next()).collect();
    listed
        .iter()
        .filter(|d| {
            d.torrent.as_ref().is_some_and(|t| {
                let later = [t.move_to.as_ref(), t.moving.as_ref().map(|m| &m.to)];
                let mut places = later.into_iter().flatten().chain([&d.storage]);
                places.any(|p| p.dir_ref.as_deref() == Some(dir))
            })
        })
        .find_map(|d| {
            roots
                .iter()
                .find(|r| d.file_name.eq_ignore_ascii_case(r))
                .map(|r| (*r).to_owned())
        })
}

/// Room for the selected files plus what other running torrents still need.
pub const fn space_needed(selected: u64, running_left: u64) -> u64 {
    selected.saturating_add(running_left)
}

/// Selected files that already exist in the folder: up to ten names, and how many in all.
pub fn existing_files(
    paths: &[Option<RelPath>],
    wanted: &dyn Fn(usize) -> bool,
    exists: &dyn Fn(&RelPath) -> bool,
) -> (Vec<String>, usize) {
    let mut found = Vec::new();
    let mut total = 0;
    for (i, path) in paths.iter().enumerate() {
        let Some(path) = path.as_ref().filter(|_| wanted(i)) else {
            continue;
        };
        if exists(path) {
            total += 1;
            if found.len() < 10 {
                found.push(path.as_str().to_owned());
            }
        }
    }
    (found, total)
}

/// Selected files on disk that Sağanak didn't create: they are in the way unless the user accepts them.
pub fn foreign_files(
    paths: &[Option<RelPath>],
    wanted: &BTreeSet<u32>,
    receipts: &[FileReceipt],
    exists: &dyn Fn(&RelPath) -> bool,
    use_existing: bool,
) -> Vec<u32> {
    if use_existing {
        return Vec::new();
    }
    wanted
        .iter()
        .filter(|i| !receipts.iter().any(|r| r.index == **i))
        .filter(|i| {
            usize::try_from(**i)
                .ok()
                .and_then(|i| paths.get(i))
                .and_then(Option::as_ref)
                .is_some_and(exists)
        })
        .copied()
        .collect()
}

pub fn writable(dir: &Path) -> bool {
    let probe = dir.join(".saganak-write-test");
    let ok = std::fs::write(&probe, b"").is_ok();
    let _ = std::fs::remove_file(probe);
    ok
}

#[cfg(test)]
mod tests {
    use saganak_domain::torrent::TorrentSpec;

    use super::*;

    fn torrent(id: i64, v1: u8, dir: &str, name: &str) -> Download {
        let mut d = Download::new("magnet:?", name, 0);
        d.id = saganak_domain::download::DownloadId(id);
        d.storage.dir_ref = Some(dir.into());
        d.torrent = Some(TorrentSpec {
            hash: Some(InfoHash::v1([v1; 20])),
            ..TorrentSpec::default()
        });
        d
    }

    #[test]
    fn duplicates_and_claims_are_found() {
        let listed = [torrent(1, 1, "D:/x", "Pack")];
        let deleted = [torrent(2, 2, "D:/x", "Old")];
        assert_eq!(
            duplicate(&listed, &deleted, &InfoHash::v1([1; 20])),
            Some(Existing::Listed(listed[0].id))
        );
        assert_eq!(
            duplicate(&listed, &deleted, &InfoHash::v1([2; 20])),
            Some(Existing::Deleted(deleted[0].id))
        );
        assert_eq!(duplicate(&listed, &deleted, &InfoHash::v1([3; 20])), None);
        let paths = [Some(RelPath::from_parts(&["pack", "a.bin"]))];
        assert_eq!(claimed(&listed, "D:/x", &paths).as_deref(), Some("pack"));
        assert_eq!(claimed(&listed, "D:/y", &paths), None);
        assert_eq!(space_needed(5, 7), 12);
    }

    #[test]
    fn only_unreceipted_selected_files_are_foreign() {
        let paths = [
            Some(RelPath::from_parts(&["P", "a"])),
            Some(RelPath::from_parts(&["P", "b"])),
            None,
            Some(RelPath::from_parts(&["P", "c"])),
        ];
        let wanted: BTreeSet<u32> = [0, 1, 2, 3].into();
        let receipts = [FileReceipt {
            index: 1,
            created_ms: 5,
        }];
        let on_disk = |p: &RelPath| p.as_str() != "P/c";
        assert_eq!(foreign_files(&paths, &wanted, &receipts, &on_disk, false), vec![0]);
        assert_eq!(
            foreign_files(&paths, &[3].into(), &receipts, &on_disk, false),
            Vec::<u32>::new()
        );
        assert_eq!(foreign_files(&paths, &wanted, &[], &on_disk, false), vec![0, 1]);
        assert_eq!(foreign_files(&paths, &wanted, &[], &on_disk, true).len(), 0);
    }

    #[test]
    fn existing_files_are_listed() {
        let dir = saganak_tempdir::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("Pack")).unwrap();
        std::fs::write(dir.path().join("Pack/a.bin"), b"x").unwrap();
        let paths = [
            Some(RelPath::from_parts(&["Pack", "a.bin"])),
            Some(RelPath::from_parts(&["Pack", "b.bin"])),
        ];
        let exists = |p: &RelPath| dir.path().join(p.as_str()).exists();
        assert_eq!(
            existing_files(&paths, &|_| true, &exists),
            (vec!["Pack/a.bin".into()], 1)
        );
        assert_eq!(existing_files(&paths, &|i| i == 1, &exists).1, 0);
        assert!(writable(dir.path()));
    }
}
