# Stoll Kalıp Editörü

[![Sürüm](https://img.shields.io/badge/S%C3%BCr%C3%BCm-v1.1.7-0F766E.svg)](https://github.com/gokhantr/Stoll-Kalip-Editoru/releases/latest)
[![Platform](https://img.shields.io/badge/Platform-Windows%20(x64)-1E3A5F.svg)](https://github.com/gokhantr/Stoll-Kalip-Editoru/releases/latest)
[![Lisans: MIT](https://img.shields.io/badge/Lisans-MIT-10B981.svg)](LICENSE)

[Türkçe](#türkçe) | [English](#english)

> **The English language support you've been waiting for is here!** (v1.1.7+)

---

## Türkçe

**Stoll Kalıp Editörü**, düz örme (triko) makineleri için geliştirilmiş, **Stoll M1plus** `.shp` (İlmek) ve `.shv` (mm) kalıp dosyalarını herhangi bir lisans/dongle bağımlılığı olmadan yerel olarak açabilen, sıfırdan oluşturup düzenleyebilen, açık kaynaklı ve taşınabilir (tek `.exe`) bir Windows masaüstü kalıp editörüdür.

Triko desinatörlerinin ve teknik personelinin günlük kalıp hazırlama, reglan/yaka kavisi hesaplama, ölçü revizyonu ve format dönüştürme işlerini hızlandırmak için **Gökhan Yücel** tarafından geliştirilmiştir.

### Tanıtım Videosu

[![Stoll Kalıp Editörü — Tanıtım Videosu](https://img.youtube.com/vi/9A0cwahFotU/maxresdefault.jpg)](https://www.youtube.com/watch?v=9A0cwahFotU)

- 🎬 **[YouTube'da İzle (16:9 Detaylı Tanıtım)](https://www.youtube.com/watch?v=9A0cwahFotU)** · 📱 **[YouTube Shorts (Dikey Özet)](https://youtube.com/shorts/tufg4BkKEpQ)**

### İndirme ve Kurulum

Kurulum gerektirmez, harici DLL istemez:

- **[En Son Sürümü İndir — Stoll Kalıp Editörü (GitHub Releases)](https://github.com/gokhantr/Stoll-Kalip-Editoru/releases/latest)**

İndirdiğiniz `Stoll_Kalip_Editoru.exe` dosyasını doğrudan çalıştırabilirsiniz.

### Ekran Görüntüleri

**Modern Stüdyo Teması — Ana Kalıp Editörü ve Canlı Çizim**
![Modern Stüdyo Ana Ekran](docs/screenshots/modern-ana-ekran.png)

**Klasik Stoll M1plus Teması — Tek Tıkla Alışılmış Stoll Renkleri**
![Klasik Stoll Ana Ekran](docs/screenshots/klasik-ana-ekran.png)

**Bağımsız Çizgi & Form Editörü — Hazır Kavisler, Serbest Kontrol Noktaları ve Basamak Tablosu**
![Çizgi ve Form Editörü](docs/screenshots/%C3%A7izgi-form-editoru.png)

**Kalıp Karşılaştırma Modu (Hayalet) — Çoklu Beden ve Satır Fark Analizi**
![Kalıp Karşılaştırma Modu](docs/screenshots/karsilastirma.png)

### Birlikte Geliştirelim

Bu proje üzerinde büyük bir emek vardır ve triko desinatörlerinin günlük işlerini ciddi anlamda kolaylaştırmak için düzenli olarak güncellenip yeni özellikler kazanmaya devam edecektir. Özellikle kişisel bir marka adı kullanmadan doğrudan **"Stoll Kalıp Editörü"** adıyla yayınlanmasının sebebi tek amacımızın meslektaşların işini kolaylaştırmak olmasıdır. Projeyi ayrı kopyalara bölüp parçalamak yerine **Issue** ve **Pull Request**'lerle tek çatı altında hep birlikte geliştirmemiz herkes için en yararlısı olacaktır.

### Program Ne İşe Yarar?

- M1plus yüklü olmayan bilgisayarlarda bile `.shp` ve `.shv` form kalıplarını birebir uyumlu şekilde görüntüler, düzenler ve kaydeder.
- Yeni kesim elemanları (`Ana Kesim`, `Yaka Kesimi`, `Delik`, `Tiktak`, `Açıklık`, `Pens`, `Remayözleme`, `Kenar Düzeltme`) oluşturur; sol/sağ çizgileri, fonksiyon özelliklerini ve işaretleme noktalarını yönetir.
- Birden fazla kalıbı tek pencerede açabilir (`Pencere` menüsü / `Ctrl+Tab`) ve **Kalıp Karşılaştırma Modu (Hayalet)** ile beden/ölçü farklarını üst üste inceleyebilirsiniz.
- İlmek / sıra yoğunluğuna göre otomatik ölçü ve format (`İlmek` ↔ `Basamak`) hesaplamaları yapar.
- M1plus kurulu bilgisayarlarda ise tek tıkla **M1plus'ın varsayılan kalıp editörü (`K` tuşu)** olarak çalışabilir; istendiğinde aynı yerden orijinal Stoll editörüne geri dönülebilir.

### Orijinal Stoll Kalıp Editöründen Farkları ve Öne Çıkan Özellikler

| Özellik / İş Akışı | Orijinal Stoll Editörü | Stoll Kalıp Editörü |
| :--- | :--- | :--- |
| **Çalışma Ortamı** | M1plus kurulumu ve lisansı gerektirir | Kurulumsuz tek `.exe`, lisanssız her bilgisayarda çalışır |
| **Kalıp Karşılaştırma** | Aynı anda tek kalıp görünür | **Hayalet Karşılaştırma Modu** ile birden fazla bedeni üst üste koyup en/boy ve satır farklarını canlı gösterir |
| **Çoklu Kalıp** | Her dosya ayrı pencerede açılır | Gezgin'den seçilen birden fazla kalıp tek pencerede açılır (`Pencere` menüsü / `Ctrl+Tab`) |
| **M1plus Modül Sürükle-Bırak** | Sadece kendi iç penceresi | M1plus Modül Gezgini'nden sürüklenen modülleri (yerel modüller dâhil) doğrudan özellikler penceresine bırakır |
| **Kavis & Reglan Hesabı** | Temel kavis seçenekleri | `Doğru`, `J` (4 şiddet: Yumuşak–Çok Derin), `Ters J`, `S-Eğrisi`, `Çift May` / `Sol/Sağ Kayık` |
| **Akıllı Min May** | Sınır dışı adımlarda elle düzenleme gerekir | Ana formu bozmadan en uygun yakın komşudan otomatik dengeler |
| **Grafikten Kavis Düzenleme** | Tablo değerleri üzerinden düzenlenir | Önizleme çizgisine sağ tıkla nokta ekleyip sürükleyerek (`PCHIP`) özel kavis |
| **Toplam Boy / En Hesabı** | Satırlar üzerinden tek tek değiştirilir | Tablo başlığındaki toplam **Boy / En** kutularını değiştirerek eğriyi anında yeniden hesaplar |
| **Canlı Ölçüm (`+` Cetvel)** | Çizgi editörü açıkken kısıtlıdır | Bağımsız OS penceresi olan Çizgi Editörü açıkken ana çizimde `+` cetveli, zoom ve pan |
| **Taşıma & Eksen Kilidi** | Serbest nokta hareketi | Varsayılan **Eksen Kilidi** (`Shift` ile serbest) + sağ tık **Taşı** modunda yön tuşlarıyla `±1` (`Shift: ±10`) hassas taşıma |
| **Dış Veri Aktarımı** | Yalnızca kendi formatları | `.dxf`, `.csv` / `.tsv` içe ve dışa aktarım + tam `.shp` / `.shv` uyumu |
| **M1plus Entegrasyonu** | Yalnızca kendi editörünü açar | Sürüm-bağımsız otomatik algılama, tek tıkla varsayılan editör (`K` tuşu) ve `defaultform_user.shp` 1:1 şablon eşitleme |

#### Günlük İş Akışını Hızlandıran Diğer Detaylar
- **M1plus Varsayılan Editör Entegrasyonu:** İlk açılış penceresinden veya **Kalıp Ayarları**'ndan tek tıkla M1plus'ın varsayılan editörü yapılabilir. Yeni bir sürüm indirildiğinde M1plus içindeki kopyayı **Kalıp Ayarları → Kopyayı Güncelle** ile kolayca güncelleyebilir; **Orijinal Stoll Editörüne Dön** butonuyla her zaman eski editöre dönebilirsiniz.
- **Tablo & Görünüm Kontrolleri:** Çoklu satır seçimi, sağ tık **Simetrik Yapıştır**, `Görünüm` menüsünden veya `Ctrl + Mouse Tekerleği` ile satır yüksekliği ayarlama desteği.
- **Tam Kayıpsız & Atomik `.shp` / `.shv` Kayıt:** UTF-16LE OLE2 Compound File Binary (CFB v3) yapısını korur; ağ veya USB kopmasında dosyayı bozmayan güvenli atomik kayıt yapar.
- **Klavye Dostu Kullanım:** Değişiklik sonrası çıkış onayında **Evet** varsayılan seçilidir (`Enter`/`Space` ile kaydedip çıkar); tüm uyarı ve ayar pencereleri `Esc` tuşuyla kapanır.
- **Hızlı Değer Girişi:** Üst şeritten canlı `Yönergeler` (`Reglan`, `Artırma`, `Boy`), tüm açılır listelerde fare tekerleği desteği, modül asansöründe seçili modüle otomatik odaklanma ve ortalanmış `+ Satır Ekle | + Bitiş Çizgisi Ekle` çubuğu.
- **Otomatik Güncelleme Denetimi:** Açılışta arka planda (ve `? -> Hakkında & Güncellemeler` menüsünden manuel olarak) yeni GitHub sürümlerini kontrol eder.

### Sık Sorulanlar (SSS)

- **Windows Defender / SmartScreen uyarısı çıkarsa ne yapmalıyım?**
  Açık kaynaklı bağımsız bir `.exe` olduğu için Windows ilk çalıştırmada *"Windows kişisel bilgisayarınızı korudu"* uyarısı gösterebilir. **Ek bilgi → Yine de çalıştır** diyerek güvenle açabilirsiniz; tüm kaynak kod bu depoda herkese açıktır ve release dosyaları doğrudan GitHub Actions tarafından derlenir.
- **Orijinal Stoll editörüne nasıl geri dönerim?**
  Program içinden **Kalıp Ayarları → Orijinal Stoll Editörüne Dön** butonuna tıklamanız yeterlidir. İlk kurulumda otomatik yedeklenen `vecformeditor_orj.exe` anında geri yüklenir.
- **Hangi Stoll M1plus sürümlerini destekliyor?**
  Sürüm bağımsızdır; bilgisayarda kurulu olan tüm M1plus sürümlerini (`7.x`, `8.0.010`, `8.0.022`, `9.x` vb.) dinamik olarak algılar ve M1plus kurulu olmayan bilgisayarlarda da bağımsız çalışır.

### Gizlilik

Kalıp dosyalarınız, dosya adlarınız, bilgisayar/kullanıcı adınız veya IP adresiniz hiçbir şekilde toplanmaz, saklanmaz ve paylaşılmaz. Uygulama yalnızca:
- Güncelleme kontrolü için GitHub Releases API'sine okuma isteği gönderir.
- İsteğe bağlı olarak günde en fazla 1 kez anonim kullanım özeti (sürüm numarası ve ülke/şehir düzeyi) iletir (`? -> Hakkında & Güncellemeler` penceresinden tek tıkla kapatılabilir).

### Lisans ve Kullanım Koşulları (MIT)

Bu proje **[MIT Lisansı](LICENSE)** altında tamamen açık kaynaklıdır.

- **Özgür Kullanım:** İsteyen herkes (bireysel veya ticari amaçla) programı ücretsiz olarak kullanabilir, kaynak kodunu inceleyebilir, değiştirebilir, kendi projesine uyarlayabilir ve dağıtabilir.
- **Kaynak Gösterme Şartı:** Yalnızca yazılımın orijinal telif hakkı bildirimini (`Copyright (c) 2026 Gökhan` / **Gökhan Yücel** — [Stoll-Kalip-Editoru](https://github.com/gokhantr/Stoll-Kalip-Editoru)) ve [MIT Lisans metnini](LICENSE) kaynak göstererek korumanız yeterlidir.

---

## English

**Stoll Kalıp Editörü** is an open-source, portable (single `.exe`) Windows desktop knitting shape editor for **Stoll M1plus** `.shp` (stitches) and `.shv` (mm) pattern files—working completely offline without requiring an M1plus installation or license dongle.

Created by **Gökhan Yücel** to make flat-knitting designers' and technicians' daily shaping, raglan/neckline curve calculation, grading revision, and format conversion workflows dramatically faster.

### Demo Video

[![Stoll Kalıp Editörü — Demo Video](https://img.youtube.com/vi/9A0cwahFotU/maxresdefault.jpg)](https://www.youtube.com/watch?v=9A0cwahFotU)

- 🎬 **[Watch on YouTube (16:9 Full Demo)](https://www.youtube.com/watch?v=9A0cwahFotU)** · 📱 **[YouTube Shorts (Vertical Overview)](https://youtube.com/shorts/tufg4BkKEpQ)**

### Download & Run

No installation or external DLLs required:

- **[Download Latest Release — Stoll Kalıp Editörü (GitHub Releases)](https://github.com/gokhantr/Stoll-Kalip-Editoru/releases/latest)**

Simply download `Stoll_Kalip_Editoru.exe` and run it directly.

### Screenshots

**Modern Studio Theme — Main Shape Editor & Live CAD Preview**
![Modern Studio Main Editor](docs/screenshots/modern-ana-ekran.png)

**Classic Stoll M1plus Theme — One-Click Traditional Stoll Colors**
![Classic Stoll Main Editor](docs/screenshots/klasik-ana-ekran.png)

**Standalone Curve Editor — Preset Curves, Interactive Control Points & Step Table**
![Curve Editor](docs/screenshots/%C3%A7izgi-form-editoru.png)

**Ghost Compare Mode — Multi-Size Overlay & Per-Row Grading Diffs**
![Compare Mode](docs/screenshots/karsilastirma.png)

### Let's Build It Together

Significant effort has gone into building this tool, and it will continue to receive regular updates and new capabilities to make knitwear pattern designers' lives easier. It is intentionally released without personal branding simply as **"Stoll Kalıp Editörü"** because our sole goal is helping colleagues across the industry. Instead of fragmenting or cloning the project separately, contributing together through **Issues** and **Pull Requests** in this repository benefits everyone most.

### What Does It Do?

- Opens, creates, edits, and saves `.shp` and `.shv` shape files with 1:1 M1plus compatibility even on PCs without M1plus installed.
- Creates and manages pattern elements (`Main Cut`, `Neckline`, `Hole`, `Pin/Tuck`, `Slit`, `Dart`, `Linking`, `Edge Correction`), left/right shaping lines, line functions, and markers.
- Opens multiple patterns in one window (`Window` menu / `Ctrl+Tab`) and compares sizes side-by-side via **Ghost Compare Mode**.
- Automatically calculates stitch/course gauge conversions and `Stitches` ↔ `Steps` format changes.
- On machines with M1plus installed, it can be set as the **default M1plus shape editor (`K` shortcut)** with one click and reverted back to the original Stoll editor at any time.

### Key Differences vs. Original Stoll Editor

| Feature / Workflow | Original Stoll Editor | Stoll Kalıp Editörü |
| :--- | :--- | :--- |
| **Environment** | Requires M1plus installation & license | Standalone single `.exe`, works on any Windows PC without a license |
| **Pattern Comparison** | Single pattern at a time | **Ghost Compare Mode** overlays multiple sizes with live width/height & per-row diff cards |
| **Multi-Pattern Workflow** | Separate windows per file | Multi-selected files open in a single window (`Window` menu / `Ctrl+Tab`) |
| **M1plus Drag & Drop** | Internal only | Drag modules directly from M1plus Module Explorer (including local modules) into Line Properties |
| **Curve & Raglan Calculation** | Basic curve tools | `Line`, `J` (4 intensities: Soft–Extra Deep), `Reverse J`, `S-Curve`, `Double Stitch` / `Left/Right Offset` |
| **Smart Min Stitch Balancing** | Manual step adjustments needed | Automatically balances sub-minimum steps from optimal neighbors while preserving the overall silhouette |
| **Interactive Graph Control Points** | Edited via numeric table values | Right-click the curve preview to add/delete and drag control points (`PCHIP` monotonic spline) |
| **Recalculate from Total Height / Width** | Edited row by row | Click total **Height / Width** in the table header to recalculate the entire curve immediately |
| **Live Ruler (`+` Crosshair)** | Limited while line editor is open | Standalone OS Curve Editor window with live `+` ruler, zoom & pan on the main canvas |
| **Moving & Axis Lock** | Free point movement | Default horizontal/vertical **Axis Lock** (`Shift` for free) + arrow-key nudging `±1` (`Shift: ±10`) in Move mode |
| **External Data Exchange** | Native formats only | `.dxf` and `.csv` / `.tsv` import & export plus lossless atomic `.shp` / `.shv` support |
| **M1plus Integration** | Opens only the built-in editor | Version-independent auto-discovery, one-click default editor (`K` key) & 1:1 `defaultform_user.shp` sync |

### Frequently Asked Questions (FAQ)

- **Windows Defender / SmartScreen shows a warning — is it safe?**
  Because this is an independent open-source `.exe`, Windows may show *"Windows protected your PC"* on first launch. Click **More info → Run anyway**; all source code is public here and official binaries are built directly by GitHub Actions.
- **How do I restore the original Stoll editor?**
  Open **Kalıp Ayarları (Settings) → Orijinal Stoll Editörüne Dön** to immediately restore the automatically backed-up `vecformeditor_orj.exe`.
- **Which Stoll M1plus versions are supported?**
  It is version-independent—dynamically detecting installed M1plus versions (`7.x`, `8.0.010`, `8.0.022`, `9.x`, etc.) and also running completely standalone without M1plus.

### Privacy

Your pattern files, file names, computer/user names, and IP addresses are never collected, stored, or shared. Network access is strictly limited to:
- Checking the GitHub Releases API for updates.
- An optional, once-per-day anonymous usage ping (version number and country/city level only), which can be disabled in `? -> Hakkında & Güncellemeler`.

### License & Attribution (MIT)

This project is open source under the **[MIT License](LICENSE)**.

Anyone is free to use (including commercially), inspect, modify, and distribute this software, provided that the original copyright notice (`Copyright (c) 2026 Gökhan` / **Gökhan Yücel** — [Stoll-Kalip-Editoru](https://github.com/gokhantr/Stoll-Kalip-Editoru)) and the [MIT License](LICENSE) text are preserved as attribution.

