//! Files paired devices offered and the downloads they became, with what the devices are still to be told.

use rusqlite::{Row, params};
use saganak_domain::download::DownloadId;
use saganak_domain::requests::{FileState, ReceivedFile};

use crate::{Database, Result};

const COLUMNS: &str = "device_id, uid, no, download_id, state, error FROM received_files";

pub struct Received<'a> {
    db: &'a Database,
}

/// `None` for a row with a state only a newer version knows.
fn from_row(row: &Row<'_>) -> rusqlite::Result<Option<ReceivedFile>> {
    let Ok(state) = row.get::<_, String>(4)?.parse() else {
        return Ok(None);
    };
    Ok(Some(ReceivedFile {
        device_id: row.get(0)?,
        uid: row.get(1)?,
        no: row.get(2)?,
        download: DownloadId(row.get(3)?),
        state,
        error: row.get(5)?,
    }))
}

impl<'a> Received<'a> {
    pub(crate) const fn new(db: &'a Database) -> Self {
        Self { db }
    }

    /// Saves them all or none; one that is there already goes over to its new download.
    pub fn insert_all(&self, new: &[ReceivedFile], now: i64) -> Result<()> {
        let mut conn = self.db.conn();
        let tx = conn.transaction()?;
        for f in new {
            tx.execute(
                "INSERT OR REPLACE INTO received_files (device_id, uid, no, download_id, state, error, due, changed_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, 1, ?7)",
                params![f.device_id, f.uid, f.no, f.download.0, f.state.as_str(), f.error, now],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    fn read(&self, rest: &str, args: impl rusqlite::Params) -> Result<Vec<ReceivedFile>> {
        let conn = self.db.conn();
        let mut statement = conn.prepare_cached(&format!("SELECT {COLUMNS} {rest}"))?;
        let rows = statement.query_map(args, from_row)?;
        Ok(rows
            .filter_map(rusqlite::Result::transpose)
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn of_download(&self, id: DownloadId) -> Result<Option<ReceivedFile>> {
        Ok(self.read("WHERE download_id = ?1", [id.0])?.pop())
    }

    /// Those of a device that aren't over.
    pub fn of_device(&self, device: &str) -> Result<Vec<ReceivedFile>> {
        self.read(
            "WHERE device_id = ?1 AND state NOT IN ('DONE', 'CANCELLED', 'LOST')",
            [device],
        )
    }

    /// Those that aren't over.
    pub fn all_open(&self) -> Result<Vec<ReceivedFile>> {
        self.read("WHERE state NOT IN ('DONE', 'CANCELLED', 'LOST')", [])
    }

    /// Notes how far a file is and has its device told, when `tell`; false when nothing changed.
    pub fn set(
        &self,
        file: &ReceivedFile,
        state: FileState,
        error: Option<&str>,
        tell: bool,
        now: i64,
    ) -> Result<bool> {
        let changed = self
            .db
            .conn()
            .prepare_cached(
                "UPDATE received_files SET state = ?4, error = ?5, due = ?6, changed_at = ?7
                 WHERE device_id = ?1 AND uid = ?2 AND no = ?3 AND (state <> ?4 OR error IS NOT ?5)",
            )?
            .execute(params![
                file.device_id,
                file.uid,
                file.no,
                state.as_str(),
                error,
                tell,
                now
            ])?;
        Ok(changed == 1)
    }

    /// What the device is still to be told.
    pub fn due(&self, device: &str, most: usize) -> Result<Vec<ReceivedFile>> {
        self.read(
            "WHERE device_id = ?1 AND due = 1 ORDER BY uid, no LIMIT ?2",
            params![device, i64::try_from(most).unwrap_or(i64::MAX)],
        )
    }

    /// The device knows these; one that changed meanwhile is told again.
    pub fn told(&self, files: &[ReceivedFile]) -> Result<()> {
        let conn = self.db.conn();
        let mut statement = conn.prepare_cached(
            "UPDATE received_files SET due = 0
             WHERE device_id = ?1 AND uid = ?2 AND no = ?3 AND state = ?4 AND error IS ?5",
        )?;
        for f in files {
            statement.execute(params![f.device_id, f.uid, f.no, f.state.as_str(), f.error])?;
        }
        Ok(())
    }

    pub fn remove_device(&self, device: &str) -> Result<()> {
        self.db
            .conn()
            .execute("DELETE FROM received_files WHERE device_id = ?1", [device])?;
        Ok(())
    }

    /// Drops what is over and told, or couldn't be told since `before`.
    pub fn prune(&self, before: i64) -> Result<()> {
        self.db.conn().execute(
            "DELETE FROM received_files WHERE state IN ('DONE', 'CANCELLED', 'LOST') AND (due = 0 OR changed_at < ?1)",
            [before],
        )?;
        Ok(())
    }
}
