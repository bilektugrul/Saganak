use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use jiff::Zoned;
use jiff::civil::Date;
use saganak_domain::download::Download;
use saganak_domain::stats::{self, FileRow, StatsInput, StatsPeriod, StatsReport, TrafficRow, domain_of};
use saganak_engine::now_ms;
use saganak_store::Database;
use tokio::sync::watch;

const FLUSH_INTERVAL: Duration = Duration::from_secs(10);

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
        self.inner.pending.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn add_bytes(&self, url: &str, bytes: u64, speed: u64) {
        if bytes == 0 && speed == 0 {
            return;
        }
        let mut pending = self.pending();
        let moved = pending.entry(this_hour(url)).or_default();
        moved.down += bytes;
        moved.peak = moved.peak.max(speed);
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

    pub fn file_finished(&self, download: &Download, completed: bool) {
        let row = FileRow {
            name: download.file_name.clone(),
            domain: domain_of(&download.url),
            category: download.category().to_string(),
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
        let mut pending = inner.pending.lock().unwrap_or_else(PoisonError::into_inner);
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
