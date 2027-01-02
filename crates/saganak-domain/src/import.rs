//! Apps whose downloads can be imported, and what an imported download still borrows from its app.

use serde::{Deserialize, Serialize};

text_enum! {
    /// An app whose downloads can be imported.
    #[derive(Default)]
    pub enum App {
        QBittorrent = "QBITTORRENT",
        Mdm = "MDM",
        Idm = "IDM",
        Flud = "FLUD",
        Transmission = "TRANSMISSION",
        UTorrent = "UTORRENT",
        /// Torrent files or a list the user picked, from no particular app.
        #[default]
        Files = "FILES",
    }
}

impl App {
    /// The app's name; empty for plain files.
    pub const fn label(self) -> &'static str {
        match self {
            Self::QBittorrent => "qBittorrent",
            Self::Mdm => "Mister Download Manager",
            Self::Idm => "Internet Download Manager",
            Self::Flud => "Flud",
            Self::Transmission => "Transmission",
            Self::UTorrent => "uTorrent",
            Self::Files => "",
        }
    }

    /// Whether nothing but the user can tell if the app still uses its files: Android shows no other apps.
    pub const fn is_out_of_sight(self) -> bool {
        matches!(self, Self::Flud | Self::Files)
    }

    /// Its programs, in lower case without an extension; none where a running one can't be seen.
    pub const fn programs(self) -> &'static [&'static str] {
        match self {
            Self::QBittorrent => &["qbittorrent", "qbittorrent-nox"],
            Self::Mdm => &["misterdownloadmanager"],
            Self::Idm => &["idman"],
            Self::Transmission => &[
                "transmission",
                "transmission-qt",
                "transmission-gtk",
                "transmission-daemon",
            ],
            Self::UTorrent => &["utorrent", "bittorrent"],
            Self::Flud | Self::Files => &[],
        }
    }
}

/// What an imported download still borrows from the app it came from; gone once Sağanak has taken its files over.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Adopt {
    pub app: App,
    /// Torrent files to rename on the first start: path now, path then, both relative to the folder.
    pub renames: Vec<(String, String)>,
    pub part: Option<BorrowedPart>,
    /// The user said to use the files although they don't look like this torrent's.
    pub accepted: bool,
    /// The user said the app has let go of the files, where that can't be seen.
    pub released: bool,
}

/// The other app's partial file and how far it is.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BorrowedPart {
    pub from: String,
    /// Sağanak's own partial file, noted before the other one takes its place.
    pub to: Option<String>,
    pub segments: String,
}

text_enum! {
    /// A setting, or a few that belong together, that can come from another app.
    pub enum SettingKey {
        TorrentDir = "TORRENT_DIR",
        IncompleteDir = "INCOMPLETE_DIR",
        Layout = "LAYOUT",
        StartNow = "START_NOW",
        Preallocate = "PREALLOCATE",
        PartExtension = "PART_EXTENSION",
        ExcludedNames = "EXCLUDED_NAMES",
        DownLimit = "DOWN_LIMIT",
        UpLimit = "UP_LIMIT",
        MaxDownloads = "MAX_DOWNLOADS",
        MaxSeeds = "MAX_SEEDS",
        MaxActive = "MAX_ACTIVE",
        IgnoreSlow = "IGNORE_SLOW",
        SlowDown = "SLOW_DOWN",
        SlowUp = "SLOW_UP",
        SlowSecs = "SLOW_SECS",
        ShareLimits = "SHARE_LIMITS",
        Dht = "DHT",
        Lsd = "LSD",
        Protocol = "PROTOCOL",
        Encryption = "TORRENT_ENCRYPTION",
        Anonymous = "ANONYMOUS",
        MaxPeers = "MAX_PEERS",
        MaxChecking = "MAX_CHECKING",
        HashThreads = "HASH_THREADS",
        OpenFiles = "OPEN_FILES",
        HttpAnnounces = "HTTP_ANNOUNCES",
        TrackerTimeout = "TRACKER_TIMEOUT",
        ValidateHttps = "VALIDATE_HTTPS",
        AnnounceIp = "ANNOUNCE_IP",
        ExtraTrackers = "EXTRA_TRACKERS",
        PublicTrackers = "PUBLIC_TRACKERS",
        IpFilter = "IP_FILTER",
        IpFilterUrl = "IP_FILTER_URL",
        FilterTrackers = "FILTER_TRACKERS",
        Incoming = "INCOMING",
        Port = "PORT",
        PortForwarding = "PORT_FORWARDING",
        Adapter = "ADAPTER",
        Proxy = "PROXY",
        Dns = "DNS",
        SpeedLimit = "SPEED_LIMIT",
        Connections = "CONNECTIONS",
        UserAgent = "USER_AGENT",
        Clipboard = "CLIPBOARD",
        CloseToTray = "CLOSE_TO_TRAY",
        Folder = "FOLDER",
    }
}

impl SettingKey {
    /// The names of its fields in [`crate::settings::Settings`].
    pub const fn fields(self) -> &'static [&'static str] {
        match self {
            Self::TorrentDir => &["torrent_dir"],
            Self::IncompleteDir => &["torrent_incomplete_dir"],
            Self::Layout => &["torrent_content_layout"],
            Self::StartNow => &["torrent_start_now"],
            Self::Preallocate => &["torrent_preallocate"],
            Self::PartExtension => &["torrent_part_extension"],
            Self::ExcludedNames => &["torrent_excluded_names"],
            Self::DownLimit => &["torrent_download_limit"],
            Self::UpLimit => &["torrent_upload_limit"],
            Self::MaxDownloads => &["torrent_max_downloads"],
            Self::MaxSeeds => &["torrent_max_seeds"],
            Self::MaxActive => &["torrent_max_active"],
            Self::IgnoreSlow => &["torrent_ignore_slow"],
            Self::SlowDown => &["torrent_slow_down_kib"],
            Self::SlowUp => &["torrent_slow_up_kib"],
            Self::SlowSecs => &["torrent_slow_secs"],
            Self::ShareLimits => &["torrent_share_limits"],
            Self::Dht => &["torrent_dht"],
            Self::Lsd => &["torrent_lsd"],
            Self::Protocol => &["torrent_protocol"],
            Self::Encryption => &["torrent_encryption"],
            Self::Anonymous => &["torrent_anonymous"],
            Self::MaxPeers => &["torrent_max_peers_per_torrent"],
            Self::MaxChecking => &["torrent_max_checking"],
            Self::HashThreads => &["torrent_hashing_threads"],
            Self::OpenFiles => &["torrent_open_files"],
            Self::HttpAnnounces => &["torrent_max_http_announces"],
            Self::TrackerTimeout => &["torrent_stop_tracker_timeout_secs"],
            Self::ValidateHttps => &["torrent_validate_https"],
            Self::AnnounceIp => &["torrent_announce_ip"],
            Self::ExtraTrackers => &["torrent_extra_trackers"],
            Self::PublicTrackers => &["torrent_public_trackers_url", "torrent_public_trackers"],
            Self::IpFilter => &["torrent_ip_filter_path"],
            Self::IpFilterUrl => &["torrent_ip_filter_url"],
            Self::FilterTrackers => &["torrent_ip_filter_trackers"],
            Self::Incoming => &["torrent_incoming"],
            Self::Port => &["torrent_port"],
            Self::PortForwarding => &["torrent_upnp", "torrent_natpmp"],
            Self::Adapter => &["torrent_bind_adapter"],
            Self::Proxy => &[
                "proxy_mode",
                "proxy_url",
                "pac_url",
                "proxy_remote_dns",
                "proxy_http",
                "proxy_https",
            ],
            Self::Dns => &[
                "dns_mode",
                "dns_provider",
                "dns_protocol",
                "dns_servers",
                "dns_tls_name",
                "dns_doh_url",
                "dns_nextdns_id",
                "dns_fallback",
            ],
            Self::SpeedLimit => &["global_speed_limit"],
            Self::Connections => &["default_connections"],
            Self::UserAgent => &["default_user_agent", "user_agents"],
            Self::Clipboard => &["clipboard_detection"],
            Self::CloseToTray => &["close_to_tray"],
            Self::Folder => &["storage_dir", "storage_kind"],
        }
    }

    /// Whether a wrong value cuts connections off or weakens them, so the user picks it on purpose.
    pub const fn risky(self) -> bool {
        matches!(
            self,
            Self::ValidateHttps | Self::AnnounceIp | Self::Port | Self::Adapter | Self::Proxy
        )
    }
}

text_enum! {
    /// What is only imported when the user asks for it.
    pub enum SecretKind {
        ProxyPassword = "PROXY_PASSWORD",
        Cookies = "COOKIES",
    }
}

text_enum! {
    /// Things other apps hold that can't be imported.
    pub enum Unsupported {
        Tags = "TAGS",
        Categories = "CATEGORIES",
        Rss = "RSS",
        WatchFolders = "WATCH_FOLDERS",
        Schedules = "SCHEDULES",
        AltLimits = "ALT_LIMITS",
        EndsFirst = "ENDS_FIRST",
        SuperSeeding = "SUPER_SEEDING",
        RemoveWithFiles = "REMOVE_WITH_FILES",
        CategoryFolders = "CATEGORY_FOLDERS",
        Videos = "VIDEOS",
        Galleries = "GALLERIES",
        Packages = "PACKAGES",
        OtherLinks = "OTHER_LINKS",
        Passwords = "PASSWORDS",
        Cookies = "COOKIES",
        Statistics = "STATISTICS",
        Accounts = "ACCOUNTS",
    }
}
