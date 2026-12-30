//! Downloads sent to paired devices. What is sent (`payload`) is forgotten once it arrived.

use rusqlite::{OptionalExtension, Row, params};
use saganak_domain::requests::{FileState, SentFile, SentOffer, SentRequest, SentState};

use crate::{Database, Result};

const COLUMNS: &str = "id, uid, device_id, device_name, created_at, title, items, state, tries, next_try, error, offer,
    files, bytes, arrived, running, paused, failed, on_hold FROM sent_requests LEFT JOIN
    (SELECT uid AS offer_uid, COUNT(*) AS files, SUM(size) AS bytes,
        SUM(CASE state WHEN 'DONE' THEN size ELSE done END) AS arrived, SUM(state = 'RUNNING') AS running,
        SUM(state = 'PAUSED') AS paused, SUM(state = 'FAILED') AS failed
        FROM sent_files GROUP BY uid) ON offer_uid = uid";

/// An offer whose files may still be fetched.
const OPEN_OFFER: &str = "(offer = 1 AND state IN ('DELIVERED', 'ACCEPTED'))";

fn signed(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

fn unsigned(n: i64) -> u64 {
    u64::try_from(n).unwrap_or(0)
}

pub struct Sent<'a> {
    db: &'a Database,
}

fn offer_from(row: &Row<'_>) -> rusqlite::Result<Option<SentOffer>> {
    if !row.get::<_, bool>(11)? {
        return Ok(None);
    }
    let count = |i| row.get::<_, Option<i64>>(i).map(Option::unwrap_or_default);
    let idle = count(15)? == 0;
    Ok(Some(SentOffer {
        files: u32::try_from(count(12)?).unwrap_or(u32::MAX),
        size: unsigned(count(13)?),
        done: unsigned(count(14)?),
        paused: idle && count(16)? > 0,
        failed: idle && count(17)? > 0,
        on_hold: row.get(18)?,
    }))
}

fn file_from(row: &Row<'_>) -> rusqlite::Result<Option<SentFile>> {
    let Ok(state) = row.get::<_, String>(5)?.parse() else {
        return Ok(None);
    };
    Ok(Some(SentFile {
        no: row.get(0)?,
        name: row.get(1)?,
        size: unsigned(row.get(2)?),
        tag: row.get(3)?,
        place: row.get(4)?,
        state,
        done: unsigned(row.get(6)?),
        error: row.get(7)?,
    }))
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
        offer: offer_from(row)?,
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

    /// Saves an offer with its files.
    pub fn insert_offer(&self, s: &SentRequest, files: &[SentFile]) -> Result<i64> {
        let mut conn = self.db.conn();
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO sent_requests (uid, device_id, device_name, created_at, title, items, state, tries, next_try,
             error, payload, offer, touched_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, '{}', 1, ?4)",
            params![
                s.uid,
                s.device_id,
                s.device_name,
                s.created_at,
                s.title,
                s.items,
                s.state.as_str(),
                s.tries,
                s.next_try,
                s.error
            ],
        )?;
        let id = tx.last_insert_rowid();
        for f in files {
            tx.execute(
                "INSERT INTO sent_files (uid, no, name, size, tag, place, state, done, error)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    s.uid,
                    f.no,
                    f.name,
                    signed(f.size),
                    f.tag,
                    f.place,
                    f.state.as_str(),
                    signed(f.done),
                    f.error
                ],
            )?;
        }
        tx.commit()?;
        Ok(id)
    }

    /// The files of an offer, in the order they were chosen.
    pub fn files(&self, uid: &str) -> Result<Vec<SentFile>> {
        let conn = self.db.conn();
        let mut statement = conn.prepare_cached(
            "SELECT no, name, size, tag, place, state, done, error FROM sent_files WHERE uid = ?1 ORDER BY no",
        )?;
        let rows = statement.query_map([uid], file_from)?;
        Ok(rows
            .filter_map(rusqlite::Result::transpose)
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn file(&self, uid: &str, no: u32) -> Result<Option<SentFile>> {
        Ok(self
            .db
            .conn()
            .prepare_cached(
                "SELECT no, name, size, tag, place, state, done, error FROM sent_files WHERE uid = ?1 AND no = ?2",
            )?
            .query_row(params![uid, no], file_from)
            .optional()?
            .flatten())
    }

    /// An offer made to this device; nothing about offers made to others.
    pub fn offered(&self, device: &str, uid: &str) -> Result<Option<(i64, SentState)>> {
        let found: Option<(i64, String)> = self
            .db
            .conn()
            .prepare_cached("SELECT id, state FROM sent_requests WHERE device_id = ?1 AND uid = ?2 AND offer = 1")?
            .query_row([device, uid], |row| Ok((row.get(0)?, row.get(1)?)))
            .optional()?;
        Ok(found.and_then(|(id, state)| Some((id, state.parse().ok()?))))
    }

    /// Notes how far a file is; false when nothing changed or its end was already known.
    pub fn set_file(&self, uid: &str, no: u32, state: FileState, error: Option<&str>) -> Result<bool> {
        let changed = self
            .db
            .conn()
            .prepare_cached(
                "UPDATE sent_files SET state = ?3, error = ?4 WHERE uid = ?1 AND no = ?2
                 AND (state <> ?3 OR error IS NOT ?4) AND state NOT IN ('DONE', 'CANCELLED', 'LOST')",
            )?
            .execute(params![uid, no, state.as_str(), error])?;
        Ok(changed == 1)
    }

    /// Notes how much of a file is at the receiver.
    pub fn set_done(&self, uid: &str, no: u32, done: u64) -> Result<()> {
        self.db
            .conn()
            .prepare_cached("UPDATE sent_files SET done = min(?3, size) WHERE uid = ?1 AND no = ?2")?
            .execute(params![uid, no, signed(done)])?;
        Ok(())
    }

    /// Notes that something of an offer was asked for or answered, so its device does reach this one.
    pub fn touch(&self, uid: &str, now: i64) -> Result<()> {
        self.db
            .conn()
            .prepare_cached("UPDATE sent_requests SET touched_at = ?2, error = NULL WHERE uid = ?1")?
            .execute(params![uid, now])?;
        Ok(())
    }

    /// Holds the files of an accepted offer back, or lets them go again; false when nothing changed.
    pub fn set_on_hold(&self, id: i64, on: bool, now: i64) -> Result<bool> {
        let changed = self
            .db
            .conn()
            .prepare_cached(
                "UPDATE sent_requests SET on_hold = ?2, touched_at = ?3
                 WHERE id = ?1 AND offer = 1 AND state = 'ACCEPTED' AND on_hold <> ?2",
            )?
            .execute(params![id, on, now])?;
        Ok(changed == 1)
    }

    pub fn on_hold(&self, uid: &str) -> Result<bool> {
        let held = self
            .db
            .conn()
            .prepare_cached("SELECT on_hold FROM sent_requests WHERE uid = ?1")?
            .query_row([uid], |row| row.get(0))
            .optional()?;
        Ok(held.unwrap_or_default())
    }

    /// Takes an offer that is over out of the list; it is dropped once its device knows. A rejected one can't be
    /// brought back afterwards. False when it isn't over.
    pub fn hide(&self, id: i64, now: i64) -> Result<bool> {
        let changed = self
            .db
            .conn()
            .prepare_cached(
                "UPDATE sent_requests SET hidden = 1, touched_at = ?2,
                 end_due = CASE state WHEN 'REJECTED' THEN 1 ELSE end_due END,
                 state = CASE state WHEN 'REJECTED' THEN 'STOPPED' ELSE state END
                 WHERE id = ?1 AND offer = 1 AND hidden = 0 AND state NOT IN ('QUEUED', 'DELIVERED', 'ACCEPTED')",
            )?
            .execute(params![id, now])?;
        Ok(changed == 1)
    }

    /// The offers whose files may still be fetched and weren't since `before`. One that is held back isn't among them.
    pub fn stale(&self, before: i64) -> Result<Vec<String>> {
        let conn = self.db.conn();
        let mut statement = conn.prepare_cached(&format!(
            "SELECT uid FROM sent_requests WHERE {OPEN_OFFER} AND on_hold = 0 AND touched_at < ?1"
        ))?;
        let rows = statement.query_map([before], |row| row.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Ends an offer that isn't over, in `state`, and has its device told; false when it was over.
    pub fn end(&self, uid: &str, state: SentState, error: Option<&str>, now: i64) -> Result<bool> {
        let changed = self
            .db
            .conn()
            .prepare_cached(
                "UPDATE sent_requests SET state = ?2, error = ?3, touched_at = ?4, end_due = 1, next_try = NULL,
                 payload = NULL WHERE uid = ?1 AND offer = 1 AND state IN ('QUEUED', 'DELIVERED', 'ACCEPTED')",
            )?
            .execute(params![uid, state.as_str(), error, now])?;
        Ok(changed == 1)
    }

    /// The ended offers the device is still to be told about.
    pub fn ended(&self, device: &str) -> Result<Vec<String>> {
        let conn = self.db.conn();
        let mut statement =
            conn.prepare_cached("SELECT uid FROM sent_requests WHERE device_id = ?1 AND end_due = 1 ORDER BY id")?;
        let rows = statement.query_map([device], |row| row.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The device knows that these offers ended.
    pub fn end_told(&self, device: &str, uids: &[String]) -> Result<()> {
        let conn = self.db.conn();
        let mut statement =
            conn.prepare_cached("UPDATE sent_requests SET end_due = 0 WHERE device_id = ?1 AND uid = ?2")?;
        for uid in uids {
            statement.execute(params![device, uid])?;
        }
        Ok(())
    }

    /// Whether an offer still waits for its device or may be fetched.
    pub fn offers_open(&self) -> Result<bool> {
        Ok(self.db.conn().query_row(
            &format!(
                "SELECT EXISTS (SELECT 1 FROM sent_requests WHERE {OPEN_OFFER} OR (offer = 1 AND state = 'QUEUED'))"
            ),
            [],
            |row| row.get(0),
        )?)
    }

    /// Where the files are that offers which aren't over still need.
    pub fn open_places(&self) -> Result<Vec<String>> {
        let conn = self.db.conn();
        let mut statement = conn.prepare_cached(&format!(
            "SELECT place FROM sent_files WHERE state NOT IN ('DONE', 'CANCELLED', 'LOST') AND uid IN
             (SELECT uid FROM sent_requests WHERE {OPEN_OFFER} OR (offer = 1 AND state = 'QUEUED'))"
        ))?;
        let rows = statement.query_map([], |row| row.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Newest first, without those taken out of the list.
    pub fn all(&self) -> Result<Vec<SentRequest>> {
        let conn = self.db.conn();
        let mut statement = conn.prepare_cached(&format!(
            "SELECT {COLUMNS} WHERE hidden = 0 ORDER BY created_at DESC, id DESC"
        ))?;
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

    /// Notes what became of the one with this number and forgets what it carried; false when nothing changed. An offer
    /// that is accepted keeps the note that its device can't reach this one.
    pub fn settle(&self, device: &str, uid: &str, state: SentState, error: Option<&str>) -> Result<bool> {
        let changed = self
            .db
            .conn()
            .prepare_cached(
                "UPDATE sent_requests SET state = ?3, next_try = NULL, payload = NULL,
                 error = CASE WHEN offer = 1 AND ?3 = 'ACCEPTED' THEN coalesce(?4, error) ELSE ?4 END
                 WHERE device_id = ?1 AND uid = ?2 AND state <> ?3
                 AND NOT (offer = 1 AND state IN ('DONE', 'STOPPED', 'FAILED'))",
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

    /// Drops offers that were taken out of the list once their device knows or had until `before` to learn it, and links
    /// that were settled and are older than `before` or not among the newest `most`. Other offers stay.
    pub fn prune(&self, before: i64, most: usize) -> Result<()> {
        let conn = self.db.conn();
        conn.execute(
            "UPDATE sent_requests SET end_due = 0 WHERE end_due = 1 AND touched_at < ?1",
            [before],
        )?;
        conn.execute("DELETE FROM sent_requests WHERE hidden = 1 AND end_due = 0", [])?;
        conn.execute(
            "DELETE FROM sent_requests WHERE offer = 0 AND state <> ?1 AND (created_at < ?2 OR id NOT IN
             (SELECT id FROM sent_requests WHERE offer = 0 AND state <> ?1
              ORDER BY created_at DESC, id DESC LIMIT ?3))",
            params![
                SentState::Queued.as_str(),
                before,
                i64::try_from(most).unwrap_or(i64::MAX)
            ],
        )?;
        conn.execute(
            "DELETE FROM sent_files WHERE uid NOT IN (SELECT uid FROM sent_requests)",
            [],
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
            offer: None,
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

    fn file(no: u32, size: u64) -> SentFile {
        SentFile {
            no,
            name: format!("{no}.bin"),
            size,
            tag: "\"1-1\"".into(),
            place: format!("held:{no}"),
            state: FileState::Waiting,
            done: 0,
            error: None,
        }
    }

    /// An offer that arrived at its device.
    fn delivered(s: &Sent<'_>, uid: &str, at: i64, files: &[SentFile]) {
        s.insert_offer(&sent(uid, at).0, files).unwrap();
        assert!(s.settle("aa", uid, SentState::Delivered, None).unwrap());
    }

    fn state(s: &Sent<'_>, uid: &str) -> SentState {
        s.offered("aa", uid).unwrap().unwrap().1
    }

    /// A database as it was before the update that has `sql`.
    fn before_update(sql: &str) -> rusqlite::Connection {
        let update = crate::schema::MIGRATIONS.iter().position(|m| m.contains(sql)).unwrap();
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        for sql in &crate::schema::MIGRATIONS[..update] {
            conn.execute_batch(sql).unwrap();
        }
        conn.pragma_update(None, "user_version", update).unwrap();
        conn
    }

    #[test]
    fn what_an_older_version_sent_is_no_offer() {
        let mut conn = before_update("CREATE TABLE sent_files");
        conn.execute_batch(
            "INSERT INTO sent_requests (uid, device_id, device_name, created_at, title, items, state) \
             VALUES ('u1', 'aa', 'Pixel', 5, 'a.iso', 1, 'ACCEPTED');",
        )
        .unwrap();
        crate::schema::migrate(&mut conn).unwrap();
        let row = conn
            .query_row(&format!("SELECT {COLUMNS}"), [], from_row)
            .unwrap()
            .unwrap();
        assert_eq!((row.state, row.created_at, row.offer), (SentState::Accepted, 5, None));
    }

    #[test]
    fn an_offer_adds_up_its_files() {
        let db = Database::open_in_memory().unwrap();
        let s = db.sent();
        delivered(&s, "u1", 1, &[file(0, 10), file(1, 20), file(2, 30)]);
        let offer = || s.all().unwrap()[0].offer.unwrap();
        let whole = SentOffer {
            files: 3,
            size: 60,
            ..SentOffer::default()
        };
        assert_eq!(offer(), whole);
        s.set_done("u1", 0, 4).unwrap();
        s.set_done("u1", 1, 999).unwrap();
        assert_eq!(offer().done, 24, "never more than the file has");
        assert!(s.set_file("u1", 0, FileState::Done, None).unwrap());
        assert!(s.set_file("u1", 1, FileState::Failed, Some("storage")).unwrap());
        assert!(!s.set_file("u1", 1, FileState::Failed, Some("storage")).unwrap());
        assert!(s.set_file("u1", 2, FileState::Running, None).unwrap());
        assert_eq!((offer().done, offer().failed), (30, false), "one is still under way");
        assert!(s.set_file("u1", 2, FileState::Paused, None).unwrap());
        assert!(offer().failed && offer().paused);
        assert!(
            !s.set_file("u1", 0, FileState::Running, None).unwrap(),
            "it already arrived"
        );
        let states: Vec<FileState> = s.files("u1").unwrap().iter().map(|f| f.state).collect();
        assert_eq!(states, [FileState::Done, FileState::Failed, FileState::Paused]);
        assert_eq!(s.file("u1", 1).unwrap().unwrap().error.as_deref(), Some("storage"));
        assert_eq!(s.file("u1", 3).unwrap(), None);
        assert_eq!(s.offered("bb", "u1").unwrap(), None, "it wasn't offered to that device");
    }

    #[test]
    fn an_offer_that_ended_stays_ended_and_is_told_once() {
        let db = Database::open_in_memory().unwrap();
        let s = db.sent();
        delivered(&s, "u1", 1, &[file(0, 10)]);
        assert!(s.offers_open().unwrap());
        assert_eq!(s.open_places().unwrap(), ["held:0"]);
        assert!(s.end("u1", SentState::Stopped, None, 9).unwrap());
        assert!(!s.end("u1", SentState::Done, None, 9).unwrap());
        assert!(!s.settle("aa", "u1", SentState::Accepted, None).unwrap());
        assert_eq!(state(&s, "u1"), SentState::Stopped);
        assert!(!s.offers_open().unwrap());
        assert_eq!(s.open_places().unwrap(), Vec::<String>::new());
        assert_eq!(s.ended("aa").unwrap(), ["u1"]);
        assert_eq!(s.ended("bb").unwrap(), Vec::<String>::new());
        s.end_told("bb", &["u1".into()]).unwrap();
        assert_eq!(s.ended("aa").unwrap(), ["u1"], "another device can't say so");
        s.end_told("aa", &["u1".into()]).unwrap();
        assert_eq!(s.ended("aa").unwrap(), Vec::<String>::new());
    }

    #[test]
    fn offers_stay_until_they_are_removed() {
        let db = Database::open_in_memory().unwrap();
        let s = db.sent();
        for (uid, at) in [("open", 1), ("untold", 2), ("told", 3)] {
            delivered(&s, uid, at, &[file(0, 10)]);
        }
        s.touch("open", 50).unwrap();
        assert_eq!(s.stale(50).unwrap().len(), 2);
        assert!(s.end("untold", SentState::Stopped, None, 60).unwrap());
        assert!(s.end("told", SentState::Stopped, None, 60).unwrap());
        s.end_told("aa", &["told".into()]).unwrap();
        s.prune(55, 0).unwrap();
        assert_eq!(s.ended("aa").unwrap(), ["untold"]);
        s.prune(100, 0).unwrap();
        assert_eq!(
            s.ended("aa").unwrap(),
            Vec::<String>::new(),
            "the device had long enough to be told"
        );
        let left: Vec<String> = s.all().unwrap().into_iter().map(|r| r.uid).collect();
        assert_eq!(left, ["told", "untold", "open"], "only a person removes them");
        assert_eq!(s.files("told").unwrap().len(), 1);
    }

    #[test]
    fn an_accepted_offer_keeps_the_note_that_it_is_blocked() {
        let db = Database::open_in_memory().unwrap();
        let s = db.sent();
        s.insert_offer(&sent("u1", 1).0, &[file(0, 10)]).unwrap();
        s.settle("aa", "u1", SentState::Delivered, Some("blocked")).unwrap();
        s.settle("aa", "u1", SentState::Accepted, None).unwrap();
        let error = || s.all().unwrap().remove(0).error;
        assert_eq!(error().as_deref(), Some("blocked"));
        s.touch("u1", 5).unwrap();
        assert_eq!(error(), None, "it was reached");
    }

    #[test]
    fn an_offer_from_before_pausing_goes_on() {
        let mut conn = before_update("COLUMN on_hold");
        conn.execute_batch(
            "INSERT INTO sent_requests (uid, device_id, device_name, created_at, title, items, state, offer) \
             VALUES ('u1', 'aa', 'Pixel', 5, 'a.iso', 1, 'ACCEPTED', 1);",
        )
        .unwrap();
        crate::schema::migrate(&mut conn).unwrap();
        let row = conn
            .query_row(&format!("SELECT {COLUMNS} WHERE hidden = 0"), [], from_row)
            .unwrap()
            .unwrap();
        assert_eq!(row.offer, Some(SentOffer::default()));
    }

    #[test]
    fn only_an_accepted_offer_is_held_back() {
        let db = Database::open_in_memory().unwrap();
        let s = db.sent();
        let links = s.insert_all(&[sent("links", 1)]).unwrap()[0];
        assert!(s.settle("aa", "links", SentState::Accepted, None).unwrap());
        assert!(!s.set_on_hold(links, true, 5).unwrap(), "nothing is fetched from here");
        let id = s.insert_offer(&sent("u1", 1).0, &[file(0, 10)]).unwrap();
        assert!(s.settle("aa", "u1", SentState::Delivered, None).unwrap());
        assert!(!s.set_on_hold(id, true, 5).unwrap(), "it isn't accepted yet");
        assert!(s.settle("aa", "u1", SentState::Accepted, None).unwrap());

        let shown = || s.all().unwrap().into_iter().find_map(|r| r.offer).unwrap().on_hold;
        assert!(s.set_on_hold(id, true, 10).unwrap());
        assert!(!s.set_on_hold(id, true, 10).unwrap(), "it already is");
        assert!(shown() && s.on_hold("u1").unwrap());
        assert_eq!(s.stale(1000).unwrap(), Vec::<String>::new(), "it may wait for long");
        assert!(s.set_on_hold(id, false, 20).unwrap());
        assert!(!shown() && !s.on_hold("u1").unwrap());
        assert_eq!(s.stale(20).unwrap(), Vec::<String>::new());
        assert_eq!(s.stale(21).unwrap(), ["u1"], "its time starts anew");
    }

    #[test]
    fn what_is_taken_out_of_the_list_goes_once_its_device_knows() {
        let db = Database::open_in_memory().unwrap();
        let s = db.sent();
        let links = s.insert_all(&[sent("links", 1)]).unwrap()[0];
        assert!(s.settle("aa", "links", SentState::Rejected, None).unwrap());
        assert!(!s.hide(links, 5).unwrap(), "only files are taken out");
        for (uid, at) in [("shown", 2), ("rejected", 3), ("open", 4)] {
            delivered(&s, uid, at, &[file(0, 10)]);
        }
        let id = |uid: &str| s.offered("aa", uid).unwrap().unwrap().0;
        assert!(!s.hide(id("open"), 5).unwrap(), "it isn't over");
        assert!(s.end("shown", SentState::Done, None, 5).unwrap());
        s.end_told("aa", &["shown".into()]).unwrap();
        assert!(s.settle("aa", "rejected", SentState::Rejected, None).unwrap());
        let rejected = id("rejected");
        assert!(s.hide(rejected, 5).unwrap());
        assert!(!s.hide(rejected, 5).unwrap(), "it already is");

        let left = || -> Vec<String> { s.all().unwrap().into_iter().map(|r| r.uid).collect() };
        assert_eq!(left(), ["open", "shown", "links"]);
        assert_eq!(
            state(&s, "rejected"),
            SentState::Stopped,
            "it can't be brought back there"
        );
        assert_eq!(s.ended("aa").unwrap(), ["rejected"]);
        s.prune(0, 1).unwrap();
        assert_eq!(state(&s, "rejected"), SentState::Stopped, "its device doesn't know yet");
        s.end_told("aa", &["rejected".into()]).unwrap();
        s.prune(0, 1).unwrap();
        assert_eq!(s.offered("aa", "rejected").unwrap(), None);
        assert_eq!(s.files("rejected").unwrap(), Vec::new());
        assert_eq!(left(), ["open", "shown", "links"]);
    }
}
