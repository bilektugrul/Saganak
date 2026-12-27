/// The saved state of one part of a file. `end` is inclusive and `None` when the size is unknown; `position` is the
/// next byte to write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SegmentState {
    pub start: u64,
    pub end: Option<u64>,
    pub position: u64,
}

impl SegmentState {
    pub const fn new(start: u64, end: Option<u64>) -> Self {
        Self {
            start,
            end,
            position: start,
        }
    }

    pub fn is_done(&self) -> bool {
        self.end.is_some_and(|end| self.position > end)
    }

    pub const fn downloaded(&self) -> u64 {
        self.position.saturating_sub(self.start)
    }

    /// `None` when the end is unknown.
    pub fn remaining(&self) -> Option<u64> {
        self.end.map(|end| (end + 1).saturating_sub(self.position))
    }

    fn encode_into(&self, out: &mut String) {
        use std::fmt::Write;
        let end = self.end.map_or(-1, i128::from);
        let _ = write!(out, "{}:{end}:{}", self.start, self.position);
    }

    fn decode(text: &str) -> Option<Self> {
        let mut parts = text.split(':');
        let start = parts.next()?.parse().ok()?;
        let end: i128 = parts.next()?.parse().ok()?;
        let position = parts.next()?.parse().ok()?;
        if parts.next().is_some() {
            return None;
        }
        let end = if end < 0 { None } else { Some(u64::try_from(end).ok()?) };
        Some(Self { start, end, position })
    }
}

/// `start:end:position;…`, with `-1` for an unknown end.
pub fn encode_all(segments: &[SegmentState]) -> String {
    let mut out = String::with_capacity(segments.len() * 24);
    for (i, segment) in segments.iter().enumerate() {
        if i > 0 {
            out.push(';');
        }
        segment.encode_into(&mut out);
    }
    out
}

/// Skips parts that can't be read.
pub fn decode_all(text: &str) -> Vec<SegmentState> {
    text.split(';')
        .filter(|part| !part.trim().is_empty())
        .filter_map(SegmentState::decode)
        .collect()
}

/// Whether the parts hold every byte of a file of `total` bytes exactly once.
pub fn cover(parts: &[SegmentState], total: u64) -> bool {
    let mut sorted: Vec<&SegmentState> = parts.iter().collect();
    sorted.sort_unstable_by_key(|s| (s.start, s.end));
    let mut next = 0;
    for part in sorted {
        let Some(after) = part.end.and_then(|end| end.checked_add(1)) else {
            return false;
        };
        if part.start != next || after < part.start || !(part.start..=after).contains(&part.position) {
            return false;
        }
        next = after;
    }
    next == total
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_known_and_unknown_ends() {
        let segments = vec![
            SegmentState {
                start: 0,
                end: Some(99),
                position: 100,
            },
            SegmentState {
                start: 100,
                end: None,
                position: 150,
            },
        ];
        let text = encode_all(&segments);
        assert_eq!(text, "0:99:100;100:-1:150");
        assert_eq!(decode_all(&text), segments);
        assert!(segments[0].is_done());
        assert_eq!(segments[1].remaining(), None);
        assert_eq!(segments[1].downloaded(), 50);
    }

    #[test]
    fn parts_cover_a_file_without_gaps_or_overlaps() {
        for (saved, total, covered) in [
            ("0:99:40", 100, true),
            ("0:99:100", 100, true),
            ("0:24:25;25:49:30;50:74:50;75:99:80", 100, true),
            ("50:99:60;0:49:0", 100, true),
            ("0:99:100;100:99:100", 100, true),
            ("0:49:10;60:99:60", 100, false),
            ("0:59:10;50:99:60", 100, false),
            ("0:49:10", 100, false),
            ("0:99:40", 90, false),
            ("0:99:101", 100, false),
            ("0:-1:40", 100, false),
            ("10:99:40", 100, false),
            ("", 100, false),
        ] {
            assert_eq!(cover(&decode_all(saved), total), covered, "{saved:?} of {total}");
        }
    }

    #[test]
    fn ignores_broken_parts() {
        assert_eq!(decode_all("0:9:5;x;1:2;;3:4:5:6").len(), 1);
    }
}
