//! Making a torrent's paths fit the length other programs on Windows can open.

use std::collections::BTreeMap;

use saganak_domain::torrent::{ContentLayout, TorrentMeta, TorrentSpec, layout};

/// The longest full path most Windows programs take.
pub const MAX_PATH: usize = 260;
/// A folder name isn't cut below this.
const SHORTEST_NAME: usize = 8;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Shorter {
    Folder(String),
    NoFolder,
}

/// The length of the longest full path under `base`.
pub fn longest(meta: &TorrentMeta, spec: &TorrentSpec, renamed: &BTreeMap<u32, String>, base: &str) -> usize {
    let base = base.trim_end_matches(['/', '\\']).chars().count() + 1;
    layout::paths(meta, spec, renamed)
        .iter()
        .flatten()
        .map(|p| base + p.as_str().chars().count())
        .max()
        .unwrap_or(0)
}

/// The smallest change that makes every path fit: a shorter folder name, or no folder at all.
pub fn shorter(
    meta: &TorrentMeta,
    spec: &TorrentSpec,
    renamed: &BTreeMap<u32, String>,
    base: &str,
    max: usize,
) -> Option<Shorter> {
    let excess = longest(meta, spec, renamed, base).checked_sub(max).filter(|n| *n > 0)?;
    let without = TorrentSpec {
        layout: ContentLayout::NoSubfolder,
        ..spec.clone()
    };
    let unfoldered = longest(meta, &without, renamed, base);
    if unfoldered == longest(meta, spec, renamed, base) {
        return None;
    }
    let folder = layout::content_root(meta, spec, renamed)?;
    let keep = folder.as_str().chars().count().saturating_sub(excess);
    let cut: String = folder.as_str().chars().take(keep).collect();
    let cut = cut.trim_end_matches(['.', ' ']);
    if cut.chars().count() >= SHORTEST_NAME {
        return Some(Shorter::Folder(cut.to_owned()));
    }
    (unfoldered <= max).then_some(Shorter::NoFolder)
}

#[cfg(test)]
mod tests {
    use saganak_domain::torrent::{InfoHash, RelPath, TorrentFile};

    use super::*;

    fn meta(name: &str, files: &[String]) -> TorrentMeta {
        TorrentMeta {
            hash: InfoHash::v1([1; 20]),
            name: name.into(),
            total: 0,
            piece_length: 16_384,
            pieces: 1,
            private: false,
            files: files
                .iter()
                .map(|p| TorrentFile {
                    path: RelPath::from_parts(&[p.as_str()]),
                    size: 1,
                    offset: 0,
                    padding: false,
                    attr: None,
                })
                .collect(),
            trackers: Vec::new(),
            web_seeds: Vec::new(),
            comment: None,
            created_by: None,
            creation_date: None,
            source: None,
        }
    }

    #[test]
    fn the_folder_is_cut_or_left_out() {
        let none = BTreeMap::new();
        let spec = TorrentSpec {
            layout: ContentLayout::Subfolder,
            ..TorrentSpec::default()
        };
        let base = r"C:\Downloads\";
        let table = [
            ("Pack", 20, None),
            (&"n".repeat(60) as &str, 200, Some(Shorter::Folder("n".repeat(46)))),
            ("Movies and more", 240, Some(Shorter::NoFolder)),
            ("Movies and more", 255, None),
        ];
        for (name, file, want) in table {
            let meta = meta(name, &["f".repeat(file), "small".into()]);
            let got = shorter(&meta, &spec, &none, base, MAX_PATH);
            assert_eq!(got, want, "{name} {file}");
            if let Some(Shorter::Folder(name)) = got {
                let cut = TorrentSpec {
                    root_name: Some(name),
                    ..spec.clone()
                };
                assert_eq!(longest(&meta, &cut, &none, base), MAX_PATH);
            }
        }
        let flat = TorrentSpec {
            layout: ContentLayout::NoSubfolder,
            ..TorrentSpec::default()
        };
        let long = meta("Pack", &["f".repeat(300), "small".into()]);
        assert_eq!(shorter(&long, &flat, &none, base, MAX_PATH), None);
    }

    #[test]
    fn a_cut_name_never_ends_in_a_dot_or_space() {
        let spec = TorrentSpec {
            layout: ContentLayout::Subfolder,
            ..TorrentSpec::default()
        };
        let meta = meta("Long name . and the rest", &["f".repeat(236), "small".into()]);
        assert_eq!(
            shorter(&meta, &spec, &BTreeMap::new(), "C:/Downloads", MAX_PATH),
            Some(Shorter::Folder("Long name".into()))
        );
    }
}
