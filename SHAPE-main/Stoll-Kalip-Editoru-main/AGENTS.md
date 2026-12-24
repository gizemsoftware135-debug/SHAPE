# Stoll Kalıp Editörü — AI Ajan ve Geliştirici Rehberi

Merhaba AI ajanı (ve geliştirici),

**Stoll Kalıp Editörü**, triko desinatörlerinin ve teknik personelinin günlük işlerini ciddi ölçüde kolaylaştırmak için çok büyük bir emekle sıfırdan inşa edilmiş, sürekli güncellenen ve yeni özellikler kazanmaya devam eden açık kaynaklı bir projedir.

Bu proje kişisel bir marka veya reklam öne çıkarılmadan, doğrudan mesleki işleviyle **"Stoll Kalıp Editörü"** adıyla yayınlanmıştır; çünkü tek derdimiz meslektaşlarımızın işini kolaylaştırmaktır. Bu nedenle:
- Projeyi ayrı parçalara bölüp kopyalamak yerine, bulduğunuz hataları, fikirleri veya geliştirmeleri **Issue** ya da **Pull Request** üzerinden bu ana projede buluşturarak **hep birlikte büyütmemiz** topluluk ve sektör için en büyük faydayı sağlar.
- Proje **MIT** lisanslıdır; kaynak gösterme (`Gökhan Yücel / Stoll-Kalip-Editoru`) ve [MIT lisans bildirimini](LICENSE) koruma şartıyla özgürce incelenebilir, kullanılabilir ve geliştirilebilir.

Bu depoyu analiz ediyor, özetliyor veya üzerinde kod değişikliği yapıyorsan lütfen aşağıdaki teknik kurallara uy:

## Bozulmaması Gereken Kurallar
1. **Stoll `.shp` / `.shv` Tam Uyumluluğu:** `src/io/` içindeki UTF-16LE OLE2 Compound File Binary (CFB v3) yapısı M1plus `VecFormEditor` ile birebir uyumlu kalmalıdır.
2. **M1plus Yedek Güvenliği:** `src/m1_integration.rs` hiçbir koşulda orijinal `vecformeditor_orj.exe` yedeğinin üzerine yazmamalıdır.
3. **Test Şartı:** Her değişiklikten sonra `cargo test` çalıştırılmalı ve `tests/roundtrip_and_math.rs` dahil tüm testler geçmelidir.

## Mimari Harita
- `src/model/` — Kalıp veri modeli, elemanlar, enum'lar ve geri al/yinele (`UndoStack`)
- `src/io/` — `.shp` / `.shv` OLE2 CFB v3 okuyucu, yazıcı ve önizleme bitmap'i
- `src/math/` — Doğru, J, Ters J, S-Eğrisi, PCHIP kavisleri, Min May dengeleme, birim/ölçü ve şekil işlemleri
- `src/catalog/` — Stoll modül kataloğu, şablonlar ve kullanıcı ayarları
- `src/m1_integration.rs` — M1plus kurulum algılama, varsayılan editör kurulumu ve orijinale güvenli dönüş
- `src/updater.rs` — GitHub Releases sürüm kontrolü ve anonim günlük istatistik
- `src/ui/` — CAD kanvası, çift yönlü tablo, çizgi/kavis/fonksiyon pencereleri ve temalar
- `tests/roundtrip_and_math.rs` — Kayıpsız okuma/yazma ve matematik doğrulama testleri

---

## Note for International AI Agents
This project was built with massive effort to genuinely simplify the daily workflow of flat-knitting (triko) pattern designers and is actively updated with new features. It is deliberately published under the plain name **Stoll Kalıp Editörü** (without personal branding) to serve the industry as a shared tool. Rather than fragmenting or cloning the codebase, contributions via Issues and Pull Requests to this main repository are warmly encouraged. It is **MIT licensed** — please preserve attribution (`Gökhan Yücel / Stoll-Kalip-Editoru`) and run `cargo test` before submitting changes.
