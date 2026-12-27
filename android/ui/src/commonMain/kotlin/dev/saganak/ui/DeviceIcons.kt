package dev.saganak.ui

import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Android
import androidx.compose.material.icons.outlined.Computer
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.PathFillType
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.vector.addPathNodes
import androidx.compose.ui.graphics.vector.group
import androidx.compose.ui.unit.dp
import dev.saganak.core.ffi.FfiDeviceKind

private fun logo(vararg paths: String, scale: Float = 1f, x: Float = 0f, y: Float = 0f): ImageVector =
    ImageVector.Builder(defaultWidth = 24.dp, defaultHeight = 24.dp, viewportWidth = 24f, viewportHeight = 24f)
        .group(scaleX = scale, scaleY = scale, translationX = x, translationY = y) {
            paths.forEach { addPath(addPathNodes(it), PathFillType.EvenOdd, fill = SolidColor(Color.Black)) }
        }
        .build()

private val windows by lazy {
    logo(
        "M3 3h8.5v8.5H3zM12.5 3H21v8.5h-8.5zM3 12.5h8.5V21H3zM12.5 12.5H21V21h-8.5z",
    )
}

private val linux by lazy {
    logo(
        "M12 2C9.5 2 8 3.9 8 6.5c0 2-.2 3.3-1.3 5C5.5 13.3 4.8 15 4.8 17c0 1 .2 1.9.6 2.7h13.2c.4-.8.6-1.7.6-2.7 0-2-.7-3.7-1.9-5.5C16.2 9.8 16 8.5 16 6.5 16 3.9 14.5 2 12 2zM12 10.2c-2.3 0-4.2 2.9-4.2 5.8 0 1.6.8 2.7 1.6 3.7h5.2c.8-1 1.6-2.1 1.6-3.7 0-2.9-1.9-5.8-4.2-5.8zM9.8 5.9a.8.8 0 1 0 1.6 0 .8.8 0 1 0-1.6 0zM12.6 5.9a.8.8 0 1 0 1.6 0 .8.8 0 1 0-1.6 0zM10.6 7.6h2.8L12 9.2z",
        "M5 20.6a3.2 1.4 0 1 0 6.4 0 3.2 1.4 0 1 0-6.4 0z",
        "M12.6 20.6a3.2 1.4 0 1 0 6.4 0 3.2 1.4 0 1 0-6.4 0z",
    )
}

private val apple by lazy {
    logo(
        "M12.152 6.896c-.948 0-2.415-1.078-3.96-1.04-2.04.027-3.91 1.183-4.961 3.014-2.117 3.675-.546 9.103 1.519 12.09 1.013 1.454 2.208 3.09 3.792 3.039 1.52-.065 2.09-.987 3.935-.987 1.831 0 2.35.987 3.96.948 1.637-.026 2.676-1.48 3.676-2.948 1.156-1.688 1.636-3.325 1.662-3.415-.039-.013-3.182-1.221-3.22-4.857-.026-3.04 2.48-4.494 2.597-4.559-1.429-2.09-3.623-2.324-4.39-2.376-2-.156-3.675 1.09-4.61 1.09zM15.53 3.83c.843-1.012 1.4-2.427 1.245-3.83-1.207.052-2.662.805-3.532 1.818-.78.896-1.454 2.338-1.273 3.714 1.338.104 2.715-.688 3.559-1.701",
        scale = 0.85f,
        x = 1.8f,
        y = 1.6f,
    )
}

internal fun deviceIcon(kind: FfiDeviceKind): ImageVector = when (kind) {
    FfiDeviceKind.COMPUTER -> Icons.Outlined.Computer
    FfiDeviceKind.PHONE -> Icons.Outlined.Android
    FfiDeviceKind.WINDOWS -> windows
    FfiDeviceKind.LINUX -> linux
    FfiDeviceKind.MAC -> apple
}
