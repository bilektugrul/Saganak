use std::fmt::Write;

use rusqlite::types::Type;
use rusqlite::{Row, ToSql, params, params_from_iter};
use saganak_domain::download::DownloadId;
use saganak_domain::log::{LogEntry, LogFilter, LogLevel};

use crate::{Database, Result};

pub struct Logs<'a> {
    db: &'a Database,
}

impl<'a> Logs<'a> {
    pub(crate) const fn new(db: &'a Database) -> Self {
        Self { db }
    }

    /// Saves new lines and returns their ids in the same order.
    pub fn insert(&self, entries: &[LogEntry]) -> Result<Vec<i64>> {
        let mut conn = self.db.conn();
        let tx = conn.transaction()?;
        let mut ids = Vec::with_capacity(entries.len());
        {
            let mut stmt = tx.prepare_cached(
                "INSERT INTO logs (time, level, level_rank, category, download_id, title, message, detail, repeat) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            )?;
            for e in entries {
                stmt.execute(params![
                    e.time,
                    e.level.as_str(),
                    rank(e.level),
                    e.category.as_str(),
                    e.download_id.map(|id| id.0),
                    e.title,
                    e.message,
                    e.detail,
                    e.repeat,
                ])?;
                ids.push(tx.last_insert_rowid());
            }
        }
        tx.commit()?;
        Ok(ids)
    }

    /// Folds more identical lines into saved ones.
    pub fn add_repeats(&self, repeats: &[(i64, u32)]) -> Result<()> {
        let mut conn = self.db.conn();
        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare_cached("UPDATE logs SET repeat = repeat + ?2 WHERE id = ?1")?;
            for (id, more) in repeats {
                stmt.execute(params![id, more])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Newest first.
    pub fn query(&self, filter: &LogFilter) -> Result<Vec<LogEntry>> {
        let mut sql = String::from(
            "SELECT id, time, level, category, download_id, title, message, detail, repeat FROM logs WHERE level_rank >= ?1",
        );
        let mut args: Vec<Box<dyn ToSql>> = vec![Box::new(rank(filter.min_level))];
        if let Some(id) = filter.download_id {
            args.push(Box::new(id.0));
            let _ = write!(sql, " AND download_id = ?{}", args.len());
        }
        let search = filter.search.trim();
        if !search.is_empty() {
            args.push(Box::new(format!("%{}%", escape_like(search))));
            let n = args.len();
            let _ = write!(
                sql,
                " AND (message LIKE ?{n} ESCAPE '\\' OR title LIKE ?{n} ESCAPE '\\' OR detail LIKE ?{n} ESCAPE '\\')"
            );
        }
        args.push(Box::new(filter.limit));
        let _ = write!(sql, " ORDER BY time DESC, id DESC LIMIT ?{}", args.len());
        let conn = self.db.conn();
        let mut stmt = conn.prepare_cached(&sql)?;
        let rows = stmt.query_map(params_from_iter(args), from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Drops lines older than `older_than` and all but the newest `max_rows`.
    pub fn prune(&self, older_than: i64, max_rows: u32) -> Result<()> {
        let conn = self.db.conn();
        conn.execute("DELETE FROM logs WHERE time < ?1", [older_than])?;
        conn.execute(
            "DELETE FROM logs WHERE id NOT IN (SELECT id FROM logs ORDER BY time DESC, id DESC LIMIT ?1)",
            [max_rows],
        )?;
        Ok(())
    }

    /// Every line, or only one download's.
    pub fn clear(&self, download: Option<DownloadId>) -> Result<()> {
        match download {
            None => self.db.conn().execute("DELETE FROM logs", [])?,
            Some(id) => self
                .db
                .conn()
                .execute("DELETE FROM logs WHERE download_id = ?1", [id.0])?,
        };
        Ok(())
    }
}

const fn rank(level: LogLevel) -> u8 {
    match level {
        LogLevel::Debug => 0,
        LogLevel::Info => 1,
        LogLevel::Warn => 2,
        LogLevel::Error => 3,
    }
}

fn escape_like(text: &str) -> String {
    text.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")
}

fn from_row(row: &Row<'_>) -> rusqlite::Result<LogEntry> {
    let parse = |index: usize| -> rusqlite::Result<String> { row.get(index) };
    Ok(LogEntry {
        id: row.get(0)?,
        time: row.get(1)?,
        level: parse(2)?
            .parse()
            .map_err(|e| rusqlite::Error::FromSqlConversionFailure(2, Type::Text, Box::new(e)))?,
        category: parse(3)?
            .parse()
            .map_err(|e| rusqlite::Error::FromSqlConversionFailure(3, Type::Text, Box::new(e)))?,
        download_id: row.get::<_, Option<i64>>(4)?.map(DownloadId),
        title: row.get(5)?,
        message: row.get(6)?,
        detail: row.get(7)?,
        repeat: row.get(8)?,
    })
}

#[cfg(test)]
mod tests {
    use saganak_domain::log::LogCategory;

    use super::*;

    #[test]
    fn write_query_and_prune() {
        let db = Database::open_in_memory().unwrap();
        let logs = db.logs();
        let base = LogEntry {
            id: 0,
            time: 1_000,
            level: LogLevel::Info,
            category: LogCategory::Queue,
            download_id: Some(DownloadId(7)),
            title: Some("a.mkv".into()),
            message: "Started".into(),
            detail: None,
            repeat: 1,
        };
        let error = LogEntry {
            time: 2_000,
            level: LogLevel::Error,
            message: "HTTP 403 50%".into(),
            download_id: None,
            ..base.clone()
        };
        let ids = logs.insert(&[base, error]).unwrap();
        logs.add_repeats(&[(ids[0], 2)]).unwrap();

        let all = logs.query(&LogFilter::default()).unwrap();
        assert_eq!(
            all.iter().map(|e| e.message.as_str()).collect::<Vec<_>>(),
            ["HTTP 403 50%", "Started"]
        );
        assert_eq!(all[1].repeat, 3);
        assert_eq!(
            logs.query(&LogFilter {
                download_id: Some(DownloadId(7)),
                ..LogFilter::default()
            })
            .unwrap()
            .len(),
            1
        );
        assert_eq!(
            logs.query(&LogFilter {
                min_level: LogLevel::Warn,
                ..LogFilter::default()
            })
            .unwrap()
            .len(),
            1
        );
        assert_eq!(
            logs.query(&LogFilter {
                search: "403".into(),
                ..LogFilter::default()
            })
            .unwrap()
            .len(),
            1
        );
        assert_eq!(
            logs.query(&LogFilter {
                search: "0%".into(),
                ..LogFilter::default()
            })
            .unwrap()
            .len(),
            1
        );
        assert_eq!(
            logs.query(&LogFilter {
                search: "a.mkv".into(),
                ..LogFilter::default()
            })
            .unwrap()
            .len(),
            2
        );

        logs.prune(1_500, 10).unwrap();
        assert_eq!(logs.query(&LogFilter::default()).unwrap().len(), 1);
        logs.clear(Some(DownloadId(999))).unwrap();
        assert_eq!(logs.query(&LogFilter::default()).unwrap().len(), 1);
        logs.clear(None).unwrap();
        assert_eq!(logs.query(&LogFilter::default()).unwrap(), Vec::<LogEntry>::new());
    }
}
