package dev.saganak.core

import android.content.Context
import android.media.MediaScannerConnection
import android.net.ConnectivityManager
import android.net.Uri
import android.net.wifi.WifiManager
import android.provider.DocumentsContract
import android.system.Os
import android.system.OsConstants
import androidx.documentfile.provider.DocumentFile
import dev.saganak.core.ffi.FfiCreated
import dev.saganak.core.ffi.FfiDownload
import dev.saganak.core.ffi.FfiPython
import dev.saganak.core.ffi.FfiRequest
import dev.saganak.core.ffi.FfiTorrentProblem
import dev.saganak.core.ffi.FfiTreeEntry
import dev.saganak.core.ffi.Host
import dev.saganak.core.ffi.HostException
import dev.saganak.service.DownloadService
import dev.saganak.service.Notifier
import java.net.Inet4Address
import java.net.InetAddress
import java.net.NetworkInterface

/** What the Rust core asks of Android: notifications, staying alive, alarms and picked folders. */
class AndroidHost(
    private val context: Context,
    private val notifier: () -> Notifier,
    private val scheduler: AlarmScheduler,
    private val python: PythonFiles,
) : Host {

    private fun fail(reason: String): Nothing = throw HostException.Failed(reason)

    override fun completed(download: FfiDownload) = notifier().completed(download.toItem())
    override fun failed(download: FfiDownload) = notifier().failed(download.toItem())
    override fun reviewNeeded(download: FfiDownload, missing: Int) = notifier().reviewNeeded(download.toItem(), missing)
    override fun torrentAdded(download: FfiDownload) = notifier().torrentAdded(download.toItem())
    override fun seedingDone(download: FfiDownload) = notifier().seedingDone(download.toItem())
    override fun torrentError(download: FfiDownload, problem: FfiTorrentProblem) =
        notifier().torrentError(download.toItem(), problem)
    override fun cancelNotification(id: Long) = notifier().cancel(id)
    override fun resumeNeeded(timeout: Boolean) = notifier().resumeNeeded(timeout)
    override fun requestWaiting(request: FfiRequest, waiting: UInt) = notifier().requestWaiting(request, waiting.toInt())

    override fun keepAlive(): Boolean = DownloadService.isRunning || DownloadService.start(context)

    override fun schedule(id: Long, at: Long) = scheduler.schedule(id, at)
    override fun cancelSchedule(id: Long) = scheduler.cancel(id)

    override fun scan(path: String) {
        MediaScannerConnection.scanFile(context, arrayOf(path), null, null)
    }

    override fun scanAll(paths: List<String>) {
        MediaScannerConnection.scanFile(context, paths.toTypedArray(), null, null)
    }

    private val multicastLock by lazy {
        context.applicationContext.getSystemService(WifiManager::class.java)
            ?.createMulticastLock("saganak-local-peers")
            ?.apply { setReferenceCounted(false) }
    }

    override fun localAddress(): String? = dev.saganak.core.localAddress()

    override fun defaultGateway(): String? = runCatching {
        val connectivity = context.getSystemService(ConnectivityManager::class.java)
        connectivity.getLinkProperties(connectivity.activeNetwork)?.routes.orEmpty()
            .filter { it.isDefaultRoute }
            .firstNotNullOfOrNull { route -> (route.gateway as? Inet4Address)?.takeUnless { it.isAnyLocalAddress } }
            ?.hostAddress
    }.getOrNull()

    /** The networks this phone is a guest on are the system's; an interface of none of them is one it shares its internet over. */
    @Suppress("DEPRECATION")
    override fun onHotspot(address: String): Boolean = runCatching {
        val peer = InetAddress.getByName(address) as Inet4Address
        val connectivity = context.getSystemService(ConnectivityManager::class.java)
        val guest = connectivity.allNetworks.flatMap { network ->
            val link = connectivity.getLinkProperties(network) ?: return@runCatching false
            // A mobile network's IPv4 may run over an interface stacked on its own, named v4-….
            listOf(link.interfaceName, "v4-${link.interfaceName}")
        }
        peer.isSiteLocalAddress && NetworkInterface.getNetworkInterfaces().toList()
            .filter { it.isUp && !it.isLoopback && !it.isPointToPoint && it.name !in guest }
            .flatMap { it.interfaceAddresses }
            .any { own -> (own.address as? Inet4Address)?.isSiteLocalAddress == true && sameSubnet(own.address, peer, own.networkPrefixLength.toInt()) }
    }.getOrDefault(false)

    private fun sameSubnet(a: InetAddress, b: InetAddress, prefix: Int): Boolean {
        if (prefix !in 8..32) return false
        val bits = { ip: InetAddress -> ip.address.fold(0) { n, byte -> (n shl 8) or (byte.toInt() and 0xff) } }
        return (bits(a) xor bits(b)) ushr (32 - prefix) == 0
    }

    override fun multicast(on: Boolean) {
        runCatching { if (on) multicastLock?.acquire() else multicastLock?.release() }
    }

    private fun folder(tree: String, subDir: String?): DocumentFile {
        val root = DocumentFile.fromTreeUri(context, Uri.parse(tree))?.takeIf { it.canWrite() }
            ?: fail("No access to the folder; choose the folder again")
        if (subDir.isNullOrBlank()) return root
        return root.findFile(subDir)?.takeIf { it.isDirectory }
            ?: root.createDirectory(subDir)
            ?: fail("Could not create subfolder: $subDir")
    }

    override fun safNames(tree: String, subDir: String?): List<String> =
        folder(tree, subDir).listFiles().mapNotNull { it.name }

    override fun safCreate(tree: String, subDir: String?, name: String): String =
        folder(tree, subDir).createFile("application/octet-stream", name)?.uri?.toString() ?: fail("Could not create file: $name")

    override fun safOpen(uri: String, write: Boolean): Int {
        val pfd = try {
            context.contentResolver.openFileDescriptor(Uri.parse(uri), if (write) "rw" else "r")
        } catch (e: SecurityException) {
            fail("No access to the folder; choose the folder again")
        } catch (e: Exception) {
            fail("Could not open file: ${e.message}")
        } ?: fail("Could not open file")
        return pfd.detachFd()
    }

    override fun safExists(uri: String): Boolean =
        runCatching { DocumentFile.fromSingleUri(context, Uri.parse(uri))?.exists() == true }.getOrDefault(false)

    override fun safRename(uri: String, name: String): String {
        val renamed = try {
            DocumentsContract.renameDocument(context.contentResolver, Uri.parse(uri), name)
        } catch (e: Exception) {
            fail("Could not rename file: ${e.message}")
        }
        return (renamed ?: Uri.parse(uri)).toString()
    }

    override fun safDelete(uri: String) {
        val deleted = runCatching { DocumentsContract.deleteDocument(context.contentResolver, Uri.parse(uri)) }.getOrDefault(false)
        if (!deleted && safExists(uri)) fail("Could not delete the file")
    }

    private fun walk(tree: String, path: String, make: Boolean): DocumentFile {
        var dir = folder(tree, null)
        for (part in path.split('/').filter { it.isNotEmpty() }) {
            dir = dir.findFile(part)?.takeIf { it.isDirectory }
                ?: (if (make) dir.createDirectory(part) else null)
                ?: fail("No folder: $part")
        }
        return dir
    }

    override fun safCreatePath(tree: String, path: String): FfiCreated {
        val parent = path.substringBeforeLast('/', "")
        val name = path.substringAfterLast('/')
        val file = walk(tree, parent, make = true).createFile("application/octet-stream", name)
            ?: fail("Could not create file: $name")
        return FfiCreated(uri = file.uri.toString(), name = file.name ?: name)
    }

    override fun safListTree(tree: String, subDir: String?): List<FfiTreeEntry> {
        val resolver = context.contentResolver
        val treeUri = Uri.parse(tree)
        val start = if (subDir.isNullOrBlank()) folder(tree, null) else walk(tree, subDir, make = false)
        val out = ArrayList<FfiTreeEntry>()
        val pending = ArrayDeque(listOf(DocumentsContract.getDocumentId(start.uri) to (subDir?.trim('/') ?: "")))
        val columns = arrayOf(
            DocumentsContract.Document.COLUMN_DOCUMENT_ID,
            DocumentsContract.Document.COLUMN_DISPLAY_NAME,
            DocumentsContract.Document.COLUMN_MIME_TYPE,
        )
        while (pending.isNotEmpty()) {
            val (docId, prefix) = pending.removeFirst()
            val children = DocumentsContract.buildChildDocumentsUriUsingTree(treeUri, docId)
            resolver.query(children, columns, null, null, null)?.use { c ->
                while (c.moveToNext()) {
                    val id = c.getString(0)
                    val name = c.getString(1) ?: continue
                    val path = if (prefix.isEmpty()) name else "$prefix/$name"
                    if (c.getString(2) == DocumentsContract.Document.MIME_TYPE_DIR) {
                        pending.addLast(id to path)
                    } else {
                        out += FfiTreeEntry(path = path, uri = DocumentsContract.buildDocumentUriUsingTree(treeUri, id).toString())
                    }
                }
            }
        }
        return out
    }

    override fun safDeleteDirIfEmpty(tree: String, path: String) {
        val dir = runCatching { walk(tree, path, make = false) }.getOrNull() ?: return
        if (dir.listFiles().isEmpty()) dir.delete()
    }

    override fun safRenameDir(tree: String, path: String, name: String) {
        if (walk(tree, path.substringBeforeLast('/', ""), make = false).findFile(name) != null) fail("$name already exists")
        safRename(walk(tree, path, make = false).uri.toString(), name)
    }

    override fun safProbeSeekable(tree: String): Boolean = runCatching {
        val probe = folder(tree, null).createFile("application/octet-stream", ".saganak-probe") ?: return false
        try {
            context.contentResolver.openFileDescriptor(probe.uri, "rw")?.use { pfd ->
                Os.lseek(pfd.fileDescriptor, 4096, OsConstants.SEEK_SET) == 4096L
            } ?: false
        } finally {
            probe.delete()
        }
    }.getOrDefault(false)

    override fun safFreeSpace(tree: String): ULong? = runCatching {
        val docUri = DocumentsContract.buildDocumentUriUsingTree(Uri.parse(tree), DocumentsContract.getTreeDocumentId(Uri.parse(tree)))
        context.contentResolver.openFileDescriptor(docUri, "r")?.use { pfd ->
            Os.fstatvfs(pfd.fileDescriptor).let { (it.f_bavail * it.f_frsize).toULong() }
        }
    }.getOrNull()

    override fun preparePython(): FfiPython = try {
        python.prepare()
    } catch (e: Exception) {
        fail(e.message ?: e.javaClass.simpleName)
    }

    override fun removePython() = python.remove()
}

/** The device's IPv4 address on the local network; the Wi-Fi interface first, as a VPN may be the default one. */
fun localAddress(): String? = runCatching {
    NetworkInterface.getNetworkInterfaces().toList()
        .filter { it.isUp && !it.isLoopback && !it.isVirtual }
        .flatMap { i -> i.inetAddresses.toList().filterIsInstance<Inet4Address>().filter { it.isSiteLocalAddress }.map { i.name to it } }
        .sortedBy { (name, _) -> if (name.startsWith("wlan")) 0 else 1 }
        .firstOrNull()?.second?.hostAddress
}.getOrNull()
