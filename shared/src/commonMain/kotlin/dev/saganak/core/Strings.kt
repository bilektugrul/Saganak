package dev.saganak.core

import kotlinx.coroutines.runBlocking
import org.jetbrains.compose.resources.PluralStringResource
import org.jetbrains.compose.resources.StringResource
import org.jetbrains.compose.resources.getPluralString
import org.jetbrains.compose.resources.getString

/** Text for code outside Compose (log, notifications, controller); comes from a cache after the resource file is first read. */
fun str(res: StringResource, vararg args: Any?): String =
    runBlocking { getString(res, *args.map { it ?: "" }.toTypedArray()) }

fun plural(res: PluralStringResource, quantity: Int, vararg args: Any?): String =
    runBlocking { getPluralString(res, quantity, *args.map { it ?: "" }.toTypedArray()) }
