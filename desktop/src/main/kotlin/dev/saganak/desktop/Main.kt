package dev.saganak.desktop

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.ReceiptLong
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.outlined.Download
import androidx.compose.material.icons.outlined.Insights
import androidx.compose.material.icons.outlined.Settings
import androidx.compose.material3.ExtendedFloatingActionButton
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.NavigationRail
import androidx.compose.material3.NavigationRailItem
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.VerticalDivider
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.unit.DpSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Window
import androidx.compose.ui.window.application
import androidx.compose.ui.window.rememberWindowState

private enum class Section(val label: String, val icon: ImageVector) {
    DOWNLOADS("İndirmeler", Icons.Outlined.Download),
    STATS("İstatistikler", Icons.Outlined.Insights),
    LOGS("Günlükler", Icons.AutoMirrored.Outlined.ReceiptLong),
    SETTINGS("Ayarlar", Icons.Outlined.Settings),
}

fun main() = application {
    val state = rememberWindowState(size = DpSize(1180.dp, 760.dp))
    Window(onCloseRequest = ::exitApplication, state = state, title = "Sağanak") {
        window.minimumSize = java.awt.Dimension(720, 480)
        SaganakTheme {
            App()
        }
    }
}

@Composable
private fun App() {
    var section by remember { mutableStateOf(Section.DOWNLOADS) }
    Surface(Modifier.fillMaxSize(), color = MaterialTheme.colorScheme.background) {
        Row {
            NavigationRail(
                containerColor = MaterialTheme.colorScheme.surfaceContainerLow,
                header = {
                    ExtendedFloatingActionButton(
                        onClick = {},
                        icon = { Icon(Icons.Default.Add, null) },
                        text = { Text("Ekle") },
                        modifier = Modifier.padding(top = 8.dp, bottom = 16.dp),
                    )
                },
            ) {
                Section.entries.forEach { s ->
                    NavigationRailItem(
                        selected = section == s,
                        onClick = { section = s },
                        icon = { Icon(s.icon, null) },
                        label = { Text(s.label) },
                    )
                }
            }
            when (section) {
                Section.DOWNLOADS -> TwoPane()
                else -> Placeholder(section.label)
            }
        }
    }
}

@Composable
private fun TwoPane() {
    Row(Modifier.fillMaxSize()) {
        Column(Modifier.width(420.dp).fillMaxHeight().padding(24.dp)) {
            Text("İndirmeler", style = MaterialTheme.typography.headlineSmall)
            Spacer(Modifier.height(24.dp))
            Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                Text("Henüz indirme yok", color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
        }
        VerticalDivider(color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.5f))
        Placeholder("Ayrıntıları görmek için bir indirme seçin")
    }
}

@Composable
private fun Placeholder(text: String) {
    Column(
        Modifier.fillMaxSize().background(MaterialTheme.colorScheme.surface),
        verticalArrangement = Arrangement.Center,
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Icon(Icons.Outlined.Download, null, Modifier.size(48.dp), tint = MaterialTheme.colorScheme.outline)
        Spacer(Modifier.height(12.dp))
        Text(text, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}
