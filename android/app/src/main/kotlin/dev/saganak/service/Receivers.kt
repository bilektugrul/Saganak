package dev.saganak.service

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import dev.saganak.app
import dev.saganak.core.DeleteMode

class NotificationActionReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val controller = context.app.controller
        val id = intent.getLongExtra(EXTRA_ID, -1)
        when (intent.action) {
            ACTION_PAUSE -> controller.pause(listOf(id))
            ACTION_RESUME -> controller.resume(listOf(id))
            ACTION_CANCEL -> controller.delete(listOf(id), DeleteMode.RECORD_AND_FILES)
            ACTION_PAUSE_ALL -> controller.pauseAll(skipNonResumable = true)
            ACTION_RESUME_ALL -> controller.resumeAll()
            ACTION_STOP_SHARING -> controller.pause(controller.items.value.filter { it.status.isSeeding }.map { it.id })
        }
    }

    companion object {
        const val EXTRA_ID = "id"
        const val ACTION_PAUSE = "dev.saganak.PAUSE"
        const val ACTION_RESUME = "dev.saganak.RESUME"
        const val ACTION_CANCEL = "dev.saganak.CANCEL"
        const val ACTION_PAUSE_ALL = "dev.saganak.PAUSE_ALL"
        const val ACTION_RESUME_ALL = "dev.saganak.RESUME_ALL"
        const val ACTION_STOP_SHARING = "dev.saganak.STOP_SHARING"
    }
}

class ScheduleReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val id = intent.getLongExtra(EXTRA_ID, -1)
        if (id >= 0) context.app.controller.onScheduleFired(id)
    }

    companion object {
        const val ACTION_FIRE = "dev.saganak.SCHEDULE"
        const val EXTRA_ID = "id"
    }
}

/** Sets alarms at boot and after an update, and queues unfinished downloads. */
class BootReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        when (intent.action) {
            Intent.ACTION_BOOT_COMPLETED, Intent.ACTION_MY_PACKAGE_REPLACED -> {
                val controller = context.app.controller
                controller.rescheduleAlarms()
                if (context.app.prefs.current.autoResume) controller.start()
                LinkReceiverService.sync(context)
            }
        }
    }
}
