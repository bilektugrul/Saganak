# Sağanak Firefox eklentisi

Sayfadaki video, ses, resim, akış ve dosyaları yakalar; listeler, süzdürür ve seçilenleri Sağanak masaüstü
uygulamasına gönderir (sayfa adresi, çerezler ve tarayıcı kimliğiyle birlikte). Uygulama kapalıysa açılır;
kurulu değilse seçilenler Firefox'un kendi indiricisiyle, sayfa başlığı adlı bir klasöre indirilir.
DRM'siz akışlar (HLS/DASH) da gönderilir; ayrı gelen görüntü ve ses izlerini uygulama ffmpeg ile birleştirir.

- **Sağ tık:** bağlantı, resim, video ve seste "Sağanak ile indir"; sayfada "Sayfadaki tüm medyayı yakala".
- **İndirmeleri devralma:** Firefox'un başlattığı indirmeler, uzantı, en küçük boyut ve hariç tutulan alan adı
  kurallarına uyuyorsa Sağanak'a aktarılır. Alt ya da Shift ile tıklanan bağlantı Firefox'ta kalır; uygulamaya
  ulaşılamazsa indirme Firefox'ta sürer.
- **Derin tarama (⇶):** aynı sitedeki bağlantılı sayfalar 1–2 seviye indirilip taranır; ⤢ listeyi tam sayfada açar.
- **Ayarlar:** devralma kuralları, süzgeç varsayılanları ve derin tarama sınırları (`about:addons` → Sağanak →
  Seçenekler ya da listedeki ⚙).

## Sağanak'a bağlantı

Masaüstü uygulaması her açılışta kendini Firefox'a "native messaging" aracısı olarak kaydeder
(`dev.saganak`; Windows'ta `HKCU\Software\Mozilla\NativeMessagingHosts`, diğer sistemlerde kullanıcı klasöründeki
`native-messaging-hosts`). Uygulamayı bir kez açmak yeterlidir; eklentinin izinleri değiştiyse eklentiyi
`about:debugging` sayfasından yeniden yükle.

### Android'deki Firefox

Android'de "native messaging" ve sağ tık menüsü yoktur. Eklenti, aynı telefondaki Sağanak'ın bağlantı alıcısına
(`127.0.0.1:48733`) gönderir: uygulamada Ayarlar → Ağ → "Bilgisayardan bağlantı al" açılır ve gösterilen kod eklenti
seçeneklerine girilir; adres boş kalabilir. Normal Firefox for Android kendi dağıttığımız `.xpi` dosyasını kurmaz;
kurulum için AMO'da yayımlamak ya da Firefox Nightly gerekir.

## Kalıcı kurulum ve güncellemeler

Firefox yalnızca Mozilla'nın imzaladığı eklentileri kalıcı kurar. Eklenti mağazada yayımlanmadan ("unlisted")
imzalatılır; güncellemeler GitHub sürümlerinden dağıtılır ve Firefox `browser/updates.json` listesini günde bir
kez denetleyip yeni sürümü kendisi kurar (repo herkese açık olmalı).

Yeni sürüm çıkarmak için (API anahtarı: https://addons.mozilla.org/developers/addon/api/key/):

```powershell
$env:WEB_EXT_API_KEY='<JWT issuer>'; $env:WEB_EXT_API_SECRET='<JWT secret>'
node browser/release.mjs 0.1.2
```

Betik `manifest.json` içindeki sürümü yazar, eklentiyi imzalatır, `browser/dist/saganak-<sürüm>.xpi` dosyasını
oluşturur ve `browser/updates.json` listesine ekler. Ardından:

1. GitHub'da `ext-v<sürüm>` etiketiyle bir sürüm oluşturup `.xpi` dosyasını ekle.
2. `manifest.json` ve `updates.json` değişikliklerini commit'leyip push et.

İmza incelemeye kalıp komut zaman aşımına uğrarsa `.xpi` dosyasını AMO'dan indirip `browser/dist/saganak-<sürüm>.xpi`
adıyla koy ve `node browser/release.mjs <sürüm> --no-sign` çalıştır.

İlk kurulum ya da güncelleme adresi olmayan eski bir sürümden geçiş için `.xpi` dosyası bir kez elle kurulur:
`about:addons` → dişli → "Dosyadan eklenti yükle…". Beklemeden güncellemek için aynı menüde "Güncellemeleri denetle".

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
- `popup.*` — liste, gruplar, süzgeçler, seçim, indirme, derin tarama; `popup.html?tab=<id>` tam sayfa görünümüdür
- `options.*` — ayarlar sayfası
- `settings.js` — ayarların varsayılanları, okunup yazılması ve indirme devralma kuralları
- `common.js` — tür belirleme ve adres yardımcıları
- `test/scan.html` — tarayıcının yakalaması gereken durumları içeren deneme sayfası
  (`python -m http.server` ile bu klasörü sunup açınca bulunanlar `window.__found` içinde görülür)
- `test/stream.html` — MediaSource ile oynatılan sahte bir HLS akışı ve DRM'li bir DASH manifesti; kanca, içerik
  betiği ve arka plan aynı sayfada çalışır, sonuç `await window.__done` ile okunur
- `test/deep.html` — derin tarama denemesi; `await window.__deep(1)` ya da `__deep(2)` sonrası `window.__found`
