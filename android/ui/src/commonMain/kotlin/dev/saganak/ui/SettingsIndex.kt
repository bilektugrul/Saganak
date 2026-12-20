package dev.saganak.ui

import org.jetbrains.compose.resources.StringResource
import dev.saganak.resources.*

/** A setting the settings search can find: its page, its title as the page shows it, and words people may type. */
data class SettingsEntry(val category: SettingsCategory, val title: StringResource, val keywords: String)

val SETTINGS_INDEX = listOf(
    SettingsEntry(SettingsCategory.GENERAL, Res.string.settings_language, "language dil türkçe english"),
    SettingsEntry(SettingsCategory.GENERAL, Res.string.settings_clipboard, "clipboard pano copy kopyala link"),
    SettingsEntry(SettingsCategory.GENERAL, Res.string.update_check_at_start, "update güncelleme version sürüm"),
    SettingsEntry(SettingsCategory.GENERAL, Res.string.backup_title, "backup yedek export import dışa içe aktar"),
    SettingsEntry(SettingsCategory.APPEARANCE, Res.string.settings_theme, "theme tema dark light koyu açık amoled"),
    SettingsEntry(SettingsCategory.APPEARANCE, Res.string.settings_accent, "accent color renk vurgu dynamic dinamik"),
    SettingsEntry(SettingsCategory.APPEARANCE, Res.string.settings_ui_scale, "scale size zoom boyut ölçek"),
    SettingsEntry(SettingsCategory.APPEARANCE, Res.string.settings_density, "density compact yoğunluk sıkı liste"),
    SettingsEntry(SettingsCategory.APPEARANCE, Res.string.settings_segment_map, "segment map parça harita"),
    SettingsEntry(SettingsCategory.APPEARANCE, Res.string.settings_corner, "corner radius köşe yuvarlak"),
    SettingsEntry(SettingsCategory.REGIONAL, Res.string.settings_bits, "bits bit mbps units birim hız"),
    SettingsEntry(SettingsCategory.NOTIFICATIONS, Res.string.settings_notify_each, "notification bildirim"),
    SettingsEntry(SettingsCategory.DOWNLOADS, Res.string.settings_max_concurrent, "simultaneous concurrent eşzamanlı aynı anda"),
    SettingsEntry(SettingsCategory.QUEUES, Res.string.queue_add, "queue queues kuyruk kuyruklar new yeni ekle add"),
    SettingsEntry(SettingsCategory.QUEUES, Res.string.add_queue_main, "main queue ana kuyruk at a time aynı anda"),
    SettingsEntry(SettingsCategory.QUEUES, Res.string.queue_default, "default queue varsayılan kuyruk new downloads yeni indirmeler"),
    SettingsEntry(SettingsCategory.DOWNLOADS, Res.string.settings_retries, "retry retries yeniden dene tekrar"),
    SettingsEntry(SettingsCategory.DOWNLOADS, Res.string.settings_restart_nonresumable, "restart resume devam yeniden başlat"),
    SettingsEntry(SettingsCategory.DOWNLOADS, Res.string.settings_auto_resume, "resume startup devam başlangıç"),
    SettingsEntry(SettingsCategory.SPEED, Res.string.settings_global_limit, "speed limit hız sınır throttle"),
    SettingsEntry(SettingsCategory.SPEED, Res.string.settings_avoid_metered, "metered mobile data tarifeli mobil veri"),
    SettingsEntry(SettingsCategory.SPEED, Res.string.settings_networks, "wifi wired ethernet cellular kablolu şebeke ağ network"),
    SettingsEntry(SettingsCategory.FILES, Res.string.settings_location, "folder location klasör konum dizin directory sd"),
    SettingsEntry(SettingsCategory.FILES, Res.string.settings_hide_default, "hidden gizli nomedia gallery galeri"),
    SettingsEntry(SettingsCategory.FILES, Res.string.settings_category_dirs, "category subfolder kategori alt klasör"),
    SettingsEntry(SettingsCategory.FILES, Res.string.settings_own_dirs, "folder own klasör ayrı"),
    SettingsEntry(SettingsCategory.FILES, Res.string.settings_conflict, "conflict overwrite rename çakışma üzerine yaz ad"),
    SettingsEntry(SettingsCategory.FILES, Res.string.settings_preallocate, "preallocate disk space yer ayır"),
    SettingsEntry(SettingsCategory.DELETING, Res.string.settings_delete_default, "delete sil kaldır record kayıt trash çöp"),
    SettingsEntry(SettingsCategory.DELETING, Res.string.settings_keep_deleted, "deleted silinenler restore geri yükle undo geri al history geçmiş keep tut"),
    SettingsEntry(SettingsCategory.DELETING, Res.string.settings_deleted_days, "clear temizle empty boşalt days gün auto otomatik deleted silinenler"),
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
    SettingsEntry(SettingsCategory.REMOTE, Res.string.settings_receive_links, "remote computer bilgisayar link pair eşle uzaktan"),
    SettingsEntry(SettingsCategory.BROWSER, Res.string.browser_link_repair, "extension firefox eklenti tarayıcı"),
    SettingsEntry(SettingsCategory.ABOUT, Res.string.about_source, "about github version hakkında sürüm kaynak"),
    SettingsEntry(SettingsCategory.ABOUT, Res.string.about_libraries, "license libraries lisans kütüphane"),
    SettingsEntry(SettingsCategory.APPEARANCE, Res.string.settings_dynamic, "dynamic material you wallpaper dinamik duvar kağıdı renk"),
    SettingsEntry(SettingsCategory.VIDEO, Res.string.settings_video_auto_subtitles, "subtitle auto generated altyazı otomatik"),
    SettingsEntry(SettingsCategory.VIDEO, Res.string.settings_video_subtitles_beside, "subtitle srt separate altyazı ayrı dosya"),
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

/** Lower case without accents, so "proxi", "PROXY" and "çöp" find what "Proxy" and "çop" say. */
fun foldForSearch(text: String): String = buildString {
    for (c in text.lowercase()) {
        append(
            when (c) {
                'ç' -> 'c'
                'ğ' -> 'g'
                'ı', 'î' -> 'i'
                'ö' -> 'o'
                'ş' -> 's'
                'ü', 'û' -> 'u'
                'â' -> 'a'
                else -> c
            },
        )
    }
}

/** The entries every typed word appears in, those with a word in the title first; [titles] gives each title's text. */
fun searchSettings(query: String, entries: List<SettingsEntry>, titles: (SettingsEntry) -> String): List<SettingsEntry> {
    val words = foldForSearch(query).split(' ').filter { it.isNotBlank() }
    if (words.isEmpty()) return emptyList()
    return entries.mapNotNull { e ->
        val title = foldForSearch(titles(e))
        val all = "$title ${foldForSearch(e.keywords)}"
        if (words.all { it in all }) (words.any { it in title }) to e else null
    }.sortedBy { !it.first }.map { it.second }.take(30)
}
