package dev.saganak.core

import dev.saganak.core.ffi.FfiDownload
import dev.saganak.core.ffi.FfiLive
import dev.saganak.core.ffi.FfiMerge
import dev.saganak.core.ffi.FfiOutput
import dev.saganak.core.ffi.FfiPageSource
import dev.saganak.core.ffi.FfiProbe
import dev.saganak.core.ffi.FfiRequestOptions
import dev.saganak.core.ffi.FfiSource
import dev.saganak.core.ffi.FfiSegment
import dev.saganak.core.ffi.FfiStream
import dev.saganak.core.ffi.FfiStreamChoice
import dev.saganak.core.ffi.FfiStreamTrack
import dev.saganak.core.ffi.FfiSubtitle
import dev.saganak.core.ffi.FfiConnection
import dev.saganak.core.ffi.FfiThread
import dev.saganak.core.ffi.FfiTrack
import dev.saganak.data.DownloadItem
import dev.saganak.data.DownloadStatus
import dev.saganak.data.PageChoice
import dev.saganak.data.ErrorKind
import dev.saganak.data.NetType
import dev.saganak.data.OutputSpec
import dev.saganak.data.StorageKind
import dev.saganak.engine.ChecksumType
import dev.saganak.engine.ProbeResult
import dev.saganak.engine.RequestOptions
import dev.saganak.engine.ResumeSupport
import dev.saganak.engine.SegmentState
import dev.saganak.engine.StreamChoice
import dev.saganak.engine.StreamSegmentInfo
import dev.saganak.engine.StreamSegmentStatus
import dev.saganak.engine.StreamSourceInfo
import dev.saganak.engine.Subtitle

private inline fun <reified T : Enum<T>> enumOf(name: String?, fallback: T): T =
    name?.let { n -> enumValues<T>().firstOrNull { it.name == n } } ?: fallback

fun FfiRequestOptions.toOptions() = RequestOptions(userAgent, referer, cookies, basicAuth, headers)
fun RequestOptions.toFfi() = FfiRequestOptions(userAgent, referer, cookies, basicAuth, headers)

fun FfiSubtitle.toSubtitle() = Subtitle(url, label, language, isDefault)
fun Subtitle.toFfi() = FfiSubtitle(url, label, language, isDefault)

fun FfiStreamChoice.toChoice() = StreamChoice(video, videoBandwidth, audio, subtitles.map { it.toSubtitle() })
fun StreamChoice.toFfi() = FfiStreamChoice(video, videoBandwidth, audio, subtitles.map { it.toFfi() })

fun FfiDownload.toItem() = DownloadItem(
    id = id,
    url = url,
    finalUrl = finalUrl,
    fileName = fileName,
    userNamed = userNamed,
    mimeType = mimeType,
    totalBytes = totalBytes,
    downloadedBytes = downloadedBytes,
    status = enumOf(status, DownloadStatus.QUEUED),
    resumeSupport = enumOf(resumeSupport, ResumeSupport.UNKNOWN),
    probed = probed,
    etag = etag,
    lastModified = lastModified,
    connections = connections,
    speedLimit = speedLimit,
    avoidMetered = avoidMetered,
    avoidPublic = avoidPublic,
    allowedNetworks = allowedNetworks?.mapNotNullTo(mutableSetOf()) { n -> NetType.entries.firstOrNull { it.name == n } },
    stream = stream?.toChoice(),
    storageKind = enumOf(storageKind, StorageKind.DEFAULT),
    dirRef = dirRef,
    subDir = subDir,
    categorySubfolder = categorySubfolder,
    ownFolder = ownFolder,
    partRef = partRef,
    fileRef = fileRef,
    segments = progressState,
    options = options.toOptions(),
    checksumType = checksumType?.let { t -> ChecksumType.entries.firstOrNull { it.name == t } },
    checksumExpected = checksumExpected,
    checksumActual = checksumActual,
    errorKind = errorKind?.let { enumOf(it, ErrorKind.UNKNOWN) },
    errorMessage = errorMessage,
    scheduledAt = scheduledAt,
    createdAt = createdAt,
    finishedAt = finishedAt,
    deletedAt = deletedAt.takeIf { it > 0 },
    activeMs = activeMs,
    mirrors = mirrors,
    queue = queue,
    output = output.toSpec(),
    zipPick = zipPick,
    page = page?.let { PageChoice(it.video, it.audio, it.subtitles, it.height?.toInt(), it.vcodec) },
    torrent = torrent,
    fromDevice = fromDevice,
    waitsForDevice = waitsForDevice,
    offerEnded = offerEnded,
    borrowedFrom = borrowedFrom,
)

fun FfiOutput.toSpec() = OutputSpec(
    container = container,
    audioBitrate = audioBitrate?.toInt(),
    clipStartMs = clipStartMs?.toLong(),
    clipEndMs = clipEndMs?.toLong(),
    precise = precise,
    separateSubtitles = separateSubtitles,
    dropChapters = dropChapters,
    coverUrl = coverUrl,
)

fun OutputSpec.toFfi() = FfiOutput(
    container = container,
    audioBitrate = audioBitrate?.toUInt(),
    clipStartMs = clipStartMs?.toULong(),
    clipEndMs = clipEndMs?.toULong(),
    precise = precise,
    separateSubtitles = separateSubtitles,
    dropChapters = dropChapters,
    coverUrl = coverUrl,
)

fun DownloadItem.toFfi() = FfiDownload(
    id = id,
    url = url,
    finalUrl = finalUrl,
    fileName = fileName,
    userNamed = userNamed,
    mimeType = mimeType,
    totalBytes = totalBytes,
    downloadedBytes = downloadedBytes,
    status = status.name,
    resumeSupport = resumeSupport.name,
    probed = probed,
    etag = etag,
    lastModified = lastModified,
    connections = connections,
    speedLimit = speedLimit,
    avoidMetered = avoidMetered,
    avoidPublic = avoidPublic,
    allowedNetworks = allowedNetworks?.map { it.name },
    stream = stream?.toFfi(),
    storageKind = storageKind.name,
    dirRef = dirRef,
    subDir = subDir,
    categorySubfolder = categorySubfolder,
    ownFolder = ownFolder,
    partRef = partRef,
    fileRef = fileRef,
    progressState = segments,
    options = options.toFfi(),
    checksumType = checksumType?.name,
    checksumExpected = checksumExpected,
    checksumActual = checksumActual,
    errorKind = errorKind?.name,
    errorMessage = errorMessage,
    scheduledAt = scheduledAt,
    createdAt = createdAt,
    finishedAt = finishedAt,
    deletedAt = deletedAt ?: 0,
    activeMs = activeMs,
    mirrors = mirrors,
    queue = queue,
    torrent = torrent,
    output = output.toFfi(),
    zipPick = zipPick,
    page = page?.let { FfiPageSource(it.video, it.audio, it.subtitles, it.height?.toUInt(), it.vcodec) },
    fromDevice = fromDevice,
    waitsForDevice = waitsForDevice,
    offerEnded = offerEnded,
    borrowedFrom = borrowedFrom,
)

private fun FfiSegment.toSegment() = SegmentState(start, end, position)

private fun FfiThread.toThread() = ThreadStats(
    segment = segment.toSegment(),
    speed = speed,
    state = enumOf(state, ThreadState.IDLE),
    error = error,
    retryAt = if (retryInMs > 0) System.currentTimeMillis() + retryInMs else 0,
    worker = worker,
    source = source,
)

private fun List<FfiSource>.toSources() = mapIndexed { i, s ->
    val same = { o: FfiSource -> !o.removed && o.host == s.host }
    FileSource(
        name = if (count(same) > 1) "${s.host} (${take(i + 1).count(same)})" else s.host,
        connections = s.connections,
        downloaded = s.downloaded,
        speed = s.speed,
        limit = s.limit,
        unused = s.unused,
        removed = s.removed,
        error = s.error,
    )
}

private fun FfiConnection.toConnection() = StreamConnection(
    track = track,
    segment = segment,
    segments = segments,
    received = received,
    expected = expected,
    speed = speed,
    state = enumOf(state, ThreadState.IDLE),
    parts = parts,
)

private fun FfiMerge.toMerge() = MergeProgress(
    stage = enumOf(stage, MergeStage.JOINING),
    stages = stages.map { enumOf(it, MergeStage.JOINING) },
    done = done,
    total = total,
    speed = speed,
    eta = eta,
    elapsedMs = elapsedMs,
    outputBytes = outputBytes,
    factor = factor,
    audioTracks = audioTracks,
    subtitles = subtitles,
)

fun FfiLive.toLive() = LiveStats(
    downloaded = downloaded,
    total = total,
    speed = speed,
    eta = eta,
    connections = connections,
    segments = segments.map { it.toSegment() },
    history = history,
    threads = threads.map { it.toThread() },
    serverLimit = serverLimit,
    rangeThrottled = rangeThrottled,
    merge = merge?.toMerge(),
    recordingMs = recordingMs,
    average = average,
    activeMs = activeMs,
    streamConnections = streamConnections.map { it.toConnection() },
    trackParts = trackParts.map { it.done to it.segments },
    sources = sources.toSources(),
)

fun FfiProbe.toProbe(requestUrl: String) = ProbeResult(
    requestUrl = requestUrl,
    finalUrl = finalUrl,
    httpCode = 200,
    contentLength = contentLength,
    resumeSupport = enumOf(resumeSupport, ResumeSupport.UNKNOWN),
    fileName = fileName,
    mimeType = mimeType,
    etag = etag,
    lastModified = lastModified,
    contentEncoding = contentEncoding,
    userAgent = userAgent,
    droppedReferer = droppedReferer,
    addedReferer = addedReferer,
)

/** A track of a stream as the add screen shows it; [duration] in seconds. */
data class StreamTrackInfo(
    val name: String?,
    val language: String?,
    val bandwidth: Long,
    val resolution: String?,
    val duration: Double,
    val segments: Int,
)

/** A stream link's video, separate audio tracks and subtitles, as the add screen shows it. */
data class StreamInfo(
    val video: StreamTrackInfo,
    val audio: List<StreamTrackInfo>,
    val dash: Boolean,
    val extension: String,
    val audioOptions: List<String>,
    val subtitleOptions: List<Subtitle>,
    val canMux: Boolean,
)

private fun FfiTrack.toTrack() = StreamTrackInfo(name, language, bandwidth, resolution, durationMs / 1000.0, segments)

fun FfiStream.toInfo() = StreamInfo(
    video = video.toTrack(),
    audio = audio.map { it.toTrack() },
    dash = dash,
    extension = extension,
    audioOptions = audioOptions,
    subtitleOptions = subtitleOptions.map { it.toSubtitle() },
    canMux = canMux,
)

fun FfiStreamTrack.toView() = StreamTrackView(
    audio = audio,
    name = name,
    language = language,
    segments = segments.map {
        StreamSegmentInfo(it.index, it.start, it.duration, enumOf(it.status, StreamSegmentStatus.PENDING), it.bytes, it.error, it.source)
    },
    sources = sources.map {
        StreamSourceInfo(it.host, it.segments, it.bytes, it.active, it.refused, it.errors, it.lastError, it.waitingMs, it.limit, it.intervalMs)
    },
)
