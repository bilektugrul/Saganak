//! Everything Sağanak keeps between runs, in one SQLite file.

mod downloads;
mod imports;
mod legacy;
mod logs;
mod received;
mod requests;
mod schema;
mod sent;
mod stats;
mod torrents;
mod values;

use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};

use rusqlite::Connection;

pub use downloads::Downloads;
pub use imports::{ImportChange, ImportRow, Imports};
pub use logs::Logs;
pub use received::Received;
pub use requests::{NewRequest, Requests};
pub use sent::Sent;
pub use stats::Stats;
pub use torrents::Torrents;
pub use values::{Values, keys};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("database: {0}")]
    Sql(#[from] rusqlite::Error),
    #[error("stored data could not be read: {0}")]
    Corrupt(String),
}

impl From<serde_json::Error> for Error {
    fn from(error: serde_json::Error) -> Self {
        Self::Corrupt(error.to_string())
    }
}

pub type Result<T> = std::result::Result<T, Error>;

pub struct Database {
    conn: Mutex<Connection>,
}

impl Database {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::init(Connection::open(path)?)
    }

    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(mut conn: Connection) -> Result<Self> {
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "foreign_keys", true)?;
        schema::migrate(&mut conn)?;
        Ok(Self { conn: Mutex::new(conn) })
    }

    pub fn downloads(&self) -> Downloads<'_> {
        Downloads::new(self)
    }

    pub fn imports(&self) -> Imports<'_> {
        Imports::new(self)
    }

    pub fn logs(&self) -> Logs<'_> {
        Logs::new(self)
    }

    pub fn received(&self) -> Received<'_> {
        Received::new(self)
    }

    pub fn requests(&self) -> Requests<'_> {
        Requests::new(self)
    }

    pub fn sent(&self) -> Sent<'_> {
        Sent::new(self)
    }

    pub fn stats(&self) -> Stats<'_> {
        Stats::new(self)
    }

    pub fn torrents(&self) -> Torrents<'_> {
        Torrents::new(self)
    }

    pub fn values(&self) -> Values<'_> {
        Values::new(self)
    }

    /// Empties what is asked for and gives the space back.
    pub fn forget(&self, settings: bool, history: bool, logs: bool) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        if settings {
            tx.execute(
                "DELETE FROM kv WHERE substr(key, 1, 10) <> 'host_rate.' AND key <> 'legacy_stats_imported'",
                [],
            )?;
        }
        if history {
            tx.execute_batch(
                "DELETE FROM kv WHERE substr(key, 1, 10) = 'host_rate.';
                 DELETE FROM received_files; DELETE FROM sent_files; DELETE FROM sent_requests; DELETE FROM requests;
                 DELETE FROM torrent_receipts; DELETE FROM torrent_state; DELETE FROM torrent_files;
                 DELETE FROM import_items; DELETE FROM imports;
                 DELETE FROM files; DELETE FROM traffic; DELETE FROM downloads;",
            )?;
        }
        if logs {
            tx.execute("DELETE FROM logs", [])?;
        }
        tx.commit()?;
        conn.execute_batch("VACUUM")?;
        Ok(())
    }

    fn conn(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn filled() -> Database {
        let db = Database::open_in_memory().unwrap();
        db.conn()
            .execute_batch(
                "INSERT INTO kv VALUES ('settings', '{}'), ('host_rate.a.com', '1'), ('legacy_stats_imported', '1');
                 INSERT INTO traffic (hour, domain, bytes) VALUES (1, 'a.com', 5);
                 INSERT INTO torrent_files (hash, bytes, added_at) VALUES ('ab', x'00', 1);",
            )
            .unwrap();
        db
    }

    fn count(db: &Database, table: &str) -> i64 {
        db.conn()
            .query_row(&format!("SELECT count(*) FROM {table}"), [], |row| row.get(0))
            .unwrap()
    }

    #[test]
    fn forgets_only_what_is_asked_for() {
        let db = filled();
        db.forget(false, false, true).unwrap();
        assert_eq!((count(&db, "kv"), count(&db, "traffic")), (3, 1));
        db.forget(true, false, false).unwrap();
        assert_eq!(db.values().get("settings").unwrap(), None);
        assert_eq!((count(&db, "kv"), count(&db, "traffic")), (2, 1));

        let db = filled();
        db.forget(false, true, false).unwrap();
        assert!(db.values().get("settings").unwrap().is_some());
        assert_eq!(db.values().get("host_rate.a.com").unwrap(), None);
        assert_eq!((count(&db, "traffic"), count(&db, "torrent_files")), (0, 0));
    }
}
