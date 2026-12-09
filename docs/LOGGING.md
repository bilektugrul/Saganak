# Sağanak — Günlük (log) sistemi

## 1. Amaç

İndirme durduğunda ya da beklenmedik davrandığında kullanıcı **ne olduğunu, ne zaman ve neden olduğunu** görebilmeli:
sunucunun hangi kodu ve metni döndürdüğü, kaç kez yeniden denendiği, hangi bağlantının reddedildiği, ağın ne zaman
gidip geldiği, sistemin servisi neden durdurduğu. Aynı kayıtlar hata bildirirken dışa aktarılıp paylaşılabilmeli.

Hedef olmayanlar: uzak sunucuya log gönderme, çökme raporlama (crash reporting), analitik.

## 2. Kavramlar

| Alan | Açıklama |
|---|---|
| `time` | Epoch ms |
| `level` | `DEBUG`, `INFO`, `WARN`, `ERROR` |
| `category` | `QUEUE` (kuyruk/kullanıcı eylemi), `PROBE` (analiz), `CONNECTION` (bağlantılar/parçalar), `HTTP` (sunucu yanıtları), `NETWORK` (ağ durumu), `STORAGE` (disk), `SYSTEM` (servis, süre sınırı, uygulama başlangıcı) |
| `downloadId` | İlgili indirme; genel olaylarda boş |
| `title` | İndirmenin o anki dosya adı (indirme silinse bile genel günlükte hangi dosya olduğu anlaşılsın diye) |
| `message` | Tek satırlık, yerelleştirilmiş özet ("HTTP 429 alındı, 60 sn sonra yeniden denenecek (2/5)") |
| `detail` | İsteğe bağlı çok satırlı ayrıntı: sunucunun yanıt metni, yönlendirme zinciri, istisna yığını |

Mesajlar **yazıldığı anda** uygulamanın dilinde üretilir. Böylece dışa aktarılan dosya tutarlı ve okunur olur;
dil sonradan değişirse eski kayıtlar eski dilde kalır (kabul edilebilir).

### Seviyeler

* **ERROR** — indirmeyi durduran hata (FAILED), depolama hatası, servisin başlatılamaması.
* **WARN** — yeniden denenecek hata, reddedilen bağlantı, süre sınırı, Retry-After beklemesi, ağ kaybı.
* **INFO** — yaşam döngüsü: eklendi, başladı, analiz sonucu, duraklatıldı, devam etti, bitti, bağlantı yenilendi.
* **DEBUG** — ayrıntılı motor olayları: parça bölme, her bağlantının açılışı, checkpoint hataları.
  Varsayılan olarak **kaydedilmez**; "Ayrıntılı günlük" ayarı açılınca tutulur.

## 3. Kaydedilecek olaylar

### Kuyruk ve kullanıcı eylemleri (`QUEUE`)
* Eklendi (bağlantı sayısı, konum), zamanlandı (saat)
* Başladı / yeniden denemeyle başladı (deneme n/N)
* Duraklatıldı (kullanıcı / sistem süre sınırı / arka plan kısıtı)
* Devam ettirildi, baştan başlatıldı, bağlantı yenilendi (eşleşme sonucu)
* Tamamlandı (boyut, etkin süre, ortalama hız), sağlama sonucu
* Başarısız (hata türü + sunucu mesajı) — ERROR
* Silindi (silme türü)

### Analiz (`PROBE`)
* Analiz sonucu: HTTP kodu, boyut, devam desteği, çok bağlantı desteği / tek bağlantı sebebi, MIME, ETag var mı
* Yönlendirme: son adres farklıysa (detail'de maskeli adres)

### Bağlantılar (`CONNECTION`)
* Sunucunun eşzamanlı bağlantı sınırı tespit edildi (sınır) — WARN, indirme başına **bir kez** (sınır değişirse yeniden)
* Bağlantı reddedildi (parça, HTTP kodu, mesaj) — WARN; aynı mesaj tekrarında sıklık sınırı (aşağıda)
* Parça hatası, deneme sayısı — WARN
* Parça bölündü, bağlantı açıldı — DEBUG
* Devam desteklenmiyor, baştan başlıyor — WARN

### HTTP (`HTTP`)
* Hata yanıtları: kod, açıklama, `Retry-After`, sunucunun metni (detail)

### Ağ (`NETWORK`)
* Ağ kayboldu / geri geldi / yalnızca Wi-Fi nedeniyle bekleniyor — indirme başına WARN/INFO
* Genel ağ durumu değişimi (bağlı, ölçülü/ölçüsüz) — DEBUG

### Depolama (`STORAGE`)
* Dosya hazırlandı (ad, çakışma politikası sonucu) — DEBUG
* Yazma/izin hataları — ERROR

### Sistem (`SYSTEM`)
* Uygulama başladı (sürüm, Android sürümü, cihaz modeli) — INFO
* Servis başlatılamadı (arka plan kısıtı), Android 15+ süre sınırı (`onTimeout`) — WARN/ERROR

## 4. Gizlilik

* Adresler her zaman **maskeli** kaydedilir: `https://host/yol/dosya.mkv?…` — sorgu dizesi ve parça (`#`) atılır,
  yol 80 karakterden uzunsa ortası `…` ile kısaltılır. İmzalı bağlantılardaki token'lar böylece günlüğe girmez.
* `Authorization`, `Cookie` ve kullanıcının eklediği başlık **değerleri** hiçbir zaman yazılmaz.
* Sunucunun hata metni (en çok 300 karakter, HTML etiketleri ayıklanmış) saklanır; içinde adres geçerse o da maskelenir.
* Günlük yalnızca cihazda durur; dışa aktarma kullanıcının paylaşım eylemiyle olur.

## 5. Saklama ve performans

* Ayrı veritabanı `logs.db` (indirme ve istatistik veritabanlarından bağımsız; şema değişikliği diğerlerini etkilemez).
* Yazma **asenkron ve toplu**: `Logger.log()` çağıran iş parçacığını bloklamaz; kayıtlar bir kanala düşer, tek yazıcı
  coroutine en geç 1 sn'de ya da 100 kayıtta bir tek transaction ile yazar.
* Sıklık sınırı: aynı indirme + aynı mesaj 10 sn içinde tekrar gelirse yeni satır açılmaz, mevcut satırın
  `repeat` sayacı artırılır ("×7"). 8 bağlantının her biri 60 sn'de bir 429 alırken günlük taşmaz.
* Budama: 7 günden eski kayıtlar ve 5.000 satırın üstü silinir; açılışta ve her 500 yazımda bir.
* Debug derlemede kayıtlar ayrıca logcat'e (`Saganak` etiketi) yazılır.
* Uygulama zorla kapatılırsa en çok son ~1 sn kaybolabilir.

## 6. Arayüz

### Ayrıntı sayfası — "Günlük" kartı
* İndirmenin son 5 kaydı: saat, seviye noktası (renkli), mesaj, varsa "×n".
* "Tümünü gör" → o indirmeye süzülmüş günlük ekranı.

### Günlük ekranı (Ayarlar → Günlükler, ya da ayrıntıdan)
* Üst çubuk: geri, başlık (genel ya da dosya adı), paylaş, menü (Ayrıntılı günlük aç/kapa, Günlüğü temizle).
* Seviye süzgeci: Tümü · Bilgi · Uyarı · Hata (seçilen ve üstü gösterilir).
* Arama kutusu (mesaj, dosya adı, ayrıntı içinde).
* Liste günlere göre gruplanır (Bugün, Dün, tarih), en yeni üstte; `LazyColumn` ile binlerce satır akıcı.
* Satır: saat (ss:dd:sn), seviye simgesi, kategori etiketi, genel günlükte dosya adı, mesaj.
  Ayrıntısı olan satıra dokununca `detail` eş aralıklı yazıyla açılır; basılı tutunca satır panoya kopyalanır.
* Yeni kayıtlar canlı gelir (ekran açıkken sürekli güncellenir).
* Boş durum: "Henüz kayıt yok".

### Dışa aktarma
* Paylaş → `cache/logs/saganak-<tarih>.txt` dosyası FileProvider ile paylaşılır.
* Başlık: uygulama sürümü, Android sürümü, cihaz, dışa aktarma zamanı, süzgeç; ardından her satır
  `2026-12-09 10:12:03.120 W HTTP  #5 film.mkv  HTTP 429 …` biçiminde, ayrıntılar girintili.

## 7. Uygulama planı

1. **Motor olayları** (`:engine`)
   * `log: (String) -> Unit` yerine yapılandırılmış `onEvent: (EngineEvent) -> Unit`:
     `ConnectionOpened(segStart, code)`, `SegmentSplit(...)`, `ConnectionRefused(segStart, error, open)`,
     `ServerLimit(limit)`, `SegmentRetry(segStart, error, attempt)`, `RestartingFromZero`, `CheckpointFailed(error)`.
   * `ServerLimit` yalnızca sınır değiştiğinde yayınlanır.
   * Test: sınırlı sunucuda `ServerLimit(2)` ve `ConnectionRefused` olaylarının geldiği doğrulanır.
2. **Depo** (`data/LogDb.kt`): tablo `logs(id, time, level, category, download_id, title, message, detail, repeat)`,
   `time` ve `download_id` indeksleri; `insertAll`, `bumpRepeat`, `query(filter)`, `prune`, `clear`, `all` (dışa aktarma).
3. **Logger** (`core/Logger.kt`): kanal + tek yazıcı, toplu yazma, tekrar birleştirme, budama, `version` StateFlow,
   `Urls.mask()`, ayrıntılı günlük ayarı (`Settings.verboseLog`).
4. **Bağlama**: `SaganakApp`'e `logger`; `DownloadController` (kuyruk, analiz, yeniden deneme, hata, bitiş, ağ bekleme,
   motor olayları), `DownloadService`/`Receivers` (süre sınırı, servis reddi), `NetworkMonitor` (durum değişimi),
   uygulama başlangıcı.
5. **Arayüz**: `ui/LogScreen.kt` (liste, süzgeç, arama, paylaş, temizle, ayrıntılı günlük), ayrıntı sayfasına
   `LogCard`, Ayarlar'a "Günlükler" kategorisi, `MainActivity`'ye `Screen.Logs(downloadId)`.
6. **Dışa aktarma**: `file_paths.xml`'e `cache-path`, metin biçimlendirici, paylaşım intent'i.
7. **Doğrulama**: motor testleri, lint, telefonda gerçek indirmeyle (429 veren sunucu dahil) günlüğün dolduğunu,
   tekrarların birleştiğini, paylaşılan dosyada token olmadığını kontrol etmek.
