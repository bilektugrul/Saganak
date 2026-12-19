package dev.saganak.core

import dev.saganak.data.OutputSpec
import dev.saganak.engine.RequestOptions
import dev.saganak.engine.StreamChoice
import dev.saganak.engine.Subtitle
import dev.saganak.ui.AddRequest
import java.io.BufferedInputStream
import java.io.DataInputStream
import java.io.IOException
import java.io.InputStream
import java.io.OutputStream
import java.net.Inet4Address
import java.net.NetworkInterface
import java.net.ServerSocket
import java.net.Socket
import java.net.URI
import java.security.MessageDigest
import java.security.SecureRandom
import java.util.concurrent.atomic.AtomicInteger
import kotlin.concurrent.thread
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.doubleOrNull
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.longOrNull
import kotlinx.serialization.json.put

private fun JsonObject.str(key: String): String? = (this[key] as? JsonPrimitive)?.contentOrNull?.ifBlank { null }

/**
 * An `add` message from the extension. If all items are from the same server, their cookies are used too;
 * in mixed lists cookies aren't used, so that cookies of one server aren't sent to another.
 */
fun addRequestOf(msg: JsonObject): AddRequest? {
    val items = (msg["items"] as? JsonArray)?.map { it.jsonObject }?.filter { it.str("url") != null }.orEmpty()
    if (items.isEmpty()) return null
    val hosts = items.map { runCatching { URI(it.str("url")!!).host }.getOrNull() }.toSet()
    val referers = items.mapNotNull { it.str("referer") }.toSet()
    return AddRequest(
        text = items.joinToString("\n") { it.str("url")!! },
        options = RequestOptions(
            userAgent = msg.str("userAgent"),
            referer = referers.singleOrNull(),
            cookies = if (hosts.size == 1) items.first().str("cookies") else null,
        ),
        fileName = if (items.size == 1) items.single().str("fileName") else null,
        source = msg.str("title")?.trim()?.takeIf { it.isNotEmpty() },
        stream = streamOf(items.singleOrNull()),
        subtitleOptions = subtitlesOf(items.singleOrNull()).map { it.first },
        output = outputOf(items.singleOrNull()),
        thumbnail = items.singleOrNull()?.str("thumbnail"),
        durationMs = (items.singleOrNull()?.get("duration") as? JsonPrimitive)?.doubleOrNull
            ?.takeIf { it > 0 }?.let { Math.round(it * 1000) },
    )
}

/** The extension's `output: {container, audio_bitrate, clip: {start_ms, end_ms, precise}, ...}`; null when default. */
private fun outputOf(item: JsonObject?): OutputSpec? {
    val o = item?.get("output") as? JsonObject ?: return null
    val clip = o["clip"] as? JsonObject
    val num = { obj: JsonObject?, key: String -> (obj?.get(key) as? JsonPrimitive)?.longOrNull }
    val spec = OutputSpec(
        container = o.str("container")?.uppercase()?.takeIf { it in OutputSpec.PHONE_CONTAINERS },
        clipStartMs = num(clip, "start_ms"),
        clipEndMs = num(clip, "end_ms"),
        separateSubtitles = (o["separate_subtitles"] as? JsonPrimitive)?.booleanOrNull == true,
        dropChapters = o.str("chapters") == "DROP",
    )
    return spec.takeUnless { it == OutputSpec() }
}

/** The extension's choice for a stream: `stream: {video, bandwidth, audio: [name], subtitles: [{url, label, language, selected}]}`. */
private fun streamOf(item: JsonObject?): StreamChoice? {
    val o = item?.get("stream") as? JsonObject ?: return null
    return StreamChoice(
        video = o.str("video"),
        videoBandwidth = o.str("bandwidth")?.toLongOrNull() ?: 0,
        audio = (o["audio"] as? JsonArray)?.mapNotNull { (it as? JsonPrimitive)?.contentOrNull },
        subtitles = subtitlesOf(item).filter { it.second }.map { it.first },
    )
}

private fun subtitlesOf(item: JsonObject?): List<Pair<Subtitle, Boolean>> {
    val list = (item?.get("stream") as? JsonObject)?.get("subtitles") as? JsonArray ?: return emptyList()
    return list.mapNotNull { e ->
        val o = e as? JsonObject ?: return@mapNotNull null
        val url = o.str("url")?.ifBlank { null } ?: return@mapNotNull null
        Subtitle(url, o.str("label")?.ifBlank { null }, o.str("language")?.ifBlank { null }) to (o.str("selected") == "true")
    }
}

/**
 * A small HTTP server receiving links that the browser extension on a computer sends over the same local network.
 * Each request must carry the pairing code in the `X-Saganak-Code` header; after repeated wrong codes no request is
 * accepted for a while.
 *
 * - `GET /` → the remote control page
 * - `GET /ping` → `{"ok":true,"name":…,"version":…}`
 * - `POST /add` → the body is the same as the `add` message the extension sends to the desktop app.
 * - `GET /downloads`, `POST /control` → the download list and commands on it, answered by [onRemote].
 */
class LinkReceiver(
    private val code: () -> String,
    private val deviceName: String,
    private val version: String,
    private val page: () -> String = { "" },
    private val onRemote: (String) -> String = { """{"ok":false,"error":"message"}""" },
    /** A request with the code came from Firefox for Android, where the extension runs. */
    private val onSeen: () -> Unit = {},
    private val onAdd: (AddRequest) -> Unit,
) {
    @Volatile private var server: ServerSocket? = null
    private val failures = AtomicInteger()
    @Volatile private var lockedUntil = 0L

    /** The port being listened on; 0 if not running. */
    val port: Int get() = server?.takeUnless { it.isClosed }?.localPort ?: 0

    /** [preferredPort] and a few ports after it are tried first; if all are taken a random port is used. */
    @Synchronized
    fun start(preferredPort: Int = DEFAULT_PORT): Int {
        stop()
        val s = (preferredPort until preferredPort + 10).firstNotNullOfOrNull { runCatching { ServerSocket(it) }.getOrNull() }
            ?: ServerSocket(0)
        server = s
        thread(isDaemon = true, name = "saganak-lan") {
            while (!s.isClosed) {
                val socket = try { s.accept() } catch (e: IOException) { break }
                thread(isDaemon = true) { handle(socket) }
            }
        }
        return s.localPort
    }

    @Synchronized
    fun stop() {
        runCatching { server?.close() }
        server = null
    }

    private fun handle(socket: Socket) = socket.use { s ->
        runCatching {
            s.soTimeout = 10_000
            val input = BufferedInputStream(s.getInputStream())
            val out = s.getOutputStream()
            val head = readHead(input) ?: return@use
            val (method, path) = head.first.split(' ').let { it.getOrElse(0) { "" } to it.getOrElse(1) { "" } }
            val headers = head.second
            val route = path.substringBefore('?')
            if (method == "GET" && (route == "/" || route == "/index.html")) {
                return@use respondText(out, 200, "text/html; charset=utf-8", page())
            }
            if (method == "OPTIONS") return@use respond(out, 204, null)
            if (System.currentTimeMillis() < lockedUntil) return@use respond(out, 429, error("locked"))
            val sent = headers["x-saganak-code"].orEmpty().toByteArray()
            if (!MessageDigest.isEqual(sent, code().toByteArray())) {
                if (failures.incrementAndGet() >= MAX_FAILURES) {
                    lockedUntil = System.currentTimeMillis() + LOCK_MS
                    failures.set(0)
                }
                return@use respond(out, 401, error("code"))
            }
            failures.set(0)
            if (isFirefoxAndroid(headers["user-agent"].orEmpty())) onSeen()
            when {
                method == "GET" && path == "/ping" -> respond(out, 200, buildJsonObject {
                    put("ok", true)
                    put("name", deviceName)
                    put("version", version)
                })
                method == "POST" && path == "/add" -> {
                    val length = headers["content-length"]?.toIntOrNull() ?: return@use respond(out, 411, error("length"))
                    if (length !in 1..MAX_BODY) return@use respond(out, 413, error("size"))
                    val body = ByteArray(length).also { DataInputStream(input).readFully(it) }
                    val request = runCatching { addRequestOf(Json.parseToJsonElement(body.decodeToString()).jsonObject) }.getOrNull()
                        ?: return@use respond(out, 400, error("items"))
                    onAdd(request)
                    respond(out, 200, buildJsonObject { put("ok", true) })
                }
                method == "GET" && route == "/downloads" ->
                    respondText(out, 200, "application/json", onRemote("""{"type":"list"}"""))
                method == "POST" && route == "/control" -> {
                    val length = headers["content-length"]?.toIntOrNull() ?: return@use respond(out, 411, error("length"))
                    if (length !in 1..MAX_BODY) return@use respond(out, 413, error("size"))
                    val body = ByteArray(length).also { DataInputStream(input).readFully(it) }
                    val command = runCatching { Json.parseToJsonElement(body.decodeToString()).jsonObject }.getOrNull()
                        ?: return@use respond(out, 400, error("body"))
                    val message = buildJsonObject {
                        put("type", "control")
                        command["action"]?.let { put("action", it) }
                        command["ids"]?.let { put("ids", it) }
                    }
                    respondText(out, 200, "application/json", onRemote(message.toString()))
                }
                else -> respond(out, 404, error("path"))
            }
        }
    }

    private fun error(reason: String) = buildJsonObject {
        put("ok", false)
        put("error", reason)
    }

    /** The request line and lowercase headers; null if the connection closes early. */
    private fun readHead(input: InputStream): Pair<String, Map<String, String>>? {
        val lines = ArrayList<String>()
        val line = StringBuilder()
        var size = 0
        while (true) {
            val c = input.read()
            if (c < 0 || ++size > MAX_HEAD) return null
            if (c == '\n'.code) {
                val text = line.toString().trimEnd('\r')
                line.clear()
                if (text.isEmpty()) break
                lines += text
            } else {
                line.append(c.toChar())
            }
        }
        if (lines.isEmpty()) return null
        val headers = lines.drop(1).associate { it.substringBefore(':').trim().lowercase() to it.substringAfter(':').trim() }
        return lines.first() to headers
    }

    private fun respond(out: OutputStream, status: Int, body: JsonObject?) =
        respondText(out, status, if (body != null) "application/json" else null, body?.toString())

    private fun respondText(out: OutputStream, status: Int, type: String?, text: String?) {
        val bytes = text?.toByteArray() ?: ByteArray(0)
        val head = buildString {
            append("HTTP/1.1 $status ${REASONS[status] ?: "Error"}\r\n")
            append("Access-Control-Allow-Origin: *\r\n")
            append("Access-Control-Allow-Headers: Content-Type, X-Saganak-Code\r\n")
            append("Access-Control-Allow-Methods: GET, POST, OPTIONS\r\n")
            if (type != null) append("Content-Type: $type\r\n")
            append("Content-Length: ${bytes.size}\r\n")
            append("Connection: close\r\n\r\n")
        }
        out.write(head.toByteArray() + bytes)
        out.flush()
    }

    companion object {
        const val DEFAULT_PORT = 48733
        private const val MAX_FAILURES = 10
        private const val LOCK_MS = 60_000L
        private const val MAX_BODY = 4 * 1024 * 1024
        private const val MAX_HEAD = 16 * 1024
        private val REASONS = mapOf(200 to "OK", 204 to "No Content", 400 to "Bad Request", 401 to "Unauthorized", 404 to "Not Found",
            411 to "Length Required", 413 to "Payload Too Large", 429 to "Too Many Requests")

        /** Whether a request comes from Firefox for Android, the only Android browser the extension runs in. */
        fun isFirefoxAndroid(userAgent: String): Boolean = "Android" in userAgent && "Firefox/" in userAgent

        /** Six-digit pairing code. */
        fun newCode(): String = (SecureRandom().nextInt(900_000) + 100_000).toString()

        /** The device's IPv4 address on the local network; the Wi-Fi interface first. */
        fun localAddress(): String? = runCatching {
            NetworkInterface.getNetworkInterfaces().toList()
                .filter { it.isUp && !it.isLoopback && !it.isVirtual }
                .flatMap { i -> i.inetAddresses.toList().filterIsInstance<Inet4Address>().filter { it.isSiteLocalAddress }.map { i.name to it } }
                .sortedBy { (name, _) -> if (name.startsWith("wlan")) 0 else 1 }
                .firstOrNull()?.second?.hostAddress
        }.getOrNull()
    }
}
