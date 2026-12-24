package dev.saganak.core

import android.content.Context
import android.system.Os
import dev.saganak.core.ffi.FfiPython
import java.io.File
import java.io.IOException
import java.security.KeyStore
import java.util.Base64

/** The Python and QuickJS that come with the app. Nothing is unpacked before yt-dlp is installed. */
class PythonFiles(private val context: Context) {
    private val libraries = File(context.applicationInfo.nativeLibraryDir)
    private val launcher = File(libraries, "libsaganak_python.so")
    private val quickjs = File(libraries, "libsaganak_qjs.so")
    private val root = File(context.noBackupFilesDir, "helpers/python")
    private val certificates = File(root, "cacert.pem")

    val available: Boolean by lazy { launcher.canExecute() && quickjs.canExecute() }

    @Synchronized
    fun prepare(): FfiPython {
        val id = asset("id.txt").use { it.readBytes() }.decodeToString().trim()
        val dir = File(root, id)
        val stamp = File(dir, "stamp")
        // The library folder changes with every update of the app, and the links in the modules folder point there.
        if (!stamp.isFile || stamp.readText() != libraries.path) unpack(dir)
        if (System.currentTimeMillis() - certificates.lastModified() > WEEK) writeCertificates()
        return FfiPython(
            launcher = launcher.path,
            stdlib = File(dir, "stdlib.zip").path,
            modules = File(dir, "modules").path,
            script = File(dir, "run.py").path,
            quickjs = quickjs.path,
            libraryDir = libraries.path,
            certificates = certificates.path,
        )
    }

    @Synchronized
    fun remove() {
        root.deleteRecursively()
    }

    private fun asset(name: String) = context.assets.open("python/$name")

    private fun unpack(dir: File) {
        root.deleteRecursively()
        val part = File(root, "${dir.name}.part")
        val modules = File(part, "modules").apply { mkdirs() }
        for ((from, to) in listOf("stdlib.bin" to "stdlib.zip", "run.py" to "run.py")) {
            asset(from).use { input -> File(part, to).outputStream().use { input.copyTo(it) } }
        }
        libraries.listFiles { file -> file.name.startsWith(MODULE) }.orEmpty().forEach {
            Os.symlink(it.path, File(modules, it.name.removePrefix(MODULE)).path)
        }
        File(part, "stamp").writeText(libraries.path)
        if (!part.renameTo(dir)) throw IOException("Could not unpack Python")
    }

    /** The system's own certificates; the ones a person added stay out, as in the rest of the app. */
    private fun writeCertificates() {
        val store = KeyStore.getInstance("AndroidCAStore").apply { load(null) }
        val encoder = Base64.getMimeEncoder(64, "\n".toByteArray())
        val part = File(root, "cacert.pem.part")
        part.bufferedWriter().use { out ->
            for (alias in store.aliases()) {
                if (!alias.startsWith("system:")) continue
                val certificate = store.getCertificate(alias) ?: continue
                out.write("-----BEGIN CERTIFICATE-----\n${encoder.encodeToString(certificate.encoded)}\n-----END CERTIFICATE-----\n")
            }
        }
        if (!part.renameTo(certificates)) throw IOException("Could not write the certificates")
    }

    private companion object {
        const val MODULE = "libpymod-"
        const val WEEK = 7 * 24 * 3600_000L
    }
}
