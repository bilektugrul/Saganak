package dev.saganak.core

import dev.saganak.ui.AddRequest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.net.HttpURLConnection
import java.net.URI
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit

class LinkReceiverTest {

    private fun call(port: Int, method: String, path: String, code: String?, body: String? = null): Pair<Int, String> {
        val c = URI("http://127.0.0.1:$port$path").toURL().openConnection() as HttpURLConnection
        c.requestMethod = method
        code?.let { c.setRequestProperty("X-Saganak-Code", it) }
        if (body != null) {
            c.doOutput = true
            c.setRequestProperty("Content-Type", "application/json")
            c.outputStream.use { it.write(body.toByteArray()) }
        }
        val status = c.responseCode
        val text = (if (status < 400) c.inputStream else c.errorStream)?.use { it.readBytes().decodeToString() }.orEmpty()
        return status to text
    }

    @Test fun pairedComputerSendsLinks() {
        val received = LinkedBlockingQueue<AddRequest>()
        val receiver = LinkReceiver({ "123456" }, "Phone", "0.1.0") { received.put(it) }
        val port = receiver.start(0)
        try {
            val (status, text) = call(port, "GET", "/ping", "123456")
            assertEquals(200, status)
            assertTrue(text, "\"name\":\"Phone\"" in text)

            val add = """{"type":"add","userAgent":"Firefox","title":"Galeri","items":[{"url":"https://a.example/1.zip","cookies":"s=1","referer":"https://a.example/"},{"url":"https://a.example/2.zip","cookies":"s=1"}]}"""
            assertEquals(200, call(port, "POST", "/add", "123456", add).first)
            val request = received.poll(5, TimeUnit.SECONDS)!!
            assertEquals("https://a.example/1.zip\nhttps://a.example/2.zip", request.text)
            assertEquals("s=1", request.options.cookies)
            assertEquals("Firefox", request.options.userAgent)
            assertEquals("Galeri", request.source)

            assertEquals(400, call(port, "POST", "/add", "123456", """{"items":[]}""").first)
            assertEquals(204, call(port, "OPTIONS", "/add", null).first)
        } finally {
            receiver.stop()
        }
    }

    @Test fun wrongCodeIsRejectedAndRepeatedGuessesLockOut() {
        val received = LinkedBlockingQueue<AddRequest>()
        val receiver = LinkReceiver({ "123456" }, "Phone", "0.1.0") { received.put(it) }
        val port = receiver.start(0)
        try {
            assertEquals(401, call(port, "GET", "/ping", null).first)
            val add = """{"items":[{"url":"https://a.example/1.zip"}]}"""
            assertEquals(401, call(port, "POST", "/add", "000000", add).first)
            assertNull(received.poll(300, TimeUnit.MILLISECONDS))
            repeat(9) { call(port, "GET", "/ping", "11111$it") }
            assertEquals("even the right code is refused during the lockout", 429, call(port, "GET", "/ping", "123456").first)
        } finally {
            receiver.stop()
        }
    }

    @Test fun codesAreSixDigits() {
        repeat(50) { assertTrue(Regex("\\d{6}").matches(LinkReceiver.newCode())) }
    }
}
