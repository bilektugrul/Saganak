package dev.saganak.data

import dev.saganak.core.DeleteMode
import dev.saganak.engine.Http

enum class ThemeMode { SYSTEM, LIGHT, DARK, AMOLED }
enum class ListDensity { COMFORTABLE, COMPACT }
enum class ConflictPolicy { RENAME, OVERWRITE }
enum class SortOrder { DATE_DESC, DATE_ASC, NAME, SIZE, PROGRESS }
enum class ContentLayout { ORIGINAL, SUBFOLDER, NO_SUBFOLDER }
enum class MergeTrackers { ASK, ALWAYS, NEVER }
enum class ShareAfter { ASK, ALWAYS, NEVER }
enum class LimitAction { STOP_SEEDING, REMOVE, REMOVE_WITH_FILES, SUPER_SEED }
/** What "this session" counts from in a torrent's details: the app's start or the torrent's own last one. */
enum class SessionFrom { OPENED, STARTED }
enum class TorrentProxy { IF_SOCKS, REQUIRED, TRACKERS_ONLY, NEVER }

/** When a finished torrent stops being shared; `null` for no such limit. */
data class ShareLimits(
    val ratioPercent: Int? = 100,
    val seedingMinutes: Int? = 24 * 60,
    val inactiveMinutes: Int? = null,
    val action: LimitAction = LimitAction.STOP_SEEDING,
    val matchAll: Boolean = false,
)
enum class PeerProtocol { TCP, TCP_AND_UTP, UTP }
enum class TorrentEncryption { PREFER, REQUIRE, OFF }

data class UserAgentPreset(val name: String, val value: String)

/** How downloads from one site (and its subdomains) are made; null fields leave the default alone. */
/** A named line of downloads with its own concurrency; a stopped one starts nothing. */
data class DownloadQueue(val name: String, val maxConcurrent: Int = 1, val paused: Boolean = false)

data class SiteRule(
    val site: String,
    val enabled: Boolean = true,
    val connections: Int? = null,
    /** Bytes per second. */
    val speedLimit: Long? = null,
    val userAgent: String? = null,
    val referer: String? = null,
    val folderKind: StorageKind? = null,
    val folderRef: String? = null,
    val browserTls: Boolean = false,
) {
    companion object {
        /** `https://www.Example.com/x` or `*.example.com` → `example.com`. */
        fun normalize(text: String): String {
            var host = text.trim().substringAfter("://").substringBefore('/').substringBefore(':')
            host = host.removePrefix("*.").trimEnd('.').lowercase()
            return host.removePrefix("www.")
        }
    }
}

/** The connection's type; downloads happen only on allowed types. */
enum class NetType { WIRED, WIFI, CELLULAR }

/** The rows of the network rules, by the field of the stored settings that keeps each. */
enum class TransferKind(val key: String) {
    WEB("network"),
    TORRENT("network_torrent"),
    SHARE("network_share"),
    RECEIVE("network_receive"),
    SEND("network_send"),
}

/** What a network can be: one of the types, and any of the others. */
enum class NetColumn(val type: NetType? = null) { WIRED(NetType.WIRED), WIFI(NetType.WIFI), CELLULAR(NetType.CELLULAR), PUBLIC, METERED }

/** Connections a transfer may use: metered (capped) and public ones can be left out, [types] are the allowed types. */
data class NetworkRule(val avoidMetered: Boolean = false, val avoidPublic: Boolean = false, val types: Set<NetType> = NetType.entries.toSet()) {
    fun allows(column: NetColumn): Boolean = when (column) {
        NetColumn.METERED -> !avoidMetered
        NetColumn.PUBLIC -> !avoidPublic
        else -> column.type == null || column.type in types
    }

    fun with(column: NetColumn, on: Boolean): NetworkRule {
        val type = column.type
        return when {
            type != null -> copy(types = if (on) types + type else types - type)
            column == NetColumn.METERED -> copy(avoidMetered = !on)
            else -> copy(avoidPublic = !on)
        }
    }
}

val DefaultNetworkRules: Map<TransferKind, NetworkRule> = TransferKind.entries.associateWith {
    when (it) {
        TransferKind.WEB, TransferKind.TORRENT -> NetworkRule()
        TransferKind.SHARE -> NetworkRule(avoidMetered = true)
        TransferKind.RECEIVE, TransferKind.SEND -> NetworkRule(types = setOf(NetType.WIRED, NetType.WIFI))
    }
}

fun netTypesOf(text: String): Set<NetType> =
    text.split(',').mapNotNull { n -> NetType.entries.firstOrNull { it.name == n.trim() } }.toSet()

val DefaultUserAgents: List<UserAgentPreset> = listOf(
    UserAgentPreset("Android (Chrome)", Http.ANDROID_USER_AGENT),
    UserAgentPreset("Windows (Chrome)", Http.WINDOWS_USER_AGENT),
    UserAgentPreset("Windows (Edge)", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/158.0.0.0 Safari/537.36 Edg/158.0.0.0"),
    UserAgentPreset("Windows (Firefox)", "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:162.0) Gecko/20100101 Firefox/162.0"),
    UserAgentPreset("macOS (Safari)", "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15"),
    UserAgentPreset("iPhone (Safari)", "Mozilla/5.0 (iPhone; CPU iPhone OS 18_6 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Mobile/15E148 Safari/604.1"),
    UserAgentPreset("Wget", "Wget/1.25.0"),
    UserAgentPreset("curl", "curl/8.17.0"),
)

/** What is offered as an update of Sağanak: finished versions, or also the newest build that passed its tests. */
enum class UpdateChannel { RELEASE, LATEST }

/** Which of yt-dlp's builds to keep. */
enum class YtdlpChannel { STABLE, NIGHTLY, MASTER }

/** How often to look for a newer helper program. */
enum class UpdateCheck { EVERY_START, DAILY, WEEKLY, NEVER }

data class Settings(
    val themeMode: ThemeMode = ThemeMode.SYSTEM,
    val dynamicColor: Boolean = true,
    val accent: Int = 0,
    val density: ListDensity = ListDensity.COMFORTABLE,
    val cornerRadius: Int = 20,
    val uiScale: Int = 100,
    val showSegmentMap: Boolean = true,
    val speedInBits: Boolean = false,
    val maxConcurrent: Int = 3,
    val defaultConnections: Int = 8,
    val globalSpeedLimit: Long = 0,
    val networkRules: Map<TransferKind, NetworkRule> = DefaultNetworkRules,
    val autoRetries: Int = 5,
    val restartNonResumable: Boolean = true,
    val useHttp2: Boolean = true,
    val proxyMode: dev.saganak.core.ProxyMode = dev.saganak.core.ProxyMode.SYSTEM,
    val proxyUrl: String = "",
    /** A SOCKS proxy looks up site names itself, so the local network never sees them. */
    val proxyRemoteDns: Boolean = true,
    val proxyHttp: Boolean = true,
    val proxyHttps: Boolean = true,
    val pacUrl: String = "",
    val dnsMode: dev.saganak.core.DnsMode = dev.saganak.core.DnsMode.FALLBACK,
    val dnsProvider: dev.saganak.core.DnsProvider = dev.saganak.core.DnsProvider.CLOUDFLARE,
    val dnsProtocol: dev.saganak.core.DnsProtocol = dev.saganak.core.DnsProtocol.HTTPS,
    val dnsServers: String = "",
    val dnsTlsName: String = "",
    val dnsDohUrl: String = "",
    val dnsNextdnsId: String = "",
    /** When the chosen resolver can't be reached while it is asked first, the system's is asked; off, lookups fail. */
    val dnsFallback: Boolean = true,
    val bindAddress: String = "",
    /** Links are received from the browser extension on the computer over the local network. */
    val receiveLinks: Boolean = false,
    /** What the browser extension and other devices send starts without asking. */
    val acceptRequests: Boolean = false,
    /** Files from paired devices are saved without asking. */
    val acceptFiles: Boolean = false,
    /** Bytes per second for all files sent to paired devices together; 0 for no limit. */
    val localSendLimit: Long = 0,
    val localReceiveLimit: Long = 0,
    /** Files go over this phone's hotspot too, whatever its own connection is. */
    val localOverHotspot: Boolean = false,
    val autoResume: Boolean = true,
    val preallocate: Boolean = true,
    /** Merged videos get their index at the start so they can play over the web before fully loaded; costs a rewrite of the file. */
    val webReadyVideo: Boolean = false,
    val joinWhileDownloading: Boolean = true,
    /** The startup permissions prompt was answered. */
    val permissionsPromptSeen: Boolean = false,
    val storageKind: StorageKind = StorageKind.DEFAULT,
    val storageDir: String? = null,
    val hideDefaultFolder: Boolean = false,
    val categorySubfolders: Boolean = false,
    val ownFolders: Boolean = false,
    val checkUpdates: Boolean = true,
    val updateChannel: UpdateChannel = UpdateChannel.RELEASE,
    /** Stored for the desktop's start-up offer; the phone has no such window. */
    val extensionOfferAtStart: Boolean = true,
    /** Stored for the desktop's offer over the empty list. */
    val importOffer: Boolean = true,
    val conflictPolicy: ConflictPolicy = ConflictPolicy.RENAME,
    val clipboardDetection: Boolean = true,
    val notifyPerDownload: Boolean = true,
    val verboseLog: Boolean = false,
    /** Traffic and finished files go into the statistics. */
    val statsRecord: Boolean = true,
    val deleteMode: DeleteMode = DeleteMode.RECORD,
    val keepDeleted: Boolean = false,
    /** Deleted records older than this many days are cleared; 0 keeps them until emptied. */
    val deletedKeepDays: Int = 30,
    val sortOrder: SortOrder = SortOrder.DATE_DESC,
    /** Turns the name, size or progress order around. */
    val sortReversed: Boolean = false,
    val userAgents: List<UserAgentPreset> = DefaultUserAgents,
    /** The list name of the default identity; null means the platform's own identity. */
    val defaultUserAgent: String? = null,
    val siteRules: List<SiteRule> = emptyList(),
    val queues: List<DownloadQueue> = emptyList(),
    /** The queue new downloads go to; null, or a name no queue has, for the main queue. */
    val defaultQueue: String? = null,
    /** Video pages: the tallest quality to pick by default (0: no limit), H.264/AAC first, the preferred sound. */
    val videoMaxHeight: Int = 0,
    val videoCompatible: Boolean = false,
    val videoAudioLanguage: String = "",
    /** Subtitle languages ticked by default ("tr, en"), automatic subtitles shown, subtitles as separate files. */
    val videoSubtitleLanguages: String = "",
    val videoAutoSubtitles: Boolean = false,
    val videoSubtitlesBeside: Boolean = false,
    val ytdlpChannel: YtdlpChannel = YtdlpChannel.STABLE,
    val ytdlpCheck: UpdateCheck = UpdateCheck.DAILY,
    val ytdlpAutoUpdate: Boolean = true,
    val ytdlpUpdateOnFailure: Boolean = true,
    val ytdlpCheckMetered: Boolean = false,
    /** Torrents: accepted at all, started at once, how files are laid out, where they go, `.part` endings. */
    val torrentEnabled: Boolean = true,
    val torrentStartNow: Boolean = true,
    val torrentContentLayout: ContentLayout = ContentLayout.SUBFOLDER,
    /** A path, or the address of a folder picked with the system's chooser. */
    val torrentDir: String? = null,
    val torrentIncompleteDir: String? = null,
    val torrentPartExtension: Boolean = true,
    val torrentPreallocate: Boolean = false,
    val torrentExcludedNames: List<String> = listOf("*.lnk", "*.scr", "*.url"),
    val torrentDht: Boolean = true,
    val torrentLsd: Boolean = false,
    val torrentLanPeers: Boolean = false,
    /** Torrents may connect without the VPN or proxy the other downloads use. */
    val torrentAllowDirect: Boolean = false,
    val torrentQueue: String? = null,
    val torrentMaxDownloads: Int = 3,
    val torrentMergeTrackers: MergeTrackers = MergeTrackers.ASK,
    val torrentStopEngineIdle: Boolean = true,
    val torrentIpv4Only: Boolean = false,
    val torrentMaxChecking: Int = 1,
    val torrentProtocol: PeerProtocol = PeerProtocol.TCP_AND_UTP,
    val torrentEncryption: TorrentEncryption = TorrentEncryption.PREFER,
    /** New torrents download from the start of each file on. */
    val torrentSequential: Boolean = false,
    /** The first and last pieces come before the others then. */
    val torrentFirstLast: Boolean = false,
    val torrentIncoming: Boolean = true,
    /** 0 picks a port at random once and keeps it. */
    val torrentPort: Int = 0,
    val torrentUpnp: Boolean = false,
    val torrentMaxPeersPerTorrent: Int = 100,
    val torrentShareAfter: ShareAfter = ShareAfter.ASK,
    val torrentShareLimits: ShareLimits = ShareLimits(),
    /** Torrents may be shared while the app isn't on screen. */
    val torrentSeedInBackground: Boolean = false,
    val torrentMeteredUploadKib: Int = 16,
    val torrentNotifyAdded: Boolean = false,
    val torrentNotifySeedDone: Boolean = false,
    val torrentNotifyErrors: Boolean = true,
    val torrentLinksAsFiles: Boolean = false,
    val torrentRecheckOnFinish: Boolean = false,
    /** 0 for no limit, here and below. */
    val torrentMaxSeeds: Int = 5,
    val torrentMaxActive: Int = 8,
    val torrentIgnoreSlow: Boolean = true,
    val torrentSlowDownKib: Int = 2,
    val torrentSlowUpKib: Int = 2,
    val torrentSlowSecs: Int = 60,
    /** Bytes per second. */
    val torrentDownloadLimit: Long = 0,
    /** `null` finds a fitting one by itself. */
    val torrentUploadLimit: Long? = null,
    val torrentProxy: TorrentProxy = TorrentProxy.IF_SOCKS,
    val torrentValidateHttps: Boolean = true,
    val torrentNatpmp: Boolean = true,
    val torrentAnonymous: Boolean = false,
    val torrentAnnounceIp: String = "",
    val torrentExtraTrackers: String = "",
    val torrentPublicTrackers: Boolean = false,
    val torrentPublicTrackersUrl: String = "",
    val torrentIpFilterUrl: String = "",
    val torrentIpFilterDays: Int = 7,
    val torrentIpFilterTrackers: Boolean = false,
    /** 0 lets the app pick, here and below. */
    val torrentOpenFiles: Int = 0,
    val torrentHashingThreads: Int = 0,
    val torrentReleaseCache: Boolean = true,
    val torrentFileLimitMib: Int = 100,
    val torrentBdecodeDepth: Int = 100,
    val torrentBdecodeTokens: Int = 10_000_000,
    val torrentMaxHttpAnnounces: Int = 64,
    val torrentStopTrackerTimeoutSecs: Int = 2,
    val torrentSessionFrom: SessionFrom = SessionFrom.OPENED,
    val torrentPeerCountries: Boolean = true,
) {
    fun networkRule(kind: TransferKind): NetworkRule = networkRules.getValue(kind)

    val effectiveUserAgent: String
        get() = userAgents.firstOrNull { it.name == defaultUserAgent }?.value ?: Http.platformUserAgent
}
