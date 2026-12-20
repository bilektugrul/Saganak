package dev.saganak.ui.theme

import androidx.compose.material3.ColorScheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import dev.saganak.data.Settings
import dev.saganak.data.ThemeMode
import kotlin.math.abs

val Accents = listOf(
    Color(0xFF3D6BFF), // mavi
    Color(0xFF00A88F), // cyan-green
    Color(0xFF7C4DFF), // mor
    Color(0xFFE5486B), // pembe
    Color(0xFFFF7A2F), // turuncu
    Color(0xFF2E9E44), // green
    Color(0xFFD4A300), // kehribar
    Color(0xFF00A3D9), // sky blue
)

val LocalSettings = staticCompositionLocalOf { Settings() }

fun useDarkTheme(mode: ThemeMode, system: Boolean) = when (mode) {
    ThemeMode.SYSTEM -> system
    ThemeMode.LIGHT -> false
    ThemeMode.DARK, ThemeMode.AMOLED -> true
}

fun ColorScheme.toAmoled() = copy(
    background = Color.Black,
    surface = Color.Black,
    surfaceDim = Color.Black,
    surfaceContainerLowest = Color.Black,
    surfaceContainerLow = Color(0xFF0A0A0A),
    surfaceContainer = Color(0xFF101010),
    surfaceContainerHigh = Color(0xFF161616),
    surfaceContainerHighest = Color(0xFF1C1C1C),
    surfaceVariant = Color(0xFF1C1C1C),
)

private fun contrast(a: Color, b: Color): Float {
    val x = a.luminance()
    val y = b.luminance()
    return (maxOf(x, y) + 0.05f) / (minOf(x, y) + 0.05f)
}

/** Darkens a tone until [text] reads on it at WCAG AA; bright hues like teal and yellow need it. */
private fun readableUnder(text: Color, lightness: Float, tone: (Float) -> Color): Color {
    var l = lightness
    while (l > 0.05f && contrast(text, tone(l)) < 4.6f) l -= 0.01f
    return tone(l)
}

/** Builds a Material 3 color scheme from a single accent color (HSL tones). */
fun seedScheme(seed: Color, dark: Boolean): ColorScheme {
    val (h, s, _) = seed.toHsl()
    fun t(l: Float, sat: Float = s, hue: Float = h) = hsl(hue, sat.coerceIn(0f, 1f), l)
    val sec = (h + 25f) % 360f
    val ter = (h + 70f) % 360f
    val ns = s * 0.10f
    val nvs = s * 0.18f
    return if (!dark) lightColorScheme(
        primary = readableUnder(Color.White, 0.42f) { t(it) }, onPrimary = Color.White,
        primaryContainer = t(0.90f), onPrimaryContainer = t(0.12f),
        secondary = readableUnder(Color.White, 0.40f) { t(it, s * 0.45f, sec) }, onSecondary = Color.White,
        secondaryContainer = t(0.90f, s * 0.45f, sec), onSecondaryContainer = t(0.12f, s * 0.45f, sec),
        tertiary = readableUnder(Color.White, 0.40f) { t(it, s * 0.6f, ter) }, onTertiary = Color.White,
        tertiaryContainer = t(0.90f, s * 0.6f, ter), onTertiaryContainer = t(0.12f, s * 0.6f, ter),
        background = t(0.985f, ns), onBackground = t(0.10f, ns),
        surface = t(0.985f, ns), onSurface = t(0.10f, ns),
        surfaceVariant = t(0.90f, nvs), onSurfaceVariant = t(0.30f, nvs),
        surfaceContainerLowest = Color.White,
        surfaceContainerLow = t(0.965f, ns),
        surfaceContainer = t(0.945f, ns),
        surfaceContainerHigh = t(0.925f, ns),
        surfaceContainerHighest = t(0.905f, ns),
        outline = t(0.50f, nvs), outlineVariant = t(0.80f, nvs),
        inverseSurface = t(0.20f, ns), inverseOnSurface = t(0.95f, ns), inversePrimary = t(0.80f),
    ) else darkColorScheme(
        primary = t(0.78f), onPrimary = t(0.18f),
        primaryContainer = readableUnder(t(0.90f), 0.28f) { t(it) }, onPrimaryContainer = t(0.90f),
        secondary = t(0.78f, s * 0.45f, sec), onSecondary = t(0.18f, s * 0.45f, sec),
        secondaryContainer = t(0.28f, s * 0.45f, sec), onSecondaryContainer = t(0.90f, s * 0.45f, sec),
        tertiary = t(0.78f, s * 0.6f, ter), onTertiary = t(0.18f, s * 0.6f, ter),
        tertiaryContainer = t(0.28f, s * 0.6f, ter), onTertiaryContainer = t(0.90f, s * 0.6f, ter),
        background = t(0.07f, ns), onBackground = t(0.90f, ns),
        surface = t(0.07f, ns), onSurface = t(0.90f, ns),
        surfaceVariant = t(0.22f, nvs), onSurfaceVariant = t(0.80f, nvs),
        surfaceContainerLowest = t(0.04f, ns),
        surfaceContainerLow = t(0.09f, ns),
        surfaceContainer = t(0.11f, ns),
        surfaceContainerHigh = t(0.14f, ns),
        surfaceContainerHighest = t(0.17f, ns),
        outline = t(0.58f, nvs), outlineVariant = t(0.28f, nvs),
        inverseSurface = t(0.90f, ns), inverseOnSurface = t(0.15f, ns), inversePrimary = t(0.42f),
    )
}

private fun Color.toHsl(): Triple<Float, Float, Float> {
    val max = maxOf(red, green, blue)
    val min = minOf(red, green, blue)
    val l = (max + min) / 2f
    if (max == min) return Triple(0f, 0f, l)
    val d = max - min
    val s = if (l > 0.5f) d / (2f - max - min) else d / (max + min)
    val h = when (max) {
        red -> ((green - blue) / d + (if (green < blue) 6f else 0f))
        green -> ((blue - red) / d + 2f)
        else -> ((red - green) / d + 4f)
    } * 60f
    return Triple(h, s, l)
}

private fun hsl(h: Float, s: Float, l: Float): Color {
    val c = (1f - abs(2f * l - 1f)) * s
    val x = c * (1f - abs((h / 60f) % 2f - 1f))
    val m = l - c / 2f
    val (r, g, b) = when {
        h < 60f -> Triple(c, x, 0f)
        h < 120f -> Triple(x, c, 0f)
        h < 180f -> Triple(0f, c, x)
        h < 240f -> Triple(0f, x, c)
        h < 300f -> Triple(x, 0f, c)
        else -> Triple(c, 0f, x)
    }
    return Color((r + m).coerceIn(0f, 1f), (g + m).coerceIn(0f, 1f), (b + m).coerceIn(0f, 1f))
}
