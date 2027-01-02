use std::str::FromStr;

use rusqlite::types::Type;
use rusqlite::{OptionalExtension, Row, ToSql, params, params_from_iter};
use saganak_domain::checksum::Checksum;
use saganak_domain::download::{
    Download, DownloadId, ErrorKind, Failure, NetworkChoice, ResumeSupport, Status, StorageKind, StorageTarget,
};
use saganak_domain::network::NetworkRule;

use crate::{Database, Result};

/// Stands among the connection types of a download that waits on public networks. Older versions skip it.
const NOT_PUBLIC: &str = "NOT_PUBLIC";

const COLUMNS: [&str; 44] = [
    "url",
    "final_url",
    "file_name",
    "user_named",
    "mime_type",
    "total_bytes",
    "downloaded_bytes",
    "status",
    "resume_support",
    "probed",
    "etag",
    "last_modified",
    "connections",
    "speed_limit",
    "avoid_metered",
    "networks",
    "stream",
    "storage_kind",
    "dir_ref",
    "sub_dir",
    "category_subfolder",
    "part_ref",
    "file_ref",
    "progress_state",
    "options",
    "checksum_type",
    "checksum_expected",
    "checksum_actual",
    "error_kind",
    "error_message",
    "scheduled_at",
    "created_at",
    "finished_at",
    "active_ms",
    "mirrors",
    "queue",
    "own_folder",
    "output",
    "zip_pick",
    "page",
    "deleted_at",
    "torrent",
    "queue_pos",
    "adopt",
];

pub struct Downloads<'a> {
    db: &'a Database,
}

fn insertion() -> String {
    let placeholders = (1..=COLUMNS.len())
        .map(|i| format!("?{i}"))
        .collect::<Vec<_>>()
        .join(", ");
    format!("INSERT INTO downloads ({}) VALUES ({placeholders})", COLUMNS.join(", "))
}

impl<'a> Downloads<'a> {
    pub(crate) const fn new(db: &'a Database) -> Self {
        Self { db }
    }

    /// Saves a new download and returns its id; the given id is ignored.
    pub fn insert(&self, download: &Download) -> Result<DownloadId> {
        let conn = self.db.conn();
        conn.prepare_cached(&insertion())?
            .execute(params_from_iter(fields(download)?))?;
        Ok(DownloadId(conn.last_insert_rowid()))
    }

    /// Adds all of them or, when one can't be added, none.
    pub fn insert_all(&self, downloads: &[Download]) -> Result<Vec<DownloadId>> {
        let mut conn = self.db.conn();
        let tx = conn.transaction()?;
        let mut ids = Vec::with_capacity(downloads.len());
        {
            let mut statement = tx.prepare_cached(&insertion())?;
            for download in downloads {
                statement.execute(params_from_iter(fields(download)?))?;
                ids.push(DownloadId(tx.last_insert_rowid()));
            }
        }
        tx.commit()?;
        Ok(ids)
    }

    pub fn update(&self, download: &Download) -> Result<()> {
        let sets = COLUMNS
            .iter()
            .enumerate()
            .map(|(i, c)| format!("{c} = ?{}", i + 1))
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!("UPDATE downloads SET {sets} WHERE id = ?{}", COLUMNS.len() + 1);
        let mut values = fields(download)?;
        values.push(Box::new(download.id.0));
        self.db.conn().prepare_cached(&sql)?.execute(params_from_iter(values))?;
        Ok(())
    }

    /// Writes only what changes while bytes arrive.
    pub fn save_progress(
        &self,
        id: DownloadId,
        downloaded_bytes: u64,
        progress_state: Option<&str>,
        active_ms: u64,
    ) -> Result<()> {
        self.db
            .conn()
            .prepare_cached(
                "UPDATE downloads SET downloaded_bytes = ?2, progress_state = ?3, active_ms = ?4 WHERE id = ?1",
            )?
            .execute(params![id.0, downloaded_bytes, progress_state, active_ms])?;
        Ok(())
    }

    pub fn get(&self, id: DownloadId) -> Result<Option<Download>> {
        let sql = format!("SELECT id, {} FROM downloads WHERE id = ?1", COLUMNS.join(", "));
        Ok(self
            .db
            .conn()
            .prepare_cached(&sql)?
            .query_row([id.0], from_row)
            .optional()?)
    }

    /// Oldest first, with the ids of downloads whose status this version doesn't know (they read as paused).
    pub fn all(&self) -> Result<(Vec<Download>, Vec<DownloadId>)> {
        let sql = format!("SELECT id, {} FROM downloads ORDER BY id", COLUMNS.join(", "));
        let conn = self.db.conn();
        let mut stmt = conn.prepare_cached(&sql)?;
        let rows = stmt.query_map([], read_row)?;
        let mut downloads = Vec::new();
        let mut unknown = Vec::new();
        for row in rows {
            let (download, unknown_status) = row?;
            if unknown_status {
                unknown.push(download.id);
            }
            downloads.push(download);
        }
        Ok((downloads, unknown))
    }

    pub fn set_queue_pos(&self, positions: &[(DownloadId, i64)]) -> Result<()> {
        let mut conn = self.db.conn();
        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare_cached("UPDATE downloads SET queue_pos = ?2 WHERE id = ?1")?;
            for (id, at) in positions {
                stmt.execute(params![id.0, at])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn delete(&self, ids: &[DownloadId]) -> Result<()> {
        let mut conn = self.db.conn();
        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare_cached("DELETE FROM downloads WHERE id = ?1")?;
            for id in ids {
                stmt.execute([id.0])?;
            }
        }
        tx.commit()?;
        Ok(())
    }
}

fn fields(d: &Download) -> Result<Vec<Box<dyn ToSql>>> {
    let (avoid_metered, networks) = match &d.network {
        NetworkChoice::Settings { avoid_metered } => (*avoid_metered, None),
        NetworkChoice::Own(rule) => (rule.avoid_metered, Some(net_names(rule))),
    };
    let stream = d.stream.as_ref().map(serde_json::to_string).transpose()?;
    let options = if d.options.is_empty() {
        None
    } else {
        Some(serde_json::to_string(&d.options)?)
    };
    let output = if d.output.is_default() {
        None
    } else {
        Some(serde_json::to_string(&d.output)?)
    };
    let zip_pick = if d.zip_pick.is_empty() {
        None
    } else {
        Some(serde_json::to_string(&d.zip_pick)?)
    };
    let page = d.page.as_ref().map(serde_json::to_string).transpose()?;
    let checksum = d.checksum.as_ref();
    let failure = d.failure.as_ref();
    Ok(vec![
        Box::new(d.url.clone()),
        Box::new(d.final_url.clone()),
        Box::new(d.file_name.clone()),
        Box::new(d.user_named),
        Box::new(d.mime_type.clone()),
        Box::new(d.total_bytes),
        Box::new(d.downloaded_bytes),
        Box::new(d.status.as_str()),
        Box::new(d.resume_support.as_str()),
        Box::new(d.probed),
        Box::new(d.etag.clone()),
        Box::new(d.last_modified.clone()),
        Box::new(d.connections),
        Box::new(d.speed_limit),
        Box::new(avoid_metered),
        Box::new(networks),
        Box::new(stream),
        Box::new(d.storage.kind.as_str()),
        Box::new(d.storage.dir_ref.clone()),
        Box::new(d.storage.sub_dir.clone()),
        Box::new(d.storage.category_subfolder),
        Box::new(d.part_ref.clone()),
        Box::new(d.file_ref.clone()),
        Box::new(d.progress_state.clone()),
        Box::new(options),
        Box::new(checksum.map(|c| c.kind.as_str())),
        Box::new(checksum.map(|c| c.expected.clone())),
        Box::new(checksum.and_then(|c| c.actual.clone())),
        Box::new(failure.map(|f| f.kind.as_str())),
        Box::new(failure.and_then(|f| f.message.clone())),
        Box::new(d.scheduled_at),
        Box::new(d.created_at),
        Box::new(d.finished_at),
        Box::new(d.active_ms),
        Box::new((!d.mirrors.is_empty()).then(|| d.mirrors.join("\n"))),
        Box::new(d.queue.clone()),
        Box::new(d.storage.own_folder),
        Box::new(output),
        Box::new(zip_pick),
        Box::new(page),
        Box::new(d.deleted_at),
        Box::new(d.torrent.as_ref().map(serde_json::to_string).transpose()?),
        Box::new(d.queue_pos),
        Box::new(d.adopt.as_ref().map(serde_json::to_string).transpose()?),
    ])
}

fn from_row(row: &Row<'_>) -> rusqlite::Result<Download> {
    read_row(row).map(|(download, _)| download)
}

fn read_row(row: &Row<'_>) -> rusqlite::Result<(Download, bool)> {
    let (status, unknown_status) = parse_or(row, 8, Status::Paused)?;
    let networks: Option<String> = row.get(16)?;
    let avoid_metered: bool = row.get(15)?;
    let network = match networks {
        None => NetworkChoice::Settings { avoid_metered },
        Some(names) => NetworkChoice::Own(parse_rule(&names, avoid_metered)),
    };
    let checksum = match row.get::<_, Option<String>>(26)? {
        Some(kind) => Some(Checksum {
            kind: parse_text(26, &kind)?,
            expected: row.get::<_, Option<String>>(27)?.unwrap_or_default(),
            actual: row.get(28)?,
        }),
        None => None,
    };
    let failure = match row.get::<_, Option<String>>(29)? {
        Some(kind) => Some(Failure {
            kind: kind.parse().unwrap_or(ErrorKind::Unknown),
            message: row.get(30)?,
        }),
        None => None,
    };
    let download = Download {
        id: DownloadId(row.get(0)?),
        url: row.get(1)?,
        final_url: row.get(2)?,
        file_name: row.get(3)?,
        user_named: row.get(4)?,
        mime_type: row.get(5)?,
        total_bytes: row.get(6)?,
        downloaded_bytes: row.get(7)?,
        status,
        resume_support: parse_or(row, 9, ResumeSupport::Unknown)?.0,
        probed: row.get(10)?,
        etag: row.get(11)?,
        last_modified: row.get(12)?,
        connections: row.get(13)?,
        speed_limit: row.get(14)?,
        network,
        stream: parse_json(row, 17)?,
        storage: StorageTarget {
            kind: parse_or(row, 18, StorageKind::Default)?.0,
            dir_ref: row.get(19)?,
            sub_dir: row.get(20)?,
            category_subfolder: row.get(21)?,
            own_folder: row.get(37)?,
        },
        part_ref: row.get(22)?,
        file_ref: row.get(23)?,
        progress_state: row.get(24)?,
        options: parse_json(row, 25)?.unwrap_or_default(),
        checksum,
        failure,
        scheduled_at: row.get(31)?,
        created_at: row.get(32)?,
        finished_at: row.get(33)?,
        active_ms: row.get(34)?,
        mirrors: row
            .get::<_, Option<String>>(35)?
            .map_or_default(|m| m.lines().filter(|l| !l.trim().is_empty()).map(str::to_owned).collect()),
        queue: row.get(36)?,
        output: parse_json(row, 38)?.unwrap_or_default(),
        zip_pick: parse_json(row, 39)?.unwrap_or_default(),
        page: parse_json(row, 40)?,
        deleted_at: row.get(41)?,
        torrent: parse_json(row, 42)?,
        queue_pos: row.get(43)?,
        // Files marked as another app's stay so even when the mark can't be read.
        adopt: row
            .get::<_, Option<String>>(44)?
            .map(|text| Box::new(serde_json::from_str(&text).unwrap_or_default())),
    };
    Ok((download, unknown_status))
}

/// Reads a text enum, using `fallback` for a name this version doesn't know; the flag tells which happened.
fn parse_or<T: FromStr>(row: &Row<'_>, index: usize, fallback: T) -> rusqlite::Result<(T, bool)> {
    let text = row.get::<_, String>(index)?;
    Ok(text.parse().map_or((fallback, true), |value| (value, false)))
}

fn parse_text<T: FromStr>(index: usize, text: &str) -> rusqlite::Result<T>
where
    T::Err: std::error::Error + Send + Sync + 'static,
{
    text.parse()
        .map_err(|e| rusqlite::Error::FromSqlConversionFailure(index, Type::Text, Box::new(e)))
}

fn parse_json<T: serde::de::DeserializeOwned>(row: &Row<'_>, index: usize) -> rusqlite::Result<Option<T>> {
    row.get::<_, Option<String>>(index)?
        .map(|text| {
            serde_json::from_str(&text)
                .map_err(|e| rusqlite::Error::FromSqlConversionFailure(index, Type::Text, Box::new(e)))
        })
        .transpose()
}

fn net_names(rule: &NetworkRule) -> String {
    let types = rule.types.iter().map(|t| t.as_str());
    types
        .chain(rule.avoid_public.then_some(NOT_PUBLIC))
        .collect::<Vec<_>>()
        .join(",")
}

fn parse_rule(names: &str, avoid_metered: bool) -> NetworkRule {
    let names = || names.split(',').map(str::trim);
    NetworkRule {
        avoid_metered,
        avoid_public: names().any(|name| name == NOT_PUBLIC),
        types: names().filter_map(|name| name.parse().ok()).collect(),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use saganak_domain::checksum::ChecksumType;
    use saganak_domain::download::{ErrorKind, ResumeSupport, Status};
    use saganak_domain::network::NetType;
    use saganak_domain::request::{RequestOptions, StreamChoice, Subtitle};

    use super::*;

    #[test]
    fn torrent_spec_and_queue_position_round_trip() {
        let db = Database::open_in_memory().unwrap();
        let mut d = Download::new("magnet:?xt=urn:btih:aa", "Pack", 1);
        d.torrent = Some(saganak_domain::torrent::TorrentSpec {
            root_name: Some("Mine".into()),
            ..saganak_domain::torrent::TorrentSpec::default()
        });
        d.queue_pos = Some(4);
        let id = db.downloads().insert(&d).unwrap();
        let read = db.downloads().get(id).unwrap().unwrap();
        assert_eq!(read.torrent, d.torrent);
        assert_eq!(read.queue_pos, Some(4));
        db.downloads().set_queue_pos(&[(id, 9)]).unwrap();
        assert_eq!(db.downloads().get(id).unwrap().unwrap().queue_pos, Some(9));
    }

    #[test]
    fn a_version_eight_database_moves_to_nine() {
        let mut conn = rusqlite::Connection::open_in_memory().unwrap();
        for sql in &crate::schema::MIGRATIONS[..8] {
            conn.execute_batch(sql).unwrap();
        }
        conn.pragma_update(None, "user_version", 8).unwrap();
        crate::schema::migrate(&mut conn).unwrap();
        let version: usize = conn.pragma_query_value(None, "user_version", |r| r.get(0)).unwrap();
        assert_eq!(version, crate::schema::MIGRATIONS.len());
        for table in ["torrent_files", "torrent_state", "torrent_receipts"] {
            let n: i64 = conn
                .query_row("SELECT COUNT(*) FROM sqlite_master WHERE name = ?1", [table], |r| {
                    r.get(0)
                })
                .unwrap();
            assert_eq!(n, 1, "{table}");
        }
    }

    fn sample() -> Download {
        let mut d = Download::new("https://example.com/a.mkv", "a.mkv", 1_000);
        d.total_bytes = Some(1000);
        d.status = Status::Paused;
        d.resume_support = ResumeSupport::Supported;
        d.network = NetworkChoice::Own(NetworkRule {
            avoid_metered: true,
            avoid_public: true,
            types: BTreeSet::from([NetType::Wifi]),
        });
        d.options = RequestOptions {
            user_agent: Some("UA".into()),
            cookies: Some("a=1; b=2".into()),
            headers: [("X-Test".to_owned(), "1".to_owned())].into(),
            ..RequestOptions::default()
        };
        d.stream = Some(StreamChoice {
            subtitles: vec![Subtitle::new("https://x/tr.vtt")],
            ..StreamChoice::default()
        });
        d.checksum = Some(Checksum {
            kind: ChecksumType::Sha256,
            expected: "ab".into(),
            actual: None,
        });
        d.failure = Some(Failure {
            kind: ErrorKind::Challenge,
            message: Some("HTTP 403".into()),
        });
        d.output = saganak_domain::output::OutputSpec {
            container: Some(saganak_domain::output::Container::Mp3),
            audio_bitrate: Some(192),
            clip: Some(saganak_domain::output::Clip {
                start_ms: 1000,
                end_ms: 9000,
                precise: false,
            }),
            ..Default::default()
        };
        d
    }

    #[test]
    fn networks_of_a_newer_version_are_skipped() {
        let rule = parse_rule("WIFI, SATELLITE,NOT_PUBLIC", false);
        let expected = NetworkRule {
            avoid_metered: false,
            avoid_public: true,
            types: BTreeSet::from([NetType::Wifi]),
        };
        assert_eq!(rule, expected);
        assert_eq!(parse_rule(&net_names(&rule), false), expected);
        assert!(!parse_rule("WIRED", false).avoid_public);
    }

    #[test]
    fn unknown_names_from_a_newer_version_still_load() {
        let db = Database::open_in_memory().unwrap();
        let downloads = db.downloads();
        let id = downloads.insert(&sample()).unwrap();
        db.conn()
            .execute(
                "UPDATE downloads SET status = 'FUTURE', error_kind = 'X', resume_support = 'MAYBE', \
                 storage_kind = 'CLOUD' WHERE id = ?1",
                [id.0],
            )
            .unwrap();
        let (all, unknown) = downloads.all().unwrap();
        assert_eq!(unknown, vec![id]);
        let d = &all[0];
        assert_eq!(d.status, Status::Paused);
        assert_eq!(d.failure.as_ref().map(|f| f.kind), Some(ErrorKind::Unknown));
        assert_eq!(d.resume_support, ResumeSupport::Unknown);
        assert_eq!(d.storage.kind, StorageKind::Default);
        assert_eq!(downloads.get(id).unwrap().map(|d| d.status), Some(Status::Paused));
    }

    #[test]
    fn round_trips_updates_and_deletes() {
        let db = Database::open_in_memory().unwrap();
        let downloads = db.downloads();
        let item = sample();
        let id = downloads.insert(&item).unwrap();
        let loaded = downloads.get(id).unwrap().unwrap();
        assert_eq!(loaded, Download { id, ..item });

        let mut changed = loaded.clone();
        changed.downloaded_bytes = 500;
        changed.failure = None;
        changed.network = NetworkChoice::Settings { avoid_metered: true };
        downloads.update(&changed).unwrap();
        assert_eq!(downloads.all().unwrap().0, [changed.clone()]);

        downloads.save_progress(id, 700, Some("0:999:700"), 42).unwrap();
        let saved = downloads.get(id).unwrap().unwrap();
        assert_eq!(
            (saved.downloaded_bytes, saved.progress_state.as_deref(), saved.active_ms),
            (700, Some("0:999:700"), 42)
        );

        changed.deleted_at = Some(5);
        downloads.update(&changed).unwrap();
        assert_eq!(downloads.get(id).unwrap().unwrap().deleted_at, Some(5));

        downloads.delete(&[id]).unwrap();
        assert_eq!(downloads.all().unwrap().0, Vec::<Download>::new());
        assert!(downloads.get(id).unwrap().is_none());
    }
}
