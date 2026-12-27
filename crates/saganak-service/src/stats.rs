use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use jiff::Zoned;
use saganak_domain::download::Download;
use saganak_domain::files::FileCategory;
use saganak_domain::log::{LogCategory, LogLevel};
use saganak_domain::settings::Settings;
use saganak_domain::stats::{self, FileRow, StatsInput, StatsPeriod, StatsReport, TrafficRow, domain_of};
use saganak_engine::now_ms;
use saganak_store::Database;
use tokio::sync::watch;

use crate::backup::StatsRows;
use crate::logger::Logger;
use crate::service::lock;

/// More than any row of a backup can really hold.
const MOST: u64 = 1 << 50;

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
    /// Files that ended and aren't written yet.
    files: Mutex<Vec<FileRow>>,
    overall: Mutex<Overall>,
    /// Held while the pending rows go to the database, so nobody reads in between.
    writing: Mutex<()>,
    /// The last write failed and was logged.
    failing: AtomicBool,
    log: Logger,
    settings: watch::Receiver<Settings>,
    version: watch::Sender<u64>,
}

/// Gathers traffic in memory and writes it every few seconds; keeps a row for every finished download.
#[derive(Clone)]
pub struct StatsRecorder {
    inner: Arc<Inner>,
}

impl StatsRecorder {
    /// Must be called inside a Tokio runtime.
    pub fn start(db: Arc<Database>, log: Logger, settings: watch::Receiver<Settings>) -> Self {
        let inner = Arc::new(Inner {
            db,
            pending: Mutex::default(),
            files: Mutex::default(),
            writing: Mutex::default(),
            failing: AtomicBool::new(false),
            log,
            settings,
            overall: Mutex::new(Overall {
                since: Instant::now(),
                bytes: 0,
            }),
            version: watch::Sender::new(0),
        });
        let weak = Arc::downgrade(&inner);
        tokio::spawn(async move {
            let mut day = Zoned::now().date();
            loop {
                tokio::time::sleep(FLUSH_INTERVAL).await;
                let Some(inner) = weak.upgrade() else { return };
                let wrote = flush(&inner);
                let today = Zoned::now().date();
                if wrote || today != day {
                    day = today;
                    announce(&inner);
                }
            }
        });
        Self { inner }
    }

    fn pending(&self) -> MutexGuard<'_, HashMap<(i64, String), Moved>> {
        lock(&self.inner.pending)
    }

    fn recording(&self) -> bool {
        self.inner.settings.borrow().stats_record
    }

    /// `speed` is this download's own; the peak is the higher of it and the speed of all together.
    pub fn add_bytes(&self, url: &str, bytes: u64, speed: u64) {
        if (bytes == 0 && speed == 0) || !self.recording() {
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
        if bytes > 0 && self.recording() {
            self.pending().entry(this_hour(url)).or_default().up += bytes;
        }
    }

    pub fn flush(&self) {
        if flush(&self.inner) {
            announce(&self.inner);
        }
    }

    pub fn file_finished(&self, download: &Download, category: FileCategory, completed: bool) {
        if !self.recording() {
            return;
        }
        let row = FileRow {
            id: 0,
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
        lock(&self.inner.files).push(row);
        self.flush();
    }

    pub(crate) fn export(&self) -> StatsRows {
        flush(&self.inner);
        let db = self.inner.db.stats();
        StatsRows {
            traffic: db.traffic(i64::MIN, i64::MAX).unwrap_or_default(),
            files: db.files(i64::MIN, i64::MAX).unwrap_or_default(),
        }
    }

    /// Adds what a backup holds to what is here, leaving out rows with an impossible time or size.
    pub(crate) fn import(&self, rows: StatsRows) {
        let StatsRows { mut traffic, mut files } = rows;
        let hours = stats::EARLIEST_HOUR..=now_ms() / 3_600_000 + 24;
        let fits = |n: u64| n <= MOST;
        traffic.retain(|r| hours.contains(&r.hour) && fits(r.bytes) && fits(r.uploaded) && fits(r.peak));
        files.retain(|f| hours.contains(&f.finished_at.div_euclid(3_600_000)) && fits(f.size) && fits(f.active_ms));
        let _writing = lock(&self.inner.writing);
        if let Err(e) = self.inner.db.stats().merge(&traffic, &files) {
            say_failed(&self.inner.log, &e.to_string());
        }
        announce(&self.inner);
    }

    /// Takes one finished file out; its traffic stays.
    pub fn delete_file(&self, id: i64) {
        let _ = self.inner.db.stats().delete_file(id);
        announce(&self.inner);
    }

    pub fn clear(&self) {
        let _writing = lock(&self.inner.writing);
        self.pending().clear();
        lock(&self.inner.files).clear();
        let _ = self.inner.db.stats().clear();
        announce(&self.inner);
    }

    /// Goes up with every write but a report's own, and at midnight; the statistics screen refreshes when it changes.
    pub fn version(&self) -> watch::Receiver<u64> {
        self.inner.version.subscribe()
    }

    pub fn report(&self, period: StatsPeriod) -> StatsReport {
        // Not announced, or every report would ask for the next one.
        flush(&self.inner);
        let db = self.inner.db.stats();
        // A clock that was ahead may have left hours still to come.
        let first = db.first_hour().ok().flatten().map(|h| h.min(now_ms() / 3_600_000));
        let range = stats::range(period, &Zoned::now(), first);
        let (start, end) = (
            range.start.timestamp().as_millisecond(),
            range.end.timestamp().as_millisecond(),
        );
        let hour = |ms: i64| (ms + 3_599_999).div_euclid(3_600_000);
        let traffic = db.traffic(hour(start), hour(end)).unwrap_or_default();
        // Up to the end of the day, or a file that ended this very millisecond would be missing.
        let day_end = range.chart_end.timestamp().as_millisecond();
        let files = db.files(start, day_end).unwrap_or_default();
        stats::build(
            period,
            &range,
            StatsInput {
                traffic: &traffic,
                files: &files,
                totals: db.totals().unwrap_or_default(),
                first_hour: first,
            },
        )
    }
}

fn this_hour(url: &str) -> (i64, String) {
    (now_ms() / 3_600_000, domain_of(url))
}

/// Puts rows that couldn't be written back with what came meanwhile.
fn put_back(pending: &mut HashMap<(i64, String), Moved>, rows: Vec<TrafficRow>) {
    for r in rows {
        let moved = pending.entry((r.hour, r.domain)).or_default();
        moved.down += r.bytes;
        moved.up += r.uploaded;
        moved.peak = moved.peak.max(r.peak);
    }
}

fn announce(inner: &Inner) {
    inner.version.send_modify(|v| *v += 1);
}

fn say_failed(log: &Logger, error: &str) {
    log.say(
        LogLevel::Error,
        LogCategory::Storage,
        None,
        "log_stats_failed",
        &[],
        Some(error),
    );
}

/// Writes what is pending and tells whether there was anything; what can't be written is kept for the next time.
fn flush(inner: &Inner) -> bool {
    let _writing = lock(&inner.writing);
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
    let mut files = std::mem::take(&mut *lock(&inner.files));
    if rows.is_empty() && files.is_empty() {
        return false;
    }
    let stats = inner.db.stats();
    let mut error = stats.add_traffic(&rows).err();
    if error.is_some() {
        put_back(&mut lock(&inner.pending), rows);
    }
    let written = files
        .iter()
        .take_while(|file| match stats.record_file(file) {
            Ok(()) => true,
            Err(e) => {
                error = Some(e);
                false
            }
        })
        .count();
    files.drain(..written);
    lock(&inner.files).splice(0..0, files);
    match error {
        Some(e) if !inner.failing.swap(true, Ordering::Relaxed) => say_failed(&inner.log, &e.to_string()),
        Some(_) => {}
        None => inner.failing.store(false, Ordering::Relaxed),
    }
    true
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

    fn recorder() -> (StatsRecorder, Arc<Database>) {
        let db = Arc::new(Database::open_in_memory().unwrap());
        let log = Logger::start(Arc::clone(&db), saganak_i18n::Texts::new("en"), false);
        let settings = watch::Sender::new(Settings::default()).subscribe();
        (StatsRecorder::start(Arc::clone(&db), log, settings), db)
    }

    #[tokio::test]
    async fn a_report_doesnt_ask_for_the_next_one() {
        let (stats, _db) = recorder();
        let version = stats.version();
        stats.add_bytes("https://a.com/f", 10, 0);
        assert_eq!(stats.report(StatsPeriod::Today).bytes, 10);
        assert!(!version.has_changed().unwrap());
        stats.add_bytes("https://a.com/f", 5, 0);
        stats.flush();
        assert!(version.has_changed().unwrap());
        assert_eq!(stats.report(StatsPeriod::Today).bytes, 15);
    }

    #[tokio::test]
    async fn hours_still_to_come_leave_the_chart_a_bar() {
        let (stats, db) = recorder();
        let ahead = TrafficRow {
            hour: now_ms() / 3_600_000 + 24 * 90,
            domain: "a.com".into(),
            bytes: 1,
            uploaded: 0,
            peak: 0,
        };
        db.stats().add_traffic(&[ahead]).unwrap();
        let report = stats.report(StatsPeriod::All);
        assert_eq!(report.buckets.len(), 1);
    }

    #[tokio::test]
    async fn the_next_file_takes_a_deleted_record() {
        let (stats, _db) = recorder();
        stats.add_bytes("https://a.com/f", 10, 0);
        for size in [5, 9] {
            let mut d = Download::new("https://a.com/f", format!("{size}.bin"), 1);
            d.id = saganak_domain::download::DownloadId(size);
            d.total_bytes = Some(size.unsigned_abs());
            stats.file_finished(&d, FileCategory::Other, true);
        }
        let largest = stats.report(StatsPeriod::Today).largest.unwrap();
        assert_eq!(largest.name, "9.bin");
        stats.delete_file(largest.id);
        let report = stats.report(StatsPeriod::Today);
        assert_eq!((report.largest.unwrap().name.as_str(), report.bytes), ("5.bin", 10));
    }

    #[tokio::test]
    async fn impossible_rows_of_a_backup_are_left_out() {
        let (stats, _db) = recorder();
        let now = now_ms();
        let hour = |hour, bytes| TrafficRow {
            hour,
            domain: "a.com".into(),
            bytes,
            uploaded: 0,
            peak: 0,
        };
        let file = |finished_at, size| FileRow {
            id: 0,
            name: "f".into(),
            domain: "a.com".into(),
            category: "OTHER".into(),
            size,
            active_ms: 0,
            completed: true,
            finished_at,
            download_id: None,
        };
        let this = now / 3_600_000;
        stats.import(StatsRows {
            traffic: vec![
                hour(this, 7),
                hour(this - 1, u64::MAX),
                hour(0, 1),
                hour(i64::MAX, 1),
                hour(i64::MIN, 1),
            ],
            files: vec![file(now, 3), file(now, u64::MAX), file(0, 1), file(i64::MAX, 1)],
        });
        let report = stats.report(StatsPeriod::All);
        assert_eq!((report.bytes, report.all_time_bytes, report.all_time_files), (7, 7, 1));
    }

    #[test]
    fn rows_put_back_join_what_came_meanwhile() {
        let mut pending = HashMap::from([(
            (7, "a.com".to_owned()),
            Moved {
                down: 10,
                up: 1,
                peak: 30,
            },
        )]);
        let row = |domain: &str| TrafficRow {
            hour: 7,
            domain: domain.into(),
            bytes: 100,
            uploaded: 5,
            peak: 20,
        };
        put_back(&mut pending, vec![row("a.com"), row("b.com")]);
        let of = |domain: &str| {
            let m = &pending[&(7, domain.to_owned())];
            (m.down, m.up, m.peak)
        };
        assert_eq!((of("a.com"), of("b.com")), ((110, 6, 30), (100, 5, 20)));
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
