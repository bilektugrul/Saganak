package dev.saganak.core

import dev.saganak.resources.*
import dev.saganak.resources.Res
import org.jetbrains.compose.resources.StringResource
import android.content.Context
import android.os.Build
import android.util.Log
import dev.saganak.BuildConfig
import dev.saganak.data.DownloadItem
import dev.saganak.data.LogCategory
import dev.saganak.data.LogDb
import dev.saganak.data.LogEntry
import dev.saganak.data.LogFilter
import dev.saganak.data.LogLevel
import dev.saganak.data.Prefs
import dev.saganak.engine.Format
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

/**
 * Uygulama günlüğü. [log] çağıranı bloklamaz: kayıtlar tek bir yazıcıda toplanıp toplu yazılır,
 * aynı indirmenin aynı mesajı kısa sürede tekrar gelirse yeni satır yerine tekrar sayacı artar.
 */
class Logger(private val context: Context, private val db: LogDb, private val prefs: Prefs) {

    private class Seen(val rowId: Long, var last: Long)

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO.limitedParallelism(1))
    private val channel = Channel<LogEntry>(Channel.UNLIMITED)
    private val recent = HashMap<String, Seen>()
    private var writesSincePrune = 0

    private val _version = MutableStateFlow(0L)
    /** Her yazımda artar; ekranlar bununla yenilenir. */
    val version: StateFlow<Long> = _version.asStateFlow()

    init {
        scope.launch {
            runCatching { db.prune(System.currentTimeMillis() - RETENTION_MS, MAX_ROWS) }
            while (true) {
                val first = channel.receive()
                delay(FLUSH_DELAY_MS)
                val batch = arrayListOf(first)
                while (batch.size < MAX_BATCH) batch += channel.tryReceive().getOrNull() ?: break
                runCatching { write(batch) }.onFailure { Log.w(TAG, "log yazılamadı", it) }
            }
        }
    }

    fun log(level: LogLevel, category: LogCategory, message: String, item: DownloadItem? = null, detail: String? = null) {
        if (level == LogLevel.DEBUG && !prefs.current.verboseLog) return
        val entry = LogEntry(
            id = 0, time = System.currentTimeMillis(), level = level, category = category,
            downloadId = item?.id, title = item?.fileName, message = mask(message),
            detail = detail?.let { mask(it).take(MAX_DETAIL) }, repeat = 1,
        )
        if (BuildConfig.DEBUG) Log.println(level.priority(), TAG, "[${category.name}] ${item?.id ?: "-"} ${entry.message}")
        channel.trySend(entry)
    }

    fun log(
        level: LogLevel,
        category: LogCategory,
        res: StringResource,
        vararg args: Any?,
        item: DownloadItem? = null,
        detail: String? = null,
    ) {
        if (level == LogLevel.DEBUG && !prefs.current.verboseLog) return
        log(level, category, str(res, *args), item, detail)
    }

    fun bytes(n: Long): String = Format.bytes(n)

    fun duration(seconds: Long): String = Format.duration(
        seconds, str(Res.string.unit_hour), str(Res.string.unit_minute), str(Res.string.unit_second),
    )

    suspend fun query(filter: LogFilter): List<LogEntry> = withContext(Dispatchers.IO) { db.query(filter) }

    fun clear(downloadId: Long? = null) {
        scope.launch {
            db.clear(downloadId)
            synchronized(recent) { recent.clear() }
            _version.value++
        }
    }

    /** Süzgece uyan kayıtları düz metin dosyasına yazar (paylaşmak için). */
    suspend fun export(filter: LogFilter, heading: String?): File = withContext(Dispatchers.IO) {
        val entries = db.query(filter.copy(limit = MAX_ROWS)).asReversed()
        val dir = File(context.cacheDir, "logs").apply { mkdirs() }
        dir.listFiles()?.forEach { it.delete() }
        val stamp = SimpleDateFormat("yyyyMMdd-HHmmss", Locale.US).format(Date())
        val file = File(dir, "saganak-$stamp.txt")
        val time = SimpleDateFormat("yyyy-MM-dd HH:mm:ss.SSS", Locale.US)
        file.bufferedWriter().use { w ->
            w.appendLine("Sağanak ${BuildConfig.VERSION_NAME} (${BuildConfig.VERSION_CODE})")
            w.appendLine("Android ${Build.VERSION.RELEASE} (SDK ${Build.VERSION.SDK_INT}) · ${Build.MANUFACTURER} ${Build.MODEL}")
            w.appendLine("${time.format(Date())} · ${heading ?: "-"} · ${filter.minLevel.name}+")
            w.appendLine()
            for (e in entries) {
                w.append(time.format(Date(e.time))).append(' ')
                    .append(e.level.name.first()).append(' ')
                    .append(e.category.name.padEnd(10)).append(' ')
                if (e.downloadId != null) w.append('#').append(e.downloadId.toString()).append(' ').append(e.title.orEmpty()).append("  ")
                w.append(e.message)
                if (e.repeat > 1) w.append("  ×").append(e.repeat.toString())
                w.appendLine()
                e.detail?.lineSequence()?.forEach { w.append("        ").appendLine(it) }
            }
        }
        file
    }

    private fun write(batch: List<LogEntry>) {
        val fresh = ArrayList<LogEntry>()
        val freshLast = ArrayList<Long>()
        val freshKeys = ArrayList<String>()
        val inBatch = HashMap<String, Int>()
        val repeats = HashMap<Long, Int>()
        synchronized(recent) {
            for (e in batch) {
                val key = "${e.downloadId}|${e.category}|${e.message}"
                val seen = recent[key]
                val index = inBatch[key]
                when {
                    seen != null && e.time - seen.last < MERGE_WINDOW_MS -> {
                        repeats[seen.rowId] = (repeats[seen.rowId] ?: 0) + 1
                        seen.last = e.time
                    }
                    index != null && e.time - freshLast[index] < MERGE_WINDOW_MS -> {
                        fresh[index] = fresh[index].copy(repeat = fresh[index].repeat + 1)
                        freshLast[index] = e.time
                    }
                    else -> {
                        inBatch[key] = fresh.size
                        fresh += e
                        freshLast += e.time
                        freshKeys += key
                    }
                }
            }
        }
        val ids = db.write(fresh, repeats)
        val now = System.currentTimeMillis()
        synchronized(recent) {
            ids.forEachIndexed { i, id -> if (id > 0) recent[freshKeys[i]] = Seen(id, freshLast[i]) }
            recent.values.removeAll { now - it.last > MERGE_WINDOW_MS }
        }
        writesSincePrune += fresh.size
        if (writesSincePrune >= PRUNE_EVERY) {
            writesSincePrune = 0
            db.prune(now - RETENTION_MS, MAX_ROWS)
        }
        _version.value++
    }

    private fun LogLevel.priority() = when (this) {
        LogLevel.DEBUG -> Log.DEBUG
        LogLevel.INFO -> Log.INFO
        LogLevel.WARN -> Log.WARN
        LogLevel.ERROR -> Log.ERROR
    }

    companion object {
        private const val TAG = "Saganak"
        private const val FLUSH_DELAY_MS = 300L
        private const val MAX_BATCH = 500
        private const val MERGE_WINDOW_MS = 10_000L
        private const val PRUNE_EVERY = 500
        private const val MAX_DETAIL = 4_000
        const val RETENTION_MS = 7L * 24 * 3600 * 1000
        const val MAX_ROWS = 5_000

        private val URL = Regex("""https?://[^\s"'<>]+""", RegexOption.IGNORE_CASE)
        /** Yol içinde imza/kimlik gibi duran uzun parçalar (dosya adları noktalı olduğu için eşleşmez). */
        private val TOKEN = Regex("""(?<=/)[A-Za-z0-9_\-=%]{24,}(?=/|$)""")

        /** Sorgu dizesini ve parçayı atar, çok uzun yolu kısaltır; imzalı bağlantılardaki token'lar günlüğe girmez. */
        fun maskUrl(url: String): String {
            val cut = url.indexOfAny(charArrayOf('?', '#'))
            var base = (if (cut >= 0) url.substring(0, cut) else url).replace(TOKEN) { it.value.take(6) + "…" }
            if (base.length > 100) base = base.take(64) + "…" + base.takeLast(32)
            return if (cut >= 0) "$base?…" else base
        }

        fun mask(text: String): String = URL.replace(text) { maskUrl(it.value) }
    }
}
