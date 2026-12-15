package dev.saganak.engine

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test
import java.io.File
import java.nio.ByteBuffer
import java.nio.file.Files
import kotlin.random.Random

class MemorySink(size: Int) : RandomAccessSink {
    var bytes = ByteArray(size)
    @Synchronized override fun write(position: Long, buffer: ByteBuffer) {
        val n = buffer.remaining()
        if (position + n > bytes.size) bytes = bytes.copyOf((position + n).toInt())
        buffer.get(bytes, position.toInt(), n)
    }
    override fun sync() {}
    @Synchronized override fun truncate(size: Long) { bytes = bytes.copyOf(size.toInt()) }
    override fun close() {}
}

class EngineTest {
    private val client = Http.newClient(readTimeoutSec = 10)
    private val data = Random(42).nextBytes(3 * 1024 * 1024 + 123)
    private val servers = ArrayList<TestServer>()

    private fun server(configure: TestServer.() -> Unit = {}) = TestServer(data).apply(configure).also { servers += it }

    @After fun tearDown() { servers.forEach { it.close() } }

    private fun spec(p: ProbeResult, connections: Int = 8) = DownloadSpec(
        url = p.finalUrl, totalLength = p.contentLength, resumeSupport = p.resumeSupport,
        etag = p.etag, lastModified = p.lastModified, connections = connections,
        minSplitSize = 64 * 1024, maxRetries = 5,
    )

    @Test fun probeDetectsResumable(): Unit = runBlocking {
        val s = server { contentDisposition = "attachment; filename*=UTF-8''Caf%C3%A9%20file.bin" }
        val p = Prober(client).probe(s.url)
        assertEquals(ResumeSupport.SUPPORTED, p.resumeSupport)
        assertEquals(data.size.toLong(), p.contentLength)
        assertEquals("Café file.bin", p.fileName)
        assertTrue(p.supportsSegmentation)
    }

    @Test fun probeFallsBackToNeutralAgentWhenBrowserAgentIsDropped(): Unit = runBlocking {
        val s = server { dropBrowserAgents = true }
        val p = Prober(client).probe(s.url, RequestOptions(userAgent = Http.WINDOWS_USER_AGENT))
        assertEquals(Http.NEUTRAL_USER_AGENT, p.userAgent)
        assertEquals(data.size.toLong(), p.contentLength)
        val normal = Prober(client).probe(server().url, RequestOptions(userAgent = Http.WINDOWS_USER_AGENT))
        assertEquals(null, normal.userAgent)
    }

    @Test fun probeDropsRefererThatTheServerRefuses(): Unit = runBlocking {
        val s = server { refuseReferer = true }
        val p = Prober(client).probe(s.url, RequestOptions(referer = "https://other.example/"))
        assertTrue(p.droppedReferer)
        assertEquals(data.size.toLong(), p.contentLength)
        assertEquals(false, Prober(client).probe(server().url, RequestOptions(referer = "https://other.example/")).droppedReferer)
    }

    /** Once Google Drive's quota is used up it returns a page to requests for the whole file, but serves bounded ranges. */
    @Test fun fileServedOnlyInBoundedRangesIsDownloadedInSlices(): Unit = runBlocking {
        val s = server { boundedOnly = 256 * 1024; contentDisposition = "attachment; filename=\"rom.zip\"" }
        val p = Prober(client).probe(s.url)
        assertTrue(p.boundedRanges)
        assertEquals(data.size.toLong(), p.contentLength)
        assertEquals("rom.zip", p.fileName)
        val sink = MemorySink(data.size)
        SegmentedDownloader(client, spec(p, connections = 3).copy(boundedChunk = 200 * 1024), emptyList(), sink).run()
        assertArrayEquals(data, sink.bytes)
        assertEquals("bounded-range mode stays off on a normal server", false, Prober(client).probe(server().url).boundedRanges)

        val strict = server { boundedOnly = 1536 * 1024 }
        val events = java.util.Collections.synchronizedList(ArrayList<EngineEvent>())
        val small = MemorySink(data.size)
        val p2 = Prober(client).probe(strict.url)
        SegmentedDownloader(client, spec(p2, connections = 1).copy(boundedChunk = 4L shl 20), emptyList(), small, onEvent = { events += it }).run()
        assertArrayEquals(data, small.bytes)
        val sizes = events.filterIsInstance<EngineEvent.ChunkShrunk>().map { it.size }
        assertTrue("the slice shrinks when a page arrives: $sizes", sizes.isNotEmpty() && sizes.last() <= 1536 * 1024)
    }

    @Test fun probeDetectsNonResumable(): Unit = runBlocking {
        val s = server { supportRange = false }
        val p = Prober(client).probe(s.url)
        assertEquals(ResumeSupport.NOT_SUPPORTED, p.resumeSupport)
        assertEquals(data.size.toLong(), p.contentLength)
        assertEquals("test file.bin", p.fileName)
    }

    @Test fun probeVerifiesRangesDespiteAcceptRangesNone(): Unit = runBlocking {
        val s = server { misreportRanges = true }
        val p = Prober(client).probe(s.url)
        assertEquals(ResumeSupport.SUPPORTED, p.resumeSupport)
        assertEquals(data.size.toLong(), p.contentLength)
    }

    @Test fun probeHttpError(): Unit = runBlocking {
        val s = server { status = 404 }
        try { Prober(client).probe(s.url); fail() } catch (e: DownloadError.Http) {
            assertEquals(404, e.code); assertTrue(e.linkExpired)
        }
    }

    @Test fun multiSegmentDownloadIsByteExact(): Unit = runBlocking {
        val s = server { chunkDelayMs = 1 }
        val p = Prober(client).probe(s.url)
        val sink = MemorySink(0)
        val d = SegmentedDownloader(client, spec(p, 8), emptyList(), sink)
        val result = d.run()
        assertArrayEquals(data, sink.bytes)
        assertTrue(result.all { it.done })
        assertTrue("many connections should be used", s.rangeRequests.get() >= 8)
    }

    @Test fun connectionLimitIsDetectedAndDownloadCompletes(): Unit = runBlocking {
        for (status in listOf(429, 503, 403)) {
            val s = server { chunkDelayMs = 2; maxConcurrent = 2; limitStatus = status }
            val p = Prober(client).probe(s.url)
            // The probe connection shouldn't hold a slot on the server
            while (s.activeCount > 0) delay(10)
            val sink = MemorySink(0)
            val events = java.util.concurrent.CopyOnWriteArrayList<EngineEvent>()
            val d = SegmentedDownloader(client, spec(p, 8), emptyList(), sink, onEvent = { events += it })
            d.run()
            assertArrayEquals("HTTP $status", data, sink.bytes)
            assertEquals("HTTP $status", 2, d.serverConnectionLimit)
            assertTrue("HTTP $status", s.refusedCount.get() > 0)
            assertEquals(2, events.filterIsInstance<EngineEvent.ServerLimit>().last().limit)
            assertTrue(s.peakConcurrent.get() <= 2)
        }
    }

    @Test fun connectionLimitAnsweredWithRedirectToLockedPage(): Unit = runBlocking {
        val s = server { chunkDelayMs = 2; maxConcurrent = 5; limitStatus = 423; limitRedirect = "/423" }
        val p = Prober(client).probe(s.url)
        while (s.activeCount > 0) delay(10)
        val sink = MemorySink(0)
        val d = SegmentedDownloader(client, spec(p, 8), emptyList(), sink)
        d.run()
        assertArrayEquals(data, sink.bytes)
        assertTrue(s.refusedCount.get() > 0)
        assertTrue(d.serverConnectionLimit in 1..5)
    }

    @Test fun serverThrottlingRangesIsDownloadedOverThePlainStream(): Unit = runBlocking {
        val s = server { chunkDelayMs = 4; rangedChunkDelayMs = 60 }
        val p = Prober(client).probe(s.url)
        val before = s.rangeRequests.get()
        val sink = MemorySink(0)
        val events = java.util.concurrent.CopyOnWriteArrayList<EngineEvent>()
        val d = SegmentedDownloader(client, spec(p, 4), emptyList(), sink, onEvent = { events += it })
        withTimeout(15_000) { d.run() }
        assertArrayEquals(data, sink.bytes)
        assertEquals(1, events.filterIsInstance<EngineEvent.RangeThrottled>().size)
        assertTrue("only the first 3 ranged requests: ${s.rangeRequests.get() - before}", s.rangeRequests.get() - before <= 3)
        assertTrue(s.requests.last { "range" !in it }.isNotEmpty())
    }

    @Test fun plainFirstRequestKeepsSegmentingOnNormalServers(): Unit = runBlocking {
        val s = server { chunkDelayMs = 5 }
        val p = Prober(client).probe(s.url)
        val sink = MemorySink(0)
        val events = java.util.concurrent.CopyOnWriteArrayList<EngineEvent>()
        SegmentedDownloader(client, spec(p, 4), emptyList(), sink, onEvent = { events += it }).run()
        assertArrayEquals(data, sink.bytes)
        assertTrue(events.none { it is EngineEvent.RangeThrottled })
        assertTrue(s.peakConcurrent.get() >= 3)
    }

    @Test fun limitedServerKeepsAllowedConnectionsAndGrowsTheirParts(): Unit = runBlocking {
        val s = server { chunkDelayMs = 2; maxConcurrent = 2; limitRetryAfterSec = 1860 }
        val p = Prober(client).probe(s.url)
        while (s.activeCount > 0) delay(10)
        val sink = MemorySink(0)
        val d = SegmentedDownloader(client, spec(p, 8), emptyList(), sink)
        // If refused connections waited for the 31-minute Retry-After before retrying, this would time out.
        withTimeout(20_000) { d.run() }
        assertArrayEquals(data, sink.bytes)
        assertTrue(s.peakConcurrent.get() <= 2)
        assertTrue("reddedilen istek: ${s.refusedCount.get()}", s.refusedCount.get() <= 10)
        assertTrue("range requests served: ${s.rangeRequests.get()}", s.rangeRequests.get() <= 6)
    }

    @Test fun limitedServerHandsWaitingPartsToRunningConnectionsAtOnce(): Unit = runBlocking {
        val s = server { chunkDelayMs = 10; maxConcurrent = 2 }
        val p = Prober(client).probe(s.url)
        while (s.activeCount > 0) delay(10)
        val snapshots = java.util.concurrent.CopyOnWriteArrayList<List<SegmentState>>()
        val sink = MemorySink(0)
        val d = SegmentedDownloader(client, spec(p, 8), emptyList(), sink, onCheckpoint = { snapshots += it }, checkpointIntervalMs = 50)
        withTimeout(30_000) { d.run() }
        assertArrayEquals(data, sink.bytes)
        // Once the limit is known, no segment waits its turn behind a running connection; it joins that connection's share.
        // Segments at the start that are in front of no connection can only be taken when a connection frees up.
        val firstHalf = snapshots.filter { snap -> snap.sumOf { it.downloaded } in data.size / 4 until data.size / 2 }
        assertTrue(
            "in the first half there was always a segment waiting behind a running connection: ${firstHalf.lastOrNull()}",
            firstHalf.any { snap ->
                val firstStarted = snap.filter { it.position > it.start }.minOfOrNull { it.start } ?: Long.MAX_VALUE
                snap.none { it.position == it.start && it.start > firstStarted }
            },
        )
    }

    @Test fun idleConnectionTakesPartClosestToFinishing(): Unit = runBlocking {
        val s = server { chunkDelayMs = 1 }
        val p = Prober(client).probe(s.url)
        val n = data.size.toLong()
        val q = n / 4
        val initial = listOf(
            SegmentState(0, q - 1, 10),
            SegmentState(q, 2 * q - 1, 2 * q - 100),
            SegmentState(2 * q, 3 * q - 1, 2 * q + 50),
            SegmentState(3 * q, n - 1, 3 * q),
        )
        val sink = MemorySink(0).apply { bytes = data.copyOf() }
        val opened = java.util.concurrent.CopyOnWriteArrayList<Long>()
        val d = SegmentedDownloader(client, spec(p, 1), initial, sink, onEvent = { if (it is EngineEvent.ConnectionOpened) opened += it.segment })
        d.run()
        assertArrayEquals(data, sink.bytes)
        assertEquals(q, opened.first())
    }

    @Test fun cloudflareChallengeIsReportedAndClearanceCookiePasses(): Unit = runBlocking {
        val s = server { clearanceCookie = "cf_clearance=ok" }
        val e = runCatching { Prober(client).probe(s.url) }.exceptionOrNull()
        assertTrue(e is DownloadError.Challenge)
        val options = RequestOptions(cookies = "a=1; cf_clearance=ok")
        val p = Prober(client).probe(s.url, options)
        val sink = MemorySink(0)
        SegmentedDownloader(client, spec(p, 4).copy(options = options), emptyList(), sink).run()
        assertArrayEquals(data, sink.bytes)
    }

    @Test fun noLimitReportedWhenServerAcceptsAll(): Unit = runBlocking {
        val s = server { chunkDelayMs = 1 }
        val p = Prober(client).probe(s.url)
        val d = SegmentedDownloader(client, spec(p, 8), emptyList(), MemorySink(0))
        d.run()
        assertEquals(0, d.serverConnectionLimit)
    }

    @Test fun dynamicSplittingHandsWorkToIdleConnections(): Unit = runBlocking {
        val s = server { chunkDelayMs = 2 }
        val p = Prober(client).probe(s.url)
        val sink = MemorySink(0)
        // Saved state starting with a single segment: the other connections should take work by splitting
        val initial = listOf(SegmentState(0, data.size - 1L, 0))
        val d = SegmentedDownloader(client, spec(p, 6), initial, sink)
        val result = d.run()
        assertArrayEquals(data, sink.bytes)
        assertTrue("there should be a split: ${result.size}", result.size >= 4)
    }

    @Test fun recoversFromDroppedConnections(): Unit = runBlocking {
        val s = server { cutAfterBytes = 50_000; cutResponses = 6 }
        val p = Prober(client).probe(s.url)
        val sink = MemorySink(0)
        SegmentedDownloader(client, spec(p, 4), emptyList(), sink).run()
        assertArrayEquals(data, sink.bytes)
    }

    @Test fun pauseAndResumeFromCheckpoint(): Unit = runBlocking {
        val s = server { chunkDelayMs = 40 }
        val p = Prober(client).probe(s.url)
        val tmp = Files.createTempFile("sgk", ".part").toFile()
        var saved: List<SegmentState> = emptyList()
        val sink1 = FileChannelSink.open(tmp, p.contentLength)
        val d1 = SegmentedDownloader(client, spec(p, 4), emptyList(), sink1, onCheckpoint = { saved = it }, checkpointIntervalMs = 100)
        val job = launch { d1.run() }
        delay(400)
        job.cancel(); job.join()
        sink1.close()
        val partial = saved.sumOf { it.downloaded }
        assertTrue("there should be a partial download: $partial", partial in 1 until data.size)
        val before = s.requests.size

        val sink2 = FileChannelSink.open(tmp, p.contentLength)
        s.chunkDelayMs = 0
        SegmentedDownloader(client, spec(p, 4), saved, sink2).run()
        sink2.close()
        assertArrayEquals(data, tmp.readBytes())
        // Resumed requests should start where they left off, not from the start
        val resumedFromZero = s.requests.drop(before).count { it["range"]?.startsWith("bytes=0-") == true }
        assertEquals(if (saved.first().position > 0) 0 else 1, resumedFromZero)
        tmp.delete()
    }

    @Test fun writingNearTheEndOfALargeFileIsQuick() {
        val dir = Files.createTempDirectory("sgk").toFile()
        val file = File(dir, "big.part")
        val size = 16L * 1024 * 1024 * 1024
        try {
            val sink = FileChannelSink.open(file, size)
            val started = System.currentTimeMillis()
            sink.write(size - 1024 * 1024, ByteBuffer.wrap(ByteArray(64 * 1024) { 7 }))
            sink.close()
            val took = System.currentTimeMillis() - started
            assertTrue("writing at a far position took $took ms", took < 2_000)
        } finally {
            dir.deleteRecursively()
        }
    }

    @Test fun nonResumableRestartsAfterDrop(): Unit = runBlocking {
        val s = server { supportRange = false; cutAfterBytes = 100_000; cutResponses = 2 }
        val p = Prober(client).probe(s.url)
        // The probe request counts as cut too; reset the counters for consistency
        val sink = MemorySink(0)
        SegmentedDownloader(client, spec(p, 8), emptyList(), sink).run()
        assertArrayEquals(data, sink.bytes)
    }

    @Test fun nonResumableFailsWhenRestartDisabled(): Unit = runBlocking {
        val s = server { supportRange = false }
        val p = Prober(client).probe(s.url)
        s.cutAfterBytes = 100_000; s.cutResponses = 5
        try {
            SegmentedDownloader(client, spec(p), emptyList(), MemorySink(0), restartIfNotResumable = false).run()
            fail()
        } catch (e: DownloadError.ResumeUnsupported) { }
    }

    @Test fun detectsFileChangedOnServer(): Unit = runBlocking {
        val s = server { chunkDelayMs = 40 }
        val p = Prober(client).probe(s.url)
        var saved: List<SegmentState> = emptyList()
        val d1 = SegmentedDownloader(client, spec(p, 4), emptyList(), MemorySink(0), onCheckpoint = { saved = it }, checkpointIntervalMs = 100)
        val job = launch { d1.run() }
        delay(300); job.cancel(); job.join()
        s.etag = "\"v2\""
        try {
            SegmentedDownloader(client, spec(p, 4), saved, MemorySink(0)).run()
            fail()
        } catch (e: DownloadError.FileChanged) { }
    }

    @Test fun unknownLengthStream(): Unit = runBlocking {
        val s = server { supportRange = false; sendLength = false }
        val p = Prober(client).probe(s.url)
        assertEquals(-1L, p.contentLength)
        val sink = MemorySink(0)
        val d = SegmentedDownloader(client, spec(p), emptyList(), sink)
        d.run()
        assertArrayEquals(data, sink.bytes)
        assertEquals(data.size.toLong(), d.totalBytes)
    }

    @Test fun throttleLimitsSpeed(): Unit = runBlocking {
        val small = data.copyOf(300 * 1024)
        val s = TestServer(small).also { servers += it }
        val p = Prober(client).probe(s.url)
        val t = Throttle(200 * 1024)
        val start = System.currentTimeMillis()
        SegmentedDownloader(client, spec(p, 4), emptyList(), MemorySink(0), throttles = listOf(t)).run()
        val elapsed = System.currentTimeMillis() - start
        assertTrue("too fast: $elapsed ms", elapsed >= 400)
    }

    @Test fun cancellationStopsQuickly(): Unit = runBlocking {
        val s = server { chunkDelayMs = 50 }
        val p = Prober(client).probe(s.url)
        val d = SegmentedDownloader(client, spec(p, 4), emptyList(), MemorySink(0))
        val job = launch { d.run() }
        delay(300)
        val t0 = System.currentTimeMillis()
        withTimeout(3000) { job.cancel(); job.join() }
        assertTrue(System.currentTimeMillis() - t0 < 2000)
        assertTrue(job.isCancelled)
    }
}

class UtilTest {
    @Test fun contentDisposition() {
        assertEquals("a b.zip", FileNames.fromContentDisposition("attachment; filename=\"a b.zip\""))
        assertEquals("rapor.pdf", FileNames.fromContentDisposition("inline; filename=rapor.pdf"))
        assertEquals("€ rates.txt", FileNames.fromContentDisposition("attachment; filename=\"x.txt\"; filename*=UTF-8''%E2%82%AC%20rates.txt"))
    }

    @Test fun resolveAddsExtensionFromMime() {
        assertEquals("watch.mp4", FileNames.resolve(null, "https://v.example.com/watch?id=1", "video/mp4"))
        assertEquals("example.com", FileNames.resolve(null, "https://example.com/", null))
        assertEquals("a_b.txt", FileNames.sanitize("a/b.txt"))
    }

    @Test fun uniqueName() {
        val existing = setOf("a.zip", "a (1).zip")
        assertEquals("a (2).zip", FileNames.uniqueName("a.zip") { it in existing })
    }

    @Test fun categories() {
        assertEquals(FileCategory.VIDEO, FileNames.categoryOf("x.MKV"))
        assertEquals(FileCategory.APP, FileNames.categoryOf("x.apk"))
        assertEquals(FileCategory.MUSIC, FileNames.categoryOf("x", "audio/mpeg"))
    }

    @Test fun patterns() {
        val list = UrlPatterns.expand("https://h/img[01-12].jpg")
        assertEquals(12, list.size); assertEquals("https://h/img01.jpg", list[0]); assertEquals("https://h/img12.jpg", list[11])
        assertEquals(6, UrlPatterns.expand("https://h/[a-c]/[1-2]").size)
        assertEquals(listOf("https://a.com/x.zip", "http://b.org/y"), UrlPatterns.extractUrls("see: https://a.com/x.zip, and http://b.org/y."))
    }

    @Test fun retryAfter() {
        assertEquals(60_000L, Http.retryAfterMs("60"))
        assertEquals(null, Http.retryAfterMs(null))
        assertEquals(null, Http.retryAfterMs("soon"))
        assertEquals(0L, Http.retryAfterMs("Wed, 21 Oct 2015 07:28:00 GMT"))
    }

    @Test fun contentRange() {
        assertEquals(Triple(0L, 99L, 1000L), Http.parseContentRange("bytes 0-99/1000"))
        assertEquals(-1L, Http.parseContentRange("bytes 5-9/*")!!.third)
    }

    @Test fun format() {
        assertEquals("1.00 KB", Format.bytes(1024, java.util.Locale.US))
        assertEquals("1 dk 15 sn", Format.duration(75))
    }
}
