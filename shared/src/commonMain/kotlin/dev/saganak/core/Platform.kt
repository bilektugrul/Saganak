package dev.saganak.core

import dev.saganak.data.LogLevel
import java.io.File

/** Denetleyicinin ve günlüğün işletim sisteminden istedikleri. */
interface Platform {
    /** Ör. "0.1.0 (3)". */
    val appVersion: String
    /** Dışa aktarılan günlüğün başına yazılan sistem satırı. */
    val systemInfo: String
    val cacheDir: File
    /** Günlük kayıtları ayrıca geliştirici konsoluna da yazılsın mı. */
    val debug: Boolean

    fun debugLog(level: LogLevel, message: String, error: Throwable? = null)

    /** Çalışan indirme varken sürecin yaşamasını sağlar (Android'de ön plan servisi); izin verilmezse false döner. */
    fun keepAlive(): Boolean = true

    fun releaseMemory() = Unit

    /** Ayrı ses izli akışları birleştirmek için ffmpeg; yoksa null. */
    val ffmpeg: File? get() = null
}
