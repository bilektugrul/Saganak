package dev.saganak.desktop

import dev.saganak.ui.VerifyResult
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull
import java.awt.Desktop
import java.net.URI
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap

/**
 * Bot doğrulaması kullanıcının tarayıcısında yapılır: adres "#saganak-verify=<anahtar>" ekiyle açılır, kullanıcı
 * doğrulamayı geçince Firefox eklentisi çerezleri ve tarayıcı kimliğini anahtarla birlikte geri yollar.
 */
object BrowserVerifier {
    const val MARK = "saganak-verify"

    private val pending = ConcurrentHashMap<String, (VerifyResult) -> Unit>()

    fun start(url: String, onResult: (VerifyResult) -> Unit): String {
        val token = UUID.randomUUID().toString()
        pending[token] = onResult
        open(url, token)
        return token
    }

    fun cancel(token: String) {
        pending.remove(token)
    }

    fun open(url: String, token: String): Boolean = runCatching {
        val target = URI(url.substringBefore('#') + "#$MARK=$token")
        Thread { runCatching { Desktop.getDesktop().browse(target) } }.apply { isDaemon = true }.start()
        true
    }.getOrDefault(false)

    /** Eklentinin "verified" iletisi; bekleyen doğrulama yoksa false. */
    fun complete(msg: JsonObject): Boolean {
        fun str(key: String) = (msg[key] as? JsonPrimitive)?.contentOrNull?.ifBlank { null }
        val token = str("token") ?: return false
        val onResult = pending.remove(token) ?: return false
        onResult(VerifyResult(str("url"), str("cookies").orEmpty(), str("userAgent").orEmpty()))
        return true
    }
}
