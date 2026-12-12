package dev.saganak.engine

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.withContext
import java.io.File
import java.util.Locale
import java.util.MissingResourceException
import java.util.concurrent.TimeUnit
import kotlin.coroutines.coroutineContext

/** Ayrı gelen görüntü ve ses izlerini ve altyazıları yeniden kodlamadan (altyazılar MP4 metnine çevrilerek) tek MP4 dosyasında birleştirir. */
object Ffmpeg {

    data class Input(val file: File, val name: String? = null, val language: String? = null)

    /** Önce [explicit] yolu, sonra PATH'teki ffmpeg'i dener. */
    fun find(explicit: String? = null): File? {
        explicit?.takeIf { it.isNotBlank() }?.let { File(it) }?.takeIf { it.isFile }?.let { return it }
        val names = if (System.getProperty("os.name").orEmpty().startsWith("Windows")) listOf("ffmpeg.exe") else listOf("ffmpeg")
        val path = System.getenv("PATH").orEmpty().split(File.pathSeparatorChar).filter { it.isNotBlank() }
        return path.asSequence().flatMap { dir -> names.asSequence().map { File(dir.trim('"'), it) } }.firstOrNull { it.isFile }
    }

    /** ISO 639-1 ("tr") kodunu MP4'ün beklediği ISO 639-2 ("tur") koduna çevirir. */
    private fun language3(code: String?): String? {
        val c = code?.trim()?.takeIf { it.isNotEmpty() } ?: return null
        if (c.length == 3) return c.lowercase()
        return try {
            Locale.forLanguageTag(c).isO3Language.takeIf { it.isNotEmpty() }
        } catch (e: MissingResourceException) {
            null
        }
    }

    fun arguments(ffmpeg: File, video: File, audio: List<Input>, output: File, subtitles: List<Input> = emptyList()): List<String> {
        val args = mutableListOf(ffmpeg.path, "-hide_banner", "-loglevel", "error", "-y", "-i", video.path)
        audio.forEach { args += listOf("-i", it.file.path) }
        subtitles.forEach { args += listOf("-i", it.file.path) }
        args += listOf("-map", "0:v")
        if (audio.isEmpty()) args += listOf("-map", "0:a?")
        audio.indices.forEach { args += listOf("-map", "${it + 1}:a") }
        subtitles.indices.forEach { args += listOf("-map", "${audio.size + it + 1}:s") }
        args += listOf("-c", "copy")
        if (subtitles.isNotEmpty()) args += listOf("-c:s", "mov_text")
        audio.forEachIndexed { i, a ->
            language3(a.language)?.let { args += listOf("-metadata:s:a:$i", "language=$it") }
            a.name?.takeIf { it.isNotBlank() }?.let { args += listOf("-metadata:s:a:$i", "title=$it", "-metadata:s:a:$i", "handler_name=$it") }
            args += listOf("-disposition:a:$i", if (i == 0) "default" else "0")
        }
        subtitles.forEachIndexed { i, s ->
            language3(s.language)?.let { args += listOf("-metadata:s:s:$i", "language=$it") }
            s.name?.takeIf { it.isNotBlank() }?.let { args += listOf("-metadata:s:s:$i", "title=$it", "-metadata:s:s:$i", "handler_name=$it") }
            args += listOf("-disposition:s:$i", "0")
        }
        args += listOf("-movflags", "+faststart", "-f", "mp4", output.path)
        return args
    }

    /** İptal edilirse ffmpeg süreci sonlandırılır. Hata olursa ffmpeg'in son satırlarıyla [DownloadError.Unknown] fırlatır. */
    suspend fun mux(ffmpeg: File, video: File, audio: List<Input>, output: File, subtitles: List<Input> = emptyList()) = withContext(Dispatchers.IO) {
        val log = File(output.path + ".ffmpeg.log")
        val process = ProcessBuilder(arguments(ffmpeg, video, audio, output, subtitles))
            .redirectErrorStream(true)
            .redirectOutput(log)
            .start()
        try {
            while (!process.waitFor(200, TimeUnit.MILLISECONDS)) coroutineContext.ensureActive()
            val code = process.exitValue()
            if (code != 0) {
                val tail = log.takeIf { it.exists() }?.readLines()?.takeLast(5)?.joinToString(" · ").orEmpty()
                throw DownloadError.Unknown("ffmpeg birleştiremedi ($code): $tail")
            }
        } finally {
            if (process.isAlive) process.destroyForcibly()
            log.delete()
        }
    }
}
