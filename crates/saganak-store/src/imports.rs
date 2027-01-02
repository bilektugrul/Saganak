//! The last import from another app: what came in and which settings it changed, so that it can be undone.

use rusqlite::{OptionalExtension, params};

use crate::{Database, Result};

pub struct Imports<'a> {
    db: &'a Database,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportRow {
    pub id: i64,
    pub app: String,
    pub place: String,
    pub at: i64,
    /// Off while it runs and after it was cut short.
    pub finished: bool,
    pub report: String,
}

/// Something an import added or changed, as JSON where that can be told.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImportChange {
    pub kind: String,
    pub key: String,
    pub before: Option<String>,
    pub after: Option<String>,
}

impl<'a> Imports<'a> {
    pub(crate) const fn new(db: &'a Database) -> Self {
        Self { db }
    }

    /// Notes a new import in the place of the one before it.
    pub fn start(&self, app: &str, place: &str, at: i64) -> Result<i64> {
        let mut conn = self.db.conn();
        let tx = conn.transaction()?;
        tx.execute_batch("DELETE FROM import_items; DELETE FROM imports;")?;
        tx.execute(
            "INSERT INTO imports (app, place, at) VALUES (?1, ?2, ?3)",
            params![app, place, at],
        )?;
        let id = tx.last_insert_rowid();
        tx.commit()?;
        Ok(id)
    }

    pub fn add(&self, id: i64, changes: &[ImportChange]) -> Result<()> {
        let mut conn = self.db.conn();
        let tx = conn.transaction()?;
        {
            let mut statement = tx.prepare_cached(
                "INSERT OR REPLACE INTO import_items (import_id, kind, key, before, after) VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            for c in changes {
                statement.execute(params![id, c.kind, c.key, c.before, c.after])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn end(&self, id: i64, finished: bool, report: &str) -> Result<()> {
        self.db.conn().execute(
            "UPDATE imports SET finished = ?2, report = ?3 WHERE id = ?1",
            params![id, finished, report],
        )?;
        Ok(())
    }

    pub fn forget(&self) -> Result<()> {
        self.db
            .conn()
            .execute_batch("BEGIN; DELETE FROM import_items; DELETE FROM imports; COMMIT;")?;
        Ok(())
    }

    pub fn last(&self) -> Result<Option<ImportRow>> {
        Ok(self
            .db
            .conn()
            .query_row(
                "SELECT id, app, place, at, finished, report FROM imports ORDER BY id DESC LIMIT 1",
                [],
                |row| {
                    Ok(ImportRow {
                        id: row.get(0)?,
                        app: row.get(1)?,
                        place: row.get(2)?,
                        at: row.get(3)?,
                        finished: row.get(4)?,
                        report: row.get(5)?,
                    })
                },
            )
            .optional()?)
    }

    pub fn changes(&self, id: i64) -> Result<Vec<ImportChange>> {
        let conn = self.db.conn();
        let mut statement =
            conn.prepare("SELECT kind, key, before, after FROM import_items WHERE import_id = ?1 ORDER BY kind, key")?;
        let rows = statement.query_map([id], |row| {
            Ok(ImportChange {
                kind: row.get(0)?,
                key: row.get(1)?,
                before: row.get(2)?,
                after: row.get(3)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

#[cfg(test)]
mod tests {
    use saganak_domain::download::{Download, Status};

    use super::*;

    fn change(key: &str) -> ImportChange {
        ImportChange {
            kind: "setting".into(),
            key: key.into(),
            before: Some("1".into()),
            after: None,
        }
    }

    #[test]
    fn only_the_last_import_is_kept() {
        let db = Database::open_in_memory().unwrap();
        let first = db.imports().start("MDM", "there", 5).unwrap();
        db.imports().add(first, &[change("a")]).unwrap();
        let second = db.imports().start("FLUD", "", 9).unwrap();
        db.imports().add(second, &[change("b"), change("c")]).unwrap();
        db.imports().end(second, true, "{}").unwrap();
        let last = db.imports().last().unwrap().unwrap();
        assert_eq!(
            (last.id, last.app.as_str(), last.at, last.finished),
            (second, "FLUD", 9, true)
        );
        assert_eq!(db.imports().changes(second).unwrap(), [change("b"), change("c")]);
        db.imports().forget().unwrap();
        assert_eq!(db.imports().last().unwrap(), None);
        assert_eq!(db.imports().changes(second).unwrap().len(), 0);
    }

    #[test]
    fn an_unreadable_loan_still_protects_the_files() {
        let db = Database::open_in_memory().unwrap();
        let id = db
            .downloads()
            .insert(&Download::new("https://files.example/a", "a", 1))
            .unwrap();
        db.conn()
            .execute("UPDATE downloads SET adopt = '{\"app\":' WHERE id = ?1", [id.0])
            .unwrap();
        assert!(db.downloads().get(id).unwrap().unwrap().adopt.is_some());
    }

    #[test]
    fn a_group_goes_in_as_a_whole() {
        let db = Database::open_in_memory().unwrap();
        let of = |name: &str| Download {
            status: Status::Paused,
            ..Download::new("https://files.example/a", name, 1)
        };
        let ids = db.downloads().insert_all(&[of("a"), of("b")]).unwrap();
        let names = ids.iter().map(|id| db.downloads().get(*id).unwrap().unwrap().file_name);
        assert_eq!(names.collect::<Vec<_>>(), ["a", "b"]);
        db.conn()
            .execute_batch(
                "CREATE TRIGGER refuse BEFORE INSERT ON downloads WHEN NEW.file_name = 'd'
                 BEGIN SELECT RAISE(ABORT, 'no'); END;",
            )
            .unwrap();
        assert!(db.downloads().insert_all(&[of("c"), of("d")]).is_err());
        let all: i64 = db
            .conn()
            .query_row("SELECT COUNT(*) FROM downloads", [], |r| r.get(0))
            .unwrap();
        assert_eq!(all, 2);
    }
}
