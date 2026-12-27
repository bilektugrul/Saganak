use std::path::Path;

use crate::{Database, Result};

const IMPORTED: &str = "legacy_stats_imported";

/// What a 0.4.0 statistics import brought in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LegacyImport {
    pub traffic_rows: usize,
    pub files: usize,
}

impl Database {
    /// Brings in the traffic and file records of a 0.4.0 `stats.db` once; later calls do nothing. `None` when there
    /// was nothing to import or it was already done.
    pub fn import_legacy_stats(&self, legacy: &Path) -> Result<Option<LegacyImport>> {
        if !legacy.is_file() || self.values().get(IMPORTED)?.is_some() {
            return Ok(None);
        }
        let mut conn = self.conn();
        conn.execute("ATTACH DATABASE ?1 AS legacy", [legacy.to_string_lossy()])?;
        let result = (|| -> Result<LegacyImport> {
            let tx = conn.transaction()?;
            let traffic_rows = tx.execute(
                "INSERT INTO traffic (hour, domain, bytes, peak) \
                 SELECT hour, domain, bytes, peak FROM legacy.traffic WHERE true \
                 ON CONFLICT (hour, domain) DO UPDATE SET bytes = bytes + excluded.bytes, peak = max(peak, excluded.peak)",
                [],
            )?;
            let files = tx.execute(
                "INSERT INTO files (name, domain, category, size, active_ms, completed, finished_at) \
                 SELECT name, domain, category, size, active_ms, completed, finished_at FROM legacy.files",
                [],
            )?;
            tx.execute("INSERT INTO kv (key, value) VALUES (?1, '1')", [IMPORTED])?;
            tx.commit()?;
            Ok(LegacyImport { traffic_rows, files })
        })();
        conn.execute("DETACH DATABASE legacy", [])?;
        result.map(Some)
    }
}

#[cfg(test)]
mod tests {
    use rusqlite::Connection;

    use super::*;

    #[test]
    fn imports_old_statistics_once() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let old = dir.path().join("stats.db");
        let legacy = Connection::open(&old).unwrap();
        legacy
            .execute_batch(
                "CREATE TABLE traffic (hour INTEGER NOT NULL, domain TEXT NOT NULL, bytes INTEGER NOT NULL, \
                 peak INTEGER NOT NULL DEFAULT 0, PRIMARY KEY (hour, domain));
                 CREATE TABLE files (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL, domain TEXT NOT NULL, \
                 category TEXT NOT NULL, size INTEGER NOT NULL, active_ms INTEGER NOT NULL, completed INTEGER NOT NULL, \
                 finished_at INTEGER NOT NULL);
                 INSERT INTO traffic VALUES (10, 'a.com', 100, 5), (11, 'b.com', 7, 7);
                 INSERT INTO files (name, domain, category, size, active_ms, completed, finished_at) \
                 VALUES ('a.mkv', 'a.com', 'VIDEO', 100, 50, 1, 36000000);
                 PRAGMA user_version = 1;",
            )
            .unwrap();
        drop(legacy);

        let db = Database::open(dir.path().join("saganak.db")).unwrap();
        db.stats()
            .add_traffic(&[saganak_domain::stats::TrafficRow {
                uploaded: 0,
                hour: 10,
                domain: "a.com".into(),
                bytes: 1,
                peak: 9,
            }])
            .unwrap();
        assert_eq!(
            db.import_legacy_stats(&old).unwrap(),
            Some(LegacyImport {
                traffic_rows: 2,
                files: 1
            })
        );
        let traffic = db.stats().traffic(0, i64::MAX).unwrap();
        assert_eq!((traffic[0].bytes, traffic[0].peak), (101, 9));
        assert_eq!(db.stats().files(0, i64::MAX).unwrap().len(), 1);

        assert_eq!(db.import_legacy_stats(&old).unwrap(), None);
        assert_eq!(db.stats().files(0, i64::MAX).unwrap().len(), 1);
        assert_eq!(db.import_legacy_stats(&dir.path().join("missing.db")).unwrap(), None);
    }

    /// Run with `SAGANAK_LEGACY_STATS=<copy of a 0.4.0 stats.db> cargo test -- --ignored`.
    #[test]
    #[ignore = "needs a copy of real 0.4.0 data"]
    fn imports_a_real_database() {
        let source = std::path::PathBuf::from(std::env::var("SAGANAK_LEGACY_STATS").unwrap());
        let dir = saganak_tempdir::tempdir().unwrap();
        let old = dir.path().join("stats.db");
        std::fs::copy(&source, &old).unwrap();
        let wal = source.with_extension("db-wal");
        if wal.is_file() {
            std::fs::copy(&wal, old.with_extension("db-wal")).unwrap();
        }
        let expected: (usize, u64, usize, u64, usize) = {
            let c = Connection::open(&old).unwrap();
            let t: (usize, u64) = c
                .query_row("SELECT count(*), sum(bytes) FROM traffic", [], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })
                .unwrap();
            let f: (usize, u64, usize) = c
                .query_row("SELECT count(*), sum(size), sum(completed) FROM files", [], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                })
                .unwrap();
            (t.0, t.1, f.0, f.1, f.2)
        };
        let db = Database::open(dir.path().join("saganak.db")).unwrap();
        let import = db.import_legacy_stats(&old).unwrap().unwrap();
        let traffic = db.stats().traffic(i64::MIN, i64::MAX).unwrap();
        let files = db.stats().files(i64::MIN, i64::MAX).unwrap();
        let got = (
            traffic.len(),
            traffic.iter().map(|t| t.bytes).sum::<u64>(),
            files.len(),
            files.iter().map(|f| f.size).sum::<u64>(),
            files.iter().filter(|f| f.completed).count(),
        );
        println!("imported {import:?}, totals {got:?}");
        assert_eq!(got, expected);
    }
}
