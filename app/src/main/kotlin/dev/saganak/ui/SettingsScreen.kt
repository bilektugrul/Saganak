package dev.saganak.ui

import dev.saganak.resources.*
import dev.saganak.resources.Res
import org.jetbrains.compose.resources.stringResource
import android.Manifest
import android.annotation.SuppressLint
import android.app.LocaleManager
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.LocaleList
import android.os.PowerManager
import android.provider.Settings as AndroidSettings
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.annotation.RequiresApi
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
import androidx.compose.material.icons.outlined.DarkMode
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
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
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
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.core.content.ContextCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import dev.saganak.BuildConfig
import androidx.compose.material3.RadioButton
import dev.saganak.core.DeleteMode
import dev.saganak.data.ConflictPolicy
import dev.saganak.data.ListDensity
import dev.saganak.data.Settings
import dev.saganak.data.StorageKind
import dev.saganak.data.ThemeMode
import dev.saganak.ui.theme.Accents
import dev.saganak.ui.theme.LocalSettings

enum class SettingsCategory {
    APPEARANCE,
    COLORS,
    DOWNLOADS,
    NETWORK,
    STORAGE,
    NOTIFICATIONS,
    PERMISSIONS,
    LOGS,
    ABOUT,
    ;

    /** Bu kategorinin değerleri varsayılana döndürülmüş [settings]; sıfırlanacak değeri yoksa null. */
    fun reset(settings: Settings): Settings? {
        val d = DEFAULTS
        return when (this) {
            APPEARANCE -> settings.copy(
                themeMode = d.themeMode, density = d.density, cornerRadius = d.cornerRadius,
                showSegmentMap = d.showSegmentMap, speedInBits = d.speedInBits,
            )
            COLORS -> settings.copy(dynamicColor = d.dynamicColor, accent = d.accent)
            DOWNLOADS -> settings.copy(
                maxConcurrent = d.maxConcurrent, defaultConnections = d.defaultConnections, autoRetries = d.autoRetries,
                restartNonResumable = d.restartNonResumable, autoResume = d.autoResume, preallocate = d.preallocate,
                clipboardDetection = d.clipboardDetection, deleteMode = d.deleteMode,
            )
            NETWORK -> settings.copy(globalSpeedLimit = d.globalSpeedLimit, wifiOnly = d.wifiOnly, useHttp2 = d.useHttp2)
            STORAGE -> settings.copy(
                storageKind = d.storageKind, storageDir = d.storageDir, hideDefaultFolder = d.hideDefaultFolder,
                categorySubfolders = d.categorySubfolders, conflictPolicy = d.conflictPolicy,
            )
            NOTIFICATIONS -> settings.copy(notifyPerDownload = d.notifyPerDownload)
            LOGS, PERMISSIONS, ABOUT -> null
        }
    }

    companion object {
        val DEFAULTS = Settings()
    }
}

private fun SettingsCategory.titleRes() = when (this) {
    SettingsCategory.LOGS -> Res.string.settings_logs
    SettingsCategory.APPEARANCE -> Res.string.settings_appearance
    SettingsCategory.COLORS -> Res.string.settings_colors
    SettingsCategory.DOWNLOADS -> Res.string.settings_downloads
    SettingsCategory.NETWORK -> Res.string.settings_network
    SettingsCategory.STORAGE -> Res.string.settings_storage
    SettingsCategory.NOTIFICATIONS -> Res.string.settings_notifications
    SettingsCategory.PERMISSIONS -> Res.string.settings_permissions
    SettingsCategory.ABOUT -> Res.string.settings_about
}

private fun SettingsCategory.summaryRes() = when (this) {
    SettingsCategory.LOGS -> Res.string.settings_summary_logs
    SettingsCategory.APPEARANCE -> Res.string.settings_summary_appearance
    SettingsCategory.COLORS -> Res.string.settings_summary_colors
    SettingsCategory.DOWNLOADS -> Res.string.settings_summary_downloads
    SettingsCategory.NETWORK -> Res.string.settings_summary_network
    SettingsCategory.STORAGE -> Res.string.settings_summary_storage
    SettingsCategory.NOTIFICATIONS -> Res.string.settings_summary_notifications
    SettingsCategory.PERMISSIONS -> Res.string.settings_summary_permissions
    SettingsCategory.ABOUT -> Res.string.settings_summary_about
}

private fun SettingsCategory.icon(): ImageVector = when (this) {
    SettingsCategory.LOGS -> Icons.AutoMirrored.Outlined.ReceiptLong
    SettingsCategory.APPEARANCE -> Icons.Outlined.DarkMode
    SettingsCategory.COLORS -> Icons.Outlined.Palette
    SettingsCategory.DOWNLOADS -> Icons.Outlined.Download
    SettingsCategory.NETWORK -> Icons.Outlined.Wifi
    SettingsCategory.STORAGE -> Icons.Outlined.Folder
    SettingsCategory.NOTIFICATIONS -> Icons.Outlined.Notifications
    SettingsCategory.PERMISSIONS -> Icons.Outlined.Shield
    SettingsCategory.ABOUT -> Icons.Outlined.Info
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SettingsHomeScreen(onBack: () -> Unit, onCategory: (SettingsCategory) -> Unit) {
    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text(stringResource(Res.string.settings)) },
                navigationIcon = { IconButton(onClick = onBack) { Icon(Icons.AutoMirrored.Filled.ArrowBack, stringResource(Res.string.action_back)) } },
            )
        },
    ) { padding ->
        LazyColumn(Modifier.fillMaxSize().padding(padding)) {
            items(SettingsCategory.entries) { category ->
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
    val context = LocalContext.current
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
                SettingsCategory.APPEARANCE -> AppearanceSection(s, vm::updateSettings)
                SettingsCategory.COLORS -> ColorsSection(s, vm::updateSettings)
                SettingsCategory.DOWNLOADS -> DownloadsSection(s, vm::updateSettings)
                SettingsCategory.NETWORK -> NetworkSection(s, vm::updateSettings)
                SettingsCategory.STORAGE -> StorageSection(vm, s)
                SettingsCategory.NOTIFICATIONS -> NotificationsSection(s, vm::updateSettings)
                SettingsCategory.PERMISSIONS -> PermissionsSection(vm)
                SettingsCategory.ABOUT -> AboutSection()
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
                    if (category == SettingsCategory.APPEARANCE && Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                        context.getSystemService(LocaleManager::class.java).applicationLocales = LocaleList.getEmptyLocaleList()
                    }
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
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) LanguagePicker()
    Label(stringResource(Res.string.settings_density))
    Segmented(
        options = ListDensity.entries,
        selected = s.density,
        label = { stringResource(if (it == ListDensity.COMFORTABLE) Res.string.density_comfortable else Res.string.density_compact) },
        onSelect = { d -> update { it.copy(density = d) } },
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
    val dynamicAvailable = Build.VERSION.SDK_INT >= Build.VERSION_CODES.S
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
    ToggleRow(stringResource(Res.string.settings_wifi_only), s.wifiOnly, stringResource(Res.string.settings_wifi_only_desc)) { v ->
        update { it.copy(wifiOnly = v) }
    }
    ToggleRow(stringResource(Res.string.settings_http2), s.useHttp2, stringResource(Res.string.settings_http2_desc)) { v ->
        update { it.copy(useHttp2 = v) }
    }
}

@Composable
private fun StorageSection(vm: MainViewModel, s: Settings) {
    var chooseLocation by remember { mutableStateOf(false) }
    NavRow(
        stringResource(Res.string.settings_location),
        vm.storage.describe(s.storageKind, vm.storage.resolveDirRef(s.storageKind, s.storageDir, s.hideDefaultFolder)),
    ) { chooseLocation = true }
    ToggleRow(stringResource(Res.string.settings_hide_default), s.hideDefaultFolder, stringResource(Res.string.settings_hide_default_desc)) { v ->
        vm.updateSettings { it.copy(hideDefaultFolder = v) }
    }
    ToggleRow(stringResource(Res.string.settings_category_dirs), s.categorySubfolders, stringResource(Res.string.settings_category_dirs_desc)) { v ->
        vm.updateSettings { it.copy(categorySubfolders = v) }
    }
    Label(stringResource(Res.string.settings_conflict))
    Segmented(
        options = ConflictPolicy.entries,
        selected = s.conflictPolicy,
        label = { stringResource(if (it == ConflictPolicy.RENAME) Res.string.conflict_rename else Res.string.conflict_overwrite) },
        onSelect = { p -> vm.updateSettings { it.copy(conflictPolicy = p) } },
    )
    if (chooseLocation) {
        LocationChooser(
            storage = vm.storage,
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
    val context = LocalContext.current
    ToggleRow(stringResource(Res.string.settings_notify_each), s.notifyPerDownload, stringResource(Res.string.settings_notify_each_desc)) { v ->
        update { it.copy(notifyPerDownload = v) }
    }
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
        var granted by remember(tick) {
            mutableStateOf(ContextCompat.checkSelfPermission(context, Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED)
        }
        val launcher = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted = it }
        PermissionRow(stringResource(Res.string.perm_notifications), stringResource(Res.string.perm_notifications_desc), granted) {
            launcher.launch(Manifest.permission.POST_NOTIFICATIONS)
        }
    }
}

@SuppressLint("BatteryLife")
@Composable
private fun PermissionsSection(vm: MainViewModel) {
    val tick = rememberResumeTick()
    val context = LocalContext.current
    val power = context.getSystemService(PowerManager::class.java)
    val batteryOk = remember(tick) { power.isIgnoringBatteryOptimizations(context.packageName) }
    val filesOk = remember(tick) { vm.storage.hasAllFilesAccess() }
    val alarmsOk = remember(tick) { vm.scheduler.canScheduleExact() }

    fun launch(intent: Intent?) {
        intent?.let { runCatching { context.startActivity(it) } }
    }

    PermissionRow(stringResource(Res.string.perm_battery), stringResource(Res.string.perm_battery_desc), batteryOk) {
        launch(Intent(AndroidSettings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS, Uri.parse("package:${context.packageName}")))
    }
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
        PermissionRow(stringResource(Res.string.perm_all_files), stringResource(Res.string.perm_all_files_desc), filesOk) {
            launch(vm.storage.allFilesAccessIntent())
        }
    }
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
        PermissionRow(stringResource(Res.string.perm_alarms), stringResource(Res.string.perm_alarms_desc), alarmsOk) {
            launch(vm.scheduler.exactAlarmSettingsIntent())
        }
    }
}

@Composable
private fun AboutSection() {
    NavRow(stringResource(Res.string.app_name), stringResource(Res.string.settings_version, BuildConfig.VERSION_NAME), enabled = false) {}
}

/** İzin durumları sistem ayarlarından dönünce yenilensin. */
@Composable
private fun rememberResumeTick(): Int {
    var tick by remember { mutableIntStateOf(0) }
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    LaunchedEffect(lifecycle) { lifecycle.repeatOnLifecycle(Lifecycle.State.RESUMED) { tick++ } }
    return tick
}

@Composable
private fun PermissionRow(title: String, desc: String, granted: Boolean, onClick: () -> Unit) {
    NavRow(title, desc + " · " + stringResource(if (granted) Res.string.perm_granted else Res.string.perm_denied), enabled = !granted, onClick = onClick)
}

@RequiresApi(Build.VERSION_CODES.TIRAMISU)
@Composable
private fun LanguagePicker() {
    val context = LocalContext.current
    val lm = context.getSystemService(LocaleManager::class.java)
    var current by remember { mutableStateOf(lm.applicationLocales.toLanguageTags().substringBefore('-')) }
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
            lm.applicationLocales = if (tag.isEmpty()) LocaleList.getEmptyLocaleList() else LocaleList.forLanguageTags(tag)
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
