use crate::download::DownloadId;

text_enum! {
    pub enum LogLevel {
        Debug = "DEBUG",
        Info = "INFO",
        Warn = "WARN",
        Error = "ERROR",
    }
}

text_enum! {
    pub enum LogCategory {
        Queue = "QUEUE",
        Probe = "PROBE",
        Connection = "CONNECTION",
        Http = "HTTP",
        Network = "NETWORK",
        Storage = "STORAGE",
        System = "SYSTEM",
        Torrent = "TORRENT",
    }
}

/// One line of the log. `repeat` counts identical lines folded into it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogEntry {
    pub id: i64,
    pub time: i64,
    pub level: LogLevel,
    pub category: LogCategory,
    pub download_id: Option<DownloadId>,
    pub title: Option<String>,
    pub message: String,
    pub detail: Option<String>,
    pub repeat: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogFilter {
    pub download_id: Option<DownloadId>,
    pub min_level: LogLevel,
    pub search: String,
    pub limit: u32,
}

impl Default for LogFilter {
    fn default() -> Self {
        Self {
            download_id: None,
            min_level: LogLevel::Debug,
            search: String::new(),
            limit: 2_000,
        }
    }
}
