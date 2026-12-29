package dev.saganak.ui

import androidx.compose.material3.FilterChip
import kotlinx.coroutines.launch
import androidx.compose.runtime.rememberCoroutineScope
import dev.saganak.core.DefaultListTemplate
import dev.saganak.core.ListHeights
import dev.saganak.core.RefreshResult
import dev.saganak.core.VideoPage
import dev.saganak.core.VideoSubtitle
import dev.saganak.core.YtdlpInstall
import dev.saganak.core.ffi.FfiListPicker
import dev.saganak.core.ffi.FfiListView
import dev.saganak.core.ffi.isListUrl
import dev.saganak.core.ffi.isVideoSite
import dev.saganak.core.listChoice
import dev.saganak.core.toPage
import org.jetbrains.compose.resources.getString
import dev.saganak.core.str
import dev.saganak.resources.*
import dev.saganak.resources.Res
import org.jetbrains.compose.resources.pluralStringResource
import org.jetbrains.compose.resources.stringResource
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.material3.Surface
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.ContentPaste
import androidx.compose.material.icons.filled.ExpandLess
import androidx.compose.material.icons.filled.ExpandMore
import androidx.compose.material.icons.outlined.CheckCircle
import androidx.compose.material.icons.outlined.Folder
import androidx.compose.material.icons.automirrored.outlined.HelpOutline
import androidx.compose.material.icons.outlined.Schedule
import androidx.compose.material.icons.outlined.WarningAmber
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DatePicker
import androidx.compose.material3.DatePickerDialog
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExposedDropdownMenuBox
import androidx.compose.material3.ExposedDropdownMenuDefaults
import androidx.compose.material3.ExposedDropdownMenuAnchorType
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Slider
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TimePicker
import androidx.compose.material3.rememberDatePickerState
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.material3.rememberTimePickerState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import dev.saganak.data.LogLevel
import dev.saganak.data.LogCategory
import androidx.compose.ui.window.DialogProperties
import androidx.compose.ui.window.Dialog
import dev.saganak.data.DownloadItem
import dev.saganak.data.DownloadStatus
import dev.saganak.data.OutputSpec
import dev.saganak.data.ZipItem
import dev.saganak.data.Settings
import dev.saganak.data.StorageKind
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import dev.saganak.data.NetColumn
import dev.saganak.data.NetworkRule
import dev.saganak.data.TransferKind
import dev.saganak.engine.ChecksumType
import dev.saganak.engine.Dash
import dev.saganak.engine.DownloadError
import dev.saganak.engine.FileNames
import dev.saganak.engine.Hls
import dev.saganak.core.StreamInfo
import dev.saganak.engine.StreamChoice
import dev.saganak.engine.Subtitle
import dev.saganak.engine.Format
import dev.saganak.engine.ProbeResult
import dev.saganak.engine.RequestOptions
import dev.saganak.engine.ResumeSupport
import dev.saganak.engine.UrlPatterns
import dev.saganak.ui.theme.LocalSettings
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay
import java.text.DateFormat
import java.util.Calendar
import java.util.Date

@Stable
class AddForm(private val settings: Settings, initial: AddRequest) {
    var text by mutableStateOf(initial.text)
    var fileName by mutableStateOf(initial.fileName.orEmpty())
    var nameEdited by mutableStateOf(initial.fileName != null)
    var probe by mutableStateOf<ProbeResult?>(null)
    var stream by mutableStateOf<StreamInfo?>(null)
    private val choice = initial.stream
    /** Names of the selected audio tracks; null means all. */
    var audio by mutableStateOf(choice?.audio)
    private val sentSubtitles = initial.subtitleOptions
    val subtitleOptions: List<Subtitle> get() = sentSubtitles.ifEmpty { stream?.subtitleOptions?.ifEmpty { null } ?: choice?.subtitles.orEmpty() }
    var subtitles by mutableStateOf(choice?.subtitles.orEmpty())

    /** The choice to probe the stream with: the quality and all subtitles (shown in the stream if they can be embedded), all audio tracks. */
    fun probeChoice() = StreamChoice(choice?.video, choice?.videoBandwidth ?: 0, subtitles = subtitleOptions)

    fun streamChoice(): StreamChoice? {
        val s = stream ?: return null
        val names = audio?.filter { it in s.audioOptions }?.takeIf { it.isNotEmpty() && it.size < s.audioOptions.size }
        return StreamChoice(choice?.video, choice?.videoBandwidth ?: 0, names, if (s.canMux) subtitles else emptyList())
            .takeUnless { it.isDefault }
    }
    var probing by mutableStateOf(false)
    /** A stopped download the single link looks like a fresh address for. */
    var refreshFor by mutableStateOf<DownloadItem?>(null)
    var probeError by mutableStateOf<String?>(null)
    var challenge by mutableStateOf(false)
    var acceptNoResume by mutableStateOf(false)
    var connections by mutableFloatStateOf(settings.defaultConnections.toFloat())
    var kind by mutableStateOf(settings.storageKind)
    var dirRef by mutableStateOf(settings.storageDir)
    var speedLimitKb by mutableStateOf("")
    var scheduleAt by mutableLongStateOf(0L)
    var networkRule by mutableStateOf(settings.networkRule(TransferKind.WEB))
    /** If the connection rule was changed, the download gets its own rule; otherwise it follows the rule in settings. */
    var networkEdited by mutableStateOf(false)
    var startPaused by mutableStateOf(false)
    var checksumType by mutableStateOf<ChecksumType?>(null)
    var checksum by mutableStateOf("")
    var mirrors by mutableStateOf("")
    var queue by mutableStateOf(settings.defaultQueue?.takeIf { name -> settings.queues.any { it.name == name } })
    var ownFolder by mutableStateOf(settings.ownFolders)
    /** Output: a container the phone can make (null keeps the source's), a part, subtitles, chapters. */
    var container by mutableStateOf(initial.output?.container)
    var clipOn by mutableStateOf(initial.output?.clipEndMs != null)
    var clipStart by mutableStateOf(initial.output?.clipStartMs?.let { OutputSpec.formatTime(it) }.orEmpty())
    var clipEnd by mutableStateOf(initial.output?.clipEndMs?.let { OutputSpec.formatTime(it) }.orEmpty())
    var embedSubtitles by mutableStateOf(initial.output?.separateSubtitles != true)
    var dropChapters by mutableStateOf(initial.output?.dropChapters == true)
    val durationMs = initial.durationMs
    /** A ZIP's files once listed, and the ones picked. */
    var zipEntries by mutableStateOf<List<ZipItem>?>(null)
    var zipOn by mutableStateOf(emptySet<String>())
    var zipListing by mutableStateOf(false)
    var zipError by mutableStateOf<String?>(null)
    /** A video page or list read with yt-dlp: the quality picked, the subtitle languages, the ticked entries. */
    var video by mutableStateOf<VideoPage?>(null)
    var videoPick by mutableIntStateOf(0)
    var videoSubs by mutableStateOf(emptySet<String>())
    /** A playlist or channel being read, and what its card shows. */
    var list by mutableStateOf<FfiListPicker?>(null)
    var listView by mutableStateOf<FfiListView?>(null)
    var listFilter by mutableStateOf("")
    var listRange by mutableStateOf("")
    var listRangeError by mutableStateOf<String?>(null)
    var listConfirm by mutableStateOf(false)
    var listConfirmed by mutableStateOf(false)
    var listQuality by mutableIntStateOf(0)
    var listTemplate by mutableStateOf(DefaultListTemplate)
    var needsYtdlp by mutableStateOf(false)
    var ytdlpMetered by mutableStateOf(false)
    var ytdlpSupported by mutableStateOf(true)
    /** The link the user didn't want to install yt-dlp for. */
    var ytdlpSkippedFor by mutableStateOf<String?>(null)

    fun visibleSubtitles(): List<VideoSubtitle> =
        video?.subtitles.orEmpty().filter { !it.automatic || settings.videoAutoSubtitles }

    fun showVideo(page: VideoPage) {
        video = page
        videoPick = 0
        val subs = visibleSubtitles()
        videoSubs = subtitleLanguages().mapNotNull { code ->
            subs.firstOrNull { s -> s.language.lowercase().let { it == code || it.substringBefore('-') == code } }?.language
        }.toSet()
        embedSubtitles = !settings.videoSubtitlesBeside
        if (!page.isList) pickQuality(0)
    }

    fun closeList() {
        list?.cancel()
        list = null
        listView = null
        listFilter = ""
        listRange = ""
        listRangeError = null
        listConfirm = false
        listConfirmed = false
    }

    fun pickQuality(index: Int) {
        val page = video ?: return
        videoPick = index
        val q = page.qualities.getOrNull(index) ?: return
        if (!nameEdited) fileName = "${FileNames.sanitize(page.title).ifBlank { "video" }}.${q.extension}"
    }

    fun subtitleLanguages() = settings.videoSubtitleLanguages.split(',', ' ', ';').map { it.trim().lowercase() }.filter { it.isNotEmpty() }

    /** The entries to fetch on their own; empty when the whole archive is downloaded. */
    fun zipPick(): List<String> {
        val entries = zipEntries ?: return emptyList()
        val picked = entries.map { it.name }.filter { it in zipOn }
        return if (picked.size == entries.size) emptyList() else picked
    }

    /** The part's start and end in milliseconds; null while the times don't make a part. */
    fun clip(): Pair<Long, Long>? {
        if (!clipOn) return null
        val start = OutputSpec.parseTime(clipStart) ?: if (clipStart.isBlank()) 0L else return null
        val end = (OutputSpec.parseTime(clipEnd) ?: durationMs ?: return null).let { e -> durationMs?.let { minOf(e, it) } ?: e }
        return (start to end).takeIf { end > start }
    }

    fun output() = OutputSpec(
        container = container,
        clipStartMs = clip()?.first,
        clipEndMs = clip()?.second,
        separateSubtitles = !embedSubtitles,
        dropChapters = dropChapters,
    )
    val agents = settings.userAgents
    private val defaultIndex = agents.indexOfFirst { it.value == settings.effectiveUserAgent }
    var uaIndex by mutableStateOf(if (initial.options.userAgent != null || defaultIndex < 0) agents.size else defaultIndex)
    var customUa by mutableStateOf(initial.options.userAgent ?: settings.effectiveUserAgent.takeIf { defaultIndex < 0 }.orEmpty())
    var referer by mutableStateOf(initial.options.referer.orEmpty())
    var cookies by mutableStateOf(initial.options.cookies.orEmpty())
    var authUser by mutableStateOf("")
    var authPass by mutableStateOf("")
    var headers by mutableStateOf("")
    var advanced by mutableStateOf(false)

    val urls: List<String>
        get() = text.lines().map { it.trim() }.filter { it.isNotEmpty() }.flatMap { line ->
            when {
                UrlPatterns.isHttpUrl(line) && UrlPatterns.hasPattern(line) -> UrlPatterns.expand(line)
                UrlPatterns.isHttpUrl(line) -> listOf(line)
                else -> UrlPatterns.extractUrls(line)
            }
        }.distinct()

    fun options() = RequestOptions(
        userAgent = if (uaIndex == agents.size) customUa.ifBlank { null } else agents[uaIndex].value,
        referer = referer.ifBlank { null },
        cookies = cookies.ifBlank { null },
        basicAuth = if (authUser.isNotBlank()) "$authUser:$authPass" else null,
        headers = headers.lines().mapNotNull { line ->
            val i = line.indexOf(':')
            if (i <= 0) null else line.substring(0, i).trim() to line.substring(i + 1).trim()
        }.toMap(),
    )
}

/** The add form: a bottom sheet on the phone, a centred window on desktop ([dialog]). */
@OptIn(ExperimentalMaterial3Api::class, ExperimentalLayoutApi::class)
@Composable
fun AddSheet(vm: MainViewModel, request: AddRequest, dialog: Boolean = false, onDismiss: () -> Unit) {
    val scope = rememberCoroutineScope()
    val settings = LocalSettings.current
    val platform = LocalPlatformUi.current
    val form = remember { AddForm(settings, request) }
    val sheet = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    val urls by remember { derivedStateOf { form.urls } }
    val single = urls.size == 1
    var chooseLocation by remember { mutableStateOf(false) }
    var pickSchedule by remember { mutableStateOf(false) }
    var probeKey by remember { mutableStateOf(0) }
    var verifying by remember { mutableStateOf(false) }

    LaunchedEffect(form.text) {
        if (settings.torrentEnabled) TorrentText.split(request.copy(text = form.text))?.let(vm.torrentQueue::replace)
    }

    LaunchedEffect(urls.singleOrNull(), probeKey) {
        val url = urls.singleOrNull()
        form.probe = null
        form.stream = null
        form.probeError = null
        form.challenge = false
        form.acceptNoResume = false
        form.refreshFor = null
        form.video = null
        form.needsYtdlp = false
        form.closeList()
        if (url == null) return@LaunchedEffect
        delay(500)
        form.probing = true
        form.refreshFor = vm.expiredMatch(url)
        try {
            var pageError: Exception? = null
            if (isVideoSite(url) && form.ytdlpSkippedFor != url) {
                val status = vm.ytdlpStatus()
                if (!status.installed) {
                    form.ytdlpSupported = status.supported
                    form.ytdlpMetered = status.metered
                    form.needsYtdlp = true
                    return@LaunchedEffect
                }
                if (isListUrl(url)) {
                    form.list = vm.openList(url, form.cookies.ifBlank { null })
                    return@LaunchedEffect
                }
                try {
                    form.showVideo(vm.videoPage(url, false))
                    return@LaunchedEffect
                } catch (e: CancellationException) {
                    throw e
                } catch (e: Exception) {
                    pageError = e
                }
            }
            val result = vm.probe(url, form.options())
            // A video site's page that yt-dlp couldn't read: its error, not the page as a file.
            if (pageError != null && result.mimeType?.startsWith("text/html") == true) throw pageError
            if (result.droppedReferer) form.referer = ""
            result.addedReferer?.let { form.referer = it }
            val stream = if (Hls.looksLikeHls(result.finalUrl, result.mimeType) || Dash.looksLikeDash(result.finalUrl, result.mimeType)) {
                runCatching { vm.probeStream(result.finalUrl, form.options(), form.probeChoice()) }
                    .onFailure { e ->
                        if (e is CancellationException) throw e
                        vm.logger.log(
                            LogLevel.WARN, LogCategory.PROBE, Res.string.log_stream_probe_failed, e.message ?: e.javaClass.simpleName,
                            detail = e.stackTraceToString().take(4000),
                        )
                    }
                    .getOrNull()
            } else null
            if (stream != null && request.subtitleOptions.isEmpty() && form.subtitles.isEmpty()) {
                form.subtitles = stream.subtitleOptions.filter { it.isDefault }
            }
            form.stream = stream
            form.probe = result
            if (!form.nameEdited) form.fileName = if (stream == null) result.fileName else withExtension(result.fileName, stream.extension)
            result.userAgent?.let {
                form.uaIndex = form.agents.size
                form.customUa = it
            }
        } catch (e: CancellationException) {
            throw e
        } catch (e: DownloadError.Challenge) {
            val sent = form.options()
            vm.logger.log(
                LogLevel.WARN, LogCategory.PROBE, Res.string.log_challenge_probe, e.code,
                if (sent.cookies?.contains("cf_clearance=") == true) str(Res.string.log_yes) else str(Res.string.log_no),
                detail = listOfNotNull(url, sent.userAgent).joinToString("\n"),
            )
            form.probeError = str(Res.string.error_challenge)
            form.challenge = true
            verifying = true
        } catch (e: DownloadError.Quota) {
            form.probeError = str(Res.string.error_quota)
        } catch (e: DownloadError.Http) {
            form.probeError = str(if (e.linkExpired) Res.string.error_link_expired else Res.string.error_http) + " (HTTP ${e.code})"
        } catch (e: Exception) {
            form.probeError = e.message ?: e.javaClass.simpleName
        } finally {
            form.probing = false
        }
    }

    val ytdlpInstall by vm.ytdlpInstall.collectAsState()
    val ytdlpChanges by vm.ytdlpChanges.collectAsState()
    LaunchedEffect(ytdlpChanges) {
        if (form.needsYtdlp || form.ytdlpSkippedFor != null) {
            form.ytdlpSkippedFor = null
            probeKey++
        }
    }

    LaunchedEffect(form.list) {
        val picker = form.list ?: return@LaunchedEffect
        var view = picker.view()
        form.listView = view
        while (true) {
            view.video?.let {
                form.closeList()
                form.showVideo(it.toPage())
                return@LaunchedEffect
            }
            view.failed?.let {
                form.closeList()
                form.probeError = it
                return@LaunchedEffect
            }
            view = picker.changed(view.revision) ?: break
            form.listView = view
        }
    }
    DisposableEffect(Unit) { onDispose { form.closeList() } }

    val sendTo = rememberDeviceSender(vm.controller, onDismiss)
    val download = { items: List<DownloadItem> ->
        vm.enqueue(items, request.requestId)
        onDismiss()
    }
    val send = { items: List<DownloadItem> -> sendTo { device -> vm.controller.sendNew(device, items) } }
    var confirmed by remember { mutableStateOf(download) }

    fun submit(use: (List<DownloadItem>) -> Unit) {
        val listView = form.listView
        if (single && form.list != null && listView != null && !form.listConfirmed &&
            (listView.reading || listView.checked > 100u)
        ) {
            confirmed = use
            form.listConfirm = true
            return
        }
        form.list?.stop()
        val options = form.options()
        val limit = (form.speedLimitKb.toLongOrNull() ?: 0L) * 1024
        val now = System.currentTimeMillis()
        val status = when {
            form.scheduleAt > now -> DownloadStatus.SCHEDULED
            form.startPaused -> DownloadStatus.PAUSED
            else -> DownloadStatus.QUEUED
        }
        val dirRef = platform.resolveDirRef(form.kind, form.dirRef, settings.hideDefaultFolder)
        fun baseItem(url: String) = DownloadItem(
                url = url,
                fileName = FileNames.fromUrl(url)?.let { FileNames.sanitize(it) } ?: "download",
                connections = form.connections.toInt(),
                speedLimit = limit,
                avoidMetered = form.networkEdited && form.networkRule.avoidMetered,
                avoidPublic = form.networkEdited && form.networkRule.avoidPublic,
                allowedNetworks = form.networkRule.types.takeIf { form.networkEdited },
                storageKind = form.kind,
                dirRef = dirRef,
                categorySubfolder = settings.categorySubfolders && form.kind != StorageKind.VAULT,
                ownFolder = form.ownFolder,
                options = options,
                queue = form.queue,
                output = form.output(),
                zipPick = if (single) form.zipPick() else emptyList(),
                checksumType = form.checksumType.takeIf { form.checksum.isNotBlank() && single },
                checksumExpected = form.checksum.trim().takeIf { it.isNotEmpty() && single },
                scheduledAt = if (status == DownloadStatus.SCHEDULED) form.scheduleAt else 0,
                status = status,
            )
        val page = form.video
        val picker = form.list
        val items = if (single && picker != null) listItems(form, picker, ::baseItem)
        else if (single && page != null) videoItems(form, page, urls.single(), ::baseItem) else urls.map { url ->
            val base = baseItem(url)
            val p = form.probe
            val stream = form.stream
            if (single && p != null) base.copy(
                mirrors = if (stream == null) vm.parseMirrors(url, form.mirrors) else emptyList(),
                finalUrl = p.finalUrl,
                fileName = form.output().fileName(FileNames.sanitize(form.fileName.ifBlank { p.fileName })),
                userNamed = form.nameEdited,
                mimeType = if (stream == null) p.mimeType else if (stream.dash) Dash.MIME else Hls.MIME,
                totalBytes = if (stream == null) p.contentLength else -1,
                resumeSupport = if (stream == null) p.resumeSupport else ResumeSupport.SUPPORTED,
                stream = form.streamChoice(),
                probed = true,
                etag = p.etag,
                lastModified = p.lastModified,
            ) else if (single && form.nameEdited && form.fileName.isNotBlank()) {
                base.copy(fileName = form.output().fileName(FileNames.sanitize(form.fileName)), userNamed = true)
            } else base
        }
        use(items)
    }

    val storageAccess = platform.rememberStorageAccess()

    val confirmView = form.listView
    if (form.listConfirm && confirmView != null) {
        val count = confirmView.checked.toInt()
        AlertDialog(
            onDismissRequest = { form.listConfirm = false },
            text = {
                Text(
                    if (confirmView.reading) stringResource(Res.string.add_list_confirm_reading, count)
                    else stringResource(Res.string.add_list_confirm_many, count),
                )
            },
            confirmButton = {
                TextButton(onClick = {
                    form.listConfirm = false
                    form.listConfirmed = true
                    submit(confirmed)
                }) { Text(stringResource(Res.string.add_list_add_now)) }
            },
            dismissButton = {
                TextButton(onClick = { form.listConfirm = false }) {
                    Text(stringResource(if (confirmView.reading) Res.string.add_list_wait else Res.string.action_cancel))
                }
            },
        )
    }

    val verifyUrl = urls.singleOrNull()
    if (verifying && verifyUrl != null) {
        platform.VerifyDialog(verifyUrl, onResult = { r ->
                verifying = false
                if (r.cookies.isNotBlank()) form.cookies = r.cookies
                if (r.userAgent.isNotBlank()) {
                    form.uaIndex = form.agents.size
                    form.customUa = r.userAgent
                }
                // If the check page redirected to the actual file, continue with its address.
                if (r.url != null && r.url != verifyUrl) form.text = r.url else probeKey++
            }, onDismiss = { verifying = false })
    }

    val compact = dialog
    val body: @Composable () -> Unit = {
        Column(
            Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(horizontal = 20.dp).imePadding().navigationBarsPadding(),
            verticalArrangement = Arrangement.spacedBy(if (compact) 8.dp else 12.dp),
        ) {
            Text(stringResource(Res.string.add_title), style = if (compact) MaterialTheme.typography.titleMedium else MaterialTheme.typography.titleLarge)
            request.source?.let {
                Text(
                    stringResource(Res.string.add_source, it),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            OutlinedTextField(
                value = form.text,
                onValueChange = { form.text = it },
                label = { Text(stringResource(Res.string.add_url_label)) },
                supportingText = if (compact && urls.size <= 1) null else {
                    {
                        Text(
                            if (urls.size > 1) pluralStringResource(Res.plurals.add_url_count, urls.size, urls.size)
                            else stringResource(Res.string.add_url_hint)
                        )
                    }
                },
                trailingIcon = {
                    IconButton(onClick = { platform.clipboardText()?.let { form.text = it } }) { Icon(Icons.Default.ContentPaste, stringResource(Res.string.action_paste)) }
                },
                minLines = if (compact) 1 else 2,
                maxLines = 6,
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri),
                modifier = Modifier.fillMaxWidth(),
            )

            val target = form.refreshFor
            val link = urls.singleOrNull()
            if (single && target != null && link != null) {
                Card(colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.tertiaryContainer, contentColor = MaterialTheme.colorScheme.onTertiaryContainer)) {
                    Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        Text(stringResource(Res.string.add_refresh_match, target.fileName), style = MaterialTheme.typography.bodyMedium)
                        Button(onClick = {
                            scope.launch {
                                val r = vm.refreshLink(target.id, link, false)
                                platform.toast(
                                    when (r) {
                                        RefreshResult.Ok -> getString(Res.string.add_refresh_done)
                                        is RefreshResult.SizeMismatch, RefreshResult.FileChanged -> getString(Res.string.add_refresh_differs)
                                        is RefreshResult.Error -> r.message
                                    },
                                )
                                if (r == RefreshResult.Ok) {
                                    vm.finishRequest(request.requestId)
                                    onDismiss()
                                }
                            }
                        }) { Text(stringResource(Res.string.add_refresh_action)) }
                    }
                }
            }

            if (single) {
                ProbeCard(
                    form, ytdlpInstall,
                    onRetry = { probeKey++ },
                    onVerify = { verifying = true },
                    onInstall = vm::startYtdlpInstall,
                    onCancelInstall = vm::cancelYtdlpInstall,
                    onSkip = {
                        form.ytdlpSkippedFor = urls.singleOrNull()
                        probeKey++
                    },
                )
                if (form.ytdlpSupported && !form.probing && form.ytdlpSkippedFor == link && (form.probe != null || form.probeError != null)) {
                    YtdlpSkippedNote {
                        vm.startYtdlpInstall()
                        form.ytdlpSkippedFor = null
                        probeKey++
                    }
                }
            }

            if (single) {
                OutlinedTextField(
                    value = form.fileName,
                    onValueChange = { form.fileName = it; form.nameEdited = true },
                    label = { Text(stringResource(Res.string.add_file_name)) },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                if (isZip(form)) {
                    ZipSection(form) {
                        val url = urls.singleOrNull() ?: return@ZipSection
                        form.zipListing = true
                        form.zipError = null
                        scope.launch {
                            try {
                                val entries = vm.listZip(url, form.options())
                                form.zipEntries = entries
                                form.zipOn = entries.map { it.name }.toSet()
                            } catch (e: Exception) {
                                form.zipError = e.message
                            }
                            form.zipListing = false
                        }
                    }
                } else OutputSection(form, vm)
            }

            // Connection count
            val singleReason = form.probe?.takeIf { form.stream == null }?.let { singleConnectionReason(it.resumeSupport, it.contentLength, it.contentEncoding) }
            val segmentable = singleReason == null
            Column {
                if (compact) {
                    // Desktop: label, slider and value on one line.
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Text(stringResource(Res.string.add_connections), style = MaterialTheme.typography.bodyMedium)
                        Slider(
                            value = form.connections,
                            onValueChange = { form.connections = it },
                            valueRange = 1f..32f,
                            enabled = segmentable,
                            modifier = Modifier.weight(1f).padding(horizontal = 12.dp),
                        )
                        Text(
                            if (segmentable) form.connections.toInt().toString() else "1",
                            style = MaterialTheme.typography.titleSmall,
                            color = MaterialTheme.colorScheme.primary,
                            modifier = Modifier.widthIn(min = 20.dp),
                        )
                    }
                } else {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text(stringResource(Res.string.add_connections), Modifier.weight(1f), style = MaterialTheme.typography.bodyLarge)
                    Text(
                        if (segmentable) form.connections.toInt().toString() else "1",
                        style = MaterialTheme.typography.titleMedium,
                        color = MaterialTheme.colorScheme.primary,
                    )
                }
                Slider(
                    value = form.connections,
                    onValueChange = { form.connections = it },
                    valueRange = 1f..32f,
                    steps = 30,
                    enabled = segmentable,
                )
                }
                if (singleReason != null) {
                    Text(
                        stringResource(Res.string.single_title) + ". " + singleReasonText(singleReason),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.error,
                    )
                }
            }

            // Konum
            if (compact) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Icon(Icons.Outlined.Folder, null, Modifier.size(20.dp))
                    Text(
                        platform.describeLocation(form.kind, platform.resolveDirRef(form.kind, form.dirRef, settings.hideDefaultFolder)),
                        style = MaterialTheme.typography.bodyMedium,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f).padding(horizontal = 10.dp),
                    )
                    TextButton(onClick = { chooseLocation = true }) { Text(stringResource(Res.string.action_change)) }
                }
                CheckRow(stringResource(Res.string.add_own_folder), form.ownFolder) { form.ownFolder = it }
                CheckRow(stringResource(Res.string.add_start_paused), form.startPaused) { form.startPaused = it }
            } else Card(
                onClick = { chooseLocation = true },
                colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surfaceContainerHigh),
            ) {
                Row(Modifier.padding(16.dp), verticalAlignment = Alignment.CenterVertically) {
                    Icon(Icons.Outlined.Folder, null)
                    Column(Modifier.weight(1f).padding(horizontal = 12.dp)) {
                        Text(stringResource(Res.string.add_location), style = MaterialTheme.typography.labelLarge)
                        Text(
                            platform.describeLocation(form.kind, platform.resolveDirRef(form.kind, form.dirRef, settings.hideDefaultFolder)),
                            style = MaterialTheme.typography.bodySmall,
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                    Text(stringResource(Res.string.action_change), color = MaterialTheme.colorScheme.primary)
                }
            }

            if (settings.queues.isNotEmpty()) {
                Text(stringResource(Res.string.add_queue), style = MaterialTheme.typography.labelLarge)
                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    FilterChip(form.queue == null, { form.queue = null }, label = { Text(stringResource(Res.string.add_queue_main)) })
                    settings.queues.forEach { q ->
                        FilterChip(form.queue == q.name, { form.queue = q.name }, label = { Text(q.name) })
                    }
                }
            }

            val scheduleLabel = if (form.scheduleAt > 0) stringResource(
                Res.string.add_scheduled_at,
                DateFormat.getDateTimeInstance(DateFormat.MEDIUM, DateFormat.SHORT).format(Date(form.scheduleAt)),
            ) else stringResource(Res.string.add_schedule)
            if (!compact) {
            ToggleRow(stringResource(Res.string.add_own_folder), form.ownFolder) { form.ownFolder = it }
            ToggleRow(stringResource(Res.string.add_start_paused), form.startPaused) { form.startPaused = it }

            OutlinedButton(onClick = { pickSchedule = true }, modifier = Modifier.fillMaxWidth()) {
                Icon(Icons.Outlined.Schedule, null, Modifier.size(18.dp))
                Spacer(Modifier.width(8.dp))
                Text(
                    if (form.scheduleAt > 0) stringResource(
                        Res.string.add_scheduled_at,
                        DateFormat.getDateTimeInstance(DateFormat.MEDIUM, DateFormat.SHORT).format(Date(form.scheduleAt)),
                    ) else stringResource(Res.string.add_schedule)
                )
            }

            // Advanced
            Row(
                Modifier.fillMaxWidth().clickable { form.advanced = !form.advanced }.padding(vertical = 4.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(stringResource(Res.string.add_advanced), Modifier.weight(1f), style = MaterialTheme.typography.titleSmall)
                Icon(if (form.advanced) Icons.Default.ExpandLess else Icons.Default.ExpandMore, null)
            }
            }
            AnimatedVisibility(form.advanced) {
                AdvancedOptions(form, single)
            }

            val blocked = single && (
                form.needsYtdlp || form.list != null && (form.listView?.checked ?: 0u) == 0u ||
                    form.video == null && form.list == null && form.probe == null && urls.singleOrNull()?.let(::isVideoSite) == true ||
                    form.video == null && form.stream == null && form.probe?.resumeSupport == ResumeSupport.NOT_SUPPORTED && !form.acceptNoResume ||
                    form.clipOn && !isZip(form) && form.clip() == null
                )
            SendButton(vm.controller, enabled = urls.isNotEmpty() && !blocked, Modifier.align(Alignment.End)) { submit(send) }
            Row(Modifier.fillMaxWidth().padding(bottom = if (compact) 4.dp else 16.dp), horizontalArrangement = Arrangement.End, verticalAlignment = Alignment.CenterVertically) {
                if (compact) {
                    // Desktop: scheduling and advanced options left of the button row, as in Windows dialogs.
                    TextButton(onClick = { pickSchedule = true }) {
                        Icon(Icons.Outlined.Schedule, null, Modifier.size(18.dp))
                        Spacer(Modifier.width(6.dp))
                        Text(scheduleLabel)
                    }
                    TextButton(onClick = { form.advanced = !form.advanced }) {
                        Text(stringResource(Res.string.add_advanced))
                        Icon(if (form.advanced) Icons.Default.ExpandLess else Icons.Default.ExpandMore, null, Modifier.size(18.dp))
                    }
                    Spacer(Modifier.weight(1f))
                }
                TextButton(onClick = onDismiss) { Text(stringResource(Res.string.action_cancel)) }
                Spacer(Modifier.width(8.dp))
                Button(
                    enabled = urls.isNotEmpty() && !blocked,
                    onClick = {
                        storageAccess(form.kind) { submit(download) }
                    },
                ) {
                    Text(
                        if (urls.size > 1) pluralStringResource(Res.plurals.add_start_many, urls.size, urls.size)
                        else stringResource(Res.string.action_download)
                    )
                }
            }
        }
    }
    if (dialog) {
        Dialog(onDismissRequest = onDismiss, properties = DialogProperties(usePlatformDefaultWidth = false)) {
            Surface(
                tonalElevation = 6.dp,
                shape = MaterialTheme.shapes.large,
                modifier = Modifier.widthIn(max = 600.dp).fillMaxWidth(0.92f).heightIn(max = 760.dp),
            ) {
                Box(Modifier.padding(vertical = 16.dp)) { body() }
            }
        }
    } else {
        ModalBottomSheet(onDismissRequest = onDismiss, sheetState = sheet) { body() }
    }

    if (chooseLocation) {
        platform.LocationChooser(
            hideDefault = settings.hideDefaultFolder,
            onChosen = { kind, ref -> form.kind = kind; form.dirRef = ref; chooseLocation = false },
            onDismiss = { chooseLocation = false },
        )
    }
    if (pickSchedule) {
        ScheduleDialog(
            onPicked = { form.scheduleAt = it; pickSchedule = false },
            onClear = { form.scheduleAt = 0; pickSchedule = false },
            onDismiss = { pickSchedule = false },
        )
    }
}

@Composable
private fun ProbeCard(
    form: AddForm,
    install: YtdlpInstall,
    onRetry: () -> Unit,
    onVerify: () -> Unit,
    onInstall: () -> Unit,
    onCancelInstall: () -> Unit,
    onSkip: () -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    val p = form.probe
    when {
        form.probing -> Row(verticalAlignment = Alignment.CenterVertically) {
            CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp)
            Spacer(Modifier.width(12.dp))
            Text(stringResource(Res.string.add_probing), style = MaterialTheme.typography.bodyMedium)
        }
        form.probeError != null -> Card(colors = CardDefaults.cardColors(containerColor = colors.errorContainer)) {
            Row(Modifier.padding(16.dp), verticalAlignment = Alignment.CenterVertically) {
                Text(form.probeError.orEmpty(), Modifier.weight(1f), color = colors.onErrorContainer)
                if (form.challenge) TextButton(onClick = onVerify) { Text(stringResource(Res.string.verify_open)) }
                else TextButton(onClick = onRetry) { Text(stringResource(Res.string.action_retry)) }
            }
        }
        form.needsYtdlp -> HelperCard(form, install, onInstall, onCancelInstall, onSkip)
        form.list != null -> ListCard(form)
        form.video != null -> VideoCard(form.video!!, form)
        form.stream != null -> StreamCard(form.stream!!, form)
        p != null -> {
            val (container, content, icon, title, desc) = when (p.resumeSupport) {
                ResumeSupport.SUPPORTED -> Quint(colors.primaryContainer, colors.onPrimaryContainer, Icons.Outlined.CheckCircle, Res.string.resume_supported, Res.string.resume_supported_desc)
                ResumeSupport.NOT_SUPPORTED -> Quint(colors.errorContainer, colors.onErrorContainer, Icons.Outlined.WarningAmber, Res.string.resume_not_supported, Res.string.resume_not_supported_desc)
                ResumeSupport.UNKNOWN -> Quint(colors.tertiaryContainer, colors.onTertiaryContainer, Icons.AutoMirrored.Outlined.HelpOutline, Res.string.resume_unknown, Res.string.resume_unknown_desc)
            }
            Card(colors = CardDefaults.cardColors(containerColor = container, contentColor = content)) {
                Column(Modifier.padding(16.dp)) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Icon(icon, null)
                        Spacer(Modifier.width(10.dp))
                        Text(stringResource(title), style = MaterialTheme.typography.titleSmall, modifier = Modifier.weight(1f))
                        Text(if (p.sizeKnown) Format.bytes(p.contentLength) else stringResource(Res.string.size_unknown), style = MaterialTheme.typography.labelLarge)
                    }
                    Spacer(Modifier.height(6.dp))
                    Text(stringResource(desc), style = MaterialTheme.typography.bodySmall)
                    p.mimeType?.let { Text(it, style = MaterialTheme.typography.bodySmall) }
                    if (p.resumeSupport == ResumeSupport.NOT_SUPPORTED) {
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            modifier = Modifier.padding(top = 8.dp).clickable { form.acceptNoResume = !form.acceptNoResume },
                        ) {
                            Checkbox(form.acceptNoResume, { form.acceptNoResume = it })
                            Text(stringResource(Res.string.resume_accept), style = MaterialTheme.typography.bodyMedium)
                        }
                    }
                }
            }
        }
    }
}

/** The download a video page makes in the picked quality. */
private fun videoItems(form: AddForm, page: VideoPage, url: String, base: (String) -> DownloadItem): List<DownloadItem> {
    val q = page.qualities.getOrNull(form.videoPick) ?: return emptyList()
    val name = FileNames.sanitize(form.fileName.ifBlank { "${page.title}.${q.extension}" })
    return listOf(base(url).copy(fileName = name, userNamed = true, page = q.choice.copy(subtitles = form.videoSubs.toList())))
}

/** One download per picked entry of a list, named by the template. */
private fun listItems(form: AddForm, picker: FfiListPicker, base: (String) -> DownloadItem): List<DownloadItem> {
    val ext = if (form.listQuality == ListHeights.size + 1) "m4a" else "mp4"
    val choice = listChoice(form.listQuality, form.subtitleLanguages())
    return picker.items(form.listTemplate).map { item ->
        base(item.url).copy(
            fileName = "${FileNames.sanitize(item.fileName).ifBlank { "video" }}.$ext",
            userNamed = true,
            page = choice,
        )
    }
}

private fun withExtension(name: String, ext: String): String {
    val dot = name.lastIndexOf('.')
    return "${(if (dot > 0) name.substring(0, dot) else name).ifBlank { "video" }}.$ext"
}

/** Stream link: shows the video itself (duration, quality, estimated size), audio tracks and subtitles instead of the playlist's size. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun StreamCard(stream: StreamInfo, form: AddForm) {
    val colors = MaterialTheme.colorScheme
    val video = stream.video
    val seconds = video.duration
    val audioOn = stream.audio.filter { t -> form.audio?.let { (t.name ?: t.language) in it } ?: true }
    val bandwidth = video.bandwidth + audioOn.sumOf { it.bandwidth }
    val estimate = if (bandwidth > 0 && seconds > 0) (bandwidth / 8.0 * seconds).toLong() else -1L
    Card(colors = CardDefaults.cardColors(containerColor = colors.primaryContainer, contentColor = colors.onPrimaryContainer)) {
        Column(Modifier.padding(16.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Icon(Icons.Outlined.CheckCircle, null)
                Spacer(Modifier.width(10.dp))
                Text(
                    stringResource(if (stream.dash) Res.string.add_stream_dash else Res.string.add_stream_hls),
                    style = MaterialTheme.typography.titleSmall,
                    modifier = Modifier.weight(1f),
                )
                Text(
                    if (estimate > 0) stringResource(Res.string.add_stream_estimate, Format.bytes(estimate)) else stringResource(Res.string.size_unknown),
                    style = MaterialTheme.typography.labelLarge,
                )
            }
            Spacer(Modifier.height(6.dp))
            val details = listOfNotNull(
                video.resolution?.replace('x', '×'),
                video.bandwidth.takeIf { it > 0 }?.let { Format.speed(it / 8, bits = true) },
                durationText(seconds.toLong()).takeIf { seconds > 0 },
                pluralStringResource(Res.plurals.add_stream_segments, video.segments, video.segments),
                stream.extension.uppercase(),
            )
            Text(details.joinToString(" · "), style = MaterialTheme.typography.bodyMedium)
            Text(stringResource(Res.string.add_stream_desc), style = MaterialTheme.typography.bodySmall)
            if (stream.audioOptions.size > 1) {
                Spacer(Modifier.height(8.dp))
                Text(stringResource(Res.string.add_stream_audio_tracks), style = MaterialTheme.typography.labelLarge)
                FlowRow {
                    for (name in stream.audioOptions) {
                        val on = form.audio?.let { name in it } ?: true
                        CheckRow(name, on) { checked ->
                            val now = form.audio ?: stream.audioOptions
                            val next = if (checked) now + name else now - name
                            if (next.isNotEmpty()) form.audio = next.distinct().takeIf { it.size < stream.audioOptions.size }
                        }
                    }
                }
            } else if (stream.audio.isNotEmpty()) {
                Text(stringResource(Res.string.add_stream_audio, stream.audio.size), style = MaterialTheme.typography.bodySmall)
            }
            if (form.subtitleOptions.isNotEmpty()) {
                Spacer(Modifier.height(8.dp))
                Text(stringResource(Res.string.add_stream_subtitles), style = MaterialTheme.typography.labelLarge)
                if (!stream.canMux) {
                    Text(stringResource(Res.string.add_stream_subtitles_ffmpeg), style = MaterialTheme.typography.bodySmall)
                } else {
                    FlowRow {
                        form.subtitleOptions.forEachIndexed { i, sub ->
                            CheckRow(sub.label ?: sub.language ?: "#${i + 1}", sub in form.subtitles) { checked ->
                                form.subtitles = if (checked) form.subtitles + sub else form.subtitles - sub
                            }
                        }
                    }
                }
            }
        }
    }
}

private data class Quint<A, B, C, D, E>(val a: A, val b: B, val c: C, val d: D, val e: E)

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun AdvancedOptions(form: AddForm, single: Boolean) {
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        Column {
            Text(stringResource(Res.string.add_network_rule), style = MaterialTheme.typography.titleSmall)
            NetworkChecks(form.networkRule) { form.networkRule = it; form.networkEdited = true }
            Text(stringResource(Res.string.add_network_rule_hint), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        OutlinedTextField(
            value = form.speedLimitKb,
            onValueChange = { v -> form.speedLimitKb = v.filter { it.isDigit() }.take(8) },
            label = { Text(stringResource(Res.string.add_speed_limit)) },
            supportingText = { Text(stringResource(Res.string.add_speed_limit_hint)) },
            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
            singleLine = true,
            modifier = Modifier.fillMaxWidth(),
        )

        var uaOpen by remember { mutableStateOf(false) }
        ExposedDropdownMenuBox(expanded = uaOpen, onExpandedChange = { uaOpen = it }) {
            OutlinedTextField(
                value = if (form.uaIndex == form.agents.size) stringResource(Res.string.add_ua_custom) else form.agents[form.uaIndex].name,
                onValueChange = {},
                readOnly = true,
                label = { Text(stringResource(Res.string.add_user_agent)) },
                trailingIcon = { ExposedDropdownMenuDefaults.TrailingIcon(uaOpen) },
                modifier = Modifier.fillMaxWidth().menuAnchor(ExposedDropdownMenuAnchorType.PrimaryNotEditable),
            )
            ExposedDropdownMenu(expanded = uaOpen, onDismissRequest = { uaOpen = false }) {
                form.agents.forEachIndexed { i, agent ->
                    DropdownMenuItem(text = { Text(agent.name) }, onClick = { form.uaIndex = i; uaOpen = false })
                }
                DropdownMenuItem(text = { Text(stringResource(Res.string.add_ua_custom)) }, onClick = { form.uaIndex = form.agents.size; uaOpen = false })
            }
        }
        if (form.uaIndex == form.agents.size) {
            OutlinedTextField(form.customUa, { form.customUa = it }, label = { Text(stringResource(Res.string.add_user_agent)) }, modifier = Modifier.fillMaxWidth())
        }
        OutlinedTextField(form.referer, { form.referer = it }, label = { Text("Referer") }, singleLine = true, modifier = Modifier.fillMaxWidth())
        OutlinedTextField(form.cookies, { form.cookies = it }, label = { Text("Cookie") }, maxLines = 3, modifier = Modifier.fillMaxWidth())
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            OutlinedTextField(form.authUser, { form.authUser = it }, label = { Text(stringResource(Res.string.add_auth_user)) }, singleLine = true, modifier = Modifier.weight(1f))
            OutlinedTextField(
                form.authPass, { form.authPass = it }, label = { Text(stringResource(Res.string.add_auth_pass)) }, singleLine = true,
                visualTransformation = PasswordVisualTransformation(),
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                modifier = Modifier.weight(1f),
            )
        }
        OutlinedTextField(
            form.headers, { form.headers = it },
            label = { Text(stringResource(Res.string.add_headers)) },
            placeholder = { Text("X-Token: abc") },
            minLines = 2, maxLines = 6, modifier = Modifier.fillMaxWidth(),
        )
        if (single && form.stream == null) {
            OutlinedTextField(
                form.mirrors, { form.mirrors = it },
                label = { Text(stringResource(Res.string.add_mirrors)) },
                placeholder = { Text("https://mirror.example/file.iso") },
                supportingText = { Text(stringResource(Res.string.add_mirrors_hint)) },
                minLines = 2, maxLines = 6, modifier = Modifier.fillMaxWidth(),
            )
        }
        if (single) {
            OutlinedTextField(
                value = form.checksum,
                onValueChange = { v -> form.checksum = v.trim(); form.checksumType = ChecksumType.guess(v) ?: form.checksumType },
                label = { Text(stringResource(Res.string.add_checksum)) },
                supportingText = { Text(form.checksumType?.algorithm ?: stringResource(Res.string.add_checksum_hint)) },
                singleLine = true,
                modifier = Modifier.fillMaxWidth(),
            )
        }
    }
}

/** The networks a download may use; at least one type stays checked. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun NetworkChecks(rule: NetworkRule, onChange: (NetworkRule) -> Unit) {
    val shown = listOf(NetColumn.WIFI, NetColumn.CELLULAR, NetColumn.WIRED, NetColumn.METERED)
    FlowRow {
        for (column in shown) {
            CheckRow(stringResource(columnTitle(column)), rule.allows(column)) { on ->
                val next = rule.with(column, on)
                if (next.types.isNotEmpty()) onChange(next)
            }
        }
    }
}

/** A small checkbox with its label, as in desktop dialogs. */
@Composable
fun CheckRow(title: String, checked: Boolean, onChange: (Boolean) -> Unit) {
    Row(Modifier.clickable { onChange(!checked) }.padding(end = 8.dp), verticalAlignment = Alignment.CenterVertically) {
        Checkbox(checked, onChange)
        Text(title, style = MaterialTheme.typography.bodyMedium)
    }
}

@Composable
fun ToggleRow(title: String, checked: Boolean, subtitle: String? = null, enabled: Boolean = true, onChange: (Boolean) -> Unit) {
    Row(
        Modifier.fillMaxWidth().settingAnchor(title).clickable(enabled = enabled) { onChange(!checked) }.padding(vertical = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f).padding(end = 16.dp)) {
            Text(title, style = MaterialTheme.typography.bodyLarge)
            if (subtitle != null) Text(subtitle, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        Switch(checked = checked, onCheckedChange = onChange, enabled = enabled)
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ScheduleDialog(onPicked: (Long) -> Unit, onClear: () -> Unit, onDismiss: () -> Unit) {
    val dateState = rememberDatePickerState(initialSelectedDateMillis = System.currentTimeMillis())
    var dateChosen by remember { mutableStateOf<Long?>(null) }
    val now = Calendar.getInstance()
    val timeState = rememberTimePickerState(initialHour = (now.get(Calendar.HOUR_OF_DAY) + 1) % 24, initialMinute = 0)
    if (dateChosen == null) {
        DatePickerDialog(
            onDismissRequest = onDismiss,
            confirmButton = { TextButton(onClick = { dateChosen = dateState.selectedDateMillis ?: System.currentTimeMillis() }) { Text(stringResource(Res.string.action_next)) } },
            dismissButton = { TextButton(onClick = onClear) { Text(stringResource(Res.string.action_clear)) } },
        ) { DatePicker(dateState) }
    } else {
        AlertDialog(
            onDismissRequest = onDismiss,
            title = { Text(stringResource(Res.string.add_schedule)) },
            text = { TimePicker(timeState) },
            confirmButton = {
                TextButton(onClick = {
                    val utc = Calendar.getInstance(java.util.TimeZone.getTimeZone("UTC")).apply { timeInMillis = dateChosen!! }
                    val local = Calendar.getInstance().apply {
                        set(utc.get(Calendar.YEAR), utc.get(Calendar.MONTH), utc.get(Calendar.DAY_OF_MONTH), timeState.hour, timeState.minute, 0)
                        set(Calendar.MILLISECOND, 0)
                    }
                    onPicked(local.timeInMillis)
                }) { Text(stringResource(Res.string.action_ok)) }
            },
            dismissButton = { TextButton(onClick = onDismiss) { Text(stringResource(Res.string.action_cancel)) } },
        )
    }
}

/** Container, a part and subtitles; the phone's ffmpeg copies video as it is and encodes only sound. */
@Composable
private fun OutputSection(form: AddForm, vm: MainViewModel) {
    val containers by produceState(emptyList<String>()) { value = vm.outputContainers() }
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Text(stringResource(Res.string.add_output), style = MaterialTheme.typography.labelLarge)
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            FilterChip(form.container == null, { form.container = null }, label = { Text(stringResource(Res.string.add_output_same)) })
            OutputSpec.PHONE_CONTAINERS.filter { it in containers }.forEach { c ->
                FilterChip(form.container == c, {
                    form.container = c
                    if (form.fileName.isNotBlank()) form.fileName = OutputSpec(container = c).fileName(form.fileName)
                }, label = { Text(c) })
            }
        }
        if (form.container in OutputSpec.SOUND) {
            Text(stringResource(Res.string.add_output_audio_only), style = MaterialTheme.typography.bodySmall)
        }
        if (form.container in OutputSpec.ENCODED) {
            Text(stringResource(Res.string.add_output_encodes), style = MaterialTheme.typography.bodySmall)
        }
        ToggleRow(stringResource(Res.string.add_clip), form.clipOn) { form.clipOn = it }
        if (form.clipOn) {
            if (form.clipEnd.isBlank() && form.durationMs != null) form.clipEnd = OutputSpec.formatTime(form.durationMs)
            val clip = form.clip()
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedTextField(
                    form.clipStart, { form.clipStart = it },
                    label = { Text(stringResource(Res.string.add_clip_from)) },
                    placeholder = { Text("0:00") },
                    isError = clip == null,
                    singleLine = true,
                    modifier = Modifier.weight(1f),
                )
                OutlinedTextField(
                    form.clipEnd, { form.clipEnd = it },
                    label = { Text(stringResource(Res.string.add_clip_to)) },
                    placeholder = { Text("1:30") },
                    isError = clip == null,
                    singleLine = true,
                    modifier = Modifier.weight(1f),
                )
            }
            Text(
                if (clip != null) stringResource(Res.string.add_clip_length, OutputSpec.formatTime(clip.second - clip.first))
                else stringResource(Res.string.add_clip_invalid),
                style = MaterialTheme.typography.bodySmall,
                color = if (clip == null) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Text(stringResource(Res.string.add_clip_quick), style = MaterialTheme.typography.bodySmall)
        }
        if (form.subtitleOptions.isNotEmpty() && form.container !in OutputSpec.SOUND) {
            ToggleRow(stringResource(Res.string.add_embed_subtitles), form.embedSubtitles) { form.embedSubtitles = it }
        }
        ToggleRow(stringResource(Res.string.add_drop_chapters), form.dropChapters) { form.dropChapters = it }
    }
}

private fun isZip(form: AddForm): Boolean {
    val p = form.probe ?: return false
    return form.stream == null && p.resumeSupport == ResumeSupport.SUPPORTED && p.contentLength > 0 &&
        (p.fileName.endsWith(".zip", true) || p.mimeType?.contains("zip") == true)
}

/** A ZIP's files on the server: pick some to fetch and unpack only them. */
@Composable
private fun ZipSection(form: AddForm, onList: () -> Unit) {
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(stringResource(Res.string.add_zip_title), style = MaterialTheme.typography.labelLarge, modifier = Modifier.weight(1f))
            val entries = form.zipEntries
            when {
                form.zipListing -> CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp)
                entries == null -> TextButton(onClick = onList) { Text(stringResource(Res.string.add_zip_show)) }
                else -> {
                    TextButton(onClick = { form.zipOn = entries.map { it.name }.toSet() }) { Text(stringResource(Res.string.add_zip_all)) }
                    TextButton(onClick = { form.zipOn = emptySet() }) { Text(stringResource(Res.string.add_zip_none)) }
                }
            }
        }
        val entries = form.zipEntries
        val error = form.zipError
        when {
            error != null -> Text(error, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.error)
            entries == null -> Text(stringResource(Res.string.add_zip_hint), style = MaterialTheme.typography.bodySmall)
            else -> {
                val picked = entries.filter { it.name in form.zipOn }
                Text(
                    if (picked.isEmpty() || picked.size == entries.size) stringResource(Res.string.add_zip_whole)
                    else stringResource(Res.string.add_zip_picked, picked.size, entries.size, Format.bytes(picked.sumOf { it.size })),
                    style = MaterialTheme.typography.bodySmall,
                )
                Column(Modifier.heightIn(max = 280.dp).verticalScroll(rememberScrollState())) {
                    entries.forEach { e ->
                        CheckRow("${e.name} · ${Format.bytes(e.size)}", e.name in form.zipOn) { on ->
                            form.zipOn = if (on) form.zipOn + e.name else form.zipOn - e.name
                        }
                    }
                }
            }
        }
    }
}
