package dev.saganak

import android.Manifest
import android.content.Context
import android.os.Environment
import android.os.PowerManager
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Implementation
import org.robolectric.annotation.Implements
import org.robolectric.shadows.ShadowAlarmManager
import org.robolectric.shadows.ShadowEnvironment

/** The app with every permission given; it wasn't installed from an APK, so there is no folder with its libraries. */
class ScreensApp : SaganakApp() {
    override fun attachBaseContext(base: Context) {
        base.applicationInfo.nativeLibraryDir = base.filesDir.path
        super.attachBaseContext(base)
    }

    override fun onCreate() {
        shadowOf(this).grantPermissions(Manifest.permission.POST_NOTIFICATIONS)
        shadowOf(getSystemService(PowerManager::class.java)).setIgnoringBatteryOptimizations(packageName, true)
        ShadowAlarmManager.setCanScheduleExactAlarms(true)
        super.onCreate()
    }
}

/** Robolectric has no storage to ask about the access to all files. */
@Implements(Environment::class)
class AllFiles : ShadowEnvironment() {
    companion object {
        @JvmStatic
        @Implementation
        fun isExternalStorageManager(): Boolean = true
    }
}
