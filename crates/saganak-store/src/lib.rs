//! Everything Sağanak keeps between runs, in one SQLite file.

mod downloads;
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

    fn conn(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
