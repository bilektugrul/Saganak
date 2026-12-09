# Sağanak

Android için çok bağlantılı indirme yöneticisi. Dosyayı parçalara bölüp aynı anda birçok bağlantıdan indirir,
kaldığı yerden devam eder ve bir şey ters gittiğinde ne olduğunu açıkça söyler.

[Son sürümü indir](https://github.com/bilektugrul/Saganak/releases/latest)

## Özellikler

- **Çok bağlantılı indirme**: dosya parçalara bölünür; biten bağlantı, bitmeye en yakın parçayı devralır ya da
  en büyük parçayı ikiye böler.
- **Kaldığı yerden devam**: duraklatma, ağ kopması, uygulamanın kapanması ya da telefonun yeniden başlaması
  indirmeyi baştan başlatmaz. Sunucudaki dosya değişirse fark edilir.
- **Sunucu sınırlarına uyum**: sunucunun eşzamanlı bağlantı sınırı algılanır, fazla parçalar `Retry-After`
  süresi kadar bekler ve indirme yarım kalmaz. Parçalar tablosu her parçanın hangi bağlantıda çalıştığını,
  bekleyen ve biten parçaları gösterir.
- **Cloudflare robot doğrulaması**: doğrulama isteyen bağlantılar uygulama içi tarayıcıda açılır; doğrulamayı
  geçince indirme kendiliğinden sürer.
- **Anlaşılır hatalar ve günlükler**: sunucunun döndürdüğü kod ve metin sade bir açıklamayla gösterilir.
  Her indirmenin olayları günlüğe yazılır ve paylaşılabilir.
- **Bağlantı yenileme**: süresi dolan bağlantı yenisiyle değiştirilir; aynı dosya olduğu boyut ve ETag ile
  doğrulanır.
- **Kuyruk ve zamanlama**: eşzamanlı indirme sayısı, belirli bir saatte başlatma, yalnızca Wi-Fi, indirme
  başına ya da genel hız sınırı.
- **Ekleme kolaylığı**: panodaki bağlantıyı algılama, tarayıcıdan paylaşma, toplu ekleme ve `img[001-120].jpg` gibi
  desenler, özel başlıklar, çerez, tarayıcı kimliği, Basic kimlik doğrulama, sağlama toplamı denetimi.
- **Depolama**: varsayılan klasör, istenen yol, sistem klasör seçicisi (SAF) ya da galeride görünmeyen gizli kasa.
- **Görünüm**: Material 3, dinamik renk, Sistem / Açık / Koyu / AMOLED tema, Türkçe ve İngilizce.
- **İstatistikler**: bugün, bu hafta, bu ay, bu yıl ve tüm zamanlar için indirilen miktar ve hız.

## Gereksinimler

Android 8.0 (API 26) ve üzeri.

## Derleme

JDK 17 veya üzeri ve Android SDK gerekir. SDK yolu `local.properties` dosyasında `sdk.dir` ile verilir.

```sh
./gradlew :app:assembleRelease   # app/build/outputs/apk/release/app-release.apk
./gradlew :app:assembleDebug
./gradlew :engine:test           # indirme motorunun testleri
./gradlew :desktop:run           # masaüstü uygulaması
./gradlew :desktop:packageMsi    # desktop/build/compose/binaries/main/msi/Saganak-<sürüm>.msi
```

Masaüstü paketleri (`packageMsi`, `packageDmg`, `packageDeb`) yalnızca kendi işletim sisteminde derlenir.
Ayrı ses izli akışları birleştirmek için `ffmpeg` PATH'te olmalıdır.

## Yapı

- `engine/` — Android'den bağımsız indirme motoru (Kotlin, OkHttp, coroutine'ler): bağlantı analizi, parçalı
  indirme, yeniden deneme ve sunucu sınırı algılama. Testler gerçek bir yerel HTTP sunucusuna karşı çalışır.
- `app/` — Android uygulaması: Jetpack Compose arayüzü, indirme kuyruğu, ön plan servisi, bildirimler, SQLite
  kayıtları, depolama ve günlükler.
- `docs/` — tasarım ve uygulama notları.
