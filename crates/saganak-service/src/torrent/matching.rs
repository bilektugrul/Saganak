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
