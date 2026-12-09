# Sağanak Firefox eklentisi

Sayfadaki video, ses, resim, akış ve dosyaları yakalar; listeler, süzdürür ve seçilenleri Sağanak masaüstü
uygulamasına gönderir (sayfa adresi, çerezler ve tarayıcı kimliğiyle birlikte). Uygulama kapalıysa açılır;
kurulu değilse seçilenler Firefox'un kendi indiricisiyle, sayfa başlığı adlı bir klasöre indirilir.
DRM'siz akışlar (HLS/DASH) da gönderilir; ayrı gelen görüntü ve ses izlerini uygulama ffmpeg ile birleştirir.

## Sağanak'a bağlantı

Masaüstü uygulaması her açılışta kendini Firefox'a "native messaging" aracısı olarak kaydeder
(`dev.saganak`; Windows'ta `HKCU\Software\Mozilla\NativeMessagingHosts`, diğer sistemlerde kullanıcı klasöründeki
`native-messaging-hosts`). Uygulamayı bir kez açmak yeterlidir; eklentinin izinleri değiştiyse eklentiyi
`about:debugging` sayfasından yeniden yükle.

## Geçici olarak yükleme

1. Firefox'ta `about:debugging#/runtime/this-firefox` adresini aç.
2. "Geçici eklenti yükle…" düğmesiyle bu klasördeki `manifest.json` dosyasını seç.
3. Bir sayfa açıp araç çubuğundaki Sağanak düğmesine bas; rozetteki sayı bulunan öğe sayısıdır.

Eklenti Firefox kapanınca kalkar. Eklentinin "tüm sitelerdeki verilere erişim" iznini açmak gerekebilir
(`about:addons` → Sağanak → İzinler).

## Dosyalar

- `content.js` — sayfa taraması (tüm çerçeveler, Shadow DOM, tembel yükleme, sonradan eklenen öğeler)
- `inject.js` — sayfanın kendi bağlamında çalışır; `MediaSource`, `fetch` ve `XMLHttpRequest`'i izleyerek `blob:`
  videoların gerçek kaynağını (HLS/DASH manifesti, parçalar ya da bayt aralıklarıyla okunan dosya) bulur
- `manifest.js` — HLS ve DASH manifestlerini çözer: kaliteler, ses ve altyazı izleri, süre, tahmini boyut, şifre/DRM
- `background.js` — ağdan medya ve akış yakalama, blob ile akış eşleştirme, sekme başına liste, boyut sorguları, rozet
- `popup.*` — liste, gruplar, süzgeçler, seçim, indirme
- `common.js` — tür belirleme ve adres yardımcıları
- `test/scan.html` — tarayıcının yakalaması gereken durumları içeren deneme sayfası
  (`python -m http.server` ile bu klasörü sunup açınca bulunanlar `window.__found` içinde görülür)
- `test/stream.html` — MediaSource ile oynatılan sahte bir HLS akışı ve DRM'li bir DASH manifesti; kanca, içerik
  betiği ve arka plan aynı sayfada çalışır, sonuç `await window.__done` ile okunur
