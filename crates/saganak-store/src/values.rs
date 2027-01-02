use rusqlite::OptionalExtension;
use saganak_domain::settings::Settings;

use crate::{Database, Error, Result};

const SETTINGS: &str = "settings";

/// Torrent engine state that belongs to this machine; never part of a backup.
pub mod keys {
    pub const TORRENT_PORT: &str = "torrent.port";
    pub const TORRENT_DHT_PORT: &str = "torrent.dht_port";
    pub const TORRENT_LAST_LAYOUT: &str = "torrent.last_layout";
    pub const TORRENT_CLEAN_EXIT: &str = "torrent.clean_exit";
    pub const TORRENT_FIREWALL_ASKED: &str = "torrent.firewall_asked";
    pub const TORRENT_SHARE_CONSENT: &str = "torrent.share_consent";
    pub const TORRENT_LINKS_ASKED: &str = "torrent.links_asked";
    pub const TORRENT_BANNED: &str = "torrent.banned";
    pub const TORRENT_UPLOAD_MEASURES: &str = "torrent.upload_measures";
    pub const TORRENT_PUBLIC_TRACKERS: &str = "torrent.public_trackers";
    pub const TORRENT_IP_FILTER: &str = "torrent.ip_filter";
    pub const TORRENT_DEFAULTS: &str = "torrent.defaults";
}

/// Small named values: the settings, learned server limits, the last clipboard link.
pub struct Values<'a> {
    db: &'a Database,
}

impl<'a> Values<'a> {
    pub(crate) const fn new(db: &'a Database) -> Self {
        Self { db }
    }

    pub fn get(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .db
            .conn()
            .prepare_cached("SELECT value FROM kv WHERE key = ?1")?
            .query_row([key], |row| row.get(0))
            .optional()?)
    }

    pub fn set(&self, key: &str, value: &str) -> Result<()> {
        self.db
            .conn()
            .prepare_cached(
                "INSERT INTO kv (key, value) VALUES (?1, ?2) ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            )?
            .execute([key, value])?;
        Ok(())
    }

    pub fn remove(&self, key: &str) -> Result<()> {
        self.db
            .conn()
            .prepare_cached("DELETE FROM kv WHERE key = ?1")?
            .execute([key])?;
        Ok(())
    }

    /// Keys starting with `prefix`, with their values.
    pub fn with_prefix(&self, prefix: &str) -> Result<Vec<(String, String)>> {
        let conn = self.db.conn();
        let mut stmt = conn.prepare_cached("SELECT key, value FROM kv WHERE key >= ?1 AND key < ?2 ORDER BY key")?;
        let upper = format!("{prefix}\u{10FFFF}");
        let rows = stmt.query_map([prefix, upper.as_str()], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The saved settings; the defaults before anything is saved.
    pub fn settings(&self) -> Result<Settings> {
        match self.get(SETTINGS)? {
            Some(text) => serde_json::from_str(&text).map_err(|e| Error::Corrupt(e.to_string())),
            None => Ok(Settings::default()),
        }
    }

    pub fn save_settings(&self, settings: &Settings) -> Result<()> {
        let text = serde_json::to_string(settings).map_err(|e| Error::Corrupt(e.to_string()))?;
        self.set(SETTINGS, &text)
    }
}

#[cfg(test)]
mod tests {
    use saganak_domain::settings::{ListDensity, ThemeMode, UserAgentPreset};

    use super::*;

    #[test]
    fn settings_from_before_torrents_load_with_torrent_defaults() {
        let db = Database::open_in_memory().unwrap();
        let values = db.values();
        values.set(SETTINGS, r#"{"accent":2,"max_concurrent":4}"#).unwrap();
        let settings = values.settings().unwrap();
        assert_eq!(settings.max_concurrent, 4);
        assert!(settings.torrent_enabled && settings.torrent_dht && settings.torrent_incoming);
        assert_eq!(settings.torrent_excluded_names, ["*.lnk", "*.scr", "*.url"]);
        assert_eq!(settings.torrent_max_downloads, 3);
        values
            .set(
                SETTINGS,
                r#"{"torrent_protocol":"QUIC","torrent_content_layout":"FLAT","torrent_merge_trackers":"X"}"#,
            )
            .unwrap();
        let settings = values.settings().unwrap();
        assert_eq!(
            settings.torrent_protocol,
            saganak_domain::torrent::PeerProtocol::TcpAndUtp
        );
        assert_eq!(
            settings.torrent_content_layout,
            saganak_domain::torrent::ContentLayout::Subfolder
        );
        assert_eq!(
            settings.torrent_merge_trackers,
            saganak_domain::torrent::MergeTrackers::Ask
        );
    }

    #[test]
    fn settings_with_values_from_a_newer_version_still_load() {
        let db = Database::open_in_memory().unwrap();
        let values = db.values();
        values
            .set(
                SETTINGS,
                r#"{"list_columns":["SPEED","RATIO_X"],"theme_mode":"NEON","accent":3}"#,
            )
            .unwrap();
        let settings = values.settings().unwrap();
        assert_eq!(settings.list_columns, vec![saganak_domain::settings::ListColumn::Speed]);
        assert_eq!(settings.theme_mode, ThemeMode::System);
        assert_eq!(settings.accent, 3);
        for (saved, density) in [
            ("NORMAL", ListDensity::Normal),
            ("COMPACT", ListDensity::Compact),
            ("ROOMY", ListDensity::Comfortable),
        ] {
            values.set(SETTINGS, &format!(r#"{{"density":"{saved}"}}"#)).unwrap();
            assert_eq!(values.settings().unwrap().density, density);
        }
    }

    #[test]
    fn values_and_settings_survive_reopening() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let path = dir.path().join("saganak.db");
        {
            let db = Database::open(&path).unwrap();
            let values = db.values();
            assert_eq!(values.settings().unwrap(), Settings::default());
            let mut settings = Settings {
                theme_mode: ThemeMode::Dark,
                global_speed_limit: 5_000_000_000,
                ..Settings::default()
            };
            settings.user_agents.push(UserAgentPreset::new("Benim", "UA"));
            settings.default_user_agent = Some("Benim".into());
            values.save_settings(&settings).unwrap();
            values.set("last_clip", "https://example.com/a?b=c").unwrap();
            values.set("host_rate.a.com", "3:8000:0").unwrap();
            values.set("host_rate.b.com", "2:0:0").unwrap();
            values.set("host_ratez", "x").unwrap();
        }
        let db = Database::open(&path).unwrap();
        let values = db.values();
        assert_eq!(values.settings().unwrap().effective_user_agent("p"), "UA");
        assert_eq!(
            values.get("last_clip").unwrap().as_deref(),
            Some("https://example.com/a?b=c")
        );
        assert_eq!(values.with_prefix("host_rate.").unwrap().len(), 2);
        values.remove("last_clip").unwrap();
        assert_eq!(values.get("last_clip").unwrap(), None);
    }
}
