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
        if x.sender.is_empty() {
            cell(t, "fact_link", d.url.as_str())
        } else {
            cell(t, "fact_sent_by", t.get("fact_over_network", &[&x.sender]))
        },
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
    let live = moving.unwrap_or(&none);
    let told = |value: String| if moving.is_some() { value } else { String::new() };
    let spec = d.torrent.as_ref();
    let bytes = |n| format::bytes(n, f.decimal);
    let session = |all: u64, now: u64| {
        if live.session_down == 0 && live.session_up == 0 {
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
    let active = d.active_ms + live.seeding_ms;
    let left = flow
        .and_then(|x| x.left.map(|seconds| seconds.saturating_mul(1000)))
        .or(live.time_left_ms);
    let connections = live
        .peers
        .map_or_default(|p| t.get("fact_max", &[&p.connections, &live.peer_limit]));
    let complete = live.complete_at.map_or_else(|| t.get("fact_never", &[]), date);
    let (session_tip, wasted_tip) = if live.since_started {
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
            cell(t, "fact_downloaded", session(d.downloaded_bytes, live.session_down)),
        ),
        tip(
            session_tip,
            cell(t, "fact_uploaded", told(session(live.uploaded, live.session_up))),
        ),
        tip(
            "fact_tip_seeds",
            cell(t, "fact_seeds", total(live.peers.map(|p| p.seeds), live.swarm_seeds)),
        ),
        cell(
            t,
            "fact_down_speed",
            speed(flow.and_then(|x| x.down), d.downloaded_bytes, d.active_ms),
        ),
        cell(t, "fact_up_speed", speed(flow.map(|x| x.up), live.uploaded, active)),
        cell(
            t,
            "fact_peers",
            total(live.peers.map(|p| p.others), live.swarm_leechers),
        ),
        cell(t, "fact_down_limit", limit(t, d.speed_limit, f)),
        cell(t, "fact_up_limit", limit(t, spec.map_or(0, |s| s.upload_limit), f)),
        tip(wasted_tip, cell(t, "fact_wasted", told(bytes(live.wasted)))),
        cell(t, "fact_ratio", live.ratio.as_str()),
        tip(
            "fact_tip_popularity",
            cell(t, "fact_popularity", live.popularity.as_deref().unwrap_or_default()),
        ),
        tip("fact_tip_complete", cell(t, "fact_complete", told(complete))),
        cell(t, "fact_shared", time(live.seeding_ms, f)),
        tip(
            "fact_tip_announce",
            cell(
                t,
                "fact_announce",
                live.next_announce_ms.map_or_default(|ms| announce(t, ms, f)),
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

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use saganak_domain::download::ResumeSupport;
    use saganak_domain::format::DurationUnits;
    use saganak_domain::torrent::TorrentSpec;
    use saganak_service::LiveStats;

    use super::*;

    const F: Formats<'_> = Formats {
        decimal: '.',
        bits: false,
        units: DurationUnits {
            day: "d",
            hour: "h",
            minute: "m",
            second: "s",
        },
    };

    fn check(cells: &Cells, expected: &[(&str, &str)]) {
        let t = Texts::new("en");
        for (key, value) in expected {
            let label = t.get(key, &[]);
            let mut all = cells.transfer.iter().chain(&cells.info).chain(&cells.lines);
            let shown = all.find(|c| c.label == label.as_str());
            assert_eq!(shown.map(|c| c.value.as_str()), Some(*value), "{key}");
        }
        assert_ne!(cells.transfer.len() % 3, 1, "a hole in two columns");
        assert_ne!(cells.info.len() % 3, 1, "a hole in two columns");
    }

    fn torrent() -> Download {
        let mut d = Download::new("magnet:?", "Film", 0);
        d.downloaded_bytes = 4 << 20;
        d.active_ms = 120_000;
        d.torrent = Some(TorrentSpec {
            pieces: 10,
            piece_length: 1 << 20,
            upload_limit: 1 << 20,
            ..TorrentSpec::default()
        });
        d
    }

    fn moving() -> Moving {
        Moving {
            peers: Some(Peers {
                connections: 41,
                seeds: 19,
                others: 7,
            }),
            peer_limit: 100,
            swarm_seeds: Some(212),
            uploaded: 1 << 20,
            ratio: "0.25".into(),
            next_announce_ms: Some(27 * 60_000 + 1),
            session_down: 3 << 20,
            wasted: 12 << 10,
            have: Some(4),
            ..Moving::default()
        }
    }

    #[test]
    fn a_running_torrent_fills_its_table() {
        let flow = Flow {
            down: Some(1 << 20),
            up: 2 << 10,
            left: Some(75),
        };
        let t = Texts::new("en");
        let cells = of_torrent(&t, &torrent(), Some(&moving()), Some(flow), "/films", &F);
        check(
            &cells,
            &[
                ("fact_active", "2 m 0 s"),
                ("fact_left", "1 m 15 s"),
                ("fact_connections", "41 (max. 100)"),
                ("fact_downloaded", "4.00 MB (3.00 MB this session)"),
                ("fact_uploaded", "1.00 MB (0 B this session)"),
                ("fact_seeds", "19 (212 in total)"),
                ("fact_down_speed", "1.00 MB/s (avg. 34.1 KB/s)"),
                ("fact_up_speed", "2.00 KB/s (avg. 8.53 KB/s)"),
                ("fact_peers", "7"),
                ("fact_down_limit", "Unlimited"),
                ("fact_up_limit", "1.00 MB/s"),
                ("fact_wasted", "12.0 KB"),
                ("fact_ratio", "0.25"),
                ("fact_popularity", "—"),
                ("fact_complete", "Not seen yet"),
                ("fact_shared", "—"),
                ("fact_announce", "in 27 m"),
                ("fact_size", "—"),
                ("fact_pieces", "10 × 1.00 MB (4 here)"),
                ("fact_files", "—"),
                ("fact_finished", "—"),
                ("fact_private", "No"),
                ("fact_name", "Film"),
                ("fact_location", "/films"),
            ],
        );
    }

    #[test]
    fn a_resting_torrent_keeps_its_totals() {
        let resting = Moving {
            peers: None,
            next_announce_ms: None,
            time_left_ms: Some(60_000),
            session_down: 0,
            have: Some(10),
            ..moving()
        };
        let t = Texts::new("en");
        let cells = of_torrent(&t, &torrent(), Some(&resting), None, "", &F);
        check(
            &cells,
            &[
                ("fact_left", "1 m 0 s"),
                ("fact_connections", "—"),
                ("fact_downloaded", "4.00 MB"),
                ("fact_seeds", "212"),
                ("fact_down_speed", "— (avg. 34.1 KB/s)"),
                ("fact_peers", "—"),
                ("fact_announce", "—"),
                ("fact_pieces", "10 × 1.00 MB (all here)"),
            ],
        );
    }

    #[test]
    fn what_is_not_known_is_a_dash() {
        let mut d = torrent();
        d.torrent.as_mut().unwrap().use_existing = true;
        let t = Texts::new("en");
        check(
            &of_torrent(&t, &d, None, None, "", &F),
            &[
                ("fact_downloaded", "4.00 MB"),
                ("fact_uploaded", "—"),
                ("fact_down_speed", "—"),
                ("fact_wasted", "—"),
                ("fact_ratio", "—"),
                ("fact_complete", "—"),
                ("fact_pieces", "10 × 1.00 MB"),
                ("fact_created", "—"),
                ("fact_created_by", "—"),
                ("fact_location", "—"),
            ],
        );
    }

    #[test]
    fn the_tips_say_what_the_session_counts_from() {
        let t = Texts::new("en");
        for (since_started, session, wasted) in [
            (false, "fact_tip_session", "fact_tip_wasted"),
            (true, "fact_tip_session_started", "fact_tip_wasted_started"),
        ] {
            let m = Moving {
                since_started,
                ..moving()
            };
            let cells = of_torrent(&t, &torrent(), Some(&m), None, "", &F);
            let tip = |key| {
                let label = t.get(key, &[]);
                let cell = cells.transfer.iter().find(|c| c.label == label.as_str());
                cell.unwrap().tip.to_string()
            };
            assert_eq!(tip("fact_downloaded"), t.get(session, &[]));
            assert_eq!(tip("fact_uploaded"), t.get(session, &[]));
            assert_eq!(tip("fact_wasted"), t.get(wasted, &[]));
        }
    }

    #[test]
    fn the_next_announce_is_told_in_minutes() {
        let t = Texts::new("en");
        assert_eq!(announce(&t, 59_999, &F), "in a minute");
        assert_eq!(announce(&t, 89_999, &F), "in 1 m");
        assert_eq!(announce(&t, 90_000, &F), "in 2 m");
        assert_eq!(announce(&t, 3_600_000, &F), "in 1 h 0 m");
    }

    #[test]
    fn a_file_shows_what_is_known() {
        let mut d = Download::new("https://a.example/f.bin", "f.bin", 0);
        d.total_bytes = Some(8 << 20);
        d.probed = true;
        d.resume_support = ResumeSupport::Supported;
        d.last_modified = Some("Sat, 14 Nov 2026 08:03:00 GMT".into());
        d.mirrors = vec!["https://b.example/f.bin".into()];
        let t = Texts::new("en");
        let of = |d: &Download, live: Option<&LiveStats>| {
            let x = crate::detail::build(d, live, &F, Instant::now());
            of_file(&t, d, &x, "/files", &F)
        };
        let dated = date(
            "2026-11-14T08:03:00Z"
                .parse::<jiff::Timestamp>()
                .unwrap()
                .as_millisecond(),
        );
        let cells = of(&d, None);
        check(
            &cells,
            &[
                ("fact_active", "—"),
                ("fact_left", "—"),
                ("fact_connections", "8"),
                ("fact_speed", "—"),
                ("fact_limit", "Unlimited"),
                ("fact_resume", "Yes"),
                ("fact_size", "8.00 MB (8388608 B)"),
                ("fact_type", "—"),
                ("fact_multi", "Supported"),
                ("fact_server_date", dated.as_str()),
                ("fact_link", "https://a.example/f.bin"),
                ("fact_sources", "https://b.example/f.bin"),
            ],
        );
        assert_eq!(cells.lines.len(), 4, "no line for what there is nothing to say about");

        let live = LiveStats {
            downloaded: 20 << 20,
            speed: 4 << 20,
            eta: Some(35),
            connections: 6,
            active_ms: 10_000,
            ..LiveStats::default()
        };
        check(
            &of(&d, Some(&live)),
            &[
                ("fact_active", "10 s"),
                ("fact_left", "35 s"),
                ("fact_connections", "8 (6 working)"),
                ("fact_speed", "4.00 MB/s (avg. 2.00 MB/s)"),
            ],
        );

        d.resume_support = ResumeSupport::NotSupported;
        d.last_modified = Some("yesterday".into());
        let cells = of(&d, None);
        check(
            &cells,
            &[
                ("fact_resume", "No"),
                ("fact_multi", "No"),
                ("fact_server_date", "yesterday"),
            ],
        );
        let why = t.get("fact_single_range", &[]);
        assert!(cells.lines.iter().any(|c| c.value == why.as_str() && c.wraps));
    }
}
