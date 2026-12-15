package dev.saganak.core

import dev.saganak.data.FileRow
import dev.saganak.data.TrafficRow
import org.junit.Assert.assertEquals
import org.junit.Test
import java.time.LocalDate
import java.time.ZoneId
import java.time.ZonedDateTime
import java.time.temporal.ChronoUnit

class StatsRangeTest {

    private val zone = ZoneId.of("Europe/Istanbul")
    private val now = ZonedDateTime.of(2026, 12, 15, 13, 30, 0, 0, zone)

    @Test fun yesterdayCoversTheWholePreviousDay() {
        val (unit, start) = StatsRecorder.range(StatsPeriod.YESTERDAY, now, null, zone)
        val end = StatsRecorder.end(StatsPeriod.YESTERDAY, now, start)
        assertEquals(ChronoUnit.HOURS, unit)
        assertEquals(ZonedDateTime.of(2026, 12, 14, 0, 0, 0, 0, zone), start)
        assertEquals(ZonedDateTime.of(2026, 12, 15, 0, 0, 0, 0, zone), end)
        val report = StatsRecorder.build(StatsPeriod.YESTERDAY, unit, start, end, zone, emptyList(), emptyList(), emptyList(), emptyList(), null)
        assertEquals(24, report.buckets.size)
    }

    @Test fun pickedDayCountsOnlyThatDay() {
        val day = LocalDate.of(2026, 12, 3)
        val (unit, start) = StatsRecorder.range(StatsPeriod.DAY, now, null, zone, day)
        val end = StatsRecorder.end(StatsPeriod.DAY, now, start)
        val hour = start.plusHours(5).toEpochSecond() / 3600
        val traffic = listOf(TrafficRow(hour, "a.com", 1000, 10))
        val file = FileRow("f", "a.com", "Video", 1000, 2000, true, start.plusHours(5).toInstant().toEpochMilli())
        val report = StatsRecorder.build(StatsPeriod.DAY, unit, start, end, zone, traffic, listOf(file), traffic, listOf(file), hour, day)
        assertEquals(day, report.day)
        assertEquals(24, report.buckets.size)
        assertEquals(1000, report.buckets[5].bytes)
        assertEquals(1, report.completed)
    }

    @Test fun pickedTodayEndsNow() {
        val (_, start) = StatsRecorder.range(StatsPeriod.DAY, now, null, zone, now.toLocalDate())
        assertEquals(now, StatsRecorder.end(StatsPeriod.DAY, now, start))
    }
}
