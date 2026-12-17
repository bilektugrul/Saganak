package dev.saganak.core

import android.content.Context
import android.database.sqlite.SQLiteDatabase
import android.os.Build
import android.util.Log
import dev.saganak.BuildConfig
import dev.saganak.data.LogLevel
import dev.saganak.service.DownloadService
import java.io.File

class AndroidPlatform(private val context: Context) : Platform {

    override val appVersion = "${BuildConfig.VERSION_NAME} (${BuildConfig.VERSION_CODE})"
    override val systemInfo = "Android ${Build.VERSION.RELEASE} (SDK ${Build.VERSION.SDK_INT}) · ${Build.MANUFACTURER} ${Build.MODEL}"
    override val cacheDir: File get() = context.cacheDir
    override val debug = BuildConfig.DEBUG

    override fun debugLog(level: LogLevel, message: String, error: Throwable?) {
        val priority = when (level) {
            LogLevel.DEBUG -> Log.DEBUG
            LogLevel.INFO -> Log.INFO
            LogLevel.WARN -> Log.WARN
            LogLevel.ERROR -> Log.ERROR
        }
        Log.println(priority, TAG, if (error == null) message else message + "\n" + Log.getStackTraceString(error))
    }

    /** The remux-only ffmpeg built by ffmpeg-android/build.sh, installed with the app's native libraries. */
    override val ffmpeg: File? by lazy {
        File(context.applicationInfo.nativeLibraryDir, "libffmpeg.so").takeIf { it.isFile && it.canExecute() }
    }

    override fun keepAlive(): Boolean = DownloadService.isRunning || DownloadService.start(context)

    override fun releaseMemory() {
        SQLiteDatabase.releaseMemory()
    }

    private companion object {
        const val TAG = "Saganak"
    }
}
