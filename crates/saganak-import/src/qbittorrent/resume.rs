//! A torrent's resume data: one file each, next to a copy of its torrent file.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use saganak_domain::bencode::{self, Value};
use saganak_domain::import::Unsupported;
use saganak_domain::torrent::{
    FilePriority, InfoHash, LimitAction, SeedCounters, ShareChoice, ShareLimits, StopCondition, hex, magnet,
};

use super::Around;
use crate::input::{self, MOST, MOST_ENTRIES};
use crate::{Bundle, ReadError, TorrentItem, TorrentSource, file_label};

const DEPTH: u32 = 64;
const ITEMS: u32 = 10_000_000;
/// What the app writes when there is no limit on connections.
const NO_PEER_LIMIT: i64 = 16_777_215;

/// What the app itself adds to libtorrent's resume data.
#[derive(Default)]
pub struct Own {
    pub name: String,
    pub category: String,
    pub comment: String,
    pub target: String,
    pub tagged: bool,
    pub ends_first: bool,
    /// In percent.
    pub ratio: Limit,
    pub minutes: Limit,
    pub idle_minutes: Limit,
    pub match_all: Option<bool>,
    pub action: String,
    pub stop: String,
    pub order: Option<i64>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Limit {
    #[default]
    Global,
    Unlimited,
    At(u32),
}

impl Limit {
    pub fn minutes(value: Option<i64>) -> Self {
        match value {
            None | Some(..=-2) => Self::Global,
            Some(-1) => Self::Unlimited,
            Some(n) => Self::At(u32::try_from(n).unwrap_or(u32::MAX)),
        }
    }

    /// A ratio times a thousand, as is the sign for "global" and "unlimited".
    pub fn ratio(value: Option<i64>) -> Self {
        match value {
            None | Some(..=-2000 | -2) => Self::Global,
            Some(..=-1) => Self::Unlimited,
            Some(n) => Self::At(u32::try_from(n / 10).unwrap_or(u32::MAX)),
        }
    }

    fn over(self, global: Option<u32>) -> Option<u32> {
        match self {
            Self::Global => global,
            Self::Unlimited => None,
            Self::At(n) => Some(n),
        }
    }
}

pub fn read(folder: &Path, around: &Around<'_>, out: &mut Bundle, stop: &dyn Fn() -> bool) -> Result<(), ReadError> {
    let places = queue_places(folder);
    let mut files: Vec<_> = std::fs::read_dir(folder)?
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "fastresume"))
        .take(MOST_ENTRIES)
        .collect();
    files.sort();
    for path in files {
        if stop() {
            return Err(ReadError::Stopped);
        }
        let key = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let torrent = path.with_extension("torrent");
        let source = torrent.is_file().then_some(TorrentSource::File(torrent));
        let item = input::bytes(&path, MOST).ok().and_then(|data| {
            let data = bencode::parse(&data, DEPTH, ITEMS).ok()?;
            let mut own = own(&data);
            own.order = own.order.or_else(|| places.get(&key).copied());
            item(&key, &data, source, &own, around, out)
        });
        match item {
            Some(item) => out.torrents.push(item),
            None => out.damaged.push(file_label(&path)),
        }
    }
    Ok(())
}

/// The order of the queue, which has a file of its own.
fn queue_places(folder: &Path) -> HashMap<String, i64> {
    let text = input::text(&folder.join("queue")).unwrap_or_default();
    text.lines().map(|l| l.trim().to_lowercase()).zip(0..).collect()
}

fn own(data: &Value<'_>) -> Own {
    let text = |key: &str| data.get(key).and_then(Value::text).unwrap_or_default();
    let int = |key: &str| data.get(key).and_then(Value::int);
    let ratio = match data.get("qBt-ratioLimit") {
        Some(Value::Bytes(_)) => older_ratio(&text("qBt-ratioLimit")),
        _ => Limit::ratio(int("qBt-ratioLimit")),
    };
    Own {
        name: text("qBt-name"),
        category: text("qBt-category"),
        comment: text("qBt-comment"),
        target: text("qBt-savePath"),
        tagged: data
            .get("qBt-tags")
            .and_then(Value::list)
            .is_some_and(|l| !l.is_empty()),
        ends_first: int("qBt-firstLastPiecePriority").is_some_and(|n| n != 0),
        ratio,
        minutes: Limit::minutes(int("qBt-seedingTimeLimit")),
        idle_minutes: Limit::minutes(int("qBt-inactiveSeedingTimeLimit")),
        match_all: match_all(&text("qBt-shareLimitsMode")),
        action: text("qBt-shareLimitAction"),
        stop: text("qBt-stopCondition"),
        order: int("queue").filter(|n| *n >= 0),
    }
}

/// Older versions wrote the ratio as text.
fn older_ratio(text: &str) -> Limit {
    match text.parse::<f64>() {
        Ok(n) if n >= 0.0 => Limit::At(percent(n)),
        Ok(n) if n > -1.5 => Limit::Unlimited,
        _ => Limit::Global,
    }
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub fn percent(ratio: f64) -> u32 {
    (ratio * 100.0).round().clamp(0.0, 1_000_000.0) as u32
}

pub fn match_all(mode: &str) -> Option<bool> {
    match mode {
        "MatchAll" => Some(true),
        "MatchAny" => Some(false),
        _ => None,
    }
}

/// The action at a share limit, and what gets lost when Sağanak takes a milder one.
pub fn action(name: &str) -> Option<(LimitAction, Option<Unsupported>)> {
    match name {
        "Stop" => Some((LimitAction::StopSeeding, None)),
        "Remove" => Some((LimitAction::Remove, None)),
        "RemoveWithContent" => Some((LimitAction::StopSeeding, Some(Unsupported::RemoveWithFiles))),
        "EnableSuperSeeding" => Some((LimitAction::StopSeeding, Some(Unsupported::SuperSeeding))),
        _ => None,
    }
}

/// One torrent; `None` when its entry makes no sense.
pub fn item(
    key: &str,
    data: &Value<'_>,
    torrent: Option<TorrentSource>,
    own: &Own,
    around: &Around<'_>,
    out: &mut Bundle,
) -> Option<TorrentItem> {
    let hash = known_as(key, data)?;
    let text = |key: &str| data.get(key).and_then(Value::text).filter(|t| !t.is_empty());
    let int = |key: &str| data.get(key).and_then(Value::int);
    let positive = |key: &str| int(key).and_then(|n| u64::try_from(n).ok()).unwrap_or(0);
    let name = Some(own.name.clone())
        .filter(|n| !n.is_empty())
        .or_else(|| text("name"))
        .unwrap_or_default();
    let trackers = tiers(data);
    let source = torrent
        .or_else(|| {
            let info = data.get("info").is_some().then(|| rebuilt(data))?;
            Some(TorrentSource::Bytes(info))
        })
        .unwrap_or_else(|| {
            let flat: Vec<String> = trackers.iter().flatten().flatten().cloned().collect();
            TorrentSource::Magnet(magnet::build(&hash, Some(&name), &flat))
        });
    let mut item = TorrentItem::new(key.to_owned(), name, source);
    item.trackers = trackers;
    item.web_seeds = texts(data.get("url-list"));
    item.folder = text("save_path")
        .or_else(|| Some(own.target.clone()).filter(|p| !p.is_empty()))
        .map(|p| around.local(&p));
    item.later = if own.target.is_empty() {
        around.category_folder(&own.category)
    } else {
        Some(around.local(&own.target))
    }
    .filter(|later| !same_folder(item.folder.as_deref(), later));
    item.on_disk = names(data);
    item.have = pieces(data);
    item.priorities = priorities(data);
    item.counters = SeedCounters {
        uploaded: positive("total_uploaded"),
        seeding_ms: positive("seeding_time").saturating_mul(1000),
        ..SeedCounters::default()
    };
    item.down_limit = positive("download_rate_limit");
    item.up_limit = positive("upload_rate_limit");
    item.peer_limit = int("max_connections")
        .filter(|n| (1..NO_PEER_LIMIT).contains(n))
        .map_or(0, |n| u16::try_from(n).unwrap_or(u16::MAX));
    item.share = share(own, &around.share, out);
    item.stop_after = match own.stop.as_str() {
        "MetadataReceived" => StopCondition::Metadata,
        "FilesChecked" => StopCondition::Checked,
        _ => StopCondition::Nothing,
    };
    item.comment = Some(own.comment.clone())
        .filter(|c| !c.is_empty())
        .or_else(|| text("comment"));
    let time = |key: &str| int(key).filter(|n| *n > 0).map(|n| n.saturating_mul(1000));
    item.added = time("added_time");
    item.finished = time("completed_time");
    item.order = own.order;
    item.queue = Some(own.category.clone()).filter(|c| !c.is_empty());
    out.leave_out(Unsupported::Tags, usize::from(own.tagged));
    let ordered = own.ends_first || int("sequential_download").is_some_and(|n| n != 0);
    out.leave_out(Unsupported::Ordered, usize::from(ordered));
    Some(item)
}

/// The torrent's hash when the entry is filed under it: under the first 20 bytes of the v2 one for newer torrents.
fn known_as(key: &str, data: &Value<'_>) -> Option<InfoHash> {
    let hash = |name: &str| data.get(name).and_then(Value::bytes);
    let v1: Option<[u8; 20]> = hash("info-hash").and_then(|b| b.try_into().ok());
    let v2: Option<[u8; 32]> = hash("info-hash2").and_then(|b| b.try_into().ok());
    let known = v1.is_some_and(|h| hex(&h).eq_ignore_ascii_case(key))
        || v2.is_some_and(|h| hex(&h[..20]).eq_ignore_ascii_case(key));
    let v1 = v1.filter(|h| h.iter().any(|b| *b != 0) && v2.is_none_or(|v2| v2[..20] != h[..]));
    known.then_some(InfoHash { v1, v2 })
}

/// A torrent file around the description the resume data holds itself.
fn rebuilt(data: &Value<'_>) -> Vec<u8> {
    let mut out = b"d4:info".to_vec();
    if let Some(info) = data.get("info") {
        write(info, &mut out);
    }
    out.push(b'e');
    out
}

fn write(value: &Value<'_>, out: &mut Vec<u8>) {
    let string = |bytes: &[u8], out: &mut Vec<u8>| {
        out.extend_from_slice(format!("{}:", bytes.len()).as_bytes());
        out.extend_from_slice(bytes);
    };
    match value {
        Value::Int(n) => out.extend_from_slice(format!("i{n}e").as_bytes()),
        Value::Bytes(bytes) => string(bytes, out),
        Value::List(items) => {
            out.push(b'l');
            for item in items {
                write(item, out);
            }
            out.push(b'e');
        }
        Value::Dict(entries) => {
            out.push(b'd');
            for entry in entries {
                string(entry.key, out);
                write(&entry.value, out);
            }
            out.push(b'e');
        }
    }
}

fn tiers(data: &Value<'_>) -> Option<Vec<Vec<String>>> {
    let tiers = data.get("trackers")?.list()?;
    Some(tiers.iter().map(|t| texts(Some(t))).filter(|t| !t.is_empty()).collect())
}

/// A text or a list of texts.
fn texts(value: Option<&Value<'_>>) -> Vec<String> {
    let mut all: Vec<String> = match value {
        Some(Value::List(items)) => items.iter().filter_map(Value::text).collect(),
        Some(one) => one.text().into_iter().collect(),
        None => Vec::new(),
    };
    all.retain(|t| !t.is_empty());
    all
}

fn names(data: &Value<'_>) -> BTreeMap<u32, String> {
    let all = data.get("mapped_files").and_then(Value::list).unwrap_or_default();
    (0..)
        .zip(all)
        .filter_map(|(i, name)| Some((i, name.text()?)))
        .filter(|(_, name)| !name.is_empty())
        .collect()
}

/// Older resume data holds one byte for each piece, newer one bit.
fn pieces(data: &Value<'_>) -> Option<Vec<u8>> {
    let bytes = data.get("pieces")?.bytes().filter(|b| !b.is_empty())?;
    if data.get("file-version").and_then(Value::int).unwrap_or(1) >= 2 {
        return Some(bytes.to_vec());
    }
    let pack = |eight: &[u8]| {
        eight
            .iter()
            .enumerate()
            .fold(0, |out, (i, piece)| out | ((piece & 1) << (7 - i)))
    };
    Some(bytes.chunks(8).map(pack).collect())
}

fn priorities(data: &Value<'_>) -> Vec<FilePriority> {
    let all = data.get("file_priority").and_then(Value::list).unwrap_or_default();
    all.iter()
        .map(|p| match p.int() {
            Some(0) => FilePriority::Skip,
            Some(6) => FilePriority::High,
            Some(7) => FilePriority::Maximum,
            _ => FilePriority::Normal,
        })
        .collect()
}

fn share(own: &Own, global: &ShareLimits, out: &mut Bundle) -> ShareChoice {
    let action = action(&own.action);
    let limits = [own.ratio, own.minutes, own.idle_minutes];
    if limits == [Limit::Unlimited; 3] {
        return ShareChoice::Unlimited;
    }
    if limits == [Limit::Global; 3] && action.is_none() && own.match_all.is_none() {
        return ShareChoice::Global;
    }
    if let Some((_, Some(lost))) = action {
        out.leave_out(lost, 1);
    }
    ShareChoice::Own(ShareLimits {
        ratio_percent: own.ratio.over(global.ratio_percent),
        seeding_minutes: own.minutes.over(global.seeding_minutes),
        inactive_minutes: own.idle_minutes.over(global.inactive_minutes),
        other_seeds: None,
        action: action.map_or(global.action, |(a, _)| a),
        match_all: own.match_all.unwrap_or(global.match_all),
    })
}

fn same_folder(one: Option<&str>, other: &str) -> bool {
    one.is_some_and(|one| Path::new(one) == Path::new(other))
}
