//! Torrent files and the per-file state of torrent downloads, kept apart from `downloads` since they grow with the
//! file count. Priorities and file progress are one byte per file.

use rusqlite::{OptionalExtension, params};
use saganak_domain::download::DownloadId;
use saganak_domain::torrent::{FileDone, FilePriority, FileReceipt, SeedCounters, TorrentFiles};

use crate::{Database, Result};

pub struct Torrents<'a> {
    db: &'a Database,
}

fn to_bytes<T: PartialEq + Copy>(all: &[T], values: &[T]) -> Vec<u8> {
    values
        .iter()
        .map(|v| {
            all.iter()
                .position(|a| a == v)
                .and_then(|i| u8::try_from(i).ok())
                .unwrap_or(0)
        })
        .collect()
}

fn from_bytes<T: Copy + Default>(all: &[T], bytes: &[u8]) -> Vec<T> {
    bytes
        .iter()
        .map(|b| all.get(usize::from(*b)).copied().unwrap_or_default())
        .collect()
}

fn count(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

fn back(n: i64) -> u64 {
    u64::try_from(n).unwrap_or(0)
}

impl<'a> Torrents<'a> {
    pub(crate) const fn new(db: &'a Database) -> Self {
        Self { db }
    }

    /// Keeps the first copy of a torrent file.
    pub fn put_blob(&self, hash: &str, hash_v2: Option<&str>, bytes: &[u8], at: i64) -> Result<()> {
        self.db
            .conn()
            .prepare_cached(
                "INSERT OR IGNORE INTO torrent_files (hash, hash_v2, bytes, added_at) VALUES (?1, ?2, ?3, ?4)",
            )?
            .execute(params![hash, hash_v2, bytes, at])?;
        Ok(())
    }

    pub fn blob(&self, hash: &str) -> Result<Option<Vec<u8>>> {
        Ok(self
            .db
            .conn()
            .prepare_cached("SELECT bytes FROM torrent_files WHERE hash = ?1")?
            .query_row([hash], |row| row.get(0))
            .optional()?)
    }

    pub fn delete_blob(&self, hash: &str) -> Result<()> {
        self.db
            .conn()
            .execute("DELETE FROM torrent_files WHERE hash = ?1", [hash])?;
        Ok(())
    }

    pub fn state(&self, id: DownloadId) -> Result<Option<(TorrentFiles, SeedCounters)>> {
        let conn = self.db.conn();
        let row = conn
            .prepare_cached(
                "SELECT priorities, renamed, done, uploaded, seeding_ms, idle_ms, complete_at FROM torrent_state
                 WHERE download_id = ?1",
            )?
            .query_row([id.0], |row| {
                Ok((
                    row.get::<_, Vec<u8>>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, Vec<u8>>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, i64>(4)?,
                    row.get::<_, i64>(5)?,
                    row.get::<_, i64>(6)?,
                ))
            })
            .optional()?;
        let Some((priorities, renamed, done, uploaded, seeding_ms, idle_ms, complete_at)) = row else {
            return Ok(None);
        };
        let files = TorrentFiles {
            priorities: from_bytes(FilePriority::ALL, &priorities),
            renamed: renamed
                .map(|r| serde_json::from_str(&r))
                .transpose()?
                .unwrap_or_default(),
            done: from_bytes(FileDone::ALL, &done),
        };
        let counters = SeedCounters {
            uploaded: back(uploaded),
            seeding_ms: back(seeding_ms),
            idle_ms: back(idle_ms),
            complete_at,
        };
        Ok(Some((files, counters)))
    }

    pub fn put_files(&self, id: DownloadId, files: &TorrentFiles) -> Result<()> {
        let renamed = if files.renamed.is_empty() {
            None
        } else {
            Some(serde_json::to_string(&files.renamed)?)
        };
        self.db
            .conn()
            .prepare_cached(
                "INSERT INTO torrent_state (download_id, priorities, renamed, done) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (download_id) DO UPDATE SET priorities = ?2, renamed = ?3, done = ?4",
            )?
            .execute(params![
                id.0,
                to_bytes(FilePriority::ALL, &files.priorities),
                renamed,
                to_bytes(FileDone::ALL, &files.done)
            ])?;
        Ok(())
    }

    pub fn put_done(&self, id: DownloadId, done: &[FileDone]) -> Result<()> {
        self.db
            .conn()
            .prepare_cached("UPDATE torrent_state SET done = ?2 WHERE download_id = ?1")?
            .execute(params![id.0, to_bytes(FileDone::ALL, done)])?;
        Ok(())
    }

    /// One transaction for every torrent that shared since the last save.
    pub fn put_counters(&self, rows: &[(DownloadId, SeedCounters)]) -> Result<()> {
        let mut conn = self.db.conn();
        let tx = conn.transaction()?;
        {
            let mut statement = tx.prepare_cached(
                "UPDATE torrent_state SET uploaded = ?2, seeding_ms = ?3, idle_ms = ?4, complete_at = ?5
                 WHERE download_id = ?1",
            )?;
            for (id, c) in rows {
                statement.execute(params![
                    id.0,
                    count(c.uploaded),
                    count(c.seeding_ms),
                    count(c.idle_ms),
                    c.complete_at
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn add_receipts(&self, id: DownloadId, receipts: &[FileReceipt]) -> Result<()> {
        let mut conn = self.db.conn();
        let tx = conn.transaction()?;
        {
            let mut statement = tx.prepare_cached(
                "INSERT OR REPLACE INTO torrent_receipts (download_id, file_index, created_ms) VALUES (?1, ?2, ?3)",
            )?;
            for r in receipts {
                statement.execute(params![id.0, r.index, r.created_ms])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn receipts(&self, id: DownloadId) -> Result<Vec<FileReceipt>> {
        let conn = self.db.conn();
        let mut statement = conn.prepare_cached(
            "SELECT file_index, created_ms FROM torrent_receipts WHERE download_id = ?1 ORDER BY file_index",
        )?;
        let rows = statement.query_map([id.0], |row| {
            Ok(FileReceipt {
                index: row.get(0)?,
                created_ms: row.get(1)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn clear_receipts(&self, id: DownloadId) -> Result<()> {
        self.db
            .conn()
            .execute("DELETE FROM torrent_receipts WHERE download_id = ?1", [id.0])?;
        Ok(())
    }

    /// Everything kept for one torrent download except its torrent file, which other downloads may share.
    pub fn delete_state(&self, id: DownloadId) -> Result<()> {
        let mut conn = self.db.conn();
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM torrent_state WHERE download_id = ?1", [id.0])?;
        tx.execute("DELETE FROM torrent_receipts WHERE download_id = ?1", [id.0])?;
        tx.commit()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    fn limit(debug: u64, release: u64) -> Duration {
        Duration::from_millis(if cfg!(debug_assertions) { debug } else { release })
    }

    #[test]
    fn blobs_are_kept_once() {
        let db = Database::open_in_memory().unwrap();
        let t = db.torrents();
        t.put_blob("aa", None, b"first", 1).unwrap();
        t.put_blob("aa", Some("bb"), b"second", 2).unwrap();
        assert_eq!(t.blob("aa").unwrap().as_deref(), Some(&b"first"[..]));
        t.delete_blob("aa").unwrap();
        assert_eq!(t.blob("aa").unwrap(), None);
    }

    #[test]
    fn file_state_round_trips_and_counters_leave_downloads_alone() {
        let db = Database::open_in_memory().unwrap();
        let t = db.torrents();
        let id = DownloadId(7);
        assert_eq!(t.state(id).unwrap(), None);
        let files = TorrentFiles {
            priorities: vec![FilePriority::Skip, FilePriority::Maximum, FilePriority::Normal],
            renamed: [(1, "a/b.mkv".to_owned())].into(),
            done: vec![FileDone::Done, FileDone::NamePending, FileDone::NotDone],
        };
        t.put_files(id, &files).unwrap();
        t.put_done(id, &[FileDone::Done; 3]).unwrap();
        let counters = SeedCounters {
            uploaded: 5,
            seeding_ms: 6,
            idle_ms: 7,
            complete_at: 8,
        };
        t.put_counters(&[(id, counters)]).unwrap();
        let (read, read_counters) = t.state(id).unwrap().unwrap();
        assert_eq!(read.priorities, files.priorities);
        assert_eq!(read.renamed, files.renamed);
        assert_eq!(read.done, [FileDone::Done; 3]);
        assert_eq!(read_counters, counters);
        t.add_receipts(
            id,
            &[FileReceipt {
                index: 2,
                created_ms: 9,
            }],
        )
        .unwrap();
        assert_eq!(t.receipts(id).unwrap().len(), 1);
        t.delete_state(id).unwrap();
        assert_eq!(t.state(id).unwrap(), None);
        assert_eq!(t.receipts(id).unwrap().len(), 0);
    }

    #[test]
    fn large_torrents_are_quick() {
        let db = Database::open_in_memory().unwrap();
        let t = db.torrents();
        let files = TorrentFiles {
            priorities: vec![FilePriority::Normal; 100_000],
            renamed: std::collections::BTreeMap::new(),
            done: vec![FileDone::NotDone; 100_000],
        };
        let started = Instant::now();
        t.put_files(DownloadId(1), &files).unwrap();
        let (read, _) = t.state(DownloadId(1)).unwrap().unwrap();
        assert_eq!(read.done.len(), 100_000);
        assert!(started.elapsed() < limit(2500, 100), "files {:?}", started.elapsed());

        let rows: Vec<(DownloadId, SeedCounters)> = (0..500)
            .map(|i| {
                (
                    DownloadId(i),
                    SeedCounters {
                        uploaded: 1,
                        seeding_ms: 2,
                        idle_ms: 3,
                        complete_at: 4,
                    },
                )
            })
            .collect();
        for (id, _) in &rows {
            t.put_files(*id, &TorrentFiles::default()).unwrap();
        }
        let started = Instant::now();
        t.put_counters(&rows).unwrap();
        assert!(started.elapsed() < limit(1500, 50), "counters {:?}", started.elapsed());

        let receipts: Vec<FileReceipt> = (0..10_000)
            .map(|i| FileReceipt {
                index: i,
                created_ms: 1,
            })
            .collect();
        let started = Instant::now();
        t.add_receipts(DownloadId(2), &receipts).unwrap();
        assert!(started.elapsed() < limit(2500, 100), "receipts {:?}", started.elapsed());
        assert_eq!(t.receipts(DownloadId(2)).unwrap().len(), 10_000);
    }
}
