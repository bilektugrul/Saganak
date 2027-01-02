use std::path::PathBuf;

use saganak_domain::segments::{SegmentState, cover};
use serde_json::Value as Json;

use super::{array, flag, has, number, text};
use crate::input;
use crate::{HttpItem, HttpState, Partial};

/// Takes what is known of the entry's partial file, unless it can't be gone on with as it is.
pub fn read(item: &mut HttpItem) {
    let Some(state) = input::json(&PathBuf::from(format!("{}.mdm.json", item.path))) else {
        return;
    };
    let Some(size) = number(&state, "size").filter(|n| *n > 0) else {
        return;
    };
    let Some(partial) = partial(item, &state, size) else {
        return;
    };
    let validators = state.get("validators").unwrap_or(&Json::Null);
    item.etag = text(validators, "etag");
    item.last_modified = text(validators, "last_modified");
    if let Some(old) = text(&state, "validator").filter(|_| item.etag.is_none() && item.last_modified.is_none()) {
        if old.contains('"') {
            item.etag = Some(old);
        } else {
            item.last_modified = Some(old);
        }
    }
    item.final_url = text(&state, "final_url");
    item.size = Some(size);
    item.state = HttpState::Unfinished(Some(partial));
}

fn partial(item: &HttpItem, state: &Json, size: u64) -> Option<Partial> {
    let validators = state.get("validators").unwrap_or(&Json::Null);
    let elsewhere = text(state, "dest").is_some_and(|dest| dest != item.path);
    let odd = has(state, "content_encoding")
        || has(state, "repair_unverified")
        || flag(validators, "by_digest") == Some(true)
        || number(state, "version").is_some_and(|v| v != 1);
    if elsewhere || odd {
        return None;
    }
    let segments: Vec<SegmentState> = array(state, "segments")
        .iter()
        .map(|s| {
            // The app counts the end as the first byte that isn't in the part any more.
            let end = number(s, "end")?.checked_sub(1)?;
            let (start, position) = (number(s, "start")?, number(s, "cursor")?);
            Some(SegmentState {
                start,
                end: Some(end),
                position,
            })
        })
        .collect::<Option<_>>()?;
    let file = PathBuf::from(format!("{}.mdm.part", item.path));
    let written = segments
        .iter()
        .filter(|s| s.position > s.start)
        .map(|s| s.position)
        .max()?;
    let length = std::fs::metadata(&file).ok().filter(std::fs::Metadata::is_file)?.len();
    (cover(&segments, size) && length >= written).then_some(Partial { file, segments })
}
