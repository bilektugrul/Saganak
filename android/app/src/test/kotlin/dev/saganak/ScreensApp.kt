package dev.saganak

import android.content.Context

/** The app where nothing was installed from an APK, so there is no folder with its libraries. */
class ScreensApp : SaganakApp() {
    override fun attachBaseContext(base: Context) {
        base.applicationInfo.nativeLibraryDir = base.filesDir.path
        super.attachBaseContext(base)
    }
}
