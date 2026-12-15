package dev.saganak.engine

import com.sun.net.httpserver.HttpServer
import kotlinx.coroutines.delay
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import dev.saganak.engine.StreamSegmentStatus.DONE
import dev.saganak.engine.StreamSegmentStatus.FAILED
import java.io.File
import java.net.InetSocketAddress
import java.util.concurrent.atomic.AtomicInteger
import javax.crypto.Cipher
import javax.crypto.spec.IvParameterSpec
import javax.crypto.spec.SecretKeySpec
import kotlin.random.Random

class HlsTest {

    @get:Rule val tmp = TemporaryFolder()

    private val client = Http.newClient(readTimeoutSec = 10)
    private val random = Random(5)
    private val key = random.nextBytes(16)
    private val png = byteArrayOf(0x89.toByte(), 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A) + random.nextBytes(300)

    /** A realistic TS segment: every 188-byte packet starts with 0x47. */
    private fun tsSegment(packets: Int) = ByteArray(packets * 188).also { b ->
        random.nextBytes(b)
        for (p in 0 until packets) b[p * 188] = 0x47
    }

    private val plain = List(6) { tsSegment(200 + it) }
    private val files = HashMap<String, ByteArray>()
    private val hits = AtomicInteger()
    private val server = HttpServer.create(InetSocketAddress("127.0.0.1", 0), 0).apply {
        createContext("/") { ex ->
            hits.incrementAndGet()
            val body = files[ex.requestURI.path]
            if (body == null) {
                ex.sendResponseHeaders(404, -1)
            } else {
                ex.responseHeaders.add("Content-Type", if (ex.requestURI.path.endsWith(".txt")) "text/plain" else "image/png")
                ex.sendResponseHeaders(200, body.size.toLong())
                ex.responseBody.use { it.write(body) }
            }
            ex.close()
        }
        executor = java.util.concurrent.Executors.newCachedThreadPool()
        start()
    }
    private val base = "http://127.0.0.1:${server.address.port}"

    @After fun stop() = server.stop(0)

    private fun encrypt(data: ByteArray, sequence: Long): ByteArray {
        val iv = java.nio.ByteBuffer.allocate(16).putLong(8, sequence).array()
        return Cipher.getInstance("AES/CBC/PKCS5Padding").apply { init(Cipher.ENCRYPT_MODE, SecretKeySpec(key, "AES"), IvParameterSpec(iv)) }.doFinal(data)
    }

    /** The master playlist is ".txt", the quality playlist and segments are disguised as images; segments are AES-128 encrypted. */
    private fun publish() {
        files["/key.bin"] = key
        files["/master.txt"] = """
            #EXTM3U
            #EXT-X-STREAM-INF:BANDWIDTH=800000,RESOLUTION=640x360
            low/list.txt
            #EXT-X-STREAM-INF:BANDWIDTH=5000000,RESOLUTION=1920x1080,CODECS="avc1.640028,mp4a.40.2"
            high/list.txt
        """.trimIndent().toByteArray()
        files["/low/list.txt"] = "#EXTM3U\n#EXTINF:4,\nnope.png\n#EXT-X-ENDLIST\n".toByteArray()
        val list = StringBuilder("#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXT-X-MEDIA-SEQUENCE:10\n#EXT-X-KEY:METHOD=AES-128,URI=\"/key.bin\"\n")
        plain.forEachIndexed { i, seg ->
            list.append("#EXTINF:4.0,\nseg$i.png\n")
            files["/high/seg$i.png"] = png + encrypt(seg, 10L + i)
        }
        list.append("#EXT-X-ENDLIST\n")
        files["/high/list.txt"] = list.toString().toByteArray()
    }

    @Test fun parsesMasterAndMediaDetails() {
        val master = Hls.parse(
            "#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"Turkish\",URI=\"aud.m3u8\"\n" +
                "#EXT-X-STREAM-INF:BANDWIDTH=9000000,CODECS=\"avc1.640028\",AUDIO=\"a\"\nvideo-only.m3u8\n" +
                "#EXT-X-STREAM-INF:BANDWIDTH=3000000,CODECS=\"avc1.4d401f,mp4a.40.2\",AUDIO=\"a\"\nmuxed.m3u8\n",
            "https://cdn.example/path/master.m3u8",
        ) as HlsMaster
        assertEquals(2, master.variants.size)
        assertEquals("https://cdn.example/path/muxed.m3u8", Hls.bestVariant(master)!!.url)

        val media = Hls.parse(
            "#EXTM3U\n#EXT-X-MAP:URI=\"init.mp4\"\n#EXT-X-KEY:METHOD=AES-128,URI=\"k\",IV=0x000000000000000000000000000000FF\n" +
                "#EXT-X-BYTERANGE:1000@0\n#EXTINF:6,\nall.m4s\n#EXT-X-BYTERANGE:500\n#EXTINF:6,\nall.m4s\n#EXT-X-ENDLIST",
            "https://cdn.example/v/list.m3u8",
        ) as HlsMedia
        assertEquals("mp4", media.extension)
        assertEquals(0L..999L, media.segments[0].range)
        assertEquals(1000L..1499L, media.segments[1].range)
        assertEquals(0xFF.toByte(), media.segments[0].key!!.iv!![15])
        assertEquals(12.0, media.duration, 0.001)
    }

    @Test fun disguisedEncryptedStreamIsJoinedByteExact(): Unit = runBlocking {
        publish()
        val (url, media) = Hls.loadMedia(client, "$base/master.txt", RequestOptions())!!
        assertEquals("$base/high/list.txt", url)
        val sink = MemorySink(0)
        val checkpoints = ArrayList<HlsProgress>()
        val d = HlsDownloader(client, media, RequestOptions(), 4, sink, onCheckpoint = { checkpoints += it }, checkpointIntervalMs = 0)
        val result = d.run()
        val expected = plain.fold(ByteArray(0)) { a, b -> a + b }
        assertArrayEquals(expected, sink.bytes)
        assertEquals(HlsProgress(6, expected.size.toLong()), result)
        assertEquals(expected.size.toLong(), d.totalBytes)
        assertEquals(result, checkpoints.last())
    }

    /** An unencrypted playlist; segments numbered [absent] are in the playlist but missing on the server. */
    private fun publishWithMissing(dir: String, absent: Set<Int>) {
        val list = StringBuilder("#EXTM3U\n#EXT-X-TARGETDURATION:4\n")
        plain.forEachIndexed { i, seg ->
            list.append("#EXTINF:4.0,\nseg$i.ts\n")
            if (i !in absent) files["/$dir/seg$i.ts"] = seg
        }
        list.append("#EXT-X-ENDLIST\n")
        files["/$dir/list.txt"] = list.toString().toByteArray()
    }

    @Test fun failedSegmentsWaitInTheirFilesUntilMergeSkipsThem(): Unit = runBlocking {
        publishWithMissing("tail", setOf(1, 4, 5))
        val (_, media) = Hls.loadMedia(client, "$base/tail/list.txt", RequestOptions())!!
        val dir = tmp.newFolder()
        val sink = MemorySink(0)
        val checkpoints = ArrayList<HlsProgress>()
        val first = HlsDownloader(client, media, RequestOptions(), 4, sink, dir, onCheckpoint = { checkpoints += it })
        assertEquals(3, first.download())
        assertEquals(0, sink.bytes.size)
        val statuses = first.streamSegments()
        assertEquals(listOf(DONE, FAILED, DONE, DONE, FAILED, FAILED), statuses.map { it.status })
        assertEquals("404", statuses[4].error)
        assertEquals(16.0, statuses[4].start, 0.0)
        val saved = checkpoints.last()
        assertEquals(mapOf(1 to "404", 4 to "404", 5 to "404"), saved.failed)
        assertEquals(saved, HlsProgress.decode(saved.encode()))

        hits.set(0)
        val events = ArrayList<EngineEvent>()
        val second = HlsDownloader(client, media, RequestOptions(), 4, sink, dir, resume = saved, retry = emptySet(), onEvent = { events += it })
        assertEquals(3, second.download())
        assertEquals("downloaded segments aren't requested again", 0, hits.get())
        val result = second.merge()
        val expected = plain.filterIndexed { i, _ -> i == 0 || i == 2 || i == 3 }.fold(ByteArray(0)) { a, b -> a + b }
        assertArrayEquals(expected, sink.bytes)
        assertEquals(HlsProgress(6, expected.size.toLong(), listOf(1, 4, 5)), result)
        assertEquals(EngineEvent.SegmentsSkipped(3, 12.0), events.filterIsInstance<EngineEvent.SegmentsSkipped>().single())
        assertTrue("segment files are deleted", !dir.exists())
    }

    @Test fun retryFetchesOnlyTheChosenFailedSegment(): Unit = runBlocking {
        publishWithMissing("middle", setOf(2, 3))
        val (_, media) = Hls.loadMedia(client, "$base/middle/list.txt", RequestOptions())!!
        val dir = tmp.newFolder()
        val sink = MemorySink(0)
        var saved: HlsProgress? = null
        assertEquals(2, HlsDownloader(client, media, RequestOptions(), 4, sink, dir, onCheckpoint = { saved = it }).download())
        files["/middle/seg2.ts"] = plain[2]
        files["/middle/seg3.ts"] = plain[3]
        hits.set(0)
        val retried = HlsDownloader(client, media, RequestOptions(), 4, sink, dir, resume = saved, retry = setOf(2), onCheckpoint = { saved = it })
        assertEquals(1, retried.download())
        assertEquals(1, hits.get())
        assertEquals(StreamSegmentStatus.DONE, retried.streamSegments()[2].status)
        val all = HlsDownloader(client, media, RequestOptions(), 4, sink, dir, resume = saved)
        assertEquals(0, all.download())
        all.merge()
        assertArrayEquals(plain.fold(ByteArray(0)) { a, b -> a + b }, sink.bytes)
    }

    @Test fun mergeResumesAfterInterruption(): Unit = runBlocking {
        publishWithMissing("merge", emptySet())
        val (_, media) = Hls.loadMedia(client, "$base/merge/list.txt", RequestOptions())!!
        val dir = tmp.newFolder()
        val sink = MemorySink(0)
        HlsDownloader(client, media, RequestOptions(), 4, sink, dir).download()
        val firstThree = plain.take(3).fold(ByteArray(0)) { a, b -> a + b }
        for (i in 0 until 3) File(dir, "%06d.seg".format(i)).delete()
        sink.bytes = firstThree + ByteArray(999)
        hits.set(0)
        val d = HlsDownloader(client, media, RequestOptions(), 4, sink, dir, resume = HlsProgress(3, firstThree.size.toLong()))
        assertEquals(0, d.download())
        d.merge()
        assertEquals(0, hits.get())
        assertArrayEquals(plain.fold(ByteArray(0)) { a, b -> a + b }, sink.bytes)
    }

    @Test fun retryingFailedSegmentsThatFailAgainKeepsWaitingForReview(): Unit = runBlocking {
        publishWithMissing("again", setOf(1, 2, 3, 4))
        val (_, media) = Hls.loadMedia(client, "$base/again/list.txt", RequestOptions())!!
        val dir = tmp.newFolder()
        var saved: HlsProgress? = null
        assertEquals(4, HlsDownloader(client, media, RequestOptions(), 4, MemorySink(0), dir, onCheckpoint = { saved = it }).download())
        assertEquals(4, HlsDownloader(client, media, RequestOptions(), 4, MemorySink(0), dir, resume = saved).download())
    }

    @Test fun allSegmentsFailingMeansAnExpiredLink(): Unit = runBlocking {
        publishWithMissing("expired", (0 until 6).toSet())
        val (_, media) = Hls.loadMedia(client, "$base/expired/list.txt", RequestOptions())!!
        val error = runCatching { HlsDownloader(client, media, RequestOptions(), 4, MemorySink(0), tmp.newFolder()).download() }.exceptionOrNull()
        assertEquals(404, (error as DownloadError.Http).code)
    }

    @Test fun resumesAfterWrittenSegments(): Unit = runBlocking {
        publish()
        val (_, media) = Hls.loadMedia(client, "$base/high/list.txt", RequestOptions())!!
        val firstTwo = plain[0] + plain[1]
        val sink = MemorySink(0).apply { bytes = firstTwo + ByteArray(1234) }
        hits.set(0)
        HlsDownloader(client, media, RequestOptions(), 2, sink, resume = HlsProgress(2, firstTwo.size.toLong())).run()
        assertArrayEquals(plain.fold(ByteArray(0)) { a, b -> a + b }, sink.bytes)
        assertEquals("only the 4 remaining segments and the key", 5, hits.get())
    }

    @Test fun backsOffWhenServerLimitsRequests(): Unit = runBlocking {
        val segs = List(40) { tsSegment(50) }
        val list = StringBuilder("#EXTM3U\n")
        segs.forEachIndexed { i, s -> list.append("#EXTINF:2,\nr$i.ts\n"); files["/rate/r$i.ts"] = s }
        list.append("#EXT-X-ENDLIST\n")
        val media = Hls.parse(list.toString(), "$base/rate/list.m3u8") as HlsMedia
        // Like Cloudflare: more than 6 requests within 300 ms get everyone a 429 for 1 second.
        val times = java.util.concurrent.ConcurrentLinkedDeque<Long>()
        val blockedUntil = java.util.concurrent.atomic.AtomicLong(0)
        val refused = AtomicInteger()
        server.createContext("/rate/") { ex ->
            val now = System.currentTimeMillis()
            times.addLast(now)
            while ((times.peekFirst() ?: now) < now - 300) times.pollFirst()
            if (times.size > 6) blockedUntil.set(now + 1_000)
            val body = files[ex.requestURI.path]
            if (now < blockedUntil.get() || body == null) {
                refused.incrementAndGet()
                ex.sendResponseHeaders(429, -1)
            } else {
                Thread.sleep(30)
                ex.sendResponseHeaders(200, body.size.toLong())
                ex.responseBody.use { it.write(body) }
            }
            ex.close()
        }
        val events = java.util.concurrent.CopyOnWriteArrayList<EngineEvent>()
        val learned = java.util.concurrent.CopyOnWriteArrayList<RateGate.Limits>()
        val sink = MemorySink(0)
        HlsDownloader(
            client, media, RequestOptions(), 8, sink, maxRetries = 2,
            gate = RateGate(8, baseBackoffMs = 300, minIntervalMs = 20) { learned += it }, onEvent = { events += it },
        ).run()
        assertArrayEquals(segs.fold(ByteArray(0)) { a, b -> a + b }, sink.bytes)
        assertTrue("should have hit the limit", refused.get() > 0)
        assertTrue("connections should drop after hitting the limit: ${learned.first()}", learned.first().concurrent < 8)
        assertTrue("requests should be spaced: ${learned.first()}", learned.first().intervalMs >= 20)
        assertTrue("request-limit attempts shouldn't use up retries", events.none { it is EngineEvent.SegmentRetry })
    }

    @Test fun gateSlowsOnLimitAndRecovers(): Unit = runBlocking {
        val learned = ArrayList<RateGate.Limits>()
        val fresh = RateGate(8)
        assertEquals("an unknown server starts with two connections", RateGate.SLOW_START, fresh.limit)
        repeat(RateGate.SLOW_START_STEP) { fresh.succeeded() }
        assertEquals(RateGate.SLOW_START + 1, fresh.limit)

        val gate = RateGate(8, baseBackoffMs = 1, initial = RateGate.Limits(8, 0), minIntervalMs = 1) { learned += it }
        repeat(20) { gate.acquire(); gate.release(); delay(10) }
        gate.limited(0)
        assertEquals(4, gate.limit)
        assertTrue("half the observed rate: ${gate.interval}", gate.interval in 18..60)
        val slowed = gate.interval
        delay(5)
        repeat(RateGate.RECOVER_EVERY) { gate.succeeded() }
        assertEquals(5, gate.limit)
        assertTrue(gate.interval < slowed)

        val banned = RateGate(8, minIntervalMs = 1)
        repeat(20) { banned.acquire(); banned.release(); delay(10) }
        assertEquals(5 * 60_000L, banned.limited(5 * 60_000L))
        assertTrue("on a long ban at most one request per second: ${banned.interval}", banned.interval >= RateGate.LONG_BAN_INTERVAL_MS)
        assertEquals("Retry-After is applied in full", 30 * 60_000L, RateGate(8, minIntervalMs = 1).limited(30 * 60_000L))
        val before = banned.interval
        repeat(RateGate.RECOVER_EVERY) { banned.succeeded() }
        assertEquals("the gap shouldn't shrink on a server with long bans", before, banned.interval)
        assertTrue(banned.waitingMs() > 4 * 60_000L)
    }

    @Test fun leftoverBanDoesNotSlowDownAndLongBanGapRecovers(): Unit = runBlocking {
        val gate = RateGate(8, initial = RateGate.Limits(3, 1_000, longBan = true), minIntervalMs = 1)
        gate.acquire(); gate.release()
        gate.limited(5 * 60_000L)
        assertEquals("a ban already in progress shouldn't change the rate", 1_000L, gate.interval)
        assertEquals(3, gate.limit)

        val slow = RateGate(8, initial = RateGate.Limits(3, 8_000, longBan = true), minIntervalMs = 1)
        repeat(RateGate.LONG_BAN_RECOVER_EVERY) { slow.succeeded() }
        assertEquals(6_400L, slow.interval)
        repeat(RateGate.LONG_BAN_RECOVER_EVERY * 20) { slow.succeeded() }
        assertEquals("never below one per second", RateGate.LONG_BAN_INTERVAL_MS, slow.interval)
    }

    @Test fun banOutlivesRestart() {
        val saved = ArrayList<RateGate.Limits>()
        val before = RateGate(8) { saved += it }
        before.limited(10 * 60_000L)
        val stored = RateGate.Limits.decode(saved.last().encode())!!
        assertTrue(stored.longBan)
        val after = RateGate(8, initial = stored)
        assertTrue("the ban should last across a restart: ${after.waitingMs()}", after.waitingMs() > 9 * 60_000L)
        assertEquals("old records are read", RateGate.Limits(6, 1000, true, 0), RateGate.Limits.decode("6:1000:1"))
        assertTrue(stored.at > 0)
    }

    @Test fun learnedGapFadesWithTime() {
        val hour = 3_600_000L
        val learned = RateGate.Limits(3, 8_000, longBan = true, bannedUntil = 10 * hour, at = 9 * hour)
        assertEquals(learned, learned.aged(10 * hour + 30 * 60_000))
        assertEquals(4_000L, learned.aged(11 * hour).intervalMs)
        assertEquals(1_000L, learned.aged(13 * hour).intervalMs)
        val old = learned.aged(20 * hour)
        assertEquals(0L, old.intervalMs)
        assertEquals("the connection limit stays", 3, old.concurrent)
        assertEquals("old undated records lose their gap", 0L, RateGate.Limits.decode("3:8008:1")!!.aged().intervalMs)
    }

    /** Bans are per mirror: segments on a banned mirror are requested from the other mirrors and the download doesn't wait. */
    @Test fun bannedMirrorIsReplacedByAnother(): Unit = runBlocking {
        val bodies = (0 until 6).map { i -> ByteArray(188 * 3) { if (it % 188 == 0) 0x47 else (i + 1).toByte() } }
        bodies.forEachIndexed { i, b -> files["/m2/f/$i.jpg"] = b; files["/m3/f/$i.jpg"] = b }
        val banned = AtomicInteger()
        server.createContext("/m1/") { ex ->
            banned.incrementAndGet()
            ex.sendResponseHeaders(429, -1)
            ex.close()
        }
        val list = "#EXTM3U\n#EXT-X-TARGETDURATION:4\n#NP-HOSTS:$base/m1/f|$base/m2/f\n#NP-FB:$base/m3/f\n" +
            bodies.indices.joinToString("") { "#EXTINF:4,\n$base/m${if (it % 2 == 0) 1 else 2}/f/$it.jpg\n" } + "#EXT-X-ENDLIST\n"
        files["/mirrors.txt"] = list.toByteArray()
        val (_, media) = Hls.loadMedia(client, "$base/mirrors.txt", RequestOptions())!!
        assertEquals(listOf("$base/m1/f", "$base/m2/f", "$base/m3/f"), media.mirrors)
        val gates = HashMap<String, RateGate>()
        val events = java.util.Collections.synchronizedList(ArrayList<EngineEvent>())
        val sink = MemorySink(0)
        HlsDownloader(
            client, media, RequestOptions(), 4, sink,
            gateFor = { url -> synchronized(gates) { gates.getOrPut(url.substringAfter(base).substring(0, 3)) { RateGate(4) } } },
            onEvent = { events += it },
        ).run()
        assertArrayEquals(bodies.reduce { a, b -> a + b }, sink.bytes)
        assertTrue("the banned mirror should be tried once: ${banned.get()}", banned.get() in 1..2)
        assertTrue(events.any { it is EngineEvent.MirrorLimited })
        assertTrue(events.none { it is EngineEvent.RequestLimit })
    }

    @Test fun endOfBanIsReportedOnce(): Unit = runBlocking {
        val gate = RateGate(4, baseBackoffMs = 30)
        repeat(6) { gate.acquire(); gate.release() }
        assertTrue(gate.limited(0) != null)
        assertTrue("not ended while the ban lasts", !gate.takeRecovered())
        delay(60)
        assertTrue(gate.takeRecovered())
        assertTrue("reported once", !gate.takeRecovered())
    }

    @Test fun knownLimitedServerGetsOneConnectionFromStart(): Unit = runBlocking {
        publish()
        val (_, media) = Hls.loadMedia(client, "$base/high/list.txt", RequestOptions())!!
        val now = AtomicInteger()
        val peak = AtomicInteger()
        server.createContext("/high/") { ex ->
            val n = now.incrementAndGet()
            peak.accumulateAndGet(n) { a, b -> maxOf(a, b) }
            val body = files[ex.requestURI.path]!!
            Thread.sleep(40)
            ex.sendResponseHeaders(200, body.size.toLong())
            ex.responseBody.use { it.write(body) }
            now.decrementAndGet()
            ex.close()
        }
        val gate = RateGate(8, initial = RateGate.Limits.decode("1:0"))
        HlsDownloader(client, media, RequestOptions(), 8, MemorySink(0), gate = gate).run()
        assertEquals(1, peak.get())
    }

    /** Some sites write "mp4a" for silent video too; when audio tracks are separate with their own playlists, those are downloaded. */
    @Test fun separateAudioIsUsedEvenWhenVariantClaimsAudioAndChoiceIsHonored(): Unit = runBlocking {
        files["/m.txt"] = (
            "#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"g\",NAME=\"Turkish\",DEFAULT=YES,URI=\"aud1.txt\"\n" +
                "#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"g\",NAME=\"Original Audio\",DEFAULT=NO,URI=\"aud2.txt\"\n" +
                "#EXT-X-STREAM-INF:BANDWIDTH=2800000,RESOLUTION=1920x1080,CODECS=\"avc1.640028,mp4a.40.2\",AUDIO=\"g\"\nv1080.txt\n" +
                "#EXT-X-STREAM-INF:BANDWIDTH=900000,RESOLUTION=854x480,CODECS=\"avc1.640028,mp4a.40.2\",AUDIO=\"g\"\nv480.txt\n"
            ).toByteArray()
        for (name in listOf("aud1", "aud2", "v1080", "v480")) files["/$name.txt"] = "#EXTM3U\n#EXTINF:4,\n$name.ts\n#EXT-X-ENDLIST\n".toByteArray()
        val subs = listOf(Subtitle("$base/tr.vtt", "Turkish"), Subtitle("$base/en.vtt", "English"))

        val all = Hls.loadStream(client, "$base/m.txt", RequestOptions(), canMux = true)!!
        assertEquals("$base/v1080.txt", all.video.url)
        assertEquals(listOf("Turkish", "Original Audio"), all.audio.map { it.name })
        assertEquals(listOf("Turkish", "Original Audio"), all.audioOptions)

        val chosen = Hls.loadStream(
            client, "$base/m.txt", RequestOptions(), canMux = true,
            StreamChoice(video = "$base/v480.txt", audio = listOf("Original Audio"), subtitles = subs.take(1)),
        )!!
        assertEquals("$base/v480.txt", chosen.video.url)
        assertEquals(listOf("Original Audio"), chosen.audio.map { it.name })
        assertEquals(listOf("Turkish", "Original Audio"), chosen.audioOptions)
        assertEquals(subs.take(1), chosen.subtitles)
        assertEquals("mp4", chosen.extension)

        val byBandwidth = Hls.loadStream(client, "$base/m.txt", RequestOptions(), canMux = true, StreamChoice(video = "gone", videoBandwidth = 900000))!!
        assertEquals("$base/v480.txt", byBandwidth.video.url)

        val noFfmpeg = Hls.loadStream(client, "$base/m.txt", RequestOptions(), canMux = false, StreamChoice(subtitles = subs))!!
        assertTrue(noFfmpeg.audio.isEmpty() && noFfmpeg.subtitles.isEmpty() && !noFfmpeg.needsMux)
    }

    @Test fun subtitlesAreMappedAsMp4Text() {
        val args = Ffmpeg.arguments(
            File("ffmpeg"), File("v.ts"), listOf(Ffmpeg.Input(File("a.ts"), "Turkish", "tr")), File("out.mp4"),
            listOf(Ffmpeg.Input(File("s.vtt"), "English", "en")),
        )
        val joined = args.joinToString(" ")
        assertTrue(joined, joined.contains("-map 0:v -map 1:a -map 2:s -c copy -c:s mov_text"))
        assertTrue(joined, joined.contains("-metadata:s:s:0 language=eng -metadata:s:s:0 title=English -metadata:s:s:0 handler_name=English -disposition:s:0 0"))
    }

    @Test fun plainFilesAreNotPlaylists(): Unit = runBlocking {
        files["/doc.txt"] = "hello".toByteArray()
        assertNull(Hls.loadMedia(client, "$base/doc.txt", RequestOptions()))
        assertTrue(Hls.isPlaylist("﻿\n#EXTM3U\n"))
    }

    @Test fun liveStreamsAreRejected(): Unit = runBlocking {
        val media = Hls.parse("#EXTM3U\n#EXTINF:4,\na.ts\n", "$base/live.m3u8") as HlsMedia
        val error = runCatching { HlsDownloader(client, media, RequestOptions(), 1, MemorySink(0)).run() }.exceptionOrNull()
        assertTrue(error is DownloadError.Unknown)
    }
}
