use serde::{Deserialize, Serialize};

use crate::agents::{ANDROID_USER_AGENT, WINDOWS_USER_AGENT};
use crate::download::StorageKind;
use crate::network::{NetColumn, NetType, NetworkRule, TransferKind};
use crate::site_rules::SiteRule;
use crate::torrent::{
    ContentLayout, Encryption, MergeTrackers, PeerProtocol, PieceOrder, SessionFrom, ShareAfter, ShareLimits,
    TorrentProxy,
};

text_enum! {
    #[derive(Default)]
    pub enum ThemeMode {
        #[default]
        System = "SYSTEM",
        Light = "LIGHT",
        Dark = "DARK",
        Amoled = "AMOLED",
    }
}

text_enum! {
    /// Columns of the compact list.
    pub enum ListColumn {
        Size = "SIZE",
        Speed = "SPEED",
        TimeLeft = "TIME_LEFT",
        Added = "ADDED",
        Site = "SITE",
        Upload = "UPLOAD",
        Peers = "PEERS",
        Seeds = "SEEDS",
        Ratio = "RATIO",
        Source = "SOURCE",
        QueuePos = "QUEUE_POS",
        Completed = "COMPLETED",
        Remaining = "REMAINING",
        Uploaded = "UPLOADED",
        Downloaded = "DOWNLOADED",
        TimeActive = "TIME_ACTIVE",
        SeedingTime = "SEEDING_TIME",
        SavePath = "SAVE_PATH",
        Tracker = "TRACKER",
        DownLimit = "DOWN_LIMIT",
        UpLimit = "UP_LIMIT",
        RatioLimit = "RATIO_LIMIT",
        Popularity = "POPULARITY",
        LastActivity = "LAST_ACTIVITY",
        Availability = "AVAILABILITY",
        LastSeenComplete = "LAST_SEEN_COMPLETE",
        InfoHash = "INFO_HASH",
        Private = "PRIVATE",
        Comment = "COMMENT",
        Tags = "TAGS",
    }
}

text_enum! {
    /// Which of yt-dlp's builds to keep: releases, nightly builds or a build for every change.
    #[derive(Default)]
    pub enum HelperChannel {
        #[default]
        Stable = "STABLE",
        Nightly = "NIGHTLY",
        Master = "MASTER",
    }
}

text_enum! {
    /// What Sağanak offers as its own update: finished versions, or also the newest build that passed its tests.
    #[derive(Default)]
    pub enum UpdateChannel {
        #[default]
        Release = "RELEASE",
        Latest = "LATEST",
    }
}

text_enum! {
    /// How often to look for a newer helper program.
    #[derive(Default)]
    pub enum UpdateCheck {
        EveryStart = "EVERY_START",
        #[default]
        Daily = "DAILY",
        Weekly = "WEEKLY",
        Never = "NEVER",
    }
}

text_enum! {
    /// The file video and sound are put together in.
    #[derive(Default)]
    pub enum VideoContainer {
        #[default]
        Mp4 = "MP4",
        Mkv = "MKV",
    }
}

text_enum! {
    #[derive(Default)]
    pub enum ListDensity {
        #[default]
        Comfortable = "COMFORTABLE",
        Normal = "NORMAL",
        Compact = "COMPACT",
    }
}

text_enum! {
    #[derive(Default)]
    pub enum ConflictPolicy {
        #[default]
        Rename = "RENAME",
        Overwrite = "OVERWRITE",
    }
}

text_enum! {
    #[derive(Default)]
    pub enum SortOrder {
        #[default]
        DateDesc = "DATE_DESC",
        DateAsc = "DATE_ASC",
        Name = "NAME",
        Size = "SIZE",
        Progress = "PROGRESS",
        Status = "STATUS",
        Speed = "SPEED",
        TimeLeft = "TIME_LEFT",
        Site = "SITE",
        Upload = "UPLOAD",
        Ratio = "RATIO",
        Seeds = "SEEDS",
        Peers = "PEERS",
        Completed = "COMPLETED",
    }
}

text_enum! {
    #[derive(Default)]
    pub enum DeleteMode {
        #[default]
        Record = "RECORD",
        RecordAndFiles = "RECORD_AND_FILES",
        Files = "FILES",
    }
}

text_enum! {
    #[derive(Default)]
    pub enum ProxyMode {
        #[default]
        System = "SYSTEM",
        Direct = "DIRECT",
        Manual = "MANUAL",
        Pac = "PAC",
    }
}

text_enum! {
    /// How host names are looked up: the system first and the chosen resolver when it fails, the chosen resolver
    /// first, or only the system.
    #[derive(Default)]
    pub enum DnsMode {
        #[default]
        Fallback = "FALLBACK",
        Doh = "DOH",
        System = "SYSTEM",
    }
}

text_enum! {
    /// The resolver asked besides the system's.
    #[derive(Default)]
    pub enum DnsProvider {
        #[default]
        Cloudflare = "CLOUDFLARE",
        Google = "GOOGLE",
        Quad9 = "QUAD9",
        AdGuard = "ADGUARD",
        NextDns = "NEXTDNS",
        Custom = "CUSTOM",
    }
}

text_enum! {
    /// How that resolver is asked: DNS over HTTPS, DNS over TLS, or plain (unencrypted) DNS.
    #[derive(Default)]
    pub enum DnsProtocol {
        #[default]
        Https = "HTTPS",
        Tls = "TLS",
        Plain = "PLAIN",
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserAgentPreset {
    pub name: String,
    pub value: String,
}

impl UserAgentPreset {
    pub fn new(name: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            value: value.into(),
        }
    }
}

pub fn default_user_agents() -> Vec<UserAgentPreset> {
    vec![
        UserAgentPreset::new("Android (Chrome)", ANDROID_USER_AGENT),
        UserAgentPreset::new("Windows (Chrome)", WINDOWS_USER_AGENT),
        UserAgentPreset::new(
            "Windows (Edge)",
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/158.0.0.0 Safari/537.36 Edg/158.0.0.0",
        ),
        UserAgentPreset::new(
            "Windows (Firefox)",
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:162.0) Gecko/20100101 Firefox/162.0",
        ),
        UserAgentPreset::new(
            "macOS (Safari)",
            "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15",
        ),
        UserAgentPreset::new(
            "iPhone (Safari)",
            "Mozilla/5.0 (iPhone; CPU iPhone OS 18_6 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Mobile/15E148 Safari/604.1",
        ),
        UserAgentPreset::new("Wget", "Wget/1.25.0"),
        UserAgentPreset::new("curl", "curl/8.17.0"),
    ]
}

/// Every setting, with the defaults of a fresh install. Fields missing from saved settings take their default, so
/// settings saved by an older version still load.
#[allow(clippy::struct_excessive_bools)]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    #[serde(deserialize_with = "crate::lenient::or_default")]
    pub theme_mode: ThemeMode,
    /// The interface language ("tr", "en"); `None` follows the system.
    pub language: Option<String>,
    pub dynamic_color: bool,
    pub accent: u32,
    #[serde(deserialize_with = "crate::lenient::or_default")]
    pub density: ListDensity,
    /// The columns the compact list shows.
    #[serde(deserialize_with = "crate::lenient::list")]
    pub list_columns: Vec<ListColumn>,
    /// The interface's size in percent; applied at the next start.
    pub ui_scale: u16,
    /// Show the small always-on-top window with the total speed.
    pub mini_window: bool,
    /// The window's close button hides it to the tray instead of quitting (desktop).
    pub close_to_tray: bool,
    /// Keep the computer from sleeping while downloads run (desktop).
    pub prevent_sleep: bool,
    pub corner_radius: u8,
    pub show_segment_map: bool,
    pub speed_in_bits: bool,
    pub max_concurrent: u8,
    pub default_connections: u16,
    /// Bytes per second; 0 for no limit.
    pub global_speed_limit: u64,
    /// The rule of web downloads; the four below are `None` until a rule is changed, see [`Settings::rule`].
    pub network: NetworkRule,
    #[serde(
        deserialize_with = "crate::lenient::value_or_default",
        skip_serializing_if = "Option::is_none"
    )]
    pub network_torrent: Option<NetworkRule>,
    #[serde(
        deserialize_with = "crate::lenient::value_or_default",
        skip_serializing_if = "Option::is_none"
    )]
    pub network_share: Option<NetworkRule>,
    #[serde(
        deserialize_with = "crate::lenient::value_or_default",
        skip_serializing_if = "Option::is_none"
    )]
    pub network_receive: Option<NetworkRule>,
    #[serde(
        deserialize_with = "crate::lenient::value_or_default",
        skip_serializing_if = "Option::is_none"
    )]
    pub network_send: Option<NetworkRule>,
    pub auto_retries: u8,
    pub restart_non_resumable: bool,
    pub use_http2: bool,
    #[serde(deserialize_with = "crate::lenient::or_default")]
    pub proxy_mode: ProxyMode,
    /// `http://`, `https://` or `socks5://`, with `user:password@` when the proxy asks for it.
    pub proxy_url: String,
    /// A SOCKS proxy looks up site names itself, so the local network never sees them.
    pub proxy_remote_dns: bool,
    /// Which addresses go through the manual proxy; the others connect directly.
    pub proxy_http: bool,
    pub proxy_https: bool,
    pub pac_url: String,
    #[serde(deserialize_with = "crate::lenient::or_default")]
    pub dns_mode: DnsMode,
    #[serde(deserialize_with = "crate::lenient::or_default")]
    pub dns_provider: DnsProvider,
    #[serde(deserialize_with = "crate::lenient::or_default")]
    pub dns_protocol: DnsProtocol,
    /// A custom resolver's servers for plain DNS and DNS over TLS (`ip` or `ip:port`, separated by spaces).
    pub dns_servers: String,
    /// The name a custom DNS-over-TLS server's certificate shows.
    pub dns_tls_name: String,
    /// A custom DNS-over-HTTPS address (`https://…/dns-query`).
    pub dns_doh_url: String,
    /// The configuration ID for `NextDNS`; empty for its default profile.
    pub dns_nextdns_id: String,
    /// When the chosen resolver can't be reached while it is asked first, ask the system's; off, lookups fail.
    pub dns_fallback: bool,
    /// A local address to connect from (a VPN adapter's, say); empty for any.
    pub bind_address: String,
    /// Take links from the browser extension on another computer over the local network.
    pub receive_links: bool,
    /// Start what the browser extension and other devices send without asking.
    pub accept_requests: bool,
    /// Serve the remote control page and API on the local network.
    pub remote_control: bool,
    /// The remote control's pairing code; made when it is first turned on.
    pub remote_code: String,
    /// Save files from paired devices without asking.
    pub accept_files: bool,
    /// Bytes per second for all files sent to paired devices together; 0 for no limit.
    pub local_send_limit: u64,
    /// The same for the files received from them.
    pub local_receive_limit: u64,
    /// Send and receive over this phone's hotspot too, whatever its own connection is (Android).
    pub local_over_hotspot: bool,
    pub auto_resume: bool,
    pub preallocate: bool,
    /// Move a merged video's index to its start so it plays over the web before it has fully loaded.
    pub web_ready_video: bool,
    /// Append a stream's segments to its track file as they arrive, so little is left to join at the end.
    pub join_while_downloading: bool,
    pub permissions_prompt_seen: bool,
    #[serde(deserialize_with = "crate::lenient::or_default")]
    pub storage_kind: StorageKind,
    pub storage_dir: Option<String>,
    pub hide_default_folder: bool,
    pub category_subfolders: bool,
    /// Put each download in a folder named after its file.
    pub own_folders: bool,
    #[serde(deserialize_with = "crate::lenient::or_default")]
    pub conflict_policy: ConflictPolicy,
    pub clipboard_detection: bool,
    pub notify_per_download: bool,
    pub verbose_log: bool,
    /// Traffic and finished files go into the statistics.
    pub stats_record: bool,
    #[serde(deserialize_with = "crate::lenient::or_default")]
    pub delete_mode: DeleteMode,
    /// Deleted files go to the Recycle Bin instead of being removed for good (Windows).
    pub recycle_deleted: bool,
    /// Downloads whose record is deleted are kept in Deleted instead of being forgotten.
    pub keep_deleted: bool,
    /// Deleted records older than this many days are cleared; 0 keeps them until emptied.
    pub deleted_keep_days: u16,
    #[serde(deserialize_with = "crate::lenient::or_default")]
    pub sort_order: SortOrder,
    /// Turns the name, size or progress order around; set from the list's column headers.
    pub sort_reversed: bool,
    pub user_agents: Vec<UserAgentPreset>,
    /// The list name of the default identity; `None` for the platform's own.
    pub default_user_agent: Option<String>,
    pub site_rules: Vec<SiteRule>,
    pub queues: Vec<crate::queues::Queue>,
    /// The queue new downloads go to; `None`, or a name no queue has, for the main queue.
    pub default_queue: Option<String>,
    /// Look for a newer Sağanak on GitHub at start.
    pub check_updates: bool,
    #[serde(deserialize_with = "crate::lenient::or_default")]
    pub update_channel: UpdateChannel,
    /// Offer the browser extension at start while no browser has it.
    pub extension_offer_at_start: bool,
    /// Offer to import from another app on this computer while the list is empty.
    pub import_offer: bool,
    /// The yt-dlp to use instead of Sağanak's own copy.
    pub ytdlp_path: Option<String>,
    /// The Node.js yt-dlp runs site scripts with, instead of Sağanak's own copy.
    pub node_path: Option<String>,
    /// Keep Sağanak's own yt-dlp up to date.
    pub ytdlp_auto_update: bool,
    /// Let yt-dlp read the user's own config files and plugins.
    pub ytdlp_use_config: bool,
    /// The highest video height to pick by default; 0 for the best there is.
    pub video_max_height: u32,
    /// Pick H.264 video with AAC sound when there is a choice, for players that know nothing else.
    pub video_compatible: bool,
    /// The sound language to pick when a video has several ("tr", "en"); empty for the original.
    pub video_audio_language: String,
    #[serde(deserialize_with = "crate::lenient::or_default")]
    pub ytdlp_channel: HelperChannel,
    /// A yt-dlp version to stay on; no updates while it is set.
    pub ytdlp_pinned: Option<String>,
    #[serde(deserialize_with = "crate::lenient::or_default")]
    pub ytdlp_check: UpdateCheck,
    /// When a site can't be read because yt-dlp is too old, update it and try once more.
    pub ytdlp_update_on_failure: bool,
    /// Look for updates on metered connections too.
    pub ytdlp_check_metered: bool,
    pub ytdlp_notify_update: bool,
    /// More yt-dlp options, one per line; the ones that write or run files are refused.
    pub ytdlp_extra_args: String,
    pub ytdlp_timeout_secs: u16,
    /// How long a read page stays usable without reading it again.
    pub ytdlp_cache_minutes: u16,
    /// Write yt-dlp's own messages to the log.
    pub ytdlp_verbose: bool,
    /// Subtitle languages to tick by default ("tr, en").
    pub video_subtitle_languages: String,
    /// Offer subtitles a site made by speech recognition too.
    pub video_auto_subtitles: bool,
    /// Put subtitles next to the video as files instead of inside it.
    pub video_subtitles_beside: bool,
    #[serde(deserialize_with = "crate::lenient::or_default")]
    pub video_container: VideoContainer,
    /// Accept torrents and magnet links at all.
    pub torrent_enabled: bool,
    /// Start a torrent as soon as it is added instead of leaving it paused.
    pub torrent_start_now: bool,
    #[serde(deserialize_with = "crate::lenient::or_default")]
    pub torrent_content_layout: ContentLayout,
    /// Where torrents go; `None` for the downloads folder.
    pub torrent_dir: Option<String>,
    /// Where torrents are until they are finished; `None` keeps them in their own folder.
    pub torrent_incomplete_dir: Option<String>,
    /// Unfinished files carry a `.part` ending.
    pub torrent_part_extension: bool,
    pub torrent_preallocate: bool,
    /// Names left out when a torrent is added (`*` and `?` allowed).
    pub torrent_excluded_names: Vec<String>,
    pub torrent_dht: bool,
    /// Find peers on the local network.
    pub torrent_lsd: bool,
    /// Allow peers with local and private addresses.
    pub torrent_lan_peers: bool,
    /// Let torrents connect without the VPN or proxy the rest of the downloads use.
    pub torrent_allow_direct: bool,
    #[serde(deserialize_with = "crate::lenient::or_default")]
    pub torrent_proxy: TorrentProxy,
    /// The queue torrents go to; `None` for the main one.
    pub torrent_queue: Option<String>,
    pub torrent_max_downloads: u8,
    #[serde(deserialize_with = "crate::lenient::or_default")]
    pub torrent_merge_trackers: MergeTrackers,
    /// Stop the torrent engine when no torrent runs.
    pub torrent_stop_engine_idle: bool,
    pub torrent_ipv4_only: bool,
    pub torrent_max_checking: u8,
    #[serde(deserialize_with = "crate::lenient::or_default")]
    pub torrent_protocol: PeerProtocol,
    #[serde(deserialize_with = "crate::lenient::or_default")]
    pub torrent_encryption: Encryption,
    /// Download new torrents from the start of each file on.
    pub torrent_sequential: bool,
    /// The first and last pieces before the others then.
    pub torrent_first_last: bool,
    /// Accept connections from other peers.
    pub torrent_incoming: bool,
    /// The listening port; 0 picks one at random once and keeps it.
    pub torrent_port: u16,
    /// Off unless turned on: any device on the network can answer the engine's search for a router.
    pub torrent_upnp: bool,
    pub torrent_max_peers_per_torrent: u16,
    #[serde(deserialize_with = "crate::lenient::or_default")]
    pub torrent_share_after: ShareAfter,
    pub torrent_share_limits: ShareLimits,
    /// Share on metered connections too. Kept for older versions once `network_share` is set.
    pub torrent_seed_metered: bool,
    /// Share while the app isn't visible; phones only.
    pub torrent_seed_in_background: bool,
    /// Torrents shared at once; 0 for no limit.
    pub torrent_max_seeds: u8,
    /// Torrents downloading and shared at once; 0 for no limit.
    pub torrent_max_active: u8,
    /// Torrents slower than both limits for `torrent_slow_secs` don't count toward the limits above.
    pub torrent_ignore_slow: bool,
    pub torrent_slow_down_kib: u32,
    pub torrent_slow_up_kib: u32,
    pub torrent_slow_secs: u32,
    /// All torrents together, in bytes per second; 0 for no limit.
    pub torrent_download_limit: u64,
    /// `None` finds a fitting one by itself, 0 is no limit.
    #[serde(deserialize_with = "crate::lenient::value_or_default")]
    pub torrent_upload_limit: Option<u64>,
    /// What may be uploaded on a metered connection.
    pub torrent_metered_upload_kib: u32,
    /// Read every piece again once a torrent finishes.
    pub torrent_recheck_on_finish: bool,
    pub torrent_notify_added: bool,
    /// Tell when a torrent reached its share limit.
    pub torrent_notify_seed_done: bool,
    pub torrent_notify_errors: bool,
    /// Keep the computer awake while torrents download or are shared.
    pub torrent_prevent_sleep: bool,
    /// Save `.torrent` links as files instead of offering the torrent.
    pub torrent_links_as_files: bool,
    /// Leave magnet links to the browser.
    pub torrent_leave_magnets: bool,
    /// Folders remembered for the add window.
    pub torrent_save_history_len: u8,
    pub torrent_validate_https: bool,
    /// Don't tell peers and trackers which app this is, and leave out what finds peers without trackers.
    pub torrent_anonymous: bool,
    /// The address HTTP trackers are told instead of the one they see; empty for that one.
    pub torrent_announce_ip: String,
    /// Files torrents keep open at once; 0 lets the app pick.
    pub torrent_open_files: u16,
    /// Pieces read and checked at once; 0 lets the app pick.
    pub torrent_hashing_threads: u8,
    /// Take finished files out of the system's memory cache; Linux and Android only.
    pub torrent_release_cache: bool,
    /// The largest `.torrent` file that is read, and how deep and long its contents may be.
    pub torrent_file_limit_mib: u16,
    pub torrent_bdecode_depth: u16,
    pub torrent_bdecode_tokens: u32,
    /// Requests to HTTP trackers at once.
    pub torrent_max_http_announces: u16,
    /// How long a tracker may take to hear that a torrent stopped.
    pub torrent_stop_tracker_timeout_secs: u8,
    /// The user's own trackers, one per line, added to every torrent that isn't private.
    pub torrent_extra_trackers: String,
    /// Add the trackers listed at `torrent_public_trackers_url` too.
    pub torrent_public_trackers: bool,
    pub torrent_public_trackers_url: String,
    /// Ask the router to open the port with NAT-PMP or PCP.
    pub torrent_natpmp: bool,
    /// Open the port on networks the system calls public too.
    pub torrent_map_public_networks: bool,
    /// The network adapter torrents are held to, by name; they don't start where that can't be done.
    pub torrent_bind_adapter: Option<String>,
    /// A block list on this device; peers in it are never connected to.
    pub torrent_ip_filter_path: Option<String>,
    /// Where a block list is downloaded from; empty for none.
    pub torrent_ip_filter_url: String,
    /// Days between downloads of the block list.
    pub torrent_ip_filter_days: u8,
    /// Leave out trackers in the block list too.
    pub torrent_ip_filter_trackers: bool,
    /// What "this session" counts from in a torrent's details.
    pub torrent_session_from: SessionFrom,
    /// Tell the countries of peers in a torrent's details, from a table built into the app.
    pub torrent_peer_countries: bool,
    /// The names of those countries beside the flags on the desktop; only the flags without it.
    pub torrent_peer_country_names: bool,
}

/// Whether the torrent port is opened on the router of a network Windows calls public.
const MAP_ON_PUBLIC_NETWORKS: bool = false;

impl Default for Settings {
    #[allow(clippy::too_many_lines)]
    fn default() -> Self {
        Self {
            theme_mode: ThemeMode::System,
            language: None,
            dynamic_color: true,
            accent: 0,
            density: ListDensity::Comfortable,
            list_columns: vec![ListColumn::Size, ListColumn::Speed, ListColumn::TimeLeft],
            ui_scale: 100,
            mini_window: false,
            close_to_tray: true,
            prevent_sleep: true,
            corner_radius: 20,
            show_segment_map: true,
            speed_in_bits: false,
            max_concurrent: 3,
            default_connections: 8,
            global_speed_limit: 0,
            network: NetworkRule::default(),
            network_torrent: None,
            network_share: None,
            network_receive: None,
            network_send: None,
            auto_retries: 5,
            restart_non_resumable: true,
            use_http2: true,
            proxy_mode: ProxyMode::System,
            proxy_url: String::new(),
            proxy_remote_dns: true,
            proxy_http: true,
            proxy_https: true,
            pac_url: String::new(),
            dns_mode: DnsMode::Fallback,
            dns_provider: DnsProvider::Cloudflare,
            dns_protocol: DnsProtocol::Https,
            dns_servers: String::new(),
            dns_tls_name: String::new(),
            dns_doh_url: String::new(),
            dns_nextdns_id: String::new(),
            dns_fallback: true,
            bind_address: String::new(),
            receive_links: false,
            accept_requests: false,
            remote_control: false,
            remote_code: String::new(),
            accept_files: false,
            local_send_limit: 0,
            local_receive_limit: 0,
            local_over_hotspot: false,
            auto_resume: true,
            preallocate: true,
            web_ready_video: false,
            join_while_downloading: true,
            permissions_prompt_seen: false,
            storage_kind: StorageKind::Default,
            storage_dir: None,
            hide_default_folder: false,
            category_subfolders: false,
            own_folders: false,
            conflict_policy: ConflictPolicy::Rename,
            clipboard_detection: true,
            notify_per_download: true,
            verbose_log: false,
            stats_record: true,
            delete_mode: DeleteMode::Record,
            recycle_deleted: false,
            keep_deleted: false,
            deleted_keep_days: 30,
            sort_order: SortOrder::DateDesc,
            sort_reversed: false,
            user_agents: default_user_agents(),
            default_user_agent: None,
            site_rules: Vec::new(),
            queues: Vec::new(),
            default_queue: None,
            check_updates: true,
            update_channel: UpdateChannel::Release,
            extension_offer_at_start: true,
            import_offer: true,
            ytdlp_path: None,
            node_path: None,
            ytdlp_auto_update: true,
            ytdlp_use_config: false,
            video_max_height: 0,
            video_compatible: false,
            video_audio_language: String::new(),
            ytdlp_channel: HelperChannel::Stable,
            ytdlp_pinned: None,
            ytdlp_check: UpdateCheck::Daily,
            ytdlp_update_on_failure: true,
            ytdlp_check_metered: false,
            ytdlp_notify_update: false,
            ytdlp_extra_args: String::new(),
            ytdlp_timeout_secs: 120,
            ytdlp_cache_minutes: 10,
            ytdlp_verbose: false,
            video_subtitle_languages: String::new(),
            video_auto_subtitles: false,
            video_subtitles_beside: false,
            video_container: VideoContainer::Mp4,
            torrent_enabled: true,
            torrent_start_now: true,
            torrent_content_layout: ContentLayout::Subfolder,
            torrent_dir: None,
            torrent_incomplete_dir: None,
            torrent_part_extension: true,
            torrent_preallocate: false,
            torrent_excluded_names: vec!["*.lnk".into(), "*.scr".into(), "*.url".into()],
            torrent_dht: true,
            torrent_lsd: false,
            torrent_lan_peers: false,
            torrent_allow_direct: false,
            torrent_proxy: TorrentProxy::IfSocks,
            torrent_queue: None,
            torrent_max_downloads: 3,
            torrent_merge_trackers: MergeTrackers::Ask,
            torrent_stop_engine_idle: true,
            torrent_ipv4_only: false,
            torrent_max_checking: 1,
            torrent_protocol: PeerProtocol::default(),
            torrent_encryption: Encryption::default(),
            torrent_sequential: false,
            torrent_first_last: false,
            torrent_incoming: true,
            torrent_port: 0,
            torrent_upnp: false,
            torrent_max_peers_per_torrent: if cfg!(target_os = "android") { 100 } else { 200 },
            torrent_share_after: ShareAfter::Ask,
            torrent_share_limits: ShareLimits {
                ratio_percent: Some(100),
                seeding_minutes: Some(24 * 60),
                ..ShareLimits::default()
            },
            torrent_seed_metered: false,
            torrent_seed_in_background: false,
            torrent_max_seeds: 5,
            torrent_max_active: 8,
            torrent_ignore_slow: true,
            torrent_slow_down_kib: 2,
            torrent_slow_up_kib: 2,
            torrent_slow_secs: 60,
            torrent_download_limit: 0,
            torrent_upload_limit: None,
            torrent_metered_upload_kib: 16,
            torrent_recheck_on_finish: false,
            torrent_notify_added: false,
            torrent_notify_seed_done: false,
            torrent_notify_errors: true,
            torrent_prevent_sleep: true,
            torrent_links_as_files: false,
            torrent_leave_magnets: false,
            torrent_save_history_len: 8,
            torrent_validate_https: true,
            torrent_anonymous: false,
            torrent_announce_ip: String::new(),
            torrent_open_files: 0,
            torrent_hashing_threads: 0,
            torrent_release_cache: true,
            torrent_file_limit_mib: 100,
            torrent_bdecode_depth: 100,
            torrent_bdecode_tokens: 10_000_000,
            torrent_max_http_announces: 64,
            torrent_stop_tracker_timeout_secs: 2,
            torrent_extra_trackers: String::new(),
            torrent_public_trackers: false,
            torrent_public_trackers_url: String::new(),
            torrent_natpmp: true,
            torrent_map_public_networks: MAP_ON_PUBLIC_NETWORKS,
            torrent_bind_adapter: None,
            torrent_ip_filter_path: None,
            torrent_ip_filter_url: String::new(),
            torrent_ip_filter_days: 7,
            torrent_ip_filter_trackers: false,
            torrent_session_from: SessionFrom::Opened,
            torrent_peer_countries: true,
            torrent_peer_country_names: true,
        }
    }
}

impl Settings {
    /// The default identity's value, else the platform's own.
    pub fn effective_user_agent<'a>(&'a self, platform: &'a str) -> &'a str {
        self.default_user_agent
            .as_deref()
            .and_then(|name| self.user_agents.iter().find(|preset| preset.name == name))
            .map_or(platform, |preset| preset.value.as_str())
    }

    /// How a new torrent's pieces are asked for.
    pub const fn torrent_order(&self) -> PieceOrder {
        if self.torrent_sequential {
            PieceOrder::Sequential {
                first_last: self.torrent_first_last,
            }
        } else {
            PieceOrder::Default
        }
    }

    /// The networks a kind of transfer may use. Rules that were never changed come from the settings before them.
    pub fn rule(&self, kind: TransferKind) -> NetworkRule {
        let saved = match kind {
            TransferKind::Web => return self.network.clone(),
            TransferKind::Torrent => &self.network_torrent,
            TransferKind::Share => &self.network_share,
            TransferKind::Receive => &self.network_receive,
            TransferKind::Send => &self.network_send,
        };
        saved.clone().unwrap_or_else(|| match kind {
            TransferKind::Web | TransferKind::Torrent => self.network.clone(),
            TransferKind::Share => NetworkRule {
                avoid_metered: !self.torrent_seed_metered,
                ..NetworkRule::default()
            },
            TransferKind::Receive | TransferKind::Send => NetworkRule {
                types: [NetType::Wired, NetType::Wifi].into(),
                ..NetworkRule::default()
            },
        })
    }

    /// Changes one cell of the rules table and leaves the other rows as they are.
    pub fn set_cell(&mut self, kind: TransferKind, column: NetColumn, on: bool) {
        self.fill_rules();
        let row = match kind {
            TransferKind::Web => &mut self.network,
            TransferKind::Torrent => self.network_torrent.get_or_insert_default(),
            TransferKind::Share => self.network_share.get_or_insert_default(),
            TransferKind::Receive => self.network_receive.get_or_insert_default(),
            TransferKind::Send => self.network_send.get_or_insert_default(),
        };
        row.set(column, on);
        self.keep_old_names();
    }

    /// Writes every rule out, so that changing one no longer changes another.
    pub fn fill_rules(&mut self) {
        let [torrent, share, receive, send] = [
            TransferKind::Torrent,
            TransferKind::Share,
            TransferKind::Receive,
            TransferKind::Send,
        ]
        .map(|kind| Some(self.rule(kind)));
        self.network_torrent = torrent;
        self.network_share = share;
        self.network_receive = receive;
        self.network_send = send;
    }

    /// Versions before the rules table read whether to share on metered connections from a setting of its own.
    pub fn keep_old_names(&mut self) {
        if let Some(share) = &self.network_share {
            self.torrent_seed_metered = !share.avoid_metered;
        }
    }

    pub fn reset_rules(&mut self) {
        let fresh = Self::default();
        self.network = fresh.network;
        self.network_torrent = None;
        self.network_share = None;
        self.network_receive = None;
        self.network_send = None;
        self.torrent_seed_metered = fresh.torrent_seed_metered;
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::network::NetType;

    #[test]
    fn round_trips_and_fills_missing_fields() {
        let mut settings = Settings {
            theme_mode: ThemeMode::Dark,
            global_speed_limit: 5_000_000_000,
            ..Settings::default()
        };
        settings.network = NetworkRule {
            avoid_metered: true,
            types: BTreeSet::from([NetType::Wired]),
            ..NetworkRule::default()
        };
        settings.storage_dir = Some(r"C:\Downloads".into());
        let text = serde_json::to_string(&settings).unwrap();
        assert_eq!(serde_json::from_str::<Settings>(&text).unwrap(), settings);
        let partial: Settings = serde_json::from_str(r#"{"max_concurrent":5,"unknown_future_field":1}"#).unwrap();
        assert_eq!(partial.max_concurrent, 5);
        assert_eq!(partial.default_connections, 8);
    }

    #[test]
    fn an_unknown_update_channel_means_releases() {
        let channel = |json: &str| serde_json::from_str::<Settings>(json).unwrap().update_channel;
        assert_eq!(
            [
                channel(r#"{"update_channel":"LATEST"}"#),
                channel(r#"{"update_channel":"SOMETHING"}"#),
                channel("{}"),
            ],
            [UpdateChannel::Latest, UpdateChannel::Release, UpdateChannel::Release]
        );
    }

    #[test]
    fn effective_user_agent_falls_back_to_the_platform() {
        let mine = UserAgentPreset::new("Benim Firefox", "Mozilla/5.0 Firefox/162.0");
        let mut settings = Settings::default();
        assert_eq!(settings.effective_user_agent("platform"), "platform");
        settings.user_agents.push(mine.clone());
        settings.default_user_agent = Some(mine.name.clone());
        assert_eq!(settings.effective_user_agent("platform"), mine.value);
        settings.default_user_agent = Some("gone".into());
        assert_eq!(settings.effective_user_agent("platform"), "platform");
    }

    #[test]
    fn old_settings_become_the_table() {
        let read = |json: &str| serde_json::from_str::<Settings>(json).unwrap();
        let fresh = read("{}");
        assert!(fresh.rule(TransferKind::Web).everywhere() && fresh.rule(TransferKind::Torrent).everywhere());
        let sharing = NetworkRule {
            avoid_metered: true,
            ..NetworkRule::default()
        };
        assert_eq!(fresh.rule(TransferKind::Share), sharing);
        assert!(!fresh.rule(TransferKind::Send).allows(NetColumn::Cellular));

        let old = read(r#"{"network":{"avoid_metered":true,"types":["WIFI"]}}"#);
        assert_eq!(old.rule(TransferKind::Torrent), old.network);
        assert!(!old.network.allows(NetColumn::Wired) && !old.network.allows(NetColumn::Metered));
        assert_eq!(
            old.rule(TransferKind::Share),
            sharing,
            "sharing never looked at the kinds"
        );

        let shared = read(r#"{"torrent_seed_metered":true}"#);
        assert!(shared.rule(TransferKind::Share).everywhere());
        let newer = read(r#"{"network_share":5}"#);
        assert_eq!(newer.rule(TransferKind::Share), sharing);
    }

    #[test]
    fn changing_a_row_leaves_the_others() {
        let mut s = Settings::default();
        s.network.avoid_metered = true;
        s.set_cell(TransferKind::Web, NetColumn::Metered, true);
        assert!(s.rule(TransferKind::Web).everywhere());
        assert!(!s.rule(TransferKind::Torrent).allows(NetColumn::Metered));
        s.set_cell(TransferKind::Share, NetColumn::Metered, true);
        assert!(s.torrent_seed_metered, "0.9.0 reads this one");
        let text = serde_json::to_string(&s).unwrap();
        assert_eq!(serde_json::from_str::<Settings>(&text).unwrap(), s);
        s.reset_rules();
        assert_eq!(s, Settings::default());
    }

    #[test]
    fn older_settings_accept_no_files_and_set_no_limits() {
        let s: Settings = serde_json::from_str(r#"{"receive_links":true,"accept_requests":true}"#).unwrap();
        assert!(s.receive_links && s.accept_requests && !s.accept_files && !s.local_over_hotspot);
        assert_eq!((s.local_send_limit, s.local_receive_limit), (0, 0));
    }
}
