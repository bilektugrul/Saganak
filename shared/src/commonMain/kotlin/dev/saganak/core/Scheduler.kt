package dev.saganak.core

/** Scheduled downloads; [DownloadController.onScheduleFired] must be called when the time comes. */
interface Scheduler {
    fun schedule(id: Long, atMillis: Long)
    fun cancel(id: Long)
}
