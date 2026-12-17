package dev.saganak.ui

import dev.saganak.core.DnsMode
import dev.saganak.core.ProxyMode
import org.jetbrains.compose.resources.getString
import kotlinx.coroutines.launch
import androidx.compose.runtime.rememberCoroutineScope
import dev.saganak.data.DownloadQueue
import dev.saganak.resources.*
import dev.saganak.resources.Res
import dev.saganak.resources.saganak_logo
import org.jetbrains.compose.resources.painterResource
import androidx.compose.foundation.Image
import org.jetbrains.compose.resources.pluralStringResource
import org.jetbrains.compose.resources.stringResource
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.ReceiptLong
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.outlined.DarkMode
import androidx.compose.material.icons.outlined.Delete
import androidx.compose.material.icons.outlined.Edit
import androidx.compose.material.icons.outlined.Public
import androidx.compose.material.icons.outlined.Dns
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.FilledTonalButton
import dev.saganak.core.ffi.FfiServerRecord
import androidx.compose.material.icons.outlined.Download
import androidx.compose.material.icons.outlined.Folder
import androidx.compose.material.icons.outlined.Info
import androidx.compose.material.icons.outlined.Notifications
import androidx.compose.material.icons.outlined.Palette
import androidx.compose.material.icons.outlined.RestartAlt
import androidx.compose.material.icons.outlined.Shield
import androidx.compose.material.icons.outlined.Wifi
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Slider
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.produceState
import androidx.compose.ui.platform.LocalUriHandler
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import androidx.compose.material3.RadioButton
import dev.saganak.core.DeleteMode
import dev.saganak.data.ConflictPolicy
import dev.saganak.data.ListDensity
import dev.saganak.data.Settings
import dev.saganak.data.SiteRule
import dev.saganak.data.StorageKind
import dev.saganak.data.ThemeMode
import dev.saganak.data.UserAgentPreset
import dev.saganak.engine.Http
import dev.saganak.ui.theme.Accents
import dev.saganak.ui.theme.LocalSettings
import kotlinx.coroutines.delay

enum class SettingsCategory {
    APPEARANCE,
    DOWNLOADS,
    NETWORK,
    STORAGE,
    NOTIFICATIONS,
    SITE_RULES,
    SERVERS,
    PERMISSIONS,
    LOGS,
    ABOUT,
    ;

    /** [settings] with this category's values reset to defaults; null if there's nothing to reset. */
    fun reset(settings: Settings): Settings? {
        val d = DEFAULTS
        return when (this) {
            APPEARANCE -> settings.copy(
                themeMode = d.themeMode, density = d.density, cornerRadius = d.cornerRadius, uiScale = d.uiScale,
                showSegmentMap = d.showSegmentMap, speedInBits = d.speedInBits,
                dynamicColor = d.dynamicColor, accent = d.accent,
            )
            DOWNLOADS -> settings.copy(
                maxConcurrent = d.maxConcurrent, defaultConnections = d.defaultConnections, autoRetries = d.autoRetries,
                restartNonResumable = d.restartNonResumable, autoResume = d.autoResume, preallocate = d.preallocate, webReadyVideo = d.webReadyVideo, joinWhileDownloading = d.joinWhileDownloading,
                clipboardDetection = d.clipboardDetection, deleteMode = d.deleteMode,
            )
            NETWORK -> settings.copy(
                globalSpeedLimit = d.globalSpeedLimit, avoidMetered = d.avoidMetered, allowedNetworks = d.allowedNetworks, useHttp2 = d.useHttp2, proxyMode = d.proxyMode, proxyUrl = d.proxyUrl, dnsMode = d.dnsMode, receiveLinks = d.receiveLinks,
                userAgents = d.userAgents, defaultUserAgent = d.defaultUserAgent,
            )
            STORAGE -> settings.copy(
                storageKind = d.storageKind, storageDir = d.storageDir, hideDefaultFolder = d.hideDefaultFolder,
                categorySubfolders = d.categorySubfolders, ownFolders = d.ownFolders, conflictPolicy = d.conflictPolicy,
            )
            NOTIFICATIONS -> settings.copy(notifyPerDownload = d.notifyPerDownload)
            LOGS, SITE_RULES, SERVERS, PERMISSIONS, ABOUT -> null
        }
    }

    companion object {
        val DEFAULTS = Settings()
    }
}

private fun SettingsCategory.titleRes() = when (this) {
    SettingsCategory.LOGS -> Res.string.settings_logs
    SettingsCategory.APPEARANCE -> Res.string.settings_appearance
    SettingsCategory.DOWNLOADS -> Res.string.settings_downloads
    SettingsCategory.NETWORK -> Res.string.settings_network
    SettingsCategory.STORAGE -> Res.string.settings_storage
    SettingsCategory.NOTIFICATIONS -> Res.string.settings_notifications
    SettingsCategory.SITE_RULES -> Res.string.settings_site_rules
    SettingsCategory.SERVERS -> Res.string.settings_servers
    SettingsCategory.PERMISSIONS -> Res.string.settings_permissions
    SettingsCategory.ABOUT -> Res.string.settings_about
}

private fun SettingsCategory.summaryRes() = when (this) {
    SettingsCategory.LOGS -> Res.string.settings_summary_logs
    SettingsCategory.APPEARANCE -> Res.string.settings_summary_appearance
    SettingsCategory.DOWNLOADS -> Res.string.settings_summary_downloads
    SettingsCategory.NETWORK -> Res.string.settings_summary_network
    SettingsCategory.STORAGE -> Res.string.settings_summary_storage
    SettingsCategory.NOTIFICATIONS -> Res.string.settings_summary_notifications
    SettingsCategory.SITE_RULES -> Res.string.settings_summary_site_rules
    SettingsCategory.SERVERS -> Res.string.settings_summary_servers
    SettingsCategory.PERMISSIONS -> Res.string.settings_summary_permissions
    SettingsCategory.ABOUT -> Res.string.settings_summary_about
}

private fun SettingsCategory.icon(): ImageVector = when (this) {
    SettingsCategory.LOGS -> Icons.AutoMirrored.Outlined.ReceiptLong
    SettingsCategory.APPEARANCE -> Icons.Outlined.DarkMode
    SettingsCategory.DOWNLOADS -> Icons.Outlined.Download
    SettingsCategory.NETWORK -> Icons.Outlined.Wifi
    SettingsCategory.STORAGE -> Icons.Outlined.Folder
    SettingsCategory.NOTIFICATIONS -> Icons.Outlined.Notifications
    SettingsCategory.SITE_RULES -> Icons.Outlined.Public
    SettingsCategory.SERVERS -> Icons.Outlined.Dns
    SettingsCategory.PERMISSIONS -> Icons.Outlined.Shield
    SettingsCategory.ABOUT -> Icons.Outlined.Info
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SettingsHomeScreen(onBack: () -> Unit, onCategory: (SettingsCategory) -> Unit) {
    val platform = LocalPlatformUi.current
    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text(stringResource(Res.string.settings)) },
                navigationIcon = { IconButton(onClick = onBack) { Icon(Icons.AutoMirrored.Filled.ArrowBack, stringResource(Res.string.action_back)) } },
            )
        },
    ) { padding ->
        LazyColumn(Modifier.fillMaxSize().padding(padding)) {
            items(SettingsCategory.entries.filter { it != SettingsCategory.PERMISSIONS || platform.hasSystemPermissions }) { category ->
                CategoryRow(category.icon(), stringResource(category.titleRes()), stringResource(category.summaryRes())) {
                    onCategory(category)
                }
            }
        }
    }
}

@Composable
private fun CategoryRow(icon: ImageVector, title: String, summary: String, onClick: () -> Unit) {
    Row(
        verticalAlignment = Alignment.CenterVertically,
        modifier = Modifier
            .fillMaxWidth()
            .heightIn(min = 72.dp)
            .clickable(onClick = onClick)
            .padding(horizontal = 24.dp, vertical = 12.dp),
    ) {
        Icon(icon, contentDescription = null, tint = MaterialTheme.colorScheme.primary)
        Column(Modifier.padding(start = 24.dp)) {
            Text(title, style = MaterialTheme.typography.bodyLarge)
            Text(summary, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SettingsCategoryScreen(vm: MainViewModel, category: SettingsCategory, onBack: () -> Unit) {
    val s = LocalSettings.current
    val platform = LocalPlatformUi.current
    var confirmReset by remember { mutableStateOf(false) }
    val title = stringResource(category.titleRes())

    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text(title) },
                navigationIcon = { IconButton(onClick = onBack) { Icon(Icons.AutoMirrored.Filled.ArrowBack, stringResource(Res.string.action_back)) } },
            )
        },
    ) { padding ->
        Column(
            Modifier.padding(padding).fillMaxSize().verticalScroll(rememberScrollState()).padding(horizontal = 24.dp, vertical = 8.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            when (category) {
                SettingsCategory.LOGS -> Unit
                SettingsCategory.APPEARANCE -> {
                    AppearanceSection(s, vm::updateSettings)
                    ColorsSection(s, vm::updateSettings)
                }
                SettingsCategory.DOWNLOADS -> DownloadsSection(s, vm::updateSettings)
                SettingsCategory.NETWORK -> NetworkSection(s, vm::updateSettings)
                SettingsCategory.SERVERS -> ServerLimitsSection(vm)
                SettingsCategory.STORAGE -> StorageSection(vm, s)
                SettingsCategory.NOTIFICATIONS -> NotificationsSection(s, vm::updateSettings)
                SettingsCategory.SITE_RULES -> SiteRulesSection(s, vm::updateSettings)
                SettingsCategory.PERMISSIONS -> PermissionsSection()
                SettingsCategory.ABOUT -> AboutSection(vm, s)
            }
            if (category.reset(s) != null) {
                OutlinedButton(onClick = { confirmReset = true }, modifier = Modifier.fillMaxWidth().padding(vertical = 16.dp)) {
                    Icon(Icons.Outlined.RestartAlt, contentDescription = null, modifier = Modifier.padding(end = 8.dp))
                    Text(stringResource(Res.string.settings_reset_category))
                }
            }
        }
    }

    if (confirmReset) {
        AlertDialog(
            onDismissRequest = { confirmReset = false },
            text = { Text(stringResource(Res.string.settings_reset_category_confirm, title)) },
            confirmButton = {
                TextButton(onClick = {
                    confirmReset = false
                    vm.updateSettings { category.reset(it) ?: it }
                    if (category == SettingsCategory.APPEARANCE && platform.languageSelectable) platform.setLanguage("")
                }) { Text(stringResource(Res.string.settings_reset_category)) }
            },
            dismissButton = { TextButton(onClick = { confirmReset = false }) { Text(stringResource(Res.string.action_cancel)) } },
        )
    }
}

private typealias Update = ((Settings) -> Settings) -> Unit

@Composable
private fun AppearanceSection(s: Settings, update: Update) {
    Label(stringResource(Res.string.settings_theme))
    Segmented(
        options = ThemeMode.entries,
        selected = s.themeMode,
        label = {
            stringResource(
                when (it) {
                    ThemeMode.SYSTEM -> Res.string.theme_system
                    ThemeMode.LIGHT -> Res.string.theme_light
                    ThemeMode.DARK -> Res.string.theme_dark
                    ThemeMode.AMOLED -> Res.string.theme_amoled
                }
            )
        },
        onSelect = { m -> update { it.copy(themeMode = m) } },
    )
    if (LocalPlatformUi.current.languageSelectable) LanguagePicker()
    Label(stringResource(Res.string.settings_density))
    Segmented(
        options = ListDensity.entries,
        selected = s.density,
        label = { stringResource(if (it == ListDensity.COMFORTABLE) Res.string.density_comfortable else Res.string.density_compact) },
        onSelect = { d -> update { it.copy(density = d) } },
    )
    Label(stringResource(Res.string.settings_ui_scale))
    Segmented(
        options = listOf(80, 90, 100, 110, 125, 150),
        selected = s.uiScale,
        label = { "$it%" },
        onSelect = { v -> update { it.copy(uiScale = v) } },
    )
    SliderRow(stringResource(Res.string.settings_corner), s.cornerRadius, 0..32, suffix = " dp") { v -> update { it.copy(cornerRadius = v) } }
    ToggleRow(stringResource(Res.string.settings_segment_map), s.showSegmentMap, stringResource(Res.string.settings_segment_map_desc)) { v ->
        update { it.copy(showSegmentMap = v) }
    }
    ToggleRow(stringResource(Res.string.settings_bits), s.speedInBits, stringResource(Res.string.settings_bits_desc)) { v ->
        update { it.copy(speedInBits = v) }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ColorsSection(s: Settings, update: Update) {
    val dynamicAvailable = LocalPlatformUi.current.dynamicColorAvailable
    if (dynamicAvailable) {
        ToggleRow(stringResource(Res.string.settings_dynamic), s.dynamicColor, stringResource(Res.string.settings_dynamic_desc)) { v ->
            update { it.copy(dynamicColor = v) }
        }
    }
    val enabled = !(s.dynamicColor && dynamicAvailable)
    Label(stringResource(Res.string.settings_accent))
    FlowRow(horizontalArrangement = Arrangement.spacedBy(10.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        Accents.forEachIndexed { i, color ->
            Box(
                Modifier.size(40.dp).clip(CircleShape)
                    .background(if (enabled) color else color.copy(alpha = 0.3f))
                    .border(if (s.accent == i) 3.dp else 0.dp, MaterialTheme.colorScheme.onSurface, CircleShape)
                    .clickable(enabled = enabled) { update { it.copy(accent = i) } },
                contentAlignment = Alignment.Center,
            ) {
                if (s.accent == i && enabled) Icon(Icons.Default.Check, null, tint = Color.White)
            }
        }
    }
    if (!enabled) {
        Text(stringResource(Res.string.settings_accent_dynamic_note), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

@Composable
private fun DownloadsSection(s: Settings, update: Update) {
    SliderRow(stringResource(Res.string.settings_max_concurrent), s.maxConcurrent, 1..10) { v -> update { it.copy(maxConcurrent = v) } }
    QueuesBlock(s, update)
    SliderRow(stringResource(Res.string.settings_default_connections), s.defaultConnections, 1..32) { v -> update { it.copy(defaultConnections = v) } }
    SliderRow(stringResource(Res.string.settings_retries), s.autoRetries, 0..20) { v -> update { it.copy(autoRetries = v) } }
    ToggleRow(stringResource(Res.string.settings_restart_nonresumable), s.restartNonResumable, stringResource(Res.string.settings_restart_nonresumable_desc)) { v ->
        update { it.copy(restartNonResumable = v) }
    }
    ToggleRow(stringResource(Res.string.settings_auto_resume), s.autoResume, stringResource(Res.string.settings_auto_resume_desc)) { v ->
        update { it.copy(autoResume = v) }
    }
    ToggleRow(stringResource(Res.string.settings_preallocate), s.preallocate, stringResource(Res.string.settings_preallocate_desc)) { v ->
        update { it.copy(preallocate = v) }
    }
    ToggleRow(stringResource(Res.string.settings_join_early), s.joinWhileDownloading, stringResource(Res.string.settings_join_early_desc)) { v ->
        update { it.copy(joinWhileDownloading = v) }
    }
    ToggleRow(stringResource(Res.string.settings_web_ready), s.webReadyVideo, stringResource(Res.string.settings_web_ready_desc)) { v ->
        update { it.copy(webReadyVideo = v) }
    }
    ToggleRow(stringResource(Res.string.settings_clipboard), s.clipboardDetection, stringResource(Res.string.settings_clipboard_desc)) { v ->
        update { it.copy(clipboardDetection = v) }
    }
    Column {
        Label(stringResource(Res.string.settings_delete_default))
        Text(
            stringResource(Res.string.settings_delete_default_desc),
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        for (m in DeleteMode.entries) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                modifier = Modifier.fillMaxWidth().clip(MaterialTheme.shapes.small)
                    .clickable { update { it.copy(deleteMode = m) } }.padding(vertical = 4.dp),
            ) {
                RadioButton(selected = s.deleteMode == m, onClick = null, modifier = Modifier.padding(horizontal = 12.dp))
                Column {
                    Text(stringResource(deleteModeTitle(m)), style = MaterialTheme.typography.bodyLarge)
                    Text(
                        stringResource(deleteModeDesc(m)),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
        }
    }
}

@Composable
private fun ServerLimitsSection(vm: MainViewModel) {
    var servers by remember { mutableStateOf(vm.serverRecords()) }
    val colors = MaterialTheme.colorScheme
    Text(stringResource(Res.string.settings_servers_desc), style = MaterialTheme.typography.bodySmall, color = colors.onSurfaceVariant)
    if (servers.isEmpty()) {
        Column(Modifier.fillMaxWidth().padding(vertical = 32.dp), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Icon(Icons.Outlined.Dns, null, Modifier.size(40.dp), tint = colors.onSurfaceVariant)
            Text(stringResource(Res.string.settings_servers_empty), style = MaterialTheme.typography.titleSmall)
            Text(stringResource(Res.string.settings_servers_empty_desc), style = MaterialTheme.typography.bodySmall, color = colors.onSurfaceVariant)
        }
        return
    }
    Row(verticalAlignment = Alignment.CenterVertically) {
        Text(pluralStringResource(Res.plurals.settings_servers_count, servers.size, servers.size), Modifier.weight(1f), style = MaterialTheme.typography.labelLarge, color = colors.onSurfaceVariant)
        FilledTonalButton(onClick = {
            vm.forgetServer(null)
            servers = vm.serverRecords()
        }) { Text(stringResource(Res.string.settings_servers_forget_all)) }
    }
    servers.forEach { r ->
        ServerCard(r) {
            vm.forgetServer(r.host)
            servers = vm.serverRecords()
        }
    }
}

@Composable
private fun ServerCard(r: FfiServerRecord, onForget: () -> Unit) {
    val colors = MaterialTheme.colorScheme
    val time = remember { java.text.SimpleDateFormat("HH:mm", java.util.Locale.getDefault()) }
    val banned = r.bannedUntil > 0
    val limited = banned || r.intervalMs.toLong() > 0
    val (container, content) = when {
        banned -> colors.errorContainer to colors.onErrorContainer
        limited -> colors.tertiaryContainer to colors.onTertiaryContainer
        else -> colors.secondaryContainer to colors.onSecondaryContainer
    }
    Card(colors = CardDefaults.cardColors(containerColor = colors.surfaceContainerLow)) {
        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                Box(Modifier.size(40.dp).clip(CircleShape).background(container), contentAlignment = Alignment.Center) {
                    Icon(Icons.Outlined.Dns, null, tint = content)
                }
                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    Text(r.host, style = MaterialTheme.typography.titleSmall, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    Text(
                        when {
                            banned -> stringResource(Res.string.settings_servers_banned, time.format(java.util.Date(r.bannedUntil)))
                            limited -> stringResource(Res.string.settings_servers_slowed)
                            else -> stringResource(Res.string.settings_servers_connection_only)
                        },
                        Modifier.clip(CircleShape).background(if (limited) container else colors.surfaceContainerHighest).padding(horizontal = 8.dp, vertical = 2.dp),
                        style = MaterialTheme.typography.labelSmall,
                        color = if (limited) content else colors.onSurfaceVariant,
                    )
                }
                IconButton(onClick = onForget) { Icon(Icons.Outlined.Delete, stringResource(Res.string.settings_servers_forget)) }
            }
            Row(Modifier.padding(start = 52.dp), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                val ms = r.intervalMs.toLong()
                ServerFact(
                    stringResource(Res.string.settings_servers_connections_label),
                    if (r.connections.toInt() > 0) stringResource(Res.string.settings_servers_at_most, r.connections.toInt()) else stringResource(Res.string.settings_servers_no_limit),
                    Modifier.weight(1f),
                )
                ServerFact(
                    stringResource(Res.string.settings_servers_pace_label),
                    when {
                        ms <= 0 -> stringResource(Res.string.settings_servers_no_wait)
                        ms < 1000 -> "$ms ms"
                        else -> durationText(ms / 1000)
                    },
                    Modifier.weight(1f),
                )
                ServerFact(
                    stringResource(Res.string.settings_servers_files_label),
                    stringResource(if (r.bounded) Res.string.settings_servers_parts else Res.string.settings_servers_whole),
                    Modifier.weight(1f),
                )
            }
        }
    }
}

@Composable
private fun ServerFact(label: String, value: String, modifier: Modifier) {
    Column(modifier) {
        Text(label, style = MaterialTheme.typography.labelSmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        Text(value, style = MaterialTheme.typography.bodyMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
}

@Composable
private fun NetworkSection(s: Settings, update: Update) {
    var limit by remember(s.globalSpeedLimit == 0L) { mutableStateOf(if (s.globalSpeedLimit > 0) (s.globalSpeedLimit / 1024).toString() else "") }
    OutlinedTextField(
        value = limit,
        onValueChange = { v ->
            limit = v.filter { it.isDigit() }.take(8)
            update { it.copy(globalSpeedLimit = (limit.toLongOrNull() ?: 0) * 1024) }
        },
        label = { Text(stringResource(Res.string.settings_global_limit)) },
        supportingText = { Text(stringResource(Res.string.add_speed_limit_hint)) },
        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
        singleLine = true,
        modifier = Modifier.fillMaxWidth(),
    )
    ToggleRow(stringResource(Res.string.settings_avoid_metered), s.avoidMetered, stringResource(Res.string.settings_avoid_metered_desc)) { v ->
        update { it.copy(avoidMetered = v) }
    }
    Column {
        Text(stringResource(Res.string.settings_networks), style = MaterialTheme.typography.bodyLarge)
        Text(stringResource(Res.string.settings_networks_desc), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        NetTypeChecks(s.allowedNetworks) { types -> update { it.copy(allowedNetworks = types) } }
    }
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Label(stringResource(Res.string.settings_proxy))
        val modes = listOf(ProxyMode.SYSTEM, ProxyMode.DIRECT, ProxyMode.MANUAL)
        Segmented(modes, if (s.proxyMode in modes) s.proxyMode else ProxyMode.SYSTEM, {
            stringResource(
                when (it) {
                    ProxyMode.DIRECT -> Res.string.settings_proxy_none
                    ProxyMode.MANUAL -> Res.string.settings_proxy_manual
                    else -> Res.string.settings_proxy_system
                },
            )
        }) { m -> update { it.copy(proxyMode = m) } }
        if (s.proxyMode == ProxyMode.MANUAL) {
            var proxy by remember { mutableStateOf(s.proxyUrl) }
            OutlinedTextField(
                value = proxy,
                onValueChange = { v ->
                    proxy = v
                    update { it.copy(proxyUrl = v.trim()) }
                },
                label = { Text(stringResource(Res.string.settings_proxy_address)) },
                supportingText = { Text(stringResource(Res.string.settings_proxy_address_hint)) },
                singleLine = true,
                modifier = Modifier.fillMaxWidth(),
            )
        }
    }
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Label(stringResource(Res.string.settings_dns))
        Text(stringResource(Res.string.settings_dns_desc), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        Segmented(DnsMode.entries, s.dnsMode, {
            stringResource(
                when (it) {
                    DnsMode.FALLBACK -> Res.string.settings_dns_fallback
                    DnsMode.DOH -> Res.string.settings_dns_doh
                    DnsMode.SYSTEM -> Res.string.settings_dns_system
                },
            )
        }) { m -> update { it.copy(dnsMode = m) } }
    }
    ToggleRow(stringResource(Res.string.settings_http2), s.useHttp2, stringResource(Res.string.settings_http2_desc)) { v ->
        update { it.copy(useHttp2 = v) }
    }
    LinkReceiverRows(s, update)
    UserAgentRows(s, update)
}

@Composable
private fun UserAgentRows(s: Settings, update: Update) {
    /** Index of the identity being edited; -1 for a new one. */
    var editing by remember { mutableStateOf<Int?>(null) }
    Column {
        Label(stringResource(Res.string.settings_user_agents))
        Text(
            stringResource(Res.string.settings_user_agents_desc),
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        AgentRow(stringResource(Res.string.settings_ua_auto), Http.platformUserAgent, s.defaultUserAgent == null) {
            update { it.copy(defaultUserAgent = null) }
        }
        s.userAgents.forEachIndexed { i, agent ->
            AgentRow(
                agent.name, agent.value, s.defaultUserAgent == agent.name,
                onEdit = { editing = i },
                onDelete = {
                    update {
                        it.copy(
                            userAgents = it.userAgents.filterIndexed { j, _ -> j != i },
                            defaultUserAgent = it.defaultUserAgent.takeIf { name -> name != agent.name },
                        )
                    }
                },
            ) { update { it.copy(defaultUserAgent = agent.name) } }
        }
        TextButton(onClick = { editing = -1 }) {
            Icon(Icons.Default.Add, null, Modifier.padding(end = 8.dp))
            Text(stringResource(Res.string.settings_ua_add))
        }
    }
    editing?.let { i ->
        val current = s.userAgents.getOrNull(i)
        AgentDialog(current, taken = s.userAgents.filter { it != current }.map { it.name }, onDismiss = { editing = null }) { saved ->
            editing = null
            update {
                val list = it.userAgents.toMutableList()
                if (current != null) list[i] = saved else list += saved
                it.copy(
                    userAgents = list,
                    defaultUserAgent = if (current != null && it.defaultUserAgent == current.name) saved.name else it.defaultUserAgent,
                )
            }
        }
    }
}

@Composable
private fun AgentRow(
    name: String,
    value: String,
    selected: Boolean,
    onEdit: (() -> Unit)? = null,
    onDelete: (() -> Unit)? = null,
    onSelect: () -> Unit,
) {
    Row(
        verticalAlignment = Alignment.CenterVertically,
        modifier = Modifier.fillMaxWidth().clip(MaterialTheme.shapes.small).clickable(onClick = onSelect).padding(vertical = 4.dp),
    ) {
        RadioButton(selected = selected, onClick = null, modifier = Modifier.padding(horizontal = 12.dp))
        Column(Modifier.weight(1f)) {
            Text(name, style = MaterialTheme.typography.bodyLarge)
            Text(
                value, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
                maxLines = 2, overflow = TextOverflow.Ellipsis,
            )
        }
        onEdit?.let { IconButton(onClick = it) { Icon(Icons.Outlined.Edit, stringResource(Res.string.settings_ua_edit)) } }
        onDelete?.let { IconButton(onClick = it) { Icon(Icons.Outlined.Delete, stringResource(Res.string.action_delete)) } }
    }
}

@Composable
private fun AgentDialog(initial: UserAgentPreset?, taken: List<String>, onDismiss: () -> Unit, onSave: (UserAgentPreset) -> Unit) {
    // Identities are stored line by line, so tabs and line breaks aren't accepted.
    fun clean(text: String) = text.replace(Regex("[\\t\\r\\n]+"), " ")
    var name by remember { mutableStateOf(initial?.name.orEmpty()) }
    var value by remember { mutableStateOf(initial?.value.orEmpty()) }
    val nameTaken = name.trim() in taken
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(if (initial == null) Res.string.settings_ua_add else Res.string.settings_ua_edit)) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                OutlinedTextField(
                    name, { name = clean(it) }, label = { Text(stringResource(Res.string.settings_ua_name)) }, singleLine = true,
                    isError = nameTaken,
                    supportingText = if (nameTaken) ({ Text(stringResource(Res.string.settings_ua_name_taken)) }) else null,
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value, { value = clean(it) }, label = { Text("User-Agent") }, minLines = 2, maxLines = 4,
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        },
        confirmButton = {
            TextButton(
                enabled = name.isNotBlank() && value.isNotBlank() && !nameTaken,
                onClick = { onSave(UserAgentPreset(name.trim(), value.trim())) },
            ) { Text(stringResource(Res.string.action_ok)) }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text(stringResource(Res.string.action_cancel)) } },
    )
}

@Composable
private fun LinkReceiverRows(s: Settings, update: Update) {
    val platform = LocalPlatformUi.current
    if (!platform.linkReceiverSupported) return
    ToggleRow(stringResource(Res.string.settings_receive_links), s.receiveLinks, stringResource(Res.string.settings_receive_links_desc)) { v ->
        update { it.copy(receiveLinks = v) }
    }
    if (!s.receiveLinks) return
    var code by remember { mutableStateOf(platform.linkReceiverCode()) }
    var address by remember { mutableStateOf(platform.linkReceiverAddress()) }
    // The address updates when the service starts and when the network changes.
    LaunchedEffect(Unit) {
        while (true) {
            address = platform.linkReceiverAddress()
            delay(2_000)
        }
    }
    NavRow(
        stringResource(Res.string.link_pairing),
        address?.let { stringResource(Res.string.link_pairing_value, it, code) } ?: stringResource(Res.string.link_pairing_no_network, code),
    ) {
        platform.copy(listOfNotNull(address, code).joinToString(" "))
    }
    NavRow(stringResource(Res.string.link_code_renew), stringResource(Res.string.link_code_renew_desc)) {
        code = platform.renewLinkReceiverCode()
    }
}

@Composable
private fun StorageSection(vm: MainViewModel, s: Settings) {
    val platform = LocalPlatformUi.current
    var chooseLocation by remember { mutableStateOf(false) }
    NavRow(
        stringResource(Res.string.settings_location),
        platform.describeLocation(s.storageKind, platform.resolveDirRef(s.storageKind, s.storageDir, s.hideDefaultFolder)),
    ) { chooseLocation = true }
    ToggleRow(stringResource(Res.string.settings_hide_default), s.hideDefaultFolder, stringResource(Res.string.settings_hide_default_desc)) { v ->
        vm.updateSettings { it.copy(hideDefaultFolder = v) }
    }
    ToggleRow(stringResource(Res.string.settings_category_dirs), s.categorySubfolders, stringResource(Res.string.settings_category_dirs_desc)) { v ->
        vm.updateSettings { it.copy(categorySubfolders = v) }
    }
    ToggleRow(stringResource(Res.string.settings_own_dirs), s.ownFolders, stringResource(Res.string.settings_own_dirs_desc)) { v ->
        vm.updateSettings { it.copy(ownFolders = v) }
    }
    val scope = rememberCoroutineScope()
    val (saveBackup, openBackup) = platform.rememberBackupFiles(
        text = { vm.exportBackup() },
        onSaved = { ok -> scope.launch { platform.toast(getString(if (ok) Res.string.backup_saved else Res.string.backup_failed)) } },
        onRead = { text ->
            scope.launch {
                vm.importBackup(text)
                    .onSuccess { n -> platform.toast(getString(Res.string.backup_restored, n)) }
                    .onFailure { e -> platform.toast(e.message ?: getString(Res.string.backup_failed)) }
            }
        },
    )
    Label(stringResource(Res.string.backup_title))
    Text(stringResource(Res.string.backup_desc), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        OutlinedButton(onClick = saveBackup) { Text(stringResource(Res.string.backup_export)) }
        OutlinedButton(onClick = openBackup) { Text(stringResource(Res.string.backup_import)) }
    }
    Label(stringResource(Res.string.settings_conflict))
    Segmented(
        options = ConflictPolicy.entries,
        selected = s.conflictPolicy,
        label = { stringResource(if (it == ConflictPolicy.RENAME) Res.string.conflict_rename else Res.string.conflict_overwrite) },
        onSelect = { p -> vm.updateSettings { it.copy(conflictPolicy = p) } },
    )
    if (chooseLocation) {
        platform.LocationChooser(
            hideDefault = s.hideDefaultFolder,
            onChosen = { kind, ref ->
                vm.updateSettings { it.copy(storageKind = kind, storageDir = if (kind == StorageKind.PATH || kind == StorageKind.SAF) ref else null) }
                chooseLocation = false
            },
            onDismiss = { chooseLocation = false },
        )
    }
}

@Composable
private fun NotificationsSection(s: Settings, update: Update) {
    val tick = rememberResumeTick()
    ToggleRow(stringResource(Res.string.settings_notify_each), s.notifyPerDownload, stringResource(Res.string.settings_notify_each_desc)) { v ->
        update { it.copy(notifyPerDownload = v) }
    }
    LocalPlatformUi.current.notificationPermission(tick)?.let { PermissionRow(it) }
}

@Composable
private fun QueuesBlock(s: Settings, update: Update) {
    var name by remember { mutableStateOf("") }
    Text(stringResource(Res.string.queues_title), style = MaterialTheme.typography.titleSmall)
    Text(stringResource(Res.string.queues_desc), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
    s.queues.forEachIndexed { i, q ->
        fun change(f: (DownloadQueue) -> DownloadQueue) = update { st -> st.copy(queues = st.queues.mapIndexed { j, x -> if (j == i) f(x) else x }) }
        Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.fillMaxWidth()) {
            Text(q.name, Modifier.weight(1f), style = MaterialTheme.typography.bodyLarge)
            TextButton(onClick = { change { it.copy(maxConcurrent = (it.maxConcurrent - 1).coerceAtLeast(1)) } }) { Text("−") }
            Text(stringResource(Res.string.queue_at_a_time, q.maxConcurrent), style = MaterialTheme.typography.bodyMedium)
            TextButton(onClick = { change { it.copy(maxConcurrent = (it.maxConcurrent + 1).coerceAtMost(10)) } }) { Text("+") }
            Switch(!q.paused, { on -> change { it.copy(paused = !on) } })
            IconButton(onClick = { update { st -> st.copy(queues = st.queues.filterIndexed { j, _ -> j != i }) } }) {
                Icon(Icons.Outlined.Delete, stringResource(Res.string.action_delete))
            }
        }
    }
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        OutlinedTextField(name, { name = it }, label = { Text(stringResource(Res.string.queue_new_name)) }, singleLine = true, modifier = Modifier.weight(1f))
        TextButton(onClick = {
            val n = name.trim()
            if (n.isNotEmpty() && s.queues.none { it.name == n }) update { it.copy(queues = it.queues + DownloadQueue(n)) }
            name = ""
        }) { Text(stringResource(Res.string.queue_add)) }
    }
}

@Composable
private fun SiteRulesSection(s: Settings, update: Update) {
    /** Index of the rule being edited; -1 for a new one. */
    var editing by remember { mutableStateOf<Int?>(null) }
    Text(
        stringResource(Res.string.site_rules_desc),
        style = MaterialTheme.typography.bodySmall,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
    )
    if (s.siteRules.isEmpty()) {
        Text(stringResource(Res.string.site_rules_empty), color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
    s.siteRules.forEachIndexed { i, rule ->
        Row(
            verticalAlignment = Alignment.CenterVertically,
            modifier = Modifier.fillMaxWidth().clip(MaterialTheme.shapes.small).clickable { editing = i }.padding(vertical = 6.dp),
        ) {
            Icon(
                Icons.Outlined.Public, null, Modifier.padding(horizontal = 12.dp),
                tint = if (rule.enabled) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Column(Modifier.weight(1f)) {
                Text(rule.site, style = MaterialTheme.typography.bodyLarge)
                Text(ruleSummary(rule), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
            Switch(rule.enabled, { on -> update { it.copy(siteRules = it.siteRules.mapIndexed { j, r -> if (j == i) r.copy(enabled = on) else r }) } })
            IconButton(onClick = { update { it.copy(siteRules = it.siteRules.filterIndexed { j, _ -> j != i }) } }) {
                Icon(Icons.Outlined.Delete, stringResource(Res.string.action_delete))
            }
        }
    }
    TextButton(onClick = { editing = -1 }) {
        Icon(Icons.Default.Add, null, Modifier.padding(end = 8.dp))
        Text(stringResource(Res.string.site_rule_add))
    }
    editing?.let { i ->
        val current = s.siteRules.getOrNull(i)
        SiteRuleDialog(current, taken = s.siteRules.filter { it != current }.map { it.site }, onDismiss = { editing = null }) { saved ->
            editing = null
            update {
                val list = it.siteRules.toMutableList()
                if (current != null && i < list.size) list[i] = saved.copy(enabled = current.enabled) else list += saved
                it.copy(siteRules = list)
            }
        }
    }
}

@Composable
private fun ruleSummary(rule: SiteRule): String {
    val parts = buildList {
        rule.connections?.let { add(pluralStringResource(Res.plurals.site_rule_connections, it, it)) }
        rule.speedLimit?.let { add(speedText(it)) }
        if (rule.userAgent != null) add("User-Agent")
        if (rule.referer != null) add("Referer")
        if (rule.folderRef != null) add(LocalPlatformUi.current.describeLocation(rule.folderKind ?: StorageKind.PATH, rule.folderRef))
        if (rule.browserTls) add(stringResource(Res.string.site_rule_browser_short))
    }
    return if (parts.isEmpty()) stringResource(Res.string.site_rule_nothing) else parts.joinToString(" · ")
}

@Composable
private fun SiteRuleDialog(initial: SiteRule?, taken: List<String>, onDismiss: () -> Unit, onSave: (SiteRule) -> Unit) {
    val platform = LocalPlatformUi.current
    var site by remember { mutableStateOf(initial?.site.orEmpty()) }
    var connections by remember { mutableStateOf(initial?.connections?.toString().orEmpty()) }
    var speed by remember { mutableStateOf(initial?.speedLimit?.let { (it / 1024).toString() }.orEmpty()) }
    var agent by remember { mutableStateOf(initial?.userAgent.orEmpty()) }
    var referer by remember { mutableStateOf(initial?.referer.orEmpty()) }
    var folder by remember { mutableStateOf(initial?.folderKind?.let { k -> initial.folderRef?.let { k to it } }) }
    var browser by remember { mutableStateOf(initial?.browserTls ?: false) }
    var choosing by remember { mutableStateOf(false) }
    val normalized = SiteRule.normalize(site)
    val siteTaken = normalized in taken
    fun digits(t: String) = t.filter(Char::isDigit).take(8)
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(if (initial == null) Res.string.site_rule_add else Res.string.site_rule_edit)) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedTextField(
                    site, { site = it.trim() }, label = { Text(stringResource(Res.string.site_rule_site)) }, singleLine = true,
                    placeholder = { Text("example.com") },
                    isError = siteTaken,
                    supportingText = { Text(stringResource(if (siteTaken) Res.string.site_rule_taken else Res.string.site_rule_subdomains)) },
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    connections, { connections = digits(it) }, label = { Text(stringResource(Res.string.site_rule_connections_label)) }, singleLine = true,
                    supportingText = { Text(stringResource(Res.string.site_rule_empty_default)) }, modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    speed, { speed = digits(it) }, label = { Text(stringResource(Res.string.site_rule_speed)) }, singleLine = true,
                    supportingText = { Text(stringResource(Res.string.site_rule_empty_unlimited)) }, modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    agent, { agent = it.replace(Regex("[\\t\\r\\n]+"), " ") }, label = { Text("User-Agent") }, maxLines = 3,
                    supportingText = { Text(stringResource(Res.string.site_rule_empty_default)) }, modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    referer, { referer = it.trim() }, label = { Text("Referer") }, singleLine = true,
                    supportingText = { Text(stringResource(Res.string.site_rule_referer_hint)) }, modifier = Modifier.fillMaxWidth(),
                )
                NavRow(
                    stringResource(Res.string.site_rule_folder),
                    folder?.let { (k, r) -> platform.describeLocation(k, r) } ?: stringResource(Res.string.site_rule_default_folder),
                ) { choosing = true }
                if (folder != null) {
                    TextButton(onClick = { folder = null }) { Text(stringResource(Res.string.site_rule_use_default_folder)) }
                }
                ToggleRow(stringResource(Res.string.site_rule_browser), browser, stringResource(Res.string.site_rule_browser_desc)) { browser = it }
            }
        },
        confirmButton = {
            TextButton(
                enabled = normalized.isNotEmpty() && !siteTaken,
                onClick = {
                    onSave(
                        SiteRule(
                            site = normalized,
                            connections = connections.toIntOrNull()?.takeIf { it > 0 }?.coerceAtMost(32),
                            speedLimit = speed.toLongOrNull()?.takeIf { it > 0 }?.let { it * 1024 },
                            userAgent = agent.trim().ifEmpty { null },
                            referer = referer.ifEmpty { null },
                            folderKind = folder?.first,
                            folderRef = folder?.second,
                            browserTls = browser,
                        ),
                    )
                },
            ) { Text(stringResource(Res.string.action_ok)) }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text(stringResource(Res.string.action_cancel)) } },
    )
    if (choosing) {
        platform.LocationChooser(
            hideDefault = false,
            onChosen = { kind, ref ->
                folder = if ((kind == StorageKind.PATH || kind == StorageKind.SAF) && ref != null) kind to ref else null
                choosing = false
            },
            onDismiss = { choosing = false },
        )
    }
}

@Composable
private fun PermissionsSection() {
    val tick = rememberResumeTick()
    LocalPlatformUi.current.systemPermissions(tick).forEach { PermissionRow(it) }
}

@Composable
private fun AboutSection(vm: MainViewModel, s: Settings) {
    val platform = LocalPlatformUi.current
    val scope = rememberCoroutineScope()
    var updateStatus by remember { mutableStateOf<String?>(null) }
    val uri = LocalUriHandler.current
    var libraries by remember { mutableStateOf(false) }
    Row(Modifier.fillMaxWidth().padding(vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
        Image(painterResource(Res.drawable.saganak_logo), null, Modifier.size(56.dp))
        Column(Modifier.padding(start = 16.dp)) {
            Text(stringResource(Res.string.app_name), style = MaterialTheme.typography.titleLarge)
            Text(
                stringResource(Res.string.settings_version, platform.appVersion),
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
    ToggleRow(stringResource(Res.string.update_check_at_start), s.checkUpdates, updateStatus ?: stringResource(Res.string.update_check_desc)) { v ->
        vm.updateSettings { it.copy(checkUpdates = v) }
    }
    TextButton(onClick = {
        scope.launch {
            updateStatus = vm.checkUpdate(platform.appVersion).fold(
                onSuccess = { r -> if (r == null) getString(Res.string.update_none, platform.appVersion) else getString(Res.string.update_available, r.version) },
                onFailure = { e -> getString(Res.string.update_failed, e.message ?: "") },
            )
        }
    }) { Text(stringResource(Res.string.update_check_now)) }
    NavRow(stringResource(Res.string.about_source), stringResource(Res.string.about_source_desc)) { uri.openUri(REPOSITORY) }
    NavRow(stringResource(Res.string.about_issues), stringResource(Res.string.about_issues_desc)) { uri.openUri("$REPOSITORY/issues") }
    NavRow(stringResource(Res.string.about_license), stringResource(Res.string.about_license_desc)) {
        uri.openUri("https://creativecommons.org/licenses/by-nc-sa/4.0/")
    }
    NavRow(stringResource(Res.string.about_libraries), stringResource(Res.string.about_libraries_desc)) { libraries = true }
    if (libraries) LibrariesDialog(onOpen = uri::openUri, onDismiss = { libraries = false })
    var linkOk by remember { mutableStateOf(platform.browserLinkOk()) }
    linkOk?.let { ok ->
        val repaired = stringResource(Res.string.browser_link_repaired)
        val failed = stringResource(Res.string.browser_link_failed)
        NavRow(
            stringResource(Res.string.browser_link_repair),
            stringResource(if (ok) Res.string.browser_link_ok else Res.string.browser_link_broken),
        ) {
            platform.toast(if (platform.repairBrowserLink()) repaired else failed)
            linkOk = platform.browserLinkOk()
        }
    }
}

private const val REPOSITORY = "https://github.com/bilektugrul/Saganak"

private data class Library(val name: String, val version: String, val license: String, val url: String)

@Composable
private fun LibrariesDialog(onOpen: (String) -> Unit, onDismiss: () -> Unit) {
    val list by produceState(emptyList<Library>()) {
        value = runCatching {
            Json.parseToJsonElement(Res.readBytes("files/third-party.json").decodeToString()).jsonArray.map { e ->
                val o = e.jsonObject
                fun f(key: String) = o[key]?.jsonPrimitive?.content.orEmpty()
                Library(f("name"), f("version"), f("license"), f("url"))
            }
        }.getOrDefault(emptyList())
    }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(Res.string.about_libraries)) },
        text = {
            LazyColumn {
                items(list, key = { it.name + it.version }) { l ->
                    NavRow(listOf(l.name, l.version).filter { it.isNotEmpty() }.joinToString(" "), l.license) { onOpen(l.url) }
                }
            }
        },
        confirmButton = { TextButton(onClick = onDismiss) { Text(stringResource(Res.string.about_close)) } },
    )
}

/** Refresh permission states after returning from system settings. */
@Composable
private fun rememberResumeTick(): Int {
    var tick by remember { mutableIntStateOf(0) }
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    LaunchedEffect(lifecycle) { lifecycle.repeatOnLifecycle(Lifecycle.State.RESUMED) { tick++ } }
    return tick
}

@Composable
private fun PermissionRow(p: PermissionInfo) {
    NavRow(
        stringResource(p.title),
        stringResource(p.description) + " · " + stringResource(if (p.granted) Res.string.perm_granted else Res.string.perm_denied),
        enabled = !p.granted,
        onClick = p.request,
    )
}

@Composable
private fun LanguagePicker() {
    val platform = LocalPlatformUi.current
    var current by remember { mutableStateOf(platform.currentLanguage()) }
    Label(stringResource(Res.string.settings_language))
    Segmented(
        options = listOf("", "tr", "en"),
        selected = current,
        label = {
            when (it) {
                "tr" -> "Türkçe"
                "en" -> "English"
                else -> stringResource(Res.string.theme_system)
            }
        },
        onSelect = { tag ->
            current = tag
            platform.setLanguage(tag)
        },
    )
}

@Composable
private fun Label(text: String) {
    Text(text, style = MaterialTheme.typography.bodyLarge)
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun <T> Segmented(options: List<T>, selected: T, label: @Composable (T) -> String, onSelect: (T) -> Unit) {
    SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth()) {
        options.forEachIndexed { i, option ->
            SegmentedButton(
                selected = option == selected,
                onClick = { onSelect(option) },
                shape = SegmentedButtonDefaults.itemShape(i, options.size),
                label = { Text(label(option), maxLines = 1, style = MaterialTheme.typography.labelMedium) },
            )
        }
    }
}

@Composable
private fun SliderRow(title: String, value: Int, range: IntRange, suffix: String = "", onChange: (Int) -> Unit) {
    var local by remember(value) { mutableFloatStateOf(value.toFloat()) }
    Column {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(title, Modifier.weight(1f), style = MaterialTheme.typography.bodyLarge)
            Text("${local.toInt()}$suffix", style = MaterialTheme.typography.titleSmall, color = MaterialTheme.colorScheme.primary)
        }
        Slider(
            value = local,
            onValueChange = { local = it },
            onValueChangeFinished = { onChange(local.toInt()) },
            valueRange = range.first.toFloat()..range.last.toFloat(),
            steps = (range.last - range.first - 1).coerceAtLeast(0),
        )
    }
}

@Composable
private fun NavRow(title: String, subtitle: String, enabled: Boolean = true, onClick: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().clip(MaterialTheme.shapes.small).clickable(enabled = enabled, onClick = onClick).padding(vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Text(title, style = MaterialTheme.typography.bodyLarge)
            Text(subtitle, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        if (enabled) Icon(Icons.AutoMirrored.Filled.KeyboardArrowRight, null)
    }
}
