//! What the General tab's table says about a download, cell by cell. Knows nothing of the torrent engine, so it is
//! there without torrent support too.

use saganak_domain::download::Download;
use saganak_domain::format;
use saganak_domain::torrent::{InfoHash, magnet};
use saganak_i18n::Texts;

use crate::FactCell;
use crate::detail::{Detail, date};
use crate::list::Formats;

const UNKNOWN: &str = "—";
/// An average over less time than this says nothing.
const LEAST_AVERAGE_MS: u64 = 10_000;
const MINUTE_MS: u64 = 60_000;

/// The number of cells in a table never leaves a remainder of 1 when divided by 3: in two columns the third one
/// moves below the others, and a lone cell at the end of the first would leave a hole.
#[derive(Debug, Default, PartialEq)]
pub struct Cells {
    pub transfer: Vec<FactCell>,
    pub info: Vec<FactCell>,
    /// Under the info, each as wide as the table.
    pub lines: Vec<FactCell>,
}

/// How fast a running torrent is now.
#[cfg_attr(not(feature = "torrent"), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Flow {
    /// `None` when it is only shared.
    pub down: Option<u64>,
    pub up: u64,
    /// Seconds until it is downloaded.
    pub left: Option<u64>,
}

#[cfg_attr(not(feature = "torrent"), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Peers {
    pub connections: u32,
    pub seeds: u32,
    pub others: u32,
}

/// What the service told about a torrent.
#[cfg_attr(not(feature = "torrent"), allow(dead_code))]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Moving {
    /// `None` while it isn't running.
    pub peers: Option<Peers>,
    pub peer_limit: u32,
    pub swarm_seeds: Option<u32>,
    pub swarm_leechers: Option<u32>,
    pub uploaded: u64,
    pub ratio: String,
    pub popularity: Option<String>,
    pub seeding_ms: u64,
    pub time_left_ms: Option<u64>,
    pub complete_at: Option<i64>,
    pub next_announce_ms: Option<u64>,
    pub session_down: u64,
    pub session_up: u64,
    pub wasted: u64,
    /// The session counts from the torrent's last start, not from when the app was opened.
    pub since_started: bool,
    /// The pieces that are here, when known.
    pub have: Option<usize>,
    pub created_by: Option<String>,
    pub created_at: Option<i64>,
}

fn cell(t: &Texts, key: &str, value: impl Into<String>) -> FactCell {
    let value = value.into();
    let shown = if value.is_empty() { UNKNOWN } else { value.as_str() };
    FactCell {
        label: t.get(key, &[]).into(),
        value: shown.into(),
        ..FactCell::default()
    }
}

fn with_tip(t: &Texts, key: &str, cell: FactCell) -> FactCell {
    FactCell {
        tip: t.get(key, &[]).into(),
        ..cell
    }
}

fn code(cell: FactCell) -> FactCell {
    FactCell { mono: true, ..cell }
}

fn wrapped(cell: FactCell) -> FactCell {
    FactCell { wraps: true, ..cell }
}

fn time(ms: u64, f: &Formats<'_>) -> String {
    if ms < 1000 {
        String::new()
    } else {
        format::duration(ms / 1000, f.units)
    }
}

fn limit(t: &Texts, bytes: u64, f: &Formats<'_>) -> String {
    if bytes == 0 {
        t.get("fact_unlimited", &[])
    } else {
        format::speed(bytes, f.bits, f.decimal)
    }
}

/// The server's own way of writing a date, in ours.
fn server_date(text: &str) -> String {
    jiff::fmt::rfc2822::parse(text).map_or_else(|_| text.to_owned(), |at| date(at.timestamp().as_millisecond()))
}

pub fn of_file(t: &Texts, d: &Download, x: &Detail, location: &str, f: &Formats<'_>) -> Cells {
    let running = |value: &str| if x.running { value } else { "" }.to_owned();
    let left = if x.recording { "fact_recorded" } else { "fact_left" };
    let speed = if x.average.is_empty() {
        x.speed.clone()
    } else {
        t.get("fact_average", &[&x.speed, &x.average])
    };
    let connections = if x.running && !x.connections.is_empty() {
        t.get("fact_working", &[&d.connections, &x.connections])
    } else {
        d.connections.to_string()
    };
    let resume = match x.resume {
        0 => t.get("fact_yes", &[]),
        1 => t.get("fact_no", &[]),
        _ => String::new(),
    };
    let several = match x.single {
        0 => t.get("fact_supported", &[]),
        1.. => t.get("fact_no", &[]),
        _ => String::new(),
    };
    Cells {
        transfer: vec![
            cell(t, "fact_active", time(x.active_ms, f)),
            cell(t, left, running(&x.eta)),
            cell(t, "fact_connections", connections),
            cell(t, "fact_speed", running(&speed)),
            cell(t, "fact_limit", limit(t, d.speed_limit, f)),
            cell(t, "fact_resume", resume),
        ],
        info: vec![
            cell(t, "fact_size", x.size.as_str()),
            cell(t, "fact_type", d.mime_type.as_deref().unwrap_or_default()),
            cell(t, "fact_multi", several),
            cell(t, "fact_added", x.created.as_str()),
            cell(t, "fact_finished", x.finished.as_str()),
            cell(
                t,
                "fact_server_date",
                d.last_modified.as_deref().map_or_default(server_date),
            ),
        ],
        lines: file_lines(t, d, x, location),
    }
}

fn file_lines(t: &Texts, d: &Download, x: &Detail, location: &str) -> Vec<FactCell> {
    let mut lines = vec![
        cell(t, "fact_name", d.file_name.as_str()),
        cell(t, "fact_location", location),
        cell(t, "fact_link", d.url.as_str()),
    ];
    if let Some(url) = d.final_url.as_deref().filter(|u| *u != d.url && !u.is_empty()) {
        lines.push(cell(t, "fact_final", url));
    }
    if !d.mirrors.is_empty() {
        lines.push(wrapped(cell(t, "fact_sources", d.mirrors.join("\n"))));
    }
    if let Some(at) = d.deleted_at {
        lines.push(cell(t, "fact_deleted", date(at)));
    }
    let single = match x.single {
        1 => "fact_single_range",
        2 => "fact_single_size",
        3 => "fact_single_encoded",
        _ => "",
    };
    if !single.is_empty() {
        lines.push(wrapped(cell(t, "fact_multi", t.get(single, &[]))));
    }
    if !x.reply.is_empty() {
        lines.push(code(wrapped(cell(t, "fact_reply", x.reply.as_str()))));
    }
    if let Some(etag) = d.etag.as_deref().filter(|e| !e.is_empty()) {
        lines.push(FactCell {
            label: "ETag".into(),
            ..code(cell(t, "fact_name", etag))
        });
    }
    if !x.hash.is_empty() {
        lines.push(FactCell {
            label: x.hash_name.as_str().into(),
            ..code(cell(t, "fact_name", x.hash.as_str()))
        });
    }
    if x.checksum_ok >= 0 {
        let key = if x.checksum_ok == 1 {
            "fact_check_ok"
        } else {
            "fact_check_bad"
        };
        lines.push(cell(t, "fact_check", t.get(key, &[])));
    }
    lines
}

pub fn of_torrent(
    t: &Texts,
    d: &Download,
    moving: Option<&Moving>,
    flow: Option<Flow>,
    location: &str,
    f: &Formats<'_>,
) -> Cells {
    Cells {
        transfer: transfer(t, d, moving, flow, f),
        info: torrent_info(t, d, moving, f),
        lines: torrent_lines(t, d, location),
    }
}

/// The first column is about downloading, the second about uploading, the third about the peers.
fn transfer(t: &Texts, d: &Download, moving: Option<&Moving>, flow: Option<Flow>, f: &Formats<'_>) -> Vec<FactCell> {
    let none = Moving::default();
    let m = moving.unwrap_or(&none);
    let told = |value: String| if moving.is_some() { value } else { String::new() };
    let spec = d.torrent.as_ref();
    let bytes = |n| format::bytes(n, f.decimal);
    let session = |all: u64, now: u64| {
        if m.session_down == 0 && m.session_up == 0 {
            bytes(all)
        } else {
            t.get("fact_session", &[&bytes(all), &bytes(now)])
        }
    };
    let averages = !spec.is_some_and(|s| s.use_existing);
    let speed = |now: Option<u64>, moved: u64, ms: u64| {
        let now = now.map_or_else(|| UNKNOWN.to_owned(), |n| format::speed(n, f.bits, f.decimal));
        if averages && ms >= LEAST_AVERAGE_MS && moved > 0 {
            let average = u128::from(moved) * 1000 / u128::from(ms);
            let average = format::speed(u64::try_from(average).unwrap_or(u64::MAX), f.bits, f.decimal);
            t.get("fact_average", &[&now, &average])
        } else {
            now
        }
    };
    let total = |here: Option<u32>, all: Option<u32>| match (here, all) {
        (Some(here), Some(all)) => t.get("fact_total", &[&here, &all]),
        (None, Some(n)) | (Some(n), None) => n.to_string(),
        (None, None) => String::new(),
    };
    let active = d.active_ms + m.seeding_ms;
    let left = flow
        .and_then(|x| x.left.map(|s| s.saturating_mul(1000)))
        .or(m.time_left_ms);
    let connections = m
        .peers
        .map_or_default(|p| t.get("fact_max", &[&p.connections, &m.peer_limit]));
    let complete = m.complete_at.map_or_else(|| t.get("fact_never", &[]), date);
    let (session_tip, wasted_tip) = if m.since_started {
        ("fact_tip_session_started", "fact_tip_wasted_started")
    } else {
        ("fact_tip_session", "fact_tip_wasted")
    };
    let tip = |key, cell| with_tip(t, key, cell);
    vec![
        cell(t, "fact_active", time(active, f)),
        cell(t, "fact_left", left.map_or_default(|ms| time(ms.max(1000), f))),
        cell(t, "fact_connections", connections),
        tip(
            session_tip,
            cell(t, "fact_downloaded", session(d.downloaded_bytes, m.session_down)),
        ),
        tip(
            session_tip,
            cell(t, "fact_uploaded", told(session(m.uploaded, m.session_up))),
        ),
        tip(
            "fact_tip_seeds",
            cell(t, "fact_seeds", total(m.peers.map(|p| p.seeds), m.swarm_seeds)),
        ),
        cell(
            t,
            "fact_down_speed",
            speed(flow.and_then(|x| x.down), d.downloaded_bytes, d.active_ms),
        ),
        cell(t, "fact_up_speed", speed(flow.map(|x| x.up), m.uploaded, active)),
        cell(t, "fact_peers", total(m.peers.map(|p| p.others), m.swarm_leechers)),
        cell(t, "fact_down_limit", limit(t, d.speed_limit, f)),
        cell(t, "fact_up_limit", limit(t, spec.map_or(0, |s| s.upload_limit), f)),
        tip(wasted_tip, cell(t, "fact_wasted", told(bytes(m.wasted)))),
        cell(t, "fact_ratio", m.ratio.as_str()),
        tip(
            "fact_tip_popularity",
            cell(t, "fact_popularity", m.popularity.as_deref().unwrap_or_default()),
        ),
        tip("fact_tip_complete", cell(t, "fact_complete", told(complete))),
        cell(t, "fact_shared", time(m.seeding_ms, f)),
        tip(
            "fact_tip_announce",
            cell(
                t,
                "fact_announce",
                m.next_announce_ms.map_or_default(|ms| announce(t, ms, f)),
            ),
        ),
    ]
}

/// In whole minutes, so it doesn't draw the eye.
fn announce(t: &Texts, ms: u64, f: &Formats<'_>) -> String {
    if ms < MINUTE_MS {
        return t.get("fact_announce_soon", &[]);
    }
    let minutes = (ms + MINUTE_MS / 2) / MINUTE_MS;
    t.get("fact_announce_in", &[&format::short_duration(minutes * 60, f.units)])
}

fn torrent_info(t: &Texts, d: &Download, moving: Option<&Moving>, f: &Formats<'_>) -> Vec<FactCell> {
    let spec = d.torrent.as_ref();
    let some = |n: u32| (n > 0).then_some(n);
    let pieces = spec.filter(|s| s.pieces > 0).map_or_default(|s| {
        let size = format::bytes(u64::from(s.piece_length), f.decimal);
        match moving.and_then(|m| m.have) {
            Some(have) if u32::try_from(have).is_ok_and(|h| h >= s.pieces) => {
                t.get("fact_have_all", &[&s.pieces, &size])
            }
            Some(have) => t.get("fact_have", &[&s.pieces, &size, &have]),
            None => format!("{} × {size}", s.pieces),
        }
    });
    let private = if spec.is_some_and(|s| s.private) {
        "fact_private_yes"
    } else {
        "fact_private_no"
    };
    let size = d.total_bytes.filter(|n| *n > 0);
    vec![
        cell(t, "fact_size", size.map_or_default(|n| format::bytes(n, f.decimal))),
        cell(t, "fact_pieces", pieces),
        cell(
            t,
            "fact_files",
            spec.and_then(|s| some(s.files)).map_or_default(|n| n.to_string()),
        ),
        cell(t, "fact_added", date(d.created_at)),
        cell(t, "fact_finished", d.finished_at.map_or_default(date)),
        cell(
            t,
            "fact_created",
            moving.and_then(|m| m.created_at).map_or_default(date),
        ),
        cell(t, "fact_private", t.get(private, &[])),
        cell(
            t,
            "fact_created_by",
            moving.and_then(|m| m.created_by.clone()).unwrap_or_default(),
        ),
    ]
}

fn torrent_lines(t: &Texts, d: &Download, location: &str) -> Vec<FactCell> {
    let mut lines = vec![
        cell(t, "fact_name", d.file_name.as_str()),
        cell(t, "fact_location", location),
    ];
    if let Some(at) = d.deleted_at {
        lines.push(cell(t, "fact_deleted", date(at)));
    }
    let Some(spec) = &d.torrent else { return lines };
    lines.push(code(cell(
        t,
        "fact_hash",
        spec.hash.as_ref().map_or_default(InfoHash::key),
    )));
    if let Some(hash) = &spec.hash {
        lines.push(code(cell(t, "fact_magnet", magnet::bare(hash, Some(&spec.name)))));
    }
    if let Some(comment) = spec.comment.as_deref().filter(|c| !c.trim().is_empty()) {
        lines.push(wrapped(cell(t, "fact_comment", comment)));
    }
    let reply = d
        .failure
        .as_ref()
        .and_then(|e| e.message.as_deref())
        .unwrap_or_default();
    if !reply.is_empty() {
        lines.push(code(wrapped(cell(t, "fact_reply", reply))));
    }
    lines
}
