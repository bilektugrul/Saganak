# Sağanak Firefox eklentisi

Sayfadaki video, ses, resim, akış ve dosyaları yakalar; listeler, süzdürür ve seçilenleri indirir.
Sağanak masaüstü uygulamasına gönderme henüz yok (plan: `docs/DESKTOP_IMPL.md`, E2); şimdilik seçilenler
Firefox'un kendi indiricisiyle, sayfa başlığı adlı bir klasöre indirilir.

## Geçici olarak yükleme

1. Firefox'ta `about:debugging#/runtime/this-firefox` adresini aç.
2. "Geçici eklenti yükle…" düğmesiyle bu klasördeki `manifest.json` dosyasını seç.
3. Bir sayfa açıp araç çubuğundaki Sağanak düğmesine bas; rozetteki sayı bulunan öğe sayısıdır.

Eklenti Firefox kapanınca kalkar. Eklentinin "tüm sitelerdeki verilere erişim" iznini açmak gerekebilir
(`about:addons` → Sağanak → İzinler).

## Dosyalar

- `content.js` — sayfa taraması (tüm çerçeveler, Shadow DOM, tembel yükleme, sonradan eklenen öğeler)
- `background.js` — ağdan medya ve akış yakalama, sekme başına liste, boyut sorguları, rozet
- `popup.*` — liste, gruplar, süzgeçler, seçim, indirme
- `common.js` — tür belirleme ve adres yardımcıları
- `test/scan.html` — tarayıcının yakalaması gereken durumları içeren deneme sayfası
  (`python -m http.server` ile bu klasörü sunup açınca bulunanlar `window.__found` içinde görülür)
