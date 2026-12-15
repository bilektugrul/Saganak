package dev.saganak.core

import dev.saganak.data.LogLevel
import java.io.File

/** What the controller and the log need from the operating system. */
interface Platform {
    /** E.g. "0.1.0 (3)". */
    val appVersion: String
    /** System line written at the top of an exported log. */
    val systemInfo: String
    val cacheDir: File
    /** Whether log records are also written to the developer console. */
    val debug: Boolean

    fun debugLog(level: LogLevel, message: String, error: Throwable? = null)

    /** Keeps the process alive while downloads run (a foreground service on Android); returns false if not allowed. */
    fun keepAlive(): Boolean = true

    fun releaseMemory() = Unit

    /** ffmpeg for merging streams with separate audio tracks; null if missing. */
    val ffmpeg: File? get() = null
}
