package dev.saganak.core

import dev.saganak.data.OutputSpec
import dev.saganak.engine.RequestOptions
import dev.saganak.engine.StreamChoice
import dev.saganak.engine.Subtitle
import dev.saganak.ui.AddRequest
import java.net.URI
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.doubleOrNull
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.longOrNull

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
