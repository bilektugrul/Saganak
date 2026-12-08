# Sağanak — Plan ve Uygulama Planı

> **Sağanak**: verinin tek bir damla yerine aynı anda onlarca kanaldan "sağanak" halinde inmesi.
> Paket adı: `dev.saganak` · minSdk 26 · targetSdk/compileSdk 36 (Android 16)

## 1. Dil ve teknoloji kararı

| Konu | Seçim | Neden |
|---|---|---|
| Dil | **Kotlin** | Android 16 için Google'ın birincil dili. Coroutine'ler çok bağlantılı IO, iptal ve zaman aşımı yönetimini Java'ya göre çok daha kısa ve güvenli yazdırır. Çalışma zamanı performansı Java ile aynı (aynı bytecode/ART). |
| UI | **Jetpack Compose + Material 3** | Modern görünüm, dinamik renk (Material You), AMOLED siyah tema ve kolay özelleştirme. |
| HTTP | **OkHttp 5** | HTTP/2, bağlantı havuzu, yönlendirme, iptal edilebilir çağrılar. |
| Kalıcılık | Framework **SQLite** (`SQLiteOpenHelper`) + `SharedPreferences` | Ek kod üretici (KSP/Room) yok; derleme hızlı, bağımlılık az. |
| Arka plan | **Foreground Service (`dataSync`)** + ağ geri dönünce otomatik devam | İndirme kullanıcı tarafından başlatılır; servis süreci canlı tutar. Android 15+'daki `onTimeout` sınırı ele alınır. |
| Motor | Ayrı saf Kotlin/JVM modülü **`:engine`** | Android olmadan JVM'de gerçek HTTP sunucusuyla birim testleri yapılabilir. |

## 2. Mimari

```
:engine  (saf Kotlin/JVM, OkHttp + coroutines)
  Prober            — URL analizi: boyut, dosya adı, MIME, ETag/Last-Modified, RESUME DESTEĞİ
  SegmentedDownloader — çok bağlantılı, dinamik bölmeli (IDM tarzı) indirme
  Throttle          — global + indirme başına hız sınırı (token bucket)
  SpeedMeter        — kayan pencere hız/ETA
  RandomAccessSink  — konumlu yazma soyutlaması (File / SAF / özel kasa)
  FileNames, UrlPatterns, Checksums — yardımcılar

:app (Android)
  data/      DownloadDb (SQLite), DownloadRepository (StateFlow), Prefs (ayarlar)
  storage/   StorageManager: Varsayılan klasör / tüm dosyalara erişim yolu / SAF ağacı / uygulamaya özel gizli kasa
  core/      DownloadController (kuyruk, eşzamanlılık, yeniden deneme, ağ izleme, zamanlayıcı)
  service/   DownloadService (FGS), Notifications, ScheduleReceiver, BootReceiver, NotificationActionReceiver
  ui/        Compose ekranları: Ana liste, Ekle sayfası, Detay (segment haritası), Ayarlar, Klasör seçici
```

## 3. Özellik listesi (FDM / IDM / ADM eşdeğeri)

### İndirme motoru
- [x] Çok bağlantılı indirme, indirme başına **1–32 bağlantı**
- [x] **Dinamik segment bölme**: biten bağlantı en büyük kalan parçayı ikiye bölüp devralır (IDM davranışı)
- [x] **Resume desteği tespiti**: `Range: bytes=0-` yoklaması (`206` + `Content-Range`), `Accept-Ranges`; sonuç: Destekliyor / Desteklemiyor / Bilinmiyor
- [x] Desteklemeyen URL'ler için **uyarı kartı + onay** ve listede kalıcı rozet
- [x] Duraklat / devam et; süreç ölse bile segment durumu diske kaydedilir (`fsync` sonrası checkpoint)
- [x] `If-Range` ile **sunucudaki dosya değişti** tespiti → bozuk dosya oluşmaz
- [x] Hata sınıflandırma: ağ hatası (yeniden dene), 403/404/410 (bağlantı süresi dolmuş → **bağlantıyı yenile**), disk hatası (ölümcül)
- [x] Üstel geri çekilmeli yeniden deneme; ağ yoksa beklemede kal ve ağ dönünce otomatik devam
- [x] Resume desteklemeyen indirmede kopma → isteğe bağlı otomatik baştan başlatma
- [x] Global ve indirme başına hız sınırı
- [x] Özel başlıklar: User-Agent (hazır profiller), Referer, Cookie, Basic auth, ek header'lar
- [x] Bağlantı yenileme (süresi dolan linki yenisiyle değiştir; boyut/ETag eşleşmesi doğrulanır)
- [x] Toplu indirme: çok satırlı URL listesi + desen (`dosya[001-120].jpg`, `[a-z]`)
- [x] Bittikten sonra MD5 / SHA-1 / SHA-256 doğrulama
- [x] `.part` geçici dosyası, bitince yeniden adlandırma; ad çakışma politikası (yeniden adlandır / üzerine yaz)

### Depolama
- [x] Varsayılan: `Download/Sağanak` (kategori alt klasörleri isteğe bağlı)
- [x] **Gizli klasörler**: nokta ile başlayan klasör + `.nomedia` (galeri/müzik uygulamalarında görünmez)
- [x] Uygulama içi **klasör seçici** gizli klasörleri de gösterir (sistem seçicisi göstermez)
- [x] "Tüm dosyalara erişim" izniyle herhangi bir yola indirme
- [x] SAF (Storage Access Framework) klasör seçimi, SD kart dahil
- [x] **Özel kasa**: yalnızca uygulamanın görebildiği dahili depolama

### Arka plan güvenilirliği
- [x] `dataSync` tipli foreground service, `onTimeout` (Android 15+) yönetimi: güvenli duraklatma ve dokunarak devam
- [x] Ağ değişimi izleme (`ConnectivityManager.NetworkCallback`), yalnızca Wi-Fi seçeneği
- [x] Pil optimizasyonu muafiyeti isteme
- [x] Açılışta yarım kalanları kurtarma (`BOOT_COMPLETED` + uygulama açılışı)
- [x] Zamanlanmış indirme (tam zamanlı alarm)

### Arayüz
- [x] Tema: Sistem / Açık / Koyu / **AMOLED (saf siyah)**, dinamik renk, 8 vurgu rengi
- [x] Liste yoğunluğu (rahat/sıkı), köşe yuvarlaklığı, segment haritası göster/gizle, hız birimi (B/s veya bit/s)
- [x] Kategoriler: Video, Müzik, Belge, Arşiv, Uygulama, Görsel, Diğer + durum filtreleri, arama, sıralama
- [x] Çoklu seçim + toplu işlemler (duraklat, devam, sil, yeniden başlat)
- [x] Detay ekranı: canlı **segment haritası** (her bağlantının ilerlemesi), hız grafiği, tüm meta bilgileri
- [x] Paylaş menüsünden / tarayıcıdan "Sağanak ile aç", pano bağlantı algılama
- [x] Bildirimler: özet + indirme başına ilerleme, Duraklat/Devam/İptal eylemleri, tamamlanınca Aç
- [x] Türkçe (varsayılan) + İngilizce

## 4. Uygulama planı (sıra)

1. Gradle iskeleti (version catalog, `:engine`, `:app`)
2. `:engine` — Prober, SegmentedDownloader, Throttle, SpeedMeter, yardımcılar
3. `:engine` testleri — gerçek yerel HTTP sunucusuyla (MockWebServer): çok segment, devam, resume'suz sunucu, kopan bağlantı, değişen dosya, hız sınırı
4. `:app` veri katmanı — SQLite şeması, repository, ayarlar
5. Depolama katmanı — File / SAF / kasa sink'leri, gizli klasör, `.nomedia`
6. DownloadController + DownloadService + bildirimler + alıcılar
7. Compose UI — tema sistemi, ana liste, ekle sayfası, detay, ayarlar, klasör seçici
8. Manifest, izinler, paylaşım intent'leri, kaynaklar, ikon
9. Doğrulama: motor testleri; Android'e özgü kod `android.jar` ile derleme kontrolü

## 5. Ortam notu
Bu oturumdaki bulut ortamı Google Maven'a (dl.google.com) erişemiyor; bu yüzden AGP, AndroidX ve Compose
burada indirilemiyor. Motor modülü ve framework tabanlı Android kodu burada derlenip test edildi. Compose
katmanının tam derlemesi Android Studio'da (`D:/IdeaProjects/Saganak`) ilk Gradle senkronizasyonunda yapılır.
