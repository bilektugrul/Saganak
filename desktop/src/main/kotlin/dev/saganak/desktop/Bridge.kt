package dev.saganak.desktop

import dev.saganak.engine.RequestOptions
import dev.saganak.ui.AddRequest
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.put
import java.io.DataInputStream
import java.io.EOFException
import java.io.File
import java.io.FileDescriptor
import java.io.FileOutputStream
import java.io.InputStream
import java.io.OutputStream
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.ServerSocket
import java.net.Socket
import java.net.URI
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.UUID
import kotlin.concurrent.thread

const val NATIVE_HOST_NAME = "dev.saganak"
private const val EXTENSION_ID = "saganak@dev.saganak"

private fun JsonObject.str(key: String): String? = (this[key] as? JsonPrimitive)?.contentOrNull?.ifBlank { null }

/**
 * Çalışan uygulamanın yerel soketi. Adresi ve rastgele anahtarı veri klasöründeki `ipc.json`'a yazılır;
 * anahtarı bilmeyen yerel süreçler istek gönderemez.
 */
class IpcServer(private val dir: File, private val onMessage: (JsonObject) -> Unit) {

    private val token = UUID.randomUUID().toString()
    private val server = ServerSocket(0, 50, InetAddress.getLoopbackAddress())

    fun start() {
        val info = File(dir, "ipc.json")
        val tmp = File(dir, "ipc.json.tmp")
        tmp.writeText(buildJsonObject { put("port", server.localPort); put("token", token) }.toString())
        if (!tmp.renameTo(info)) {
            info.delete()
            tmp.renameTo(info)
        }
        thread(isDaemon = true, name = "saganak-ipc") {
            while (true) {
                val socket = runCatching { server.accept() }.getOrNull() ?: break
                thread(isDaemon = true) { handle(socket) }
            }
        }
    }

    private fun handle(socket: Socket) = socket.use { s ->
        runCatching {
            s.soTimeout = 5_000
            val line = s.getInputStream().bufferedReader().readLine() ?: return@use
            val msg = Json.parseToJsonElement(line).jsonObject
            val ok = msg.str("token") == token
            if (ok) onMessage(msg)
            val reply = buildJsonObject { put("ok", ok); if (!ok) put("error", "token") }.toString() + "\n"
            s.getOutputStream().write(reply.toByteArray())
        }
    }
}

object IpcClient {

    /** Çalışan uygulamaya iletir; uygulama yoksa ya da yanıt vermezse false döner. */
    fun send(dir: File, msg: JsonObject): Boolean = runCatching {
        val info = Json.parseToJsonElement(File(dir, "ipc.json").readText()).jsonObject
        val port = info["port"]!!.jsonPrimitive.content.toInt()
        val token = info["token"]!!.jsonPrimitive.content
        Socket().use { s ->
            s.connect(InetSocketAddress(InetAddress.getLoopbackAddress(), port), 2_000)
            s.soTimeout = 5_000
            val withToken = JsonObject(msg + ("token" to JsonPrimitive(token)))
            s.getOutputStream().write((withToken.toString() + "\n").toByteArray())
            val reply = s.getInputStream().bufferedReader().readLine() ?: return false
            Json.parseToJsonElement(reply).jsonObject["ok"]?.jsonPrimitive?.content == "true"
        }
    }.getOrDefault(false)
}

/**
 * Eklentiden gelen `add` iletisi. Öğelerin hepsi aynı sunucudansa çerezleri de alınır;
 * farklı sunuculara ait çerezler birbirine gönderilmesin diye karışık listelerde çerez kullanılmaz.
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
    )
}

/** Firefox'un native messaging çerçeveleri: 4 baytlık (yerel bayt sıralı) uzunluk + UTF-8 JSON. */
object NativeFrames {
    fun read(input: InputStream): JsonObject? {
        val data = DataInputStream(input)
        val header = ByteArray(4)
        try {
            data.readFully(header)
        } catch (e: EOFException) {
            return null
        }
        val length = ByteBuffer.wrap(header).order(ByteOrder.nativeOrder()).int
        require(length in 0..(64 * 1024 * 1024)) { "geçersiz uzunluk: $length" }
        val body = ByteArray(length)
        data.readFully(body)
        return Json.parseToJsonElement(body.decodeToString()).jsonObject
    }

    fun write(output: OutputStream, msg: JsonObject) {
        val body = msg.toString().toByteArray()
        output.write(ByteBuffer.allocate(4).order(ByteOrder.nativeOrder()).putInt(body.size).array())
        output.write(body)
        output.flush()
    }
}

/** Firefox'un başlattığı aracı süreç: iletiyi çalışan uygulamaya iletir, uygulama kapalıysa başlatır. */
fun runNativeHost(dataDir: File, args: Array<String>) {
    val log = File(dataDir, "native-host.log")
    if (log.length() > 256 * 1024) log.delete()
    fun note(text: String) = runCatching { log.appendText("${java.time.LocalDateTime.now()} $text\n") }
    note("başladı: ${args.joinToString(" ")}")
    val out = FileOutputStream(FileDescriptor.out)
    val msg = runCatching { NativeFrames.read(System.`in`) }.onFailure { note("okunamadı: $it") }.getOrNull() ?: return
    note("ileti: ${msg["type"]}")
    var ok = IpcClient.send(dataDir, msg)
    if (!ok) note("çalışan uygulama yok, başlatılıyor")
    if (!ok && msg.str("type") != "ping") {
        ok = launchApp(dataDir) && run {
            val until = System.currentTimeMillis() + 30_000
            var sent = false
            while (!sent && System.currentTimeMillis() < until) {
                Thread.sleep(500)
                sent = IpcClient.send(dataDir, msg)
            }
            sent
        }
    }
    note("sonuç: $ok")
    NativeFrames.write(out, buildJsonObject { put("ok", ok); put("version", APP_VERSION) })
}

private fun launchApp(dataDir: File): Boolean = runCatching {
    val command = Launcher.appCommand(dataDir) ?: return false
    ProcessBuilder(command).redirectErrorStream(true).redirectOutput(ProcessBuilder.Redirect.DISCARD).start()
    true
}.getOrDefault(false)

/** Uygulamanın kendisini ve aracı süreci başlatacak komutlar; geliştirme sırasında Java + sınıf yolu, paketlenince uygulama dosyası. */
object Launcher {
    private val windows = System.getProperty("os.name").lowercase().startsWith("windows")

    private fun packaged(): String? = System.getProperty("jpackage.app-path")

    private fun javaCommand(): String? = ProcessHandle.current().info().command().orElse(null)

    private fun argFile(dataDir: File, name: String, extra: List<String>): File {
        fun quote(s: String) = "\"" + s.replace('\\', '/') + "\""
        val lines = buildList {
            add("-cp")
            add(quote(System.getProperty("java.class.path")))
            System.getProperty("saganak.data")?.let { add(quote("-Dsaganak.data=$it")) }
            add("--enable-native-access=ALL-UNNAMED")
            add("dev.saganak.desktop.MainKt")
            addAll(extra)
        }
        return File(dataDir, name).apply { writeText(lines.joinToString("\n")) }
    }

    /** Uygulama çalışırken yazılır; aracı süreç kapalı uygulamayı bununla başlatır. */
    fun writeArgFiles(dataDir: File) {
        if (packaged() != null) return
        argFile(dataDir, "app.args", emptyList())
        argFile(dataDir, "native-host.args", listOf("--native-host"))
    }

    fun appCommand(dataDir: File): List<String>? {
        packaged()?.let { return listOf(it) }
        val java = javaCommand() ?: return null
        val args = File(dataDir, "app.args").takeIf { it.isFile } ?: return null
        return listOf(java.replace("java.exe", "javaw.exe"), "@${args.path}")
    }

    fun hostScriptFile(dataDir: File) = File(dataDir, if (windows) "native-host.bat" else "native-host.sh")

    fun hostScriptText(dataDir: File): String? {
        val packaged = packaged()
        val java = javaCommand()
        val command = when {
            packaged != null -> "\"$packaged\" --native-host"
            java != null -> "\"$java\" @\"${File(dataDir, "native-host.args").path}\""
            else -> return null
        }
        return if (windows) "@echo off\r\n$command\r\n" else "#!/bin/sh\nexec $command\n"
    }

    /** Firefox'un çalıştıracağı betik. */
    fun writeHostScript(dataDir: File): File? {
        val text = hostScriptText(dataDir) ?: return null
        return hostScriptFile(dataDir).apply {
            writeText(text)
            if (!windows) setExecutable(true)
        }
    }
}

/** Firefox'a aracı süreci tanıtır: Windows'ta kullanıcı kayıt defteri, diğerlerinde kullanıcı klasöründeki JSON. */
object NativeHostRegistration {

    fun register(dataDir: File): Boolean = runCatching {
        Launcher.writeArgFiles(dataDir)
        val script = Launcher.writeHostScript(dataDir) ?: return false
        val manifest = buildJsonObject {
            put("name", NATIVE_HOST_NAME)
            put("description", "Sağanak indirme yöneticisi")
            put("path", script.absolutePath)
            put("type", "stdio")
            put("allowed_extensions", JsonArray(listOf(JsonPrimitive(EXTENSION_ID))))
        }.toString()
        val home = File(System.getProperty("user.home"))
        val os = System.getProperty("os.name").lowercase()
        when {
            os.startsWith("windows") -> {
                val file = File(dataDir, "native-host.json").apply { writeText(manifest) }
                val key = "HKCU\\Software\\Mozilla\\NativeMessagingHosts\\$NATIVE_HOST_NAME"
                val p = ProcessBuilder("reg", "add", key, "/ve", "/t", "REG_SZ", "/d", file.absolutePath, "/f")
                    .redirectErrorStream(true).redirectOutput(ProcessBuilder.Redirect.DISCARD).start()
                p.waitFor() == 0
            }
            os.startsWith("mac") -> writeTo(File(home, "Library/Application Support/Mozilla/NativeMessagingHosts"), manifest)
            else -> writeTo(File(home, ".mozilla/native-messaging-hosts"), manifest)
        }
    }.getOrDefault(false)

    /** Kayıtlı bildirim dosyası var mı ve gösterdiği betik bu uygulamayı mı çalıştırıyor. */
    fun isRegistered(dataDir: File): Boolean = runCatching {
        val os = System.getProperty("os.name").lowercase()
        val home = File(System.getProperty("user.home"))
        val manifestFile = when {
            os.startsWith("windows") -> {
                val key = "HKCU\\Software\\Mozilla\\NativeMessagingHosts\\$NATIVE_HOST_NAME"
                val p = ProcessBuilder("reg", "query", key, "/ve").redirectErrorStream(true).start()
                val out = p.inputStream.bufferedReader().readText()
                if (p.waitFor() != 0) return false
                val path = out.lines().firstOrNull { "REG_SZ" in it }?.substringAfter("REG_SZ")?.trim() ?: return false
                File(path)
            }
            os.startsWith("mac") -> File(home, "Library/Application Support/Mozilla/NativeMessagingHosts/$NATIVE_HOST_NAME.json")
            else -> File(home, ".mozilla/native-messaging-hosts/$NATIVE_HOST_NAME.json")
        }
        if (!manifestFile.isFile) return false
        val script = File(Json.parseToJsonElement(manifestFile.readText()).jsonObject["path"]!!.jsonPrimitive.content)
        if (!script.isFile) return false
        script.canonicalFile == Launcher.hostScriptFile(dataDir).canonicalFile && script.readText() == Launcher.hostScriptText(dataDir)
    }.getOrDefault(false)

    private fun writeTo(dir: File, manifest: String): Boolean {
        dir.mkdirs()
        File(dir, "$NATIVE_HOST_NAME.json").writeText(manifest)
        return true
    }
}
