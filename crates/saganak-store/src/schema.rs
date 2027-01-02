use rusqlite::Connection;

/// Each entry moves the database one version up; the version is kept in `PRAGMA user_version`.
pub(crate) const MIGRATIONS: &[&str] = &[
    r"
CREATE TABLE downloads (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    url TEXT NOT NULL,
    final_url TEXT,
    file_name TEXT NOT NULL,
    user_named INTEGER NOT NULL DEFAULT 0,
    mime_type TEXT,
    total_bytes INTEGER,
    downloaded_bytes INTEGER NOT NULL DEFAULT 0,
    status TEXT NOT NULL,
    resume_support TEXT NOT NULL,
    probed INTEGER NOT NULL DEFAULT 0,
    etag TEXT,
    last_modified TEXT,
    connections INTEGER NOT NULL,
    speed_limit INTEGER NOT NULL DEFAULT 0,
    avoid_metered INTEGER NOT NULL DEFAULT 0,
    networks TEXT,
    stream TEXT,
    storage_kind TEXT NOT NULL,
    dir_ref TEXT,
    sub_dir TEXT,
    category_subfolder INTEGER NOT NULL DEFAULT 0,
    part_ref TEXT,
    file_ref TEXT,
    progress_state TEXT,
    options TEXT,
    checksum_type TEXT,
    checksum_expected TEXT,
    checksum_actual TEXT,
    error_kind TEXT,
    error_message TEXT,
    scheduled_at INTEGER,
    created_at INTEGER NOT NULL,
    finished_at INTEGER,
    active_ms INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX downloads_created ON downloads (created_at);

CREATE TABLE logs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    time INTEGER NOT NULL,
    level TEXT NOT NULL,
    level_rank INTEGER NOT NULL,
    category TEXT NOT NULL,
    download_id INTEGER,
    title TEXT,
    message TEXT NOT NULL,
    detail TEXT,
    repeat INTEGER NOT NULL DEFAULT 1
);
CREATE INDEX logs_time ON logs (time);
CREATE INDEX logs_download ON logs (download_id, time);

CREATE TABLE traffic (
    hour INTEGER NOT NULL,
    domain TEXT NOT NULL,
    bytes INTEGER NOT NULL,
    peak INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (hour, domain)
) WITHOUT ROWID;

CREATE TABLE files (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL,
    domain TEXT NOT NULL,
    category TEXT NOT NULL,
    size INTEGER NOT NULL,
    active_ms INTEGER NOT NULL,
    completed INTEGER NOT NULL,
    finished_at INTEGER NOT NULL
);
CREATE INDEX files_finished ON files (finished_at);

CREATE TABLE kv (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
) WITHOUT ROWID;
",
    "ALTER TABLE downloads ADD COLUMN mirrors TEXT;",
    "ALTER TABLE downloads ADD COLUMN queue TEXT;",
    "ALTER TABLE downloads ADD COLUMN own_folder INTEGER NOT NULL DEFAULT 0;",
    "ALTER TABLE downloads ADD COLUMN output TEXT;",
    "ALTER TABLE downloads ADD COLUMN zip_pick TEXT;",
    "ALTER TABLE downloads ADD COLUMN page TEXT;",
    "ALTER TABLE downloads ADD COLUMN deleted_at INTEGER;",
    r"
ALTER TABLE downloads ADD COLUMN torrent TEXT;
ALTER TABLE downloads ADD COLUMN queue_pos INTEGER;
CREATE TABLE torrent_files (
    id INTEGER PRIMARY KEY,
    hash TEXT NOT NULL UNIQUE,
    hash_v2 TEXT,
    bytes BLOB NOT NULL,
    added_at INTEGER NOT NULL
);
CREATE TABLE torrent_state (
    download_id INTEGER PRIMARY KEY,
    priorities BLOB NOT NULL,
    renamed TEXT,
    done BLOB NOT NULL,
    uploaded INTEGER NOT NULL DEFAULT 0,
    seeding_ms INTEGER NOT NULL DEFAULT 0,
    idle_ms INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE torrent_receipts (
    download_id INTEGER NOT NULL,
    file_index INTEGER NOT NULL,
    created_ms INTEGER NOT NULL,
    PRIMARY KEY (download_id, file_index)
) WITHOUT ROWID;
",
    "ALTER TABLE traffic ADD COLUMN up_bytes INTEGER NOT NULL DEFAULT 0;",
    r"
CREATE TABLE requests (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    sender_kind TEXT NOT NULL,
    sender_key TEXT NOT NULL,
    sender_name TEXT NOT NULL,
    uid TEXT,
    received_at INTEGER NOT NULL,
    answered_at INTEGER,
    state TEXT NOT NULL,
    kind TEXT NOT NULL,
    title TEXT NOT NULL,
    hosts TEXT NOT NULL,
    items INTEGER NOT NULL,
    cookies INTEGER NOT NULL,
    choose INTEGER NOT NULL,
    link_key TEXT NOT NULL,
    payload TEXT,
    answer_due INTEGER NOT NULL DEFAULT 0
);
CREATE UNIQUE INDEX requests_uid ON requests (sender_key, uid) WHERE uid IS NOT NULL;
",
    r"
CREATE TABLE sent_requests (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    uid TEXT NOT NULL UNIQUE,
    device_id TEXT NOT NULL,
    device_name TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    title TEXT NOT NULL,
    items INTEGER NOT NULL,
    state TEXT NOT NULL,
    tries INTEGER NOT NULL DEFAULT 0,
    next_try INTEGER,
    error TEXT,
    payload TEXT
);
",
    // Older versions left the last run out of a finished torrent's time.
    "UPDATE files SET active_ms = 0 WHERE domain = 'bittorrent' AND completed = 1;",
    r"
ALTER TABLE files ADD COLUMN download_id INTEGER;
CREATE INDEX files_download ON files (download_id) WHERE download_id IS NOT NULL;
",
    "ALTER TABLE torrent_state ADD COLUMN complete_at INTEGER NOT NULL DEFAULT 0;",
    r"
ALTER TABLE sent_requests ADD COLUMN offer INTEGER NOT NULL DEFAULT 0;
ALTER TABLE sent_requests ADD COLUMN touched_at INTEGER;
ALTER TABLE sent_requests ADD COLUMN end_due INTEGER NOT NULL DEFAULT 0;
CREATE TABLE sent_files (
    uid TEXT NOT NULL,
    no INTEGER NOT NULL,
    name TEXT NOT NULL,
    size INTEGER NOT NULL,
    tag TEXT NOT NULL,
    place TEXT NOT NULL,
    state TEXT NOT NULL,
    done INTEGER NOT NULL DEFAULT 0,
    error TEXT,
    PRIMARY KEY (uid, no)
) WITHOUT ROWID;
CREATE TABLE received_files (
    device_id TEXT NOT NULL,
    uid TEXT NOT NULL,
    no INTEGER NOT NULL,
    download_id INTEGER NOT NULL,
    state TEXT NOT NULL,
    error TEXT,
    due INTEGER NOT NULL DEFAULT 1,
    changed_at INTEGER NOT NULL,
    PRIMARY KEY (device_id, uid, no)
) WITHOUT ROWID;
CREATE INDEX received_files_download ON received_files (download_id);
",
    r"
ALTER TABLE sent_requests ADD COLUMN on_hold INTEGER NOT NULL DEFAULT 0;
ALTER TABLE sent_requests ADD COLUMN hidden INTEGER NOT NULL DEFAULT 0;
",
    r"
ALTER TABLE downloads ADD COLUMN adopt TEXT;
CREATE TABLE imports (
    id INTEGER PRIMARY KEY,
    app TEXT NOT NULL,
    place TEXT NOT NULL,
    at INTEGER NOT NULL,
    finished INTEGER NOT NULL DEFAULT 0,
    report TEXT NOT NULL DEFAULT '{}'
);
CREATE TABLE import_items (
    import_id INTEGER NOT NULL,
    kind TEXT NOT NULL,
    key TEXT NOT NULL,
    before TEXT,
    after TEXT,
    PRIMARY KEY (import_id, kind, key)
) WITHOUT ROWID;
",
];

pub fn migrate(conn: &mut Connection) -> rusqlite::Result<()> {
    let current: usize = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
    for (index, sql) in MIGRATIONS.iter().enumerate().skip(current) {
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", index + 1)?;
        tx.commit()?;
    }
    Ok(())
}
