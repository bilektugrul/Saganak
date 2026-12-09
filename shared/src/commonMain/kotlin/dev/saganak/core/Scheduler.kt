package dev.saganak.core

/** Zamanlanmış indirmeler; zamanı gelince [DownloadController.onScheduleFired] çağrılmalıdır. */
interface Scheduler {
    fun schedule(id: Long, atMillis: Long)
    fun cancel(id: Long)
}
