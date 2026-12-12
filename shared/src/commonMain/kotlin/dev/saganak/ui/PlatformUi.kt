package dev.saganak.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.staticCompositionLocalOf
import dev.saganak.data.DownloadItem
import dev.saganak.data.StorageKind
import org.jetbrains.compose.resources.StringResource
import java.io.File

/** Bot doğrulamasının sonucu: yönlenilen asıl dosya adresi, çerezler ve tarayıcı kimliği. */
data class VerifyResult(val url: String?, val cookies: String, val userAgent: String)

/** Ayarlarda gösterilen bir sistem izni; [request] izni ister ya da ilgili sistem ekranını açar. */
class PermissionInfo(val title: StringResource, val description: StringResource, val granted: Boolean, val request: () -> Unit)

/** Ortak ekranların işletim sisteminden istedikleri. */
interface PlatformUi {
    val appVersion: String
    val dynamicColorAvailable: Boolean
    /** Uygulama dili sistemden ayrı seçilebiliyor mu. */
    val languageSelectable: Boolean
    /** Ayarlarda "İzinler" bölümü gösterilsin mi. */
    val hasSystemPermissions: Boolean

    /** Fareli masaüstü: sağ tık bağlam menüsü açar, uzun basmanın yerini tutmaz. */
    val desktop: Boolean get() = false

    /** Seçili dil etiketi ("tr", "en"); sistem dili kullanılıyorsa boş. */
    fun currentLanguage(): String
    fun setLanguage(tag: String)

    fun open(item: DownloadItem)
    fun share(item: DownloadItem)
    fun copy(text: String)
    fun toast(text: String)
    fun clipboardText(): String?
    fun shareLog(file: File)

    fun describeLocation(kind: StorageKind, dirRef: String?): String
    fun resolveDirRef(kind: StorageKind, configured: String?, hideDefault: Boolean): String?

    /** [tick] her değiştiğinde (ör. sistem ayarlarından dönünce) izin durumları yeniden okunur. */
    @Composable
    fun notificationPermission(tick: Int): PermissionInfo?

    @Composable
    fun systemPermissions(tick: Int): List<PermissionInfo>

    /** Eklemeden önce gereken depolama iznini ister; verilince ya da gerekmiyorsa hemen ikinci parametreyi çalıştırır. */
    @Composable
    fun rememberStorageAccess(): (StorageKind, () -> Unit) -> Unit

    @Composable
    fun LocationChooser(hideDefault: Boolean, onChosen: (StorageKind, String?) -> Unit, onDismiss: () -> Unit)

    @Composable
    fun VerifyDialog(url: String, onResult: (VerifyResult) -> Unit, onDismiss: () -> Unit)

    /** Bilgisayardaki eklentiden yerel ağ üzerinden bağlantı alınabilir mi. */
    val linkReceiverSupported: Boolean get() = false

    /** Eklentiye girilecek "adres:kapı"; alıcı çalışmıyorsa ya da Wi-Fi yoksa null. */
    fun linkReceiverAddress(): String? = null

    fun linkReceiverCode(): String = ""

    fun renewLinkReceiverCode(): String = ""

    /** Tarayıcı eklentisinin uygulamaya ulaşıp ulaşamayacağı; bu platformda eklenti yoksa null. */
    fun browserLinkOk(): Boolean? = null

    /** Eklentinin uygulamayı bulması için gereken kaydı yeniden yazar. */
    fun repairBrowserLink(): Boolean = false
}

val LocalPlatformUi = staticCompositionLocalOf<PlatformUi> { error("PlatformUi sağlanmadı") }
