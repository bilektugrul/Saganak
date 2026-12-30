package dev.saganak

import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Rect
import android.view.Gravity
import android.view.View
import android.view.WindowManager
import android.view.inspector.WindowInspector
import androidx.compose.ui.test.junit4.ComposeTestRule
import java.io.File

private const val STILL = 4
private const val LONGEST = 40

/** Lets the screen go on until it stops changing, then draws it into `build/screens/<name>.png`. */
fun ComposeTestRule.saveScreen(name: String) {
    var last = drawScreen()
    var same = 0
    for (i in 1..LONGEST) {
        Thread.sleep(100)
        mainClock.advanceTimeBy(250)
        val now = drawScreen()
        same = if (now.sameAs(last)) same + 1 else 0
        last.recycle()
        last = now
        if (same == STILL) break
    }
    val file = File("build/screens/$name.png").apply { parentFile?.mkdirs() }
    file.outputStream().use { last.compress(Bitmap.CompressFormat.PNG, 100, it) }
}

/** Every open window, dialogs and menus on top of the screen. */
private fun ComposeTestRule.drawScreen(): Bitmap {
    waitForIdle()
    return runOnUiThread {
        val windows = WindowInspector.getGlobalWindowViews()
        val screen = Rect(0, 0, windows.first().width, windows.first().height)
        Bitmap.createBitmap(screen.width(), screen.height(), Bitmap.Config.ARGB_8888).also { picture ->
            windows.forEach { Canvas(picture).drawWindow(it, screen) }
        }
    }
}

private fun Canvas.drawWindow(window: View, screen: Rect) {
    val params = window.layoutParams as WindowManager.LayoutParams
    if (params.flags and WindowManager.LayoutParams.FLAG_DIM_BEHIND != 0) drawColor(Color.argb(params.dimAmount, 0f, 0f, 0f))
    val place = Rect()
    Gravity.apply(params.gravity, window.width, window.height, screen, params.x, params.y, place)
    translate(place.left.toFloat(), place.top.toFloat())
    window.draw(this)
}
