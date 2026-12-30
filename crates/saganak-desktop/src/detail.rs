//! The details pane's figures, worked out from a download and its live stats.

use std::cmp::Ordering;
use std::time::Instant;

use saganak_domain::download::{Download, ResumeSupport, Status};
use saganak_domain::format;
use saganak_domain::segments::{self, SegmentState};
use saganak_service::{ConnectionStats, LiveStats, MergeProgress, MergeStage, SourceStats, ThreadState, ThreadStats};

use crate::list::Formats;
use crate::order::{Order, compare};

/// One part's row: its share done and what its connection is doing.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Part {
    pub index: usize,
    pub fraction: f32,
    pub known: bool,
    /// 0 receiving, 1 connecting, 2 refused, 3 stopped, 4 handed over, 5 queued, 6 done.
    pub state: i32,
    /// The speed while receiving, the wait while refused.
    pub value: String,
    /// The connection's number from 1; 0 when none.
    pub worker: i32,
    pub bytes: String,
    /// 0 a numbered part, 1 a stream's video track, 2 one of its audio tracks, 3 a stream connection.
    pub track: i32,
    /// For a stream connection: its track (0 none, 1 video, 2 audio `audio`), and the segment it fetches.
    pub of_track: i32,
    pub audio: i32,
    pub segment: i32,
    pub segments: i32,
    /// For a track: the connections working on it; for a connection: the segments it has downloaded.
    pub conns: i32,
    pub parts: i32,
    /// The server it comes from, when the file has several sources.
    pub source: String,
    /// The bytes received and the speed as numbers, for sorting.
    pub got: u64,
    pub speed: u64,
}

/// What the connections are sorted by.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PartSort {
    #[default]
    Number,
    Downloaded,
    Progress,
    Speed,
}

impl PartSort {
    /// The order a click on the table's `column` asks for.
    pub const fn of(column: i32) -> Option<Self> {
        match column {
            0 => Some(Self::Number),
            1 => Some(Self::Downloaded),
            2 => Some(Self::Progress),
            4 => Some(Self::Speed),
            _ => None,
        }
    }

    /// Whether the order changes while downloading; those start with the largest.
    pub fn is_live(self) -> bool {
        self != Self::Number
    }

    fn key(self, p: &Part) -> Option<u64> {
        match self {
            Self::Number => u64::try_from(p.index).ok(),
            Self::Downloaded => (p.state != 7).then_some(p.got),
            // The bits of floats that aren't negative are in the same order as the floats.
            Self::Progress => (p.known && p.state != 7).then(|| p.fraction.to_bits().into()),
            Self::Speed => (p.state == 0).then_some(p.speed),
        }
    }
}

/// Sorts connections; one without the figure comes last in both directions.
pub fn sort_parts(rows: &mut [Part], by: PartSort, descending: bool) {
    rows.sort_by(|a, b| compare(by.key(a), by.key(b), descending).then(a.index.cmp(&b.index)));
}

/// One of the servers a file comes from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SourceLine {
    pub host: String,
    pub speed: String,
    pub downloaded: String,
    pub connections: i32,
    /// The connections it allows, 0 when unknown.
    pub limit: i32,
    /// Given up, or left alone for a while.
    pub unused: bool,
    pub error: String,
    /// The bytes received and the speed as numbers, for sorting.
    pub got: u64,
    pub rate: Option<u64>,
}

/// Sorts the sources by a column of their table; those not used come last when it is by status.
pub fn sort_sources(rows: &mut [SourceLine], order: Order) {
    let down = order.descending;
    rows.sort_by(|a, b| match order.column {
        0 => compare(Some(a.host.to_lowercase()), Some(b.host.to_lowercase()), down),
        1 => {
            let working = |s: &SourceLine| (!s.unused).then_some(s.connections);
            compare(working(a), working(b), down)
        }
        2 => compare(Some(a.got), Some(b.got), down),
        3 => compare(a.rate, b.rate, down),
        _ => Ordering::Equal,
    });
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Parts {
    /// A stream's tracks, when it has more than one; the connections are then in `working`.
    pub tracks: Vec<Part>,
    /// `working` lists a stream's connections rather than parts.
    pub connections_view: bool,
    pub working: Vec<Part>,
    /// Refused, queued or stopped parts listed one by one once the table is opened.
    pub waiting: Vec<Part>,
    pub refused: usize,
    pub waiting_total: usize,
    pub retry_in: String,
    pub reply: String,
    pub done: usize,
    pub done_bytes: String,
    pub receiving: usize,
    pub connections: usize,
    /// The file's servers, when it has more than one.
    pub sources: Vec<SourceLine>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Merge {
    /// 0 joining, 1 muxing, 2 finalizing, 3 saving.
    pub stage: i32,
    pub stages: Vec<i32>,
    pub step: i32,
    pub fraction: f32,
    pub percent: String,
    pub amount: String,
    pub speed: String,
    pub eta: String,
    pub elapsed: String,
    pub factor: String,
    pub output: String,
    pub audio_tracks: i32,
    pub subtitles: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Detail {
    pub percent: String,
    /// The paired device that gives the file.
    pub sender: String,
    pub sizes: String,
    pub segments: Vec<(f32, f32, bool)>,
    pub running: bool,
    /// A live broadcast is being recorded; `eta` then holds the recorded time.
    pub recording: bool,
    pub speed: String,
    pub eta: String,
    pub connections: String,
    /// Bytes downloaded over the time spent downloading.
    pub average: String,
    pub active_ms: u64,
    /// Recent speeds scaled to the highest, oldest first.
    pub history: Vec<f32>,
    pub merge: Option<Merge>,
    pub parts: Option<Parts>,
    pub server_limit: i32,
    pub range_throttled: bool,
    pub http_code: i32,
    pub reply: String,
    pub size: String,
    pub created: String,
    pub finished: String,
    /// 0 supported, 1 not supported, 2 unknown.
    pub resume: i32,
    /// 0 supported, 1 no ranges, 2 unknown size, 3 compressed; -1 when not checked yet.
    pub single: i32,
    pub hash_name: String,
    pub hash: String,
    /// 1 matches, 0 differs, -1 not checked.
    pub checksum_ok: i32,
}

#[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
fn fraction(part: u64, whole: u64) -> f32 {
    if whole == 0 {
        0.0
    } else {
        (part as f64 / whole as f64).clamp(0.0, 1.0) as f32
    }
}

pub fn date(ms: i64) -> String {
    jiff::Timestamp::from_millisecond(ms).map_or_else(
        |_| String::new(),
        |t| {
            t.to_zoned(jiff::tz::TimeZone::system())
                .strftime("%d.%m.%Y %H:%M")
                .to_string()
        },
    )
}

/// The HTTP status in a server reply such as "HTTP 403 Forbidden".
pub fn http_code_of(message: &str) -> Option<u16> {
    let at = message.find("HTTP")?;
    message[at + 4..]
        .split(|c: char| !c.is_ascii_digit())
        .find(|w| w.len() == 3)?
        .parse()
        .ok()
        .filter(|c| (100..600).contains(c))
}

fn state_code(t: &ThreadStats, running: bool) -> i32 {
    match t.state {
        ThreadState::Receiving => 0,
        ThreadState::Connecting => 1,
        ThreadState::Refused => 2,
        ThreadState::Done => 6,
        ThreadState::Idle if !running => 3,
        ThreadState::Idle if t.segment.position > t.segment.start => 4,
        ThreadState::Idle => 5,
    }
}

/// How each source is named: its host, numbered when several share it.
fn source_names(sources: &[SourceStats]) -> Vec<String> {
    sources
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let same = |o: &&SourceStats| !o.removed && o.host == s.host;
            if sources.iter().filter(same).count() > 1 {
                let number = sources[..=i].iter().filter(same).count();
                format!("{} ({number})", s.host)
            } else {
                s.host.clone()
            }
        })
        .collect()
}

fn several_sources(live: &LiveStats) -> bool {
    live.sources.iter().filter(|s| !s.removed).nth(1).is_some()
}

/// Names the source of each part and lists the sources, when there are several.
fn add_sources(p: &mut Parts, live: &LiveStats, threads: &[ThreadStats], f: &Formats<'_>) {
    let names = source_names(&live.sources);
    for part in &mut p.working {
        let name = threads
            .get(part.index - 1)
            .and_then(|t| t.source)
            .and_then(|i| names.get(i));
        part.source = name.cloned().unwrap_or_default();
    }
    p.sources = live
        .sources
        .iter()
        .zip(names)
        .filter(|(s, _)| !s.removed)
        .map(|(s, host)| SourceLine {
            host,
            speed: if s.connections > 0 {
                format::speed(s.speed, f.bits, f.decimal)
            } else {
                String::new()
            },
            downloaded: format::bytes(s.downloaded, f.decimal),
            connections: i32::try_from(s.connections).unwrap_or(0),
            limit: s.limit.map_or(0, |l| i32::try_from(l).unwrap_or(0)),
            unused: s.unused,
            error: s.error.clone().filter(|_| s.unused).unwrap_or_default(),
            got: s.downloaded,
            rate: (s.connections > 0).then_some(s.speed),
        })
        .collect();
}

fn part(index: usize, t: &ThreadStats, running: bool, now: Instant, f: &Formats<'_>) -> Part {
    let s = &t.segment;
    let len = s.end.map(|e| e.saturating_sub(s.start) + 1);
    let got = s.position.saturating_sub(s.start);
    let state = state_code(t, running);
    let value = match t.state {
        ThreadState::Receiving => format::speed(t.speed, f.bits, f.decimal),
        ThreadState::Refused => t
            .retry_at
            .and_then(|at| at.checked_duration_since(now))
            .filter(|d| d.as_secs() > 0)
            .map_or_else(String::new, |d| format::duration(d.as_secs(), f.units)),
        _ => String::new(),
    };
    let bytes = match len {
        Some(l) if state == 6 => format::bytes(l, f.decimal),
        Some(l) if got > 0 => format!("{} / {}", format::bytes(got, f.decimal), format::bytes(l, f.decimal)),
        None if got > 0 => format::bytes(got, f.decimal),
        _ => String::new(),
    };
    Part {
        index: index + 1,
        fraction: len.map_or(0.0, |l| fraction(got, l)),
        known: len.is_some(),
        state,
        value,
        worker: t.worker.map_or(0, |w| i32::try_from(w + 1).unwrap_or(0)),
        bytes,
        track: 0,
        got,
        speed: t.speed,
        ..Part::default()
    }
}

fn connection_part(number: usize, c: &ConnectionStats, tracks: usize, f: &Formats<'_>) -> Part {
    let busy = c.state != ThreadState::Idle;
    let state = match c.state {
        ThreadState::Receiving => 0,
        ThreadState::Idle => 7,
        _ => 1,
    };
    let bytes = match c.expected {
        Some(e) if c.received > 0 => format!(
            "{} / {}",
            format::bytes(c.received, f.decimal),
            format::bytes(e, f.decimal)
        ),
        None if c.received > 0 => format::bytes(c.received, f.decimal),
        _ => String::new(),
    };
    Part {
        index: number,
        fraction: c.expected.map_or(0.0, |e| fraction(c.received, e)),
        known: !busy || c.expected.is_some(),
        state,
        value: if state == 0 {
            format::speed(c.speed, f.bits, f.decimal)
        } else {
            String::new()
        },
        bytes,
        track: 3,
        of_track: match (busy, tracks, c.track) {
            (false, ..) | (_, 0 | 1, _) => 0,
            (_, _, 0) => 1,
            _ => 2,
        },
        audio: i32::try_from(c.track).unwrap_or(0),
        segment: if busy {
            i32::try_from(c.segment + 1).unwrap_or(0)
        } else {
            0
        },
        segments: i32::try_from(c.segments).unwrap_or(0),
        parts: i32::try_from(c.parts).unwrap_or(0),
        got: c.received,
        speed: c.speed,
        ..Part::default()
    }
}

/// A stream's tracks, when it has several, and its connections in their fixed places.
fn stream_connection_parts(p: &mut Parts, live: &LiveStats, threads: &[ThreadStats], now: Instant, f: &Formats<'_>) {
    let tracks = threads.len();
    let working = |i: usize| {
        live.stream_connections
            .iter()
            .filter(move |c| c.state != ThreadState::Idle && c.track == i)
    };
    if tracks > 0 {
        p.tracks = threads
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let mut row = part(i, t, true, now, f);
                row.track = if i == 0 { 1 } else { 2 };
                let held = t.state == ThreadState::Refused && working(i).next().is_none();
                row.state = match t.state {
                    ThreadState::Done => 6,
                    _ if held => 8,
                    _ => 0,
                };
                row.value = match row.state {
                    0 => format::speed(working(i).map(|c| c.speed).sum(), f.bits, f.decimal),
                    8 => row.value,
                    _ => String::new(),
                };
                if let Some(tp) = live.track_parts.get(i) {
                    row.segment = i32::try_from(tp.done).unwrap_or(0);
                    row.segments = i32::try_from(tp.segments).unwrap_or(0);
                }
                row.conns = i32::try_from(working(i).count()).unwrap_or(0);
                row
            })
            .collect();
    }
    p.waiting.clear();
    p.waiting_total = 0;
    p.refused = 0;
    p.done = 0;
    p.receiving = live
        .stream_connections
        .iter()
        .filter(|c| c.state == ThreadState::Receiving)
        .count();
    p.connections = live.stream_connections.len().max(1);
    p.connections_view = true;
    p.working = live
        .stream_connections
        .iter()
        .enumerate()
        .map(|(i, c)| connection_part(i + 1, c, tracks, f))
        .collect();
}

fn parts(d: &Download, live: Option<&LiveStats>, now: Instant, f: &Formats<'_>) -> Option<Parts> {
    if d.status == Status::Completed {
        return None;
    }
    let running = live.is_some();
    let threads: Vec<ThreadStats> = live.filter(|l| !l.threads.is_empty()).map_or_else(
        || {
            let mut states = d.progress_state.as_deref().map_or_else(Vec::new, segments::decode_all);
            states.sort_by_key(|s| s.start);
            states
                .into_iter()
                .map(|segment: SegmentState| ThreadStats {
                    state: if segment.is_done() {
                        ThreadState::Done
                    } else {
                        ThreadState::Idle
                    },
                    segment,
                    speed: 0,
                    error: None,
                    retry_at: None,
                    worker: None,
                    source: None,
                })
                .collect()
        },
        |l| l.threads.clone(),
    );
    if threads.is_empty() {
        return None;
    }
    let mut p = Parts::default();
    let mut next_retry: Option<Instant> = None;
    let mut done_bytes = 0;
    for (i, t) in threads.iter().enumerate() {
        match t.state {
            ThreadState::Receiving | ThreadState::Connecting => {
                if t.state == ThreadState::Receiving {
                    p.receiving += 1;
                }
                p.working.push(part(i, t, running, now, f));
            }
            ThreadState::Done => {
                p.done += 1;
                done_bytes += t
                    .segment
                    .end
                    .map_or(t.segment.position.saturating_sub(t.segment.start), |e| {
                        e.saturating_sub(t.segment.start) + 1
                    });
            }
            ThreadState::Refused | ThreadState::Idle => {
                p.waiting_total += 1;
                if t.state == ThreadState::Refused {
                    p.refused += 1;
                    if let Some(at) = t.retry_at.filter(|at| *at > now) {
                        next_retry = Some(next_retry.map_or(at, |n| n.min(at)));
                    }
                    if p.reply.is_empty() {
                        p.reply = t.error.clone().unwrap_or_default();
                    }
                } else {
                    p.waiting.push(part(i, t, running, now, f));
                }
            }
        }
    }
    let stream = is_stream(d);
    if stream && threads.len() > 1 {
        for part in p.working.iter_mut().chain(&mut p.waiting) {
            part.track = if part.index == 1 { 1 } else { 2 };
        }
    }
    p.retry_in = next_retry.map_or_else(String::new, |at| format::duration((at - now).as_secs(), f.units));
    p.done_bytes = format::bytes(done_bytes, f.decimal);
    let single = !stream && d.probed && (d.resume_support != ResumeSupport::Supported || d.total_bytes.is_none());
    let throttled = live.is_some_and(|l| l.range_throttled && !several_sources(l));
    if stream && let Some(l) = live {
        p.receiving = l.connections;
    }
    p.connections = if single || throttled {
        1
    } else {
        usize::from(d.connections)
    };
    if stream && let Some(l) = live.filter(|l| l.merge.is_none()) {
        stream_connection_parts(&mut p, l, &threads, now, f);
    }
    if let Some(l) = live.filter(|l| several_sources(l)) {
        add_sources(&mut p, l, &threads, f);
    }
    Some(p)
}

/// A stream download, whether or not tracks were picked for it.
pub fn is_stream(d: &Download) -> bool {
    d.stream.is_some()
        || matches!(
            d.mime_type.as_deref(),
            Some(saganak_stream::hls::MIME | saganak_stream::dash::MIME)
        )
}

pub fn merge(m: &MergeProgress, f: &Formats<'_>) -> Merge {
    let code = |s: MergeStage| match s {
        MergeStage::Joining => 0,
        MergeStage::Muxing => 1,
        MergeStage::Finalizing => 2,
        MergeStage::Saving => 3,
        MergeStage::Subtitles => 4,
    };
    let frac = if m.total > 0 { fraction(m.done, m.total) } else { 0.0 };
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let percent = if m.total > 0 {
        saganak_i18n::texts().percent((frac * 100.0) as u64)
    } else {
        "…".to_owned()
    };
    let amount = match (m.total, m.stage) {
        (0, _) => String::new(),
        (_, MergeStage::Muxing) => format!("{} / {}", clock(m.done / 1000), clock(m.total / 1000)),
        _ => format!(
            "{} / {}",
            format::bytes(m.done, f.decimal),
            format::bytes(m.total, f.decimal)
        ),
    };
    Merge {
        stage: code(m.stage),
        stages: m.stages.iter().copied().map(code).collect(),
        step: i32::try_from(m.step()).unwrap_or(0),
        fraction: frac,
        percent,
        amount,
        speed: format::speed(m.speed, f.bits, f.decimal),
        eta: m.eta.map_or_else(|| "—".to_owned(), |s| format::duration(s, f.units)),
        elapsed: format::duration(m.elapsed_ms / 1000, f.units),
        factor: if m.factor > 0.0 {
            format!("{:.1}", m.factor).replace('.', &f.decimal.to_string())
        } else {
            String::new()
        },
        output: if m.output_bytes > 0 {
            format::bytes(m.output_bytes, f.decimal)
        } else {
            String::new()
        },
        audio_tracks: i32::try_from(m.audio_tracks).unwrap_or(0),
        subtitles: i32::try_from(m.subtitles).unwrap_or(0),
    }
}

/// `m:ss`, or `h:mm:ss` past an hour.
fn clock(seconds: u64) -> String {
    let (h, m, s) = (seconds / 3600, seconds % 3600 / 60, seconds % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// The parts of the file already here, as shares of the whole; the last value tells whether more is coming there.
fn bars(d: &Download, states: &[SegmentState], downloaded: u64, total: u64) -> Vec<(f32, f32, bool)> {
    let done = d.status == Status::Completed;
    if total > 0 && !states.is_empty() {
        states
            .iter()
            .map(|s| {
                (
                    fraction(s.start, total),
                    fraction(s.position.min(total), total),
                    !s.is_done() && !done,
                )
            })
            .collect()
    } else if done {
        vec![(0.0, 1.0, false)]
    } else if d.torrent.is_some() {
        vec![(0.0, fraction(downloaded.min(total), total), false)]
    } else {
        Vec::new()
    }
}

/// The download with its live figures: its record is only written every few seconds.
#[cfg(feature = "torrent")]
pub fn up_to_date<'a>(d: &'a Download, live: Option<&LiveStats>) -> std::borrow::Cow<'a, Download> {
    use std::borrow::Cow;

    let Some(live) = live else { return Cow::Borrowed(d) };
    let mut d = d.clone();
    d.downloaded_bytes = live.downloaded;
    d.active_ms = live.active_ms;
    Cow::Owned(d)
}

#[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
pub fn build(d: &Download, live: Option<&LiveStats>, f: &Formats<'_>, now: Instant) -> Detail {
    let downloaded = live.map_or(d.downloaded_bytes, |l| l.downloaded);
    let total = live
        .and_then(|l| l.total)
        .filter(|t| *t > 0)
        .or(d.total_bytes)
        .unwrap_or(0);
    let states: Vec<SegmentState> = live.map_or_else(
        || d.progress_state.as_deref().map_or_else(Vec::new, segments::decode_all),
        |l| l.segments.clone(),
    );
    let peak = live.and_then(|l| l.history.iter().copied().max()).unwrap_or(0).max(1);
    let reply = d.failure.as_ref().and_then(|e| e.message.clone()).unwrap_or_default();
    let checksum = d.checksum.as_ref();
    Detail {
        sender: String::new(),
        percent: if total > 0 {
            saganak_i18n::texts().percent((downloaded.min(total) * 100).checked_div(total).unwrap_or(0))
        } else {
            format::bytes(downloaded, f.decimal)
        },
        sizes: if total > 0 {
            format!(
                "{} / {}",
                format::bytes(downloaded, f.decimal),
                format::bytes(total, f.decimal)
            )
        } else {
            String::new()
        },
        segments: bars(d, &states, downloaded, total),
        running: live.is_some(),
        recording: live.is_some_and(|l| l.recording_ms.is_some()),
        speed: live.map_or_else(String::new, |l| format::speed(l.speed, f.bits, f.decimal)),
        eta: match live.and_then(|l| l.recording_ms) {
            Some(ms) => crate::list::clock(ms),
            None => live
                .and_then(|l| l.eta)
                .map_or_else(|| "—".to_owned(), |s| format::duration(s, f.units)),
        },
        connections: live.map_or_else(String::new, |l| l.connections.to_string()),
        average: live.filter(|l| l.active_ms >= 1000).map_or_else(String::new, |l| {
            format::speed(l.downloaded * 1000 / l.active_ms, f.bits, f.decimal)
        }),
        active_ms: live.map_or(d.active_ms, |l| l.active_ms),
        history: live.map_or_else(Vec::new, |l| {
            l.history.iter().map(|v| *v as f32 / peak as f32).collect()
        }),
        merge: live.and_then(|l| l.merge.as_ref()).map(|m| merge(m, f)),
        parts: parts(d, live, now, f),
        server_limit: live
            .filter(|l| l.server_limit < usize::from(d.connections) && !several_sources(l))
            .map_or(0, |l| i32::try_from(l.server_limit).unwrap_or(0)),
        range_throttled: live.is_some_and(|l| l.range_throttled && !several_sources(l)),
        http_code: http_code_of(&reply).map_or(0, i32::from),
        reply,
        size: d
            .total_bytes
            .map_or_else(String::new, |n| format!("{} ({n} B)", format::bytes(n, f.decimal))),
        created: date(d.created_at),
        finished: d.finished_at.map_or_else(String::new, date),
        resume: match d.resume_support {
            ResumeSupport::Supported => 0,
            ResumeSupport::NotSupported => 1,
            ResumeSupport::Unknown => 2,
        },
        single: if !d.probed {
            -1
        } else if d.resume_support != ResumeSupport::Supported {
            1
        } else if d.total_bytes.is_none_or(|t| t == 0) {
            2
        } else {
            0
        },
        hash_name: checksum.map_or_else(String::new, |c| c.kind.as_str().to_owned()),
        hash: checksum.and_then(|c| c.actual.clone()).unwrap_or_default(),
        checksum_ok: checksum
            .and_then(saganak_domain::checksum::Checksum::verified)
            .map_or(-1, i32::from),
    }
}

/// The speed history as SVG path commands, `x` one step per value and 1.05 at the bottom.
pub fn graph_path(history: &[f32]) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    for (i, v) in history.iter().enumerate() {
        let start = if i == 0 { "M" } else { " L" };
        let _ = write!(out, "{start} {i} {:.3}", 1.05 - v);
    }
    out
}

#[cfg(test)]
mod tests {
    use saganak_domain::format::DurationUnits;

    use super::*;

    fn f() -> Formats<'static> {
        Formats {
            decimal: '.',
            bits: false,
            units: DurationUnits {
                day: "d",
                hour: "h",
                minute: "m",
                second: "s",
            },
        }
    }

    #[cfg(feature = "torrent")]
    #[test]
    fn a_running_download_goes_by_its_live_figures() {
        let mut d = Download::new("magnet:?", "Film", 0);
        d.downloaded_bytes = 100;
        d.active_ms = 5_000;
        let live = LiveStats {
            downloaded: 180,
            active_ms: 9_000,
            ..LiveStats::default()
        };
        let now = up_to_date(&d, Some(&live));
        assert_eq!((now.downloaded_bytes, now.active_ms), (180, 9_000));
        let resting = up_to_date(&d, None);
        assert_eq!((resting.downloaded_bytes, resting.active_ms), (100, 5_000));
    }

    #[test]
    fn reads_status_codes_from_replies() {
        assert_eq!(http_code_of("HTTP 403 Forbidden"), Some(403));
        assert_eq!(http_code_of("HTTP/1.1 429 Too Many Requests"), Some(429));
        assert_eq!(http_code_of("connection reset"), None);
    }

    #[test]
    fn a_torrents_bar_is_filled_up_to_its_progress() {
        let mut d = Download::new("magnet:?xt=urn:btih:x", "t", 0);
        d.torrent = Some(saganak_domain::torrent::TorrentSpec::default());
        d.total_bytes = Some(200);
        d.downloaded_bytes = 150;
        d.status = Status::Paused;
        let detail = build(&d, None, &f(), Instant::now());
        assert_eq!(detail.segments, vec![(0.0, 0.75, false)]);
        assert_eq!(detail.percent, "75%");
    }

    #[test]
    fn parts_are_grouped_by_what_they_are_doing() {
        let mut d = Download::new("https://x/f", "f.bin", 0);
        d.total_bytes = Some(300);
        d.probed = true;
        d.resume_support = ResumeSupport::Supported;
        d.status = Status::Downloading;
        let now = Instant::now();
        let t = |start, end, position, state| ThreadStats {
            segment: SegmentState {
                start,
                end: Some(end),
                position,
            },
            speed: 2048,
            state,
            error: None,
            retry_at: None,
            worker: Some(0),
            source: None,
        };
        let live = LiveStats {
            downloaded: 150,
            total: Some(300),
            threads: vec![
                t(0, 99, 100, ThreadState::Done),
                t(100, 199, 150, ThreadState::Receiving),
                t(200, 299, 200, ThreadState::Idle),
            ],
            ..LiveStats::default()
        };
        let detail = build(&d, Some(&live), &f(), now);
        assert_eq!(detail.percent, "50%");
        let p = detail.parts.unwrap_or_default();
        assert_eq!((p.done, p.receiving, p.waiting_total), (1, 1, 1));
        assert_eq!(p.working[0].index, 2);
        assert_eq!(p.working[0].value, "2.00 KB/s");
        assert!((p.working[0].fraction - 0.5).abs() < 1e-6);
        assert_eq!(p.waiting[0].state, 5);
        assert_eq!(p.done_bytes, "100 B");
    }

    #[test]
    fn parts_name_their_source_when_there_are_several() {
        let mut d = Download::new("https://x/f", "f.bin", 0);
        d.total_bytes = Some(200);
        d.status = Status::Downloading;
        let thread = |start, source| ThreadStats {
            segment: SegmentState {
                start,
                end: Some(start + 99),
                position: start + 10,
            },
            speed: 1024,
            state: ThreadState::Receiving,
            error: None,
            retry_at: None,
            worker: Some(0),
            source: Some(source),
        };
        let source = |host: &str, unused| SourceStats {
            host: host.into(),
            connections: 1,
            speed: 1024,
            downloaded: 10,
            unused,
            error: Some("HTTP 503".into()),
            ..SourceStats::default()
        };
        let mut live = LiveStats {
            threads: vec![thread(0, 0), thread(100, 2)],
            sources: vec![source("a.org", false), source("b.org", true), source("a.org", false)],
            server_limit: 2,
            ..LiveStats::default()
        };
        let detail = build(&d, Some(&live), &f(), Instant::now());
        assert_eq!(detail.server_limit, 0, "each source tells its own limit");
        let p = detail.parts.unwrap_or_default();
        let names: Vec<&str> = p.working.iter().map(|w| w.source.as_str()).collect();
        assert_eq!(names, ["a.org (1)", "a.org (2)"]);
        assert_eq!(p.sources.len(), 3);
        assert_eq!(
            (p.sources[0].error.as_str(), p.sources[1].error.as_str()),
            ("", "HTTP 503")
        );
        live.sources[1].removed = true;
        live.sources[2].removed = true;
        let p = build(&d, Some(&live), &f(), Instant::now()).parts.unwrap_or_default();
        assert!(p.sources.is_empty() && p.working[0].source.is_empty());
    }

    #[test]
    fn sources_are_sorted_by_what_they_show() {
        let source = |host: &str, connections, got, rate| SourceLine {
            host: host.into(),
            connections,
            got,
            rate,
            unused: rate.is_none(),
            ..SourceLine::default()
        };
        let own = [
            source("b.example", 2, 10, Some(50)),
            source("A.example", 0, 30, None),
            source("c.example", 5, 20, Some(40)),
        ];
        let order = |column, descending| {
            let mut rows = own.clone();
            sort_sources(&mut rows, Order { column, descending });
            rows.iter().map(|s| s.host[..1].to_owned()).collect::<String>()
        };
        assert_eq!(order(crate::order::OWN, false), "bAc");
        assert_eq!((order(0, false), order(0, true)), ("Abc".into(), "cbA".into()));
        assert_eq!((order(1, true), order(1, false)), ("cbA".into(), "bcA".into()));
        assert_eq!((order(2, true), order(2, false)), ("Acb".into(), "bcA".into()));
        assert_eq!((order(3, true), order(3, false)), ("bcA".into(), "cbA".into()));
    }

    #[test]
    fn connections_are_sorted_by_what_they_show() {
        let part = |index, got, fraction, speed, state| Part {
            index,
            got,
            fraction,
            speed,
            state,
            known: true,
            ..Part::default()
        };
        let mut rows = [
            part(1, 500, 0.25, 0, 1),
            part(2, 900, 0.1, 70, 0),
            part(3, 20, 0.9, 90, 0),
            part(4, 0, 0.0, 0, 7),
            part(5, 20, 0.5, 80, 0),
        ];
        let mut order = |by, descending| {
            sort_parts(&mut rows, by, descending);
            rows.iter().map(|p| p.index).collect::<Vec<_>>()
        };
        assert_eq!(order(PartSort::Speed, true), [3, 5, 2, 1, 4]);
        assert_eq!(order(PartSort::Speed, false), [2, 5, 3, 1, 4]);
        assert_eq!(order(PartSort::Downloaded, true), [2, 1, 3, 5, 4]);
        assert_eq!(order(PartSort::Downloaded, false), [3, 5, 1, 2, 4]);
        assert_eq!(order(PartSort::Progress, true), [3, 5, 1, 2, 4]);
        assert_eq!(order(PartSort::Progress, false), [2, 1, 5, 3, 4]);
        assert_eq!(order(PartSort::Number, true), [5, 4, 3, 2, 1]);
        assert_eq!(order(PartSort::Number, false), [1, 2, 3, 4, 5]);
    }

    #[test]
    fn merge_shows_media_time_while_muxing() {
        let m = MergeProgress {
            stage: MergeStage::Muxing,
            stages: vec![MergeStage::Joining, MergeStage::Muxing, MergeStage::Saving],
            done: 754_000,
            total: 2_712_000,
            speed: 0,
            eta: Some(30),
            elapsed_ms: 12_000,
            output_bytes: 0,
            factor: 4.25,
            audio_tracks: 2,
            subtitles: 1,
        };
        let out = merge(&m, &f());
        assert_eq!(
            (out.step, out.percent.as_str(), out.amount.as_str()),
            (2, "27%", "12:34 / 45:12")
        );
        assert_eq!(out.factor, "4.2");
    }
}
