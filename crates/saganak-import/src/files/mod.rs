//! Files that hold downloads without belonging to an app's own data: lists of links and torrent files.

mod ef2;
mod text;

use std::path::Path;

use saganak_domain::import::{App, SecretKind, Unsupported};

use crate::input::{self, MOST_ENTRIES};
use crate::{Bundle, HttpItem, ReadError, Secret, SecretItem, TorrentItem, TorrentSource, file_label, mdm};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Ef2,
    Text,
    Json,
    Torrent,
}

fn kind(name: &str) -> Option<Kind> {
    let (_, ending) = name.rsplit_once('.')?;
    Some(match ending.to_ascii_lowercase().as_str() {
        "ef2" => Kind::Ef2,
        "txt" => Kind::Text,
        "json" => Kind::Json,
        "torrent" => Kind::Torrent,
        _ => return None,
    })
}

/// A link of a list with what was written beside it.
#[derive(Debug, Default, PartialEq, Eq)]
struct Link {
    url: String,
    name: Option<String>,
    referer: Option<String>,
    user_agent: Option<String>,
    cookies: Option<String>,
}

/// Whether the file is a list or a torrent file by its name, or an app's exported list.
pub fn is_known(path: &Path) -> bool {
    match kind(&file_label(path)) {
        Some(Kind::Json) => mdm::is_export(path),
        other => other.is_some(),
    }
}

pub fn read(path: &Path, stop: &dyn Fn() -> bool) -> Result<Bundle, ReadError> {
    let name = file_label(path);
    if kind(&name) == Some(Kind::Json) {
        return mdm::read(path, stop);
    }
    read_bytes(&name, input::bytes(path, input::MOST)?, stop)
}

/// Reads a file by its name's ending.
pub fn read_bytes(name: &str, bytes: Vec<u8>, stop: &dyn Fn() -> bool) -> Result<Bundle, ReadError> {
    let links = match kind(name) {
        Some(Kind::Json) => return mdm::read_bytes(name, &bytes, stop),
        Some(Kind::Torrent) => return Ok(torrents(App::Files, vec![(name.to_owned(), bytes)])),
        Some(Kind::Ef2) => ef2::links(&decoded(&bytes)),
        Some(Kind::Text) => text::links(&decoded(&bytes)),
        None => return Err(ReadError::Damaged(name.to_owned())),
    };
    let mut out = Bundle::new(App::Files);
    for (i, link) in (1_usize..).zip(links.into_iter().take(MOST_ENTRIES)) {
        add(link, i.to_string(), &mut out);
    }
    Ok(out)
}

/// Torrent files the user picked; where their data is has to be found out by its names.
pub fn torrents(app: App, files: Vec<(String, Vec<u8>)>) -> Bundle {
    let mut out = Bundle::new(app);
    out.torrents = (1_usize..)
        .zip(files)
        .map(|(i, (name, bytes))| {
            let name = name.strip_suffix(".torrent").unwrap_or(&name).to_owned();
            TorrentItem {
                loose: true,
                ..TorrentItem::new(i.to_string(), name, TorrentSource::Bytes(bytes))
            }
        })
        .collect();
    out
}

/// UTF-16 when it is marked as such, otherwise UTF-8.
fn decoded(bytes: &[u8]) -> String {
    let wide = |rest: &[u8], unit: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = rest.chunks_exact(2).map(|pair| unit([pair[0], pair[1]])).collect();
        String::from_utf16_lossy(&units)
    };
    match bytes {
        [0xff, 0xfe, rest @ ..] => wide(rest, u16::from_le_bytes),
        [0xfe, 0xff, rest @ ..] => wide(rest, u16::from_be_bytes),
        _ => String::from_utf8_lossy(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes)).into_owned(),
    }
}

fn starts_with(text: &str, scheme: &str) -> bool {
    text.get(..scheme.len()).is_some_and(|t| t.eq_ignore_ascii_case(scheme))
}

fn add(link: Link, key: String, out: &mut Bundle) {
    if starts_with(&link.url, "magnet:") {
        let source = TorrentSource::Magnet(link.url);
        out.torrents
            .push(TorrentItem::new(key, link.name.unwrap_or_default(), source));
    } else if starts_with(&link.url, "http://") || starts_with(&link.url, "https://") {
        if let Some(cookies) = link.cookies {
            out.secrets.push(SecretItem {
                kind: SecretKind::Cookies,
                of: key.clone(),
                value: Secret::new(cookies),
            });
        }
        let mut item = HttpItem::new(key, link.url, link.name.unwrap_or_default());
        item.options.referer = link.referer;
        item.options.user_agent = link.user_agent;
        out.downloads.push(item);
    } else {
        out.leave_out(Unsupported::OtherLinks, 1);
    }
}
