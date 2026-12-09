package dev.saganak.desktop

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Shapes
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.remember
import androidx.compose.ui.unit.dp
import dev.saganak.data.Settings
import dev.saganak.data.ThemeMode
import dev.saganak.ui.theme.Accents
import dev.saganak.ui.theme.LocalSettings
import dev.saganak.ui.theme.seedScheme
import dev.saganak.ui.theme.toAmoled
import dev.saganak.ui.theme.useDarkTheme

@Composable
fun SaganakTheme(settings: Settings = Settings(), content: @Composable () -> Unit) {
    val dark = useDarkTheme(settings.themeMode, isSystemInDarkTheme())
    val scheme = remember(settings.themeMode, settings.accent, dark) {
        val base = seedScheme(Accents[settings.accent.coerceIn(0, Accents.lastIndex)], dark)
        if (settings.themeMode == ThemeMode.AMOLED) base.toAmoled() else base
    }
    val r = settings.cornerRadius
    val shapes = Shapes(
        extraSmall = RoundedCornerShape((r * 0.3f).dp),
        small = RoundedCornerShape((r * 0.5f).dp),
        medium = RoundedCornerShape((r * 0.7f).dp),
        large = RoundedCornerShape(r.dp),
        extraLarge = RoundedCornerShape((r * 1.4f).dp),
    )
    CompositionLocalProvider(LocalSettings provides settings) {
        MaterialTheme(colorScheme = scheme, shapes = shapes, content = content)
    }
}
