//! Incoming download requests. What a request carries (`payload`) is read apart, as it may be large and hold cookies.

use rusqlite::{OptionalExtension, Row, params};
use saganak_domain::requests::{IncomingRequest, RequestId, RequestState, Sender};

use crate::{Database, Result};

pub struct Requests<'a> {
    db: &'a Database,
}

pub struct NewRequest<'a> {
    /// Its id is ignored.
    pub request: &'a IncomingRequest,
    pub link_key: &'a str,
    pub payload: &'a str,
}

/// `None` for a row with a name only a newer version knows.
fn from_row(row: &Row<'_>) -> rusqlite::Result<Option<IncomingRequest>> {
    let (Ok(sender_kind), Ok(state), Ok(kind)) = (
        row.get::<_, String>(1)?.parse(),
        row.get::<_, String>(7)?.parse(),
        row.get::<_, String>(8)?.parse(),
    ) else {
        return Ok(None);
    };
    Ok(Some(IncomingRequest {
        id: RequestId(row.get(0)?),
        sender: Sender {
            kind: sender_kind,
            key: row.get(2)?,
            name: row.get(3)?,
        },
        uid: row.get(4)?,
        received_at: row.get(5)?,
        answered_at: row.get(6)?,
        state,
        kind,
        title: row.get(9)?,
        hosts: row.get(10)?,
        items: row.get(11)?,
        cookies: row.get(12)?,
        choose: row.get(13)?,
    }))
}

impl<'a> Requests<'a> {
    pub(crate) const fn new(db: &'a Database) -> Self {
        Self { db }
    }

    /// Saves them all or none.
    pub fn insert_all(&self, new: &[NewRequest<'_>]) -> Result<Vec<RequestId>> {
        let mut conn = self.db.conn();
        let tx = conn.transaction()?;
        let mut ids = Vec::with_capacity(new.len());
        {
            let mut statement = tx.prepare_cached(
                "INSERT INTO requests (sender_kind, sender_key, sender_name, uid, received_at, answered_at, state, kind,
                 title, hosts, items, cookies, choose, link_key, payload)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
            )?;
            for n in new {
                let r = n.request;
                statement.execute(params![
                    r.sender.kind.as_str(),
                    r.sender.key,
                    r.sender.name,
                    r.uid,
                    r.received_at,
                    r.answered_at,
                    r.state.as_str(),
                    r.kind.as_str(),
                    r.title,
                    r.hosts,
                    r.items,
                    r.cookies,
                    r.choose,
                    n.link_key,
                    n.payload
                ])?;
                ids.push(RequestId(tx.last_insert_rowid()));
            }
        }
        tx.commit()?;
        Ok(ids)
    }

    /// Newest first.
    pub fn all(&self) -> Result<Vec<IncomingRequest>> {
        let conn = self.db.conn();
        let mut statement = conn.prepare_cached(
            "SELECT id, sender_kind, sender_key, sender_name, uid, received_at, answered_at, state, kind, title, hosts,
             items, cookies, choose FROM requests ORDER BY received_at DESC, id DESC",
        )?;
        let rows = statement.query_map([], from_row)?;
        Ok(rows
            .filter_map(rusqlite::Result::transpose)
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn payload(&self, id: RequestId) -> Result<Option<String>> {
        Ok(self
            .db
            .conn()
            .prepare_cached("SELECT payload FROM requests WHERE id = ?1")?
            .query_row([id.0], |row| row.get(0))
            .optional()?
            .flatten())
    }

    /// The request a sender's number was given to.
    pub fn by_uid(&self, sender_key: &str, uid: &str) -> Result<Option<RequestId>> {
        Ok(self
            .db
            .conn()
            .prepare_cached("SELECT id FROM requests WHERE sender_key = ?1 AND uid = ?2")?
            .query_row([sender_key, uid], |row| row.get(0))
            .optional()?
            .map(RequestId))
    }

    /// The waiting request of a sender with the same content.
    pub fn waiting_with(&self, sender_key: &str, link_key: &str) -> Result<Option<RequestId>> {
        Ok(self
            .db
            .conn()
            .prepare_cached("SELECT id FROM requests WHERE sender_key = ?1 AND link_key = ?2 AND state = ?3")?
            .query_row([sender_key, link_key, RequestState::Waiting.as_str()], |row| row.get(0))
            .optional()?
            .map(RequestId))
    }

    pub fn refresh(&self, id: RequestId, payload: &str, cookies: bool, at: i64) -> Result<()> {
        self.db
            .conn()
            .prepare_cached("UPDATE requests SET payload = ?2, cookies = ?3, received_at = ?4 WHERE id = ?1")?
            .execute(params![id.0, payload, cookies, at])?;
        Ok(())
    }

    /// Moves it from one state to another; false when it was in another state.
    pub fn answer(&self, id: RequestId, from: RequestState, to: RequestState, at: Option<i64>) -> Result<bool> {
        let changed = self
            .db
            .conn()
            .prepare_cached(
                "UPDATE requests SET state = ?3, answered_at = ?4, answer_due = (sender_kind = 'DEVICE')
                 WHERE id = ?1 AND state = ?2",
            )?
            .execute(params![id.0, from.as_str(), to.as_str(), at])?;
        Ok(changed == 1)
    }

    /// The sender's numbered requests: the number, the state and whether the sender is still to be told.
    pub fn numbered(&self, sender_key: &str) -> Result<Vec<(String, RequestState, bool)>> {
        let conn = self.db.conn();
        let mut statement = conn.prepare_cached(
            "SELECT uid, state, answer_due FROM requests WHERE sender_key = ?1 AND uid IS NOT NULL ORDER BY id",
        )?;
        let rows = statement.query_map([sender_key], |row| {
            let (uid, due) = (row.get(0)?, row.get(2)?);
            let state = row.get::<_, String>(1)?.parse().ok();
            Ok(state.map(|state| (uid, state, due)))
        })?;
        Ok(rows
            .filter_map(rusqlite::Result::transpose)
            .collect::<rusqlite::Result<_>>()?)
    }

    /// The sender knows what became of the request with this number, and of the parts it was split into.
    pub fn told(&self, sender_key: &str, uid: &str) -> Result<()> {
        self.db
            .conn()
            .prepare_cached(
                "UPDATE requests SET answer_due = 0
                 WHERE sender_key = ?1 AND (uid = ?2 OR substr(uid, 1, length(?2) + 1) = ?2 || '#')",
            )?
            .execute([sender_key, uid])?;
        Ok(())
    }

    /// Forgets what it carries.
    pub fn wipe(&self, id: RequestId) -> Result<()> {
        self.db
            .conn()
            .prepare_cached("UPDATE requests SET payload = NULL WHERE id = ?1")?
            .execute([id.0])?;
        Ok(())
    }

    pub fn set_payload(&self, id: RequestId, payload: &str, cookies: bool) -> Result<()> {
        self.db
            .conn()
            .prepare_cached("UPDATE requests SET payload = ?2, cookies = ?3 WHERE id = ?1")?
            .execute(params![id.0, payload, cookies])?;
        Ok(())
    }

    /// The answered requests in `state` that still carry something.
    pub fn unwiped(&self, state: RequestState) -> Result<Vec<RequestId>> {
        let conn = self.db.conn();
        let mut statement = conn.prepare_cached("SELECT id FROM requests WHERE state = ?1 AND payload IS NOT NULL")?;
        let rows = statement.query_map([state.as_str()], |row| row.get(0).map(RequestId))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn delete(&self, ids: &[RequestId]) -> Result<()> {
        let mut conn = self.db.conn();
        let tx = conn.transaction()?;
        for id in ids {
            tx.execute("DELETE FROM requests WHERE id = ?1", [id.0])?;
        }
        tx.commit()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use saganak_domain::requests::{RequestKind, SenderKind};

    use super::*;

    fn request(uid: Option<&str>, at: i64) -> IncomingRequest {
        IncomingRequest {
            id: RequestId(0),
            sender: Sender {
                kind: SenderKind::Extension,
                key: "ext:firefox".into(),
                name: "Firefox".into(),
            },
            uid: uid.map(str::to_owned),
            received_at: at,
            answered_at: None,
            state: RequestState::Waiting,
            kind: RequestKind::Links,
            title: "a.iso".into(),
            hosts: "example.com".into(),
            items: 1,
            cookies: true,
            choose: false,
        }
    }

    fn insert(db: &Database, requests: &[IncomingRequest]) -> Result<Vec<RequestId>> {
        let new: Vec<NewRequest<'_>> = requests
            .iter()
            .map(|request| NewRequest {
                request,
                link_key: "key",
                payload: "{}",
            })
            .collect();
        db.requests().insert_all(&new)
    }

    #[test]
    fn requests_round_trip_newest_first() {
        let db = Database::open_in_memory().unwrap();
        let ids = insert(&db, &[request(None, 5), request(Some("u1"), 9)]).unwrap();
        let all = db.requests().all().unwrap();
        assert_eq!(
            all[1],
            IncomingRequest {
                id: ids[0],
                ..request(None, 5)
            }
        );
        assert_eq!(
            all[0],
            IncomingRequest {
                id: ids[1],
                ..request(Some("u1"), 9)
            }
        );
        assert_eq!(db.requests().by_uid("ext:firefox", "u1").unwrap(), Some(ids[1]));
        assert_eq!(db.requests().by_uid("ext:chrome", "u1").unwrap(), None);
        assert!(db.requests().waiting_with("ext:firefox", "key").unwrap().is_some());
        assert_eq!(db.requests().waiting_with("ext:firefox", "other").unwrap(), None);
        db.requests().refresh(ids[0], "{\"new\":1}", false, 20).unwrap();
        let first = &db.requests().all().unwrap()[0];
        assert_eq!((first.id, first.cookies), (ids[0], false));
        db.requests().delete(&ids).unwrap();
        assert_eq!(db.requests().all().unwrap().len(), 0);
    }

    #[test]
    fn a_request_is_answered_once() {
        let db = Database::open_in_memory().unwrap();
        let id = insert(&db, &[request(None, 5)]).unwrap()[0];
        let r = db.requests();
        assert!(
            r.answer(id, RequestState::Waiting, RequestState::Accepted, Some(7))
                .unwrap()
        );
        assert!(
            !r.answer(id, RequestState::Waiting, RequestState::Accepted, Some(8))
                .unwrap()
        );
        assert_eq!(r.all().unwrap()[0].answered_at, Some(7));
        assert_eq!(r.unwiped(RequestState::Accepted).unwrap(), [id]);
        r.wipe(id).unwrap();
        assert_eq!(r.payload(id).unwrap(), None);
        assert_eq!(r.unwiped(RequestState::Accepted).unwrap().len(), 0);
    }

    #[test]
    fn a_senders_number_is_kept_once_and_nothing_is_half_saved() {
        let db = Database::open_in_memory().unwrap();
        insert(&db, &[request(Some("u1"), 1)]).unwrap();
        assert!(insert(&db, &[request(None, 2), request(Some("u1"), 3)]).is_err());
        assert_eq!(db.requests().all().unwrap().len(), 1);
    }

    #[test]
    fn a_state_from_a_newer_version_is_skipped() {
        let db = Database::open_in_memory().unwrap();
        let ids = insert(&db, &[request(None, 1), request(None, 2)]).unwrap();
        db.conn()
            .execute("UPDATE requests SET state = 'SNOOZED' WHERE id = ?1", [ids[0].0])
            .unwrap();
        let left: Vec<RequestId> = db.requests().all().unwrap().iter().map(|r| r.id).collect();
        assert_eq!(left, [ids[1]]);
    }
}
