package dev.saganak.core

import dev.saganak.data.DownloadItem
import dev.saganak.data.FileRow
import dev.saganak.data.StatsDb
import dev.saganak.data.TrafficRow
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.net.URI
import java.time.Instant
import java.time.LocalDate
import java.time.ZoneId
import java.time.ZonedDateTime
import java.time.temporal.ChronoUnit

/** [DAY] is a day the user picks. */
enum class StatsPeriod { TODAY, YESTERDAY, DAY, WEEK, MONTH, YEAR, ALL }

/** A bar in the chart: [start] is the local start time (epoch ms), inclusive. */
data class StatsBucket(val start: Long, val bytes: Long)

data class DomainStat(val domain: String, val bytes: Long, val files: Int)
data class CategoryStat(val category: String, val bytes: Long, val files: Int)

data class StatsReport(
    val period: StatsPeriod,
    /** The picked day for [StatsPeriod.DAY]; null otherwise. */
    val day: LocalDate?,
    /** The bars' time unit; labels are formatted by it. */
    val unit: ChronoUnit,
    val buckets: List<StatsBucket>,
    val bytes: Long,
    val completed: Int,
    val failed: Int,
    val averageSpeed: Long,
    val peakSpeed: Long,
    val activeMs: Long,
    val busiestDay: Pair<LocalDate, Long>?,
    val domains: List<DomainStat>,
    val categories: List<CategoryStat>,
    val largest: FileRow?,
    val fastest: FileRow?,
    val allTimeBytes: Long,
    val allTimeFiles: Int,
    val firstRecord: Long?,
)

/**
 * Accumulates download traffic in memory, writes it to [StatsDb] every few seconds and produces reports.
 * All database work runs in order on a single thread.
 */
@OptIn(ExperimentalCoroutinesApi::class)
class StatsRecorder(private val db: StatsDb) {

    private val writer = Dispatchers.IO.limitedParallelism(1)
    private val scope = CoroutineScope(SupervisorJob() + writer)
    private val pending = HashMap<Pair<Long, String>, LongArray>()

    private val _version = MutableStateFlow(0L)
    /** Increases with every write; the screen watches it to refresh the report. */
    val version: StateFlow<Long> = _version.asStateFlow()

    init {
        scope.launch {
            while (true) {
                delay(FLUSH_INTERVAL_MS)
                flushNow()
            }
        }
    }

    fun addBytes(url: String, bytes: Long, speed: Long) {
        if (bytes <= 0 && speed <= 0) return
        val key = currentHour() to domainOf(url)
        synchronized(pending) {
            val acc = pending.getOrPut(key) { LongArray(2) }
            acc[0] += bytes.coerceAtLeast(0)
            acc[1] = maxOf(acc[1], speed)
        }
    }

    fun flush() {
        scope.launch { flushNow() }
    }

    fun fileFinished(item: DownloadItem, completed: Boolean) {
        val row = FileRow(
            name = item.fileName,
            domain = domainOf(item.url),
            category = item.category.name,
            size = if (completed) item.totalBytes.coerceAtLeast(0) else item.downloadedBytes,
            activeMs = item.activeMs,
            completed = completed,
            finishedAt = System.currentTimeMillis(),
        )
        scope.launch {
            flushNow()
            db.recordFile(row)
            _version.value++
        }
    }

    fun clear() {
        scope.launch {
            synchronized(pending) { pending.clear() }
            db.clear()
            _version.value++
        }
    }

    suspend fun report(period: StatsPeriod, day: LocalDate? = null, zone: ZoneId = ZoneId.systemDefault()): StatsReport = withContext(writer) {
        flushNow()
        val first = db.firstHour()
        val now = ZonedDateTime.now(zone)
        val (unit, start) = range(period, now, first, zone, day)
        val end = end(period, now, start)
        val traffic = db.traffic(start.toEpochSecond() / 3600 - 1)
            .filter { it.hour * 3600 >= start.toEpochSecond() && it.hour * 3600 < end.toEpochSecond() }
        val files = db.files(start.toInstant().toEpochMilli()).filter { it.finishedAt < end.toInstant().toEpochMilli() }
        val all = db.traffic(Long.MIN_VALUE)
        val allFiles = db.files(0)
        build(period, unit, start, end, zone, traffic, files, all, allFiles, first, day.takeIf { period == StatsPeriod.DAY })
    }

    private fun flushNow() {
        val rows = synchronized(pending) {
            val list = pending.map { (k, v) -> TrafficRow(k.first, k.second, v[0], v[1]) }
            pending.clear()
            list
        }
        if (rows.isEmpty()) return
        runCatching { db.addTraffic(rows) }
        _version.value++
    }

    companion object {
        const val FLUSH_INTERVAL_MS = 10_000L

        fun currentHour(): Long = System.currentTimeMillis() / 3_600_000

        fun domainOf(url: String): String =
            runCatching { URI(url).host }.getOrNull()?.lowercase()?.removePrefix("www.")?.ifBlank { null } ?: "?"

        /** The period's bar unit and local start. */
        fun range(period: StatsPeriod, now: ZonedDateTime, firstHour: Long?, zone: ZoneId, day: LocalDate? = null): Pair<ChronoUnit, ZonedDateTime> {
            val today = now.truncatedTo(ChronoUnit.DAYS)
            return when (period) {
                StatsPeriod.TODAY -> ChronoUnit.HOURS to today
                StatsPeriod.YESTERDAY -> ChronoUnit.HOURS to today.minusDays(1)
                StatsPeriod.DAY -> ChronoUnit.HOURS to (day?.atStartOfDay(zone) ?: today)
                StatsPeriod.WEEK -> ChronoUnit.DAYS to today.minusDays(6)
                StatsPeriod.MONTH -> ChronoUnit.DAYS to today.minusDays(29)
                StatsPeriod.YEAR -> ChronoUnit.MONTHS to today.withDayOfMonth(1).minusMonths(11)
                StatsPeriod.ALL -> {
                    val first = firstHour?.let { Instant.ofEpochSecond(it * 3600).atZone(zone) } ?: now
                    val monthStart = first.truncatedTo(ChronoUnit.DAYS).withDayOfMonth(1)
                    if (ChronoUnit.MONTHS.between(monthStart, now) > 24) ChronoUnit.YEARS to monthStart.withDayOfYear(1)
                    else ChronoUnit.MONTHS to monthStart
                }
            }
        }

        /** Where the period ends (exclusive): the end of a single past day, else now. */
        fun end(period: StatsPeriod, now: ZonedDateTime, start: ZonedDateTime): ZonedDateTime =
            if (period == StatsPeriod.YESTERDAY || period == StatsPeriod.DAY) minOf(start.plusDays(1), now) else now

        fun build(
            period: StatsPeriod,
            unit: ChronoUnit,
            start: ZonedDateTime,
            now: ZonedDateTime,
            zone: ZoneId,
            traffic: List<TrafficRow>,
            files: List<FileRow>,
            allTraffic: List<TrafficRow>,
            allFiles: List<FileRow>,
            firstHour: Long?,
            day: LocalDate? = null,
        ): StatsReport {
            val starts = generateSequence(start) { it.plus(1, unit) }
                .takeWhile { if (period == StatsPeriod.YESTERDAY || period == StatsPeriod.DAY) it.isBefore(start.plusDays(1)) else !it.isAfter(now) }
                .toList()
            val sums = LongArray(starts.size)
            for (t in traffic) {
                val time = Instant.ofEpochSecond(t.hour * 3600).atZone(zone)
                val index = starts.indexOfLast { !it.isAfter(time) }
                if (index >= 0) sums[index] += t.bytes
            }
            val completed = files.filter { it.completed }
            val activeMs = completed.sumOf { it.activeMs }
            val busiest = traffic
                .groupBy { Instant.ofEpochSecond(it.hour * 3600).atZone(zone).toLocalDate() }
                .mapValues { (_, rows) -> rows.sumOf { it.bytes } }
                .maxByOrNull { it.value }
                ?.toPair()
                ?.takeIf { it.second > 0 }
            val fileCounts = files.groupingBy { it.domain }.eachCount()
            val domains = traffic.groupBy { it.domain }
                .map { (d, rows) -> DomainStat(d, rows.sumOf { it.bytes }, fileCounts[d] ?: 0) }
                .sortedByDescending { it.bytes }
                .take(TOP_DOMAINS)
            val categories = completed.groupBy { it.category }
                .map { (c, rows) -> CategoryStat(c, rows.sumOf { it.size }, rows.size) }
                .sortedByDescending { it.bytes }
            return StatsReport(
                period = period,
                day = day,
                unit = unit,
                buckets = starts.mapIndexed { i, s -> StatsBucket(s.toInstant().toEpochMilli(), sums[i]) },
                bytes = traffic.sumOf { it.bytes },
                completed = completed.size,
                failed = files.count { !it.completed },
                averageSpeed = if (activeMs > 0) completed.sumOf { it.size } * 1000 / activeMs else 0,
                peakSpeed = traffic.maxOfOrNull { it.peak } ?: 0,
                activeMs = activeMs,
                busiestDay = busiest,
                domains = domains,
                categories = categories,
                largest = completed.maxByOrNull { it.size },
                fastest = completed.filter { it.activeMs > 0 && it.size >= MIN_FASTEST_SIZE }.maxByOrNull { it.size * 1000 / it.activeMs },
                allTimeBytes = allTraffic.sumOf { it.bytes },
                allTimeFiles = allFiles.count { it.completed },
                firstRecord = firstHour?.let { it * 3_600_000 },
            )
        }

        private const val TOP_DOMAINS = 10
        private const val MIN_FASTEST_SIZE = 1024 * 1024L
    }
}
