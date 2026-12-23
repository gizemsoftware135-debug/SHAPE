//! Beden Seti (XS … XXL): % oranıyla en/boy büyütme-küçültme ve üst üste canlı ön izleme.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use egui::{vec2, Color32, Pos2, Sense, Stroke};

use stoll_kalip_editoru::io::prepare_and_save_doc;
use stoll_kalip_editoru::math::{
    auto_sync_closing_lines, evaluate_document_geometry, mm_to_rows, mm_to_stitches,
    recalc_line_from_mm_for_side, recalc_line_from_stitches_and_rows_for_side,
    sync_all_mirrored_elements, DocumentGeometry,
};
use stoll_kalip_editoru::model::{FormDocument, InputFormat, LineSide, UndoStack};

const ADLAR: [&str; 6] = ["XS", "S", "M", "L", "XL", "XXL"];
const RENKLER: [Color32; 6] = [
    Color32::from_rgb(0x8E, 0x24, 0xAA),
    Color32::from_rgb(0x19, 0x76, 0xD2),
    Color32::from_rgb(0x11, 0x11, 0x11),
    Color32::from_rgb(0x2E, 0x7D, 0x32),
    Color32::from_rgb(0xEF, 0x6C, 0x00),
    Color32::from_rgb(0xC6, 0x28, 0x28),
];

#[derive(Clone, Copy, PartialEq)]
enum Hiza {
    Alt,
    Orta,
    Ust,
}

#[derive(Clone, PartialEq)]
struct Ayar {
    baz: usize,
    en: [f64; 6],
    boy: [f64; 6],
    haric: Vec<bool>,
    /// Yeni ilmek yoğunluğu (1 cm en'de ilmek, 1 cm boy'da may). None: kalıbın kendi yoğunluğu.
    yog: Option<(f64, f64)>,
}

struct Durum {
    ayar: Ayar,
    adim_en: f64,
    adim_boy: f64,
    goster: [bool; 6],
    secili: usize,
    hiza: Hiza,
    zoom: f32,
    kaydir: egui::Vec2,
    mesaj: String,
    onbellek: Option<(FormDocument, Ayar, Vec<(FormDocument, Arc<DocumentGeometry>)>)>,
}

impl Default for Durum {
    fn default() -> Self {
        let mut d = Self {
            ayar: Ayar { baz: 2, en: [0.0; 6], boy: [0.0; 6], haric: Vec::new(), yog: None },
            adim_en: 5.0,
            adim_boy: 3.0,
            goster: [true; 6],
            secili: 3,
            hiza: Hiza::Alt,
            zoom: 1.0,
            kaydir: egui::Vec2::ZERO,
            mesaj: String::new(),
            onbellek: None,
        };
        d.adimdan_doldur();
        d
    }
}

impl Durum {
    fn adimdan_doldur(&mut self) {
        for i in 0..6 {
            let fark = i as f64 - self.ayar.baz as f64;
            self.ayar.en[i] = fark * self.adim_en;
            self.ayar.boy[i] = fark * self.adim_boy;
        }
    }
}

/// Toplam üzerinden yuvarlar: satır satır yuvarlama hatası birikmez.
struct Yuvarla {
    f: f64,
    toplam: i64,
    verilen: i64,
}

impl Yuvarla {
    fn new(f: f64) -> Self {
        Self { f, toplam: 0, verilen: 0 }
    }
    fn al(&mut self, v: i32) -> i32 {
        if v == 0 {
            return 0;
        }
        self.toplam += i64::from(v);
        let mut yeni = (self.toplam as f64 * self.f).round() as i64 - self.verilen;
        // Var olan bir adım kaybolmasın veya yön değiştirmesin
        if yeni * i64::from(v.signum()) <= 0 {
            yeni = i64::from(v.signum());
        }
        self.verilen += yeni;
        yeni as i32
    }
}

/// Kalıbın yoğunluğu, 1 cm'deki (ilmek, may) olarak.
fn kalip_yogunlugu(d: &FormDocument) -> (f64, f64) {
    let baz = d.header.density_base_mm.max(1.0);
    (d.header.density_x * 10.0 / baz, d.header.density_y * 10.0 / baz)
}

fn olcekle(asil: &FormDocument, en_yuzde: f64, boy_yuzde: f64, ayar: &Ayar) -> FormDocument {
    let mut doc = asil.clone();
    let fx = 1.0 + en_yuzde / 100.0;
    let fy = 1.0 + boy_yuzde / 100.0;
    // Yeni yoğunlukta aynı cm'yi vermek için ilmek/may katsayısı
    let (mut kx, mut ky) = (1.0, 1.0);
    if let Some((x, y)) = ayar.yog {
        let (eski_x, eski_y) = kalip_yogunlugu(asil);
        if eski_x > 0.0 && eski_y > 0.0 {
            kx = x / eski_x;
            ky = y / eski_y;
        }
        let baz = doc.header.density_base_mm.max(1.0);
        doc.header.density_x = x * baz / 10.0;
        doc.header.density_y = y * baz / 10.0;
    }
    let ayni = |v: f64| (v - 1.0).abs() < 1e-9;
    if ayni(fx) && ayni(fy) && ayni(kx) && ayni(ky) {
        return doc; // baz beden birebir aynı kalır
    }
    let hdr = doc.header.clone();
    let mm_modu = hdr.input_format == InputFormat::Mm;

    for (ei, el) in doc.elements.iter_mut().enumerate() {
        // Hariç tutulan eleman cm olarak aynı kalır, yalnızca yoğunluğa uyarlanır
        let haric = ayar.haric.get(ei).copied().unwrap_or(false);
        let (fx, fy) = if haric { (1.0, 1.0) } else { (fx, fy) };
        let aynali = el.mirrored;
        for side in [LineSide::Left, LineSide::Right] {
            // Aynalı elemanda sağ taraf soldan üretilir
            if aynali && side == LineSide::Right {
                continue;
            }
            let mut boy = Yuvarla::new(fy * ky);
            let mut en = Yuvarla::new(fx * kx);
            for line in el.lines_mut(side).iter_mut() {
                if mm_modu {
                    line.height_mm *= fy;
                    line.width_mm *= fx;
                    recalc_line_from_mm_for_side(line, &hdr, side);
                } else {
                    line.rows = boy.al(line.rows);
                    line.stitches = en.al(line.stitches);
                    recalc_line_from_stitches_and_rows_for_side(line, &hdr, side);
                }
            }
        }
        // İşaretler (yaka, ense vb. noktalar)
        for pts in [&mut el.left_points, &mut el.right_points] {
            for pt in pts.iter_mut() {
                for o in pt.offsets.iter_mut() {
                    o.x = (f64::from(o.x) * fx * kx).round() as i32;
                    o.y = (f64::from(o.y) * fy * ky).round() as i32;
                }
            }
        }
    }
    sync_all_mirrored_elements(&mut doc);
    auto_sync_closing_lines(&mut doc);
    doc
}

fn uzanti(d: &FormDocument) -> &'static str {
    if d.header.input_format == InputFormat::Mm {
        "shv"
    } else {
        "shp"
    }
}

/// Asıl kalıbın adı (dosya adı, yoksa kalıp adı).
fn kok_ad(d: &FormDocument) -> String {
    d.file_path
        .as_deref()
        .and_then(Path::file_stem)
        .map(|s| s.to_string_lossy().into_owned())
        .or_else(|| Some(d.header.name.trim().to_string()).filter(|s| !s.is_empty()))
        .unwrap_or_else(|| "Kalip".to_string())
        .replace(['\\', '/', ':', '*', '?', '"', '<', '>', '|'], "_")
}

/// Bir bedeni verilen yola yazar. Asıl belgeye dokunmaz.
fn yaz(beden: &FormDocument, yol: &Path) -> Result<(), String> {
    let mut d = beden.clone();
    d.header.write_protected = false;
    d.file_path = None;
    if let Some(ad) = yol.file_stem() {
        d.header.name = ad.to_string_lossy().into_owned();
    }
    if let Some(hata) =
        stoll_kalip_editoru::doubling_addon::validate_document_doubling_divisibility(&d)
    {
        return Err(hata);
    }
    match prepare_and_save_doc(&mut d, yol, true) {
        Ok(rapor) => match rapor.errors().next() {
            Some(h) => Err(format!("Kayıt uyarısı: {}", h.message)),
            None => Ok(()),
        },
        Err(e) => Err(e.to_string()),
    }
}

/// Var olan dosyanın üzerine yazmamak için _2, _3 … ekler.
fn bos_yol(klasor: &Path, ad: &str, uz: &str) -> PathBuf {
    let mut yol = klasor.join(format!("{ad}.{uz}"));
    let mut n = 2;
    while yol.exists() {
        yol = klasor.join(format!("{ad}_{n}.{uz}"));
        n += 1;
    }
    yol
}

/// Butona basıldıktan sonra her karede çağrılır.
/// Dönen belgeler yeni sekme olarak açılmalıdır.
pub fn show(ctx: &egui::Context, doc: &mut FormDocument, undo: &mut UndoStack) -> Vec<FormDocument> {
    let acik_id = egui::Id::new("beden_seti_acik");
    let mut yeni_belgeler = Vec::new();
    if !ctx.data(|d| d.get_temp::<bool>(acik_id).unwrap_or(false)) {
        return yeni_belgeler;
    }
    let kutu = ctx.data_mut(|d| {
        d.get_temp_mut_or_insert_with(egui::Id::new("beden_seti_durum"), || {
            Arc::new(Mutex::new(Durum::default()))
        })
        .clone()
    });
    let Ok(mut s) = kutu.lock() else {
        return yeni_belgeler;
    };
    let s = &mut *s;
    s.ayar.haric.resize(doc.elements.len(), false);

    let mut acik = true;
    let mut uygula = false;
    let mut ac_secili = false;
    let mut ac_hepsi = false;
    let mut kaydet_secili = false;
    let mut kaydet_hepsi = false;

    egui::Window::new("Beden Seti (XS – XXL)")
        .id(egui::Id::new("beden_seti_penceresi"))
        .open(&mut acik)
        .default_size(vec2(1020.0, 620.0))
        .min_size(vec2(700.0, 420.0))
        .collapsible(true)
        .resizable(true)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label("Adım  En %");
                ui.add(egui::DragValue::new(&mut s.adim_en).speed(0.1).range(0.0..=30.0));
                ui.label("Boy %");
                ui.add(egui::DragValue::new(&mut s.adim_boy).speed(0.1).range(0.0..=30.0));
                if ui.button("Tabloya doldur").clicked() {
                    s.adimdan_doldur();
                }
            });
            ui.horizontal(|ui| {
                ui.strong("İlmek yoğunluğu   1 cm en:");
                let (mut x, mut y) = s.ayar.yog.unwrap_or_else(|| kalip_yogunlugu(doc));
                let a = ui.add(egui::DragValue::new(&mut x).speed(0.05).range(0.1..=50.0).max_decimals(2));
                ui.label("ilmek");
                ui.strong("   1 cm boy:");
                let b = ui.add(egui::DragValue::new(&mut y).speed(0.05).range(0.1..=50.0).max_decimals(2));
                ui.label("may");
                if a.changed() || b.changed() {
                    s.ayar.yog = Some((x, y));
                }
                if ui.button("Kalıbın yoğunluğu").clicked() {
                    s.ayar.yog = None;
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.label("Ölçeklenecek elemanlar:");
                for (i, haric) in s.ayar.haric.iter_mut().enumerate() {
                    let mut dahil = !*haric;
                    ui.checkbox(&mut dahil, format!("Eleman {}", i + 1));
                    *haric = !dahil;
                }
            });
            ui.separator();

            // Değişmediyse hesabı tekrarlama
            let guncel = s.onbellek.as_ref().is_some_and(|(d, a, _)| {
                d.header == doc.header && d.elements == doc.elements && *a == s.ayar
            });
            if !guncel {
                let liste = (0..6)
                    .map(|i| {
                        let d = olcekle(doc, s.ayar.en[i], s.ayar.boy[i], &s.ayar);
                        let g = Arc::new(evaluate_document_geometry(&d));
                        (d, g)
                    })
                    .collect();
                s.onbellek = Some((doc.clone(), s.ayar.clone(), liste));
            }

            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(470.0);
                    egui::Grid::new("beden_tablo").striped(true).show(ui, |ui| {
                        for baslik in ["Göster", "Beden", "En %", "Boy %", "En cm", "Boy cm", "İlmek", "May", "Baz"] {
                            ui.strong(baslik);
                        }
                        ui.end_row();
                        for i in 0..6 {
                            ui.checkbox(&mut s.goster[i], "");
                            let ad = egui::RichText::new(ADLAR[i]).color(RENKLER[i]).strong();
                            if ui.selectable_label(s.secili == i, ad).clicked() {
                                s.secili = i;
                                s.goster[i] = true;
                            }
                            let baz_mi = s.ayar.baz == i;
                            for v in [&mut s.ayar.en[i], &mut s.ayar.boy[i]] {
                                ui.add_enabled(
                                    !baz_mi,
                                    egui::DragValue::new(v).speed(0.25).range(-60.0..=100.0),
                                );
                            }
                            if let Some((_, _, l)) = &s.onbellek {
                                let (d, g) = &l[i];
                                let (en_mm, boy_mm) = olculer(g);
                                ui.label(format!("{:.1}", en_mm / 10.0));
                                ui.label(format!("{:.1}", boy_mm / 10.0));
                                ui.label(mm_to_stitches(en_mm, &d.header).to_string());
                                ui.label(mm_to_rows(boy_mm, &d.header).to_string());
                            }
                            if ui.radio(baz_mi, "").clicked() && !baz_mi {
                                s.ayar.baz = i;
                                s.adimdan_doldur();
                            }
                            ui.end_row();
                        }
                    });
                    ui.add_space(8.0);
                    let ad = ADLAR[s.secili];
                    if ui.button(format!("💾 {ad} bedenini kaydet…")).clicked() {
                        kaydet_secili = true;
                    }
                    if ui.button("💾 İşaretli bedenleri ayrı ayrı kaydet…").clicked() {
                        kaydet_hepsi = true;
                    }
                    ui.separator();
                    if ui.button(format!("{ad} bedenini yeni sekmede aç")).clicked() {
                        ac_secili = true;
                    }
                    if ui.button("Tüm bedenleri yeni sekmelerde aç").clicked() {
                        ac_hepsi = true;
                    }
                    if ui
                        .button(format!("{ad} ölçüsünü bu kalıba uygula (Geri Al ile döner)"))
                        .clicked()
                    {
                        uygula = true;
                    }
                    if !s.mesaj.is_empty() {
                        ui.separator();
                        ui.label(&s.mesaj);
                    }
                });
                ui.separator();
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        ui.label("Hizala:");
                        ui.radio_value(&mut s.hiza, Hiza::Alt, "Alttan");
                        ui.radio_value(&mut s.hiza, Hiza::Orta, "Ortadan");
                        ui.radio_value(&mut s.hiza, Hiza::Ust, "Üstten (yaka)");
                        if ui.button("Sığdır").clicked() {
                            s.zoom = 1.0;
                            s.kaydir = egui::Vec2::ZERO;
                        }
                    });
                    ui.label("Çizgiye tıkla: bedeni seç  •  Çift tıkla: kaydet");
                    if onizleme(ui, s) {
                        kaydet_secili = true;
                    }
                });
            });
        });

    if let Some((_, _, liste)) = &s.onbellek {
        let hazirla = |i: usize| {
            let mut d = liste[i].0.clone();
            d.header.name = format!("{} {}", d.header.name, ADLAR[i]).trim().to_string();
            d.header.write_protected = false;
            d.file_path = None; // asıl dosyanın üzerine yazılmasın
            d.dirty = true;
            d
        };
        if ac_secili {
            yeni_belgeler.push(hazirla(s.secili));
        }
        if ac_hepsi {
            yeni_belgeler.extend((0..6).map(hazirla));
        }
        if kaydet_secili {
            let i = s.secili;
            let d = &liste[i].0;
            let uz = uzanti(d);
            let _ust = stoll_kalip_editoru::catalog::suspend_topmost_for_native_dialog();
            let mut pencere = rfd::FileDialog::new()
                .set_file_name(&format!("{}_{}.{uz}", kok_ad(doc), ADLAR[i]))
                .add_filter("Stoll Kalıp", &[uz]);
            if let Some(k) = doc.file_path.as_deref().and_then(Path::parent) {
                pencere = pencere.set_directory(k);
            }
            if let Some(yol) = pencere.save_file() {
                s.mesaj = match yaz(d, &yol) {
                    Ok(()) => format!("{} kaydedildi: {}", ADLAR[i], yol.display()),
                    Err(e) => format!("{}: {e}", ADLAR[i]),
                };
            }
        }
        if kaydet_hepsi {
            let _ust = stoll_kalip_editoru::catalog::suspend_topmost_for_native_dialog();
            let mut pencere = rfd::FileDialog::new().set_title("Bedenlerin kaydedileceği klasör");
            if let Some(k) = doc.file_path.as_deref().and_then(Path::parent) {
                pencere = pencere.set_directory(k);
            }
            if let Some(klasor) = pencere.pick_folder() {
                let mut sayi = 0;
                let mut hatalar = Vec::new();
                for i in (0..6).filter(|&i| s.goster[i]) {
                    let d = &liste[i].0;
                    let ad = format!("{}_{}", kok_ad(doc), ADLAR[i]);
                    match yaz(d, &bos_yol(&klasor, &ad, uzanti(d))) {
                        Ok(()) => sayi += 1,
                        Err(e) => hatalar.push(format!("{}: {e}", ADLAR[i])),
                    }
                }
                s.mesaj = format!("{sayi} beden kaydedildi: {}", klasor.display());
                if !hatalar.is_empty() {
                    s.mesaj = format!("{}\n{}", s.mesaj, hatalar.join("\n"));
                }
            }
        }
        if uygula {
            undo.push("Beden uygula", doc);
            *doc = liste[s.secili].0.clone();
            doc.dirty = true;
            // Uygulanan beden yeni baz olur; yüzdeler ona göre yeniden hesaplanır
            let (ex, ey) = (s.ayar.en[s.secili], s.ayar.boy[s.secili]);
            for i in 0..6 {
                s.ayar.en[i] = ((100.0 + s.ayar.en[i]) / (100.0 + ex) - 1.0) * 100.0;
                s.ayar.boy[i] = ((100.0 + s.ayar.boy[i]) / (100.0 + ey) - 1.0) * 100.0;
            }
            s.ayar.baz = s.secili;
            s.ayar.yog = None; // yeni yoğunluk artık kalıbın kendisinde
        }
    }
    // Yeni sekme açılınca pencere kapanır: yüzdeler yeni bedenin üstüne tekrar binmesin
    if !acik || ac_secili || ac_hepsi {
        ctx.data_mut(|d| d.insert_temp(acik_id, false));
    }
    yeni_belgeler
}

fn cizgi_noktalari(g: &DocumentGeometry) -> Vec<Vec<(f64, f64)>> {
    let mut cizgiler = Vec::new();
    for eg in &g.elements {
        for seg in eg.left_segments.iter().chain(eg.right_segments.iter()) {
            let mut c = vec![(seg.start_mm.x, seg.start_mm.y)];
            c.extend(seg.polyline_mm.iter().map(|p| (p.x, p.y)));
            c.push((seg.end_mm.x, seg.end_mm.y));
            cizgiler.push(c);
        }
    }
    cizgiler
}

/// (min x, min y, max x, max y)
fn sinirlar(cizgiler: &[Vec<(f64, f64)>]) -> (f64, f64, f64, f64) {
    let mut s = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for &(x, y) in cizgiler.iter().flatten() {
        s = (s.0.min(x), s.1.min(y), s.2.max(x), s.3.max(y));
    }
    s
}

/// Kalıbın bütününün (en, boy) ölçüsü, mm.
fn olculer(g: &DocumentGeometry) -> (f64, f64) {
    let (x0, y0, x1, y1) = sinirlar(&cizgi_noktalari(g));
    ((x1 - x0).max(0.0), (y1 - y0).max(0.0))
}

/// Bedenleri aynı ölçekte üst üste çizer. Tekerlek: yakınlaştır, sürükle: kaydır.
/// Dönen değer: bir çizgiye çift tıklandı mı.
fn onizleme(ui: &mut egui::Ui, s: &mut Durum) -> bool {
    let boyut = ui.available_size().max(vec2(300.0, 340.0));
    let (resp, painter) = ui.allocate_painter(boyut, Sense::click_and_drag());
    let alan = resp.rect;
    painter.rect_filled(alan, 4.0, Color32::WHITE);
    if resp.dragged() {
        s.kaydir += resp.drag_delta();
    }
    if resp.hovered() {
        let teker = ui.input(|i| i.smooth_scroll_delta.y);
        s.zoom = (s.zoom * (1.0 + teker * 0.002)).clamp(0.2, 12.0);
    }
    let Some((_, _, liste)) = &s.onbellek else {
        return false;
    };

    // (beden, çizgiler, min x, min y, max x, max y)
    let mut sekiller = Vec::new();
    for i in (0..6).filter(|&i| s.goster[i]) {
        let cizgiler = cizgi_noktalari(&liste[i].1);
        let (x0, y0, x1, y1) = sinirlar(&cizgiler);
        if x0 <= x1 {
            sekiller.push((i, cizgiler, x0, y0, x1, y1));
        }
    }

    let gen = sekiller.iter().map(|k| k.4 - k.2).fold(1.0, f64::max);
    let yuk = sekiller.iter().map(|k| k.5 - k.3).fold(1.0, f64::max);
    let olcek = ((f64::from(alan.width()) - 30.0) / gen)
        .min((f64::from(alan.height()) - 30.0) / yuk) as f32
        * s.zoom;
    let merkez = alan.center() + s.kaydir;
    let painter = painter.with_clip_rect(alan);

    // Seçili beden en son (en üstte) ve kalın çizilir
    sekiller.sort_by_key(|k| k.0 == s.secili);
    let imlec = resp.hover_pos();
    let mut yakin: Vec<usize> = Vec::new(); // imlecin altındaki bedenler
    for (i, cizgiler, x0, y0, x1, y1) in &sekiller {
        let cx = (x0 + x1) * 0.5;
        let kayma_y = match s.hiza {
            Hiza::Alt => y0 + yuk * 0.5,
            Hiza::Orta => (y0 + y1) * 0.5,
            Hiza::Ust => y1 - yuk * 0.5,
        };
        let kalinlik = if *i == s.secili { 2.6 } else { 1.2 };
        for c in cizgiler {
            let nokta: Vec<Pos2> = c
                .iter()
                .map(|&(x, y)| merkez + vec2((x - cx) as f32, -(y - kayma_y) as f32) * olcek)
                .collect();
            if let Some(p) = imlec {
                if !yakin.contains(i) && nokta.windows(2).any(|w| uzaklik(p, w[0], w[1]) <= 7.0) {
                    yakin.push(*i);
                }
            }
            painter.add(egui::Shape::line(nokta, Stroke::new(kalinlik, RENKLER[*i])));
        }
    }

    if yakin.is_empty() {
        return false;
    }
    yakin.sort_unstable();
    if resp.double_clicked() {
        return yakin.contains(&s.secili);
    }
    if resp.clicked() {
        // Üst üste binen yerde her tıklama sıradaki bedene geçer
        s.secili = match yakin.iter().position(|&i| i == s.secili) {
            Some(k) => yakin[(k + 1) % yakin.len()],
            None => yakin[0],
        };
    }
    let adlar: Vec<&str> = yakin.iter().map(|&i| ADLAR[i]).collect();
    resp.on_hover_text_at_pointer(adlar.join(" / "));
    false
}

/// Noktanın doğru parçasına uzaklığı (piksel).
fn uzaklik(p: Pos2, a: Pos2, b: Pos2) -> f32 {
    let ab = b - a;
    let t = ((p - a).dot(ab) / ab.length_sq().max(1e-6)).clamp(0.0, 1.0);
    p.distance(a + ab * t)
}
