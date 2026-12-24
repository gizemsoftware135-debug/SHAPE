# Stoll Kalıp Editörü

[![Sürüm](https://shields.io)](https://github.com)
[![Platform](https://shields.io)](https://github.com)
[![Lisans: MIT](https://shields.io)](LICENSE)

[Türkçe](#türkçe) | [English](#english)

> **The English language support you've been waiting for is here!** (v1.1.7+)

---

## Türkçe

**Stoll Kalıp Editörü**, düz örme (triko) makineleri için geliştirilmiş, **Stoll M1plus** `.shp` (İlmek) ve `.shv` (mm) kalıp dosyalarını herhangi bir lisans/dongle bağımlılığı olmadan yerel olarak açabilen, sıfırdan oluşturup düzenleyebilen, açık kaynaklı ve taşınabilir (tek `.exe`) bir Windows masaüstü kalıp editörüdür.

Triko desinatörlerinin ve teknik personelinin günlük kalıp hazırlama, reglan/yaka kavisi hesaplama, ölçü revizyonu ve format dönüştürme işlerini hızlandırmak için **İsa** tarafından geliştirilmiştir.

### Tanıtım Videosu

[![Stoll Kalıp Editörü — Tanıtım Videosu](https://youtube.com)](https://youtube.com)

- 🎬 **[YouTube'da İzle (16:9 Detaylı Tanıtım)](https://youtube.com)** · 📱 **[YouTube Shorts (Dikey Özet)](https://youtube.com)**

### İndirme ve Kurulum

Kurulum gerektirmez, harici DLL istemez:

- **[En Son Sürümü İndir — Stoll Kalıp Editörü (GitHub Releases)](https://github.com)**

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
- **Kaynak Gösterme Şartı:** Yalnızca yazılımın orijinal telif hakkı bildirimini (`Copyright (c) 2026 İsa` / **İsa** — [Stoll-Kalip-Editoru](https://github.com)) ve [MIT Lisans metnini](LICENSE) kaynak göstererek korumanız yeterlidir.

---

## English

**Stoll Kalıp Editörü** is an open-source, portable (single `.exe`) Windows desktop knitting shape editor for **Stoll M1plus** `.shp` (stitches) and `.shv` (mm) pattern files—working completely offline without requiring an M1plus installation or license dongle.

Created by **İsa** to make flat-knitting designers' and technicians' daily shaping, raglan/neckline curve calculation, grading revision, and format conversion workflows dramatically faster.

### Demo Video

[![Stoll Kalıp Editörü — Demo Video](https://youtube.com)](https://youtube.com)

- 🎬 **[Watch on YouTube (16:9 Full Demo)](https://youtube.com)** · 📱 **[YouTube Shorts (Vertical Overview)](https://youtube.com)**

### Download & Run

No installation or external DLLs required:

- **[Download Latest Release — Stoll Kalıp Editörü (GitHub Releases)](https://github.com)**

Simply download `Stoll_Kalip_Editoru.exe` and run it directly.

