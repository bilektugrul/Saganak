package dev.saganak.service

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import dev.saganak.app
import dev.saganak.core.DeleteMode
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch

class NotificationActionReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val controller = context.app.controller
        val id = intent.getLongExtra(EXTRA_ID, -1)
        val name = intent.action.orEmpty()
        if (name.startsWith("$ACTION_ACCEPT_REQUEST.")) return inBackground { controller.acceptRequests(listOf(id)) }
        if (name.startsWith("$ACTION_REJECT_REQUEST.")) return inBackground { controller.rejectRequests(listOf(id)) }
        when (name) {
            ACTION_PAUSE -> controller.pause(listOf(id))
            ACTION_RESUME -> controller.resume(listOf(id))
            ACTION_RUN_ANYWAY -> controller.runOnAnyNetwork(listOf(id))
            ACTION_CANCEL -> controller.delete(listOf(id), DeleteMode.RECORD_AND_FILES)
            ACTION_PAUSE_ALL -> controller.pauseAll(skipNonResumable = true)
            ACTION_RESUME_ALL -> controller.resumeAll()
            ACTION_STOP_RECEIVING -> context.app.prefs.update { it.copy(receiveLinks = false) }
            ACTION_STOP_SENDING -> controller.stopSending()
            ACTION_STOP_SHARING -> controller.pause(controller.items.value.filter { it.status.isSeeding }.map { it.id })
        }
    }

    private fun inBackground(work: suspend () -> Unit) {
        val pending = goAsync()
        CoroutineScope(Dispatchers.IO).launch {
            try {
                work()
            } finally {
                pending.finish()
            }
        }
    }

    companion object {
        const val EXTRA_ID = "id"
        const val ACTION_ACCEPT_REQUEST = "dev.saganak.ACCEPT_REQUEST"
        const val ACTION_REJECT_REQUEST = "dev.saganak.REJECT_REQUEST"
        const val ACTION_PAUSE = "dev.saganak.PAUSE"
        const val ACTION_RESUME = "dev.saganak.RESUME"
        const val ACTION_RUN_ANYWAY = "dev.saganak.RUN_ANYWAY"
        const val ACTION_CANCEL = "dev.saganak.CANCEL"
        const val ACTION_PAUSE_ALL = "dev.saganak.PAUSE_ALL"
        const val ACTION_RESUME_ALL = "dev.saganak.RESUME_ALL"
        const val ACTION_STOP_RECEIVING = "dev.saganak.STOP_RECEIVING"
        const val ACTION_STOP_SENDING = "dev.saganak.STOP_SENDING"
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
