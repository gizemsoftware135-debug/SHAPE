# Stoll M1plus VecFormEditor — 1:1 Uyum ve Teknik Bulgular Notu

Bu belge, orijinal Stoll M1plus `VecFormEditor` ekran kayıtları, gerçek Stoll `.shp` / `.shv` / `.FormCurve` dosya karşılaştırmaları ve `Stol_Kalip_Editoru` (`v1.0.1` → `v1.0.3`) kaynak kodu denetimi sırasında doğrulanan tüm kritik format, matematik ve arayüz kurallarını kalıcı referans olarak özetler.

---

## 1. Dosya Formatı ve OLE2 CFB Kuralları (`.shp`, `.shv`, `.FormCurve`)

- **OLE2 CFB v3 Başlık Kuralı:** MS-CFB v3 dosyalarında `Number of Directory Sectors` (byte `40..44`) mutlaka `0` olmalıdır. Aksi hâlde Windows `StgOpenStorage` / Stoll MFC (`vecformeditor.exe`) dosyayı `STG_E_DOCFILECORRUPT` (*"Belge dosyası bozuk"*) hatasıyla reddeder.
- **`.FormCurve` (Satır Editörü Kayıt Dosyası):**
  - Orijinal Stoll, düz metin `.crv` değil; içinde tek bir UTF-16LE (BOM’suz) + CRLF `Form` akışı bulunan **OLE2 CFB v3** `.FormCurve` dosyası kullanır.
  - Akış yalnızca `[Kurve]` ve altındaki `[KurvenLinie] = 1..N` bloklarını içerir.
- **Ekstra Veri Yazma Yasağı:** `.shp` / `.shv` içine Stoll’un tanımadığı özel anahtar/bölüm yazılmamalıdır; dosyalar orijinal Stoll M1plus ile eş zamanlı açılıp düzenlenebilmelidir.
- **Bilinmeyen `[Section]` Başlıkları:** Okuyucu (`parser.rs`) tanımadığı bir `[Section]` gördüğünde `ActiveSection::Unknown` durumuna geçmeli, bu bölümün anahtarlarını önceki bölümün üstüne yazmamalıdır.
- **Yetim `NameExterneLokaleModule` Satırları:** Gerçek Stoll `.shv` dosyalarında `AnzExterneLokaleModule = 0` iken tek başına `NameExterneLokaleModule = 8` bulunabilir; `GuidExterneLokaleModule` çifti yoksa serileştirici bu satırı olduğu gibi korumalıdır.
- **İç İçe OLE Akışları:** `extra_streams` korunurken alt storage yolları varsa üst storage’lar (`create_storage_all`) önce oluşturulmalıdır.

---

## 2. Kapanış Satırı (Bitiş Çizgisi) 1:1 Stoll Kuralları

- **Orijinal Stoll Alanları:**
  - `LastLine = 0`
  - `DefaultZunehmen = 1` (yalnızca aktif kapanış satırında; diğer tüm satırlarda `0`)
  - `DefaultUsed = 0` (kullanıcı fonksiyon seçmediyse)
  - `Funktion = 0` (varsayılan boş; ancak kullanıcı özellikle fonksiyon atarsa `UserSetFunction = 1` ile korunur)
  - Yeni oluşturulan kapanış satırında gereksiz alt bölümler (`[Mindern]`, `[Zunehmen]`, `[Abketteln]`, `[Ausblenden]`, `[ConnectionPoints]`) bulunmaz.
- **Otomatik Hesaplama ve Kilit:**
  - Kapanış satırının `En` (iğne / mm) değeri diğer satırların toplamını sıfırlayacak şekilde otomatik güncellenir; kullanıcı bu hücreye ve detay modundaki basamak (`Boy Basamak`, `En Basamak`, `Faktör`) hücrelerine elle müdahale edemez.
  - `.shv` (`InputFormat::Mm`) modunda kapanış tamsayı iğne yerine doğrudan `width_mm` toplamı üzerinden hesaplanır.
- **Asimetrik Kapanış Doğrulaması:**
  - Aynalamasız (`!mirrored`) elemanlarda yatay kapanış `sum_x_left + sum_x_right == 0` ile değil, sol ve sağ üst uçların gerçekten buluşmasıyla (`left_end_x == right_end_x`) doğrulanır.

---

## 3. Kavis Motoru (`[Kurve]`) ve `Funktion = 5` (`UserCurve`) Kuralları

- **Saf Stoll Formülleri:** `Line` (1), `JCurve` (3), `SCurve` (4) eğrileri orijinal `formaccess.dll` kümülatif yuvarlama formülleriyle hesaplanır. Yapay monotonik sıralayıcılar eğriyi bozduğu için kullanılmaz.
- **Orijinal Stoll’da Bozulmayı Önleyen `Funktion = 5` Kuralı:**
  - Orijinal Stoll, `[Kurve] -> Funktion` değeri `1..4` (formül) olan satırları açtığında kendi standart `En Basamağı = 1` kuralıyla yeniden hesaplayabilir.
  - Bu nedenle `En Basamağı > 1`, `Boy Basamağı` (`ByHeight`), `Çift May`, `Tek Sistem`, `Min May > 0` veya `Ters J` kullanılan tüm eğriler `.shp` içine **`Funktion = 5` (`UserCurve`)** olarak kaydedilir; böylece M1plus ve orijinal editör basamakları birebir korur.
  - Bizim editör eğriyi tekrar açtığında basamaklardan (`detect_curve_formula_from_steps`) tam eşleşme ile formül/parametreleri geri tanır; ancak manuel düzenlenmiş `UserCurve`’leri bozmamak için yaklaşık (`<= 2` hata toleranslı) eşleştirme yapılmaz.
- **Grup Blokları (`GruppenTagId` / `GruppenFaktor`):**
  - Stoll, `GruppenTagId = 0, GruppenFaktor = N (>1)` ve ardından `GruppenTagId = 0, GruppenFaktor = 0` devam satırlarıyla çok satırlı tekrar bloğu tanımlayabilir. `normalize_curve_groups` ve grafik çizimi bu blokları ve grupsuz satır faktörlerini korumalıdır.
- **Basamak Bazlı Genişlikler:** Çizgi Editöründe basamak bazlı düzenlenen `En ---` / `En +++` / `En \\\` değerleri `Tamam` / `Uygula` sırasında satır varsayılanıyla ezilmez.
- **Parite ve Fizibilite Kuralları:**
  - `Çift May` ve `Tek Sistem` birbirini dışlar (ikisi aynı anda aktif olamaz).
  - `Çift May` açıkken toplam boy tek sayı ise fizibilite uyarısı verilir.
  - `ByHeight` + `Tek Sistem` + `Min May` kombinasyonunda `sy_even` yukarı yuvarlanarak `Min May` sınırı korunur.
  - `mirror_curve_steps_single_system` her basamağın kendi modül genişliğini ve `dy == 0` yatay remayözleme adımlarını korur.

---

## 4. Elemanlar, Fonksiyonlar ve Modül Katalog Kuralları

- **Temel Çizgi (`BaseLine = 8`):** Yalnızca `Ana Kesim` (`BasicShape = 1`) elemanının 1. satırında bulunur; ikincil elemanlara (`Yaka Kesimi`, `Tiktak` vb.) atanmaz.
- **`LineFunction::NarrowingMulti = 9`:** Model ve arayüzde **`Reglan M`** (çok kademeli reglan) olarak geçer; `[Mindern]` bölümünü ve `Reglan` sekmesini (Sekme 1) kullanır (`Tiktak` veya `Remayözleme` / `[Abketteln]` değildir).
- **Yaka Kesim Özellikleri (`Yaka kesim özellikleri Çizgi: 1, sol`):**
  - Yaka elemanının 1. satırındaki `index = 0` başlangıç `[Punkt]` kaydını düzenler (`PunktArtTagId = 3` / *Yaka kesimi alt orta*, `StartVneck` modül kategorisi, 12 örgü türü, X/Y ofset).
  - Yeni oluşturulan her çizgi başlangıç/bitiş veya yaka `[Punkt]` kaydı `doc.next_point_tag_id()` ile benzersiz `PunktTagId` alır; satır kopyala/yapıştır ve aynalamada da benzersiz `PunktTagId` üretilir.
- **Örgü Türleri ve Çevrimdışı Şablonlar:**
  - Katalog taraması 12 değil tüm `KNITTING_STRUCTURES` (13 tür, `12 = Pelüş` dahil) slotlarını indeksler.
  - Çevrimdışı `builtin_stoll_presets` içindeki `[Abketteln]` varsayılan GUID’i `{A372A90F-50DD-11D4-BE63-00A0C9ECEF97}` (*Bind-off SJ-01*) olmalıdır.

---

## 5. Arayüz, Kanvas ve Güvenlik Kuralları

- **Triko Terminolojisi:** `En = İğne`, `Boy = May`.
- **Pencere Başlığı:** Tam dosya yolu yerine `dosya_adi.shp — Stoll Kalıp Editörü vX.Y.Z` (Windows görev çubuğunda çoklu pencereleri ayırt edebilmek için).
- **Kanvas ve Seçim:**
  - Açılışta tüm elemanlar seçilidir; alt küçük resimlerden tek/çoklu eleman görünümüne geçilir.
  - Tek eleman görünümünde gizli elemanlar hit-test ve artı cetvel (`+`) sınır hesaplamasından hariç tutulur.
- **Veri Kaybı Koruması:** `OpenShpx`, `ImportDxf`, pencere `X` ile kapatma, tablo geçişleri ve Format Çevrimi iptalinde kaydedilmemiş değişiklikler korunur; format uzantısı değiştiğinde eski `file_path` üzerine yanlış formatla yazım engellenir.
- **İmzasız `.exe` Güvenliği:** Güncelleme kontrolü native `winhttp.dll` ile, tarayıcı/HTML rapor açma `ShellExecuteW` ile yapılır (`cmd.exe` / `powershell.exe` çağrılmaz).

---

## 7. `/StollKalipEditorMeta` Yan Akışı (Özel Editör Ayarları)

- **Kural:** M1plus ve eski Stoll `vecformeditor.exe` ile %100 uyumu korumak için, `Form` akışına (Stoll INI metnine) **asla** Stoll dışı anahtar/bölüm yazılmaz.
- **Konum:** Sadece `Stoll_Kalip_Editoru` tarafından kullanılan ekstra ayarlar (ör. çizgi editörünün `En basamak` vs `Boy basamak` seçimi, `Çift May`, `Tek Sistem`, `Min May`, `Ters J`, formül seçimi ve gelecekteki kavis/kilit/görünüm tercihleri) OLE2 konteyneri içinde ayrı **`/StollKalipEditorMeta`** akışında (`src/io/mod.rs`, `src/model/document.rs`) saklanır.
- **Bayat Veri Koruması:** Her çizgi kaydında `compute_curve_steps_hash` ile basamak imzası tutulur. Dosya eski Stoll editöründe açılıp basamakları değiştirilirse hash uyuşmazlığı nedeniyle meta veri otomatik yoksayılır ve `detect_curve_formula_from_steps` devreye girer.
- **`[Kante]` Alt Bölüm Sırası:** `LineSegment::ensure_child_slot` her zaman Stoll'un kanonik sırasını korur: `[Kurve]` → Modüller (`[Ausblenden]`, `[Mindern]`, `[Zunehmen]`, `[Abketteln]`) → `[Punkt]` → `[ConnectionPoints]`. Modül blokları asla `[Punkt]` sonrasına yazılmaz.
