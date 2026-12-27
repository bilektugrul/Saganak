use rusqlite::{Row, params};
use saganak_domain::stats::{FileRow, TrafficRow};

use crate::{Database, Result};

pub struct Stats<'a> {
    db: &'a Database,
}

impl<'a> Stats<'a> {
    pub(crate) const fn new(db: &'a Database) -> Self {
        Self { db }
    }

    /// Adds bytes to each hour and domain, keeping the higher top speed.
    pub fn add_traffic(&self, rows: &[TrafficRow]) -> Result<()> {
        let mut conn = self.db.conn();
        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare_cached(
                "INSERT INTO traffic (hour, domain, bytes, peak, up_bytes) VALUES (?1, ?2, ?3, ?4, ?5) \
                 ON CONFLICT (hour, domain) DO UPDATE SET bytes = bytes + excluded.bytes, \
                 peak = max(peak, excluded.peak), up_bytes = up_bytes + excluded.up_bytes",
            )?;
            for r in rows {
                stmt.execute(params![r.hour, r.domain, r.bytes, r.peak, r.uploaded])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn record_file(&self, file: &FileRow) -> Result<()> {
        self.db
            .conn()
            .prepare_cached(
                "INSERT INTO files (name, domain, category, size, active_ms, completed, finished_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            )?
            .execute(params![
                file.name,
                file.domain,
                file.category,
                file.size,
                file.active_ms,
                file.completed,
                file.finished_at
            ])?;
        Ok(())
    }

    /// Hours from `from_hour` on.
    pub fn traffic(&self, from_hour: i64) -> Result<Vec<TrafficRow>> {
        let conn = self.db.conn();
        let mut stmt = conn
            .prepare_cached("SELECT hour, domain, bytes, peak, up_bytes FROM traffic WHERE hour >= ?1 ORDER BY hour")?;
        let rows = stmt.query_map([from_hour], |row| {
            Ok(TrafficRow {
                hour: row.get(0)?,
                domain: row.get(1)?,
                bytes: row.get(2)?,
                peak: row.get(3)?,
                uploaded: row.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Files finished at or after `from_ms`.
    pub fn files(&self, from_ms: i64) -> Result<Vec<FileRow>> {
        let conn = self.db.conn();
        let mut stmt = conn.prepare_cached(
            "SELECT name, domain, category, size, active_ms, completed, finished_at FROM files \
             WHERE finished_at >= ?1 ORDER BY finished_at",
        )?;
        let rows = stmt.query_map([from_ms], file_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn first_hour(&self) -> Result<Option<i64>> {
        Ok(self
            .db
            .conn()
            .query_row("SELECT min(hour) FROM traffic", [], |row| row.get(0))?)
    }

    pub fn clear(&self) -> Result<()> {
        self.db
            .conn()
            .execute_batch("DELETE FROM traffic; DELETE FROM files;")?;
        Ok(())
    }
}

fn file_row(row: &Row<'_>) -> rusqlite::Result<FileRow> {
    Ok(FileRow {
        name: row.get(0)?,
        domain: row.get(1)?,
        category: row.get(2)?,
        size: row.get(3)?,
        active_ms: row.get(4)?,
        completed: row.get(5)?,
        finished_at: row.get(6)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn traffic(hour: i64, domain: &str, bytes: u64, peak: u64) -> TrafficRow {
        TrafficRow {
            hour,
            domain: domain.into(),
            bytes,
            uploaded: bytes / 10,
            peak,
        }
    }

    #[test]
    fn traffic_accumulates_and_files_are_kept() {
        let db = Database::open_in_memory().unwrap();
        let stats = db.stats();
        stats.add_traffic(&[traffic(10, "a.com", 100, 5)]).unwrap();
        stats
            .add_traffic(&[traffic(10, "a.com", 50, 9), traffic(11, "b.com", 1, 1)])
            .unwrap();
        assert_eq!(
            stats.traffic(0).unwrap(),
            [traffic(10, "a.com", 150, 9), traffic(11, "b.com", 1, 1)]
        );
        assert_eq!(stats.traffic(11).unwrap().len(), 1);
        assert_eq!(stats.first_hour().unwrap(), Some(10));

        let file = FileRow {
            name: "a.mkv".into(),
            domain: "a.com".into(),
            category: "VIDEO".into(),
            size: 10,
            active_ms: 20,
            completed: true,
            finished_at: 30,
        };
        stats.record_file(&file).unwrap();
        assert_eq!(stats.files(0).unwrap(), [file]);
        assert_eq!(stats.files(31).unwrap(), Vec::<FileRow>::new());

        stats.clear().unwrap();
        assert_eq!(stats.first_hour().unwrap(), None);
    }

    #[test]
    fn only_finished_torrents_lose_their_wrong_time() {
        let update = crate::schema::MIGRATIONS
            .iter()
            .position(|sql| sql.starts_with("UPDATE files SET active_ms = 0"))
            .unwrap();
        let mut conn = rusqlite::Connection::open_in_memory().unwrap();
        for sql in &crate::schema::MIGRATIONS[..update] {
            conn.execute_batch(sql).unwrap();
        }
        conn.pragma_update(None, "user_version", update).unwrap();
        conn.execute_batch(
            "INSERT INTO files (name, domain, category, size, active_ms, completed, finished_at) VALUES \
             ('done', 'bittorrent', 'OTHER', 700, 2000, 1, 10), \
             ('failed', 'bittorrent', 'OTHER', 800, 3000, 0, 20), \
             ('film.mkv', 'a.com', 'VIDEO', 900, 4000, 1, 30);",
        )
        .unwrap();
        crate::schema::migrate(&mut conn).unwrap();
        let rows: Vec<(String, u64, u64, bool, i64)> = conn
            .prepare("SELECT name, size, active_ms, completed, finished_at FROM files ORDER BY id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(
            rows,
            [
                ("done".into(), 700, 0, true, 10),
                ("failed".into(), 800, 3000, false, 20),
                ("film.mkv".into(), 900, 4000, true, 30),
            ]
        );
    }
}
