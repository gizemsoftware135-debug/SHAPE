//! Beden Seti (XS … XXL): % oranıyla en/boy büyütme-küçültme ve üst üste canlı ön izleme.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use egui::{vec2, Color32, Pos2, Sense, Stroke};

use stoll_kalip_editoru::io::prepare_and_save_doc;
use stoll_kalip_editoru::math::{
    auto_sync_closing_lines, closing_line_index, evaluate_document_geometry,
    recalc_line_from_mm_for_side, recalc_line_from_stitches_and_rows_for_side, SegmentSpan,
    snapshot_endline_distances, sync_all_endline_elements, sync_all_mirrored_elements, DocumentGeometry,
};
use stoll_kalip_editoru::model::{
    ElementType, FormDocument, FormHeader, InputFormat, LineSegment, LineSide, ShapeElement, UndoStack,
};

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
    /// Yaka açıklığı (en) ve düşüklüğü (boy) yüzdeleri
    yaka_en: [f64; 6],
    yaka_boy: [f64; 6],
    /// Artırma ve reglan için gövde oranına eklenen yüzdeler
    art_boy: [f64; 6],
    art_en: [f64; 6],
    reg_boy: [f64; 6],
    reg_en: [f64; 6],
    /// Toplam boy gövde oranında kalsın; fark düz kısımdan alınır
    boy_sabit: bool,
    /// Hangi elemanlar yaka
    yaka: Vec<bool>,
    /// Yeni ilmek yoğunluğu (1 cm en'de ilmek, 1 cm boy'da may). None: kalıbın kendi yoğunluğu.
    yog: Option<(f64, f64)>,
}

/// Kalıbın bir hali ve o haldeki beden ayarları.
#[derive(Clone)]
struct Iz {
    header: FormHeader,
    elements: Vec<ShapeElement>,
    ayar: Ayar,
}

impl Iz {
    fn al(d: &FormDocument, ayar: &Ayar) -> Self {
        Self { header: d.header.clone(), elements: d.elements.clone(), ayar: ayar.clone() }
    }
    fn ayni(&self, d: &FormDocument) -> bool {
        self.header == d.header && self.elements == d.elements
    }
}

struct Durum {
    /// Her uygulama için [önceki, sonraki] hal
    izler: Vec<[Iz; 2]>,
    ayar: Ayar,
    adim_en: f64,
    adim_boy: f64,
    adim_yaka_en: f64,
    adim_yaka_boy: f64,
    goster: [bool; 6],
    secili: usize,
    hiza: Hiza,
    zoom: f32,
    kaydir: egui::Vec2,
    mesaj: String,
    /// Sağ tarafta çizim yerine ölçü tablosu gösterilsin
    tablo: bool,
    /// Tablodaki işaret kuralı: true = artırma +, reglan −
    orgu_isareti: bool,
    /// false: ilmek/may (ana tablo gibi), true: cm
    cm: bool,
    /// Çizimde orijinale göre değişen kenarlar ve ölçüleri gösterilsin
    isaretle: bool,
    /// Sırada bekleyen kayıt: (kalan kare, hepsi mi)
    bekleyen: Option<(u8, bool)>,
    onbellek: Option<(FormDocument, Ayar, Vec<(FormDocument, Arc<DocumentGeometry>)>)>,
}

impl Default for Durum {
    fn default() -> Self {
        let mut d = Self {
            ayar: Ayar {
                baz: 1,
                en: [0.0; 6],
                boy: [0.0; 6],
                haric: Vec::new(),
                yaka_en: [0.0; 6],
                yaka_boy: [0.0; 6],
                yaka: Vec::new(),
                art_boy: [0.0; 6],
                art_en: [0.0; 6],
                reg_boy: [0.0; 6],
                reg_en: [0.0; 6],
                boy_sabit: true,
                yog: None,
            },
            adim_en: 5.0,
            adim_boy: 3.0,
            adim_yaka_en: 3.0,
            adim_yaka_boy: 2.0,
            goster: [false; 6],
            secili: 2,
            hiza: Hiza::Alt,
            zoom: 1.0,
            kaydir: egui::Vec2::ZERO,
            mesaj: String::new(),
            tablo: false,
            orgu_isareti: true,
            cm: false,
            isaretle: true,
            izler: Vec::new(),
            bekleyen: None,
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
            self.ayar.yaka_en[i] = fark * self.adim_yaka_en;
            self.ayar.yaka_boy[i] = fark * self.adim_yaka_boy;
            self.ayar.art_boy[i] = 0.0;
            self.ayar.art_en[i] = 0.0;
            self.ayar.reg_boy[i] = 0.0;
            self.ayar.reg_en[i] = 0.0;
        }
    }
}

/// Toplam üzerinden yuvarlar: satır satır yuvarlama hatası birikmez.
#[derive(Default)]
struct Yuvarla {
    hedef: f64,
    verilen: i64,
}

impl Yuvarla {
    fn al(&mut self, v: i32, f: f64) -> i32 {
        if v == 0 {
            return 0;
        }
        self.hedef += f64::from(v) * f;
        let mut yeni = self.hedef.round() as i64 - self.verilen;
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

fn olcekle(asil: &FormDocument, beden: usize, ayar: &Ayar) -> FormDocument {
    let (en_yuzde, boy_yuzde) = (ayar.en[beden], ayar.boy[beden]);
    let yaka_fx = 1.0 + ayar.yaka_en[beden] / 100.0;
    let yaka_fy = 1.0 + ayar.yaka_boy[beden] / 100.0;
    // Bitiş çizgisine bağlı elemanların (yaka vb.) asıl mesafeleri
    let bitis_mesafeleri = snapshot_endline_distances(asil);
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
    // Artırma / reglan: gövde oranı + ek yüzde
    let art = (fx + ayar.art_en[beden] / 100.0, fy + ayar.art_boy[beden] / 100.0);
    let reg = (fx + ayar.reg_en[beden] / 100.0, fy + ayar.reg_boy[beden] / 100.0);
    let ayni = |v: f64| (v - 1.0).abs() < 1e-9;
    if [fx, fy, kx, ky, yaka_fx, yaka_fy, art.0, art.1, reg.0, reg.1].iter().all(|&v| ayni(v)) {
        return doc; // baz beden birebir aynı kalır
    }
    let hdr = doc.header.clone();
    let mm_modu = hdr.input_format == InputFormat::Mm;

    for (ei, el) in doc.elements.iter_mut().enumerate() {
        // Hariç tutulan eleman cm olarak aynı kalır, yalnızca yoğunluğa uyarlanır
        let haric = ayar.haric.get(ei).copied().unwrap_or(false);
        let yaka = ayar.yaka.get(ei).copied().unwrap_or(false);
        let (fx, fy) = match (haric, yaka) {
            (true, _) => (1.0, 1.0),
            (false, true) => (yaka_fx, yaka_fy),
            (false, false) => (fx, fy),
        };
        let govde = !haric && !yaka;
        let aynali = el.mirrored;
        for side in [LineSide::Left, LineSide::Right] {
            // Aynalı elemanda sağ taraf soldan üretilir
            if aynali && side == LineSide::Right {
                continue;
            }
            // Dışa doğru giden çizgi artırma, içe doğru giden reglan (eksiltme)
            let disa = if side == LineSide::Left { -1.0 } else { 1.0 };
            // [boy, en] için ayrı ayrı: düz/taban, artırma, reglan
            let mut yuv: [[Yuvarla; 2]; 3] = Default::default();
            let (mut asil_may, mut asil_mm) = (0i64, 0.0f64);
            for line in el.lines_mut(side).iter_mut() {
                let yon = if mm_modu {
                    line.width_mm * disa
                } else {
                    f64::from(line.stitches) * disa
                };
                let egik = if mm_modu { line.height_mm > 0.0 } else { line.rows > 0 };
                let (tur, (lx, ly)) = match (govde && egik, yon) {
                    (true, y) if y > 0.0 => (1, art),
                    (true, y) if y < 0.0 => (2, reg),
                    _ => (0, (fx, fy)),
                };
                asil_may += i64::from(line.rows);
                asil_mm += line.height_mm;
                if mm_modu {
                    line.height_mm *= ly;
                    line.width_mm *= lx;
                    recalc_line_from_mm_for_side(line, &hdr, side);
                } else {
                    line.rows = yuv[tur][0].al(line.rows, ly * ky);
                    line.stitches = yuv[tur][1].al(line.stitches, lx * kx);
                    recalc_line_from_stitches_and_rows_for_side(line, &hdr, side);
                }
            }
            if !(govde && ayar.boy_sabit) {
                continue;
            }
            // Boyu korumak için farkı en uzun düz çizgiye ver
            let lines = el.lines_mut(side);
            if mm_modu {
                let fark = asil_mm * fy - lines.iter().map(|l| l.height_mm).sum::<f64>();
                let duz = lines
                    .iter_mut()
                    .filter(|l| l.height_mm > 0.0 && l.width_mm == 0.0)
                    .max_by(|a, b| a.height_mm.total_cmp(&b.height_mm));
                if let Some(line) = duz.filter(|_| fark.abs() > 0.01) {
                    line.height_mm = (line.height_mm + fark).max(1.0);
                    recalc_line_from_mm_for_side(line, &hdr, side);
                }
            } else {
                let hedef = (asil_may as f64 * fy * ky).round() as i64;
                let fark = hedef - lines.iter().map(|l| i64::from(l.rows)).sum::<i64>();
                let duz = lines
                    .iter_mut()
                    .filter(|l| l.rows > 0 && l.stitches == 0)
                    .max_by_key(|l| l.rows);
                if let Some(line) = duz.filter(|_| fark != 0) {
                    line.rows = (i64::from(line.rows) + fark).max(1) as i32;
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
    // Tabloda boy elle değiştirildiğindeki gibi: yaka vb. bitiş çizgisine yeniden oturtulur
    sync_all_endline_elements(&mut doc, &bitis_mesafeleri);
    sync_all_mirrored_elements(&mut doc);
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
    prepare_and_save_doc(&mut d, yol, false).map_err(|e| e.to_string())?;
    Ok(())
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

#[derive(Default)]
struct Eylem {
    uygula: bool,
    geri: bool,
    ileri: bool,
    ac_secili: bool,
    ac_hepsi: bool,
    kaydet_secili: bool,
    kaydet_hepsi: bool,
}

/// Yalnızca bu pencerede yazıları ve tıklama alanlarını büyütür.
fn buyuk_yazi(ui: &mut egui::Ui) {
    let stil = ui.style_mut();
    for (tur, boyut) in [
        (egui::TextStyle::Small, 12.0),
        (egui::TextStyle::Body, 14.0),
        (egui::TextStyle::Button, 14.0),
        (egui::TextStyle::Monospace, 13.0),
        (egui::TextStyle::Heading, 16.0),
    ] {
        stil.text_styles.insert(tur, egui::FontId::proportional(boyut));
    }
    stil.spacing.interact_size.y = 20.0;
    stil.spacing.button_padding = vec2(7.0, 2.0);
    stil.spacing.item_spacing = vec2(6.0, 2.0);
    stil.spacing.slider_width = 140.0;
    stil.spacing.icon_width = 16.0;
}

/// Üstteki büyük renkli beden butonları.
fn beden_secici(ui: &mut egui::Ui, s: &mut Durum) {
    ui.horizontal_wrapped(|ui| {
        for i in 0..6 {
            let secili = s.secili == i;
            let ad = if s.ayar.baz == i {
                format!("{} (baz)", ADLAR[i])
            } else {
                ADLAR[i].to_string()
            };
            let yazi = egui::RichText::new(ad)
                .size(16.0)
                .strong()
                .color(if secili { Color32::WHITE } else { RENKLER[i] });
            let buton = egui::Button::new(yazi)
                .fill(if secili { RENKLER[i] } else { Color32::WHITE })
                .stroke(Stroke::new(2.0, RENKLER[i]))
                .min_size(vec2(72.0, 28.0));
            if ui.add(buton).clicked() {
                s.secili = i;
                s.goster[i] = true;
            }
        }
    });
}

/// Bir tarafın ölçüleri: [Boy, Alt en, En geniş, Üst en]. Ana tablodaki
/// `side_sizes` ile aynı hesap: programın geometrisinden, bitiş çizgisi hariç.
fn taraf_olculeri(segments: &[SegmentSpan], bitis: Option<usize>, cm: bool, mm: bool) -> [f64; 4] {
    let Some(ilk) = segments.first() else {
        return [0.0; 4];
    };
    let mm_kullan = cm || mm;
    let olcek = if cm { 0.1 } else { 1.0 };
    let (x0, y0) = if mm_kullan {
        (ilk.start_mm.x, ilk.start_mm.y)
    } else {
        (ilk.start_st.0 as f64, ilk.start_st.1 as f64)
    };
    let (mut boy, mut alt, mut genis, mut ust) = (0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64);
    for seg in segments.iter().filter(|s| Some(s.line_index) != bitis) {
        let (x, y) = if mm_kullan {
            (seg.end_mm.x, seg.end_mm.y)
        } else {
            (seg.end_st.0 as f64, seg.end_st.1 as f64)
        };
        boy = (y - y0) * olcek;
        ust = (x - x0).abs() * olcek;
        if seg.line_index == 0 {
            alt = ust;
        }
        let poly = if mm_kullan { &seg.polyline_mm } else { &seg.polyline_st };
        for nokta in poly {
            genis = genis.max((nokta.x - x0).abs() * olcek);
        }
    }
    [boy, alt, genis, ust]
}

/// Ana gövdenin ölçüleri: (sol, sağ, toplam en).
fn grid_olculeri(d: &FormDocument, g: &DocumentGeometry, cm: bool) -> ([f64; 4], [f64; 4], f64) {
    let idx = d
        .elements
        .iter()
        .position(|e| e.element_type() == ElementType::BasicShape)
        .unwrap_or(0);
    let (Some(el), Some(eg)) = (d.elements.get(idx), g.elements.get(idx)) else {
        return ([0.0; 4], [0.0; 4], 0.0);
    };
    let mm = d.header.input_format == InputFormat::Mm;
    let sol_bitis = closing_line_index(el, LineSide::Left);
    let sag_bitis = if el.mirrored && el.lines(LineSide::Right).is_empty() {
        sol_bitis
    } else {
        closing_line_index(el, LineSide::Right)
    };
    let toplam = if cm {
        eg.max_width_mm / 10.0
    } else if mm {
        eg.max_width_mm
    } else {
        f64::from(eg.max_width_stitches)
    };
    (
        taraf_olculeri(&eg.left_segments, sol_bitis, cm, mm),
        taraf_olculeri(&eg.right_segments, sag_bitis, cm, mm),
        toplam,
    )
}

/// Seçili birimde sayı: cm/mm ondalıklı, ilmek/may tam.
fn yaz_sayi(v: f64, cm: bool, mm: bool) -> String {
    if cm || mm {
        format!("{v:.1}")
    } else {
        format!("{v:.0}")
    }
}

/// NumericUpDown: [−] değer [+]. Değer kutusuna tıklayıp sayı da yazılabilir.
fn numeric(
    ui: &mut egui::Ui,
    deger: &mut f64,
    adim: f64,
    (en_az, en_cok): (f64, f64),
    ek: &str,
) -> bool {
    let onceki = *deger;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        if ui.add_sized(vec2(22.0, 22.0), egui::Button::new("−")).clicked() {
            *deger = (*deger - adim).max(en_az);
        }
        ui.add_sized(
            vec2(68.0, 22.0),
            egui::DragValue::new(deger)
                .speed(adim * 0.2)
                .range(en_az..=en_cok)
                .max_decimals(2)
                .suffix(ek),
        );
        if ui.add_sized(vec2(22.0, 22.0), egui::Button::new("+")).clicked() {
            *deger = (*deger + adim).min(en_cok);
        }
    });
    *deger != onceki
}

/// Sol sütun: yan yana iki ayar grubu, altında butonlar ve sol/sağ sonuçlar.
fn ust_panel(
    ui: &mut egui::Ui,
    s: &mut Durum,
    doc: &FormDocument,
    e: &mut Eylem,
    (geri_var, ileri_var): (bool, bool),
) {
    let secili = s.secili;
    let ad = ADLAR[secili];
    let serbest = s.ayar.baz != secili;
    const ORAN: (f64, f64) = (-60.0, 100.0);

    ui.horizontal_top(|ui| {
        // 1. GRUP: seçili bedenin oranları
        ui.group(|ui| {
            ui.vertical(|ui| {
                let baslik = if serbest {
                    format!("{ad} oranları (%)")
                } else {
                    format!("{ad} orijinal")
                };
                ui.label(egui::RichText::new(baslik).strong().color(RENKLER[secili]));
                ui.add_enabled_ui(serbest, |ui| {
                    egui::Grid::new("oranlar").num_columns(2).show(ui, |ui| {
                        let a = &mut s.ayar;
                        for (etiket, deger) in [
                            ("Gövde en", &mut a.en[secili]),
                            ("Gövde boy", &mut a.boy[secili]),
                            ("Artırma eni", &mut a.art_en[secili]),
                            ("Artırma boyu", &mut a.art_boy[secili]),
                            ("Reglan eni", &mut a.reg_en[secili]),
                            ("Reglan boyu", &mut a.reg_boy[secili]),
                            ("Yaka açıklığı", &mut a.yaka_en[secili]),
                            ("Yaka düşük.", &mut a.yaka_boy[secili]),
                        ] {
                            ui.label(etiket);
                            numeric(ui, deger, 0.5, ORAN, "");
                            ui.end_row();
                        }
                    });
                });
            });
        });

        // 2. GRUP: yoğunluk ve beden arası artışlar
        ui.group(|ui| {
            ui.vertical(|ui| {
                ui.strong("Kalıp ayarları");
                egui::Grid::new("kalip_ayar").num_columns(2).show(ui, |ui| {
                    let (mut x, mut y) = s.ayar.yog.unwrap_or_else(|| kalip_yogunlugu(doc));
                    ui.label("1 cm ilmek");
                    let a = numeric(ui, &mut x, 0.1, (0.1, 50.0), "");
                    ui.end_row();
                    ui.label("1 cm may");
                    let b = numeric(ui, &mut y, 0.1, (0.1, 50.0), "");
                    ui.end_row();
                    if a || b {
                        s.ayar.yog = Some((x, y));
                    }
                    for (etiket, deger) in [
                        ("Arası en %", &mut s.adim_en),
                        ("Arası boy %", &mut s.adim_boy),
                        ("Arası yaka en", &mut s.adim_yaka_en),
                        ("Arası yaka boy", &mut s.adim_yaka_boy),
                    ] {
                        ui.label(etiket);
                        numeric(ui, deger, 0.5, (0.0, 30.0), "");
                        ui.end_row();
                    }
                });
                if ui.button("Arayı hepsine uygula").clicked() {
                    s.adimdan_doldur();
                }
                if ui.button("Yoğunluğu sıfırla").clicked() {
                    s.ayar.yog = None;
                }
            });
        });
    });

    ui.horizontal_wrapped(|ui| {
        ui.strong("Orijinal:");
        for i in 0..6 {
            if ui.radio(s.ayar.baz == i, ADLAR[i]).clicked() && s.ayar.baz != i {
                s.ayar.baz = i;
                s.adimdan_doldur();
            }
        }
    });
    ui.checkbox(&mut s.ayar.boy_sabit, "Toplam boy sabit");
    for i in 0..s.ayar.haric.len() {
        ui.horizontal(|ui| {
            ui.label(format!("Eleman {}:", i + 1));
            let mut dahil = !s.ayar.haric[i];
            ui.checkbox(&mut dahil, "ölçekle");
            s.ayar.haric[i] = !dahil;
            ui.checkbox(&mut s.ayar.yaka[i], "yaka");
        });
    }

    ui.separator();
    // İşlem butonları: iki sütun, eşit genişlikte
    let buton = |ui: &mut egui::Ui, acik: bool, metin: String| {
        ui.add_enabled(acik, egui::Button::new(metin).min_size(vec2(196.0, 28.0)))
            .clicked()
    };
    egui::Grid::new("islemler").num_columns(2).show(ui, |ui| {
        e.uygula |= buton(ui, true, format!("✔ {ad} forma uygula"));
        e.kaydet_secili |= buton(ui, true, format!("💾 {ad} kaydet"));
        ui.end_row();
        e.geri |= buton(ui, geri_var, "↶ Geri Al".to_string());
        e.ileri |= buton(ui, ileri_var, "↷ İleri Al".to_string());
        ui.end_row();
        e.ac_secili |= buton(ui, true, format!("{ad} yeni sekme"));
        e.ac_hepsi |= buton(ui, true, "Tümü yeni sekme".to_string());
        ui.end_row();
        e.kaydet_hepsi |= buton(ui, true, "💾 Tümünü kaydet".to_string());
        ui.end_row();
    });
    if !s.mesaj.is_empty() {
        ui.label(&s.mesaj);
    }

    // Ana tablodaki Sol / Sağ ölçü kutusunun aynısı: orijinal → seçili beden
    if let Some((_, _, l)) = &s.onbellek {
        let cm = s.cm;
        let mm = doc.header.input_format == InputFormat::Mm;
        let g0 = evaluate_document_geometry(doc);
        let eski = grid_olculeri(doc, &g0, cm);
        let yeni = grid_olculeri(&l[secili].0, &l[secili].1, cm);
        ui.separator();
        ui.horizontal(|ui| {
            ui.strong("Birim:");
            ui.radio_value(&mut s.cm, false, if mm { "mm" } else { "İlmek / May" });
            ui.radio_value(&mut s.cm, true, "cm");
        });
        egui::Grid::new("sonuclar").striped(true).show(ui, |ui| {
            for b in ["", "Sol", "Sol yeni", "Sağ", "Sağ yeni"] {
                ui.strong(b);
            }
            ui.end_row();
            for (k, etiket) in ["Boy", "Alt en", "En geniş", "Üst en"].into_iter().enumerate() {
                ui.label(etiket);
                for (e0, y0) in [(eski.0, yeni.0), (eski.1, yeni.1)] {
                    ui.label(yaz_sayi(e0[k], cm, mm));
                    ui.strong(yaz_sayi(y0[k], cm, mm));
                }
                ui.end_row();
            }
        });
        ui.strong(format!(
            "Toplam en: {} → {}",
            yaz_sayi(eski.2, cm, mm),
            yaz_sayi(yeni.2, cm, mm)
        ));
    }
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
    for el in doc.elements.iter().skip(s.ayar.yaka.len()) {
        s.ayar.yaka.push(matches!(el.art_tag_id, 2 | 7)); // yaka elemanı türleri
    }
    s.ayar.yaka.truncate(doc.elements.len());

    // Ana formdan veya buradan Geri/İleri Al yapılınca yüzdeler de eski haline döner
    if let Some(iz) = s.izler.iter().flatten().find(|iz| iz.ayni(doc)) {
        let degisti = s.onbellek.as_ref().is_some_and(|(d, _, _)| !iz.ayni(d));
        if degisti {
            s.ayar = iz.ayar.clone();
        }
    }
    let geri_var = s.izler.iter().any(|p| p[1].ayni(doc));
    let ileri_var = s.izler.iter().any(|p| p[0].ayni(doc));

    let mut acik = true;
    let mut e = Eylem::default();

    // Değişmediyse hesabı tekrarlama
    let guncel = s.onbellek.as_ref().is_some_and(|(d, a, _)| {
        d.header == doc.header && d.elements == doc.elements && *a == s.ayar
    });
    if !guncel {
        let liste = (0..6)
            .map(|i| {
                let d = olcekle(doc, i, &s.ayar);
                let g = Arc::new(evaluate_document_geometry(&d));
                (d, g)
            })
            .collect();
        s.onbellek = Some((doc.clone(), s.ayar.clone(), liste));
        ctx.request_repaint();
    }

    // Ayrı bir Windows penceresi: başlığından tutup 2. ekrana taşınabilir
    let pencere = egui::ViewportBuilder::default()
        .with_title("Beden Seti")
        // Ekranı kaplayarak açılır, böylece her çözünürlükte sığar
        .with_maximized(true)
        .with_inner_size([1000.0, 600.0])
        .with_min_inner_size([640.0, 360.0])
        // Dosya penceresi arkada kalmasın diye kayıt sırasında geçici olarak normale döner
        .with_window_level(if s.bekleyen.is_some() {
            egui::WindowLevel::Normal
        } else {
            egui::WindowLevel::AlwaysOnTop
        });
    ctx.show_viewport_immediate(
        egui::ViewportId::from_hash_of("beden_seti_ayri_pencere"),
        pencere,
        |ctx, _| {
            if ctx.input(|i| i.viewport().close_requested()) {
                acik = false;
            }
            let (ctrl_z, ctrl_y) = ctx.input(|i| {
                let c = i.modifiers.command;
                (
                    c && !i.modifiers.shift && i.key_pressed(egui::Key::Z),
                    c && (i.key_pressed(egui::Key::Y)
                        || (i.modifiers.shift && i.key_pressed(egui::Key::Z))),
                )
            });
            e.geri |= ctrl_z && geri_var;
            e.ileri |= ctrl_y && ileri_var;
            egui::CentralPanel::default().show(ctx, |ui| {
                buyuk_yazi(ui);
                beden_secici(ui, s);
                ui.separator();
                let yukseklik = ui.available_height();
                ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(460.0);
                    egui::ScrollArea::vertical()
                        .id_salt("beden_sol")
                        .max_height(yukseklik)
                        .show(ui, |ui| ust_panel(ui, s, doc, &mut e, (geri_var, ileri_var)));
                });
                ui.separator();
                ui.vertical(|ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.selectable_value(&mut s.tablo, false, "📐 Çizim");
                            ui.selectable_value(&mut s.tablo, true, "📋 Değişen ölçüler");
                            if s.tablo {
                                ui.separator();
                                ui.radio_value(&mut s.orgu_isareti, true, "Artırma + / Reglan −");
                                ui.radio_value(&mut s.orgu_isareti, false, "Sağa + / Sola −");
                            }
                        });
                        if s.tablo {
                            olcu_tablosu(ui, s, doc);
                            return;
                        }
                        ui.horizontal_wrapped(|ui| {
                            ui.checkbox(&mut s.isaretle, "Değişenleri işaretle");
                            ui.label("Ek olarak göster:");
                            for i in 0..6 {
                                let ad = egui::RichText::new(ADLAR[i]).color(RENKLER[i]).strong();
                                ui.checkbox(&mut s.goster[i], ad);
                            }
                        });
                        ui.horizontal_wrapped(|ui| {
                            ui.label("Hizala:");
                            ui.selectable_value(&mut s.hiza, Hiza::Alt, "Alttan");
                            ui.selectable_value(&mut s.hiza, Hiza::Orta, "Ortadan");
                            ui.selectable_value(&mut s.hiza, Hiza::Ust, "Yakadan");
                            ui.separator();
                            if ui.button("➕").clicked() {
                                s.zoom = (s.zoom * 1.25).min(12.0);
                            }
                            if ui.button("➖").clicked() {
                                s.zoom = (s.zoom / 1.25).max(0.2);
                            }
                            if ui.button("Sığdır").clicked() {
                                s.zoom = 1.0;
                                s.kaydir = egui::Vec2::ZERO;
                            }
                        });
                        if onizleme(ui, s) {
                            e.kaydet_secili = true;
                        }
                });
                });
            });
        },
    );
    let Eylem { uygula, geri, ileri, ac_secili, ac_hepsi, kaydet_secili, kaydet_hepsi } = e;
    let (mut simdi_secili, mut simdi_hepsi) = (false, false);
    match s.bekleyen {
        Some((0, hepsi)) => {
            s.bekleyen = None;
            simdi_secili = !hepsi;
            simdi_hepsi = hepsi;
        }
        Some((n, hepsi)) => s.bekleyen = Some((n - 1, hepsi)),
        None if kaydet_secili || kaydet_hepsi => s.bekleyen = Some((2, kaydet_hepsi)),
        None => {}
    }
    if s.bekleyen.is_some() || simdi_secili || simdi_hepsi {
        ctx.request_repaint(); // pencere seviyesi sonraki karede geri alınır
    }
    let (kaydet_secili, kaydet_hepsi) = (simdi_secili, simdi_hepsi);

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
                for i in 0..6 {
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
        if uygula
            && (doc.header != liste[s.secili].0.header || doc.elements != liste[s.secili].0.elements)
        {
            let onceki = Iz::al(doc, &s.ayar);
            undo.push("Beden uygula", doc);
            *doc = liste[s.secili].0.clone();
            doc.dirty = true;
            // Uygulanan beden yeni baz olur; yüzdeler ona göre yeniden hesaplanır
            let a = &mut s.ayar;
            // Ek yüzdeler gövdeden önce yeni baza çevrilir
            for (govde, ek) in [
                (&a.boy, &mut a.art_boy),
                (&a.en, &mut a.art_en),
                (&a.boy, &mut a.reg_boy),
                (&a.en, &mut a.reg_en),
            ] {
                let (gb, eb) = (govde[s.secili], ek[s.secili]);
                for i in 0..6 {
                    let yeni_govde = (100.0 + govde[i]) / (100.0 + gb) * 100.0;
                    let yeni_toplam = (100.0 + govde[i] + ek[i]) / (100.0 + gb + eb) * 100.0;
                    ek[i] = yeni_toplam - yeni_govde;
                }
            }
            for dizi in [&mut a.en, &mut a.boy, &mut a.yaka_en, &mut a.yaka_boy] {
                let yeni_baz = dizi[s.secili];
                for v in dizi.iter_mut() {
                    *v = ((100.0 + *v) / (100.0 + yeni_baz) - 1.0) * 100.0;
                }
            }
            s.ayar.baz = s.secili;
            s.ayar.yog = None; // yeni yoğunluk artık kalıbın kendisinde
            let sonraki = Iz::al(doc, &s.ayar);
            if s.izler.last().is_none_or(|p| !p[0].ayni(doc) && !p[1].ayni(doc)) {
                s.izler.push([onceki, sonraki]);
            }
            s.mesaj = format!("{} bedeni ana forma uygulandı.", ADLAR[s.secili]);
        }
    }
    if geri && undo.undo(doc) {
        doc.dirty = true;
        if let Some(iz) = s.izler.iter().flatten().find(|iz| iz.ayni(doc)) {
            s.ayar = iz.ayar.clone();
        }
        s.onbellek = None;
        s.mesaj = "Geri alındı.".to_string();
        ctx.request_repaint();
    } else if ileri && undo.redo(doc) {
        doc.dirty = true;
        if let Some(iz) = s.izler.iter().flatten().find(|iz| iz.ayni(doc)) {
            s.ayar = iz.ayar.clone();
        }
        s.onbellek = None;
        s.mesaj = "İleri alındı.".to_string();
        ctx.request_repaint();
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

/// Satırın karşılaştırma değeri (yönden bağımsız).
fn olcu(l: &LineSegment) -> (i32, i32) {
    (l.rows, l.stitches.abs())
}

/// Bedenleri aynı ölçekte üst üste çizer. Tekerlek: yakınlaştır, sürükle: kaydır.
/// Seçili bedenin sol/sağ çizgilerini "orijinal → yeni" olarak listeler.
fn olcu_tablosu(ui: &mut egui::Ui, s: &Durum, asil: &FormDocument) {
    let Some((_, _, liste)) = &s.onbellek else {
        return;
    };
    let yeni = &liste[s.secili].0;
    let (ex, ey) = kalip_yogunlugu(asil);
    let (yx, yy) = kalip_yogunlugu(yeni);
    let cm = |v: i32, yog: f64| f64::from(v.abs()) / yog.max(0.01);
    let kirmizi = Color32::from_rgb(0xD8, 0x43, 0x15);
    // Değişen değer kırmızı ve kalın
    let fark = |ui: &mut egui::Ui, eski: String, yeni: String| {
        if eski == yeni {
            ui.label(eski);
        } else {
            ui.label(egui::RichText::new(format!("{eski} → {yeni}")).color(kirmizi).strong());
        }
    };
    const TURLER: [&str; 4] = ["Taban/en", "Düz", "Artırma", "Reglan"];

    // [tür][sol/sağ] = (eski may, yeni may, eski ilmek, yeni ilmek)
    let mut toplam = [[(0i32, 0i32, 0i32, 0i32); 2]; 4];
    for (ei, (e1, e2)) in asil.elements.iter().zip(&yeni.elements).enumerate() {
        let yaka = s.ayar.yaka.get(ei).copied().unwrap_or(false);
        for (ti, side) in [LineSide::Left, LineSide::Right].into_iter().enumerate() {
            let disa = if side == LineSide::Left { -1 } else { 1 };
            for (a, b) in e1.lines(side).iter().zip(e2.lines(side).iter()) {
                let tur = if a.rows == 0 {
                    0
                } else if a.stitches == 0 {
                    1
                } else if a.stitches.signum() == disa {
                    2
                } else {
                    3
                };
                if !yaka {
                    let t = &mut toplam[tur][ti];
                    t.0 += a.rows;
                    t.1 += b.rows;
                    t.2 += a.stitches.abs();
                    t.3 += b.stitches.abs();
                }
            }
        }
    }

    ui.label(
        egui::RichText::new(format!("{} bedeni: orijinal → yeni", ADLAR[s.secili]))
            .size(17.0)
            .strong()
            .color(RENKLER[s.secili]),
    );
    egui::ScrollArea::both().id_salt("olcu_tablosu").show(ui, |ui| {
        ui.strong("Tüm bedenler (ana tablodaki ölçü kutusu gibi)");
        let mm = asil.header.input_format == InputFormat::Mm;
        egui::Grid::new("tum_bedenler").striped(true).show(ui, |ui| {
            for b in ["Beden", "Sol boy", "Sol en geniş", "Sağ boy", "Sağ en geniş", "Toplam en"] {
                ui.strong(b);
            }
            ui.end_row();
            for (i, (d, g)) in liste.iter().enumerate() {
                let (sol, sag, toplam) = grid_olculeri(d, g, s.cm);
                ui.label(egui::RichText::new(ADLAR[i]).color(RENKLER[i]).strong());
                for v in [sol[0], sol[2], sag[0], sag[2], toplam] {
                    ui.label(yaz_sayi(v, s.cm, mm));
                }
                ui.end_row();
            }
        });
        ui.add_space(8.0);
        ui.strong("Toplamlar (yaka hariç)");
        egui::Grid::new("olcu_toplam").striped(true).show(ui, |ui| {
            for b in ["Bölüm", "Taraf", "May", "Boy cm", "İlmek", "En cm"] {
                ui.strong(b);
            }
            ui.end_row();
            for (tur, taraflar) in toplam.iter().enumerate() {
                for (ti, &(m1, m2, i1, i2)) in taraflar.iter().enumerate() {
                    ui.label(TURLER[tur]);
                    ui.label(["Sol", "Sağ"][ti]);
                    fark(ui, m1.to_string(), m2.to_string());
                    fark(ui, format!("{:.1}", cm(m1, ey)), format!("{:.1}", cm(m2, yy)));
                    fark(ui, i1.to_string(), i2.to_string());
                    fark(ui, format!("{:.1}", cm(i1, ex)), format!("{:.1}", cm(i2, yx)));
                    ui.end_row();
                }
            }
        });
        ui.add_space(8.0);
        // Ana tablodaki düzen: her eleman için sol ve sağ çizgiler, aynı satır no
        for (ei, (e1, e2)) in asil.elements.iter().zip(&yeni.elements).enumerate() {
            let yaka = s.ayar.yaka.get(ei).copied().unwrap_or(false);
            ui.horizontal_top(|ui| {
            for side in [LineSide::Left, LineSide::Right] {
                ui.vertical(|ui| {
                let taraf = if side == LineSide::Left { "Sol" } else { "Sağ" };
                let isaret = if s.orgu_isareti { orgu_isareti(side, e1) } else { 1 };
                let ek = if yaka { " (yaka)" } else { "" };
                ui.strong(format!("Eleman {}{ek}  •  {taraf} çizgiler", ei + 1));
                egui::Grid::new(("olcu_satir", ei, taraf)).striped(true).show(ui, |ui| {
                    for b in ["No", "Boy (may)", "En (ilmek)", "Boy cm", "En cm"] {
                        ui.strong(b);
                    }
                    ui.end_row();
                    for (a, b) in e1.lines(side).iter().zip(e2.lines(side).iter()) {
                        ui.label(a.index.to_string());
                        fark(ui, a.rows.to_string(), b.rows.to_string());
                        fark(ui, (a.stitches * isaret).to_string(), (b.stitches * isaret).to_string());
                        let k = f64::from(isaret);
                        fark(ui, format!("{:.2}", a.height_mm / 10.0), format!("{:.2}", b.height_mm / 10.0));
                        fark(
                            ui,
                            format!("{:.2}", a.width_mm / 10.0 * k + 0.0),
                            format!("{:.2}", b.width_mm / 10.0 * k + 0.0),
                        );
                        ui.end_row();
                    }
                });
                ui.add_space(6.0);
                });
                ui.add_space(16.0);
            }
            });
        }
    });
}

/// Ana tablonun "Artırma + / Reglan −" görünümündeki işaret kuralı.
fn orgu_isareti(side: LineSide, el: &ShapeElement) -> i32 {
    let ana = el.element_type() == ElementType::BasicShape;
    let temel = match (ana, side) {
        (true, LineSide::Left) | (false, LineSide::Right) => -1,
        _ => 1,
    };
    if !ana {
        if let Some(cl) = closing_line_index(el, side).and_then(|i| el.lines(side).get(i)) {
            if cl.stitches * temel < 0
                || (cl.stitches == 0 && cl.width_mm * f64::from(temel) < 0.0)
            {
                return -temel;
            }
        }
    }
    temel
}

/// Dönen değer: bir çizgiye çift tıklandı mı.
fn onizleme(ui: &mut egui::Ui, s: &mut Durum) -> bool {
    let boyut = ui.available_size().max(vec2(260.0, 220.0));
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
    let baz = s.ayar.baz;
    let isaretle = s.isaretle;
    for i in (0..6).filter(|&i| s.goster[i] || (isaretle && (i == baz || i == s.secili))) {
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
    // Orijinal ve seçili bedenin ekrana yerleşimi: (cx, kayma_y)
    let (mut yer_baz, mut yer_secili) = (None, None);
    for (i, cizgiler, x0, y0, x1, y1) in &sekiller {
        let cx = (x0 + x1) * 0.5;
        let kayma_y = match s.hiza {
            Hiza::Alt => y0 + yuk * 0.5,
            Hiza::Orta => (y0 + y1) * 0.5,
            Hiza::Ust => y1 - yuk * 0.5,
        };
        if *i == baz {
            yer_baz = Some((cx, kayma_y));
        }
        if *i == s.secili {
            yer_secili = Some((cx, kayma_y));
        }
        let kalinlik = if *i == s.secili { 3.8 } else { 1.6 };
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
            if isaretle && *i == baz && *i != s.secili {
                // Orijinal: gri kesik çizgi
                let kalem = Stroke::new(2.0, Color32::from_gray(120));
                painter.extend(egui::Shape::dashed_line(&nokta, kalem, 7.0, 4.0));
            } else {
                painter.add(egui::Shape::line(nokta, Stroke::new(kalinlik, RENKLER[*i])));
            }
        }
    }

    if let (true, Some(_), Some(ys)) = (isaretle && s.secili != baz, yer_baz, yer_secili) {
        let ekrana = |x: f64, y: f64, (cx, ky): (f64, f64)| {
            merkez + vec2((x - cx) as f32, -(y - ky) as f32) * olcek
        };
        let kirmizi = Color32::from_rgb(0xD5, 0x00, 0x00);
        let mut dolu: Vec<egui::Rect> = Vec::new(); // etiketler üst üste binmesin
        let (yeni_doc, yeni_geo) = (&liste[s.secili].0, &liste[s.secili].1);
        let asil_doc = &liste[baz].0;
        let mm = asil_doc.header.input_format == InputFormat::Mm;
        let belgeler = asil_doc.elements.iter().zip(&yeni_doc.elements);
        for ((d1, d2), eg) in belgeler.zip(&yeni_geo.elements) {
            for side in [LineSide::Left, LineSide::Right] {
                let segs = if side == LineSide::Left {
                    &eg.left_segments
                } else {
                    &eg.right_segments
                };
                let isaret = if s.orgu_isareti { orgu_isareti(side, d1) } else { 1 };
                for seg in segs {
                    let li = seg.line_index;
                    let (Some(a), Some(b)) = (d1.lines(side).get(li), d2.lines(side).get(li)) else {
                        continue;
                    };
                    // Sağ taraf solun aynısıysa ikinci kez yazma
                    if side == LineSide::Right {
                        let ayni = |d: &ShapeElement, l: &_| {
                            d.lines(LineSide::Left).get(li).is_some_and(|sol| olcu(sol) == olcu(l))
                        };
                        if ayni(d1, a) && ayni(d2, b) {
                            continue;
                        }
                    }
                    // (en, boy) ana tabloda görünen birim ve işaretle
                    let deger = |l: &LineSegment| {
                        let k = f64::from(isaret);
                        if s.cm {
                            (l.width_mm / 10.0 * k, l.height_mm / 10.0)
                        } else if mm {
                            (l.width_mm * k, l.height_mm)
                        } else {
                            (f64::from(l.stitches * isaret), f64::from(l.rows))
                        }
                    };
                    let (v1, v2) = (deger(a), deger(b));
                    let mut satir = Vec::new();
                    for (ad, x, y) in [("en", v1.0, v2.0), ("boy", v1.1, v2.1)] {
                        let (x, y) = (yaz_sayi(x, s.cm, mm), yaz_sayi(y, s.cm, mm));
                        if x != y {
                            satir.push(format!("{ad} {x}→{y}"));
                        }
                    }
                    if satir.is_empty() {
                        continue;
                    }
                    let p = ekrana(seg.start_mm.x, seg.start_mm.y, ys);
                    let q = ekrana(seg.end_mm.x, seg.end_mm.y, ys);
                    let yazi = painter.layout_no_wrap(
                        format!("Satır {}: {}", b.index, satir.join("  ")),
                        egui::FontId::proportional(14.0),
                        kirmizi,
                    );
                    // Yazı çizginin dışına konur: sol kenar sola, sağ kenar sağa
                    let orta = p + (q - p) * 0.5;
                    let boyut = yazi.size() + vec2(6.0, 2.0);
                    let solda = orta.x <= merkez.x;
                    let x = if solda {
                        (orta.x - 30.0 - boyut.x).max(alan.left() + 2.0)
                    } else {
                        (orta.x + 30.0).min(alan.right() - boyut.x - 2.0)
                    };
                    let mut kutu =
                        egui::Rect::from_min_size(egui::pos2(x, orta.y - boyut.y * 0.5), boyut);
                    for _ in 0..30 {
                        if !dolu.iter().any(|d| d.intersects(kutu)) {
                            break;
                        }
                        kutu = kutu.translate(vec2(0.0, boyut.y + 2.0));
                    }
                    dolu.push(kutu);
                    let uc = if solda { kutu.right_center() } else { kutu.left_center() };
                    painter.line_segment([orta, uc], Stroke::new(0.8, Color32::from_gray(150)));
                    painter.rect_filled(kutu, 3.0, Color32::WHITE);
                    painter.galley(kutu.min + vec2(3.0, 1.0), yazi, kirmizi);
                }
            }
        }
        painter.text(
            alan.left_bottom() + vec2(10.0, -8.0),
            egui::Align2::LEFT_BOTTOM,
            format!("Gri kesik: {} (orijinal)   •   Renkli: {}", ADLAR[baz], ADLAR[s.secili]),
            egui::FontId::proportional(14.0),
            Color32::from_gray(40),
        );
    }

    painter.text(
        alan.left_top() + vec2(10.0, 8.0),
        egui::Align2::LEFT_TOP,
        format!("{}  •  çizgiye tıkla: seç, çift tıkla: kaydet", ADLAR[s.secili]),
        egui::FontId::proportional(16.0),
        RENKLER[s.secili],
    );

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
