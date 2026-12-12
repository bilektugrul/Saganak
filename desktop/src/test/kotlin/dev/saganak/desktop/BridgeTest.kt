package dev.saganak.desktop

import dev.saganak.core.addRequestOf
import dev.saganak.engine.Subtitle
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.put
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.io.File
import java.nio.file.Files
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit

class BridgeTest {

    private fun item(url: String, cookies: String? = null, referer: String? = "https://site.example/page", name: String? = null) = buildJsonObject {
        put("url", url)
        cookies?.let { put("cookies", it) }
        referer?.let { put("referer", it) }
        name?.let { put("fileName", it) }
    }

    private fun add(vararg items: JsonObject) = buildJsonObject {
        put("type", "add")
        put("userAgent", "Mozilla/5.0 Firefox")
        put("items", JsonArray(items.toList()))
    }

    @Test fun messagesReachRunningAppOnlyWithToken() {
        val dir = Files.createTempDirectory("saganak-ipc").toFile()
        val received = LinkedBlockingQueue<JsonObject>()
        IpcServer(dir) { received.put(it) }.start()

        assertTrue(IpcClient.send(dir, add(item("https://a.example/x.zip"))))
        assertEquals("add", received.poll(5, TimeUnit.SECONDS)!!["type"]!!.jsonPrimitive.content)

        val info = File(dir, "ipc.json")
        info.writeText(info.readText().replace(Regex("\"token\":\"[^\"]+\""), "\"token\":\"yanlis\""))
        assertFalse(IpcClient.send(dir, add(item("https://a.example/y.zip"))))
        assertNull(received.poll(500, TimeUnit.MILLISECONDS))
    }

    @Test fun verificationTokenSurvivesTheRelay() {
        val dir = Files.createTempDirectory("saganak-ipc").toFile()
        val received = LinkedBlockingQueue<JsonObject>()
        IpcServer(dir) { received.put(it) }.start()

        assertTrue(IpcClient.send(dir, buildJsonObject { put("type", "verified"); put("token", "dogrulama-1") }))
        assertEquals("dogrulama-1", received.poll(5, TimeUnit.SECONDS)!!["token"]!!.jsonPrimitive.content)
    }

    @Test fun fiftyItemsArriveAsOneList() {
        val dir = Files.createTempDirectory("saganak-ipc").toFile()
        val received = LinkedBlockingQueue<JsonObject>()
        IpcServer(dir) { received.put(it) }.start()
        val cookies = "session=" + "x".repeat(2000)
        val items = (1..50).map { item("https://cdn.example/galeri/resim-$it.jpg?imza=" + "a".repeat(200), cookies) }

        val frame = ByteArrayOutputStream().also { NativeFrames.write(it, add(*items.toTypedArray())) }
        val relayed = NativeFrames.read(ByteArrayInputStream(frame.toByteArray()))!!
        assertTrue(IpcClient.send(dir, relayed))

        val request = addRequestOf(received.poll(5, TimeUnit.SECONDS)!!)!!
        assertEquals(50, request.text.lines().size)
        assertEquals(cookies, request.options.cookies)
    }

    @Test fun unregisteredDataDirIsNotLinked() {
        assertFalse(NativeHostRegistration.isRegistered(Files.createTempDirectory("saganak-link").toFile()))
    }

    @Test fun noRunningAppIsReported() {
        assertFalse(IpcClient.send(Files.createTempDirectory("saganak-ipc").toFile(), add(item("https://a.example/x.zip"))))
    }

    @Test fun nativeFramesRoundTrip() {
        val msg = add(item("https://a.example/İndir dosyası.zip", name = "ç.zip"))
        val out = ByteArrayOutputStream()
        NativeFrames.write(out, msg)
        assertEquals(msg, NativeFrames.read(ByteArrayInputStream(out.toByteArray())))
        assertNull(NativeFrames.read(ByteArrayInputStream(ByteArray(0))))
    }

    @Test fun cookiesAreKeptOnlyForSingleHost() {
        val one = addRequestOf(add(item("https://a.example/1.zip", "s=1"), item("https://a.example/2.zip", "s=1")))!!
        assertEquals("https://a.example/1.zip\nhttps://a.example/2.zip", one.text)
        assertEquals("s=1", one.options.cookies)
        assertEquals("https://site.example/page", one.options.referer)
        assertEquals("Mozilla/5.0 Firefox", one.options.userAgent)
        assertNull(one.fileName)

        val mixed = addRequestOf(add(item("https://a.example/1.zip", "s=1"), item("https://b.example/2.zip", "t=2")))!!
        assertNull(mixed.options.cookies)

        val single = addRequestOf(add(item("https://a.example/1.zip", name = "Kitap.pdf")))!!
        assertEquals("Kitap.pdf", single.fileName)
        assertNull(single.source)
        val titled = addRequestOf(buildJsonObject { put("type", "add"); put("title", " Galeri "); put("items", JsonArray(listOf(item("https://a.example/1.zip")))) })!!
        assertEquals("Galeri", titled.source)

        assertNull(addRequestOf(buildJsonObject { put("type", "add"); put("items", JsonArray(listOf(JsonPrimitive("x")).map { buildJsonObject { } })) }))
    }

    @Test fun streamChoiceComesWithTheLink() {
        val msg = Json.parseToJsonElement(
            """{"type":"add","items":[{"url":"https://cdn.example/master.txt","stream":{"video":"https://cdn.example/v.txt","bandwidth":2810283,
              "audio":["Turkish"],"subtitles":[{"url":"https://s.example/en.vtt","label":"English","selected":false},
              {"url":"https://s.example/tr.vtt","label":"Turkish","language":"tr","selected":true}]}}]}"""
        ).jsonObject
        val request = addRequestOf(msg)!!
        val stream = request.stream!!
        assertEquals("https://cdn.example/v.txt", stream.video)
        assertEquals(2810283L, stream.videoBandwidth)
        assertEquals(listOf("Turkish"), stream.audio)
        assertEquals(listOf(Subtitle("https://s.example/tr.vtt", "Turkish", "tr")), stream.subtitles)
        assertEquals(listOf("English", "Turkish"), request.subtitleOptions.map { it.label })
        assertNull(addRequestOf(add(item("https://a.example/1.zip")))!!.stream)
    }
}
