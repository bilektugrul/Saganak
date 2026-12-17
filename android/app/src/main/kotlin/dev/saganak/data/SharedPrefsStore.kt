package dev.saganak.data

import android.content.SharedPreferences
import androidx.core.content.edit

class SharedPrefsStore(private val sp: SharedPreferences) : KeyValueStore {

    override fun getString(key: String, default: String?): String? = sp.getString(key, default)
    override fun getInt(key: String, default: Int): Int = sp.getInt(key, default)
    override fun getLong(key: String, default: Long): Long = sp.getLong(key, default)
    override fun getBoolean(key: String, default: Boolean): Boolean = sp.getBoolean(key, default)

    override fun edit(block: KeyValueStore.Editor.() -> Unit) = sp.edit {
        val editor = this
        object : KeyValueStore.Editor {
            override fun putString(key: String, value: String?) { editor.putString(key, value) }
            override fun putInt(key: String, value: Int) { editor.putInt(key, value) }
            override fun putLong(key: String, value: Long) { editor.putLong(key, value) }
            override fun putBoolean(key: String, value: Boolean) { editor.putBoolean(key, value) }
        }.block()
    }
}
