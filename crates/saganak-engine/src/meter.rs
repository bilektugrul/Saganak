use std::collections::VecDeque;

/// Speed over a sliding window. Times are milliseconds from any fixed start.
#[derive(Debug)]
pub struct SpeedMeter {
    window_ms: u64,
    samples: VecDeque<(u64, u64)>,
}

impl SpeedMeter {
    pub fn new(window_ms: u64) -> Self {
        Self {
            window_ms,
            samples: VecDeque::new(),
        }
    }

    /// Records the running total and returns bytes per second.
    pub fn sample(&mut self, total_bytes: u64, now_ms: u64) -> u64 {
        self.samples.push_back((now_ms, total_bytes));
        while self.samples.len() > 2 && self.samples.front().is_some_and(|(t, _)| now_ms - t > self.window_ms) {
            self.samples.pop_front();
        }
        let Some(&(t0, b0)) = self.samples.front() else {
            return 0;
        };
        let dt = now_ms.saturating_sub(t0);
        if self.samples.len() < 2 || dt == 0 {
            return 0;
        }
        total_bytes.saturating_sub(b0) * 1000 / dt
    }

    pub fn reset(&mut self) {
        self.samples.clear();
    }
}

impl Default for SpeedMeter {
    fn default() -> Self {
        Self::new(3_000)
    }
}

/// Seconds left; `None` when it can't be told.
pub fn eta_seconds(remaining: Option<u64>, speed: u64) -> Option<u64> {
    remaining.filter(|_| speed > 0).map(|r| r.div_ceil(speed))
}

/// Notices a server slowing a download down over time. When the average over `window_ms` stays below `drop_ratio` of
/// the best average for `sustain_ms`, it reports once; it reports again if the speed halves after that. Slowdowns of
/// our own making (a speed limit, a ban, waiting for the network) are passed as `excluded`.
#[derive(Debug)]
pub struct SlowdownDetector {
    window_ms: u64,
    sustain_ms: u64,
    drop_ratio: f64,
    min_peak: u64,
    samples: VecDeque<(u64, u64)>,
    peak: u64,
    low_since: Option<u64>,
    warned_at: Option<u64>,
}

/// The best average seen and the current one, in bytes per second.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slowdown {
    pub peak: u64,
    pub current: u64,
}

impl Default for SlowdownDetector {
    fn default() -> Self {
        Self::new(20_000, 30_000, 0.4, 256 * 1024)
    }
}

impl SlowdownDetector {
    pub fn new(window_ms: u64, sustain_ms: u64, drop_ratio: f64, min_peak: u64) -> Self {
        Self {
            window_ms,
            sustain_ms,
            drop_ratio,
            min_peak,
            samples: VecDeque::new(),
            peak: 0,
            low_since: None,
            warned_at: None,
        }
    }

    #[allow(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss
    )]
    pub fn sample(&mut self, speed: u64, now_ms: u64, excluded: bool) -> Option<Slowdown> {
        if excluded {
            self.samples.clear();
            self.low_since = None;
            return None;
        }
        self.samples.push_back((now_ms, speed));
        while self.samples.front().is_some_and(|(t, _)| now_ms - t > self.window_ms) {
            self.samples.pop_front();
        }
        let first = self.samples.front().map_or(now_ms, |(t, _)| *t);
        if now_ms - first < self.window_ms * 3 / 4 {
            return None;
        }
        let average = self.samples.iter().map(|(_, s)| s).sum::<u64>() / self.samples.len() as u64;
        self.peak = self.peak.max(average);
        let threshold = self
            .warned_at
            .map_or((self.peak as f64 * self.drop_ratio) as u64, |w| w / 2);
        if self.peak < self.min_peak || average >= threshold {
            self.low_since = None;
            return None;
        }
        let since = *self.low_since.get_or_insert(now_ms);
        if now_ms - since < self.sustain_ms {
            return None;
        }
        self.low_since = None;
        self.warned_at = Some(average);
        Some(Slowdown {
            peak: self.peak,
            current: average,
        })
    }

    pub fn reset(&mut self) {
        self.samples.clear();
        self.low_since = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1024 * 1024;

    #[test]
    fn speed_and_eta() {
        let mut meter = SpeedMeter::default();
        assert_eq!(meter.sample(0, 0), 0);
        assert_eq!(meter.sample(1000, 500), 2000);
        assert_eq!(eta_seconds(Some(4001), 2000), Some(3));
        assert_eq!(eta_seconds(None, 2000), None);
        assert_eq!(eta_seconds(Some(1), 0), None);
    }

    fn feed(d: &mut SlowdownDetector, speed: u64, from: u64, to: u64) -> Vec<Slowdown> {
        (from..to)
            .step_by(1000)
            .filter_map(|t| d.sample(speed, t, false))
            .collect()
    }

    #[test]
    fn warns_once_on_a_sustained_drop_and_again_when_it_halves() {
        let mut d = SlowdownDetector::default();
        assert_eq!(feed(&mut d, 10 * MB, 0, 60_000), Vec::<Slowdown>::new());
        let first = feed(&mut d, MB, 60_000, 140_000);
        assert_eq!(first.len(), 1);
        assert!(first[0].peak >= 9 * MB);
        assert_eq!(feed(&mut d, MB, 140_000, 200_000), Vec::<Slowdown>::new());
        assert_eq!(feed(&mut d, MB / 4, 200_000, 280_000).len(), 1);
    }

    #[test]
    fn our_own_slowdowns_are_ignored() {
        let mut d = SlowdownDetector::default();
        feed(&mut d, 10 * MB, 0, 60_000);
        let warned = (60_000..140_000)
            .step_by(1000)
            .filter_map(|t| d.sample(MB, t, true))
            .count();
        assert_eq!(warned, 0);
    }
}
