package dev.saganak.core

import dev.saganak.engine.SegmentState
import dev.saganak.engine.StreamSegmentInfo
import dev.saganak.engine.StreamSourceInfo

/** A track on the Stream Management screen: the video or an audio track named [name]/[language]. */
data class StreamTrackView(
    val audio: Boolean,
    val name: String?,
    val language: String?,
    val segments: List<StreamSegmentInfo>,
    val sources: List<StreamSourceInfo> = emptyList(),
)

/** Live (non-persistent) statistics of a running download. */
data class LiveStats(
    val downloaded: Long,
    val total: Long,
    val speed: Long,
    val eta: Long,
    val connections: Int,
    val segments: List<SegmentState>,
    val history: List<Long>,
    val threads: List<ThreadStats> = emptyList(),
    /** If the server refuses extra connections, the number it allows; else 0. */
    val serverLimit: Int = 0,
    val rangeThrottled: Boolean = false,
    val merge: MergeProgress? = null,
    /** Recorded milliseconds of a live broadcast; -1 for other downloads. */
    val recordingMs: Long = -1,
    /** Average speed over the time spent downloading; 0 until known. */
    val average: Long = 0,
    /** Time spent downloading over every session. */
    val activeMs: Long = 0,
    /** A stream's connections, one per place in its pool. */
    val streamConnections: List<StreamConnection> = emptyList(),
    /** Each track's segments: done and total. */
    val trackParts: List<Pair<Int, Int>> = emptyList(),
    /** The servers a file comes from, the link's first. */
    val sources: List<FileSource> = emptyList(),
) {
    /** The servers still in use, when there is more than one. */
    val severalSources get() = sources.filterNot { it.removed }.takeIf { it.size > 1 }.orEmpty()

    val recording get() = recordingMs >= 0
}

enum class MergeStage { JOINING, SUBTITLES, MUXING, FINALIZING, SAVING }

/**
 * Progress of turning a finished stream into its file, through [stages]; [step] is the current one's number from 1. [done] and [total] are bytes, except for
 * [MergeStage.MUXING] where they are milliseconds of media written; [speed] is bytes per second, [eta] seconds (-1 if
 * unknown), [factor] how many times faster than real time ffmpeg works.
 */
data class MergeProgress(
    val stage: MergeStage,
    val stages: List<MergeStage>,
    val done: Long,
    val total: Long,
    val speed: Long,
    val eta: Long,
    val elapsedMs: Long,
    val outputBytes: Long = 0,
    val factor: Double = 0.0,
    val audioTracks: Int = 0,
    val subtitles: Int = 0,
) {
    val step: Int get() = stages.indexOf(stage) + 1
}

enum class ThreadState { RECEIVING, CONNECTING, REFUSED, IDLE, DONE }

/** One connection's segment, progress and speed. */
data class ThreadStats(
    val segment: SegmentState,
    val speed: Long,
    val state: ThreadState,
    val error: String? = null,
    val retryAt: Long = 0,
    val worker: Int = -1,
    /** Its index in [LiveStats.sources]; -1 when unknown. */
    val source: Int = -1,
)

/** One of the servers a file comes from; [name] is its host, numbered when several share it. */
data class FileSource(
    val name: String,
    val connections: Int,
    val downloaded: Long,
    val speed: Long,
    /** The connections it allows; 0 when unknown. */
    val limit: Int,
    /** Given up, or left alone for a while. */
    val unused: Boolean,
    val removed: Boolean,
    val error: String?,
)

/** One connection of a stream download: [segment] (from 1) of [segments] in track [track] (from 0). */
data class StreamConnection(
    val track: Int,
    val segment: Int,
    val segments: Int,
    val received: Long,
    /** -1 when unknown. */
    val expected: Long,
    val speed: Long,
    /** RECEIVING, CONNECTING (no data for a while) or IDLE (waiting for a segment). */
    val state: ThreadState,
    /** Segments it has downloaded so far. */
    val parts: Int = 0,
)

sealed interface RefreshResult {
    data object Ok : RefreshResult
    data class SizeMismatch(val expected: Long, val actual: Long) : RefreshResult
    data object FileChanged : RefreshResult
    data class Error(val message: String) : RefreshResult
}
