//! Downloads sent to paired devices. What is sent (`payload`) is forgotten once it arrived.

use rusqlite::{OptionalExtension, Row, params};
use saganak_domain::requests::{SentRequest, SentState};

use crate::{Database, Result};

const COLUMNS: &str =
    "id, uid, device_id, device_name, created_at, title, items, state, tries, next_try, error FROM sent_requests";

pub struct Sent<'a> {
    db: &'a Database,
}

/// `None` for a row with a state only a newer version knows.
fn from_row(row: &Row<'_>) -> rusqlite::Result<Option<SentRequest>> {
    let Ok(state) = row.get::<_, String>(7)?.parse() else {
        return Ok(None);
    };
    Ok(Some(SentRequest {
        id: row.get(0)?,
        uid: row.get(1)?,
        device_id: row.get(2)?,
        device_name: row.get(3)?,
        created_at: row.get(4)?,
        title: row.get(5)?,
        items: row.get(6)?,
        state,
        tries: row.get(8)?,
        next_try: row.get(9)?,
        error: row.get(10)?,
    }))
}

impl<'a> Sent<'a> {
    pub(crate) const fn new(db: &'a Database) -> Self {
        Self { db }
    }

    /// Saves them all or none; the ids they come with are ignored.
    pub fn insert_all(&self, new: &[(SentRequest, String)]) -> Result<Vec<i64>> {
        let mut conn = self.db.conn();
        let tx = conn.transaction()?;
        let mut ids = Vec::with_capacity(new.len());
        {
            let mut statement = tx.prepare_cached(
                "INSERT INTO sent_requests (uid, device_id, device_name, created_at, title, items, state, tries,
                 next_try, error, payload) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            )?;
            for (s, payload) in new {
                statement.execute(params![
                    s.uid,
                    s.device_id,
                    s.device_name,
                    s.created_at,
                    s.title,
                    s.items,
                    s.state.as_str(),
                    s.tries,
                    s.next_try,
                    s.error,
                    payload
                ])?;
                ids.push(tx.last_insert_rowid());
            }
        }
        tx.commit()?;
        Ok(ids)
    }

    /// Newest first.
    pub fn all(&self) -> Result<Vec<SentRequest>> {
        let conn = self.db.conn();
        let mut statement = conn.prepare_cached(&format!("SELECT {COLUMNS} ORDER BY created_at DESC, id DESC"))?;
        let rows = statement.query_map([], from_row)?;
        Ok(rows
            .filter_map(rusqlite::Result::transpose)
            .collect::<rusqlite::Result<_>>()?)
    }

    /// What waits to be sent to a device, oldest first.
    pub fn queued(&self, device: &str) -> Result<Vec<SentRequest>> {
        let conn = self.db.conn();
        let mut statement = conn.prepare_cached(&format!(
            "SELECT {COLUMNS} WHERE device_id = ?1 AND state = ?2 ORDER BY id"
        ))?;
        let rows = statement.query_map([device, SentState::Queued.as_str()], from_row)?;
        Ok(rows
            .filter_map(rusqlite::Result::transpose)
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn payload(&self, id: i64) -> Result<Option<String>> {
        Ok(self
            .db
            .conn()
            .prepare_cached("SELECT payload FROM sent_requests WHERE id = ?1")?
            .query_row([id], |row| row.get(0))
            .optional()?
            .flatten())
    }

    /// Notes what became of the one with this number and forgets what it carried; false when nothing changed.
    pub fn settle(&self, device: &str, uid: &str, state: SentState, error: Option<&str>) -> Result<bool> {
        let changed = self
            .db
            .conn()
            .prepare_cached(
                "UPDATE sent_requests SET state = ?3, error = ?4, next_try = NULL, payload = NULL
                 WHERE device_id = ?1 AND uid = ?2 AND state <> ?3",
            )?
            .execute(params![device, uid, state.as_str(), error])?;
        Ok(changed == 1)
    }

    pub fn postpone(&self, id: i64, tries: u32, next_try: i64) -> Result<()> {
        self.db
            .conn()
            .prepare_cached("UPDATE sent_requests SET tries = ?2, next_try = ?3 WHERE id = ?1 AND state = ?4")?
            .execute(params![id, tries, next_try, SentState::Queued.as_str()])?;
        Ok(())
    }

    /// Has what waits for the device sent at once; how many there are.
    pub fn hurry(&self, device: &str) -> Result<usize> {
        Ok(self
            .db
            .conn()
            .prepare_cached("UPDATE sent_requests SET next_try = 0 WHERE device_id = ?1 AND state = ?2")?
            .execute([device, SentState::Queued.as_str()])?)
    }

    /// Takes back what wasn't sent yet.
    pub fn cancel(&self, id: i64) -> Result<bool> {
        let removed = self
            .db
            .conn()
            .prepare_cached("DELETE FROM sent_requests WHERE id = ?1 AND state = ?2")?
            .execute(params![id, SentState::Queued.as_str()])?;
        Ok(removed == 1)
    }

    /// Drops what was settled and is older than `before`, or isn't among the newest `most`.
    pub fn prune(&self, before: i64, most: usize) -> Result<()> {
        self.db.conn().execute(
            "DELETE FROM sent_requests WHERE state <> ?1 AND (created_at < ?2 OR id NOT IN
             (SELECT id FROM sent_requests WHERE state <> ?1 ORDER BY created_at DESC, id DESC LIMIT ?3))",
            params![
                SentState::Queued.as_str(),
                before,
                i64::try_from(most).unwrap_or(i64::MAX)
            ],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sent(uid: &str, at: i64) -> (SentRequest, String) {
        let request = SentRequest {
            id: 0,
            uid: uid.into(),
            device_id: "aa".into(),
            device_name: "Pixel".into(),
            created_at: at,
            title: "a.iso".into(),
            items: 1,
            state: SentState::Queued,
            tries: 0,
            next_try: Some(at),
            error: None,
        };
        (request, "{}".into())
    }

    #[test]
    fn what_arrived_is_forgotten_and_not_sent_again() {
        let db = Database::open_in_memory().unwrap();
        let s = db.sent();
        let ids = s.insert_all(&[sent("u1", 1), sent("u2", 2)]).unwrap();
        let order: Vec<String> = s.all().unwrap().into_iter().map(|r| r.uid).collect();
        assert_eq!(order, ["u2", "u1"]);
        assert_eq!(s.queued("aa").unwrap().len(), 2);
        s.postpone(ids[0], 3, 99).unwrap();
        assert_eq!(
            (s.queued("aa").unwrap()[0].tries, s.queued("aa").unwrap()[0].next_try),
            (3, Some(99))
        );
        assert!(s.settle("aa", "u1", SentState::Delivered, None).unwrap());
        assert!(!s.settle("aa", "u1", SentState::Delivered, None).unwrap());
        assert!(
            !s.settle("bb", "u2", SentState::Delivered, None).unwrap(),
            "another device's"
        );
        assert_eq!(s.payload(ids[0]).unwrap(), None);
        assert!(!s.cancel(ids[0]).unwrap() && s.cancel(ids[1]).unwrap());
        assert_eq!((s.queued("aa").unwrap().len(), s.all().unwrap().len()), (0, 1));
    }

    #[test]
    fn old_ones_are_dropped_but_never_a_waiting_one() {
        let db = Database::open_in_memory().unwrap();
        let s = db.sent();
        s.insert_all(&[sent("u1", 1), sent("u2", 2), sent("u3", 3), sent("u4", 4)])
            .unwrap();
        for uid in ["u2", "u3", "u4"] {
            s.settle("aa", uid, SentState::Accepted, None).unwrap();
        }
        s.prune(3, 1).unwrap();
        let left: Vec<String> = s.all().unwrap().into_iter().map(|r| r.uid).collect();
        assert_eq!(left, ["u4", "u1"]);
    }
}
