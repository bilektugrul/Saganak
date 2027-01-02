//! Finding a torrent's files in a folder by their names, when nothing tells where the other app put them.

use std::collections::HashMap;
use std::io;
use std::sync::Arc;

use saganak_domain::torrent::names::clash_key;
use saganak_domain::torrent::{RelPath, TorrentMeta};
use saganak_torrent::storage::FileBackend;

use super::import::{OnDisk, look, own_name, usable};

/// The longest name libtorrent gives a file, in bytes.
const LONGEST: usize = 240;

/// The folder the user showed, listed once for all torrents.
pub(crate) struct PlaceFiles {
    pub backend: Arc<dyn FileBackend>,
    /// Every file's real path by the form its spellings share; `None` where the folder can't be listed.
    listed: Option<HashMap<String, String>>,
}

impl PlaceFiles {
    pub fn open(backend: io::Result<Arc<dyn FileBackend>>) -> Option<Self> {
        let backend = backend.ok()?;
        let listed = backend.list().map(|all| {
            all.into_iter()
                .map(|path| (clash_key(path.as_str()), path.as_str().to_owned()))
                .collect()
        });
        Some(Self { backend, listed })
    }

    pub(super) fn find(&self, meta: &TorrentMeta) -> OnDisk {
        let size = |name: &str| {
            let found = self.backend.len_and_modified(&RelPath::from_parts(&[name]));
            found.ok().map(|(len, _)| len)
        };
        match &self.listed {
            Some(listed) => match_files(meta, listed, &size),
            None => look(meta, None, &*self.backend),
        }
    }
}

const fn turns_text(c: char) -> bool {
    matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// The name libtorrent's apps give a file on Android.
fn android_name(part: &str) -> String {
    let bad = |c: char| c.is_control() || matches!(c, '"' | '*' | ':' | '<' | '>' | '?' | '|');
    let clean: String = part
        .chars()
        .filter(|c| !turns_text(*c))
        .map(|c| if bad(c) { '_' } else { c })
        .collect();
    if clean.len() <= LONGEST {
        return clean;
    }
    let ending = clean.rfind('.').map_or("", |at| &clean[at..]);
    let ending = if ending.len() < LONGEST / 2 { ending } else { "" };
    let mut end = LONGEST - ending.len();
    while !clean.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{ending}", &clean[..end])
}

/// Tries the torrent's own folder and its files without it, each with the names as they are and as libtorrent cleans
/// them. The way most files are found counts, the first one of equals.
fn match_files(meta: &TorrentMeta, listed: &HashMap<String, String>, size: &dyn Fn(&str) -> Option<u64>) -> OnDisk {
    let spelled = |in_folder: bool, cleaned: bool| -> Vec<Option<String>> {
        let name = |file| {
            let name = own_name(meta, file, in_folder);
            if cleaned {
                name.split('/').map(android_name).collect::<Vec<_>>().join("/")
            } else {
                name
            }
        };
        meta.files.iter().map(|f| (!f.padding).then(|| name(f))).collect()
    };
    let real = |name: &String| listed.get(&clash_key(name));
    let mut best = spelled(false, false);
    let mut most = best.iter().flatten().filter_map(real).count();
    for (in_folder, cleaned) in [(true, false), (false, true), (true, true)] {
        let names = spelled(in_folder, cleaned);
        let found = names.iter().flatten().filter_map(real).count();
        if found > most {
            (best, most) = (names, found);
        }
    }
    let mut out = OnDisk::with_room(best.len());
    for name in best {
        let here = name.as_ref().and_then(real);
        let len = here.map(|name| size(name).unwrap_or(0));
        out.add(here.cloned().or_else(|| name.as_deref().map(usable)), len);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta(name: &str, files: &[&str]) -> TorrentMeta {
        let content = saganak_testkit::swarm::make_content(&[("a", 1)], 16_384, &[]);
        let read =
            saganak_torrent::meta::read(&content.torrent, &saganak_torrent::meta::ReadLimits::default()).unwrap();
        let file = read.files[0].clone();
        TorrentMeta {
            name: name.to_owned(),
            files: files
                .iter()
                .map(|path| saganak_domain::torrent::TorrentFile {
                    path: RelPath::from_parts(&[path]),
                    ..file.clone()
                })
                .collect(),
            ..read
        }
    }

    fn found(meta: &TorrentMeta, there: &[&str]) -> OnDisk {
        let listed: HashMap<String, String> = there.iter().map(|n| (clash_key(n), (*n).to_owned())).collect();
        match_files(meta, &listed, &|_| Some(1))
    }

    fn names(of: &OnDisk) -> Vec<&str> {
        of.names.iter().flatten().map(String::as_str).collect()
    }

    #[test]
    fn files_match_by_their_cleaned_names() {
        let pack = meta("Ders: 1", &["a?.bin", "şarkı.mp3", "c.bin"]);
        let disk = found(
            &pack,
            &["Ders_ 1/a_.bin", "Ders_ 1/ŞARKI\u{307}.mp3", "Ders_ 1/other.txt"],
        );
        assert_eq!(disk.found, 1, "the dotted letter is another name");
        let disk = found(
            &pack,
            &["Ders_ 1/a_.bin", "Ders_ 1/s\u{327}arkı.mp3", "Ders_ 1/other.txt"],
        );
        assert_eq!(disk.found, 2);
        assert_eq!(names(&disk)[..2], ["Ders_ 1/a_.bin", "Ders_ 1/s\u{327}arkı.mp3"]);
        assert_eq!(disk.sizes, [1, 1, 0]);
    }

    #[test]
    fn the_torrents_own_folder_can_be_shown() {
        let pack = meta("Pack", &["a.bin", "sub/b.bin"]);
        let disk = found(&pack, &["a.bin", "sub/b.bin"]);
        assert_eq!((disk.found, names(&disk)), (2, vec!["a.bin", "sub/b.bin"]));
        let disk = found(&pack, &["Pack/a.bin", "Pack/sub/b.bin", "a.bin"]);
        assert_eq!((disk.found, names(&disk)), (2, vec!["Pack/a.bin", "Pack/sub/b.bin"]));
    }

    #[test]
    fn nothing_found_keeps_the_torrents_names() {
        let pack = meta("Pack", &["a.bin"]);
        let disk = found(&pack, &["other.bin"]);
        assert_eq!((disk.found, names(&disk)), (0, vec!["Pack/a.bin"]));
    }

    #[test]
    fn long_names_are_cut_before_their_ending() {
        let name = android_name(&format!("{}.mkv", "ş".repeat(200)));
        assert_eq!(name, format!("{}.mkv", "ş".repeat(118)));
        assert_eq!(android_name("a\u{202e}b:c"), "ab_c");
    }
}
