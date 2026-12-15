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
 * Bot checks happen in the user's browser: the address opens with a "#saganak-verify=<key>" suffix, and when the user
 * passes the check the Firefox extension sends the cookies and browser identity back with the key.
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

    /** The extension's "verified" message; false if no check is waiting. */
    fun complete(msg: JsonObject): Boolean {
        fun str(key: String) = (msg[key] as? JsonPrimitive)?.contentOrNull?.ifBlank { null }
        val token = str("token") ?: return false
        val onResult = pending.remove(token) ?: return false
        onResult(VerifyResult(str("url"), str("cookies").orEmpty(), str("userAgent").orEmpty()))
        return true
    }
}
