package dev.saganak

import android.app.LocaleManager
import android.content.Context
import android.content.res.Configuration
import android.content.res.Resources
import android.os.Build
import android.os.LocaleList

/** The app's own language: Android keeps it from 13 on, the app itself before that. */
object AppLanguage {
    private const val KEY = "tag"

    private val systemKeepsIt = Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU

    private fun saved(context: Context) = context.getSharedPreferences("language", Context.MODE_PRIVATE)

    /** The chosen language's tag; empty when the system's is used. */
    fun chosen(context: Context): String =
        if (systemKeepsIt) context.getSystemService(LocaleManager::class.java).applicationLocales.let { if (it.isEmpty) "" else it[0].toLanguageTag() }
        else saved(context).getString(KEY, null).orEmpty()

    /** True when the screens have to be made again for the new language, which Android does by itself from 13 on. */
    fun choose(context: Context, tag: String): Boolean {
        if (tag == chosen(context)) return false
        if (systemKeepsIt) {
            context.getSystemService(LocaleManager::class.java).applicationLocales = LocaleList.forLanguageTags(tag)
            return false
        }
        saved(context).edit().putString(KEY, tag).apply()
        LocaleList.setDefault(locales(tag))
        return true
    }

    private fun locales(tag: String): LocaleList =
        if (tag.isEmpty()) Resources.getSystem().configuration.locales else LocaleList.forLanguageTags(tag)

    /** [base] in the chosen language, before Android 13. */
    fun wrap(base: Context): Context {
        if (systemKeepsIt) return base
        val tag = chosen(base)
        val locales = locales(tag)
        LocaleList.setDefault(locales)
        if (tag.isEmpty()) return base
        return base.createConfigurationContext(Configuration().apply { fontScale = 0f; setLocales(locales) })
    }

    /** The language everything is written in now. */
    fun current(): String = LocaleList.getDefault()[0].toLanguageTag()
}
