package dev.saganak.data

import java.io.File
import java.nio.file.AtomicMoveNotSupportedException
import java.nio.file.Files
import java.nio.file.StandardCopyOption
import java.util.Properties

interface KeyValueStore {
    fun getString(key: String, default: String?): String?
    fun getInt(key: String, default: Int): Int
    fun getLong(key: String, default: Long): Long
    fun getBoolean(key: String, default: Boolean): Boolean
    fun edit(block: Editor.() -> Unit)

    interface Editor {
        fun putString(key: String, value: String?)
        fun putInt(key: String, value: Int)
        fun putLong(key: String, value: Long)
        fun putBoolean(key: String, value: Boolean)
    }
}

/** Ayarları düz bir `.properties` dosyasında tutar; her düzenleme dosyayı bütün olarak yeniden yazar. */
class PropertiesStore(private val file: File) : KeyValueStore {

    private val props = Properties().apply { if (file.isFile) file.inputStream().use { load(it) } }

    override fun getString(key: String, default: String?): String? = synchronized(props) { props.getProperty(key) ?: default }
    override fun getInt(key: String, default: Int): Int = getString(key, null)?.toIntOrNull() ?: default
    override fun getLong(key: String, default: Long): Long = getString(key, null)?.toLongOrNull() ?: default
    override fun getBoolean(key: String, default: Boolean): Boolean = getString(key, null)?.toBooleanStrictOrNull() ?: default

    override fun edit(block: KeyValueStore.Editor.() -> Unit) = synchronized(props) {
        object : KeyValueStore.Editor {
            override fun putString(key: String, value: String?) {
                if (value == null) props.remove(key) else props.setProperty(key, value)
            }
            override fun putInt(key: String, value: Int) = putString(key, value.toString())
            override fun putLong(key: String, value: Long) = putString(key, value.toString())
            override fun putBoolean(key: String, value: Boolean) = putString(key, value.toString())
        }.block()
        file.parentFile?.mkdirs()
        val tmp = File(file.path + ".tmp")
        tmp.outputStream().use { props.store(it, null) }
        try {
            Files.move(tmp.toPath(), file.toPath(), StandardCopyOption.REPLACE_EXISTING, StandardCopyOption.ATOMIC_MOVE)
        } catch (e: AtomicMoveNotSupportedException) {
            Files.move(tmp.toPath(), file.toPath(), StandardCopyOption.REPLACE_EXISTING)
        }
        Unit
    }
}
