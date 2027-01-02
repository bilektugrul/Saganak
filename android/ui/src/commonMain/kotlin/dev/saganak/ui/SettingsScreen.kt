package dev.saganak.ui

import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.tween
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionInRoot
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.ui.text.style.TextAlign
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.compose.ui.platform.LocalDensity
import dev.saganak.core.DnsMode
import dev.saganak.core.ProxyMode
import org.jetbrains.compose.resources.getString
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import androidx.compose.runtime.rememberCoroutineScope
import dev.saganak.data.DownloadQueue
import dev.saganak.resources.*
import dev.saganak.resources.Res
import dev.saganak.resources.saganak_logo
import org.jetbrains.compose.resources.painterResource
import androidx.compose.foundation.Image
import org.jetbrains.compose.resources.pluralStringResource
import org.jetbrains.compose.resources.stringResource
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.material3.FilterChip
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Link
import androidx.compose.material.icons.outlined.Share
import androidx.compose.material.icons.automirrored.outlined.ReceiptLong
import dev.saganak.data.DownloadStatus
import androidx.compose.runtime.collectAsState
import androidx.compose.material.icons.automirrored.outlined.List
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.outlined.DarkMode
import androidx.compose.material.icons.outlined.Close
import androidx.compose.material.icons.outlined.Search
import androidx.compose.material.icons.outlined.Tune
import androidx.compose.material.icons.outlined.Update
import androidx.compose.material.icons.outlined.Translate
import androidx.compose.material.icons.outlined.Speed
import androidx.compose.material.icons.outlined.Movie
import androidx.compose.material.icons.outlined.Layers
import androidx.compose.material.icons.outlined.CloudDownload
import androidx.compose.material.icons.outlined.Lan
import androidx.compose.material.icons.outlined.VpnLock
import androidx.compose.material.icons.outlined.Security
import androidx.compose.material.icons.outlined.SettingsBackupRestore
import androidx.compose.material.icons.outlined.Devices
import androidx.compose.material.icons.outlined.Extension
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.ui.text.input.PasswordVisualTransformation
import dev.saganak.core.ffi.FfiProxyParts
import dev.saganak.core.ffi.proxyAddress
import dev.saganak.core.ffi.proxyParts
import androidx.compose.material.icons.outlined.Delete
import androidx.compose.material.icons.outlined.Edit
import androidx.compose.material.icons.outlined.Public
import androidx.compose.material.icons.outlined.FormatListNumbered
import androidx.compose.material.icons.outlined.Dns
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.FilledTonalButton
import dev.saganak.core.ffi.FfiServerRecord
import dev.saganak.core.ffi.FfiUpdateAnswer
import androidx.compose.material.icons.outlined.Download
import androidx.compose.material.icons.outlined.Folder
import androidx.compose.material.icons.outlined.Info
import androidx.compose.material.icons.outlined.Notifications
import androidx.compose.material.icons.outlined.Palette
import androidx.compose.material.icons.outlined.RestartAlt
import androidx.compose.material.icons.outlined.Shield
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Slider
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.produceState
import androidx.compose.ui.platform.LocalUriHandler
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.int
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.RadioButton
import dev.saganak.core.DeleteMode
import org.jetbrains.compose.resources.StringResource
import dev.saganak.core.DnsProtocol
import dev.saganak.core.DnsProvider
import dev.saganak.core.HelperStatus
import dev.saganak.core.YtdlpInstall
import dev.saganak.engine.Format
import dev.saganak.data.ConflictPolicy
import dev.saganak.data.UpdateChannel
import dev.saganak.data.UpdateCheck
import dev.saganak.data.YtdlpChannel
import dev.saganak.data.ListDensity
import dev.saganak.data.ContentLayout
import dev.saganak.data.LimitAction
import dev.saganak.data.PeerProtocol
import dev.saganak.data.SessionFrom
import dev.saganak.data.ShareAfter
import dev.saganak.data.ShareLimits
import dev.saganak.data.TorrentEncryption
import dev.saganak.data.TorrentProxy
import dev.saganak.data.Settings
import dev.saganak.data.SiteRule
import dev.saganak.data.StorageKind
import dev.saganak.data.ThemeMode
import dev.saganak.data.UserAgentPreset
import dev.saganak.engine.Http
import dev.saganak.ui.theme.Accents
import dev.saganak.ui.theme.LocalSettings
import kotlinx.coroutines.delay
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.Spacer
import androidx.compose.material3.Button

/** The groups the settings list is divided into; categories of no group (About) come last, after a divider. */
enum class SettingsSection { APP, DOWNLOADING, VIDEO, NETWORK, DEVICES, OTHER }

enum class SettingsCategory(val section: SettingsSection) {
    GENERAL(SettingsSection.APP),
    APPEARANCE(SettingsSection.APP),
    REGIONAL(SettingsSection.APP),
    NOTIFICATIONS(SettingsSection.APP),
    PERMISSIONS(SettingsSection.APP),
    UPDATES(SettingsSection.APP),
    BACKUP(SettingsSection.APP),
    DOWNLOADS(SettingsSection.DOWNLOADING),
    QUEUES(SettingsSection.DOWNLOADING),
    SPEED(SettingsSection.DOWNLOADING),
    FILES(SettingsSection.DOWNLOADING),
    DELETING(SettingsSection.DOWNLOADING),
    TORRENTS(SettingsSection.DOWNLOADING),
    STREAMS(SettingsSection.VIDEO),
    VIDEO(SettingsSection.VIDEO),
    YTDLP(SettingsSection.VIDEO),
    CONNECTION(SettingsSection.NETWORK),
    BITTORRENT(SettingsSection.NETWORK),
    PROXY(SettingsSection.NETWORK),
    DNS(SettingsSection.NETWORK),
    SITE_RULES(SettingsSection.NETWORK),
    SERVERS(SettingsSection.NETWORK),
    REMOTE(SettingsSection.DEVICES),
    BROWSER(SettingsSection.DEVICES),
    LOGS(SettingsSection.OTHER),
    ABOUT(SettingsSection.OTHER),
    ;

    /** [settings] with this category's values reset to defaults; null if there's nothing to reset. */
    fun reset(settings: Settings): Settings? {
        val d = DEFAULTS
        return when (this) {
            GENERAL -> settings.copy(clipboardDetection = d.clipboardDetection, statsRecord = d.statsRecord)
            APPEARANCE -> settings.copy(
                themeMode = d.themeMode, density = d.density, cornerRadius = d.cornerRadius, uiScale = d.uiScale,
                showSegmentMap = d.showSegmentMap, dynamicColor = d.dynamicColor, accent = d.accent,
            )
            REGIONAL -> settings.copy(speedInBits = d.speedInBits)
            NOTIFICATIONS -> settings.copy(notifyPerDownload = d.notifyPerDownload)
            UPDATES -> settings.copy(checkUpdates = d.checkUpdates, updateChannel = d.updateChannel)
            DOWNLOADS -> settings.copy(
                maxConcurrent = d.maxConcurrent, autoRetries = d.autoRetries,
                restartNonResumable = d.restartNonResumable, autoResume = d.autoResume,
            )
            SPEED -> settings.copy(globalSpeedLimit = d.globalSpeedLimit, networkRules = d.networkRules, torrentMeteredUploadKib = d.torrentMeteredUploadKib)
            FILES -> settings.copy(
                storageKind = d.storageKind, storageDir = d.storageDir, hideDefaultFolder = d.hideDefaultFolder,
                categorySubfolders = d.categorySubfolders, ownFolders = d.ownFolders, conflictPolicy = d.conflictPolicy,
                preallocate = d.preallocate,
            )
            DELETING -> settings.copy(deleteMode = d.deleteMode, keepDeleted = d.keepDeleted, deletedKeepDays = d.deletedKeepDays)
            STREAMS -> settings.copy(webReadyVideo = d.webReadyVideo, joinWhileDownloading = d.joinWhileDownloading)
            VIDEO -> settings.copy(
                videoMaxHeight = d.videoMaxHeight, videoCompatible = d.videoCompatible, videoAudioLanguage = d.videoAudioLanguage,
                videoSubtitleLanguages = d.videoSubtitleLanguages, videoAutoSubtitles = d.videoAutoSubtitles,
                videoSubtitlesBeside = d.videoSubtitlesBeside,
            )
            YTDLP -> settings.copy(
                ytdlpChannel = d.ytdlpChannel, ytdlpCheck = d.ytdlpCheck, ytdlpAutoUpdate = d.ytdlpAutoUpdate,
                ytdlpUpdateOnFailure = d.ytdlpUpdateOnFailure, ytdlpCheckMetered = d.ytdlpCheckMetered,
            )
            CONNECTION -> settings.copy(
                defaultConnections = d.defaultConnections, useHttp2 = d.useHttp2,
                userAgents = d.userAgents, defaultUserAgent = d.defaultUserAgent,
                torrentIncoming = d.torrentIncoming, torrentPort = d.torrentPort, torrentUpnp = d.torrentUpnp,
                torrentNatpmp = d.torrentNatpmp,
                torrentMaxPeersPerTorrent = d.torrentMaxPeersPerTorrent,
            )
            TORRENTS -> settings.copy(
                torrentEnabled = d.torrentEnabled, torrentStartNow = d.torrentStartNow, torrentContentLayout = d.torrentContentLayout,
                torrentDir = d.torrentDir, torrentIncompleteDir = d.torrentIncompleteDir, torrentExcludedNames = d.torrentExcludedNames,
                torrentPartExtension = d.torrentPartExtension, torrentPreallocate = d.torrentPreallocate,
                torrentQueue = d.torrentQueue, torrentMaxDownloads = d.torrentMaxDownloads, torrentMaxChecking = d.torrentMaxChecking,
                torrentShareAfter = d.torrentShareAfter, torrentShareLimits = d.torrentShareLimits,
                torrentSeedInBackground = d.torrentSeedInBackground, torrentNotifyAdded = d.torrentNotifyAdded,
                torrentNotifySeedDone = d.torrentNotifySeedDone, torrentNotifyErrors = d.torrentNotifyErrors,
                torrentLinksAsFiles = d.torrentLinksAsFiles, torrentRecheckOnFinish = d.torrentRecheckOnFinish,
                torrentSessionFrom = d.torrentSessionFrom, torrentPeerCountries = d.torrentPeerCountries,
            )
            BITTORRENT -> settings.copy(
                torrentDht = d.torrentDht, torrentLsd = d.torrentLsd, torrentLanPeers = d.torrentLanPeers,
                torrentAllowDirect = d.torrentAllowDirect, torrentStopEngineIdle = d.torrentStopEngineIdle,
                torrentIpv4Only = d.torrentIpv4Only, torrentProtocol = d.torrentProtocol,
                torrentEncryption = d.torrentEncryption, torrentSequential = d.torrentSequential,
                torrentFirstLast = d.torrentFirstLast,
                torrentMaxSeeds = d.torrentMaxSeeds, torrentMaxActive = d.torrentMaxActive,
                torrentIgnoreSlow = d.torrentIgnoreSlow, torrentSlowDownKib = d.torrentSlowDownKib,
                torrentSlowUpKib = d.torrentSlowUpKib, torrentSlowSecs = d.torrentSlowSecs,
                torrentDownloadLimit = d.torrentDownloadLimit, torrentUploadLimit = d.torrentUploadLimit,
                torrentProxy = d.torrentProxy, torrentValidateHttps = d.torrentValidateHttps,
                torrentAnonymous = d.torrentAnonymous, torrentAnnounceIp = d.torrentAnnounceIp,
                torrentExtraTrackers = d.torrentExtraTrackers, torrentPublicTrackers = d.torrentPublicTrackers,
                torrentPublicTrackersUrl = d.torrentPublicTrackersUrl, torrentIpFilterUrl = d.torrentIpFilterUrl,
                torrentIpFilterDays = d.torrentIpFilterDays, torrentIpFilterTrackers = d.torrentIpFilterTrackers,
                torrentOpenFiles = d.torrentOpenFiles, torrentHashingThreads = d.torrentHashingThreads,
                torrentReleaseCache = d.torrentReleaseCache, torrentFileLimitMib = d.torrentFileLimitMib,
                torrentBdecodeDepth = d.torrentBdecodeDepth, torrentBdecodeTokens = d.torrentBdecodeTokens,
                torrentMaxHttpAnnounces = d.torrentMaxHttpAnnounces, torrentStopTrackerTimeoutSecs = d.torrentStopTrackerTimeoutSecs,
            )
            PROXY -> settings.copy(
                proxyMode = d.proxyMode, proxyUrl = d.proxyUrl, proxyRemoteDns = d.proxyRemoteDns, proxyHttp = d.proxyHttp, proxyHttps = d.proxyHttps,
            )
            DNS -> settings.copy(
                dnsMode = d.dnsMode, dnsProvider = d.dnsProvider, dnsProtocol = d.dnsProtocol, dnsServers = d.dnsServers,
                dnsTlsName = d.dnsTlsName, dnsDohUrl = d.dnsDohUrl, dnsNextdnsId = d.dnsNextdnsId, dnsFallback = d.dnsFallback,
            )
            REMOTE -> settings.copy(
                receiveLinks = d.receiveLinks, acceptRequests = d.acceptRequests, acceptFiles = d.acceptFiles,
                localSendLimit = d.localSendLimit, localReceiveLimit = d.localReceiveLimit, localOverHotspot = d.localOverHotspot,
            )
            LOGS, QUEUES, SITE_RULES, SERVERS, PERMISSIONS, BACKUP, BROWSER, ABOUT -> null
        }
    }

    companion object {
        val DEFAULTS = Settings()
    }
}

private fun SettingsSection.titleRes() = when (this) {
    SettingsSection.APP -> Res.string.settings_section_app
    SettingsSection.DOWNLOADING -> Res.string.settings_section_downloading
    SettingsSection.VIDEO -> Res.string.settings_section_video
    SettingsSection.NETWORK -> Res.string.settings_section_network
    SettingsSection.DEVICES -> Res.string.settings_section_devices
    SettingsSection.OTHER -> null
}

private fun SettingsCategory.titleRes() = when (this) {
    SettingsCategory.GENERAL -> Res.string.settings_general
    SettingsCategory.APPEARANCE -> Res.string.settings_appearance
    SettingsCategory.REGIONAL -> Res.string.settings_regional
    SettingsCategory.NOTIFICATIONS -> Res.string.settings_notifications
    SettingsCategory.PERMISSIONS -> Res.string.settings_permissions
    SettingsCategory.UPDATES -> Res.string.settings_updates
    SettingsCategory.BACKUP -> Res.string.settings_backup
    SettingsCategory.DOWNLOADS -> Res.string.settings_downloads
    SettingsCategory.QUEUES -> Res.string.settings_queues
    SettingsCategory.SPEED -> Res.string.settings_speed
    SettingsCategory.FILES -> Res.string.settings_files
    SettingsCategory.DELETING -> Res.string.settings_deleting
    SettingsCategory.TORRENTS -> Res.string.settings_torrents
    SettingsCategory.STREAMS -> Res.string.settings_streams
    SettingsCategory.VIDEO -> Res.string.settings_video
    SettingsCategory.YTDLP -> Res.string.settings_ytdlp
    SettingsCategory.CONNECTION -> Res.string.settings_connection
    SettingsCategory.BITTORRENT -> Res.string.settings_bittorrent
    SettingsCategory.PROXY -> Res.string.settings_proxy
    SettingsCategory.DNS -> Res.string.settings_dns_title
    SettingsCategory.SITE_RULES -> Res.string.settings_site_rules
    SettingsCategory.SERVERS -> Res.string.settings_servers
    SettingsCategory.REMOTE -> Res.string.settings_remote
    SettingsCategory.BROWSER -> Res.string.settings_browser
    SettingsCategory.LOGS -> Res.string.settings_logs
    SettingsCategory.ABOUT -> Res.string.settings_about
}

private fun SettingsCategory.summaryRes() = when (this) {
    SettingsCategory.GENERAL -> Res.string.settings_summary_general
    SettingsCategory.APPEARANCE -> Res.string.settings_summary_appearance
    SettingsCategory.REGIONAL -> Res.string.settings_summary_regional
    SettingsCategory.NOTIFICATIONS -> Res.string.settings_summary_notifications
    SettingsCategory.PERMISSIONS -> Res.string.settings_summary_permissions
    SettingsCategory.UPDATES -> Res.string.settings_summary_updates
    SettingsCategory.BACKUP -> Res.string.settings_summary_backup
    SettingsCategory.DOWNLOADS -> Res.string.settings_summary_downloads
    SettingsCategory.QUEUES -> Res.string.settings_summary_queues
    SettingsCategory.SPEED -> Res.string.settings_summary_speed
    SettingsCategory.FILES -> Res.string.settings_summary_files
    SettingsCategory.DELETING -> Res.string.settings_summary_deleting
    SettingsCategory.TORRENTS -> Res.string.settings_summary_torrents
    SettingsCategory.STREAMS -> Res.string.settings_summary_streams
    SettingsCategory.VIDEO -> Res.string.settings_summary_video
    SettingsCategory.YTDLP -> Res.string.settings_summary_ytdlp
    SettingsCategory.CONNECTION -> Res.string.settings_summary_connection
    SettingsCategory.BITTORRENT -> Res.string.settings_summary_bittorrent
    SettingsCategory.PROXY -> Res.string.settings_summary_proxy
    SettingsCategory.DNS -> Res.string.settings_summary_dns
    SettingsCategory.SITE_RULES -> Res.string.settings_summary_site_rules
    SettingsCategory.SERVERS -> Res.string.settings_summary_servers
    SettingsCategory.REMOTE -> Res.string.settings_summary_remote
    SettingsCategory.BROWSER -> Res.string.settings_summary_browser
    SettingsCategory.LOGS -> Res.string.settings_summary_logs
    SettingsCategory.ABOUT -> Res.string.settings_summary_about
}

private fun SettingsCategory.icon(): ImageVector = when (this) {
    SettingsCategory.GENERAL -> Icons.Outlined.Tune
    SettingsCategory.APPEARANCE -> Icons.Outlined.Palette
    SettingsCategory.REGIONAL -> Icons.Outlined.Translate
    SettingsCategory.NOTIFICATIONS -> Icons.Outlined.Notifications
    SettingsCategory.PERMISSIONS -> Icons.Outlined.Shield
    SettingsCategory.UPDATES -> Icons.Outlined.Update
    SettingsCategory.BACKUP -> Icons.Outlined.SettingsBackupRestore
    SettingsCategory.DOWNLOADS -> Icons.Outlined.Download
    SettingsCategory.QUEUES -> Icons.Outlined.FormatListNumbered
    SettingsCategory.SPEED -> Icons.Outlined.Speed
    SettingsCategory.FILES -> Icons.Outlined.Folder
    SettingsCategory.DELETING -> Icons.Outlined.Delete
    SettingsCategory.TORRENTS -> Icons.Outlined.Link
    SettingsCategory.STREAMS -> Icons.Outlined.Layers
    SettingsCategory.VIDEO -> Icons.Outlined.Movie
    SettingsCategory.YTDLP -> Icons.Outlined.CloudDownload
    SettingsCategory.CONNECTION -> Icons.Outlined.Lan
    SettingsCategory.BITTORRENT -> Icons.Outlined.Share
    SettingsCategory.PROXY -> Icons.Outlined.VpnLock
    SettingsCategory.DNS -> Icons.Outlined.Dns
    SettingsCategory.SITE_RULES -> Icons.Outlined.Public
    SettingsCategory.SERVERS -> Icons.Outlined.Security
    SettingsCategory.REMOTE -> Icons.Outlined.Devices
    SettingsCategory.BROWSER -> Icons.Outlined.Extension
    SettingsCategory.LOGS -> Icons.AutoMirrored.Outlined.ReceiptLong
    SettingsCategory.ABOUT -> Icons.Outlined.Info
}

/** Whether [category] has anything to show on this device. */
@Composable
private fun shown(category: SettingsCategory): Boolean {
    val platform = LocalPlatformUi.current
    return when (category) {
        SettingsCategory.PERMISSIONS -> platform.hasSystemPermissions
        SettingsCategory.REMOTE -> platform.linkReceiverSupported
        SettingsCategory.BROWSER -> remember { platform.browserLinkOk() } != null
        else -> true
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SettingsHomeScreen(onBack: () -> Unit, onCategory: (SettingsCategory) -> Unit, onResult: (SettingsCategory, String) -> Unit = { c, _ -> onCategory(c) }) {
    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text(stringResource(Res.string.settings)) },
                navigationIcon = { IconButton(onClick = onBack) { Icon(Icons.AutoMirrored.Filled.ArrowBack, stringResource(Res.string.action_back)) } },
            )
        },
    ) { padding ->
        val visible = SettingsCategory.entries.filter { shown(it) }
        var query by rememberSaveable { mutableStateOf("") }
        BackHandler(query.isNotEmpty()) { query = "" }
        val titles = SETTINGS_INDEX.associateWith { stringResource(it.title) }
        val descriptions = SETTINGS_INDEX.associateWith { e -> e.description?.let { stringResource(it) }.orEmpty() }
        val pages = visible.associateWith { stringResource(it.titleRes()) }
        val found = remember(query, titles) {
            searchSettings(query, SETTINGS_INDEX.filter { it.category in visible }, { titles[it].orEmpty() }, { descriptions[it].orEmpty() }, pages)
        }
        LazyColumn(Modifier.fillMaxSize().padding(padding), state = rememberLazyListState()) {
            item(key = "search") {
                OutlinedTextField(
                    value = query,
                    onValueChange = { query = it },
                    placeholder = { Text(stringResource(Res.string.settings_search)) },
                    leadingIcon = { Icon(Icons.Outlined.Search, null) },
                    trailingIcon = {
                        if (query.isNotEmpty()) IconButton(onClick = { query = "" }) { Icon(Icons.Outlined.Close, stringResource(Res.string.action_clear)) }
                    },
                    singleLine = true,
                    keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                    keyboardActions = KeyboardActions(onSearch = {
                        found.hits.firstOrNull()?.let { h -> if (h.entry == null) onCategory(h.category) else onResult(h.category, h.title) }
                    }),
                    shape = MaterialTheme.shapes.extraLarge,
                    modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
                )
            }
            if (query.isNotBlank()) {
                if (found.hits.isEmpty()) {
                    item(key = "none") {
                        Column(Modifier.fillMaxWidth().padding(24.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                            Text(stringResource(Res.string.settings_search_none, query.trim()), textAlign = TextAlign.Center)
                            Text(
                                stringResource(Res.string.settings_search_hint),
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                textAlign = TextAlign.Center,
                            )
                        }
                    }
                } else {
                    item(key = "count") {
                        Text(
                            if (found.fuzzy) stringResource(Res.string.settings_search_close)
                            else pluralStringResource(Res.plurals.settings_search_count, found.hits.size, found.hits.size),
                            style = MaterialTheme.typography.labelMedium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            modifier = Modifier.padding(start = 24.dp, end = 24.dp, top = 4.dp),
                        )
                    }
                }
                items(found.hits, key = { "${it.category}-${it.entry?.title?.key}" }) { h ->
                    SearchResultRow(h) {
                        if (h.entry == null) onCategory(h.category) else onResult(h.category, h.title)
                    }
                }
                return@LazyColumn
            }
            for (section in SettingsSection.entries) {
                val members = visible.filter { it.section == section }
                if (members.isEmpty()) continue
                item(key = section) {
                    val title = section.titleRes()
                    if (title != null) {
                        Text(
                            stringResource(title),
                            style = MaterialTheme.typography.labelLarge,
                            color = MaterialTheme.colorScheme.primary,
                            modifier = Modifier.padding(start = 24.dp, end = 24.dp, top = 20.dp, bottom = 4.dp),
                        )
                    } else {
                        HorizontalDivider(Modifier.padding(vertical = 8.dp))
                    }
                }
                items(members, key = { it }) { category ->
                    CategoryRow(category.icon(), stringResource(category.titleRes()), stringResource(category.summaryRes())) {
                        onCategory(category)
                    }
                }
            }
        }
    }
}

@Composable
private fun SearchResultRow(hit: SettingsHit, onClick: () -> Unit) {
    val primary = MaterialTheme.colorScheme.primary
    val title = remember(hit) {
        buildAnnotatedString {
            append(hit.title)
            hit.titleRange?.let { addStyle(SpanStyle(fontWeight = FontWeight.Bold, color = primary), it.first, it.last + 1) }
        }
    }
    val page = stringResource(hit.category.titleRes())
    val section = hit.category.section.titleRes()?.let { stringResource(it) }
    val place = when {
        hit.entry == null -> stringResource(Res.string.settings_search_page)
        section == null -> page
        else -> "$section › $page"
    }
    Row(
        verticalAlignment = Alignment.CenterVertically,
        modifier = Modifier.fillMaxWidth().heightIn(min = 64.dp).clickable(onClick = onClick).padding(horizontal = 24.dp, vertical = 10.dp),
    ) {
        Icon(hit.category.icon(), contentDescription = null, tint = MaterialTheme.colorScheme.primary)
        Column(Modifier.padding(start = 24.dp)) {
            Text(title, style = MaterialTheme.typography.bodyLarge)
            Text(place, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
            if (hit.snippet.isNotEmpty()) {
                Text(
                    hit.snippet,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
    }
}

/** The setting a search result opened: its rows find themselves by title, and the page scrolls there and lights it. */
class SettingsJump(val target: String?) {
    var lit by mutableStateOf<String?>(null)
    var foundY by mutableStateOf<Float?>(null)
}

val LocalSettingsJump = staticCompositionLocalOf<SettingsJump?> { null }

/** Marks a settings row by its [title], so a search result for it can scroll to it and light it up. */
@Composable
fun Modifier.settingAnchor(title: String): Modifier {
    val jump = LocalSettingsJump.current ?: return this
    val primary = MaterialTheme.colorScheme.primary
    val color by animateColorAsState(primary.copy(alpha = if (jump.lit == title) 0.14f else 0f), tween(300))
    return this
        .then(
            if (jump.target == title && jump.foundY == null) Modifier.onGloballyPositioned { jump.foundY = it.positionInRoot().y }
            else Modifier,
        )
        .drawBehind {
            drawRoundRect(
                color,
                Offset(-8.dp.toPx(), -6.dp.toPx()),
                Size(size.width + 16.dp.toPx(), size.height + 12.dp.toPx()),
                CornerRadius(12.dp.toPx()),
            )
        }
}

@Composable
private fun CategoryRow(icon: ImageVector, title: String, summary: String, onClick: () -> Unit) {
    Row(
        verticalAlignment = Alignment.CenterVertically,
        modifier = Modifier
            .fillMaxWidth()
            .heightIn(min = 72.dp)
            .clickable(onClick = onClick)
            .padding(horizontal = 24.dp, vertical = 12.dp),
    ) {
        Icon(icon, contentDescription = null, tint = MaterialTheme.colorScheme.primary)
        Column(Modifier.padding(start = 24.dp)) {
            Text(title, style = MaterialTheme.typography.bodyLarge)
            Text(summary, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SettingsCategoryScreen(
    vm: MainViewModel,
    category: SettingsCategory,
    anchor: String? = null,
    onOpen: (SettingsCategory) -> Unit = {},
    onImport: () -> Unit = {},
    onBack: () -> Unit,
) {
    val s = LocalSettings.current
    val jump = remember(anchor) { SettingsJump(anchor) }
    val scroll = rememberScrollState()
    var top by remember { mutableFloatStateOf(0f) }
    var jumped by rememberSaveable(anchor) { mutableStateOf(false) }
    val gap = with(LocalDensity.current) { 16.dp.toPx() }
    LaunchedEffect(jump.foundY) {
        val y = jump.foundY ?: return@LaunchedEffect
        if (jumped) return@LaunchedEffect
        jumped = true
        scroll.animateScrollTo((y - top + scroll.value - gap).toInt().coerceAtLeast(0))
        jump.lit = anchor
        delay(1800)
        jump.lit = null
    }
    val platform = LocalPlatformUi.current
    var confirmReset by remember { mutableStateOf(false) }
    val title = stringResource(category.titleRes())

    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text(title) },
                navigationIcon = { IconButton(onClick = onBack) { Icon(Icons.AutoMirrored.Filled.ArrowBack, stringResource(Res.string.action_back)) } },
            )
        },
    ) { padding ->
        CompositionLocalProvider(LocalSettingsJump provides jump) {
        Column(
            Modifier.padding(padding).fillMaxSize()
                .onGloballyPositioned { top = it.positionInRoot().y }
                .verticalScroll(scroll).padding(horizontal = 24.dp, vertical = 8.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            when (category) {
                SettingsCategory.LOGS -> Unit
                SettingsCategory.GENERAL -> GeneralSection(vm, s)
                SettingsCategory.APPEARANCE -> {
                    AppearanceSection(s, vm::updateSettings)
                    ColorsSection(s, vm::updateSettings)
                }
                SettingsCategory.REGIONAL -> RegionalSection(s, vm::updateSettings)
                SettingsCategory.NOTIFICATIONS -> NotificationsSection(s, vm::updateSettings)
                SettingsCategory.PERMISSIONS -> PermissionsSection()
                SettingsCategory.UPDATES -> UpdatesSection(vm, s)
                SettingsCategory.BACKUP -> {
                    BackupRows(vm)
                    NavRow(stringResource(Res.string.import_title), stringResource(Res.string.import_desc), onClick = onImport)
                }
                SettingsCategory.DOWNLOADS -> DownloadsSection(s, vm::updateSettings)
                SettingsCategory.QUEUES -> QueuesSection(vm, s) { onOpen(SettingsCategory.DOWNLOADS) }
                SettingsCategory.SPEED -> SpeedSection(vm, s, vm::updateSettings)
                SettingsCategory.FILES -> FilesSection(vm, s)
                SettingsCategory.DELETING -> DeletingSection(s, vm::updateSettings)
                SettingsCategory.STREAMS -> StreamsSection(s, vm::updateSettings)
                SettingsCategory.VIDEO -> VideoPrefsSection(s, vm::updateSettings)
                SettingsCategory.YTDLP -> YtdlpSection(vm, s)
                SettingsCategory.CONNECTION -> ConnectionSection(vm, s, vm::updateSettings)
                SettingsCategory.TORRENTS -> TorrentsSection(s, vm::updateSettings)
                SettingsCategory.BITTORRENT -> {
                    BitTorrentSection(s, vm::updateSettings)
                    TorrentPrivacyRows(s, vm::updateSettings)
                    TorrentTrackerRows(vm.controller, s, vm::updateSettings)
                    TorrentFilterRows(vm.controller, s, vm::updateSettings)
                    TorrentLimitRows(s, vm::updateSettings)
                    BannedPeers(vm.controller)
                }
                SettingsCategory.PROXY -> {
                    ProxySection(s, vm::updateSettings)
                    ConnectionTestRow(vm)
                }
                SettingsCategory.DNS -> {
                    DnsSection(s, vm::updateSettings)
                    ConnectionTestRow(vm)
                }
                SettingsCategory.SITE_RULES -> SiteRulesSection(s, vm::updateSettings)
                SettingsCategory.SERVERS -> ServerLimitsSection(vm)
                SettingsCategory.REMOTE -> {
                    DevicesSection(vm, s)
                    LinkReceiverRows(s, vm::updateSettings)
                    LocalTransferRows(s, vm::updateSettings)
                }
                SettingsCategory.BROWSER -> BrowserSection()
                SettingsCategory.ABOUT -> AboutSection()
            }
            if (category.reset(s) != null) {
                OutlinedButton(onClick = { confirmReset = true }, modifier = Modifier.fillMaxWidth().padding(vertical = 16.dp)) {
                    Icon(Icons.Outlined.RestartAlt, contentDescription = null, modifier = Modifier.padding(end = 8.dp))
                    Text(stringResource(Res.string.settings_reset_category))
                }
            }
        }
        }
    }

    if (confirmReset) {
        AlertDialog(
            onDismissRequest = { confirmReset = false },
            text = { Text(stringResource(Res.string.settings_reset_category_confirm, title)) },
            confirmButton = {
                TextButton(onClick = {
                    confirmReset = false
                    vm.updateSettings { category.reset(it) ?: it }
                    if (category == SettingsCategory.GENERAL) platform.setLanguage("")
                    if (category == SettingsCategory.BITTORRENT) vm.controller.torrents.removeIpFilterFile()
                }) { Text(stringResource(Res.string.settings_reset_category)) }
            },
            dismissButton = { TextButton(onClick = { confirmReset = false }) { Text(stringResource(Res.string.action_cancel)) } },
        )
    }
}

internal typealias Update = ((Settings) -> Settings) -> Unit

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun AppearanceSection(s: Settings, update: Update) {
    Label(stringResource(Res.string.settings_theme))
    Segmented(
        options = ThemeMode.entries,
        selected = s.themeMode,
        label = {
            stringResource(
                when (it) {
                    ThemeMode.SYSTEM -> Res.string.theme_system
                    ThemeMode.LIGHT -> Res.string.theme_light
                    ThemeMode.DARK -> Res.string.theme_dark
                    ThemeMode.AMOLED -> Res.string.theme_amoled
                }
            )
        },
        onSelect = { m -> update { it.copy(themeMode = m) } },
    )
    Label(stringResource(Res.string.settings_density))
    Segmented(
        options = ListDensity.entries,
        selected = s.density,
        label = { stringResource(if (it == ListDensity.COMFORTABLE) Res.string.density_comfortable else Res.string.density_compact) },
        onSelect = { d -> update { it.copy(density = d) } },
    )
    Label(stringResource(Res.string.settings_ui_scale))
    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        listOf(80, 90, 100, 110, 125, 150).forEach { v ->
            FilterChip(s.uiScale == v, { update { it.copy(uiScale = v) } }, { Text(stringResource(Res.string.percent, v), maxLines = 1) })
        }
    }
    ToggleRow(stringResource(Res.string.settings_segment_map), s.showSegmentMap, stringResource(Res.string.settings_segment_map_desc)) { v ->
        update { it.copy(showSegmentMap = v) }
    }
    SliderRow(stringResource(Res.string.settings_corner), s.cornerRadius, 0..32, suffix = " dp", description = stringResource(Res.string.settings_corner_desc)) { v ->
        update { it.copy(cornerRadius = v) }
    }
}

private fun updateChannelTitle(c: UpdateChannel) = when (c) {
    UpdateChannel.RELEASE -> Res.string.update_channel_release
    UpdateChannel.LATEST -> Res.string.update_channel_latest
}

private fun updateChannelDesc(c: UpdateChannel) = when (c) {
    UpdateChannel.RELEASE -> Res.string.update_channel_release_desc
    UpdateChannel.LATEST -> Res.string.update_channel_latest_desc
}

/** What a look for updates on [channel] found, in words. */
private suspend fun updateStatus(answer: FfiUpdateAnswer, channel: UpdateChannel, platform: PlatformUi): String {
    val offer = answer.offer
    val build = offer?.build
    return when {
        build != null -> getString(Res.string.update_build_available, build.commit.take(7))
        offer != null -> getString(Res.string.update_available, offer.version)
        answer.note == "NO_BUILD" -> getString(Res.string.update_no_build)
        answer.note == "UNNUMBERED" -> getString(Res.string.update_unnumbered)
        channel == UpdateChannel.LATEST -> getString(Res.string.update_build_none, platform.appVersion)
        platform.developmentBuild -> getString(Res.string.update_stay)
        else -> getString(Res.string.update_none, platform.appVersion)
    }
}

/** The channel updates come from; choosing one looks for updates on it. */
@Composable
private fun UpdateChannelRows(vm: MainViewModel, s: Settings) {
    val platform = LocalPlatformUi.current
    var status by remember { mutableStateOf("") }
    var asked by remember { mutableIntStateOf(0) }
    var looked by remember { mutableStateOf(s.updateChannel to 0) }
    LaunchedEffect(s.updateChannel, asked) {
        val look = s.updateChannel to asked
        if (look == looked) return@LaunchedEffect
        looked = look
        status = ""
        val found = vm.checkUpdate(platform.installed)
        ensureActive()
        status = found.fold(
            onSuccess = { updateStatus(it, s.updateChannel, platform) },
            onFailure = { e -> getString(Res.string.update_failed, e.message ?: "") },
        )
    }
    Column {
        Label(stringResource(Res.string.update_channel))
        for (c in UpdateChannel.entries) {
            ChoiceRow(stringResource(updateChannelTitle(c)), stringResource(updateChannelDesc(c)), s.updateChannel == c) {
                vm.updateSettings { it.copy(updateChannel = c) }
            }
        }
        Row(verticalAlignment = Alignment.CenterVertically) {
            TextButton(onClick = { asked++ }) { Text(stringResource(Res.string.update_check_now)) }
            Text(
                status,
                Modifier.weight(1f).padding(horizontal = 8.dp).semantics { liveRegion = LiveRegionMode.Polite },
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

@Composable
private fun UpdatesSection(vm: MainViewModel, s: Settings) {
    ToggleRow(stringResource(Res.string.update_check_at_start), s.checkUpdates, stringResource(Res.string.update_check_desc)) { v ->
        vm.updateSettings { it.copy(checkUpdates = v) }
    }
    UpdateChannelRows(vm, s)
}

@Composable
private fun GeneralSection(vm: MainViewModel, s: Settings) {
    LanguagePicker()
    ToggleRow(stringResource(Res.string.settings_clipboard), s.clipboardDetection, stringResource(Res.string.settings_clipboard_desc)) { v ->
        vm.updateSettings { it.copy(clipboardDetection = v) }
    }
    var confirmStats by remember { mutableStateOf(false) }
    ToggleRow(stringResource(Res.string.settings_stats_record), s.statsRecord, stringResource(Res.string.settings_stats_record_desc)) { v ->
        vm.updateSettings { it.copy(statsRecord = v) }
        if (!v) confirmStats = true
    }
    if (confirmStats) {
        AlertDialog(
            onDismissRequest = { confirmStats = false },
            text = { Text(stringResource(Res.string.settings_stats_record_delete)) },
            confirmButton = { TextButton(onClick = { vm.clearStats(); confirmStats = false }) { Text(stringResource(Res.string.action_delete)) } },
            dismissButton = { TextButton(onClick = { confirmStats = false }) { Text(stringResource(Res.string.settings_stats_record_keep)) } },
        )
    }
}

@Composable
private fun RegionalSection(s: Settings, update: Update) {
    ToggleRow(stringResource(Res.string.settings_bits), s.speedInBits, stringResource(Res.string.settings_bits_desc)) { v ->
        update { it.copy(speedInBits = v) }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ColorsSection(s: Settings, update: Update) {
    val dynamicAvailable = LocalPlatformUi.current.dynamicColorAvailable
    if (dynamicAvailable) {
        ToggleRow(stringResource(Res.string.settings_dynamic), s.dynamicColor, stringResource(Res.string.settings_dynamic_desc)) { v ->
            update { it.copy(dynamicColor = v) }
        }
    }
    val enabled = !(s.dynamicColor && dynamicAvailable)
    Label(stringResource(Res.string.settings_accent))
    FlowRow(horizontalArrangement = Arrangement.spacedBy(10.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        Accents.forEachIndexed { i, color ->
            Box(
                Modifier.size(40.dp).clip(CircleShape)
                    .background(if (enabled) color else color.copy(alpha = 0.3f))
                    .border(if (s.accent == i) 3.dp else 0.dp, MaterialTheme.colorScheme.onSurface, CircleShape)
                    .clickable(enabled = enabled) { update { it.copy(accent = i) } },
                contentAlignment = Alignment.Center,
            ) {
                if (s.accent == i && enabled) Icon(Icons.Default.Check, null, tint = Color.White)
            }
        }
    }
    if (!enabled) {
        Text(stringResource(Res.string.settings_accent_dynamic_note), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

@Composable
private fun DownloadsSection(s: Settings, update: Update) {
    SliderRow(stringResource(Res.string.settings_max_concurrent), s.maxConcurrent, 1..10, description = stringResource(Res.string.settings_max_concurrent_desc)) { v ->
        update { it.copy(maxConcurrent = v) }
    }
    SliderRow(stringResource(Res.string.settings_retries), s.autoRetries, 0..20, description = stringResource(Res.string.settings_retries_desc)) { v ->
        update { it.copy(autoRetries = v) }
    }
    ToggleRow(stringResource(Res.string.settings_restart_nonresumable), s.restartNonResumable, stringResource(Res.string.settings_restart_nonresumable_desc)) { v ->
        update { it.copy(restartNonResumable = v) }
    }
    ToggleRow(stringResource(Res.string.settings_auto_resume), s.autoResume, stringResource(Res.string.settings_auto_resume_desc)) { v ->
        update { it.copy(autoResume = v) }
    }
}

@Composable
private fun StreamsSection(s: Settings, update: Update) {
    ToggleRow(stringResource(Res.string.settings_join_early), s.joinWhileDownloading, stringResource(Res.string.settings_join_early_desc)) { v ->
        update { it.copy(joinWhileDownloading = v) }
    }
    ToggleRow(stringResource(Res.string.settings_web_ready), s.webReadyVideo, stringResource(Res.string.settings_web_ready_desc)) { v ->
        update { it.copy(webReadyVideo = v) }
    }
}

private val VideoHeights = listOf(0, 2160, 1440, 1080, 720, 480)

@Composable
private fun VideoPrefsSection(s: Settings, update: Update) {
    Column {
        Label(stringResource(Res.string.settings_video_height))
        for (h in VideoHeights) {
            val title = if (h == 0) stringResource(Res.string.settings_video_height_any) else "${h}p"
            ChoiceRow(title, "", s.videoMaxHeight == h) { update { it.copy(videoMaxHeight = h) } }
        }
    }
    ToggleRow(stringResource(Res.string.settings_video_compatible), s.videoCompatible, stringResource(Res.string.settings_video_compatible_desc)) { v ->
        update { it.copy(videoCompatible = v) }
    }
    OutlinedTextField(
        s.videoAudioLanguage, { v -> update { it.copy(videoAudioLanguage = v) } },
        label = { Text(stringResource(Res.string.settings_video_audio_language)) },
        supportingText = { Text(stringResource(Res.string.settings_video_language_hint)) },
        singleLine = true, modifier = Modifier.fillMaxWidth().settingAnchor(stringResource(Res.string.settings_video_audio_language)),
    )
    OutlinedTextField(
        s.videoSubtitleLanguages, { v -> update { it.copy(videoSubtitleLanguages = v) } },
        label = { Text(stringResource(Res.string.settings_video_subtitle_languages)) },
        supportingText = { Text(stringResource(Res.string.settings_video_languages_hint)) },
        singleLine = true, modifier = Modifier.fillMaxWidth().settingAnchor(stringResource(Res.string.settings_video_subtitle_languages)),
    )
    ToggleRow(stringResource(Res.string.settings_video_auto_subtitles), s.videoAutoSubtitles, stringResource(Res.string.settings_video_auto_subtitles_desc)) { v ->
        update { it.copy(videoAutoSubtitles = v) }
    }
    ToggleRow(stringResource(Res.string.settings_video_subtitles_beside), s.videoSubtitlesBeside, stringResource(Res.string.settings_video_subtitles_beside_desc)) { v ->
        update { it.copy(videoSubtitlesBeside = v) }
    }
}

@Composable
private fun YtdlpSection(vm: MainViewModel, s: Settings) {
    val scope = rememberCoroutineScope()
    var status by remember { mutableStateOf<HelperStatus?>(null) }
    var busy by remember { mutableStateOf(false) }
    var message by remember { mutableStateOf<String?>(null) }
    var reload by remember { mutableIntStateOf(0) }
    var confirmRemove by remember { mutableStateOf(false) }
    val install by vm.ytdlpInstall.collectAsState()
    val changes by vm.ytdlpChanges.collectAsState()
    LaunchedEffect(reload, changes) { status = vm.ytdlpStatus() }
    fun run(work: suspend () -> Unit) {
        scope.launch {
            busy = true
            message = try {
                work()
                null
            } catch (e: kotlinx.coroutines.CancellationException) {
                throw e
            } catch (e: Exception) {
                e.message ?: e.javaClass.simpleName
            } finally {
                busy = false
            }
            reload++
        }
    }
    val st = status
    val colors = MaterialTheme.colorScheme
    Card(colors = CardDefaults.cardColors(containerColor = colors.surfaceContainerHigh)) {
        Column(Modifier.fillMaxWidth().padding(16.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            if (st?.supported == false) {
                Text(stringResource(Res.string.ytdlp_unsupported), style = MaterialTheme.typography.bodyMedium)
                return@Column
            }
            Text(
                when {
                    st == null -> stringResource(Res.string.ytdlp_reading)
                    !st.installed -> stringResource(Res.string.ytdlp_missing)
                    else -> stringResource(Res.string.ytdlp_version, st.version ?: "?")
                },
                style = MaterialTheme.typography.titleSmall,
            )
            if (st == null) return@Column
            if (st.updateAvailable && st.channel == s.ytdlpChannel.name) {
                Text(stringResource(Res.string.ytdlp_update_available, st.latest.orEmpty()), style = MaterialTheme.typography.bodyMedium)
            }
            YtdlpChannel.entries.find { it.name == st.channel && it != s.ytdlpChannel }?.let {
                Text(stringResource(Res.string.ytdlp_from_channel, stringResource(channelTitle(it))), style = MaterialTheme.typography.bodySmall)
            }
            if (st.installed) Text(stringResource(Res.string.ytdlp_disk, Format.bytes(st.diskBytes)), style = MaterialTheme.typography.bodySmall)
            if (st.checkedAt > 0) {
                Text(stringResource(Res.string.ytdlp_checked, java.text.DateFormat.getDateTimeInstance(java.text.DateFormat.SHORT, java.text.DateFormat.SHORT).format(java.util.Date(st.checkedAt))), style = MaterialTheme.typography.bodySmall)
            }
            if (!st.installed) Text(stringResource(Res.string.add_ytdlp_needed_desc), style = MaterialTheme.typography.bodySmall)
            Text(stringResource(Res.string.ytdlp_about), style = MaterialTheme.typography.bodySmall, color = colors.onSurfaceVariant)
            val running = install as? YtdlpInstall.Running
            val error = (install as? YtdlpInstall.Failed)?.message ?: message
            error?.let { Text(it, style = MaterialTheme.typography.bodySmall, color = colors.error) }
            running?.let { YtdlpProgress(it, vm::cancelYtdlpInstall) }
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                if (running == null) {
                    Button(
                        onClick = {
                            message = null
                            vm.startYtdlpInstall()
                        },
                        enabled = !busy,
                    ) { Text(stringResource(if (st.installed) Res.string.ytdlp_update else Res.string.ytdlp_install)) }
                }
                if (st.own) {
                    val idle = running == null && !busy
                    OutlinedButton(onClick = { run { vm.checkYtdlp() } }, enabled = idle) { Text(stringResource(Res.string.ytdlp_check_now)) }
                    TextButton(onClick = { confirmRemove = true }, enabled = idle) { Text(stringResource(Res.string.ytdlp_remove)) }
                }
            }
        }
    }
    if (confirmRemove) {
        AlertDialog(
            onDismissRequest = { confirmRemove = false },
            title = { Text(stringResource(Res.string.ytdlp_remove_title)) },
            text = { Text(stringResource(Res.string.ytdlp_remove_text)) },
            confirmButton = {
                TextButton(onClick = {
                    confirmRemove = false
                    run { vm.uninstallYtdlp() }
                }) { Text(stringResource(Res.string.ytdlp_remove)) }
            },
            dismissButton = { TextButton(onClick = { confirmRemove = false }) { Text(stringResource(Res.string.action_cancel)) } },
        )
    }
    if (st?.supported == false) return
    Column {
        Label(stringResource(Res.string.ytdlp_channel))
        for (c in YtdlpChannel.entries) {
            ChoiceRow(stringResource(channelTitle(c)), stringResource(channelDesc(c)), s.ytdlpChannel == c) {
                vm.updateSettings { it.copy(ytdlpChannel = c) }
            }
        }
    }
    Column {
        Label(stringResource(Res.string.ytdlp_check))
        for (c in UpdateCheck.entries) {
            ChoiceRow(stringResource(checkTitle(c)), "", s.ytdlpCheck == c) { vm.updateSettings { it.copy(ytdlpCheck = c) } }
        }
    }
    ToggleRow(stringResource(Res.string.ytdlp_auto_update), s.ytdlpAutoUpdate, stringResource(Res.string.ytdlp_auto_update_desc)) { v ->
        vm.updateSettings { it.copy(ytdlpAutoUpdate = v) }
    }
    ToggleRow(stringResource(Res.string.ytdlp_update_on_failure), s.ytdlpUpdateOnFailure, stringResource(Res.string.ytdlp_update_on_failure_desc)) { v ->
        vm.updateSettings { it.copy(ytdlpUpdateOnFailure = v) }
    }
    ToggleRow(stringResource(Res.string.ytdlp_check_metered), s.ytdlpCheckMetered) { v ->
        vm.updateSettings { it.copy(ytdlpCheckMetered = v) }
    }
}

private fun channelTitle(c: YtdlpChannel) = when (c) {
    YtdlpChannel.STABLE -> Res.string.ytdlp_channel_stable
    YtdlpChannel.NIGHTLY -> Res.string.ytdlp_channel_nightly
    YtdlpChannel.MASTER -> Res.string.ytdlp_channel_master
}

private fun channelDesc(c: YtdlpChannel) = when (c) {
    YtdlpChannel.STABLE -> Res.string.ytdlp_channel_stable_desc
    YtdlpChannel.NIGHTLY -> Res.string.ytdlp_channel_nightly_desc
    YtdlpChannel.MASTER -> Res.string.ytdlp_channel_master_desc
}

private fun checkTitle(c: UpdateCheck) = when (c) {
    UpdateCheck.EVERY_START -> Res.string.ytdlp_check_start
    UpdateCheck.DAILY -> Res.string.ytdlp_check_daily
    UpdateCheck.WEEKLY -> Res.string.ytdlp_check_weekly
    UpdateCheck.NEVER -> Res.string.ytdlp_check_never
}

@Composable
private fun DeletingSection(s: Settings, update: Update) {
    Column {
        Label(stringResource(Res.string.settings_delete_default))
        Text(
            stringResource(Res.string.settings_delete_default_desc),
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        for (m in DeleteMode.entries) {
            ChoiceRow(stringResource(deleteModeTitle(m)), stringResource(deleteModeDesc(m)), s.deleteMode == m) { update { it.copy(deleteMode = m) } }
        }
        Spacer(Modifier.size(8.dp))
        ToggleRow(stringResource(Res.string.settings_keep_deleted), s.keepDeleted, stringResource(Res.string.settings_keep_deleted_desc)) { v ->
            update { it.copy(keepDeleted = v) }
        }
        if (s.keepDeleted) {
            Label(stringResource(Res.string.settings_deleted_days))
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                for (days in listOf(0, 7, 30, 90)) {
                    FilterChip(
                        selected = s.deletedKeepDays == days,
                        onClick = { update { it.copy(deletedKeepDays = days) } },
                        label = {
                            Text(
                                if (days == 0) stringResource(Res.string.deleted_days_never)
                                else pluralStringResource(Res.plurals.deleted_days, days, days)
                            )
                        },
                    )
                }
            }
            Text(
                stringResource(Res.string.settings_deleted_days_desc),
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

@Composable
private fun ChoiceRow(title: String, description: String, selected: Boolean, onSelect: () -> Unit) {
    Row(
        verticalAlignment = Alignment.CenterVertically,
        modifier = Modifier.fillMaxWidth().settingAnchor(title).clip(MaterialTheme.shapes.small).selectable(selected = selected, role = Role.RadioButton, onClick = onSelect).heightIn(min = 48.dp).padding(vertical = 4.dp),
    ) {
        RadioButton(selected = selected, onClick = null, modifier = Modifier.padding(horizontal = 12.dp))
        Column {
            Text(title, style = MaterialTheme.typography.bodyLarge)
            if (description.isNotEmpty()) {
                Text(description, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
        }
    }
}

@Composable
private fun ServerLimitsSection(vm: MainViewModel) {
    var servers by remember { mutableStateOf(vm.serverRecords()) }
    val colors = MaterialTheme.colorScheme
    Text(stringResource(Res.string.settings_servers_desc), style = MaterialTheme.typography.bodySmall, color = colors.onSurfaceVariant)
    if (servers.isEmpty()) {
        Column(Modifier.fillMaxWidth().padding(vertical = 32.dp), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Icon(Icons.Outlined.Dns, null, Modifier.size(40.dp), tint = colors.onSurfaceVariant)
            Text(stringResource(Res.string.settings_servers_empty), style = MaterialTheme.typography.titleSmall)
            Text(stringResource(Res.string.settings_servers_empty_desc), style = MaterialTheme.typography.bodySmall, color = colors.onSurfaceVariant)
        }
        return
    }
    Row(verticalAlignment = Alignment.CenterVertically) {
        Text(pluralStringResource(Res.plurals.settings_servers_count, servers.size, servers.size), Modifier.weight(1f), style = MaterialTheme.typography.labelLarge, color = colors.onSurfaceVariant)
        FilledTonalButton(modifier = Modifier.settingAnchor(stringResource(Res.string.settings_servers_forget_all)), onClick = {
            vm.forgetServer(null)
            servers = vm.serverRecords()
        }) { Text(stringResource(Res.string.settings_servers_forget_all)) }
    }
    servers.forEach { r ->
        ServerCard(r) {
            vm.forgetServer(r.host)
            servers = vm.serverRecords()
        }
    }
}

@Composable
private fun ServerCard(r: FfiServerRecord, onForget: () -> Unit) {
    val colors = MaterialTheme.colorScheme
    val time = remember { java.text.SimpleDateFormat("HH:mm", java.util.Locale.getDefault()) }
    val banned = r.bannedUntil > 0
    val limited = banned || r.intervalMs.toLong() > 0
    val (container, content) = when {
        banned -> colors.errorContainer to colors.onErrorContainer
        limited -> colors.tertiaryContainer to colors.onTertiaryContainer
        else -> colors.secondaryContainer to colors.onSecondaryContainer
    }
    Card(colors = CardDefaults.cardColors(containerColor = colors.surfaceContainerLow)) {
        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                Box(Modifier.size(40.dp).clip(CircleShape).background(container), contentAlignment = Alignment.Center) {
                    Icon(Icons.Outlined.Dns, null, tint = content)
                }
                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    Text(r.host, style = MaterialTheme.typography.titleSmall, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    Text(
                        when {
                            banned -> stringResource(Res.string.settings_servers_banned, time.format(java.util.Date(r.bannedUntil)))
                            limited -> stringResource(Res.string.settings_servers_slowed)
                            else -> stringResource(Res.string.settings_servers_connection_only)
                        },
                        Modifier.clip(CircleShape).background(if (limited) container else colors.surfaceContainerHighest).padding(horizontal = 8.dp, vertical = 2.dp),
                        style = MaterialTheme.typography.labelSmall,
                        color = if (limited) content else colors.onSurfaceVariant,
                    )
                }
                IconButton(onClick = onForget) { Icon(Icons.Outlined.Delete, stringResource(Res.string.settings_servers_forget)) }
            }
            Row(Modifier.padding(start = 52.dp), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                val ms = r.intervalMs.toLong()
                ServerFact(
                    stringResource(Res.string.settings_servers_connections_label),
                    if (r.connections.toInt() > 0) stringResource(Res.string.settings_servers_at_most, r.connections.toInt()) else stringResource(Res.string.settings_servers_no_limit),
                    Modifier.weight(1f),
                )
                ServerFact(
                    stringResource(Res.string.settings_servers_pace_label),
                    when {
                        ms <= 0 -> stringResource(Res.string.settings_servers_no_wait)
                        ms < 1000 -> "$ms ms"
                        else -> durationText(ms / 1000)
                    },
                    Modifier.weight(1f),
                )
                ServerFact(
                    stringResource(Res.string.settings_servers_files_label),
                    stringResource(if (r.bounded) Res.string.settings_servers_parts else Res.string.settings_servers_whole),
                    Modifier.weight(1f),
                )
            }
        }
    }
}

@Composable
private fun ServerFact(label: String, value: String, modifier: Modifier) {
    Column(modifier) {
        Text(label, style = MaterialTheme.typography.labelSmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        Text(value, style = MaterialTheme.typography.bodyMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
}

@Composable
private fun LimitField(title: StringResource, description: StringResource, bytes: Long, onChange: (Long) -> Unit) {
    var limit by remember(bytes == 0L) { mutableStateOf(if (bytes > 0) (bytes / 1024).toString() else "") }
    OutlinedTextField(
        value = limit,
        onValueChange = { v ->
            limit = v.filter { it.isDigit() }.take(8)
            onChange((limit.toLongOrNull() ?: 0) * 1024)
        },
        label = { Text(stringResource(title)) },
        supportingText = { Text(stringResource(description)) },
        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
        singleLine = true,
        modifier = Modifier.fillMaxWidth().settingAnchor(stringResource(title)),
    )
}

@Composable
private fun SpeedSection(vm: MainViewModel, s: Settings, update: Update) {
    LimitField(Res.string.settings_global_limit, Res.string.settings_global_limit_desc, s.globalSpeedLimit) { v ->
        update { it.copy(globalSpeedLimit = v) }
    }
    val network by vm.controller.network.collectAsStateWithLifecycle()
    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Column {
            Text(stringResource(Res.string.settings_network_rules), Modifier.settingAnchor(stringResource(Res.string.settings_network_rules)), style = MaterialTheme.typography.bodyLarge)
            Text(stringResource(Res.string.settings_network_rules_desc), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        NetworkRulesTable(s.networkRules, network) { kind, column, on ->
            update { it.copy(networkRules = it.networkRules + (kind to it.networkRule(kind).with(column, on))) }
        }
    }
    SliderRow(stringResource(Res.string.settings_torrent_metered_upload), s.torrentMeteredUploadKib.coerceAtLeast(16), 16..256, " KB/s", stringResource(Res.string.settings_torrent_metered_upload_desc)) { v ->
        update { it.copy(torrentMeteredUploadKib = v) }
    }
}

@Composable
private fun ConnectionSection(vm: MainViewModel, s: Settings, update: Update) {
    SliderRow(stringResource(Res.string.settings_default_connections), s.defaultConnections, 1..32, description = stringResource(Res.string.settings_connections_desc)) { v ->
        update { it.copy(defaultConnections = v) }
    }
    ToggleRow(stringResource(Res.string.settings_http2), s.useHttp2, stringResource(Res.string.settings_http2_desc)) { v ->
        update { it.copy(useHttp2 = v) }
    }
    UserAgentRows(s, update)
    Label(stringResource(Res.string.settings_bittorrent))
    ToggleRow(stringResource(Res.string.settings_torrent_incoming), s.torrentIncoming, stringResource(Res.string.settings_torrent_incoming_desc)) { v ->
        update { it.copy(torrentIncoming = v) }
    }
    TorrentPortRows(vm.controller, s, update)
    SliderRow(stringResource(Res.string.settings_torrent_peers), s.torrentMaxPeersPerTorrent, 10..500) { v ->
        update { it.copy(torrentMaxPeersPerTorrent = v) }
    }
}

@Composable
private fun TorrentsSection(s: Settings, update: Update) {
    ToggleRow(stringResource(Res.string.settings_torrent_enabled), s.torrentEnabled, stringResource(Res.string.settings_torrent_enabled_desc)) { v ->
        update { it.copy(torrentEnabled = v) }
    }
    ToggleRow(stringResource(Res.string.settings_torrent_start_now), s.torrentStartNow) { v ->
        update { it.copy(torrentStartNow = v) }
    }
    Column {
        Label(stringResource(Res.string.settings_torrent_layout))
        ChoiceRow(stringResource(Res.string.torrent_layout_original), "", s.torrentContentLayout == ContentLayout.ORIGINAL) {
            update { it.copy(torrentContentLayout = ContentLayout.ORIGINAL) }
        }
        ChoiceRow(stringResource(Res.string.torrent_layout_subfolder), "", s.torrentContentLayout == ContentLayout.SUBFOLDER) {
            update { it.copy(torrentContentLayout = ContentLayout.SUBFOLDER) }
        }
        ChoiceRow(stringResource(Res.string.torrent_layout_none), "", s.torrentContentLayout == ContentLayout.NO_SUBFOLDER) {
            update { it.copy(torrentContentLayout = ContentLayout.NO_SUBFOLDER) }
        }
    }
    TorrentExcludedRow(s, update)
    TorrentFolderRows(s, update)
    ToggleRow(stringResource(Res.string.settings_torrent_part), s.torrentPartExtension, stringResource(Res.string.settings_torrent_part_desc)) { v ->
        update { it.copy(torrentPartExtension = v) }
    }
    ToggleRow(stringResource(Res.string.settings_torrent_preallocate), s.torrentPreallocate, stringResource(Res.string.settings_torrent_preallocate_desc)) { v ->
        update { it.copy(torrentPreallocate = v) }
    }
    SliderRow(stringResource(Res.string.settings_torrent_max), s.torrentMaxDownloads, 1..10) { v ->
        update { it.copy(torrentMaxDownloads = v) }
    }
    SliderRow(stringResource(Res.string.settings_torrent_checking), s.torrentMaxChecking, 1..4) { v ->
        update { it.copy(torrentMaxChecking = v) }
    }
    ToggleRow(stringResource(Res.string.settings_torrent_recheck), s.torrentRecheckOnFinish) { v ->
        update { it.copy(torrentRecheckOnFinish = v) }
    }
    ToggleRow(stringResource(Res.string.settings_torrent_links_as_files), s.torrentLinksAsFiles, stringResource(Res.string.settings_torrent_links_as_files_desc)) { v ->
        update { it.copy(torrentLinksAsFiles = v) }
    }
    TorrentSharing(s, update)
    ToggleRow(stringResource(Res.string.settings_torrent_notify_added), s.torrentNotifyAdded) { v ->
        update { it.copy(torrentNotifyAdded = v) }
    }
    ToggleRow(stringResource(Res.string.settings_torrent_notify_seed_done), s.torrentNotifySeedDone) { v ->
        update { it.copy(torrentNotifySeedDone = v) }
    }
    ToggleRow(stringResource(Res.string.settings_torrent_notify_errors), s.torrentNotifyErrors, stringResource(Res.string.settings_torrent_notify_errors_desc)) { v ->
        update { it.copy(torrentNotifyErrors = v) }
    }
    Column {
        Label(stringResource(Res.string.settings_torrent_session))
        ChoiceRow(stringResource(Res.string.settings_torrent_session_opened), "", s.torrentSessionFrom == SessionFrom.OPENED) {
            update { it.copy(torrentSessionFrom = SessionFrom.OPENED) }
        }
        ChoiceRow(
            stringResource(Res.string.settings_torrent_session_started), stringResource(Res.string.settings_torrent_session_started_desc),
            s.torrentSessionFrom == SessionFrom.STARTED,
        ) { update { it.copy(torrentSessionFrom = SessionFrom.STARTED) } }
    }
    ToggleRow(stringResource(Res.string.settings_torrent_countries), s.torrentPeerCountries, stringResource(Res.string.settings_torrent_countries_desc)) { v ->
        update { it.copy(torrentPeerCountries = v) }
    }
}

@Composable
private fun TorrentSharing(s: Settings, update: Update) {
    val limits = s.torrentShareLimits
    val change = { f: (ShareLimits) -> ShareLimits -> update { it.copy(torrentShareLimits = f(it.torrentShareLimits)) } }
    Column {
        Label(stringResource(Res.string.settings_torrent_share_after))
        ChoiceRow(stringResource(Res.string.torrent_share_after_ask), "", s.torrentShareAfter == ShareAfter.ASK) {
            update { it.copy(torrentShareAfter = ShareAfter.ASK) }
        }
        ChoiceRow(stringResource(Res.string.torrent_share_after_always), "", s.torrentShareAfter == ShareAfter.ALWAYS) {
            update { it.copy(torrentShareAfter = ShareAfter.ALWAYS) }
        }
        ChoiceRow(stringResource(Res.string.torrent_share_after_never), "", s.torrentShareAfter == ShareAfter.NEVER) {
            update { it.copy(torrentShareAfter = ShareAfter.NEVER) }
        }
    }
    SliderRow(
        stringResource(Res.string.settings_torrent_share_ratio), limits.ratioPercent ?: 0, 0..500, description = stringResource(Res.string.settings_torrent_zero_none), percent = true,
    ) { v -> change { it.copy(ratioPercent = v.takeIf { n -> n > 0 }) } }
    SliderRow(
        stringResource(Res.string.settings_torrent_share_hours), (limits.seedingMinutes ?: 0) / 60, 0..168, "",
        stringResource(Res.string.settings_torrent_zero_none),
    ) { v -> change { it.copy(seedingMinutes = (v * 60).takeIf { n -> n > 0 }) } }
    SliderRow(
        stringResource(Res.string.settings_torrent_share_idle_hours), (limits.inactiveMinutes ?: 0) / 60, 0..72, "",
        stringResource(Res.string.settings_torrent_zero_none),
    ) { v -> change { it.copy(inactiveMinutes = (v * 60).takeIf { n -> n > 0 }) } }
    ToggleRow(stringResource(Res.string.settings_torrent_share_all), limits.matchAll) { v -> change { it.copy(matchAll = v) } }
    Column {
        Label(stringResource(Res.string.settings_torrent_share_then))
        ChoiceRow(stringResource(Res.string.torrent_share_then_stop), "", limits.action == LimitAction.STOP_SEEDING) {
            change { it.copy(action = LimitAction.STOP_SEEDING) }
        }
        ChoiceRow(stringResource(Res.string.torrent_share_then_remove), "", limits.action == LimitAction.REMOVE) {
            change { it.copy(action = LimitAction.REMOVE) }
        }
        ChoiceRow(stringResource(Res.string.torrent_share_then_remove_files), "", limits.action == LimitAction.REMOVE_WITH_FILES) {
            change { it.copy(action = LimitAction.REMOVE_WITH_FILES) }
        }
    }
    ToggleRow(stringResource(Res.string.settings_torrent_share_background), s.torrentSeedInBackground, stringResource(Res.string.settings_torrent_share_background_desc)) { v ->
        update { it.copy(torrentSeedInBackground = v) }
    }
}

@Composable
private fun BitTorrentSection(s: Settings, update: Update) {
    ToggleRow(stringResource(Res.string.settings_torrent_dht), s.torrentDht, stringResource(Res.string.settings_torrent_dht_desc), !s.torrentAnonymous) { v ->
        update { it.copy(torrentDht = v) }
    }
    ToggleRow(stringResource(Res.string.settings_torrent_lsd), s.torrentLsd, stringResource(Res.string.settings_torrent_lsd_desc), !s.torrentAnonymous) { v ->
        update { it.copy(torrentLsd = v) }
    }
    ToggleRow(stringResource(Res.string.settings_torrent_lan), s.torrentLanPeers) { v ->
        update { it.copy(torrentLanPeers = v) }
    }
    ToggleRow(stringResource(Res.string.settings_torrent_direct), s.torrentAllowDirect, stringResource(Res.string.settings_torrent_direct_desc)) { v ->
        update { it.copy(torrentAllowDirect = v) }
    }
    ToggleRow(stringResource(Res.string.settings_torrent_idle_stop), s.torrentStopEngineIdle) { v ->
        update { it.copy(torrentStopEngineIdle = v) }
    }
    ToggleRow(stringResource(Res.string.settings_torrent_ipv4), s.torrentIpv4Only) { v ->
        update { it.copy(torrentIpv4Only = v) }
    }
    Column {
        Label(stringResource(Res.string.settings_torrent_protocol))
        ChoiceRow("TCP", "", s.torrentProtocol == PeerProtocol.TCP) { update { it.copy(torrentProtocol = PeerProtocol.TCP) } }
        ChoiceRow("TCP + µTP", "", s.torrentProtocol == PeerProtocol.TCP_AND_UTP) {
            update { it.copy(torrentProtocol = PeerProtocol.TCP_AND_UTP) }
        }
    }
    Column {
        Label(stringResource(Res.string.settings_torrent_encryption))
        for ((choice, title, about) in listOf(
            Triple(TorrentEncryption.PREFER, Res.string.settings_torrent_encryption_prefer, Res.string.settings_torrent_encryption_prefer_desc),
            Triple(TorrentEncryption.REQUIRE, Res.string.settings_torrent_encryption_require, Res.string.settings_torrent_encryption_require_desc),
            Triple(TorrentEncryption.OFF, Res.string.settings_torrent_encryption_off, Res.string.settings_torrent_encryption_off_desc),
        )) {
            ChoiceRow(stringResource(title), stringResource(about), s.torrentEncryption == choice) { update { it.copy(torrentEncryption = choice) } }
        }
    }
    ToggleRow(stringResource(Res.string.settings_torrent_sequential), s.torrentSequential, stringResource(Res.string.settings_torrent_sequential_desc)) { v ->
        update { it.copy(torrentSequential = v) }
    }
    if (s.torrentSequential) {
        ToggleRow(stringResource(Res.string.settings_torrent_first_last), s.torrentFirstLast, stringResource(Res.string.settings_torrent_first_last_desc)) { v ->
            update { it.copy(torrentFirstLast = v) }
        }
    }
    TorrentTraffic(s, update)
}

@Composable
private fun TorrentTraffic(s: Settings, update: Update) {
    val none = stringResource(Res.string.settings_torrent_zero_none)
    SliderRow(stringResource(Res.string.settings_torrent_max_seeds), s.torrentMaxSeeds, 0..50, "", none) { v ->
        update { it.copy(torrentMaxSeeds = v) }
    }
    SliderRow(stringResource(Res.string.settings_torrent_max_active), s.torrentMaxActive, 0..50, "", none) { v ->
        update { it.copy(torrentMaxActive = v) }
    }
    ToggleRow(stringResource(Res.string.settings_torrent_ignore_slow), s.torrentIgnoreSlow, stringResource(Res.string.settings_torrent_ignore_slow_desc)) { v ->
        update { it.copy(torrentIgnoreSlow = v) }
    }
    if (s.torrentIgnoreSlow) {
        SliderRow(stringResource(Res.string.settings_torrent_slow_down), s.torrentSlowDownKib, 1..100, " KB/s") { v ->
            update { it.copy(torrentSlowDownKib = v) }
        }
        SliderRow(stringResource(Res.string.settings_torrent_slow_up), s.torrentSlowUpKib, 1..100, " KB/s") { v ->
            update { it.copy(torrentSlowUpKib = v) }
        }
        SliderRow(stringResource(Res.string.settings_torrent_slow_secs), s.torrentSlowSecs, 10..600) { v ->
            update { it.copy(torrentSlowSecs = v) }
        }
    }
    SliderRow(stringResource(Res.string.settings_torrent_download_limit), (s.torrentDownloadLimit / 1024).toInt(), 0..20_480, " KB/s", none) { v ->
        update { it.copy(torrentDownloadLimit = v * 1024L) }
    }
    ToggleRow(
        stringResource(Res.string.settings_torrent_upload_auto), s.torrentUploadLimit == null,
        stringResource(Res.string.settings_torrent_upload_auto_desc),
    ) { v -> update { it.copy(torrentUploadLimit = if (v) null else 0) } }
    s.torrentUploadLimit?.let { limit ->
        SliderRow(stringResource(Res.string.settings_torrent_upload_limit), (limit / 1024).toInt(), 0..20_480, " KB/s", none) { v ->
            update { it.copy(torrentUploadLimit = v * 1024L) }
        }
    }
    Column {
        Label(stringResource(Res.string.settings_torrent_proxy))
        ChoiceRow(stringResource(Res.string.torrent_proxy_if_socks), "", s.torrentProxy == TorrentProxy.IF_SOCKS) {
            update { it.copy(torrentProxy = TorrentProxy.IF_SOCKS) }
        }
        ChoiceRow(stringResource(Res.string.torrent_proxy_required), stringResource(Res.string.torrent_proxy_http_note), s.torrentProxy == TorrentProxy.REQUIRED) {
            update { it.copy(torrentProxy = TorrentProxy.REQUIRED) }
        }
        ChoiceRow(stringResource(Res.string.torrent_proxy_trackers), stringResource(Res.string.torrent_proxy_real_ip), s.torrentProxy == TorrentProxy.TRACKERS_ONLY) {
            update { it.copy(torrentProxy = TorrentProxy.TRACKERS_ONLY) }
        }
        ChoiceRow(stringResource(Res.string.torrent_proxy_never), stringResource(Res.string.torrent_proxy_real_ip), s.torrentProxy == TorrentProxy.NEVER) {
            update { it.copy(torrentProxy = TorrentProxy.NEVER) }
        }
    }
    ToggleRow(stringResource(Res.string.settings_torrent_validate_https), s.torrentValidateHttps) { v ->
        update { it.copy(torrentValidateHttps = v) }
    }
}

@Composable
private fun ProxySection(s: Settings, update: Update) {
    val modes = listOf(
        Triple(ProxyMode.SYSTEM, Res.string.settings_proxy_system, Res.string.settings_proxy_system_desc),
        Triple(ProxyMode.DIRECT, Res.string.settings_proxy_none, Res.string.settings_proxy_none_desc),
        Triple(ProxyMode.MANUAL, Res.string.settings_proxy_manual, Res.string.settings_proxy_manual_desc),
    )
    val current = if (modes.any { it.first == s.proxyMode }) s.proxyMode else ProxyMode.SYSTEM
    for ((mode, title, desc) in modes) {
        ChoiceRow(stringResource(title), stringResource(desc), current == mode) { update { it.copy(proxyMode = mode) } }
        if (mode == ProxyMode.MANUAL && current == ProxyMode.MANUAL) ManualProxyFields(s, update)
    }
}

private val PROXY_KINDS = listOf("http" to "HTTP", "https" to "HTTPS", "socks4" to "SOCKS4", "socks5" to "SOCKS5")

@Composable
private fun ManualProxyFields(s: Settings, update: Update) {
    var parts by remember { mutableStateOf(proxyParts(s.proxyUrl)) }
    fun change(next: FfiProxyParts) {
        parts = next
        update { it.copy(proxyUrl = proxyAddress(next)) }
    }
    Column(Modifier.padding(start = 48.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Label(stringResource(Res.string.settings_proxy_type))
        Segmented(PROXY_KINDS.map { it.first }, parts.kind, { k -> PROXY_KINDS.first { it.first == k }.second }) { k -> change(parts.copy(kind = k)) }
        OutlinedTextField(
            parts.host, { change(parts.copy(host = it.trim())) },
            label = { Text(stringResource(Res.string.settings_proxy_host)) },
            placeholder = { Text("proxy.example.com") },
            singleLine = true, modifier = Modifier.fillMaxWidth(),
        )
        OutlinedTextField(
            parts.port, { change(parts.copy(port = it.filter(Char::isDigit).take(5))) },
            label = { Text(stringResource(Res.string.settings_proxy_port)) },
            placeholder = { Text(if (parts.kind.startsWith("socks")) "1080" else "8080") },
            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
            singleLine = true, modifier = Modifier.fillMaxWidth(),
        )
        OutlinedTextField(
            parts.user, { change(parts.copy(user = it)) },
            label = { Text(stringResource(Res.string.settings_proxy_user)) },
            supportingText = { Text(stringResource(Res.string.settings_proxy_user_hint)) },
            singleLine = true, modifier = Modifier.fillMaxWidth(),
        )
        OutlinedTextField(
            parts.password, { change(parts.copy(password = it)) },
            label = { Text(stringResource(Res.string.settings_proxy_password)) },
            enabled = parts.user.isNotEmpty(),
            visualTransformation = PasswordVisualTransformation(),
            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
            singleLine = true, modifier = Modifier.fillMaxWidth(),
        )
        if (parts.kind.startsWith("socks")) {
            ToggleRow(stringResource(Res.string.proxy_remote_dns), s.proxyRemoteDns, stringResource(Res.string.proxy_remote_dns_desc)) { v ->
                update { it.copy(proxyRemoteDns = v) }
            }
        }
        Text(stringResource(Res.string.proxy_use_for), Modifier.settingAnchor(stringResource(Res.string.proxy_use_for)), style = MaterialTheme.typography.bodyLarge)
        ToggleRow(stringResource(Res.string.proxy_http_addresses), s.proxyHttp) { v -> update { it.copy(proxyHttp = v) } }
        ToggleRow(stringResource(Res.string.proxy_https_addresses), s.proxyHttps) { v -> update { it.copy(proxyHttps = v) } }
    }
}

@Composable
private fun ConnectionTestRow(vm: MainViewModel) {
    val scope = rememberCoroutineScope()
    var testing by remember { mutableStateOf(false) }
    var result by remember { mutableStateOf<Result<Long>?>(null) }
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        FilledTonalButton(enabled = !testing, onClick = {
            testing = true
            result = null
            scope.launch {
                result = vm.testConnection()
                testing = false
            }
        }) { Text(stringResource(Res.string.connection_test)) }
        if (testing) CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp)
        result?.let { r ->
            Text(
                r.fold(
                    onSuccess = { stringResource(Res.string.connection_test_ok, it) },
                    onFailure = { stringResource(Res.string.connection_test_failed, it.message.orEmpty()) },
                ),
                style = MaterialTheme.typography.bodyMedium,
                color = if (r.isSuccess) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.error,
            )
        }
    }
}

private val DNS_PROVIDER_NAMES = listOf("Cloudflare (1.1.1.1)", "Google (8.8.8.8)", "Quad9 (9.9.9.9)", "AdGuard DNS", "NextDNS")

@Composable
private fun DnsSection(s: Settings, update: Update) {
    Label(stringResource(Res.string.dns_when))
    for (mode in DnsMode.entries) {
        val (title, desc) = when (mode) {
            DnsMode.FALLBACK -> Res.string.settings_dns_fallback to Res.string.settings_dns_fallback_desc
            DnsMode.DOH -> Res.string.settings_dns_doh to Res.string.settings_dns_doh_desc
            DnsMode.SYSTEM -> Res.string.settings_dns_system to Res.string.settings_dns_system_desc
        }
        ChoiceRow(stringResource(title), stringResource(desc), s.dnsMode == mode) { update { it.copy(dnsMode = mode) } }
        if (mode == DnsMode.DOH && s.dnsMode == DnsMode.DOH) {
            Box(Modifier.padding(start = 48.dp)) {
                ToggleRow(stringResource(Res.string.dns_fallback), s.dnsFallback, stringResource(Res.string.dns_fallback_desc)) { v ->
                    update { it.copy(dnsFallback = v) }
                }
            }
        }
    }
    if (s.dnsMode == DnsMode.SYSTEM) return
    Label(stringResource(Res.string.dns_server))
    Text(stringResource(Res.string.dns_provider), Modifier.settingAnchor(stringResource(Res.string.dns_provider)), style = MaterialTheme.typography.bodyLarge)
    for (provider in DnsProvider.entries) {
        val name = DNS_PROVIDER_NAMES.getOrNull(provider.ordinal) ?: stringResource(Res.string.dns_custom)
        Row(
            verticalAlignment = Alignment.CenterVertically,
            modifier = Modifier.fillMaxWidth().clip(MaterialTheme.shapes.small).clickable { update { it.copy(dnsProvider = provider) } }.padding(vertical = 2.dp),
        ) {
            RadioButton(selected = s.dnsProvider == provider, onClick = null, modifier = Modifier.padding(horizontal = 12.dp))
            Text(name, style = MaterialTheme.typography.bodyLarge)
        }
    }
    Text(stringResource(Res.string.dns_protocol), Modifier.settingAnchor(stringResource(Res.string.dns_protocol)), style = MaterialTheme.typography.bodyLarge)
    Segmented(DnsProtocol.entries, s.dnsProtocol, {
        stringResource(
            when (it) {
                DnsProtocol.HTTPS -> Res.string.dns_https
                DnsProtocol.TLS -> Res.string.dns_tls
                DnsProtocol.PLAIN -> Res.string.dns_plain
            },
        )
    }) { p -> update { it.copy(dnsProtocol = p) } }
    Text(
        stringResource(
            when (s.dnsProtocol) {
                DnsProtocol.HTTPS -> Res.string.dns_https_desc
                DnsProtocol.TLS -> Res.string.dns_tls_desc
                DnsProtocol.PLAIN -> Res.string.dns_plain_desc
            },
        ),
        style = MaterialTheme.typography.bodySmall,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
    )
    if (s.dnsProvider == DnsProvider.NEXTDNS) {
        DnsField(s.dnsNextdnsId, Res.string.dns_nextdns_id, Res.string.dns_nextdns_id_hint, "abc123") { v -> update { it.copy(dnsNextdnsId = v.trim()) } }
    }
    if (s.dnsProvider == DnsProvider.CUSTOM) {
        if (s.dnsProtocol == DnsProtocol.HTTPS) {
            DnsField(s.dnsDohUrl, Res.string.dns_doh_url, null, "https://dns.example.com/dns-query") { v -> update { it.copy(dnsDohUrl = v.trim()) } }
        } else {
            DnsField(s.dnsServers, Res.string.dns_servers, Res.string.dns_servers_hint, "192.168.1.1") { v -> update { it.copy(dnsServers = v) } }
        }
        if (s.dnsProtocol == DnsProtocol.TLS) {
            DnsField(s.dnsTlsName, Res.string.dns_tls_name, Res.string.dns_tls_name_hint, "dns.example.com") { v -> update { it.copy(dnsTlsName = v.trim()) } }
        }
    }
}

@Composable
private fun DnsField(value: String, label: StringResource, hint: StringResource?, placeholder: String, onChange: (String) -> Unit) {
    var text by remember { mutableStateOf(value) }
    OutlinedTextField(
        value = text,
        onValueChange = { v ->
            text = v
            onChange(v)
        },
        label = { Text(stringResource(label)) },
        placeholder = { Text(placeholder) },
        supportingText = hint?.let { { Text(stringResource(it)) } },
        singleLine = true,
        modifier = Modifier.fillMaxWidth(),
    )
}

@Composable
private fun UserAgentRows(s: Settings, update: Update) {
    /** Index of the identity being edited; -1 for a new one. */
    var editing by remember { mutableStateOf<Int?>(null) }
    Column {
        Label(stringResource(Res.string.settings_user_agents))
        Text(
            stringResource(Res.string.settings_user_agents_desc),
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        AgentRow(stringResource(Res.string.settings_ua_auto), Http.platformUserAgent, s.defaultUserAgent == null) {
            update { it.copy(defaultUserAgent = null) }
        }
        s.userAgents.forEachIndexed { i, agent ->
            AgentRow(
                agent.name, agent.value, s.defaultUserAgent == agent.name,
                onEdit = { editing = i },
                onDelete = {
                    update {
                        it.copy(
                            userAgents = it.userAgents.filterIndexed { j, _ -> j != i },
                            defaultUserAgent = it.defaultUserAgent.takeIf { name -> name != agent.name },
                        )
                    }
                },
            ) { update { it.copy(defaultUserAgent = agent.name) } }
        }
        TextButton(onClick = { editing = -1 }) {
            Icon(Icons.Default.Add, null, Modifier.padding(end = 8.dp))
            Text(stringResource(Res.string.settings_ua_add))
        }
    }
    editing?.let { i ->
        val current = s.userAgents.getOrNull(i)
        AgentDialog(current, taken = s.userAgents.filter { it != current }.map { it.name }, onDismiss = { editing = null }) { saved ->
            editing = null
            update {
                val list = it.userAgents.toMutableList()
                if (current != null) list[i] = saved else list += saved
                it.copy(
                    userAgents = list,
                    defaultUserAgent = if (current != null && it.defaultUserAgent == current.name) saved.name else it.defaultUserAgent,
                )
            }
        }
    }
}

@Composable
private fun AgentRow(
    name: String,
    value: String,
    selected: Boolean,
    onEdit: (() -> Unit)? = null,
    onDelete: (() -> Unit)? = null,
    onSelect: () -> Unit,
) {
    Row(
        verticalAlignment = Alignment.CenterVertically,
        modifier = Modifier.fillMaxWidth().clip(MaterialTheme.shapes.small).clickable(onClick = onSelect).padding(vertical = 4.dp),
    ) {
        RadioButton(selected = selected, onClick = null, modifier = Modifier.padding(horizontal = 12.dp))
        Column(Modifier.weight(1f)) {
            Text(name, style = MaterialTheme.typography.bodyLarge)
            Text(
                value, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
                maxLines = 2, overflow = TextOverflow.Ellipsis,
            )
        }
        onEdit?.let { IconButton(onClick = it) { Icon(Icons.Outlined.Edit, stringResource(Res.string.settings_ua_edit)) } }
        onDelete?.let { IconButton(onClick = it) { Icon(Icons.Outlined.Delete, stringResource(Res.string.action_delete)) } }
    }
}

@Composable
private fun AgentDialog(initial: UserAgentPreset?, taken: List<String>, onDismiss: () -> Unit, onSave: (UserAgentPreset) -> Unit) {
    // Identities are stored line by line, so tabs and line breaks aren't accepted.
    fun clean(text: String) = text.replace(Regex("[\\t\\r\\n]+"), " ")
    var name by remember { mutableStateOf(initial?.name.orEmpty()) }
    var value by remember { mutableStateOf(initial?.value.orEmpty()) }
    val nameTaken = name.trim() in taken
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(if (initial == null) Res.string.settings_ua_add else Res.string.settings_ua_edit)) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                OutlinedTextField(
                    name, { name = clean(it) }, label = { Text(stringResource(Res.string.settings_ua_name)) }, singleLine = true,
                    isError = nameTaken,
                    supportingText = if (nameTaken) ({ Text(stringResource(Res.string.settings_ua_name_taken)) }) else null,
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value, { value = clean(it) }, label = { Text("User-Agent") }, minLines = 2, maxLines = 4,
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        },
        confirmButton = {
            TextButton(
                enabled = name.isNotBlank() && value.isNotBlank() && !nameTaken,
                onClick = { onSave(UserAgentPreset(name.trim(), value.trim())) },
            ) { Text(stringResource(Res.string.action_ok)) }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text(stringResource(Res.string.action_cancel)) } },
    )
}

@Composable
private fun DevicesSection(vm: MainViewModel, s: Settings) {
    val platform = LocalPlatformUi.current
    if (!platform.linkReceiverSupported) return
    val controller = vm.controller
    val scope = rememberCoroutineScope()
    val devices by controller.devices.collectAsState()
    val findable by controller.findable.collectAsState()
    var adding by rememberSaveable { mutableStateOf(false) }
    var name by rememberSaveable { mutableStateOf(controller.deviceName()) }
    val saveName = { scope.launch { name = controller.setDeviceName(name) } }
    FindableWhileShown(controller, platform.releasedVersion)

    Text(stringResource(Res.string.devices_desc), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
    OutlinedTextField(
        name, { name = it }, label = { Text(stringResource(Res.string.device_name)) }, singleLine = true,
        keyboardOptions = KeyboardOptions(imeAction = ImeAction.Done),
        keyboardActions = KeyboardActions(onDone = { saveName() }),
        trailingIcon = if (name != controller.deviceName()) ({
            IconButton(onClick = { saveName() }) { Icon(Icons.Default.Check, stringResource(Res.string.action_ok)) }
        }) else null,
        modifier = Modifier.fillMaxWidth().settingAnchor(stringResource(Res.string.device_name)),
    )
    devices.forEach { DeviceRow(controller, it) }
    FilledTonalButton(onClick = { adding = true }, modifier = Modifier.settingAnchor(stringResource(Res.string.device_add))) {
        Icon(Icons.Default.Add, null, Modifier.padding(end = 8.dp))
        Text(stringResource(Res.string.device_add))
    }
    Text(
        stringResource(if (findable) Res.string.device_findable else Res.string.device_not_findable),
        style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
    )
    if (!findable) TextButton(onClick = { controller.setFindable(true, platform.releasedVersion) }) {
        Text(stringResource(Res.string.device_be_findable))
    }
    if (devices.isNotEmpty() && platform.hasSystemPermissions) {
        platform.systemPermissions(rememberResumeTick())
            .firstOrNull { it.title == Res.string.perm_battery && !it.granted }?.let { PermissionRow(it) }
    }
    PairingDialogs(controller, s, adding, onAdding = { adding = it })
}

@Composable
private fun LinkReceiverRows(s: Settings, update: Update) {
    val platform = LocalPlatformUi.current
    if (!platform.linkReceiverSupported) return
    ToggleRow(stringResource(Res.string.settings_receive_links), s.receiveLinks, stringResource(Res.string.settings_receive_links_desc)) { v ->
        update { it.copy(receiveLinks = v) }
    }
    if (!s.receiveLinks) return
    ToggleRow(stringResource(Res.string.settings_accept_requests), s.acceptRequests, stringResource(Res.string.settings_accept_requests_desc)) { v ->
        update { it.copy(acceptRequests = v) }
    }
    ToggleRow(stringResource(Res.string.settings_accept_files), s.acceptFiles, stringResource(Res.string.settings_accept_files_desc)) { v ->
        update { it.copy(acceptFiles = v) }
    }
    val scope = rememberCoroutineScope()
    var code by remember { mutableStateOf(platform.linkReceiverCode()) }
    var address by remember { mutableStateOf(platform.linkReceiverAddress()) }
    // The address updates when the service starts and when the network changes.
    LaunchedEffect(Unit) {
        while (true) {
            address = platform.linkReceiverAddress()
            delay(2_000)
        }
    }
    NavRow(
        stringResource(Res.string.link_pairing),
        address?.let { stringResource(Res.string.link_pairing_value, it, code) } ?: stringResource(Res.string.link_pairing_no_network, code),
    ) {
        platform.copy(listOfNotNull(address, code).joinToString(" "))
    }
    NavRow(stringResource(Res.string.link_code_renew), stringResource(Res.string.link_code_renew_desc)) {
        scope.launch { code = platform.renewLinkReceiverCode() }
    }
}

/** For files sent from here too, so they are there while requests aren't received. */
@Composable
private fun LocalTransferRows(s: Settings, update: Update) {
    if (!LocalPlatformUi.current.linkReceiverSupported) return
    Label(stringResource(Res.string.settings_local_files))
    LimitField(Res.string.settings_local_send_limit, Res.string.settings_local_send_limit_desc, s.localSendLimit) { v ->
        update { it.copy(localSendLimit = v) }
    }
    LimitField(Res.string.settings_local_receive_limit, Res.string.settings_local_receive_limit_desc, s.localReceiveLimit) { v ->
        update { it.copy(localReceiveLimit = v) }
    }
    ToggleRow(stringResource(Res.string.settings_local_hotspot), s.localOverHotspot, stringResource(Res.string.settings_local_hotspot_desc)) { v ->
        update { it.copy(localOverHotspot = v) }
    }
}

@Composable
private fun FilesSection(vm: MainViewModel, s: Settings) {
    val platform = LocalPlatformUi.current
    var chooseLocation by remember { mutableStateOf(false) }
    NavRow(
        stringResource(Res.string.settings_location),
        platform.describeLocation(s.storageKind, platform.resolveDirRef(s.storageKind, s.storageDir, s.hideDefaultFolder)),
    ) { chooseLocation = true }
    ToggleRow(stringResource(Res.string.settings_hide_default), s.hideDefaultFolder, stringResource(Res.string.settings_hide_default_desc)) { v ->
        vm.updateSettings { it.copy(hideDefaultFolder = v) }
    }
    ToggleRow(stringResource(Res.string.settings_category_dirs), s.categorySubfolders, stringResource(Res.string.settings_category_dirs_desc)) { v ->
        vm.updateSettings { it.copy(categorySubfolders = v) }
    }
    ToggleRow(stringResource(Res.string.settings_own_dirs), s.ownFolders, stringResource(Res.string.settings_own_dirs_desc)) { v ->
        vm.updateSettings { it.copy(ownFolders = v) }
    }
    Label(stringResource(Res.string.settings_conflict))
    Segmented(
        options = ConflictPolicy.entries,
        selected = s.conflictPolicy,
        label = { stringResource(if (it == ConflictPolicy.RENAME) Res.string.conflict_rename else Res.string.conflict_overwrite) },
        onSelect = { p -> vm.updateSettings { it.copy(conflictPolicy = p) } },
    )
    ToggleRow(stringResource(Res.string.settings_preallocate), s.preallocate, stringResource(Res.string.settings_preallocate_desc)) { v ->
        vm.updateSettings { it.copy(preallocate = v) }
    }
    if (chooseLocation) {
        platform.LocationChooser(
            hideDefault = s.hideDefaultFolder,
            onChosen = { kind, ref ->
                vm.updateSettings { it.copy(storageKind = kind, storageDir = if (kind == StorageKind.PATH || kind == StorageKind.SAF) ref else null) }
                chooseLocation = false
            },
            onDismiss = { chooseLocation = false },
        )
    }
}

@Composable
private fun BackupRows(vm: MainViewModel) {
    val platform = LocalPlatformUi.current
    val scope = rememberCoroutineScope()
    val (saveBackup, openBackup) = platform.rememberBackupFiles(
        text = { vm.exportBackup() },
        onSaved = { ok -> scope.launch { platform.toast(getString(if (ok) Res.string.backup_saved else Res.string.backup_failed)) } },
        onRead = { text ->
            scope.launch {
                vm.importBackup(text)
                    .onSuccess { n -> platform.toast(getString(Res.string.backup_restored, n)) }
                    .onFailure { e -> platform.toast(e.message ?: getString(Res.string.backup_failed)) }
            }
        },
    )
    Label(stringResource(Res.string.backup_title))
    Text(stringResource(Res.string.backup_desc), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        OutlinedButton(onClick = saveBackup) { Text(stringResource(Res.string.backup_export)) }
        OutlinedButton(onClick = openBackup) { Text(stringResource(Res.string.backup_import)) }
    }
}

@Composable
private fun NotificationsSection(s: Settings, update: Update) {
    val tick = rememberResumeTick()
    ToggleRow(stringResource(Res.string.settings_notify_each), s.notifyPerDownload, stringResource(Res.string.settings_notify_each_desc)) { v ->
        update { it.copy(notifyPerDownload = v) }
    }
    LocalPlatformUi.current.notificationPermission(tick)?.let { PermissionRow(it) }
}

/** Why a queue name can't be used, as the core checks it: 0 none, 1 taken, 2 the main queue's name, 3 too long. */
private fun queueNameProblem(name: String, queues: List<DownloadQueue>, except: Int?): Int {
    val n = name.trim()
    return when {
        n.codePointCount(0, n.length) > 40 -> 3
        n.lowercase() == "main queue" || n.lowercase() == "ana kuyruk" -> 2
        n.isNotEmpty() && queues.withIndex().any { (i, q) -> i != except && q.name.lowercase() == n.lowercase() } -> 1
        else -> 0
    }
}

@Composable
private fun QueuesSection(vm: MainViewModel, s: Settings, onOpenDownloads: () -> Unit) {
    val all by vm.all.collectAsState()
    /** Index of the queue being edited; -1 for a new one. */
    var editing by remember { mutableStateOf<Int?>(null) }
    var deleting by remember { mutableStateOf<Pair<String, Int>?>(null) }
    fun change(i: Int, f: (DownloadQueue) -> DownloadQueue) =
        vm.updateSettings { st -> st.copy(queues = st.queues.mapIndexed { j, x -> if (j == i) f(x) else x }) }
    Text(stringResource(Res.string.queues_desc), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
    Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.fillMaxWidth().padding(vertical = 6.dp)) {
        Icon(Icons.Outlined.FormatListNumbered, null, Modifier.padding(horizontal = 12.dp), tint = MaterialTheme.colorScheme.primary)
        Column(Modifier.weight(1f)) {
            Text(stringResource(Res.string.add_queue_main), Modifier.settingAnchor(stringResource(Res.string.add_queue_main)), style = MaterialTheme.typography.bodyLarge)
            Text(
                stringResource(Res.string.queue_main_summary, s.maxConcurrent),
                style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        TextButton(onClick = onOpenDownloads) { Text(stringResource(Res.string.action_change)) }
    }
    HorizontalDivider()
    if (s.queues.isNotEmpty()) DefaultQueueRow(s, vm::updateSettings)
    if (s.queues.isEmpty()) {
        Text(stringResource(Res.string.queues_empty), color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
    s.queues.forEachIndexed { i, q ->
        val mine = all.filter { it.queue == q.name }
        val active = mine.count { it.status.isRunning }
        val waiting = mine.count { it.status.isPending }
        val parts = buildList {
            if (q.paused) add(stringResource(Res.string.queue_stopped))
            add(stringResource(Res.string.queue_at_a_time, q.maxConcurrent))
            if (active > 0) add(pluralStringResource(Res.plurals.queue_running, active, active))
            if (waiting > 0) add(pluralStringResource(Res.plurals.queue_waiting, waiting, waiting))
            if (active == 0 && waiting == 0) add(stringResource(Res.string.queue_empty))
        }
        Row(
            verticalAlignment = Alignment.CenterVertically,
            modifier = Modifier.fillMaxWidth().clip(MaterialTheme.shapes.small).clickable { editing = i }.padding(vertical = 6.dp),
        ) {
            Icon(
                Icons.AutoMirrored.Outlined.List, null, Modifier.padding(horizontal = 12.dp),
                tint = if (q.paused) MaterialTheme.colorScheme.onSurfaceVariant else MaterialTheme.colorScheme.primary,
            )
            Column(Modifier.weight(1f)) {
                Text(q.name, style = MaterialTheme.typography.bodyLarge, maxLines = 1, overflow = TextOverflow.Ellipsis)
                Text(parts.joinToString(" · "), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
            Switch(!q.paused, { on -> change(i) { it.copy(paused = !on) } })
            IconButton(onClick = {
                val unfinished = mine.count { it.status != DownloadStatus.COMPLETED }
                if (unfinished == 0) vm.deleteQueue(q.name) else deleting = q.name to unfinished
            }) {
                Icon(Icons.Outlined.Delete, stringResource(Res.string.action_delete))
            }
        }
    }
    TextButton(onClick = { editing = -1 }, modifier = Modifier.settingAnchor(stringResource(Res.string.queue_add))) {
        Icon(Icons.Default.Add, null, Modifier.padding(end = 8.dp))
        Text(stringResource(Res.string.queue_add))
    }
    editing?.let { i ->
        val current = s.queues.getOrNull(i)
        QueueDialog(current, s.queues, current?.let { i }, onDismiss = { editing = null }) { name, limit ->
            editing = null
            if (current == null) {
                vm.updateSettings { it.copy(queues = it.queues + DownloadQueue(name, limit)) }
            } else {
                if (name != current.name) {
                    vm.renameQueue(current.name, name, limit)
                } else {
                    vm.updateSettings { st -> st.copy(queues = st.queues.map { if (it.name == name) it.copy(maxConcurrent = limit) else it }) }
                }
            }
        }
    }
    deleting?.let { (name, count) ->
        AlertDialog(
            onDismissRequest = { deleting = null },
            title = { Text(stringResource(Res.string.queue_delete_confirm, name)) },
            text = { Text(pluralStringResource(Res.plurals.queue_delete_moves, count, count)) },
            confirmButton = {
                TextButton(onClick = {
                    deleting = null
                    vm.deleteQueue(name)
                }) { Text(stringResource(Res.string.action_delete)) }
            },
            dismissButton = { TextButton(onClick = { deleting = null }) { Text(stringResource(Res.string.action_cancel)) } },
        )
    }
}

@Composable
private fun DefaultQueueRow(s: Settings, update: Update) {
    var open by remember { mutableStateOf(false) }
    val current = s.defaultQueue?.takeIf { name -> s.queues.any { it.name == name } }
    val main = stringResource(Res.string.add_queue_main)
    Box {
        NavRow(stringResource(Res.string.queue_default), current ?: main) { open = true }
        DropdownMenu(open, { open = false }) {
            (listOf<String?>(null) + s.queues.map { it.name }).forEach { name ->
                DropdownMenuItem(
                    text = { Text(name ?: main) },
                    leadingIcon = { RadioButton(selected = name == current, onClick = null) },
                    onClick = {
                        open = false
                        update { it.copy(defaultQueue = name) }
                    },
                )
            }
        }
    }
    Text(stringResource(Res.string.queue_default_desc), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
}

@Composable
private fun QueueDialog(initial: DownloadQueue?, queues: List<DownloadQueue>, index: Int?, onDismiss: () -> Unit, onSave: (String, Int) -> Unit) {
    var name by remember { mutableStateOf(initial?.name.orEmpty()) }
    var limit by remember { mutableStateOf(initial?.maxConcurrent ?: 1) }
    val problem = queueNameProblem(name, queues, index)
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(if (initial == null) Res.string.queue_add else Res.string.queue_edit)) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedTextField(
                    name, { name = it }, label = { Text(stringResource(Res.string.queue_name)) }, singleLine = true,
                    isError = problem != 0,
                    supportingText = {
                        when (problem) {
                            1 -> Text(stringResource(Res.string.queue_name_taken))
                            2 -> Text(stringResource(Res.string.queue_name_reserved))
                            3 -> Text(stringResource(Res.string.queue_name_long))
                        }
                    },
                    modifier = Modifier.fillMaxWidth(),
                )
                SliderRow(stringResource(Res.string.queue_limit), limit, 1..10) { limit = it }
            }
        },
        confirmButton = {
            TextButton(enabled = name.isNotBlank() && problem == 0, onClick = { onSave(name.trim(), limit) }) {
                Text(stringResource(Res.string.action_ok))
            }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text(stringResource(Res.string.action_cancel)) } },
    )
}

@Composable
private fun SiteRulesSection(s: Settings, update: Update) {
    /** Index of the rule being edited; -1 for a new one. */
    var editing by remember { mutableStateOf<Int?>(null) }
    Text(
        stringResource(Res.string.site_rules_desc),
        style = MaterialTheme.typography.bodySmall,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
    )
    if (s.siteRules.isEmpty()) {
        Text(stringResource(Res.string.site_rules_empty), color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
    s.siteRules.forEachIndexed { i, rule ->
        Row(
            verticalAlignment = Alignment.CenterVertically,
            modifier = Modifier.fillMaxWidth().clip(MaterialTheme.shapes.small).clickable { editing = i }.padding(vertical = 6.dp),
        ) {
            Icon(
                Icons.Outlined.Public, null, Modifier.padding(horizontal = 12.dp),
                tint = if (rule.enabled) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Column(Modifier.weight(1f)) {
                Text(rule.site, style = MaterialTheme.typography.bodyLarge)
                Text(ruleSummary(rule), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
            Switch(rule.enabled, { on -> update { it.copy(siteRules = it.siteRules.mapIndexed { j, r -> if (j == i) r.copy(enabled = on) else r }) } })
            IconButton(onClick = { update { it.copy(siteRules = it.siteRules.filterIndexed { j, _ -> j != i }) } }) {
                Icon(Icons.Outlined.Delete, stringResource(Res.string.action_delete))
            }
        }
    }
    TextButton(onClick = { editing = -1 }, modifier = Modifier.settingAnchor(stringResource(Res.string.site_rule_add))) {
        Icon(Icons.Default.Add, null, Modifier.padding(end = 8.dp))
        Text(stringResource(Res.string.site_rule_add))
    }
    editing?.let { i ->
        val current = s.siteRules.getOrNull(i)
        SiteRuleDialog(current, taken = s.siteRules.filter { it != current }.map { it.site }, onDismiss = { editing = null }) { saved ->
            editing = null
            update {
                val list = it.siteRules.toMutableList()
                if (current != null && i < list.size) list[i] = saved.copy(enabled = current.enabled) else list += saved
                it.copy(siteRules = list)
            }
        }
    }
}

@Composable
private fun ruleSummary(rule: SiteRule): String {
    val parts = buildList {
        rule.connections?.let { add(pluralStringResource(Res.plurals.site_rule_connections, it, it)) }
        rule.speedLimit?.let { add(speedText(it)) }
        if (rule.userAgent != null) add("User-Agent")
        if (rule.referer != null) add("Referer")
        if (rule.folderRef != null) add(LocalPlatformUi.current.describeLocation(rule.folderKind ?: StorageKind.PATH, rule.folderRef))
        if (rule.browserTls) add(stringResource(Res.string.site_rule_browser_short))
    }
    return if (parts.isEmpty()) stringResource(Res.string.site_rule_nothing) else parts.joinToString(" · ")
}

@Composable
private fun SiteRuleDialog(initial: SiteRule?, taken: List<String>, onDismiss: () -> Unit, onSave: (SiteRule) -> Unit) {
    val platform = LocalPlatformUi.current
    var site by remember { mutableStateOf(initial?.site.orEmpty()) }
    var connections by remember { mutableStateOf(initial?.connections?.toString().orEmpty()) }
    var speed by remember { mutableStateOf(initial?.speedLimit?.let { (it / 1024).toString() }.orEmpty()) }
    var agent by remember { mutableStateOf(initial?.userAgent.orEmpty()) }
    var referer by remember { mutableStateOf(initial?.referer.orEmpty()) }
    var folder by remember { mutableStateOf(initial?.folderKind?.let { k -> initial.folderRef?.let { k to it } }) }
    var browser by remember { mutableStateOf(initial?.browserTls ?: false) }
    var choosing by remember { mutableStateOf(false) }
    val normalized = SiteRule.normalize(site)
    val siteTaken = normalized in taken
    fun digits(t: String) = t.filter(Char::isDigit).take(8)
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(if (initial == null) Res.string.site_rule_add else Res.string.site_rule_edit)) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedTextField(
                    site, { site = it.trim() }, label = { Text(stringResource(Res.string.site_rule_site)) }, singleLine = true,
                    placeholder = { Text("example.com") },
                    isError = siteTaken,
                    supportingText = { Text(stringResource(if (siteTaken) Res.string.site_rule_taken else Res.string.site_rule_subdomains)) },
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    connections, { connections = digits(it) }, label = { Text(stringResource(Res.string.site_rule_connections_label)) }, singleLine = true,
                    supportingText = { Text(stringResource(Res.string.site_rule_empty_default)) }, modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    speed, { speed = digits(it) }, label = { Text(stringResource(Res.string.site_rule_speed)) }, singleLine = true,
                    supportingText = { Text(stringResource(Res.string.site_rule_empty_unlimited)) }, modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    agent, { agent = it.replace(Regex("[\\t\\r\\n]+"), " ") }, label = { Text("User-Agent") }, maxLines = 3,
                    supportingText = { Text(stringResource(Res.string.site_rule_empty_default)) }, modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    referer, { referer = it.trim() }, label = { Text("Referer") }, singleLine = true,
                    supportingText = { Text(stringResource(Res.string.site_rule_referer_hint)) }, modifier = Modifier.fillMaxWidth(),
                )
                NavRow(
                    stringResource(Res.string.site_rule_folder),
                    folder?.let { (k, r) -> platform.describeLocation(k, r) } ?: stringResource(Res.string.site_rule_default_folder),
                ) { choosing = true }
                if (folder != null) {
                    TextButton(onClick = { folder = null }) { Text(stringResource(Res.string.site_rule_use_default_folder)) }
                }
                ToggleRow(stringResource(Res.string.site_rule_browser), browser, stringResource(Res.string.site_rule_browser_desc)) { browser = it }
            }
        },
        confirmButton = {
            TextButton(
                enabled = normalized.isNotEmpty() && !siteTaken,
                onClick = {
                    onSave(
                        SiteRule(
                            site = normalized,
                            connections = connections.toIntOrNull()?.takeIf { it > 0 }?.coerceAtMost(32),
                            speedLimit = speed.toLongOrNull()?.takeIf { it > 0 }?.let { it * 1024 },
                            userAgent = agent.trim().ifEmpty { null },
                            referer = referer.ifEmpty { null },
                            folderKind = folder?.first,
                            folderRef = folder?.second,
                            browserTls = browser,
                        ),
                    )
                },
            ) { Text(stringResource(Res.string.action_ok)) }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text(stringResource(Res.string.action_cancel)) } },
    )
    if (choosing) {
        platform.LocationChooser(
            hideDefault = false,
            onChosen = { kind, ref ->
                folder = if ((kind == StorageKind.PATH || kind == StorageKind.SAF) && ref != null) kind to ref else null
                choosing = false
            },
            onDismiss = { choosing = false },
        )
    }
}

@Composable
private fun PermissionsSection() {
    val tick = rememberResumeTick()
    LocalPlatformUi.current.systemPermissions(tick).forEach { PermissionRow(it) }
}

@Composable
private fun AboutSection() {
    val platform = LocalPlatformUi.current
    val uri = LocalUriHandler.current
    var libraries by remember { mutableStateOf(false) }
    Row(Modifier.fillMaxWidth().padding(vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
        Image(painterResource(Res.drawable.saganak_logo), null, Modifier.size(56.dp))
        Column(Modifier.padding(start = 16.dp)) {
            Text(stringResource(Res.string.app_name), style = MaterialTheme.typography.titleLarge)
            Text(
                stringResource(if (platform.developmentBuild) Res.string.settings_version_development else Res.string.settings_version, platform.appVersion),
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
    NavRow(stringResource(Res.string.about_source), stringResource(Res.string.about_source_desc)) { uri.openUri(REPOSITORY) }
    NavRow(stringResource(Res.string.about_issues), stringResource(Res.string.about_issues_desc)) { uri.openUri("$REPOSITORY/issues") }
    NavRow(stringResource(Res.string.about_license), stringResource(Res.string.about_license_desc)) {
        uri.openUri("https://creativecommons.org/licenses/by-nc-sa/4.0/")
    }
    NavRow(stringResource(Res.string.about_libraries), stringResource(Res.string.about_libraries_desc)) { libraries = true }
    Text(
        stringResource(Res.string.about_countries, "DB-IP.com (CC BY 4.0)"), Modifier.padding(vertical = 8.dp),
        style = MaterialTheme.typography.bodySmall,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
    )
    Translators()
    if (libraries) LibrariesDialog(onOpen = uri::openUri, onDismiss = { libraries = false })
}

@Composable
private fun BrowserSection() {
    val platform = LocalPlatformUi.current
    if (platform.linkReceiverSupported) {
        Text(stringResource(Res.string.browser_android_intro), style = MaterialTheme.typography.bodyMedium, modifier = Modifier.padding(vertical = 8.dp))
        listOf(Res.string.browser_android_step1, Res.string.browser_android_step2, Res.string.browser_android_step3).forEachIndexed { i, step ->
            Text("${i + 1}. ${stringResource(step)}", style = MaterialTheme.typography.bodyMedium, modifier = Modifier.padding(vertical = 4.dp))
        }
        val seenAt = remember { platform.extensionSeenAt() }
        Text(
            if (seenAt > 0) stringResource(Res.string.browser_android_seen, java.text.DateFormat.getDateTimeInstance(java.text.DateFormat.MEDIUM, java.text.DateFormat.SHORT).format(java.util.Date(seenAt)))
            else stringResource(Res.string.browser_android_not_seen),
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.padding(vertical = 8.dp),
        )
    }
    var linkOk by remember { mutableStateOf(platform.browserLinkOk()) }
    linkOk?.let { ok ->
        val repaired = stringResource(Res.string.browser_link_repaired)
        val failed = stringResource(Res.string.browser_link_failed)
        NavRow(
            stringResource(Res.string.browser_link_repair),
            stringResource(if (ok) Res.string.browser_link_ok else Res.string.browser_link_broken),
        ) {
            platform.toast(if (platform.repairBrowserLink()) repaired else failed)
            linkOk = platform.browserLinkOk()
        }
    }
}

private const val REPOSITORY = "https://github.com/bilektugrul/Saganak"

private data class Library(val name: String, val version: String, val license: String, val url: String, val texts: List<Int>) {
    val title get() = listOf(name, version).filter { it.isNotEmpty() }.joinToString(" ")
}

@Composable
private fun LibrariesDialog(onOpen: (String) -> Unit, onDismiss: () -> Unit) {
    val list by produceState(emptyList<Library>()) {
        value = runCatching {
            Json.parseToJsonElement(Res.readBytes("files/third-party.json").decodeToString()).jsonArray.map { e ->
                val o = e.jsonObject
                fun f(key: String) = o[key]?.jsonPrimitive?.content.orEmpty()
                Library(f("name"), f("version"), f("license"), f("url"), o["texts"]?.jsonArray.orEmpty().map { it.jsonPrimitive.int })
            }
        }.getOrDefault(emptyList())
    }
    var chosen by remember { mutableStateOf<Library?>(null) }
    chosen?.let { LicenseDialog(it, onOpen, onDismiss = { chosen = null }) }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(Res.string.about_libraries)) },
        text = {
            LazyColumn {
                items(list, key = { it.name + it.version }) { l ->
                    NavRow(l.title, l.license) { chosen = l }
                }
            }
        },
        confirmButton = { TextButton(onClick = onDismiss) { Text(stringResource(Res.string.about_close)) } },
    )
}

@Composable
private fun LicenseDialog(library: Library, onOpen: (String) -> Unit, onDismiss: () -> Unit) {
    val texts by produceState(emptyList<String>(), library) {
        value = withContext(Dispatchers.Default) {
            runCatching {
                val all = Json.parseToJsonElement(Res.readBytes("files/third-party-licenses.json").decodeToString()).jsonArray
                library.texts.map { all[it].jsonPrimitive.content }
            }.getOrDefault(emptyList())
        }
    }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(library.title) },
        text = {
            LazyColumn(verticalArrangement = Arrangement.spacedBy(24.dp)) {
                items(texts) { Text(it, style = MaterialTheme.typography.bodySmall) }
            }
        },
        confirmButton = { TextButton(onClick = onDismiss) { Text(stringResource(Res.string.action_back)) } },
        dismissButton = { TextButton(onClick = { onOpen(library.url) }) { Text(stringResource(Res.string.about_open_page)) } },
    )
}

/** Refresh permission states after returning from system settings. */
@Composable
internal fun rememberResumeTick(): Int {
    var tick by remember { mutableIntStateOf(0) }
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    LaunchedEffect(lifecycle) { lifecycle.repeatOnLifecycle(Lifecycle.State.RESUMED) { tick++ } }
    return tick
}

@Composable
internal fun PermissionRow(p: PermissionInfo) {
    NavRow(
        stringResource(p.title),
        stringResource(p.description) + " · " + stringResource(if (p.granted) Res.string.perm_granted else Res.string.perm_denied),
        enabled = !p.granted,
        onClick = p.request,
    )
}

@Composable
internal fun Label(text: String) {
    Text(text, Modifier.fillMaxWidth().settingAnchor(text), style = MaterialTheme.typography.bodyLarge)
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun <T> Segmented(options: List<T>, selected: T, label: @Composable (T) -> String, onSelect: (T) -> Unit) {
    SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth()) {
        options.forEachIndexed { i, option ->
            SegmentedButton(
                selected = option == selected,
                onClick = { onSelect(option) },
                shape = SegmentedButtonDefaults.itemShape(i, options.size),
                label = { Text(label(option), maxLines = 1, style = MaterialTheme.typography.labelMedium) },
            )
        }
    }
}

@Composable
internal fun SliderRow(title: String, value: Int, range: IntRange, suffix: String = "", description: String? = null, percent: Boolean = false, onChange: (Int) -> Unit) {
    var local by remember(value) { mutableFloatStateOf(value.toFloat()) }
    Column(Modifier.settingAnchor(title)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(title, Modifier.weight(1f), style = MaterialTheme.typography.bodyLarge)
            val shown = if (percent) stringResource(Res.string.percent, local.toInt()) else "${local.toInt()}$suffix"
            Text(shown, style = MaterialTheme.typography.titleSmall, color = MaterialTheme.colorScheme.primary)
        }
        if (description != null) {
            Text(description, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        Slider(
            value = local,
            onValueChange = { local = it },
            onValueChangeFinished = { onChange(local.toInt()) },
            valueRange = range.first.toFloat()..range.last.toFloat(),
            steps = (range.last - range.first - 1).coerceAtLeast(0),
        )
    }
}

@Composable
internal fun NavRow(title: String, subtitle: String, enabled: Boolean = true, onClick: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().settingAnchor(title).clip(MaterialTheme.shapes.small).clickable(enabled = enabled, onClick = onClick).padding(vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Text(title, style = MaterialTheme.typography.bodyLarge)
            Text(subtitle, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        if (enabled) Icon(Icons.AutoMirrored.Filled.KeyboardArrowRight, null)
    }
}
