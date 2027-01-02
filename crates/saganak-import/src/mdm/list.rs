use std::collections::{HashMap, HashSet};
use std::path::Path;

use jiff::civil::DateTime;
use jiff::tz::TimeZone;
use saganak_domain::checksum::{Checksum, ChecksumType};
use saganak_domain::import::{SecretKind, Unsupported};
use serde_json::Value as Json;

use super::{array, flag, has, id, number, part, text, torrent};
use crate::input::MOST_ENTRIES;
use crate::{Bundle, HttpItem, HttpState, ReadError, Secret, SecretItem};

/// An entry's queue and its place there.
pub type Places = HashMap<String, (String, i64)>;

pub fn read(
    json: &Json,
    folder: Option<&Path>,
    general: Option<String>,
    out: &mut Bundle,
    stop: &dyn Fn() -> bool,
) -> Result<(), ReadError> {
    let places = places(json);
    let names = torrent::Names::read(folder);
    let mut seen = HashSet::new();
    for (index, entry) in array(json, "items").iter().take(MOST_ENTRIES).enumerate() {
        if stop() {
            return Err(ReadError::Stopped);
        }
        let Some(mut key) = entry.get("id").and_then(id) else {
            out.damaged.push(open_name(entry).unwrap_or_default());
            continue;
        };
        // A damaged list may have an id twice; choices are kept by key.
        while !seen.insert(key.clone()) {
            key = format!("{key} #{index}");
        }
        if let Some(what) = other_kind(entry) {
            out.leave_out(what, 1);
        } else if has(entry, "torrent") {
            match torrent::read(&key, entry, folder, &names, &places, out) {
                Some(item) => out.torrents.push(item),
                None => out.damaged.push(open_name(entry).unwrap_or(key)),
            }
        } else if let Some(item) = http(&key, entry, folder.is_some(), general.as_deref(), &places, out) {
            out.downloads.push(item);
        } else {
            out.leave_out(Unsupported::OtherLinks, 1);
        }
    }
    Ok(())
}

/// The entry's name, unless it comes from a private window.
fn open_name(entry: &Json) -> Option<String> {
    text(entry, "file_name").filter(|_| flag(entry, "private_window") != Some(true))
}

/// Kinds of entries Sağanak can't go on with.
fn other_kind(entry: &Json) -> Option<Unsupported> {
    [
        ("video", Unsupported::Videos),
        ("gallery", Unsupported::Galleries),
        ("zip", Unsupported::Packages),
        ("package", Unsupported::Packages),
        ("remote", Unsupported::Accounts),
    ]
    .into_iter()
    .find(|(key, _)| has(entry, key))
    .map(|(_, what)| what)
}

fn places(json: &Json) -> Places {
    let mut places = Places::new();
    for queue in array(json, "queues") {
        let Some(name) = text(queue, "name") else {
            continue;
        };
        for (place, key) in (0..).zip(array(queue, "items")) {
            if let Some(key) = id(key) {
                places.entry(key).or_insert_with(|| (name.clone(), place));
            }
        }
    }
    places
}

/// "Dec 11 23:10:00 2026" in this computer's own time, as Unix milliseconds.
pub fn time(entry: &Json, key: &str) -> Option<i64> {
    let text = text(entry, key)?;
    let time = DateTime::strptime("%b %d %H:%M:%S %Y", &text).ok()?;
    let zoned = time.to_zoned(TimeZone::system()).ok()?;
    Some(zoned.timestamp().as_millisecond())
}

fn http(
    key: &str,
    entry: &Json,
    has_files: bool,
    general: Option<&str>,
    places: &Places,
    out: &mut Bundle,
) -> Option<HttpItem> {
    let url = text(entry, "url")?;
    let scheme = url.split_once("://")?.0.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return None;
    }
    let name = text(entry, "file_name").unwrap_or_default();
    let path = text(entry, "dest").unwrap_or_else(|| match general {
        Some(folder) => Path::new(folder).join(&name).to_string_lossy().into_owned(),
        None => name,
    });
    let mut item = HttpItem::new(key.to_owned(), url, path);
    item.size = number(entry, "size").filter(|n| *n > 0);
    item.speed_limit = number(entry, "own_limit").unwrap_or(0);
    item.active_ms = number(entry, "active_ms").unwrap_or(0);
    item.added = time(entry, "added");
    item.finished = time(entry, "finished").or_else(|| time(entry, "last_try"));
    item.private = flag(entry, "private_window").unwrap_or(false);
    item.checksum = entry.get("checksum").and_then(checksum);
    if let Some((queue, place)) = places.get(key) {
        item.queue = Some(queue.clone());
        item.order = Some(*place);
    }
    item.options.referer = text(entry, "referer");
    if let Some(own) = entry.get("own") {
        item.options.user_agent = text(own, "user_agent");
        item.connections = number(own, "connections")
            .filter(|n| *n > 0)
            .and_then(|n| u16::try_from(n).ok());
        item.mirrors = array(own, "mirrors")
            .iter()
            .filter_map(Json::as_str)
            .filter(|m| m.starts_with("http://") || m.starts_with("https://"))
            .map(str::to_owned)
            .collect();
        headers(own, &mut item, out);
    }
    let finished = entry.get("status").and_then(Json::as_str) == Some("Complete");
    if has(entry, "moved_away") {
        item.state = HttpState::MovedAway;
    } else if finished {
        item.state = HttpState::Finished;
    } else {
        item.finished = None;
        if has_files {
            part::read(&mut item);
        }
    }
    Some(item)
}

/// The entry's own headers; the ones that sign in are set apart.
fn headers(own: &Json, item: &mut HttpItem, out: &mut Bundle) {
    let pair = |one: &Json| match one {
        Json::Array(pair) => Some((pair.first()?.as_str()?.to_owned(), pair.get(1)?.as_str()?.to_owned())),
        _ => Some((text(one, "name")?, text(one, "value")?)),
    };
    let all: Vec<(String, String)> = match own.get("headers") {
        Some(Json::Object(fields)) => fields
            .iter()
            .filter_map(|(name, value)| Some((name.clone(), value.as_str()?.to_owned())))
            .collect(),
        Some(Json::Array(items)) => items.iter().filter_map(pair).collect(),
        Some(Json::String(lines)) => lines
            .lines()
            .filter_map(|l| l.split_once(':'))
            .map(|(name, value)| (name.trim().to_owned(), value.trim().to_owned()))
            .collect(),
        _ => Vec::new(),
    };
    for (name, value) in all {
        match name.to_ascii_lowercase().as_str() {
            "cookie" => out.secrets.push(SecretItem {
                kind: SecretKind::Cookies,
                of: item.key.clone(),
                value: Secret::new(value),
            }),
            "authorization" | "proxy-authorization" => out.leave_out(Unsupported::Passwords, 1),
            _ => {
                item.options.headers.insert(name, value);
            }
        }
    }
}

/// The checksum the user gave: an algorithm and its digest, under whatever names.
fn checksum(of: &Json) -> Option<Checksum> {
    if of.get("origin").and_then(Json::as_str) == Some("server") {
        return None;
    }
    let texts: Vec<&str> = of.as_object()?.values().filter_map(Json::as_str).collect();
    let digest = |kind: ChecksumType| {
        let fits = |t: &&&str| t.len() == kind.hex_len() && t.bytes().all(|b| b.is_ascii_hexdigit());
        texts.iter().find(fits).map(|t| t.to_ascii_lowercase())
    };
    ChecksumType::ALL.iter().find_map(|kind| {
        let named = texts
            .iter()
            .any(|t| t.replace('-', "").eq_ignore_ascii_case(kind.as_str()));
        Some(Checksum {
            kind: *kind,
            expected: digest(*kind).filter(|_| named)?,
            actual: None,
        })
    })
}
