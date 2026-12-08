# Devir notu

## Bitenler
- `docs/PLAN.md` — ayrıntılı plan ve uygulama sırası
- Gradle iskeleti: AGP 9.4.1 (yerleşik Kotlin), Kotlin 2.4.21, Gradle 9.6.1, Compose BOM 2026.09.00,
  compileSdk 37 (bağımlılıklar istiyor), targetSdk 36, minSdk 26
- `:engine` modülü (20/20 test: `gradlew :engine:test`)
- `:app` modülü (adım 4–8), `gradlew :app:assembleDebug` ve `:app:lintDebug` hatasız geçiyor
  - `data/` — `DownloadDb` (SQLiteOpenHelper, tek tablo), `DownloadRepository` (StateFlow, tek iş parçacıklı yazıcı),
    `Prefs` (SharedPreferences → `Settings` StateFlow)
  - `storage/` — `StorageManager`, `FileTarget` (Varsayılan / yol / kasa), `SafTarget` (belge ağacı, PFD üstünden
    konumlu yazma); `.part` → son ad, gizli klasörlere `.nomedia`, çakışmada yeniden adlandır/üzerine yaz
  - `core/` — `DownloadController` (kuyruk, eşzamanlılık, yeniden deneme, ağ bekleme, bağlantı yenileme, özet
    doğrulama, zamanlama), `NetworkMonitor`, `Scheduler` (tam zamanlı alarm)
  - `service/` — `DownloadService` (FGS `dataSync`, `onTimeout`, wake lock + Wi-Fi lock), `Notifier`,
    bildirim/zamanlama/açılış alıcıları
  - `ui/` — tema (Sistem/Açık/Koyu/AMOLED, dinamik renk, 8 vurgu, köşe), ana liste (filtre, arama, sıralama,
    çoklu seçim, pano algılama), ekle sayfası (analiz, resume uyarısı, toplu/desen, başlıklar, özet, zamanlama),
    detay (segment haritası, hız grafiği, bağlantı yenileme), ayarlar, gizli klasörleri gösteren klasör seçici
  - Manifest, izinler, paylaşım/VIEW intent'leri, FileProvider, TR (varsayılan) + EN metinler, uyarlanabilir ikon

## Sıradakiler
- Cihazda deneme: bu makinede emülatör imajı yok ve bağlı cihaz yoktu; APK hiç çalıştırılmadı.
  Öncelikli denenecekler: çok bağlantılı indirme + duraklat/sürdür, ağ kesilip gelince devam, SAF klasörüne
  yazma, gizli klasör + `.nomedia`, Android 15+ `onTimeout`, açılışta kurtarma, zamanlanmış indirme.
- Uygulama tarafı için birim testi yok (yalnızca motor test edildi).

## Notlar
- `local.properties` `sdk.dir=C:\\AndroidSDK` içerir (git'e girmez).
- Android 9 ve altında ortak klasörlere yazmak için `WRITE_EXTERNAL_STORAGE` ekleme sırasında istenir;
  Android 10'da `requestLegacyExternalStorage` kullanılır.
- Arka plandan servis başlatılamazsa (Android 12+ kısıtı ya da 15+ açılış yayını) indirmeler güvenle duraklatılır
  ve "devam etmek için dokunun" bildirimi gösterilir.
- HTTP/2 varsayılan olarak kapalı: her segment ayrı TCP bağlantısı kullansın diye (ayarlardan açılabilir).
