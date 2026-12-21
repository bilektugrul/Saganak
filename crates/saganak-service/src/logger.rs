use std::collections::HashMap;
use std::fmt::{Display, Write as _};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use regex::Regex;
use saganak_domain::download::{Download, DownloadId};
use saganak_domain::format::{self, DurationUnits};
use saganak_domain::log::{LogCategory, LogEntry, LogFilter, LogLevel};
use saganak_engine::now_ms;
use saganak_i18n::Texts;
use saganak_store::Database;
use tokio::sync::{mpsc, oneshot, watch};

const FLUSH_DELAY: Duration = Duration::from_millis(300);
const MAX_BATCH: usize = 500;
const MERGE_WINDOW_MS: i64 = 10_000;
const PRUNE_EVERY: usize = 500;
const MAX_DETAIL: usize = 4_000;
pub const RETENTION_MS: i64 = 7 * 24 * 3600 * 1000;
pub const MAX_ROWS: u32 = 5_000;

enum Message {
    Entry(LogEntry),
    Flush(oneshot::Sender<()>),
    Clear(Option<DownloadId>, oneshot::Sender<()>),
}

struct Inner {
    tx: mpsc::UnboundedSender<Message>,
    verbose: AtomicBool,
    texts: Texts,
    decimal: char,
    version: watch::Sender<u64>,
    db: Arc<Database>,
}

/// The app log. `log` doesn't block: one writer gathers records and writes them in batches; the same message for
/// the same download again within a short while raises a repeat counter instead of adding a line.
#[derive(Clone)]
pub struct Logger {
    inner: Arc<Inner>,
}

struct Seen {
    row: i64,
    last: i64,
}

impl Logger {
    /// Must be called inside a Tokio runtime.
    pub fn start(db: Arc<Database>, texts: Texts, verbose: bool) -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        let decimal = if texts.language() == "tr" { ',' } else { '.' };
        let inner = Arc::new(Inner {
            tx,
            verbose: AtomicBool::new(verbose),
            texts,
            decimal,
            version: watch::Sender::new(0),
            db,
        });
        tokio::spawn(write_loop(Arc::clone(&inner), rx));
        Self { inner }
    }

    pub fn set_verbose(&self, verbose: bool) {
        self.inner.verbose.store(verbose, Ordering::Relaxed);
    }

    pub fn texts(&self) -> &Texts {
        &self.inner.texts
    }

    pub fn text(&self, key: &str, args: &[&dyn Display]) -> String {
        self.inner.texts.get(key, args)
    }

    pub fn decimal(&self) -> char {
        self.inner.decimal
    }

    pub fn bytes(&self, value: u64) -> String {
        format::bytes(value, self.inner.decimal)
    }

    pub fn duration(&self, seconds: u64) -> String {
        let t = &self.inner.texts;
        let (day, hour, minute, second) = (
            t.get("unit_day", &[]),
            t.get("unit_hour", &[]),
            t.get("unit_minute", &[]),
            t.get("unit_second", &[]),
        );
        format::duration(
            seconds,
            DurationUnits {
                day: &day,
                hour: &hour,
                minute: &minute,
                second: &second,
            },
        )
    }

    /// Milliseconds as seconds with one decimal ("1.5").
    #[allow(clippy::cast_precision_loss)]
    pub fn seconds(&self, ms: u64) -> String {
        let text = format!("{:.1}", ms as f64 / 1000.0);
        if self.inner.decimal == '.' {
            text
        } else {
            text.replace('.', &self.inner.decimal.to_string())
        }
    }

    pub fn log(
        &self,
        level: LogLevel,
        category: LogCategory,
        download: Option<&Download>,
        message: &str,
        detail: Option<&str>,
    ) {
        if level == LogLevel::Debug && !self.inner.verbose.load(Ordering::Relaxed) {
            return;
        }
        let entry = LogEntry {
            id: 0,
            time: now_ms(),
            level,
            category,
            download_id: download.map(|d| d.id),
            title: download.map(|d| d.file_name.clone()),
            message: mask(message),
            detail: detail.map(|d| mask(d).chars().take(MAX_DETAIL).collect()),
            repeat: 1,
        };
        let _ = self.inner.tx.send(Message::Entry(entry));
    }

    /// Logs the text for `key`.
    pub fn say(
        &self,
        level: LogLevel,
        category: LogCategory,
        download: Option<&Download>,
        key: &str,
        args: &[&dyn Display],
        detail: Option<&str>,
    ) {
        if level == LogLevel::Debug && !self.inner.verbose.load(Ordering::Relaxed) {
            return;
        }
        self.log(level, category, download, &self.text(key, args), detail);
    }

    /// Waits until everything logged so far is written.
    pub async fn flush(&self) {
        let (tx, rx) = oneshot::channel();
        if self.inner.tx.send(Message::Flush(tx)).is_ok() {
            let _ = rx.await;
        }
    }

    pub async fn clear(&self) {
        self.clear_for(None).await;
    }

    /// Clears every line, or only one download's.
    pub async fn clear_for(&self, download: Option<DownloadId>) {
        let (tx, rx) = oneshot::channel();
        if self.inner.tx.send(Message::Clear(download, tx)).is_ok() {
            let _ = rx.await;
        }
    }

    pub fn query(&self, filter: &LogFilter) -> Vec<LogEntry> {
        self.inner.db.logs().query(filter).unwrap_or_default()
    }

    /// Goes up with every write; screens refresh when it changes.
    pub fn version(&self) -> watch::Receiver<u64> {
        self.inner.version.subscribe()
    }

    /// Writes the matching records to a plain text file in `dir` for sharing; `header` lines go first.
    pub fn export(&self, filter: &LogFilter, header: &[String], dir: &Path) -> io::Result<PathBuf> {
        let mut filter = filter.clone();
        filter.limit = MAX_ROWS;
        let mut entries = self.query(&filter);
        entries.reverse();
        std::fs::create_dir_all(dir)?;
        let now = jiff::Zoned::now();
        let file = dir.join(format!("saganak-{}.txt", now.strftime("%Y%m%d-%H%M%S")));
        let mut out = String::new();
        for line in header {
            let _ = writeln!(out, "{line}");
        }
        let _ = writeln!(out, "{} · {}+\n", now.strftime("%Y-%m-%d %H:%M:%S"), filter.min_level);
        for e in &entries {
            let time = jiff::Timestamp::from_millisecond(e.time).map_or_default(|t| {
                t.to_zoned(now.time_zone().clone())
                    .strftime("%Y-%m-%d %H:%M:%S%.3f")
                    .to_string()
            });
            let level = e.level.to_string().chars().next().unwrap_or('?');
            let _ = write!(out, "{time} {level} {:<10} ", e.category.to_string());
            if let Some(id) = e.download_id {
                let _ = write!(out, "#{id} {}  ", e.title.as_deref().unwrap_or_default());
            }
            out.push_str(&e.message);
            if e.repeat > 1 {
                let _ = write!(out, "  ×{}", e.repeat);
            }
            out.push('\n');
            for line in e.detail.iter().flat_map(|d| d.lines()) {
                let _ = writeln!(out, "        {line}");
            }
        }
        std::fs::File::create(&file)?.write_all(out.as_bytes())?;
        Ok(file)
    }
}

async fn write_loop(inner: Arc<Inner>, mut rx: mpsc::UnboundedReceiver<Message>) {
    let _ = inner.db.logs().prune(now_ms() - RETENTION_MS, MAX_ROWS);
    let mut recent: HashMap<String, Seen> = HashMap::new();
    let mut since_prune = 0;
    while let Some(first) = rx.recv().await {
        let mut batch = Vec::new();
        let mut waiters = Vec::new();
        let mut clear = None;
        match first {
            Message::Entry(e) => {
                batch.push(e);
                tokio::time::sleep(FLUSH_DELAY).await;
            }
            Message::Flush(done) => waiters.push(done),
            Message::Clear(id, done) => clear = Some((id, done)),
        }
        while batch.len() < MAX_BATCH {
            match rx.try_recv() {
                Ok(Message::Entry(e)) => batch.push(e),
                Ok(Message::Flush(done)) => waiters.push(done),
                Ok(Message::Clear(id, done)) => {
                    clear = Some((id, done));
                    break;
                }
                Err(_) => break,
            }
        }
        since_prune += write(&inner, &mut recent, batch);
        if since_prune >= PRUNE_EVERY {
            since_prune = 0;
            let _ = inner.db.logs().prune(now_ms() - RETENTION_MS, MAX_ROWS);
        }
        if let Some((id, done)) = clear {
            let _ = inner.db.logs().clear(id);
            recent.clear();
            inner.version.send_modify(|v| *v += 1);
            let _ = done.send(());
        }
        for done in waiters {
            let _ = done.send(());
        }
    }
}

fn write(inner: &Inner, recent: &mut HashMap<String, Seen>, batch: Vec<LogEntry>) -> usize {
    if batch.is_empty() {
        return 0;
    }
    let mut fresh: Vec<LogEntry> = Vec::new();
    let mut fresh_last: Vec<i64> = Vec::new();
    let mut fresh_keys: Vec<String> = Vec::new();
    let mut in_batch: HashMap<String, usize> = HashMap::new();
    let mut repeats: HashMap<i64, u32> = HashMap::new();
    for e in batch {
        let key = format!("{:?}|{}|{}", e.download_id, e.category, e.message);
        if let Some(seen) = recent.get_mut(&key).filter(|s| e.time - s.last < MERGE_WINDOW_MS) {
            *repeats.entry(seen.row).or_default() += 1;
            seen.last = e.time;
        } else if let Some(&i) = in_batch
            .get(&key)
            .filter(|i| e.time - fresh_last[**i] < MERGE_WINDOW_MS)
        {
            fresh[i].repeat += 1;
            fresh_last[i] = e.time;
        } else {
            in_batch.insert(key.clone(), fresh.len());
            fresh_last.push(e.time);
            fresh_keys.push(key);
            fresh.push(e);
        }
    }
    let logs = inner.db.logs();
    let ids = logs.insert(&fresh).unwrap_or_default();
    let repeats: Vec<(i64, u32)> = repeats.into_iter().collect();
    let _ = logs.add_repeats(&repeats);
    let now = now_ms();
    for ((id, key), last) in ids.iter().zip(fresh_keys).zip(fresh_last) {
        if *id > 0 {
            recent.insert(key, Seen { row: *id, last });
        }
    }
    recent.retain(|_, s| now - s.last <= MERGE_WINDOW_MS);
    inner.version.send_modify(|v| *v += 1);
    fresh.len()
}

static URL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)(?:https?://|magnet:\?)[^\s"'<>]+"#).expect("valid pattern"));

fn is_token(part: &str) -> bool {
    part.chars().count() >= 24 && part.chars().all(|c| c.is_ascii_alphanumeric() || "_-=%".contains(c))
}

/// Drops the query and fragment, shortens long tokens in the path and very long paths; signed links' secrets don't
/// enter the log.
pub fn mask_url(url: &str) -> String {
    if url.get(..7).is_some_and(|s| s.eq_ignore_ascii_case("magnet:")) {
        return saganak_domain::torrent::magnet::redact(url);
    }
    let cut = url.find(['?', '#']);
    let base = cut.map_or(url, |i| &url[..i]);
    let mut masked = String::with_capacity(base.len());
    for (i, part) in base.split('/').enumerate() {
        if i > 0 {
            masked.push('/');
        }
        if i > 2 && is_token(part) {
            masked.extend(part.chars().take(6));
            masked.push('…');
        } else {
            masked.push_str(part);
        }
    }
    let chars: Vec<char> = masked.chars().collect();
    if chars.len() > 100 {
        masked = chars[..64]
            .iter()
            .chain(['…'].iter())
            .chain(&chars[chars.len() - 32..])
            .collect();
    }
    if cut.is_some() {
        masked.push_str("?…");
    }
    masked
}

pub fn mask(text: &str) -> String {
    URL.replace_all(text, |c: &regex::Captures<'_>| mask_url(&c[0]))
        .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signed_links_lose_their_secrets() {
        assert_eq!(
            mask("got https://cdn.example.com/v/abcdefghijklmnopqrstuvwxyz0123/file.mp4?sig=secret#t now"),
            "got https://cdn.example.com/v/abcdef…/file.mp4?… now"
        );
        assert_eq!(mask_url("https://a.example/file.bin"), "https://a.example/file.bin");
        let long = format!("https://a.example/{}", "dir.x/".repeat(30));
        assert!(mask_url(&long).chars().count() <= 97);
    }

    #[test]
    fn magnets_lose_their_trackers() {
        let text = "added magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567&dn=x&tr=http%3A%2F%2Ft.example%2Fannounce%3Fpasskey%3Dsecret now";
        let masked = mask(text);
        assert!(!masked.contains("passkey") && !masked.contains("announce"), "{masked}");
        assert!(masked.contains("dn=x") && masked.ends_with(" now"));
    }
}
