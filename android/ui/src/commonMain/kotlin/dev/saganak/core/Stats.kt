package dev.saganak.core

import dev.saganak.core.ffi.FfiFileRow
import dev.saganak.core.ffi.FfiStatsReport
import java.time.LocalDate
import java.time.temporal.ChronoUnit

/** Summary of a finished or failed download. */
data class FileRow(
    val id: Long,
    val name: String,
    val domain: String,
    val category: String,
    val size: Long,
    val activeMs: Long,
    val completed: Boolean,
    val finishedAt: Long,
)

/** [DAYS] runs from one day the user picks to another, both included. */
enum class StatsPeriod { TODAY, YESTERDAY, WEEK, MONTH, YEAR, ALL, DAYS }

/** A bar in the chart: [start] is the local start time (epoch ms), inclusive. */
data class StatsBucket(val start: Long, val bytes: Long, val uploaded: Long)

data class DomainStat(val domain: String, val bytes: Long, val files: Int)
data class CategoryStat(val category: String, val bytes: Long, val files: Int)

data class StatsReport(
    val period: StatsPeriod,
    /** The first and last picked day for [StatsPeriod.DAYS]; null otherwise. */
    val from: LocalDate?,
    val to: LocalDate?,
    /** The bars' time unit; labels are formatted by it. */
    val unit: ChronoUnit,
    val buckets: List<StatsBucket>,
    val bytes: Long,
    val uploaded: Long,
    val ratioPercent: Long,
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
    val allTimeUploaded: Long,
    val allTimeRatioPercent: Long,
    val allTimeFiles: Int,
    val firstRecord: Long?,
)

private fun FfiFileRow.toRow() = FileRow(id, name, domain, category, size, activeMs, true, finishedAt)

fun FfiStatsReport.toReport(period: StatsPeriod, from: LocalDate?, to: LocalDate?) = StatsReport(
    period = period,
    from = from,
    to = to,
    unit = when (unit) {
        "HOUR" -> ChronoUnit.HOURS
        "MONTH" -> ChronoUnit.MONTHS
        "YEAR" -> ChronoUnit.YEARS
        else -> ChronoUnit.DAYS
    },
    buckets = buckets.map { StatsBucket(it.start, it.bytes, it.uploaded) },
    bytes = bytes,
    uploaded = uploaded,
    ratioPercent = ratioPercent,
    completed = completed,
    failed = failed,
    averageSpeed = averageSpeed,
    peakSpeed = peakSpeed,
    activeMs = activeMs,
    busiestDay = busiestDay?.let { LocalDate.parse(it) to busiestDayBytes },
    domains = domains.map { DomainStat(it.name, it.bytes, it.files) },
    categories = categories.map { CategoryStat(it.name, it.bytes, it.files) },
    largest = largest?.toRow(),
    fastest = fastest?.toRow(),
    allTimeBytes = allTimeBytes,
    allTimeUploaded = allTimeUploaded,
    allTimeRatioPercent = allTimeRatioPercent,
    allTimeFiles = allTimeFiles,
    firstRecord = firstRecord.takeIf { it > 0 },
)
