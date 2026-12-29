package dev.saganak.core

import dev.saganak.core.ffi.FfiRelease
import dev.saganak.core.ffi.FfiVersionNotes

/** How far an offered update is. */
sealed interface UpdateStage {
    data object Idle : UpdateStage
    data class Downloading(val percent: Int) : UpdateStage
    data class Failed(val message: String) : UpdateStage

    /** The file is there, but Android has to let Sağanak install it first. */
    data class Allow(val path: String) : UpdateStage

    /** The file is there; [opens] while the installer still has to be shown by itself. */
    data class Ready(val path: String, val opens: Boolean) : UpdateStage
}

/** A newer release or build with an APK, and what is new in it. */
data class UpdateOffer(
    val release: FfiRelease,
    val notes: List<FfiVersionNotes>,
    /** How many changes a Latest Build brings; null when that isn't known. */
    val changes: Int?,
    val stage: UpdateStage = UpdateStage.Idle,
) {
    /** Whether another offer may take its place unasked. */
    val replaceable: Boolean get() = stage is UpdateStage.Idle || stage is UpdateStage.Failed
}
