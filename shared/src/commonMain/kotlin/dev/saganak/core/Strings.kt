package dev.saganak.core

import kotlinx.coroutines.runBlocking
import org.jetbrains.compose.resources.PluralStringResource
import org.jetbrains.compose.resources.StringResource
import org.jetbrains.compose.resources.getPluralString
import org.jetbrains.compose.resources.getString

/** Compose dışındaki kod (günlük, bildirim, denetleyici) için metin; kaynak dosyası ilk okunduktan sonra önbellekten gelir. */
fun str(res: StringResource, vararg args: Any?): String =
    runBlocking { getString(res, *args.map { it ?: "" }.toTypedArray()) }

fun plural(res: PluralStringResource, quantity: Int, vararg args: Any?): String =
    runBlocking { getPluralString(res, quantity, *args.map { it ?: "" }.toTypedArray()) }
