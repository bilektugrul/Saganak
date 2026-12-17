package dev.saganak.ui.theme

import android.os.Build
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.ColorScheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Shapes
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.material3.dynamicLightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.remember
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import dev.saganak.data.Settings
import dev.saganak.data.ThemeMode

@Composable
fun SaganakTheme(settings: Settings, content: @Composable () -> Unit) {
    val dark = useDarkTheme(settings.themeMode, isSystemInDarkTheme())
    val amoled = settings.themeMode == ThemeMode.AMOLED
    val context = LocalContext.current
    val scheme = remember(settings.themeMode, settings.dynamicColor, settings.accent, dark) {
        val base = if (settings.dynamicColor && Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            if (dark) dynamicDarkColorScheme(context) else dynamicLightColorScheme(context)
        } else {
            seedScheme(Accents[settings.accent.coerceIn(0, Accents.lastIndex)], dark)
        }
        if (amoled) base.toAmoled() else base
    }
    val r = settings.cornerRadius
    val shapes = Shapes(
        extraSmall = RoundedCornerShape((r * 0.3f).dp),
        small = RoundedCornerShape((r * 0.5f).dp),
        medium = RoundedCornerShape((r * 0.7f).dp),
        large = RoundedCornerShape(r.dp),
        extraLarge = RoundedCornerShape((r * 1.4f).dp),
    )
    val density = LocalDensity.current
    val scaled = remember(density, settings.uiScale) {
        val f = settings.uiScale.coerceIn(50, 300) / 100f
        Density(density.density * f, density.fontScale)
    }
    CompositionLocalProvider(LocalSettings provides settings, LocalDensity provides scaled) {
        MaterialTheme(colorScheme = scheme, shapes = shapes, content = content)
    }
}
