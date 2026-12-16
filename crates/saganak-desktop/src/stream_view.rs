//! The stream manager's and mirror details' figures, worked out from the service's track views.

use std::collections::BTreeMap;

use saganak_domain::format;
use saganak_service::StreamTrackView;
use saganak_stream::{SegmentStatus, StreamSegmentInfo, StreamSourceInfo};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Filter {
    All,
    Downloaded,
    Waiting,
    Failed,
}

impl Filter {
    pub const fn from_index(i: i32) -> Self {
        match i {
            1 => Self::Downloaded,
            2 => Self::Waiting,
            3 => Self::Failed,
            _ => Self::All,
        }
    }

    fn keeps(self, s: &StreamSegmentInfo) -> bool {
        match self {
            Self::All => true,
            Self::Downloaded => downloaded(s.status),
            Self::Waiting => waiting(s.status),
            Self::Failed => failed_or_skipped(s.status),
        }
    }
}

const fn downloaded(s: SegmentStatus) -> bool {
    matches!(s, SegmentStatus::Done | SegmentStatus::Merged)
}

const fn waiting(s: SegmentStatus) -> bool {
    matches!(s, SegmentStatus::Pending | SegmentStatus::Downloading)
}

const fn failed_or_skipped(s: SegmentStatus) -> bool {
    matches!(s, SegmentStatus::Failed | SegmentStatus::Skipped)
}

/// 0 pending, 1 downloading, 2 downloaded, 3 merged, 4 failed, 5 skipped.
pub const fn status_code(s: SegmentStatus) -> i32 {
    match s {
        SegmentStatus::Pending => 0,
        SegmentStatus::Downloading => 1,
        SegmentStatus::Done => 2,
        SegmentStatus::Merged => 3,
        SegmentStatus::Failed => 4,
        SegmentStatus::Skipped => 5,
    }
}

/// Writes seconds as "1:02:05" or "22:59".
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub fn clock(seconds: f64) -> String {
    let t = seconds.max(0.0) as u64;
    let (h, m, s) = (t / 3600, t % 3600 / 60, t % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// The segment's place in its track, from 0.
    pub index: usize,
    pub range: String,
    pub status: i32,
    pub error: String,
    pub source: String,
    pub bytes: String,
}

/// A stretch of the timeline where neighbouring segments share a state.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub start: f32,
    pub width: f32,
    pub status: i32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Summary {
    pub total: usize,
    pub done: usize,
    pub waiting: usize,
    pub failed: usize,
    pub skipped: usize,
    pub duration: String,
    pub bytes: String,
    pub runs: Vec<Run>,
}

/// The track's own name for its tab; empty when the interface should use "Video" or "Audio N".
pub fn label(t: &StreamTrackView) -> String {
    if t.audio {
        t.name.clone().or_else(|| t.language.clone()).unwrap_or_default()
    } else {
        String::new()
    }
}

/// The failed segments over every track and their combined length in seconds.
pub fn failed_total(tracks: &[StreamTrackView]) -> (usize, f64) {
    tracks
        .iter()
        .flat_map(|t| &t.segments)
        .filter(|s| s.status == SegmentStatus::Failed)
        .fold((0, 0.0), |(n, d), s| (n + 1, d + s.duration))
}

#[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
pub fn summary(segments: &[StreamSegmentInfo], decimal: char) -> Summary {
    let mut sum = Summary {
        total: segments.len(),
        ..Summary::default()
    };
    for s in segments {
        match s.status {
            SegmentStatus::Done | SegmentStatus::Merged => sum.done += 1,
            SegmentStatus::Failed => sum.failed += 1,
            SegmentStatus::Skipped => sum.skipped += 1,
            SegmentStatus::Pending | SegmentStatus::Downloading => sum.waiting += 1,
        }
    }
    let duration: f64 = segments.iter().map(|s| s.duration).sum();
    let bytes: u64 = segments.iter().map(|s| s.bytes).sum();
    sum.duration = clock(duration);
    sum.bytes = if bytes > 0 {
        format::bytes(bytes, decimal)
    } else {
        String::new()
    };
    let timed = duration > 0.0;
    let whole = if timed { duration } else { segments.len() as f64 };
    let mut at = 0.0;
    for s in segments {
        let width = if timed { s.duration } else { 1.0 };
        let status = status_code(s.status);
        match sum.runs.last_mut() {
            Some(run) if run.status == status => run.width += (width / whole) as f32,
            _ => sum.runs.push(Run {
                start: (at / whole) as f32,
                width: (width / whole) as f32,
                status,
            }),
        }
        at += width;
    }
    sum.runs.retain(|r| r.status != 0);
    sum
}

pub fn rows(segments: &[StreamSegmentInfo], filter: Filter, decimal: char) -> Vec<Row> {
    segments
        .iter()
        .filter(|s| filter.keeps(s))
        .map(|s| Row {
            index: s.index,
            range: format!("{} – {}", clock(s.start), clock(s.start + s.duration)),
            status: status_code(s.status),
            error: s.error.clone().unwrap_or_else(|| "?".to_owned()),
            source: s.source.clone().unwrap_or_default(),
            bytes: if s.bytes > 0 {
                format::bytes(s.bytes, decimal)
            } else {
                String::new()
            },
        })
        .collect()
}

/// Which segment of the track lies at `fraction` of the timeline.
#[allow(clippy::cast_precision_loss)]
pub fn segment_at(segments: &[StreamSegmentInfo], fraction: f32) -> Option<usize> {
    let duration: f64 = segments.iter().map(|s| s.duration).sum();
    let timed = duration > 0.0;
    let goal = f64::from(fraction.clamp(0.0, 1.0)) * if timed { duration } else { segments.len() as f64 };
    let mut at = 0.0;
    segments.iter().position(|s| {
        at += if timed { s.duration } else { 1.0 };
        at >= goal
    })
}

pub fn filter_counts(segments: &[StreamSegmentInfo]) -> [usize; 4] {
    [Filter::All, Filter::Downloaded, Filter::Waiting, Filter::Failed]
        .map(|f| segments.iter().filter(|s| f.keeps(s)).count())
}

/// Every server over all tracks, busiest first.
pub fn sources(tracks: &[StreamTrackView]) -> Vec<StreamSourceInfo> {
    let mut by_host: BTreeMap<&str, StreamSourceInfo> = BTreeMap::new();
    for s in tracks.iter().flat_map(|t| &t.sources) {
        by_host
            .entry(&s.host)
            .and_modify(|m| {
                m.segments += s.segments;
                m.bytes += s.bytes;
                m.active += s.active;
                m.refused += s.refused;
                m.errors += s.errors;
                if m.last_error.is_none() {
                    m.last_error.clone_from(&s.last_error);
                }
                m.waiting = m.waiting.max(s.waiting);
                m.limit = m.limit.min(s.limit);
                m.interval_ms = m.interval_ms.max(s.interval_ms);
            })
            .or_insert_with(|| s.clone());
    }
    let mut list: Vec<_> = by_host.into_values().collect();
    list.sort_by(|a, b| b.segments.cmp(&a.segments).then_with(|| a.host.cmp(&b.host)));
    list
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[allow(clippy::cast_precision_loss)]
    fn seg(index: usize, status: SegmentStatus) -> StreamSegmentInfo {
        StreamSegmentInfo {
            index,
            start: index as f64 * 10.0,
            duration: 10.0,
            status,
            bytes: 1024,
            error: None,
            source: Some("a.example".into()),
        }
    }

    #[test]
    fn timeline_merges_neighbours_and_drops_pending() {
        use SegmentStatus::{Done, Failed, Pending};
        let segments = [seg(0, Done), seg(1, Done), seg(2, Failed), seg(3, Pending)];
        let s = summary(&segments, '.');
        assert_eq!((s.done, s.failed, s.waiting, s.duration.as_str()), (2, 1, 1, "0:40"));
        assert_eq!(s.runs.len(), 2);
        assert!((s.runs[0].width - 0.5).abs() < 1e-6);
        assert!((s.runs[1].start - 0.5).abs() < 1e-6);
        assert_eq!(segment_at(&segments, 0.6), Some(2));
        assert_eq!(filter_counts(&segments), [4, 2, 1, 1]);
        assert_eq!(rows(&segments, Filter::Failed, '.')[0].range, "0:20 – 0:30");
    }

    #[test]
    fn sources_add_up_over_tracks() {
        let source = |host: &str, segments, limit| StreamSourceInfo {
            host: host.into(),
            segments,
            bytes: 10,
            active: 1,
            refused: 0,
            errors: 0,
            last_error: None,
            waiting: Duration::ZERO,
            limit,
            interval_ms: 0,
        };
        let track = |sources| StreamTrackView {
            audio: false,
            name: None,
            language: None,
            segments: vec![],
            sources,
        };
        let list = sources(&[
            track(vec![source("b", 3, 8), source("a", 1, 8)]),
            track(vec![source("b", 2, 4)]),
        ]);
        assert_eq!(list[0].host, "b");
        assert_eq!((list[0].segments, list[0].limit, list[0].active), (5, 4, 2));
        assert_eq!(clock(3725.0), "1:02:05");
    }
}
