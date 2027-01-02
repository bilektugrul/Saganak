package dev.saganak.core

import dev.saganak.data.DownloadQueue
import dev.saganak.data.DefaultUserAgents
import dev.saganak.data.LimitAction
import dev.saganak.data.NetType
import dev.saganak.data.NetworkRule
import dev.saganak.data.Settings
import dev.saganak.data.ShareLimits
import dev.saganak.data.SiteRule
import dev.saganak.data.StorageKind
import dev.saganak.data.TransferKind
import dev.saganak.data.UserAgentPreset
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.longOrNull

/** The core's settings JSON, field names as Rust stores them, and the Kotlin settings. */
object SettingsJson {

    private inline fun <reified T : Enum<T>> JsonObject.enum(key: String, fallback: T): T =
        this[key]?.jsonPrimitive?.contentOrNull?.let { n -> enumValues<T>().firstOrNull { it.name == n } } ?: fallback

    private fun JsonObject.bool(key: String, fallback: Boolean) = this[key]?.jsonPrimitive?.booleanOrNull ?: fallback
    private fun JsonObject.int(key: String, fallback: Int) = this[key]?.jsonPrimitive?.intOrNull ?: fallback
    private fun JsonObject.long(key: String, fallback: Long) = this[key]?.jsonPrimitive?.longOrNull ?: fallback
    private fun JsonObject.text(key: String) = (this[key] as? JsonPrimitive)?.contentOrNull

    private fun JsonObject.rule(kind: TransferKind, fallback: NetworkRule): NetworkRule {
        val o = this[kind.key] as? JsonObject ?: return fallback
        return NetworkRule(
            avoidMetered = o.bool("avoid_metered", fallback.avoidMetered),
            avoidPublic = o.bool("avoid_public", fallback.avoidPublic),
            types = o["types"]?.jsonArray
                ?.mapNotNullTo(mutableSetOf()) { e -> NetType.entries.firstOrNull { it.name == e.jsonPrimitive.contentOrNull } }
                ?: fallback.types,
        )
    }

    private fun NetworkRule.toJson() = JsonObject(
        mapOf(
            "avoid_metered" to JsonPrimitive(avoidMetered),
            "avoid_public" to JsonPrimitive(avoidPublic),
            "types" to JsonArray(types.sortedBy { it.ordinal }.map { JsonPrimitive(it.name) }),
        ),
    )

    fun parse(json: String): Settings {
        val o = Json.parseToJsonElement(json).jsonObject
        val d = Settings()
        return Settings(
            themeMode = o.enum("theme_mode", d.themeMode),
            dynamicColor = o.bool("dynamic_color", d.dynamicColor),
            accent = o.int("accent", d.accent),
            density = o.enum("density", d.density),
            cornerRadius = o.int("corner_radius", d.cornerRadius),
            uiScale = o.int("ui_scale", d.uiScale),
            showSegmentMap = o.bool("show_segment_map", d.showSegmentMap),
            speedInBits = o.bool("speed_in_bits", d.speedInBits),
            maxConcurrent = o.int("max_concurrent", d.maxConcurrent),
            defaultConnections = o.int("default_connections", d.defaultConnections),
            globalSpeedLimit = o.long("global_speed_limit", d.globalSpeedLimit),
            networkRules = d.networkRules.mapValues { (kind, rule) -> o.rule(kind, rule) },
            autoRetries = o.int("auto_retries", d.autoRetries),
            restartNonResumable = o.bool("restart_non_resumable", d.restartNonResumable),
            useHttp2 = o.bool("use_http2", d.useHttp2),
            proxyMode = o.enum("proxy_mode", d.proxyMode),
            proxyUrl = o.text("proxy_url") ?: d.proxyUrl,
            proxyRemoteDns = o.bool("proxy_remote_dns", d.proxyRemoteDns),
            proxyHttp = o.bool("proxy_http", d.proxyHttp),
            proxyHttps = o.bool("proxy_https", d.proxyHttps),
            pacUrl = o.text("pac_url") ?: d.pacUrl,
            dnsMode = o.enum("dns_mode", d.dnsMode),
            dnsProvider = o.enum("dns_provider", d.dnsProvider),
            dnsProtocol = o.enum("dns_protocol", d.dnsProtocol),
            dnsServers = o.text("dns_servers") ?: d.dnsServers,
            dnsTlsName = o.text("dns_tls_name") ?: d.dnsTlsName,
            dnsDohUrl = o.text("dns_doh_url") ?: d.dnsDohUrl,
            dnsNextdnsId = o.text("dns_nextdns_id") ?: d.dnsNextdnsId,
            dnsFallback = o.bool("dns_fallback", d.dnsFallback),
            bindAddress = o.text("bind_address") ?: d.bindAddress,
            receiveLinks = o.bool("receive_links", d.receiveLinks),
            acceptRequests = o.bool("accept_requests", d.acceptRequests),
            acceptFiles = o.bool("accept_files", d.acceptFiles),
            localSendLimit = o.long("local_send_limit", d.localSendLimit),
            localReceiveLimit = o.long("local_receive_limit", d.localReceiveLimit),
            localOverHotspot = o.bool("local_over_hotspot", d.localOverHotspot),
            autoResume = o.bool("auto_resume", d.autoResume),
            preallocate = o.bool("preallocate", d.preallocate),
            webReadyVideo = o.bool("web_ready_video", d.webReadyVideo),
            joinWhileDownloading = o.bool("join_while_downloading", d.joinWhileDownloading),
            permissionsPromptSeen = o.bool("permissions_prompt_seen", d.permissionsPromptSeen),
            storageKind = o.enum("storage_kind", d.storageKind),
            storageDir = o.text("storage_dir"),
            hideDefaultFolder = o.bool("hide_default_folder", d.hideDefaultFolder),
            categorySubfolders = o.bool("category_subfolders", d.categorySubfolders),
            ownFolders = o.bool("own_folders", d.ownFolders),
            checkUpdates = o.bool("check_updates", d.checkUpdates),
            updateChannel = o.enum("update_channel", d.updateChannel),
            extensionOfferAtStart = o.bool("extension_offer_at_start", d.extensionOfferAtStart),
            importOffer = o.bool("import_offer", d.importOffer),
            conflictPolicy = o.enum("conflict_policy", d.conflictPolicy),
            clipboardDetection = o.bool("clipboard_detection", d.clipboardDetection),
            notifyPerDownload = o.bool("notify_per_download", d.notifyPerDownload),
            verboseLog = o.bool("verbose_log", d.verboseLog),
            statsRecord = o.bool("stats_record", d.statsRecord),
            deleteMode = o.enum("delete_mode", d.deleteMode),
            keepDeleted = o.bool("keep_deleted", d.keepDeleted),
            deletedKeepDays = o.int("deleted_keep_days", d.deletedKeepDays),
            sortOrder = o.enum("sort_order", d.sortOrder),
            sortReversed = o.bool("sort_reversed", d.sortReversed),
            userAgents = (o["user_agents"] as? JsonArray)?.mapNotNull { e ->
                val a = e as? JsonObject ?: return@mapNotNull null
                UserAgentPreset(a.text("name") ?: return@mapNotNull null, a.text("value") ?: "")
            } ?: DefaultUserAgents,
            defaultUserAgent = o.text("default_user_agent"),
            videoMaxHeight = o.int("video_max_height", d.videoMaxHeight),
            videoCompatible = o.bool("video_compatible", d.videoCompatible),
            videoAudioLanguage = o.text("video_audio_language") ?: d.videoAudioLanguage,
            videoSubtitleLanguages = o.text("video_subtitle_languages") ?: d.videoSubtitleLanguages,
            videoAutoSubtitles = o.bool("video_auto_subtitles", d.videoAutoSubtitles),
            videoSubtitlesBeside = o.bool("video_subtitles_beside", d.videoSubtitlesBeside),
            ytdlpChannel = o.enum("ytdlp_channel", d.ytdlpChannel),
            ytdlpCheck = o.enum("ytdlp_check", d.ytdlpCheck),
            ytdlpAutoUpdate = o.bool("ytdlp_auto_update", d.ytdlpAutoUpdate),
            ytdlpUpdateOnFailure = o.bool("ytdlp_update_on_failure", d.ytdlpUpdateOnFailure),
            ytdlpCheckMetered = o.bool("ytdlp_check_metered", d.ytdlpCheckMetered),
            siteRules = (o["site_rules"] as? JsonArray)?.mapNotNull { e ->
                val r = e as? JsonObject ?: return@mapNotNull null
                val folder = r["folder"] as? JsonObject
                SiteRule(
                    site = r.text("site") ?: return@mapNotNull null,
                    enabled = r.bool("enabled", true),
                    connections = r["connections"]?.jsonPrimitive?.intOrNull,
                    speedLimit = r["speed_limit"]?.jsonPrimitive?.longOrNull,
                    userAgent = r.text("user_agent"),
                    referer = r.text("referer"),
                    folderKind = folder?.text("kind")?.let { n -> StorageKind.entries.firstOrNull { it.name == n } },
                    folderRef = folder?.text("dir_ref"),
                    browserTls = r.bool("browser_tls", false),
                )
            } ?: emptyList(),
            queues = (o["queues"] as? JsonArray)?.mapNotNull { e ->
                val q = e as? JsonObject ?: return@mapNotNull null
                DownloadQueue(q.text("name") ?: return@mapNotNull null, q["max_concurrent"]?.jsonPrimitive?.intOrNull ?: 1, q.bool("paused", false))
            } ?: emptyList(),
            defaultQueue = o.text("default_queue"),
            torrentEnabled = o.bool("torrent_enabled", d.torrentEnabled),
            torrentStartNow = o.bool("torrent_start_now", d.torrentStartNow),
            torrentContentLayout = o.enum("torrent_content_layout", d.torrentContentLayout),
            torrentDir = o.text("torrent_dir"),
            torrentIncompleteDir = o.text("torrent_incomplete_dir"),
            torrentPartExtension = o.bool("torrent_part_extension", d.torrentPartExtension),
            torrentPreallocate = o.bool("torrent_preallocate", d.torrentPreallocate),
            torrentExcludedNames = (o["torrent_excluded_names"] as? JsonArray)?.mapNotNull { (it as? JsonPrimitive)?.contentOrNull }
                ?: d.torrentExcludedNames,
            torrentDht = o.bool("torrent_dht", d.torrentDht),
            torrentLsd = o.bool("torrent_lsd", d.torrentLsd),
            torrentLanPeers = o.bool("torrent_lan_peers", d.torrentLanPeers),
            torrentAllowDirect = o.bool("torrent_allow_direct", d.torrentAllowDirect),
            torrentQueue = o.text("torrent_queue"),
            torrentMaxDownloads = o.int("torrent_max_downloads", d.torrentMaxDownloads),
            torrentMergeTrackers = o.enum("torrent_merge_trackers", d.torrentMergeTrackers),
            torrentStopEngineIdle = o.bool("torrent_stop_engine_idle", d.torrentStopEngineIdle),
            torrentIpv4Only = o.bool("torrent_ipv4_only", d.torrentIpv4Only),
            torrentMaxChecking = o.int("torrent_max_checking", d.torrentMaxChecking),
            torrentProtocol = o.enum("torrent_protocol", d.torrentProtocol),
            torrentEncryption = o.enum("torrent_encryption", d.torrentEncryption),
            torrentSequential = o.bool("torrent_sequential", d.torrentSequential),
            torrentFirstLast = o.bool("torrent_first_last", d.torrentFirstLast),
            torrentIncoming = o.bool("torrent_incoming", d.torrentIncoming),
            torrentPort = o.int("torrent_port", d.torrentPort),
            torrentUpnp = o.bool("torrent_upnp", d.torrentUpnp),
            torrentMaxPeersPerTorrent = o.int("torrent_max_peers_per_torrent", d.torrentMaxPeersPerTorrent),
            torrentShareAfter = o.enum("torrent_share_after", d.torrentShareAfter),
            torrentShareLimits = (o["torrent_share_limits"] as? JsonObject)?.let(::shareLimits) ?: d.torrentShareLimits,
            torrentSeedInBackground = o.bool("torrent_seed_in_background", d.torrentSeedInBackground),
            torrentMeteredUploadKib = o.int("torrent_metered_upload_kib", d.torrentMeteredUploadKib),
            torrentNotifyAdded = o.bool("torrent_notify_added", d.torrentNotifyAdded),
            torrentNotifySeedDone = o.bool("torrent_notify_seed_done", d.torrentNotifySeedDone),
            torrentNotifyErrors = o.bool("torrent_notify_errors", d.torrentNotifyErrors),
            torrentLinksAsFiles = o.bool("torrent_links_as_files", d.torrentLinksAsFiles),
            torrentRecheckOnFinish = o.bool("torrent_recheck_on_finish", d.torrentRecheckOnFinish),
            torrentMaxSeeds = o.int("torrent_max_seeds", d.torrentMaxSeeds),
            torrentMaxActive = o.int("torrent_max_active", d.torrentMaxActive),
            torrentIgnoreSlow = o.bool("torrent_ignore_slow", d.torrentIgnoreSlow),
            torrentSlowDownKib = o.int("torrent_slow_down_kib", d.torrentSlowDownKib),
            torrentSlowUpKib = o.int("torrent_slow_up_kib", d.torrentSlowUpKib),
            torrentSlowSecs = o.int("torrent_slow_secs", d.torrentSlowSecs),
            torrentDownloadLimit = o.long("torrent_download_limit", d.torrentDownloadLimit),
            torrentUploadLimit = (o["torrent_upload_limit"] as? JsonPrimitive)?.longOrNull,
            torrentProxy = o.enum("torrent_proxy", d.torrentProxy),
            torrentValidateHttps = o.bool("torrent_validate_https", d.torrentValidateHttps),
            torrentNatpmp = o.bool("torrent_natpmp", d.torrentNatpmp),
            torrentAnonymous = o.bool("torrent_anonymous", d.torrentAnonymous),
            torrentAnnounceIp = o.text("torrent_announce_ip") ?: d.torrentAnnounceIp,
            torrentExtraTrackers = o.text("torrent_extra_trackers") ?: d.torrentExtraTrackers,
            torrentPublicTrackers = o.bool("torrent_public_trackers", d.torrentPublicTrackers),
            torrentPublicTrackersUrl = o.text("torrent_public_trackers_url") ?: d.torrentPublicTrackersUrl,
            torrentIpFilterUrl = o.text("torrent_ip_filter_url") ?: d.torrentIpFilterUrl,
            torrentIpFilterDays = o.int("torrent_ip_filter_days", d.torrentIpFilterDays),
            torrentIpFilterTrackers = o.bool("torrent_ip_filter_trackers", d.torrentIpFilterTrackers),
            torrentOpenFiles = o.int("torrent_open_files", d.torrentOpenFiles),
            torrentHashingThreads = o.int("torrent_hashing_threads", d.torrentHashingThreads),
            torrentReleaseCache = o.bool("torrent_release_cache", d.torrentReleaseCache),
            torrentFileLimitMib = o.int("torrent_file_limit_mib", d.torrentFileLimitMib),
            torrentBdecodeDepth = o.int("torrent_bdecode_depth", d.torrentBdecodeDepth),
            torrentBdecodeTokens = o.int("torrent_bdecode_tokens", d.torrentBdecodeTokens),
            torrentMaxHttpAnnounces = o.int("torrent_max_http_announces", d.torrentMaxHttpAnnounces),
            torrentStopTrackerTimeoutSecs = o.int("torrent_stop_tracker_timeout_secs", d.torrentStopTrackerTimeoutSecs),
            torrentSessionFrom = o.enum("torrent_session_from", d.torrentSessionFrom),
            torrentPeerCountries = o.bool("torrent_peer_countries", d.torrentPeerCountries),
        )
    }

    private fun shareLimits(o: JsonObject): ShareLimits {
        val number = { key: String -> (o[key] as? JsonPrimitive)?.intOrNull }
        return ShareLimits(
            ratioPercent = number("ratio_percent"),
            seedingMinutes = number("seeding_minutes"),
            inactiveMinutes = number("inactive_minutes"),
            action = o.enum("action", LimitAction.STOP_SEEDING),
            matchAll = o.bool("match_all", false),
        )
    }

    private fun text(value: String?): JsonElement = value?.let(::JsonPrimitive) ?: JsonNull

    private fun ruleJson(r: SiteRule): JsonObject {
        val o = mutableMapOf<String, JsonElement>("site" to JsonPrimitive(r.site), "enabled" to JsonPrimitive(r.enabled))
        r.connections?.let { o["connections"] = JsonPrimitive(it) }
        r.speedLimit?.let { o["speed_limit"] = JsonPrimitive(it) }
        r.userAgent?.let { o["user_agent"] = JsonPrimitive(it) }
        r.referer?.let { o["referer"] = JsonPrimitive(it) }
        if (r.folderKind != null && r.folderRef != null) {
            o["folder"] = JsonObject(mapOf("kind" to JsonPrimitive(r.folderKind.name), "dir_ref" to JsonPrimitive(r.folderRef)))
        }
        if (r.browserTls) o["browser_tls"] = JsonPrimitive(true)
        return JsonObject(o)
    }

    /** `base` with the Kotlin settings written over it; fields Kotlin doesn't know stay as they were. */
    fun write(base: String, s: Settings): String {
        val o = Json.parseToJsonElement(base).jsonObject.toMutableMap()
        o["theme_mode"] = JsonPrimitive(s.themeMode.name)
        o["dynamic_color"] = JsonPrimitive(s.dynamicColor)
        o["accent"] = JsonPrimitive(s.accent)
        o["density"] = JsonPrimitive(s.density.name)
        o["corner_radius"] = JsonPrimitive(s.cornerRadius)
        o["ui_scale"] = JsonPrimitive(s.uiScale)
        o["show_segment_map"] = JsonPrimitive(s.showSegmentMap)
        o["speed_in_bits"] = JsonPrimitive(s.speedInBits)
        o["max_concurrent"] = JsonPrimitive(s.maxConcurrent)
        o["default_connections"] = JsonPrimitive(s.defaultConnections)
        o["global_speed_limit"] = JsonPrimitive(s.globalSpeedLimit)
        for ((kind, rule) in s.networkRules) o[kind.key] = rule.toJson()
        o["auto_retries"] = JsonPrimitive(s.autoRetries)
        o["restart_non_resumable"] = JsonPrimitive(s.restartNonResumable)
        o["use_http2"] = JsonPrimitive(s.useHttp2)
        o["proxy_mode"] = JsonPrimitive(s.proxyMode.name)
        o["proxy_url"] = JsonPrimitive(s.proxyUrl)
        o["proxy_remote_dns"] = JsonPrimitive(s.proxyRemoteDns)
        o["proxy_http"] = JsonPrimitive(s.proxyHttp)
        o["proxy_https"] = JsonPrimitive(s.proxyHttps)
        o["pac_url"] = JsonPrimitive(s.pacUrl)
        o["dns_mode"] = JsonPrimitive(s.dnsMode.name)
        o["dns_provider"] = JsonPrimitive(s.dnsProvider.name)
        o["dns_protocol"] = JsonPrimitive(s.dnsProtocol.name)
        o["dns_servers"] = JsonPrimitive(s.dnsServers)
        o["dns_tls_name"] = JsonPrimitive(s.dnsTlsName)
        o["dns_doh_url"] = JsonPrimitive(s.dnsDohUrl)
        o["dns_nextdns_id"] = JsonPrimitive(s.dnsNextdnsId)
        o["dns_fallback"] = JsonPrimitive(s.dnsFallback)
        o["bind_address"] = JsonPrimitive(s.bindAddress)
        o["receive_links"] = JsonPrimitive(s.receiveLinks)
        o["accept_requests"] = JsonPrimitive(s.acceptRequests)
        o["accept_files"] = JsonPrimitive(s.acceptFiles)
        o["local_send_limit"] = JsonPrimitive(s.localSendLimit)
        o["local_receive_limit"] = JsonPrimitive(s.localReceiveLimit)
        o["local_over_hotspot"] = JsonPrimitive(s.localOverHotspot)
        o["auto_resume"] = JsonPrimitive(s.autoResume)
        o["preallocate"] = JsonPrimitive(s.preallocate)
        o["web_ready_video"] = JsonPrimitive(s.webReadyVideo)
        o["join_while_downloading"] = JsonPrimitive(s.joinWhileDownloading)
        o["permissions_prompt_seen"] = JsonPrimitive(s.permissionsPromptSeen)
        o["storage_kind"] = JsonPrimitive(s.storageKind.name)
        o["storage_dir"] = text(s.storageDir)
        o["hide_default_folder"] = JsonPrimitive(s.hideDefaultFolder)
        o["category_subfolders"] = JsonPrimitive(s.categorySubfolders)
        o["own_folders"] = JsonPrimitive(s.ownFolders)
        o["check_updates"] = JsonPrimitive(s.checkUpdates)
        o["update_channel"] = JsonPrimitive(s.updateChannel.name)
        o["extension_offer_at_start"] = JsonPrimitive(s.extensionOfferAtStart)
        o["import_offer"] = JsonPrimitive(s.importOffer)
        o["conflict_policy"] = JsonPrimitive(s.conflictPolicy.name)
        o["clipboard_detection"] = JsonPrimitive(s.clipboardDetection)
        o["notify_per_download"] = JsonPrimitive(s.notifyPerDownload)
        o["verbose_log"] = JsonPrimitive(s.verboseLog)
        o["stats_record"] = JsonPrimitive(s.statsRecord)
        o["delete_mode"] = JsonPrimitive(s.deleteMode.name)
        o["keep_deleted"] = JsonPrimitive(s.keepDeleted)
        o["deleted_keep_days"] = JsonPrimitive(s.deletedKeepDays)
        o["sort_order"] = JsonPrimitive(s.sortOrder.name)
        o["sort_reversed"] = JsonPrimitive(s.sortReversed)
        o["user_agents"] = JsonArray(s.userAgents.map { JsonObject(mapOf("name" to JsonPrimitive(it.name), "value" to JsonPrimitive(it.value))) })
        o["default_user_agent"] = text(s.defaultUserAgent)
        o["video_max_height"] = JsonPrimitive(s.videoMaxHeight)
        o["video_compatible"] = JsonPrimitive(s.videoCompatible)
        o["video_audio_language"] = JsonPrimitive(s.videoAudioLanguage)
        o["video_subtitle_languages"] = JsonPrimitive(s.videoSubtitleLanguages)
        o["video_auto_subtitles"] = JsonPrimitive(s.videoAutoSubtitles)
        o["video_subtitles_beside"] = JsonPrimitive(s.videoSubtitlesBeside)
        o["ytdlp_channel"] = JsonPrimitive(s.ytdlpChannel.name)
        o["ytdlp_check"] = JsonPrimitive(s.ytdlpCheck.name)
        o["ytdlp_auto_update"] = JsonPrimitive(s.ytdlpAutoUpdate)
        o["ytdlp_update_on_failure"] = JsonPrimitive(s.ytdlpUpdateOnFailure)
        o["ytdlp_check_metered"] = JsonPrimitive(s.ytdlpCheckMetered)
        o["site_rules"] = JsonArray(s.siteRules.map(::ruleJson))
        o["default_queue"] = text(s.defaultQueue)
        o["torrent_enabled"] = JsonPrimitive(s.torrentEnabled)
        o["torrent_start_now"] = JsonPrimitive(s.torrentStartNow)
        o["torrent_content_layout"] = JsonPrimitive(s.torrentContentLayout.name)
        o["torrent_dir"] = text(s.torrentDir)
        o["torrent_incomplete_dir"] = text(s.torrentIncompleteDir)
        o["torrent_part_extension"] = JsonPrimitive(s.torrentPartExtension)
        o["torrent_preallocate"] = JsonPrimitive(s.torrentPreallocate)
        o["torrent_excluded_names"] = JsonArray(s.torrentExcludedNames.map(::JsonPrimitive))
        o["torrent_dht"] = JsonPrimitive(s.torrentDht)
        o["torrent_lsd"] = JsonPrimitive(s.torrentLsd)
        o["torrent_lan_peers"] = JsonPrimitive(s.torrentLanPeers)
        o["torrent_allow_direct"] = JsonPrimitive(s.torrentAllowDirect)
        o["torrent_queue"] = text(s.torrentQueue)
        o["torrent_max_downloads"] = JsonPrimitive(s.torrentMaxDownloads)
        o["torrent_merge_trackers"] = JsonPrimitive(s.torrentMergeTrackers.name)
        o["torrent_stop_engine_idle"] = JsonPrimitive(s.torrentStopEngineIdle)
        o["torrent_ipv4_only"] = JsonPrimitive(s.torrentIpv4Only)
        o["torrent_max_checking"] = JsonPrimitive(s.torrentMaxChecking)
        o["torrent_protocol"] = JsonPrimitive(s.torrentProtocol.name)
        o["torrent_encryption"] = JsonPrimitive(s.torrentEncryption.name)
        o["torrent_sequential"] = JsonPrimitive(s.torrentSequential)
        o["torrent_first_last"] = JsonPrimitive(s.torrentFirstLast)
        o["torrent_incoming"] = JsonPrimitive(s.torrentIncoming)
        o["torrent_port"] = JsonPrimitive(s.torrentPort)
        o["torrent_upnp"] = JsonPrimitive(s.torrentUpnp)
        o["torrent_max_peers_per_torrent"] = JsonPrimitive(s.torrentMaxPeersPerTorrent)
        o["torrent_share_after"] = JsonPrimitive(s.torrentShareAfter.name)
        o["torrent_share_limits"] = JsonObject(
            (o["torrent_share_limits"] as? JsonObject).orEmpty() + mapOf(
                "ratio_percent" to JsonPrimitive(s.torrentShareLimits.ratioPercent),
                "seeding_minutes" to JsonPrimitive(s.torrentShareLimits.seedingMinutes),
                "inactive_minutes" to JsonPrimitive(s.torrentShareLimits.inactiveMinutes),
                "action" to JsonPrimitive(s.torrentShareLimits.action.name),
                "match_all" to JsonPrimitive(s.torrentShareLimits.matchAll),
            ),
        )
        o["torrent_seed_in_background"] = JsonPrimitive(s.torrentSeedInBackground)
        o["torrent_metered_upload_kib"] = JsonPrimitive(s.torrentMeteredUploadKib)
        o["torrent_notify_added"] = JsonPrimitive(s.torrentNotifyAdded)
        o["torrent_notify_seed_done"] = JsonPrimitive(s.torrentNotifySeedDone)
        o["torrent_notify_errors"] = JsonPrimitive(s.torrentNotifyErrors)
        o["torrent_links_as_files"] = JsonPrimitive(s.torrentLinksAsFiles)
        o["torrent_recheck_on_finish"] = JsonPrimitive(s.torrentRecheckOnFinish)
        o["torrent_max_seeds"] = JsonPrimitive(s.torrentMaxSeeds)
        o["torrent_max_active"] = JsonPrimitive(s.torrentMaxActive)
        o["torrent_ignore_slow"] = JsonPrimitive(s.torrentIgnoreSlow)
        o["torrent_slow_down_kib"] = JsonPrimitive(s.torrentSlowDownKib)
        o["torrent_slow_up_kib"] = JsonPrimitive(s.torrentSlowUpKib)
        o["torrent_slow_secs"] = JsonPrimitive(s.torrentSlowSecs)
        o["torrent_download_limit"] = JsonPrimitive(s.torrentDownloadLimit)
        o["torrent_upload_limit"] = JsonPrimitive(s.torrentUploadLimit)
        o["torrent_proxy"] = JsonPrimitive(s.torrentProxy.name)
        o["torrent_validate_https"] = JsonPrimitive(s.torrentValidateHttps)
        o["torrent_natpmp"] = JsonPrimitive(s.torrentNatpmp)
        o["torrent_anonymous"] = JsonPrimitive(s.torrentAnonymous)
        o["torrent_announce_ip"] = JsonPrimitive(s.torrentAnnounceIp)
        o["torrent_extra_trackers"] = JsonPrimitive(s.torrentExtraTrackers)
        o["torrent_public_trackers"] = JsonPrimitive(s.torrentPublicTrackers)
        o["torrent_public_trackers_url"] = JsonPrimitive(s.torrentPublicTrackersUrl)
        o["torrent_ip_filter_url"] = JsonPrimitive(s.torrentIpFilterUrl)
        o["torrent_ip_filter_days"] = JsonPrimitive(s.torrentIpFilterDays)
        o["torrent_ip_filter_trackers"] = JsonPrimitive(s.torrentIpFilterTrackers)
        o["torrent_open_files"] = JsonPrimitive(s.torrentOpenFiles)
        o["torrent_hashing_threads"] = JsonPrimitive(s.torrentHashingThreads)
        o["torrent_release_cache"] = JsonPrimitive(s.torrentReleaseCache)
        o["torrent_file_limit_mib"] = JsonPrimitive(s.torrentFileLimitMib)
        o["torrent_bdecode_depth"] = JsonPrimitive(s.torrentBdecodeDepth)
        o["torrent_bdecode_tokens"] = JsonPrimitive(s.torrentBdecodeTokens)
        o["torrent_max_http_announces"] = JsonPrimitive(s.torrentMaxHttpAnnounces)
        o["torrent_stop_tracker_timeout_secs"] = JsonPrimitive(s.torrentStopTrackerTimeoutSecs)
        o["torrent_session_from"] = JsonPrimitive(s.torrentSessionFrom.name)
        o["torrent_peer_countries"] = JsonPrimitive(s.torrentPeerCountries)
        o["queues"] = JsonArray(s.queues.map { JsonObject(mapOf("name" to JsonPrimitive(it.name), "max_concurrent" to JsonPrimitive(it.maxConcurrent), "paused" to JsonPrimitive(it.paused))) })
        return JsonObject(o).toString()
    }
}
