//! Where each file of a torrent goes inside the download folder. File paths in [`TorrentMeta`] are relative to the
//! torrent's own folder; [`TorrentMeta::name`] is that folder (or the file, for a single-file torrent).

use std::collections::BTreeMap;

use super::{ContentLayout, RelPath, TorrentMeta, TorrentSpec};

fn is_single(meta: &TorrentMeta) -> bool {
    meta.files.iter().filter(|f| !f.padding).count() == 1 && !meta.files.iter().any(|f| f.path.parent().is_some())
}

/// The folder files are put in, if any.
fn root(meta: &TorrentMeta, spec: &TorrentSpec) -> Option<String> {
    let chosen = spec.root_name.as_deref().filter(|n| !n.trim().is_empty());
    let single = is_single(meta);
    match spec.layout {
        ContentLayout::NoSubfolder => None,
        ContentLayout::Original if single => None,
        ContentLayout::Subfolder if single => Some(chosen.map_or_else(|| stem(&meta.name).to_owned(), str::to_owned)),
        ContentLayout::Original | ContentLayout::Subfolder => Some(chosen.unwrap_or(&meta.name).to_owned()),
    }
}

fn stem(name: &str) -> &str {
    match name.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() => stem,
        _ => name,
    }
}

/// One path per file, `None` for padding files. The result still goes through `names::check`.
pub fn paths(meta: &TorrentMeta, spec: &TorrentSpec, renamed: &BTreeMap<u32, String>) -> Vec<Option<RelPath>> {
    let root = root(meta, spec);
    let mut text = String::new();
    meta.files
        .iter()
        .enumerate()
        .map(|(i, file)| {
            if file.padding {
                return None;
            }
            let inner = u32::try_from(i)
                .ok()
                .and_then(|i| renamed.get(&i))
                .map_or(file.path.as_str(), String::as_str);
            text.clear();
            if let Some(root) = &root {
                text.push_str(root);
                text.push('/');
            }
            text.push_str(inner);
            Some(RelPath::from_parts(&[text.as_str()]))
        })
        .collect()
}

/// What the download points at: the torrent's folder, or its file when there is no folder.
pub fn content_root(meta: &TorrentMeta, spec: &TorrentSpec) -> Option<RelPath> {
    if let Some(root) = root(meta, spec) {
        return Some(RelPath::from_parts(&[root]));
    }
    let mut files = meta.files.iter().filter(|f| !f.padding);
    match (files.next(), files.next()) {
        (Some(only), None) => Some(only.path.clone()),
        _ => None,
    }
}

/// The "Files go to" line of the add dialog.
pub fn preview(meta: &TorrentMeta, spec: &TorrentSpec, base: &str) -> String {
    let base = base.trim_end_matches(['/', '\\']);
    let sep = if base.contains('\\') { '\\' } else { '/' };
    content_root(meta, spec).map_or_else(|| base.to_owned(), |top| format!("{base}{sep}{}", top.as_str()))
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::super::{InfoHash, TorrentFile};
    use super::*;

    fn meta(name: &str, files: &[&str]) -> TorrentMeta {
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
                    path: RelPath::from_parts(&[*p]),
                    size: 1,
                    offset: 0,
                    padding: p.starts_with(".pad"),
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

    fn spec(layout: ContentLayout, root_name: Option<&str>) -> TorrentSpec {
        TorrentSpec {
            layout,
            root_name: root_name.map(str::to_owned),
            ..TorrentSpec::default()
        }
    }

    type Case<'a> = (
        &'a TorrentMeta,
        ContentLayout,
        Option<&'a str>,
        Vec<Option<&'a str>>,
        Option<&'a str>,
    );

    fn texts(paths: &[Option<RelPath>]) -> Vec<Option<&str>> {
        paths.iter().map(|p| p.as_ref().map(RelPath::as_str)).collect()
    }

    #[test]
    fn layouts_for_single_and_multi_file_torrents() {
        let multi = meta("Pack", &["a/1.mkv", ".pad/0", "2.srt"]);
        let single = meta("film.mkv", &["film.mkv"]);
        let none = BTreeMap::new();
        let table: &[Case] = &[
            (
                &multi,
                ContentLayout::Original,
                None,
                vec![Some("Pack/a/1.mkv"), None, Some("Pack/2.srt")],
                Some("Pack"),
            ),
            (
                &multi,
                ContentLayout::Subfolder,
                Some("Mine"),
                vec![Some("Mine/a/1.mkv"), None, Some("Mine/2.srt")],
                Some("Mine"),
            ),
            (
                &multi,
                ContentLayout::Subfolder,
                Some("  "),
                vec![Some("Pack/a/1.mkv"), None, Some("Pack/2.srt")],
                Some("Pack"),
            ),
            (
                &multi,
                ContentLayout::NoSubfolder,
                Some("Mine"),
                vec![Some("a/1.mkv"), None, Some("2.srt")],
                None,
            ),
            (
                &single,
                ContentLayout::Original,
                None,
                vec![Some("film.mkv")],
                Some("film.mkv"),
            ),
            (
                &single,
                ContentLayout::Subfolder,
                None,
                vec![Some("film/film.mkv")],
                Some("film"),
            ),
            (
                &single,
                ContentLayout::Subfolder,
                Some("Movies"),
                vec![Some("Movies/film.mkv")],
                Some("Movies"),
            ),
            (
                &single,
                ContentLayout::NoSubfolder,
                None,
                vec![Some("film.mkv")],
                Some("film.mkv"),
            ),
        ];
        for (meta, layout, root_name, expected, root) in table {
            let spec = spec(*layout, *root_name);
            assert_eq!(
                texts(&paths(meta, &spec, &none)),
                *expected,
                "{layout:?} {root_name:?} {}",
                meta.name
            );
            assert_eq!(
                content_root(meta, &spec).as_ref().map(RelPath::as_str),
                *root,
                "{layout:?}"
            );
        }
    }

    #[test]
    fn renamed_files_and_preview() {
        let multi = meta("Pack", &["a/1.mkv", "2.srt"]);
        let renamed = BTreeMap::from([(1, "subs/tr.srt".to_owned())]);
        let original = spec(ContentLayout::Original, None);
        assert_eq!(
            texts(&paths(&multi, &original, &renamed)),
            [Some("Pack/a/1.mkv"), Some("Pack/subs/tr.srt")]
        );
        assert_eq!(preview(&multi, &original, "C:\\Downloads\\"), "C:\\Downloads\\Pack");
        assert_eq!(
            preview(&multi, &spec(ContentLayout::NoSubfolder, None), "/home/a/dl"),
            "/home/a/dl"
        );
        let single = meta("film.mkv", &["film.mkv"]);
        assert_eq!(preview(&single, &original, "/dl/"), "/dl/film.mkv");
    }

    #[test]
    fn a_hundred_thousand_files_map_quickly() {
        let names: Vec<String> = (0..100_000)
            .map(|i| format!("Season {}/Episode {i:06}.mkv", i % 40))
            .collect();
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let big = meta("Pack", &refs);
        let spec = spec(ContentLayout::Subfolder, None);
        let started = Instant::now();
        let out = paths(&big, &spec, &BTreeMap::new());
        let took = started.elapsed();
        assert_eq!(out.len(), 100_000);
        let limit = if cfg!(debug_assertions) { 4000 } else { 30 };
        assert!(took < Duration::from_millis(limit), "{took:?}");
    }
}
