use rusqlite::{Row, params};
use saganak_domain::stats::{EARLIEST_HOUR, FileRow, TORRENTS, Totals, TrafficRow};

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

    /// Keeps how a download ended in place of its earlier failure. A torrent that finishes again, with more files or
    /// a repaired piece, keeps its row and date.
    pub fn record_file(&self, file: &FileRow) -> Result<()> {
        let mut conn = self.db.conn();
        let tx = conn.transaction()?;
        tx.execute(
            "DELETE FROM files WHERE download_id = ?1 AND completed = 0",
            [file.download_id],
        )?;
        let updated = if file.completed && file.domain == TORRENTS {
            tx.execute(
                "UPDATE files SET name = ?2, category = ?3, size = ?4, active_ms = ?5 \
                 WHERE download_id = ?1 AND completed = 1",
                params![file.download_id, file.name, file.category, file.size, file.active_ms],
            )?
        } else {
            0
        };
        if updated == 0 {
            tx.execute(
                "INSERT INTO files (name, domain, category, size, active_ms, completed, finished_at, download_id) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    file.name,
                    file.domain,
                    file.category,
                    file.size,
                    file.active_ms,
                    file.completed,
                    file.finished_at,
                    file.download_id
                ],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Adds rows from a backup. The higher figure of an hour and domain stays, so the same backup can be loaded twice.
    pub fn merge(&self, traffic: &[TrafficRow], files: &[FileRow]) -> Result<()> {
        let mut conn = self.db.conn();
        let tx = conn.transaction()?;
        {
            let mut hours = tx.prepare_cached(
                "INSERT INTO traffic (hour, domain, bytes, peak, up_bytes) VALUES (?1, ?2, ?3, ?4, ?5) \
                 ON CONFLICT (hour, domain) DO UPDATE SET bytes = max(bytes, excluded.bytes), \
                 peak = max(peak, excluded.peak), up_bytes = max(up_bytes, excluded.up_bytes)",
            )?;
            for r in traffic {
                hours.execute(params![r.hour, r.domain, r.bytes, r.peak, r.uploaded])?;
            }
            let mut ended = tx.prepare_cached(
                "INSERT INTO files (name, domain, category, size, active_ms, completed, finished_at) \
                 SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7 WHERE NOT EXISTS \
                 (SELECT 1 FROM files WHERE finished_at = ?7 AND name = ?1 AND completed = ?6)",
            )?;
            for f in files {
                ended.execute(params![
                    f.name,
                    f.domain,
                    f.category,
                    f.size,
                    f.active_ms,
                    f.completed,
                    f.finished_at
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Hours from `from` up to but not including `to`.
    pub fn traffic(&self, from: i64, to: i64) -> Result<Vec<TrafficRow>> {
        let conn = self.db.conn();
        let mut stmt = conn.prepare_cached(
            "SELECT hour, domain, bytes, peak, up_bytes FROM traffic WHERE hour >= ?1 AND hour < ?2 ORDER BY hour",
        )?;
        let rows = stmt.query_map([from, to], |row| {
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

    /// Files that ended from `from_ms` up to but not including `to_ms`.
    pub fn files(&self, from_ms: i64, to_ms: i64) -> Result<Vec<FileRow>> {
        let conn = self.db.conn();
        let mut stmt = conn.prepare_cached(
            "SELECT name, domain, category, size, active_ms, completed, finished_at, download_id, id FROM files \
             WHERE finished_at >= ?1 AND finished_at < ?2 ORDER BY finished_at",
        )?;
        let rows = stmt.query_map([from_ms, to_ms], file_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// What everything ever recorded adds up to.
    pub fn totals(&self) -> Result<Totals> {
        let conn = self.db.conn();
        let (bytes, uploaded, torrent_bytes) = conn.query_row(
            "SELECT ifnull(sum(bytes), 0), ifnull(sum(up_bytes), 0), \
             ifnull(sum(CASE WHEN domain = ?1 THEN bytes END), 0) FROM traffic",
            [TORRENTS],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )?;
        let files = conn.query_row("SELECT count(*) FROM files WHERE completed = 1", [], |row| row.get(0))?;
        Ok(Totals {
            bytes,
            uploaded,
            torrent_bytes,
            files,
        })
    }

    /// The first hour with traffic, leaving out what a wrong clock wrote.
    pub fn first_hour(&self) -> Result<Option<i64>> {
        Ok(self.db.conn().query_row(
            "SELECT min(hour) FROM traffic WHERE hour >= ?1",
            [EARLIEST_HOUR],
            |row| row.get(0),
        )?)
    }

    pub fn delete_file(&self, id: i64) -> Result<()> {
        self.db.conn().execute("DELETE FROM files WHERE id = ?1", [id])?;
        Ok(())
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
        download_id: row.get(7)?,
        id: row.get(8)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The rows without their ids, which the database gives.
    fn files(stats: &Stats<'_>, from: i64, to: i64) -> Result<Vec<FileRow>> {
        let mut rows = stats.files(from, to)?;
        for row in &mut rows {
            row.id = 0;
        }
        Ok(rows)
    }

    #[test]
    fn a_deleted_file_leaves_the_others() {
        let db = Database::open_in_memory().unwrap();
        let stats = db.stats();
        for size in [5, 9] {
            stats.record_file(&file(None, "a.com", size, true, 1)).unwrap();
        }
        let largest = stats.files(0, 9).unwrap().into_iter().max_by_key(|f| f.size).unwrap();
        stats.delete_file(largest.id).unwrap();
        stats.delete_file(largest.id).unwrap();
        assert_eq!(files(&stats, 0, 9).unwrap(), [file(None, "a.com", 5, true, 1)]);
    }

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
            stats.traffic(0, 100).unwrap(),
            [traffic(10, "a.com", 150, 9), traffic(11, "b.com", 1, 1)]
        );
        assert_eq!(stats.traffic(11, 100).unwrap().len(), 1);
        assert_eq!(stats.traffic(10, 11).unwrap().len(), 1, "without the last hour");
        assert_eq!(stats.first_hour().unwrap(), None, "that was in 1970");
        stats.add_traffic(&[traffic(EARLIEST_HOUR + 5, "a.com", 1, 1)]).unwrap();
        assert_eq!(stats.first_hour().unwrap(), Some(EARLIEST_HOUR + 5));

        let file = FileRow {
            id: 0,
            name: "a.mkv".into(),
            domain: "a.com".into(),
            category: "VIDEO".into(),
            size: 10,
            active_ms: 20,
            completed: true,
            finished_at: 30,
            download_id: None,
        };
        stats.record_file(&file).unwrap();
        assert_eq!(files(&stats, 30, 31).unwrap(), [file]);
        for (from, to) in [(31, 99), (0, 30)] {
            assert_eq!(files(&stats, from, to).unwrap(), Vec::<FileRow>::new());
        }

        stats.clear().unwrap();
        assert_eq!(stats.first_hour().unwrap(), None);
    }

    #[test]
    fn merging_keeps_the_higher_figure_and_adds_no_file_twice() {
        let db = Database::open_in_memory().unwrap();
        let stats = db.stats();
        stats
            .add_traffic(&[traffic(1, "a.com", 100, 9), traffic(2, "a.com", 10, 1)])
            .unwrap();
        let here = file(Some(1), "a.com", 5, true, 1);
        stats.record_file(&here).unwrap();
        let hours = [
            traffic(1, "a.com", 50, 20),
            traffic(2, "a.com", 30, 0),
            traffic(3, "b.com", 7, 1),
        ];
        let new = file(None, "b.com", 8, true, 2);
        for _ in 0..2 {
            stats.merge(&hours, &[here.clone(), new.clone()]).unwrap();
        }
        let kept: Vec<_> = stats
            .traffic(0, 9)
            .unwrap()
            .iter()
            .map(|r| (r.hour, r.bytes, r.uploaded, r.peak))
            .collect();
        assert_eq!(kept, [(1, 100, 10, 20), (2, 30, 3, 1), (3, 7, 0, 1)]);
        assert_eq!(files(&stats, 0, 9).unwrap(), [here, new]);
    }

    #[test]
    fn totals_add_everything_up() {
        let db = Database::open_in_memory().unwrap();
        let stats = db.stats();
        assert_eq!(stats.totals().unwrap(), Totals::default());
        stats
            .add_traffic(&[traffic(1, "a.com", 1000, 1), traffic(2, TORRENTS, 500, 1)])
            .unwrap();
        stats.record_file(&file(None, "a.com", 1, true, 1)).unwrap();
        stats.record_file(&file(None, "a.com", 1, false, 1)).unwrap();
        assert_eq!(
            stats.totals().unwrap(),
            Totals {
                bytes: 1500,
                uploaded: 150,
                torrent_bytes: 500,
                files: 1
            }
        );
    }

    fn file(id: Option<i64>, domain: &str, size: u64, completed: bool, finished_at: i64) -> FileRow {
        FileRow {
            id: 0,
            name: "f".into(),
            domain: domain.into(),
            category: "OTHER".into(),
            size,
            active_ms: size,
            completed,
            finished_at,
            download_id: id,
        }
    }

    #[test]
    fn a_download_keeps_its_last_result() {
        let db = Database::open_in_memory().unwrap();
        let stats = db.stats();
        let other = file(Some(2), "a.com", 9, false, 1);
        stats.record_file(&other).unwrap();
        for at in 2..5 {
            stats.record_file(&file(Some(1), "a.com", 5, false, at)).unwrap();
        }
        assert_eq!(
            files(&stats, 0, 99).unwrap(),
            [other.clone(), file(Some(1), "a.com", 5, false, 4)]
        );
        let done = file(Some(1), "a.com", 7, true, 5);
        stats.record_file(&done).unwrap();
        assert_eq!(files(&stats, 0, 99).unwrap(), [other.clone(), done.clone()]);
        let again = file(Some(1), "a.com", 7, true, 6);
        stats.record_file(&again).unwrap();
        assert_eq!(files(&stats, 0, 99).unwrap(), [other, done, again]);
    }

    #[test]
    fn a_torrent_that_finishes_again_keeps_its_row() {
        let db = Database::open_in_memory().unwrap();
        let stats = db.stats();
        stats.record_file(&file(Some(1), TORRENTS, 5, true, 10)).unwrap();
        stats.record_file(&file(Some(1), TORRENTS, 8, true, 20)).unwrap();
        assert_eq!(files(&stats, 0, 99).unwrap(), [file(Some(1), TORRENTS, 8, true, 10)]);
    }

    #[test]
    fn rows_without_a_download_leave_each_other_alone() {
        let db = Database::open_in_memory().unwrap();
        let stats = db.stats();
        let rows = [
            file(None, "a.com", 1, false, 1),
            file(None, TORRENTS, 2, true, 2),
            file(None, TORRENTS, 3, true, 3),
        ];
        for row in &rows {
            stats.record_file(row).unwrap();
        }
        assert_eq!(files(&stats, 0, 99).unwrap(), rows);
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
