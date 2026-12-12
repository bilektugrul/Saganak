package dev.saganak.data

import dev.saganak.engine.ChecksumType
import dev.saganak.engine.FileCategory
import dev.saganak.engine.FileNames
import dev.saganak.engine.RequestOptions
import dev.saganak.engine.ResumeSupport
import dev.saganak.engine.SegmentState
import dev.saganak.engine.StreamChoice

enum class DownloadStatus {
    QUEUED, SCHEDULED, CONNECTING, DOWNLOADING, WAITING_NETWORK, VERIFYING, MERGING, PAUSED, COMPLETED, FAILED,

    /** Akışın inemeyen parçaları var; kullanıcı kontrol edip birleştirmeyi onaylamalı. */
    REVIEW;

    val isRunning: Boolean get() = this == CONNECTING || this == DOWNLOADING || this == WAITING_NETWORK || this == VERIFYING || this == MERGING
    val isPending: Boolean get() = this == QUEUED || this == SCHEDULED
    val canResume: Boolean get() = this == PAUSED || this == FAILED || this == REVIEW
    val canPause: Boolean get() = isRunning || isPending
}

enum class ErrorKind {
    NETWORK, LINK_EXPIRED, HTTP, FILE_CHANGED, RESUME_UNSUPPORTED, STORAGE, CHECKSUM_MISMATCH,
    SYSTEM_TIMEOUT, BACKGROUND_RESTRICTED, CHALLENGE, UNKNOWN,
}

enum class StorageKind { DEFAULT, PATH, SAF, VAULT }

data class DownloadItem(
    val id: Long = 0,
    val url: String,
    val finalUrl: String? = null,
    val fileName: String,
    val userNamed: Boolean = false,
    val mimeType: String? = null,
    val totalBytes: Long = -1,
    val downloadedBytes: Long = 0,
    val status: DownloadStatus = DownloadStatus.QUEUED,
    val resumeSupport: ResumeSupport = ResumeSupport.UNKNOWN,
    val probed: Boolean = false,
    val etag: String? = null,
    val lastModified: String? = null,
    val connections: Int = 8,
    val speedLimit: Long = 0,
    /** Sayaçlı bağlantıda indirme yapılmaz; ayarlardaki kurala eklenir. */
    val avoidMetered: Boolean = false,
    /** İndirmenin kendi bağlantı kuralı; null ise ayarlardaki kural geçerlidir. */
    val allowedNetworks: Set<NetType>? = null,
    /** Akışta seçilen kalite, ses izleri ve gömülecek altyazılar; null ise en iyi kalite ve tüm ses izleri. */
    val stream: StreamChoice? = null,
    val storageKind: StorageKind = StorageKind.DEFAULT,
    val dirRef: String? = null,
    val subDir: String? = null,
    val categorySubfolder: Boolean = false,
    val partRef: String? = null,
    val fileRef: String? = null,
    val segments: String? = null,
    val options: RequestOptions = RequestOptions(),
    val checksumType: ChecksumType? = null,
    val checksumExpected: String? = null,
    val checksumActual: String? = null,
    val errorKind: ErrorKind? = null,
    val errorMessage: String? = null,
    val scheduledAt: Long = 0,
    val createdAt: Long = System.currentTimeMillis(),
    val finishedAt: Long = 0,
    /** Bağlantı kurulu geçen toplam süre; duraklatmalar dahil değil. */
    val activeMs: Long = 0,
) {
    val category: FileCategory get() = FileNames.categoryOf(fileName, mimeType)
    val segmentStates: List<SegmentState> get() = SegmentState.decodeAll(segments)
    val progress: Float get() = if (totalBytes > 0) (downloadedBytes.toFloat() / totalBytes).coerceIn(0f, 1f) else 0f
    val checksumVerified: Boolean? get() =
        if (checksumExpected.isNullOrBlank() || checksumActual == null) null
        else checksumExpected.trim().equals(checksumActual, ignoreCase = true)
}
