//! The database newer versions can keep the torrents in. A copy of it is read: opening it could change it.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::{fs, io};

use rusqlite::types::FromSql;
use rusqlite::{Connection, OpenFlags, Row};
use saganak_domain::bencode;

use super::Around;
use super::resume::{Limit, Own, item, match_all};
use crate::input::MOST_ENTRIES;
use crate::{Bundle, ReadError, TorrentSource, file_label};

static NEXT: AtomicU32 = AtomicU32::new(0);

/// A copy of the database that goes away when it has been read.
struct CopiedDb {
    folder: PathBuf,
    file: PathBuf,
}

impl CopiedDb {
    fn of(database: &Path, scratch: &Path) -> io::Result<Self> {
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let folder = scratch.join(format!("import-{}-{number}", std::process::id()));
        fs::create_dir_all(&folder)?;
        let copy = Self {
            file: folder.join("torrents.db"),
            folder,
        };
        fs::copy(database, &copy.file)?;
        let log = |of: &Path| {
            let mut name = of.as_os_str().to_owned();
            name.push("-wal");
            PathBuf::from(name)
        };
        if log(database).is_file() {
            fs::copy(log(database), log(&copy.file))?;
        }
        Ok(copy)
    }
}

impl Drop for CopiedDb {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.folder);
    }
}

pub fn read(
    database: &Path,
    scratch: &Path,
    around: &Around<'_>,
    out: &mut Bundle,
    stop: &dyn Fn() -> bool,
) -> Result<(), ReadError> {
    let damaged = |_: rusqlite::Error| ReadError::Damaged(file_label(database));
    let copy = CopiedDb::of(database, scratch)?;
    let db = Connection::open_with_flags(&copy.file, OpenFlags::SQLITE_OPEN_READ_WRITE).map_err(damaged)?;
    let mut select = db.prepare("SELECT * FROM torrents").map_err(damaged)?;
    let mut rows = select.query([]).map_err(damaged)?;
    let mut count = 0;
    while let Some(row) = rows.next().map_err(damaged)? {
        if stop() {
            return Err(ReadError::Stopped);
        }
        count += 1;
        if count > MOST_ENTRIES {
            break;
        }
        let key: String = of(row, "torrent_id").unwrap_or_default();
        let data: Vec<u8> = of(row, "libtorrent_resume_data").unwrap_or_default();
        let torrent = of(row, "metadata")
            .filter(|b: &Vec<u8>| !b.is_empty())
            .map(TorrentSource::Bytes);
        let item = bencode::parse(&data, 64, 10_000_000)
            .ok()
            .and_then(|data| item(&key, &data, torrent, &own(row), around, out));
        match item {
            Some(item) => out.torrents.push(item),
            None => out.damaged.push(key),
        }
    }
    Ok(())
}

/// `None` also where this version of the database has no such column.
fn of<T: FromSql>(row: &Row<'_>, column: &str) -> Option<T> {
    row.get::<_, Option<T>>(column).ok().flatten()
}

fn own(row: &Row<'_>) -> Own {
    let text = |column: &str| of::<String>(row, column).unwrap_or_default();
    let int = |column: &str| of::<i64>(row, column);
    Own {
        name: text("name"),
        category: text("category"),
        comment: text("comment"),
        target: text("target_save_path"),
        tagged: !text("tags").is_empty(),
        ends_first: int("has_outer_pieces_priority").is_some_and(|n| n != 0),
        ratio: Limit::ratio(int("ratio_limit")),
        minutes: Limit::minutes(int("seeding_time_limit")),
        idle_minutes: Limit::minutes(int("inactive_seeding_time_limit")),
        match_all: match_all(&text("share_limits_mode")),
        action: text("share_limit_action"),
        stop: text("stop_condition"),
        order: int("queue_position").filter(|n| *n >= 0),
    }
}
