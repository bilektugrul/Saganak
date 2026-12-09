# Sağanak Masaüstü ve Firefox Eklentisi — Plan

## 1. Hedef

* Sağanak'ı Windows, macOS ve Linux'a **aynı tasarım anlayışıyla** taşımak: Material 3, aynı renkler, kartlar,
  parçalar tablosu, hız grafiği, günlükler. Ekranlar birebir kopyalanmaz, masaüstüne uyarlanır.
* IDM benzeri bir **Firefox eklentisi**: bir sayfadaki video, ses, fotoğraf ve dosyaları derinlemesine yakalar,
  listeler, süzdürür ve seçilenleri (ya da hepsini) tek tıkla Sağanak'a gönderir. Tarayıcının kendi indirmelerini
  de isteğe bağlı olarak devralır.

Hedef olmayanlar (ilk sürüm): Chrome eklentisi (yapı buna uygun kurulur, sonra eklenir), DRM'li akışlar,
torrent, uzaktan yönetim.

## 2. Teknoloji kararı

| Konu | Seçim | Neden |
|---|---|---|
| Masaüstü arayüz | **Compose Multiplatform 1.13** (Desktop/JVM) | Arayüz zaten Compose + Material 3; aynı kod masaüstünde çalışır. |
| Ortak kod | **Kotlin Multiplatform** `:shared` modülü (hedefler: `android`, `jvm("desktop")`) | Model, kuyruk, günlük, istatistik ve arayüz tek yerde. İki hedef de JVM olduğu için `:engine` olduğu gibi kullanılır. |
| İndirme motoru | Mevcut **`:engine`** (saf JVM) | Değişmeden iki platformda çalışır. |
| Metinler | **Compose Multiplatform resources** (`composeResources/values*/strings.xml`) | Android `strings.xml` biçimiyle aynı; 417 metin ve plural taşınır, `R.string` → `Res.string`. |
| Veritabanı | **`androidx.sqlite` bundled sürücü** (`SQLiteDriver`) | Android ve JVM'de aynı SQLite API'si; `DownloadDb`, `LogDb`, `StatsDb` bir kez yazılır. |
| Ayarlar | Küçük bir `KeyValueStore` arayüzü | Android: `SharedPreferences` (var olan ayarlar korunur). Masaüstü: kullanıcı klasöründe `settings.properties`. |
| Simgeler | `material-icons-extended` | Android'de androidx sürümü; masaüstünde JetBrains'in son yayınladığı 1.7.3 (simge seti donmuş ama çalışır). Gerekirse kullanılan ~60 simge projeye kopyalanır. |
| Cloudflare doğrulaması | **KCEF** (Kotlin için gömülü Chromium) | Çerezler uygulamaya aktarılabilir; sistem tarayıcısı bunu sağlamaz. İlk çalıştırmada Chromium indirilir (~100 MB), bu yüzden isteğe bağlı. Eklenti varsa çerezleri zaten tarayıcıdan getirir. |
| Paketleme | Compose Desktop `nativeDistributions` (`jpackage`) | `.msi`, `.dmg`, `.deb`; JVM pakete gömülü. |
| Tarayıcı ↔ uygulama | **Native messaging** + yerel soket | Firefox'un standart yolu; açık port yok, yalnızca bizim eklentimiz bağlanabilir. |
| Eklenti | **WebExtension, Manifest V3**, saf JavaScript, derleme adımı yok | Firefox MV3'te `webRequest` olaylarını ve arka plan sayfasını destekliyor. |

## 3. Mimari

```
:engine   (saf JVM — değişmez)
:shared   (KMP: commonMain + androidMain + desktopMain)
  commonMain   model (DownloadItem, Settings), DownloadController, Logger, Stats, veritabanı, arayüz ekranları,
               tema, metinler (Res.string), platform arayüzleri (expect/interface)
  androidMain  SharedPreferences, SAF/kasa depolama, bildirimler, ön plan servisi bağlantısı, WebView doğrulama
  desktopMain  dosya sistemi depolama, tepsi, bildirim, ağ izleme, KCEF doğrulama, IPC sunucusu
:app      Android uygulaması: Activity, Service, alıcılar, manifest → :shared'i kullanır
:desktop  Masaüstü uygulaması: main(), pencere, tepsi, tek örnek kilidi, native messaging köprüsü, paketleme
browser/firefox   eklenti (manifest, arka plan, içerik betiği, açılır pencere)
```

### Platform arayüzleri (commonMain'de tanımlanır)

| Arayüz | Android | Masaüstü |
|---|---|---|
| `KeyValueStore` | SharedPreferences | Properties dosyası |
| `DatabaseFactory` | `context.getDatabasePath` | `~/.saganak/*.db` (Windows: `%APPDATA%\Saganak`) |
| `StorageProvider` | Varsayılan klasör, yol, SAF, kasa | Varsayılan `İndirilenler`, seçilen klasör |
| `Notifications` | NotificationManager | Tepsi bildirimi (`TrayState`) |
| `NetworkMonitor` | ConnectivityManager | Periyodik erişilebilirlik denetimi |
| `Scheduler` | AlarmManager | Uygulama içi zamanlayıcı (uygulama kapalıysa açılışta yakalanır) |
| `KeepAlive` | Ön plan servisi, wake lock | Tepside çalışmaya devam, uykuyu engelleme (isteğe bağlı) |
| `FileActions` | Paylaş/aç intent'leri | Dosyayı aç, klasörde göster |
| `Verifier` | WebView ekranı | KCEF penceresi |

## 4. Masaüstü tasarımı

* **İki bölmeli düzen**: solda indirme listesi (filtre çipleri, arama, sıralama), sağda seçili indirmenin
  ayrıntısı (ilerleme, hız grafiği, parçalar tablosu, hata kartı, günlük kartı). Pencere 840 dp'nin altına
  inince bugünkü tek bölmeli gezinmeye döner.
* **Gezinme çubuğu** (Navigation Rail): İndirmeler, İstatistikler, Günlükler, Ayarlar.
* **Ekle penceresi**: alt sayfa yerine diyalog; tek ve toplu ekleme aynı yerde. Eklentiden gelen toplu
  istekler de buraya düşer (seçilebilir liste, ortak klasör, ortak ayarlar).
* **Fare ve klavye**: sağ tık menüsü, üzerine gelince satır eylemleri, Ctrl/Shift ile çoklu seçim,
  Ctrl+V (panodan ekle), Ctrl+N, Delete, Boşluk (duraklat/sürdür), Ctrl+F (ara), Ctrl+A.
* **Sürükle-bırak**: pencereye bağlantı ya da `.txt` bırakınca ekleme.
* **Tepsi**: pencere kapatılınca tepside çalışmaya devam (ayar), tepsi menüsünde hız, duraklat/sürdür hepsi,
  çıkış. İndirme bitince bildirim.
* **Tema**: aynı açık/koyu/AMOLED temaları ve vurgu renkleri; masaüstünde dinamik renk yerine vurgu seçimi.
  Yoğunluk varsayılanı "sıkı".

## 5. Firefox eklentisi

### 5.1 Yakalama (derinlemesine)

**Sayfa taraması** (içerik betiği, tüm çerçevelerde — `all_frames`):
* `img` (`src`, `currentSrc`, `srcset` → en büyük aday), `picture > source[srcset]`
* `video`, `audio`, içlerindeki `source` ve `track`; `poster`
* `a[href]` — uzantısına ya da `download` niteliğine göre dosya (video, ses, resim, arşiv, belge, program)
* Tembel yükleme nitelikleri: `data-src`, `data-srcset`, `data-original`, `data-lazy`, `data-full`, `data-zoom`…
* CSS `background-image` (hesaplanmış stil), `<link rel=preload|image_src>`, `og:image`, `og:video`,
  `twitter:image`, JSON-LD `contentUrl`/`thumbnailUrl`
* Açık Shadow DOM'lar ve aynı kökenli iframe'ler
* `MutationObserver` ile sonradan eklenen öğeler (sonsuz kaydırma)
* İsteğe bağlı **otomatik kaydırma**: tembel yüklenen galerileri sonuna kadar yükletir
* İsteğe bağlı **derin tarama**: sayfadaki aynı siteye ait bağlantıları 1–2 seviye izleyip onların medyasını da
  toplar (sınırlı sayıda sayfa, eşzamanlılık sınırı, iptal edilebilir)

**Ağ dinleme** (arka plan, `webRequest.onHeadersReceived`):
* `Content-Type` ile medya: `video/*`, `audio/*`, `image/*`, HLS (`application/vnd.apple.mpegurl`,
  `.m3u8`), DASH (`application/dash+xml`, `.mpd`), `Content-Disposition: attachment`
* Sayfadaki `blob:` videolar (MSE) gerçek adresini vermez; bunlar ağdan yakalanan parçalar ve manifestlerle
  eşleştirilir. HLS/DASH akışları ayrı bir "Akışlar" grubunda gösterilir (motor desteği 8. bölümde).
* Sekme başına tutulur, sekme başka sayfaya gidince temizlenir.

**Ayıklama**: adresler mutlak hale getirilir, `#` atılır, aynı kaynağın küçük `srcset` kopyaları ve
izleme pikselleri (1×1, `data:`) elenir; boyut ve çözünürlük bilinmiyorsa arka planda `HEAD` ile öğrenilir
(eşzamanlılık sınırıyla).

### 5.2 Arayüz

* **Araç çubuğu düğmesi**: rozetinde bulunan medya sayısı.
* **Açılır pencere**: gruplar (Video, Ses, Resim, Akış, Belge, Arşiv, Diğer) ve sayıları; küçük resimler,
  dosya adı, boyut, çözünürlük, kaynak (sayfa/ağ); süzgeçler: en küçük boyut, en küçük çözünürlük, alan adı,
  uzantı, metin/regex; "Tümünü seç", "Seçilenleri indir", "Hepsini indir", "Bağlantıları kopyala".
  Uzun listeler için ayrı sekmede tam sayfa görünüm.
* **Sağ tık menüsü**: "Sağanak ile indir" (bağlantı, resim, video, ses), "Sayfadaki tüm medyayı yakala",
  "Seçili metindeki bağlantıları indir".
* **İndirmeleri devral** (ayar): Firefox'un başlattığı indirmeler belirlenen uzantı ve boyut kurallarına göre
  iptal edilip Sağanak'a gönderilir; Shift ile tıklama devralmayı atlar.
* **Ayarlar sayfası**: devralma kuralları, süzgeç varsayılanları, otomatik kaydırma, derin tarama sınırları.

### 5.3 Uygulamaya gönderme

Her öğe şu bilgilerle gönderilir: `url`, `referer` (sayfa adresi), `cookies` (`cookies.getAll`, kapsayıcı
sekme ve ilk taraf yalıtımı dikkate alınarak), `userAgent`, önerilen `fileName`, `pageTitle` (toplu
indirmede klasör adı önerisi), `kind`.

Böylece giriş gerektiren siteler ve Cloudflare çerezleri tarayıcıdan uygulamaya geçer.

**Protokol** (native messaging, JSON):
```json
{ "type": "add", "items": [ { "url": "…", "referer": "…", "cookies": "a=1; b=2", "userAgent": "…",
  "fileName": "…", "kind": "video" } ], "folderHint": "Sayfa başlığı", "mode": "ask" }
```
`mode`: `ask` (ekle penceresini aç), `start` (hemen başlat). Yanıt: `{ "ok": true, "added": 12 }`.
Ayrıca `ping` (uygulama kurulu mu, sürümü) ve `status` (rozette etkin indirme sayısı).

**Köprü**: Firefox, kayıtlı native messaging host'u başlatır (`Saganak --native-host`). Bu süreç çalışan
Sağanak'a yerel bir soketle bağlanır (adres ve rastgele anahtar kullanıcı klasöründeki bir dosyada); Sağanak
çalışmıyorsa önce onu başlatır. Host kaydı kurulumda yapılır (Windows: `HKCU\Software\Mozilla\NativeMessagingHosts\dev.saganak`,
macOS/Linux: `~/.mozilla/native-messaging-hosts/dev.saganak.json`); ayarlarda "Firefox bağlantısını onar" düğmesi.

**Android**: Firefox Android'de native messaging yok. Eklenti orada `saganak://add?…` bağlantısı açarak
tek tek gönderir (uygulama bu şemayı karşılar); toplu gönderim için panoya kopyalama. Bu kısım sonra denenir.

## 6. Güvenlik ve gizlilik

* Çerezler yalnızca gönderilen indirmenin alan adı için okunur; günlüklere yalnızca adları yazılır.
* Native messaging yalnızca `allowed_extensions` içindeki eklenti kimliğini kabul eder; yerel soket
  rastgele anahtarla korunur, yalnızca `127.0.0.1`'e bağlanır.
* Eklenti hiçbir veriyi uzak bir sunucuya göndermez; gerekli izinler açıkça listelenir
  (`<all_urls>` yalnızca tarama ve ağ dinleme için).

## 7. Riskler

| Risk | Önlem |
|---|---|
| Kotlin 2.4 + AGP 9.4 + CMP 1.13 sürüm uyumu | İlk adımda yalnızca masaüstü iskeleti kurulup doğrulanır. |
| CMP'nin Android tarafı androidx Compose BOM ile çakışabilir | `:shared` Android'de androidx sürümlerine hizalanır; çakışma çıkarsa BOM CMP'nin eşlediği sürüme çekilir. |
| SQLite geçişi var olan verileri kaybettirebilir | Şema ve dosya adları aynı kalır; bundled sürücü aynı dosyayı açar. Geçiş öncesi ve sonrası cihazda denenir. |
| Metin taşımada `R.string` ↔ `Res.string` farkı (Compose dışı kodda `getString` askıya alınan fonksiyon) | Logger zaten tek yazıcı iş parçacığında çalışıyor; metinler orada çözülür. |
| Siteler medya adresini gizleyebilir (MSE, imzalı adres, kısa ömürlü token) | Ağ dinleme + çerez/referer aktarımı; akışlar için HLS/DASH desteği. |
| KCEF boyutu | İsteğe bağlı indirme; eklenti varsa gereksiz. |

## 8. Sonraki aşamalar (ilk sürümün dışında)

* Motorda **HLS/DASH** desteği: manifesti çöz, parçaları çok bağlantıyla indir, birleştir (TS doğrudan;
  fMP4 için init + parçalar), AES-128 şifre çözme.
* Chrome eklentisi (aynı kod, `manifest` farkları).
* Masaüstünde otomatik güncelleme (GitHub sürümleri).
