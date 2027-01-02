use std::path::Path;

use saganak_domain::import::Unsupported;
use saganak_domain::torrent::{FilePriority, LimitAction, SeedCounters, ShareChoice, ShareLimits, magnet};
use serde_json::Value as Json;

use super::list::{Places, time};
use super::{array, flag, has, number, text};
use crate::input;
use crate::{Bundle, TorrentItem, TorrentSource};

/// The names the user gave files and single-file torrents, by the torrents' hashes.
pub struct Names {
    files: Json,
    torrents: Json,
}

impl Names {
    pub fn read(folder: Option<&Path>) -> Self {
        let of = |name: &str| {
            let path = folder?.join("torrents").join("session").join(name);
            input::json(&path)
        };
        Self {
            files: of("renamed_files.json").unwrap_or_default(),
            torrents: of("renames.json").unwrap_or_default(),
        }
    }
}

pub fn read(
    key: &str,
    entry: &Json,
    folder: Option<&Path>,
    names: &Names,
    places: &Places,
    out: &mut Bundle,
) -> Option<TorrentItem> {
    let torrent = entry.get("torrent")?;
    let link = text(entry, "url").filter(|u| magnet::parse(u).is_ok());
    let hash = text(torrent, "hash")
        .map(|h| h.to_lowercase())
        .filter(|h| h.len() == 40 && h.bytes().all(|b| b.is_ascii_hexdigit()))
        .or_else(|| Some(magnet::parse(link.as_deref()?).ok()?.hash.key()))?;
    let kept = folder.map(|f| f.join("torrents"));
    let file = kept.as_ref().map(|t| t.join("files").join(format!("{hash}.torrent")));
    let source = match file.filter(|f| f.is_file()) {
        Some(file) => TorrentSource::File(file),
        None => TorrentSource::Magnet(link?),
    };
    let mut item = TorrentItem::new(key.to_owned(), text(entry, "file_name").unwrap_or_default(), source);
    item.folder = text(torrent, "folder").filter(|_| folder.is_some());
    item.own_folder = true;
    item.have = kept
        .map(|t| t.join("session").join(format!("{hash}.bitv")))
        .and_then(|map| input::bytes(&map, input::MOST).ok());
    if let Some(files) = names.files.get(&hash).and_then(Json::as_object) {
        item.on_disk = files
            .iter()
            .filter_map(|(i, name)| Some((i.parse().ok()?, name.as_str()?.to_owned())))
            .collect();
    } else if let Some(name) = names.torrents.get(&hash).and_then(Json::as_str) {
        item.on_disk.insert(0, name.to_owned());
    }
    (item.priorities, item.rest) = priorities(torrent);
    let secs = |key: &str| number(torrent, key).unwrap_or(0).saturating_mul(1000);
    item.counters = SeedCounters {
        uploaded: number(torrent, "uploaded").unwrap_or(0),
        seeding_ms: secs("seeded_secs"),
        idle_ms: secs("idle_secs"),
        ..SeedCounters::default()
    };
    item.down_limit = number(entry, "own_limit").unwrap_or(0);
    item.up_limit = number(torrent, "upload_limit").unwrap_or(0);
    if let Some(share) = torrent.get("share").filter(|s| s.is_object()) {
        item.share = ShareChoice::Own(limits(share, out));
    }
    item.comment = text(entry, "description");
    item.added = time(entry, "added");
    if entry.get("status").and_then(Json::as_str) == Some("Complete") {
        item.finished = time(entry, "finished").or(item.added);
    }
    if let Some((queue, place)) = places.get(key) {
        item.queue = Some(queue.clone());
        item.order = Some(*place);
    }
    item.private = flag(entry, "private_window").unwrap_or(false);
    let ordered = has(torrent, "in_order") || has(torrent, "ends_first");
    out.leave_out(Unsupported::Ordered, usize::from(ordered));
    Some(item)
}

fn limits(share: &Json, out: &mut Bundle) -> ShareLimits {
    let small = |key: &str| {
        number(share, key)
            .filter(|n| *n > 0)
            .and_then(|n| u32::try_from(n).ok())
    };
    let then = text(share, "then").unwrap_or_default();
    out.leave_out(Unsupported::RemoveWithFiles, usize::from(then == "RemoveWithFiles"));
    ShareLimits {
        ratio_percent: small("ratio"),
        seeding_minutes: small("minutes"),
        inactive_minutes: small("idle_minutes"),
        action: if then == "Remove" {
            LimitAction::Remove
        } else {
            LimitAction::StopSeeding
        },
        ..ShareLimits::default()
    }
}

/// The files' priorities, and what the ones past them get.
fn priorities(torrent: &Json) -> (Vec<FilePriority>, FilePriority) {
    let levels = array(torrent, "priorities");
    let level = |i: usize| match levels.get(i).and_then(Json::as_u64) {
        Some(1) => FilePriority::High,
        Some(2) => FilePriority::Maximum,
        _ => FilePriority::Normal,
    };
    let Some(chosen) = torrent.get("files").and_then(Json::as_array) else {
        return ((0..levels.len()).map(level).collect(), FilePriority::Normal);
    };
    let mut out = Vec::new();
    for i in chosen.iter().filter_map(Json::as_u64) {
        let Some(i) = usize::try_from(i).ok().filter(|i| *i < input::MOST_ENTRIES) else {
            continue;
        };
        if out.len() <= i {
            out.resize(i + 1, FilePriority::Skip);
        }
        out[i] = level(i);
    }
    (out, FilePriority::Skip)
}
