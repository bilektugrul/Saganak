package dev.saganak.desktop

import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.vector.addPathNodes
import androidx.compose.ui.graphics.vector.group
import androidx.compose.ui.unit.dp

/** The desktop counterpart of the Android launcher icon: the visible area of the adaptive icon, with rounded corners. */
val AppIcon: ImageVector by lazy {
    ImageVector.Builder("Saganak", 256.dp, 256.dp, viewportWidth = 72f, viewportHeight = 72f).apply {
        group(translationX = -18f, translationY = -18f) {
            addPath(
                pathData = addPathNodes("M34,18H74A16,16 0 0 1 90,34V74A16,16 0 0 1 74,90H34A16,16 0 0 1 18,74V34A16,16 0 0 1 34,18Z"),
                fill = Brush.linearGradient(listOf(Color(0xFF2F5BFF), Color(0xFF00A3D9)), Offset(18f, 18f), Offset(90f, 90f)),
            )
            addPath(
                pathData = addPathNodes("M34,48a10,10 0,1 1,20 0a10,10 0,1 1,-20 0zM45,42a13,13 0,1 1,26 0a13,13 0,1 1,-26 0zM61,51a8,8 0,1 1,16 0a8,8 0,1 1,-16 0zM44,45H69V58H44z"),
                fill = SolidColor(Color.White),
            )
            addPath(
                pathData = addPathNodes("M44,64V70M66,64V70"),
                stroke = SolidColor(Color.White),
                strokeAlpha = 0.75f,
                strokeLineWidth = 4f,
                strokeLineCap = StrokeCap.Round,
            )
            addPath(
                pathData = addPathNodes("M55,63V80M47.5,72.5L55,80L62.5,72.5"),
                stroke = SolidColor(Color.White),
                strokeLineWidth = 5f,
                strokeLineCap = StrokeCap.Round,
                strokeLineJoin = StrokeJoin.Round,
            )
        }
    }.build()
}
