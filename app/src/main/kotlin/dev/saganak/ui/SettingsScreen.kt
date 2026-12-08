package dev.saganak.ui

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
import androidx.annotation.RequiresApi
import androidx.activity.result.contract.ActivityResultContracts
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
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material.icons.filled.Check
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Slider
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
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
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.platform.LocalContext
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.core.content.ContextCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.repeatOnLifecycle
import dev.saganak.BuildConfig
import dev.saganak.R
import dev.saganak.data.ConflictPolicy
import dev.saganak.data.ListDensity
import dev.saganak.data.StorageKind
import dev.saganak.data.ThemeMode
import dev.saganak.ui.theme.Accents
import dev.saganak.ui.theme.LocalSettings

@OptIn(ExperimentalMaterial3Api::class, ExperimentalLayoutApi::class)
@Composable
fun SettingsScreen(vm: MainViewModel, onBack: () -> Unit) {
    val s = LocalSettings.current
    val context = LocalContext.current
    var chooseLocation by remember { mutableStateOf(false) }

    // İzin durumları ayarlardan dönünce yenilensin
    var tick by remember { mutableIntStateOf(0) }
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    LaunchedEffect(lifecycle) { lifecycle.repeatOnLifecycle(Lifecycle.State.RESUMED) { tick++ } }

    val scroll = TopAppBarDefaults.exitUntilCollapsedScrollBehavior()
    Scaffold(
        modifier = Modifier.nestedScroll(scroll.nestedScrollConnection),
        topBar = {
            androidx.compose.material3.LargeTopAppBar(
                title = { Text(stringResource(R.string.settings)) },
                navigationIcon = { IconButton(onClick = onBack) { Icon(Icons.AutoMirrored.Filled.ArrowBack, stringResource(R.string.action_back)) } },
                scrollBehavior = scroll,
            )
        },
    ) { padding ->
        Column(
            Modifier.padding(padding).fillMaxSize().verticalScroll(rememberScrollState()).padding(horizontal = 16.dp),
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            Section(stringResource(R.string.settings_appearance)) {
                Label(stringResource(R.string.settings_theme))
                Segmented(
                    options = ThemeMode.entries,
                    selected = s.themeMode,
                    label = {
                        stringResource(
                            when (it) {
                                ThemeMode.SYSTEM -> R.string.theme_system
                                ThemeMode.LIGHT -> R.string.theme_light
                                ThemeMode.DARK -> R.string.theme_dark
                                ThemeMode.AMOLED -> R.string.theme_amoled
                            }
                        )
                    },
                    onSelect = { m -> vm.updateSettings { it.copy(themeMode = m) } },
                )
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                    ToggleRow(stringResource(R.string.settings_dynamic), s.dynamicColor, stringResource(R.string.settings_dynamic_desc)) { v ->
                        vm.updateSettings { it.copy(dynamicColor = v) }
                    }
                }
                Label(stringResource(R.string.settings_accent))
                FlowRow(horizontalArrangement = Arrangement.spacedBy(10.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    val enabled = !(s.dynamicColor && Build.VERSION.SDK_INT >= Build.VERSION_CODES.S)
                    Accents.forEachIndexed { i, color ->
                        Box(
                            Modifier.size(40.dp).clip(CircleShape)
                                .background(if (enabled) color else color.copy(alpha = 0.3f))
                                .border(if (s.accent == i) 3.dp else 0.dp, MaterialTheme.colorScheme.onSurface, CircleShape)
                                .clickable(enabled = enabled) { vm.updateSettings { it.copy(accent = i) } },
                            contentAlignment = Alignment.Center,
                        ) {
                            if (s.accent == i && enabled) Icon(Icons.Default.Check, null, tint = androidx.compose.ui.graphics.Color.White)
                        }
                    }
                }
                Label(stringResource(R.string.settings_density))
                Segmented(
                    options = ListDensity.entries,
                    selected = s.density,
                    label = { stringResource(if (it == ListDensity.COMFORTABLE) R.string.density_comfortable else R.string.density_compact) },
                    onSelect = { d -> vm.updateSettings { it.copy(density = d) } },
                )
                SliderRow(stringResource(R.string.settings_corner), s.cornerRadius, 0..32, suffix = " dp") { v ->
                    vm.updateSettings { it.copy(cornerRadius = v) }
                }
                ToggleRow(stringResource(R.string.settings_segment_map), s.showSegmentMap, stringResource(R.string.settings_segment_map_desc)) { v ->
                    vm.updateSettings { it.copy(showSegmentMap = v) }
                }
                ToggleRow(stringResource(R.string.settings_bits), s.speedInBits, stringResource(R.string.settings_bits_desc)) { v ->
                    vm.updateSettings { it.copy(speedInBits = v) }
                }
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) LanguagePicker()
            }

            Section(stringResource(R.string.settings_downloads)) {
                SliderRow(stringResource(R.string.settings_max_concurrent), s.maxConcurrent, 1..10) { v ->
                    vm.updateSettings { it.copy(maxConcurrent = v) }
                }
                SliderRow(stringResource(R.string.settings_default_connections), s.defaultConnections, 1..32) { v ->
                    vm.updateSettings { it.copy(defaultConnections = v) }
                }
                var limit by remember { mutableStateOf(if (s.globalSpeedLimit > 0) (s.globalSpeedLimit / 1024).toString() else "") }
                OutlinedTextField(
                    value = limit,
                    onValueChange = { v ->
                        limit = v.filter { it.isDigit() }.take(8)
                        vm.updateSettings { it.copy(globalSpeedLimit = (limit.toLongOrNull() ?: 0) * 1024) }
                    },
                    label = { Text(stringResource(R.string.settings_global_limit)) },
                    supportingText = { Text(stringResource(R.string.add_speed_limit_hint)) },
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                ToggleRow(stringResource(R.string.settings_wifi_only), s.wifiOnly, stringResource(R.string.settings_wifi_only_desc)) { v ->
                    vm.updateSettings { it.copy(wifiOnly = v) }
                }
                SliderRow(stringResource(R.string.settings_retries), s.autoRetries, 0..20) { v ->
                    vm.updateSettings { it.copy(autoRetries = v) }
                }
                ToggleRow(stringResource(R.string.settings_restart_nonresumable), s.restartNonResumable, stringResource(R.string.settings_restart_nonresumable_desc)) { v ->
                    vm.updateSettings { it.copy(restartNonResumable = v) }
                }
                ToggleRow(stringResource(R.string.settings_auto_resume), s.autoResume, stringResource(R.string.settings_auto_resume_desc)) { v ->
                    vm.updateSettings { it.copy(autoResume = v) }
                }
                ToggleRow(stringResource(R.string.settings_preallocate), s.preallocate, stringResource(R.string.settings_preallocate_desc)) { v ->
                    vm.updateSettings { it.copy(preallocate = v) }
                }
                ToggleRow(stringResource(R.string.settings_http2), s.useHttp2, stringResource(R.string.settings_http2_desc)) { v ->
                    vm.updateSettings { it.copy(useHttp2 = v) }
                }
                ToggleRow(stringResource(R.string.settings_notify_each), s.notifyPerDownload) { v ->
                    vm.updateSettings { it.copy(notifyPerDownload = v) }
                }
            }

            Section(stringResource(R.string.settings_storage)) {
                NavRow(
                    stringResource(R.string.settings_location),
                    vm.storage.describe(s.storageKind, vm.storage.resolveDirRef(s.storageKind, s.storageDir, s.hideDefaultFolder)),
                ) { chooseLocation = true }
                ToggleRow(stringResource(R.string.settings_hide_default), s.hideDefaultFolder, stringResource(R.string.settings_hide_default_desc)) { v ->
                    vm.updateSettings { it.copy(hideDefaultFolder = v) }
                }
                ToggleRow(stringResource(R.string.settings_category_dirs), s.categorySubfolders, stringResource(R.string.settings_category_dirs_desc)) { v ->
                    vm.updateSettings { it.copy(categorySubfolders = v) }
                }
                Label(stringResource(R.string.settings_conflict))
                Segmented(
                    options = ConflictPolicy.entries,
                    selected = s.conflictPolicy,
                    label = { stringResource(if (it == ConflictPolicy.RENAME) R.string.conflict_rename else R.string.conflict_overwrite) },
                    onSelect = { p -> vm.updateSettings { it.copy(conflictPolicy = p) } },
                )
            }

            Section(stringResource(R.string.settings_behavior)) {
                ToggleRow(stringResource(R.string.settings_clipboard), s.clipboardDetection, stringResource(R.string.settings_clipboard_desc)) { v ->
                    vm.updateSettings { it.copy(clipboardDetection = v) }
                }
                PermissionRows(vm, tick)
            }

            Text(
                "Sağanak ${BuildConfig.VERSION_NAME}",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(bottom = 32.dp, start = 4.dp),
            )
        }
    }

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

@SuppressLint("BatteryLife")
@Composable
private fun PermissionRows(vm: MainViewModel, tick: Int) {
    val context = LocalContext.current
    val power = context.getSystemService(PowerManager::class.java)
    val batteryOk = remember(tick) { power.isIgnoringBatteryOptimizations(context.packageName) }
    val filesOk = remember(tick) { vm.storage.hasAllFilesAccess() }
    val alarmsOk = remember(tick) { vm.scheduler.canScheduleExact() }
    var notifOk by remember(tick) {
        mutableStateOf(
            Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU ||
                ContextCompat.checkSelfPermission(context, Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED
        )
    }
    val notifLauncher = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { notifOk = it }

    fun launch(intent: Intent?) {
        intent?.let { runCatching { context.startActivity(it) } }
    }

    PermissionRow(stringResource(R.string.perm_battery), stringResource(R.string.perm_battery_desc), batteryOk) {
        launch(Intent(AndroidSettings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS, Uri.parse("package:${context.packageName}")))
    }
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
        PermissionRow(stringResource(R.string.perm_notifications), stringResource(R.string.perm_notifications_desc), notifOk) {
            notifLauncher.launch(Manifest.permission.POST_NOTIFICATIONS)
        }
    }
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
        PermissionRow(stringResource(R.string.perm_all_files), stringResource(R.string.perm_all_files_desc), filesOk) {
            launch(vm.storage.allFilesAccessIntent())
        }
    }
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
        PermissionRow(stringResource(R.string.perm_alarms), stringResource(R.string.perm_alarms_desc), alarmsOk) {
            launch(vm.scheduler.exactAlarmSettingsIntent())
        }
    }
}

@Composable
private fun PermissionRow(title: String, desc: String, granted: Boolean, onClick: () -> Unit) {
    NavRow(title, desc + " · " + stringResource(if (granted) R.string.perm_granted else R.string.perm_denied), enabled = !granted, onClick = onClick)
}

@RequiresApi(Build.VERSION_CODES.TIRAMISU)
@Composable
private fun LanguagePicker() {
    val context = LocalContext.current
    val lm = context.getSystemService(LocaleManager::class.java)
    var current by remember { mutableStateOf(lm.applicationLocales.toLanguageTags().substringBefore('-')) }
    Label(stringResource(R.string.settings_language))
    Segmented(
        options = listOf("", "tr", "en"),
        selected = current,
        label = {
            when (it) {
                "tr" -> "Türkçe"
                "en" -> "English"
                else -> stringResource(R.string.theme_system)
            }
        },
        onSelect = { tag ->
            current = tag
            lm.applicationLocales = if (tag.isEmpty()) LocaleList.getEmptyLocaleList() else LocaleList.forLanguageTags(tag)
        },
    )
}

@Composable
private fun Section(title: String, content: @Composable () -> Unit) {
    Column {
        Text(
            title,
            style = MaterialTheme.typography.titleSmall,
            color = MaterialTheme.colorScheme.primary,
            modifier = Modifier.padding(start = 4.dp, bottom = 8.dp),
        )
        Card(colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surfaceContainerLow)) {
            Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) { content() }
        }
    }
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
