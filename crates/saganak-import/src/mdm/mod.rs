//! Mister Download Manager: its list with the queues and settings, and the partial files next to the downloads. Only
//! the format of its files is known here.

mod list;
mod part;
mod settings;
mod torrent;

use std::path::{Path, PathBuf};

use saganak_domain::import::{App, Unsupported};
use serde_json::Value as Json;

use crate::input;
use crate::{Bundle, QueueItem, ReadError, file_label};

pub const LIST: &str = "downloads.json";
/// Its folder's name, and the one it had before.
pub const FOLDERS: [&str; 2] = ["misterdownloadmanager", "idmnext"];
const BACKUPS: [&str; 4] = [".newest.bak", ".bak", ".1.bak", ".2.bak"];
/// What an exported list and exported settings are marked with.
const MARKS: [&str; 2] = ["mdm_list_backup", "mdm_settings"];
const NEWEST: u64 = 3;
const MOST_LIST: u64 = 512 << 20;

fn parsed(path: &Path) -> Result<Json, ReadError> {
    json(&file_label(path), &input::bytes(path, MOST_LIST)?)
}

fn json(name: &str, bytes: &[u8]) -> Result<Json, ReadError> {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    serde_json::from_slice(bytes).map_err(|_| ReadError::Damaged(name.to_owned()))
}

/// Reads what the app exported.
pub fn read_bytes(name: &str, bytes: &[u8], stop: &dyn Fn() -> bool) -> Result<Bundle, ReadError> {
    let json = json(name, bytes)?;
    if MARKS.iter().all(|mark| json.get(mark).is_none()) {
        return Err(ReadError::Damaged(name.to_owned()));
    }
    from_json(&json, None, stop)
}

/// Whether this is a list or settings the app exported.
pub fn is_export(path: &Path) -> bool {
    parsed(path).is_ok_and(|json| MARKS.iter().any(|mark| json.get(mark).is_some()))
}

/// Whether the app's list is in this folder.
pub fn holds_list(folder: &Path) -> bool {
    folder.join(LIST).is_file() || BACKUPS.iter().any(|b| folder.join(format!("{LIST}{b}")).is_file())
}

/// The list, or the newest copy of it that can be read.
fn newest(folder: &Path) -> Result<Json, ReadError> {
    let first = match parsed(&folder.join(LIST)) {
        Ok(json) => return Ok(json),
        Err(e) => e,
    };
    let mut copies = BACKUPS.iter().map(|b| folder.join(format!("{LIST}{b}")));
    copies.find_map(|p| parsed(&p).ok()).ok_or(first)
}

pub fn read(path: &Path, stop: &dyn Fn() -> bool) -> Result<Bundle, ReadError> {
    let folder = path.is_dir().then(|| path.to_owned());
    let json = match &folder {
        Some(folder) => newest(folder)?,
        None => parsed(path)?,
    };
    from_json(&json, folder, stop)
}

fn from_json(json: &Json, folder: Option<PathBuf>, stop: &dyn Fn() -> bool) -> Result<Bundle, ReadError> {
    let version = json.get("version").and_then(Json::as_u64);
    if let Some(version) = version.filter(|v| *v > NEWEST) {
        return Err(ReadError::TooNew(version));
    }
    let mut out = Bundle::new(App::Mdm);
    let has_settings = json.get("mdm_settings").is_some();
    let settings = json
        .get("settings")
        .or_else(|| has_settings.then_some(json))
        .unwrap_or(&Json::Null);
    queues(json, version, &mut out);
    list::read(
        json,
        folder.as_deref(),
        settings::general_folder(settings).as_deref(),
        &mut out,
        stop,
    )?;
    settings::read(settings, &mut out);
    let statistics = folder.is_some_and(|f| f.join("statistics.jsonl").is_file());
    out.leave_out(Unsupported::Statistics, usize::from(statistics));
    Ok(out)
}

fn queues(json: &Json, version: Option<u64>, out: &mut Bundle) {
    for queue in array(json, "queues") {
        let Some(name) = text(queue, "name") else {
            continue;
        };
        // Older lists have the number without meaning it.
        let max = number(queue, "files_at_once").filter(|n| *n > 0 && version.is_none_or(|v| v >= 2));
        out.queues.push(QueueItem {
            name,
            max: max.map(|n| u8::try_from(n.min(20)).unwrap_or(20)),
            from_category: false,
        });
        let off = queue.get("schedule").and_then(|s| flag(s, "enabled")) == Some(false);
        out.leave_out(Unsupported::Schedules, usize::from(has(queue, "schedule") && !off));
    }
}

fn text(of: &Json, key: &str) -> Option<String> {
    let text = of.get(key)?.as_str()?.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

fn number(of: &Json, key: &str) -> Option<u64> {
    let value = of.get(key)?;
    let whole = |n: f64| {
        (0.0..9e15)
            .contains(&n)
            .then(|| format!("{n:.0}").parse().ok())
            .flatten()
    };
    value.as_u64().or_else(|| value.as_f64().and_then(whole))
}

fn flag(of: &Json, key: &str) -> Option<bool> {
    of.get(key)?.as_bool()
}

fn array<'a>(of: &'a Json, key: &str) -> &'a [Json] {
    of.get(key).and_then(Json::as_array).map_or(&[], Vec::as_slice)
}

/// Whether something is set there, neither empty nor off.
fn has(of: &Json, key: &str) -> bool {
    match of.get(key) {
        None | Some(Json::Null) => false,
        Some(Json::Bool(on)) => *on,
        Some(Json::String(text)) => !text.is_empty(),
        Some(Json::Array(items)) => !items.is_empty(),
        Some(Json::Object(fields)) => !fields.is_empty(),
        Some(Json::Number(_)) => true,
    }
}

/// An id, whether it is written as a number or as text.
fn id(value: &Json) -> Option<String> {
    match value {
        Json::String(text) => Some(text.clone()),
        Json::Number(number) => Some(number.to_string()),
        _ => None,
    }
}
