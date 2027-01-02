package dev.saganak.ui

import org.jetbrains.compose.resources.StringResource
import dev.saganak.resources.*

/**
 * A setting the settings search can find: its page, its title as the page shows it (which is also how the page finds
 * the row to scroll to), words people may type and, optionally, the description the page shows under it.
 */
data class SettingsEntry(
    val category: SettingsCategory,
    val title: StringResource,
    val keywords: String,
    val description: StringResource? = null,
)

val SETTINGS_INDEX = listOf(
    SettingsEntry(SettingsCategory.GENERAL, Res.string.settings_language, "language dil türkçe english"),
    SettingsEntry(SettingsCategory.GENERAL, Res.string.settings_clipboard, "clipboard pano copy kopyala link"),
    SettingsEntry(SettingsCategory.GENERAL, Res.string.settings_stats_record, "statistics record privacy history istatistik kayıt gizlilik geçmiş"),
    SettingsEntry(SettingsCategory.APPEARANCE, Res.string.settings_theme, "theme tema dark light koyu açık amoled"),
    SettingsEntry(SettingsCategory.APPEARANCE, Res.string.settings_accent, "accent color renk vurgu dynamic dinamik"),
    SettingsEntry(SettingsCategory.APPEARANCE, Res.string.settings_ui_scale, "scale size zoom boyut ölçek"),
    SettingsEntry(SettingsCategory.APPEARANCE, Res.string.settings_density, "density compact yoğunluk sıkı liste"),
    SettingsEntry(SettingsCategory.APPEARANCE, Res.string.settings_segment_map, "segment map parça harita"),
    SettingsEntry(SettingsCategory.APPEARANCE, Res.string.settings_corner, "corner radius köşe yuvarlak"),
    SettingsEntry(SettingsCategory.REGIONAL, Res.string.settings_bits, "bits bit mbps units birim hız"),
    SettingsEntry(SettingsCategory.NOTIFICATIONS, Res.string.settings_notify_each, "notification bildirim"),
    SettingsEntry(SettingsCategory.UPDATES, Res.string.update_check_at_start, "update güncelleme version sürüm"),
    SettingsEntry(SettingsCategory.UPDATES, Res.string.update_channel, "release channel update latest build beta kanal sürüm derleme güncelleme"),
    SettingsEntry(SettingsCategory.BACKUP, Res.string.backup_title, "backup yedek export import dışa içe aktar"),
    SettingsEntry(SettingsCategory.BACKUP, Res.string.import_title, "import migrate içe aktar içeri aktar taşı geçiş flud mdm idm ef2 torrent list liste", Res.string.import_desc),
    SettingsEntry(SettingsCategory.DOWNLOADS, Res.string.settings_max_concurrent, "simultaneous concurrent eşzamanlı aynı anda"),
    SettingsEntry(SettingsCategory.QUEUES, Res.string.queue_add, "queue queues kuyruk kuyruklar new yeni ekle add"),
    SettingsEntry(SettingsCategory.QUEUES, Res.string.add_queue_main, "main queue ana kuyruk at a time aynı anda"),
    SettingsEntry(SettingsCategory.QUEUES, Res.string.queue_default, "default queue varsayılan kuyruk new downloads yeni indirmeler"),
    SettingsEntry(SettingsCategory.DOWNLOADS, Res.string.settings_retries, "retry retries yeniden dene tekrar"),
    SettingsEntry(SettingsCategory.DOWNLOADS, Res.string.settings_restart_nonresumable, "restart resume devam yeniden başlat"),
    SettingsEntry(SettingsCategory.DOWNLOADS, Res.string.settings_auto_resume, "resume startup devam başlangıç"),
    SettingsEntry(SettingsCategory.SPEED, Res.string.settings_global_limit, "speed limit hız sınır throttle"),
    SettingsEntry(SettingsCategory.SPEED, Res.string.settings_network_rules, "network rules ağ kuralları metered tarifeli sayaçlı kotalı mobile data cellular mobil veri şebeke wifi wired ethernet kablolu public genel ortak hotspot share paylaş seed torrent bağlantı türü"),
    SettingsEntry(SettingsCategory.SPEED, Res.string.settings_torrent_metered_upload, "metered upload tarifeli sayaçlı kotalı yükleme mobile mobil torrent"),
    SettingsEntry(SettingsCategory.FILES, Res.string.settings_location, "folder location klasör konum dizin directory sd"),
    SettingsEntry(SettingsCategory.FILES, Res.string.settings_hide_default, "hidden gizli nomedia gallery galeri"),
    SettingsEntry(SettingsCategory.FILES, Res.string.settings_category_dirs, "category subfolder kategori alt klasör"),
    SettingsEntry(SettingsCategory.FILES, Res.string.settings_own_dirs, "folder own klasör ayrı"),
    SettingsEntry(SettingsCategory.FILES, Res.string.settings_conflict, "conflict overwrite rename çakışma üzerine yaz ad"),
    SettingsEntry(SettingsCategory.FILES, Res.string.settings_preallocate, "preallocate disk space yer ayır"),
    SettingsEntry(SettingsCategory.DELETING, Res.string.settings_delete_default, "delete sil kaldır record kayıt trash çöp"),
    SettingsEntry(SettingsCategory.DELETING, Res.string.settings_keep_deleted, "deleted silinenler restore geri yükle undo geri al history geçmiş keep tut"),
    SettingsEntry(SettingsCategory.DELETING, Res.string.settings_deleted_days, "clear temizle empty boşalt days gün auto otomatik deleted silinenler"),
    SettingsEntry(SettingsCategory.TORRENTS, Res.string.settings_torrent_enabled, "torrent magnet bittorrent indir download"),
    SettingsEntry(SettingsCategory.TORRENTS, Res.string.settings_torrent_start_now, "torrent start başlat paused duraklatılmış"),
    SettingsEntry(SettingsCategory.TORRENTS, Res.string.settings_torrent_layout, "torrent folder klasör layout düzen subfolder alt"),
    SettingsEntry(SettingsCategory.TORRENTS, Res.string.settings_torrent_excluded, "exclude skip files names hariç dosya ad atla url lnk"),
    SettingsEntry(SettingsCategory.TORRENTS, Res.string.settings_torrent_folder, "torrent folder location klasör konum"),
    SettingsEntry(SettingsCategory.TORRENTS, Res.string.settings_torrent_incomplete, "incomplete unfinished folder move klasör bitmemiş yarım taşı"),
    SettingsEntry(SettingsCategory.TORRENTS, Res.string.settings_torrent_part, "part unfinished bitmemiş extension uzantı"),
    SettingsEntry(SettingsCategory.TORRENTS, Res.string.settings_torrent_preallocate, "preallocate reserve ayır disk space alan"),
    SettingsEntry(SettingsCategory.TORRENTS, Res.string.settings_torrent_max, "torrent at once aynı anda limit sınır queue sıra"),
    SettingsEntry(SettingsCategory.TORRENTS, Res.string.settings_torrent_checking, "check denetle verify doğrula hash"),
    SettingsEntry(SettingsCategory.BITTORRENT, Res.string.settings_torrent_dht, "dht peers eşler trackerless izleyicisiz"),
    SettingsEntry(SettingsCategory.BITTORRENT, Res.string.settings_torrent_lsd, "lsd local yerel discovery bulma lan"),
    SettingsEntry(SettingsCategory.BITTORRENT, Res.string.settings_torrent_lan, "lan local yerel network ağ peers eşler"),
    SettingsEntry(SettingsCategory.BITTORRENT, Res.string.settings_torrent_direct, "vpn proxy vekil bypass atla direct doğrudan"),
    SettingsEntry(SettingsCategory.BITTORRENT, Res.string.settings_torrent_idle_stop, "engine motor idle boşta stop durdur battery pil"),
    SettingsEntry(SettingsCategory.BITTORRENT, Res.string.settings_torrent_ipv4, "ipv4 ipv6 ip"),
    SettingsEntry(SettingsCategory.BITTORRENT, Res.string.settings_torrent_protocol, "utp tcp protocol protokol"),
    SettingsEntry(SettingsCategory.BITTORRENT, Res.string.settings_torrent_encryption, "encrypted rc4 throttle şifreli kısıtla provider sağlayıcı"),
    SettingsEntry(SettingsCategory.BITTORRENT, Res.string.settings_torrent_sequential, "sequential order stream watch sıralı izle"),
    SettingsEntry(SettingsCategory.BITTORRENT, Res.string.settings_torrent_first_last, "first last pieces video ilk son parça izle"),
    SettingsEntry(SettingsCategory.TORRENTS, Res.string.settings_torrent_recheck, "check denetle finish bitince hash"),
    SettingsEntry(SettingsCategory.TORRENTS, Res.string.settings_torrent_links_as_files, "torrent file dosya link bağlantı"),
    SettingsEntry(SettingsCategory.TORRENTS, Res.string.settings_torrent_share_after, "share seed paylaş yükle ask sor"),
    SettingsEntry(SettingsCategory.TORRENTS, Res.string.settings_torrent_share_ratio, "ratio oran seed share paylaş limit sınır"),
    SettingsEntry(SettingsCategory.TORRENTS, Res.string.settings_torrent_share_hours, "seed time süre saat share paylaş"),
    SettingsEntry(SettingsCategory.TORRENTS, Res.string.settings_torrent_share_idle_hours, "inactive idle hareketsiz seed paylaş"),
    SettingsEntry(SettingsCategory.TORRENTS, Res.string.settings_torrent_share_all, "limits sınır all bütün ratio oran"),
    SettingsEntry(SettingsCategory.TORRENTS, Res.string.settings_torrent_share_then, "limit action sınır remove kaldır stop durdur"),
    SettingsEntry(SettingsCategory.TORRENTS, Res.string.settings_torrent_share_background, "background arka plan battery pil seed"),
    SettingsEntry(SettingsCategory.TORRENTS, Res.string.settings_torrent_notify_added, "notification bildirim added eklendi"),
    SettingsEntry(SettingsCategory.TORRENTS, Res.string.settings_torrent_notify_seed_done, "notification bildirim seed share paylaşım"),
    SettingsEntry(SettingsCategory.TORRENTS, Res.string.settings_torrent_notify_errors, "notification bildirim error hata disk"),
    SettingsEntry(SettingsCategory.TORRENTS, Res.string.settings_torrent_session, "session oturum downloaded indirilen uploaded yüklenen wasted boşa giden"),
    SettingsEntry(SettingsCategory.TORRENTS, Res.string.settings_torrent_countries, "country ülke flag bayrak peers eşler ip"),
    SettingsEntry(SettingsCategory.BITTORRENT, Res.string.settings_torrent_max_seeds, "seed share queue kuyruk limit sınır paylaş"),
    SettingsEntry(SettingsCategory.BITTORRENT, Res.string.settings_torrent_max_active, "active etkin queue kuyruk limit sınır"),
    SettingsEntry(SettingsCategory.BITTORRENT, Res.string.settings_torrent_ignore_slow, "slow yavaş queue kuyruk stalled"),
    SettingsEntry(SettingsCategory.BITTORRENT, Res.string.settings_torrent_download_limit, "speed hız limit sınır download"),
    SettingsEntry(SettingsCategory.BITTORRENT, Res.string.settings_torrent_upload_auto, "speed hız upload yükleme auto otomatik"),
    SettingsEntry(SettingsCategory.BITTORRENT, Res.string.settings_torrent_proxy, "proxy vekil socks vpn"),
    SettingsEntry(SettingsCategory.BITTORRENT, Res.string.settings_torrent_validate_https, "https tls certificate sertifika tracker izleyici"),
    SettingsEntry(SettingsCategory.CONNECTION, Res.string.settings_torrent_incoming, "incoming gelen port bağlantı noktası torrent"),
    SettingsEntry(SettingsCategory.CONNECTION, Res.string.settings_torrent_upnp, "upnp router yönlendirici port nat"),
    SettingsEntry(SettingsCategory.CONNECTION, Res.string.settings_torrent_natpmp, "nat-pmp pcp router yönlendirici port"),
    SettingsEntry(SettingsCategory.BITTORRENT, Res.string.settings_torrent_anonymous, "anonymous anonim privacy gizlilik"),
    SettingsEntry(SettingsCategory.BITTORRENT, Res.string.settings_torrent_announce_ip, "announce ip tracker izleyici adres"),
    SettingsEntry(SettingsCategory.BITTORRENT, Res.string.settings_torrent_extra_trackers, "tracker izleyici add ekle"),
    SettingsEntry(SettingsCategory.BITTORRENT, Res.string.settings_torrent_public_trackers, "tracker izleyici list liste public genel"),
    SettingsEntry(SettingsCategory.BITTORRENT, Res.string.settings_torrent_filter, "ip filter süzgeç block list engel ipfilter p2p"),
    SettingsEntry(SettingsCategory.BITTORRENT, Res.string.settings_torrent_filter_url, "ip filter süzgeç block list engel address adres"),
    SettingsEntry(SettingsCategory.BITTORRENT, Res.string.settings_torrent_filter_trackers, "ip filter süzgeç tracker izleyici"),
    SettingsEntry(SettingsCategory.BITTORRENT, Res.string.settings_torrent_open_files, "open files açık dosya disk"),
    SettingsEntry(SettingsCategory.BITTORRENT, Res.string.settings_torrent_hashing, "hash check denetim threads"),
    SettingsEntry(SettingsCategory.BITTORRENT, Res.string.settings_torrent_release_cache, "cache önbellek memory bellek"),
    SettingsEntry(SettingsCategory.BITTORRENT, Res.string.settings_torrent_file_limit, "limit sınır size boyut"),
    SettingsEntry(SettingsCategory.BITTORRENT, Res.string.settings_torrent_items, "limit sınır bdecode"),
    SettingsEntry(SettingsCategory.BITTORRENT, Res.string.settings_torrent_depth, "limit sınır bdecode depth derinlik"),
    SettingsEntry(SettingsCategory.BITTORRENT, Res.string.settings_torrent_announces, "announce tracker izleyici limit sınır"),
    SettingsEntry(SettingsCategory.BITTORRENT, Res.string.settings_torrent_stop_wait, "stop durdur tracker izleyici timeout süre"),
    SettingsEntry(SettingsCategory.CONNECTION, Res.string.settings_torrent_peers, "peers eşler torrent connections bağlantılar"),
    SettingsEntry(SettingsCategory.STREAMS, Res.string.settings_join_early, "join merge stream birleştir akış"),
    SettingsEntry(SettingsCategory.STREAMS, Res.string.settings_web_ready, "web faststart mp4 video"),
    SettingsEntry(SettingsCategory.VIDEO, Res.string.settings_video_height, "resolution quality çözünürlük kalite 1080p"),
    SettingsEntry(SettingsCategory.VIDEO, Res.string.settings_video_compatible, "h264 aac compatible uyumlu"),
    SettingsEntry(SettingsCategory.VIDEO, Res.string.settings_video_audio_language, "audio sound language ses dil"),
    SettingsEntry(SettingsCategory.VIDEO, Res.string.settings_video_subtitle_languages, "subtitle altyazı dil"),
    SettingsEntry(SettingsCategory.YTDLP, Res.string.settings_ytdlp, "yt-dlp youtube video helper yardımcı"),
    SettingsEntry(SettingsCategory.YTDLP, Res.string.ytdlp_channel, "channel nightly master stable kanal gecelik"),
    SettingsEntry(SettingsCategory.YTDLP, Res.string.ytdlp_check, "update güncelleme denetle"),
    SettingsEntry(SettingsCategory.CONNECTION, Res.string.settings_default_connections, "connections threads segments bağlantı parça"),
    SettingsEntry(SettingsCategory.CONNECTION, Res.string.settings_http2, "http2 http/2 protocol protokol"),
    SettingsEntry(SettingsCategory.CONNECTION, Res.string.settings_user_agents, "user agent kimlik tarayıcı browser identity"),
    SettingsEntry(SettingsCategory.PROXY, Res.string.settings_proxy_manual, "proxy socks socks5 socks4 http vekil manual elle"),
    SettingsEntry(SettingsCategory.PROXY, Res.string.proxy_remote_dns, "remote dns socks5h uzak çözümle"),
    SettingsEntry(SettingsCategory.PROXY, Res.string.proxy_use_for, "proxy http https protocol protokol"),
    SettingsEntry(SettingsCategory.DNS, Res.string.dns_provider, "dns cloudflare google quad9 adguard nextdns sağlayıcı resolver"),
    SettingsEntry(SettingsCategory.DNS, Res.string.dns_protocol, "dns doh dot tls https encrypted şifreli"),
    SettingsEntry(SettingsCategory.DNS, Res.string.dns_fallback, "dns fallback system sistem yedek"),
    SettingsEntry(SettingsCategory.SITE_RULES, Res.string.site_rule_add, "site rule kural referer cookie çerez"),
    SettingsEntry(SettingsCategory.SERVERS, Res.string.settings_servers_forget_all, "server limit ban 429 503 sunucu sınır yasak"),
    SettingsEntry(SettingsCategory.REMOTE, Res.string.device_name, "device name phone cihaz adı telefon isim"),
    SettingsEntry(SettingsCategory.REMOTE, Res.string.device_add, "pair device computer phone send eşleştir cihaz bilgisayar telefon gönder ekle"),
    SettingsEntry(SettingsCategory.REMOTE, Res.string.settings_receive_links, "remote computer bilgisayar link pair eşle uzaktan request istek gelen"),
    SettingsEntry(SettingsCategory.REMOTE, Res.string.settings_accept_requests, "accept auto request istek kabul onay otomatik"),
    SettingsEntry(SettingsCategory.REMOTE, Res.string.settings_accept_files, "accept auto file device dosya cihaz kabul al otomatik"),
    SettingsEntry(SettingsCategory.REMOTE, Res.string.settings_local_send_limit, "send speed limit local device gönder hız sınır yerel cihaz"),
    SettingsEntry(SettingsCategory.REMOTE, Res.string.settings_local_receive_limit, "receive speed limit local device al hız sınır yerel cihaz"),
    SettingsEntry(SettingsCategory.REMOTE, Res.string.settings_local_hotspot, "hotspot tethering share internet mobile data erişim noktası internet paylaş mobil veri"),
    SettingsEntry(SettingsCategory.BROWSER, Res.string.browser_link_repair, "extension firefox eklenti tarayıcı"),
    SettingsEntry(SettingsCategory.ABOUT, Res.string.about_source, "about github version hakkında sürüm kaynak"),
    SettingsEntry(SettingsCategory.ABOUT, Res.string.about_libraries, "license libraries lisans kütüphane"),
    SettingsEntry(SettingsCategory.APPEARANCE, Res.string.settings_dynamic, "dynamic material you wallpaper dinamik duvar kağıdı renk"),
    SettingsEntry(SettingsCategory.VIDEO, Res.string.settings_video_auto_subtitles, "subtitle auto generated altyazı otomatik"),
    SettingsEntry(SettingsCategory.VIDEO, Res.string.settings_video_subtitles_beside, "subtitle srt separate altyazı ayrı dosya"),
    SettingsEntry(SettingsCategory.YTDLP, Res.string.ytdlp_auto_update, "yt-dlp auto update otomatik kendiliğinden güncelle"),
    SettingsEntry(SettingsCategory.YTDLP, Res.string.ytdlp_update_on_failure, "yt-dlp retry fail güncelle okunamıyor yeniden dene"),
    SettingsEntry(SettingsCategory.YTDLP, Res.string.ytdlp_check_metered, "yt-dlp metered tarifeli mobil veri güncelleme"),
    SettingsEntry(SettingsCategory.PROXY, Res.string.settings_proxy_system, "proxy system sistem vekil"),
    SettingsEntry(SettingsCategory.PROXY, Res.string.settings_proxy_none, "proxy none direct yok doğrudan vekil"),
    SettingsEntry(SettingsCategory.DNS, Res.string.dns_when, "dns mode when block system sistem engel ne zaman"),
    SettingsEntry(SettingsCategory.REMOTE, Res.string.link_pairing, "pairing address code eşleştirme adres kod"),
    SettingsEntry(SettingsCategory.REMOTE, Res.string.link_code_renew, "pairing new code yeni kod eşleştirme"),
    SettingsEntry(SettingsCategory.NOTIFICATIONS, Res.string.perm_notifications, "notification permission izin bildirim"),
    SettingsEntry(SettingsCategory.PERMISSIONS, Res.string.perm_battery, "battery pil optimizasyon arka plan izin"),
    SettingsEntry(SettingsCategory.PERMISSIONS, Res.string.perm_all_files, "storage files depolama dosya erişim izin"),
    SettingsEntry(SettingsCategory.PERMISSIONS, Res.string.perm_alarms, "alarm schedule zamanlama izin"),
    SettingsEntry(SettingsCategory.ABOUT, Res.string.about_issues, "bug issue report hata sorun bildir"),
    SettingsEntry(SettingsCategory.ABOUT, Res.string.about_license, "license cc by-nc-sa lisans"),
)

/** One search result: a setting, or a whole page when [entry] is null; [titleRange] is the matched part of the title. */
data class SettingsHit(val entry: SettingsEntry?, val category: SettingsCategory, val title: String, val titleRange: IntRange?, val snippet: String)

/** The results, and whether a typo had to be forgiven to find them. */
data class SettingsSearch(val hits: List<SettingsHit>, val fuzzy: Boolean)

private const val MAX_RESULTS = 30
private const val MAX_PAGES = 2
private const val SNIPPET_LEAD = 24
private const val TYPO_TIER = 8

/** Text lowered and stripped of accents and joining marks, with the index of the original character of each folded one. */
private class Folded(text: String) {
    val chars = StringBuilder()
    val from = ArrayList<Int>()

    init {
        text.forEachIndexed { i, c ->
            if (c in "-/.'’()\u0307") return@forEachIndexed
            val base = when (c) {
                'İ', 'I', 'ı', 'î', 'í' -> 'i'
                'ç', 'Ç' -> 'c'
                'ğ', 'Ğ' -> 'g'
                'ö', 'Ö', 'ó', 'ò' -> 'o'
                'ş', 'Ş' -> 's'
                'ü', 'Ü', 'û', 'ú' -> 'u'
                'â', 'á', 'à', 'ä' -> 'a'
                'é', 'è', 'ê', 'ë' -> 'e'
                else -> null
            }
            if (base != null) {
                chars.append(base); from.add(i)
            } else {
                for (l in c.lowercase()) if (l != '\u0307') { chars.append(l); from.add(i) }
            }
        }
    }

    val text get() = chars.toString()
    val words get() = text.split(' ').filter { it.isNotEmpty() }
}

fun foldForSearch(text: String): String = Folded(text).text

/** Optimal string alignment distance: swapping two neighbouring letters counts as one edit. */
private fun distance(a: String, b: String): Int {
    val d = Array(a.length + 1) { IntArray(b.length + 1) }
    for (i in 0..a.length) d[i][0] = i
    for (j in 0..b.length) d[0][j] = j
    for (i in 1..a.length) for (j in 1..b.length) {
        val cost = if (a[i - 1] == b[j - 1]) 0 else 1
        var best = minOf(d[i - 1][j] + 1, d[i][j - 1] + 1, d[i - 1][j - 1] + cost)
        if (i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1]) best = minOf(best, d[i - 2][j - 2] + 1)
        d[i][j] = best
    }
    return d[a.length][b.length]
}

private class Candidate(val entry: SettingsEntry, val title: String, val description: String, page: String) {
    val foldedTitle = Folded(title)
    val keywords = Folded(entry.keywords)
    val foldedDescription = Folded(description)
    val page = Folded(page).text
}

/** The best tier [word] reaches in [c], smaller being better, or null if it isn't there. */
private fun tier(c: Candidate, word: String, forgiving: Boolean): Int? {
    val t = c.foldedTitle.text
    val k = c.keywords.text
    val d = c.foldedDescription.text
    val strict = when {
        t.startsWith(word) -> 0
        c.foldedTitle.words.any { it.startsWith(word) } -> 1
        word in t -> 2
        c.keywords.words.any { it.startsWith(word) } -> 3
        word in k -> 4
        c.foldedDescription.words.any { it.startsWith(word) } -> 5
        word in d -> 6
        word in c.page -> 7
        else -> null
    }
    if (strict != null || !forgiving || word.length < 4) return strict
    fun near(w: String) = distance(word, w) <= 1 ||
        (word.length - 1..word.length + 1).any { n -> n < w.length && distance(word, w.take(n)) <= 1 }
    return if (c.foldedTitle.words.any(::near) || c.keywords.words.any(::near)) TYPO_TIER else null
}

private fun marked(c: Candidate, words: List<String>): IntRange? {
    val t = c.foldedTitle.text
    for (w in words) {
        val at = t.indexOf(w)
        if (at >= 0) return c.foldedTitle.from[at]..c.foldedTitle.from[at + w.length - 1]
    }
    return null
}

private fun snippet(c: Candidate, words: List<String>): String {
    val d = c.foldedDescription.text
    val at = words.map { d.indexOf(it) }.firstOrNull { it >= 0 }?.let { c.foldedDescription.from[it] } ?: return c.description
    if (at <= SNIPPET_LEAD) return c.description
    var begin = at - SNIPPET_LEAD
    while (begin < at && !c.description[begin - 1].isWhitespace()) begin++
    return "…" + c.description.substring(begin)
}

/**
 * The settings and pages every typed word leads to, best first: words found at the start of a title rank above those
 * in its middle, then in the keywords, the description and the page name. [titles] and [descriptions] give each
 * entry's texts and [pages] each page's name.
 */
fun searchSettings(
    query: String,
    entries: List<SettingsEntry>,
    titles: (SettingsEntry) -> String,
    descriptions: (SettingsEntry) -> String,
    pages: Map<SettingsCategory, String>,
): SettingsSearch {
    val words = foldForSearch(query).split(' ').filter { it.isNotBlank() }
    if (words.isEmpty()) return SettingsSearch(emptyList(), false)
    val pageHits = pages.entries
        .filter { (_, name) -> words.all { w -> Folded(name).words.any { it.startsWith(w) } } }
        .take(MAX_PAGES)
        .map { (category, name) -> SettingsHit(null, category, name, null, "") }
    val candidates = entries.map { Candidate(it, titles(it), descriptions(it), pages[it.category].orEmpty()) }
    for (forgiving in listOf(false, true)) {
        val ranked = candidates.mapIndexedNotNull { i, c ->
            val tiers = words.map { tier(c, it, forgiving) ?: return@mapIndexedNotNull null }
            Triple(tiers.sum(), c.foldedTitle.text.length, i)
        }
        if (ranked.isEmpty() && pageHits.isEmpty()) continue
        val hits = ranked.sortedWith(compareBy({ it.first }, { it.second }, { it.third })).take(MAX_RESULTS).map { (_, _, i) ->
            val c = candidates[i]
            SettingsHit(c.entry, c.entry.category, c.title, marked(c, words), snippet(c, words))
        }
        return SettingsSearch(pageHits + hits, forgiving)
    }
    return SettingsSearch(emptyList(), false)
}
