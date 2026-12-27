use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use jiff::Zoned;
use jiff::civil::Date;
use saganak_domain::download::Download;
use saganak_domain::files::FileCategory;
use saganak_domain::stats::{self, FileRow, StatsInput, StatsPeriod, StatsReport, TrafficRow, domain_of};
use saganak_engine::now_ms;
use saganak_store::Database;
use tokio::sync::watch;

use crate::service::lock;

const FLUSH_INTERVAL: Duration = Duration::from_secs(10);

/// How long the speed of all downloads together is measured before it can become the peak.
const SPEED_WINDOW: Duration = Duration::from_secs(2);

/// The speed of everything together, measured over a window at a time.
struct Overall {
    since: Instant,
    bytes: u64,
}

impl Overall {
    /// The speed when this ends a window, 0 otherwise. The first bytes after a gap only open a window: how long they
    /// took isn't known.
    fn add(&mut self, bytes: u64, now: Instant) -> u64 {
        let took = now.duration_since(self.since);
        if took > SPEED_WINDOW * 2 {
            *self = Self { since: now, bytes: 0 };
            return 0;
        }
        self.bytes += bytes;
        if took < SPEED_WINDOW {
            return 0;
        }
        let ms = u64::try_from(took.as_millis()).unwrap_or(u64::MAX).max(1);
        let speed = self.bytes.saturating_mul(1000) / ms;
        *self = Self { since: now, bytes: 0 };
        speed
    }
}

#[derive(Default)]
struct Moved {
    down: u64,
    up: u64,
    peak: u64,
}

struct Inner {
    db: Arc<Database>,
    /// What moved per (UTC hour, domain) and isn't written yet.
    pending: Mutex<HashMap<(i64, String), Moved>>,
    overall: Mutex<Overall>,
    version: watch::Sender<u64>,
}

/// Gathers traffic in memory and writes it every few seconds; keeps a row for every finished download.
#[derive(Clone)]
pub struct StatsRecorder {
    inner: Arc<Inner>,
}

impl StatsRecorder {
    /// Must be called inside a Tokio runtime.
    pub fn start(db: Arc<Database>) -> Self {
        let inner = Arc::new(Inner {
            db,
            pending: Mutex::default(),
            overall: Mutex::new(Overall {
                since: Instant::now(),
                bytes: 0,
            }),
            version: watch::Sender::new(0),
        });
        let weak = Arc::downgrade(&inner);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(FLUSH_INTERVAL).await;
                let Some(inner) = weak.upgrade() else { return };
                flush(&inner);
            }
        });
        Self { inner }
    }

    fn pending(&self) -> MutexGuard<'_, HashMap<(i64, String), Moved>> {
        lock(&self.inner.pending)
    }

    /// `speed` is this download's own; the peak is the higher of it and the speed of all together.
    pub fn add_bytes(&self, url: &str, bytes: u64, speed: u64) {
        if bytes == 0 && speed == 0 {
            return;
        }
        let overall = lock(&self.inner.overall).add(bytes, Instant::now());
        let mut pending = self.pending();
        let moved = pending.entry(this_hour(url)).or_default();
        moved.down += bytes;
        moved.peak = moved.peak.max(speed).max(overall);
    }

    #[cfg(feature = "torrent")]
    pub fn add_uploaded(&self, url: &str, bytes: u64) {
        if bytes > 0 {
            self.pending().entry(this_hour(url)).or_default().up += bytes;
        }
    }

    pub fn flush(&self) {
        flush(&self.inner);
    }

    pub fn file_finished(&self, download: &Download, category: FileCategory, completed: bool) {
        let row = FileRow {
            name: download.file_name.clone(),
            domain: domain_of(&download.url),
            category: category.to_string(),
            size: if completed {
                download.total_bytes.unwrap_or(0)
            } else {
                download.downloaded_bytes
            },
            active_ms: download.active_ms,
            completed,
            finished_at: now_ms(),
            download_id: Some(download.id.0),
        };
        flush(&self.inner);
        let _ = self.inner.db.stats().record_file(&row);
        self.inner.version.send_modify(|v| *v += 1);
    }

    pub fn clear(&self) {
        self.pending().clear();
        let _ = self.inner.db.stats().clear();
        self.inner.version.send_modify(|v| *v += 1);
    }

    /// Goes up with every write; the statistics screen refreshes when it changes.
    pub fn version(&self) -> watch::Receiver<u64> {
        self.inner.version.subscribe()
    }

    pub fn report(&self, period: StatsPeriod, day: Option<Date>) -> StatsReport {
        flush(&self.inner);
        let db = self.inner.db.stats();
        let first = db.first_hour().ok().flatten();
        let range = stats::range(period, &Zoned::now(), first, day);
        let (start, end) = (
            range.start.timestamp().as_millisecond(),
            range.end.timestamp().as_millisecond(),
        );
        let traffic: Vec<TrafficRow> = db
            .traffic(start / 3_600_000 - 1)
            .unwrap_or_default()
            .into_iter()
            .filter(|r| (start..end).contains(&(r.hour * 3_600_000)))
            .collect();
        let files: Vec<FileRow> = db
            .files(start)
            .unwrap_or_default()
            .into_iter()
            .filter(|f| f.finished_at < end)
            .collect();
        let all_traffic = db.traffic(i64::MIN).unwrap_or_default();
        let all_files = db.files(0).unwrap_or_default();
        stats::build(
            period,
            day.filter(|_| period == StatsPeriod::Day),
            &range,
            StatsInput {
                traffic: &traffic,
                files: &files,
                all_traffic: &all_traffic,
                all_files: &all_files,
                first_hour: first,
            },
        )
    }
}

fn this_hour(url: &str) -> (i64, String) {
    (now_ms() / 3_600_000, domain_of(url))
}

fn flush(inner: &Inner) {
    let rows: Vec<TrafficRow> = {
        let mut pending = lock(&inner.pending);
        pending
            .drain()
            .map(|((hour, domain), moved)| TrafficRow {
                hour,
                domain,
                bytes: moved.down,
                uploaded: moved.up,
                peak: moved.peak,
            })
            .collect()
    };
    if rows.is_empty() {
        return;
    }
    let _ = inner.db.stats().add_traffic(&rows);
    inner.version.send_modify(|v| *v += 1);
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1_000_000;

    fn overall() -> (Overall, Instant) {
        let start = Instant::now();
        (Overall { since: start, bytes: 0 }, start)
    }

    #[test]
    fn downloads_running_together_add_up_to_the_peak() {
        let (mut all, start) = overall();
        let mut speeds = Vec::new();
        for tick in 1..20u64 {
            for source in 0..5 {
                let at = start + Duration::from_millis(tick * 500 + source * 7);
                speeds.push(all.add(10 * MB, at));
            }
        }
        let peak = speeds.into_iter().max().unwrap();
        assert!((90 * MB..=110 * MB).contains(&peak), "{peak}");
    }

    #[test]
    fn bytes_close_together_make_no_peak() {
        let (mut all, start) = overall();
        assert_eq!(all.add(50 * MB, start + Duration::from_millis(500)), 0);
        assert_eq!(all.add(50 * MB, start + Duration::from_millis(501)), 0);
        assert_eq!(all.add(0, start + Duration::from_secs(2)), 50 * MB);
    }

    #[test]
    fn a_long_gap_starts_over() {
        let (mut all, start) = overall();
        all.add(MB, start);
        let later = start + Duration::from_mins(10);
        assert_eq!(all.add(900 * MB, later), 0);
        assert_eq!(all.add(4 * MB, later + Duration::from_secs(2)), 2 * MB);
    }
}
