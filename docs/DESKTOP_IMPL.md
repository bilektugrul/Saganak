# Sağanak Masaüstü ve Firefox Eklentisi — Uygulama Planı

Ürün planı: [DESKTOP.md](DESKTOP.md). Her adımın sonunda Android uygulaması derlenir, `:engine` testleri geçer
ve uygulama telefonda çalışır durumda kalır; adımlar ayrı ayrı commit edilir.

## Masaüstü

### M1 — Masaüstü iskeleti
* `libs.versions.toml`: Compose Multiplatform 1.13.0 eklentisi (`org.jetbrains.compose`), `compose.desktop`.
* `:desktop` modülü (Kotlin JVM + Compose Desktop), `:engine`'e bağlı.
* `Main.kt`: pencere, Material 3 tema (Android temasının renkleri ve vurguları), gezinme çubuğu,
  iki bölmeli boş düzen (liste / ayrıntı).
* Doğrulama: `:desktop:compileKotlin`, `:desktop:run` ile pencere açılıyor.

### M2 — `:shared` modülü ve saf Kotlin kodu
* KMP modülü: `androidLibrary` (AGP 9 KMP eklentisi `com.android.kotlin.multiplatform.library`) ve
  `jvm("desktop")` hedefleri; `commonMain` `:engine`'e bağlı.
* Taşınanlar (Android bağımlılığı yok): `DownloadItem`, `ErrorKind`, `StorageKind`, `DownloadStatus`,
  `Stats` hesapları, `Format`, tema renkleri.
* `:app` ve `:desktop` `:shared`'e bağlanır.
* Doğrulama: Android release derlemesi, telefonda açılış ve bir indirme.

### M3 — Metinler
* `app/src/main/res/values*/strings.xml` → `shared/src/commonMain/composeResources/values*/strings.xml`
  (`values` Türkçe kalır, `values-en` İngilizce).
* Arayüzde `stringResource(R.string.x)` → `stringResource(Res.string.x)`; plural'lar `pluralStringResource`.
* Compose dışı kod (`Logger`, `Notifier`, `DownloadController`): `getString(Res.string.x)` askıya alınan
  fonksiyon; Logger metni yazıcı iş parçacığında çözer.
* Android'e özel kalanlar (uygulama adı, bildirim kanalı adları, manifest etiketleri) `app/res` içinde kalır.
* Doğrulama: iki dilde ekranlar, günlük metinleri.

### M4 — Veritabanı
* `androidx.sqlite:sqlite-bundled` + `SQLiteDriver`; `DownloadDb`, `LogDb`, `StatsDb` `SQLiteConnection` API'siyle
  yeniden yazılır, şema ve dosya adları aynı kalır.
* `DatabaseFactory`: Android'de `context.getDatabasePath(name)`, masaüstünde uygulama veri klasörü.
* Doğrulama: telefonda var olan indirmeler, günlükler ve istatistikler güncellemeden sonra yerinde.

### M5 — Ayarlar ve denetleyici
* `KeyValueStore` arayüzü; `Prefs` ortak koda (Android: SharedPreferences, masaüstü: Properties dosyası).
* `DownloadController`, `Logger`, `Stats`, `DownloadRepository` `commonMain`'e; Android'e bağlı kısımlar
  arayüzlerin arkasına: `StorageProvider`, `Notifications`, `NetworkMonitor`, `Scheduler`, `KeepAlive`.
* Doğrulama: Android'de indirme, duraklat/sürdür, ağ kopması, zamanlanmış indirme.

### M6 — Ortak arayüz
* `MainScreen`, `DetailScreen`, `AddSheet`, `SettingsScreen`, `StatsScreen`, `LogScreen` ve ortak bileşenler
  `commonMain`'e. Android'e özel parçalar (SAF klasör seçici, WebView doğrulaması, paylaş/aç) arayüz ya da
  `expect` ile platforma bırakılır.
* `MainViewModel` → ortak `AppState` (masaüstünde ViewModel yok).
* Doğrulama: Android'de tüm ekranlar eskisi gibi.

### M7 — Masaüstü uygulaması
* Platform uygulamaları: dosya sistemi depolama, tepsi bildirimi, ağ izleme, zamanlayıcı, dosyayı aç /
  klasörde göster.
* Düzen: gezinme çubuğu, iki bölmeli liste/ayrıntı, ekle diyaloğu.
* Masaüstü etkileşimleri: sağ tık menüsü, kısayollar, çoklu seçim, sürükle-bırak, tepsi menüsü, kapatınca
  tepside çalışma, tek örnek kilidi.
* Doğrulama: Windows'ta gerçek indirme, duraklat/sürdür, uygulamayı kapatıp açınca devam.

### M8 — Tarayıcı köprüsü
* Tek örnek kilidi + yerel soket sunucusu (`127.0.0.1`, rastgele port ve anahtar `<veri klasörü>/ipc.json`).
* `--native-host` modu: stdin/stdout'tan native messaging çerçeveleri (4 bayt uzunluk + JSON) okur, çalışan
  uygulamaya iletir; uygulama kapalıysa başlatır.
* Host kaydı: Windows kayıt defteri, macOS/Linux JSON dosyası; ayarlarda "Firefox bağlantısını onar".
* Gelen `add` istekleri ekle diyaloğunda toplu liste olarak açılır.
* Doğrulama: eklentiden gönderilen 1 ve 50 öğe; uygulama kapalıyken gönderim.

### M9 — Paketleme
* `nativeDistributions`: `.msi` (Windows), `.dmg`, `.deb`; ikon, sürüm, kurulumda host kaydı.
* GitHub sürümüne masaüstü paketleri eklenir.

### M10 — Cloudflare doğrulaması (masaüstü)
* KCEF ile doğrulama penceresi; Chromium ilk kullanımda indirilir.

## Firefox eklentisi (`browser/firefox`)

### E1 — Yakalama ve liste
* `manifest.json` (MV3, `browser_specific_settings.gecko.id = saganak@dev.saganak`).
* `content.js`: sayfa taraması (img/srcset/picture, video/audio/source, bağlantılar, tembel yükleme
  nitelikleri, CSS arka planları, meta etiketleri, JSON-LD, Shadow DOM), `MutationObserver`, tüm çerçeveler.
* `background.js`: `webRequest.onHeadersReceived` ile ağdan medya ve akış (HLS/DASH) yakalama, sekme başına
  liste, rozet sayısı, adres ayıklama ve tekrar eleme, boyut için `HEAD` (sınırlı eşzamanlılık).
* `inject.js` (sayfa bağlamı, `document_start`): `URL.createObjectURL`, `MediaSource.addSourceBuffer`,
  `SourceBuffer.appendBuffer`, `fetch` ve `XMLHttpRequest` sarılır; `blob:` videonun hangi manifest ve parçalardan
  beslendiği bulunur. `manifest.js`: HLS/DASH kaliteleri, ses/altyazı izleri, süre, tahmini boyut, şifre ve DRM.
* `popup.html/js/css`: gruplar, küçük resimler, boyut/çözünürlük, süzgeçler, seçim, "Bağlantıları kopyala",
  "Firefox ile indir" (köprü gelene kadar).
* Doğrulama: `web-ext lint`; `about:debugging` ile geçici yükleyip galeri, video ve tembel yüklemeli
  sayfalarda deneme.

### E2 — Sağanak'a gönderme
* `runtime.connectNative("dev.saganak")`, `ping`/`add`/`status`; çerez, referer, tarayıcı kimliği ve sayfa
  başlığıyla gönderim. Uygulama yoksa açıklayıcı uyarı ve kurulum bağlantısı.
* (M8'e bağlı.)

### E3 — Sağ tık menüsü, indirme devralma, ayarlar
* `menus` API: bağlantı/resim/video/ses, "Sayfadaki tüm medyayı yakala".
* `downloads.onCreated`: kurallara (uzantı, en küçük boyut, alan adı istisnaları) uyan indirmeyi iptal edip
  gönder; Shift ile atlama.
* `options.html`: kurallar, süzgeç varsayılanları.

### E4 — Derin tarama
* Otomatik kaydırma; aynı sitedeki bağlantıları 1–2 seviye `fetch` + `DOMParser` ile tarama (sayfa sayısı ve
  eşzamanlılık sınırı, ilerleme ve iptal).
* Tam sayfa sonuç görünümü (çok sayıda öğe için).

### E5 — Akışlar (motor)
* `:engine`'de HLS (TS ve fMP4, AES-128) ve DASH; eklentinin "Akışlar" grubu bunlara bağlanır.

## Sıra

M1 ve E1 birbirinden bağımsız, önce bunlar. Sonra M2 → M6 (Android'i bozmadan ortak koda taşıma),
M7 → M9 masaüstü, E2 (M8 ile), E3, E4, M10, E5.
