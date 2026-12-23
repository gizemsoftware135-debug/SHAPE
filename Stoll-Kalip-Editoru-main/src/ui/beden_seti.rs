//! Beden Seti (XS … XXL): satır bazlı tüm sütunlarla ayrı ayrı ayar, tüm bedenler yan yana düzenleme ve canlı ön izleme.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use egui::{vec2, Color32, Pos2, Sense, Stroke};

use stoll_kalip_editoru::io::prepare_and_save_doc;
use stoll_kalip_editoru::math::{
    auto_sync_closing_lines, closing_line_index, evaluate_document_geometry, mm_to_rows,
    mm_to_stitches, recalc_line_from_mm_for_side, recalc_line_from_step_edit_for_element,
    recalc_line_from_stitches_and_rows_for_side, snapshot_endline_distances,
    sync_all_endline_elements, sync_all_mirrored_elements, sync_mirrored_right_lines,
    DocumentGeometry, SegmentSpan,
};
use stoll_kalip_editoru::model::{
    ElementType, FormDocument, FormHeader, InputFormat, KanteChildSlot, LineSegment, LineSide,
    ModuleAssignment, ShapeElement, UndoStack, YReferenceLine,
};

use crate::ui::element_art_label_tr;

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

#[derive(Clone, Copy, PartialEq)]
enum TumBedenSutun {
    En,
    Boy,
    KademeY,
    KademeX,
    Faktor,
    EnDar,
    EnBitis,
    Grup,
}

#[derive(Clone, PartialEq)]
struct ElemanAyar {
    ad: String,
    haric: bool,
    yaka: bool,
    boy_sabit: bool,
    en: [f64; 6],
    boy: [f64; 6],
    art_boy: [f64; 6],
    art_en: [f64; 6],
    reg_boy: [f64; 6],
    reg_en: [f64; 6],
    /// Elemanın beden bazında sola (−) / sağa (+) kaydırılması (ilmek veya mm)
    kaydir_x: [f64; 6],
    /// Sol ve sağ çizgiler ayrı ayrı ayarlansın (aynalama kapatılır)
    ayri: bool,
}

/// Tek bir çizgi satırının beden bazında elle verilen tüm sütun farkları (iç koordinat biriminde: may / ilmek veya mm).
#[derive(Clone, Default, PartialEq)]
struct SatirAyar {
    boy: [f64; 6],
    en: [f64; 6],
    kademe_y: [f64; 6],
    kademe_x: [f64; 6],
    faktor: [f64; 6],
    en_dar: [f64; 6],
    en_bitis: [f64; 6],
    grup: [f64; 6],
    yorum: [Option<String>; 6],
}

/// (eleman, taraf: 0 = sol / 1 = sağ, satır)
type SatirAnahtar = (usize, u8, usize);

#[derive(Clone, PartialEq)]
struct Ayar {
    baz: usize,
    /// İsteğe bağlı baz (S) kilidi: false iken S üzerinde de ayar yapılabilir.
    baz_sabit: bool,
    /// true ise genel % ölçekleme kapatılır; sadece satır bazında elle girilen farklar uygulanır.
    satir_bazli: bool,
    elemanlar: Vec<ElemanAyar>,
    /// Yeni ilmek yoğunluğu (1 cm en'de ilmek, 1 cm boy'da may). None: kalıbın kendi yoğunluğu.
    yog: Option<(f64, f64)>,
    satirlar: BTreeMap<SatirAnahtar, SatirAyar>,
}

/// Kalıbın bir hali ve o haldeki beden ayarları.
#[derive(Clone)]
struct Iz {
    header: FormHeader,
    elements: Vec<ShapeElement>,
    ayar: Ayar,
    asil: Arc<FormDocument>,
}

impl Iz {
    fn al(d: &FormDocument, ayar: &Ayar, asil: &Arc<FormDocument>) -> Self {
        Self {
            asil: asil.clone(),
            header: d.header.clone(),
            elements: d.elements.clone(),
            ayar: ayar.clone(),
        }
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
    secili_eleman: usize,
    hiza: Hiza,
    zoom: f32,
    kaydir: egui::Vec2,
    mesaj: String,
    /// Sağ tarafta ölçü tablosu gösterilsin
    tablo: bool,
    /// Tablodaki işaret kuralı: true = artırma +, reglan −
    orgu_isareti: bool,
    /// false: ilmek/may (ana tablo gibi), true: cm
    cm: bool,
    /// Çizimde orijinale göre değişen kenarlar ve ölçüleri gösterilsin
    isaretle: bool,
    /// Baz veya ayar değiştiğinde seçilen kalıp grid'ini otomatik yenile
    grid_oto_guncelle: bool,
    /// Ölçeklemenin yapıldığı orijinal kalıp
    asil: Option<Arc<FormDocument>>,
    /// Ana forma en son yazılan / görülen hal (dışarıdan düzenlemeyi anlamak için)
    yazilan: Option<(FormHeader, Vec<ShapeElement>)>,
    /// Ana forma en son işlenen ayar ve beden
    uygulanan: Option<(Ayar, usize)>,
    kimlik: (Option<PathBuf>, String),
    /// Sağ tarafta satır satır ayar sekmesi açık
    satir_sekme: bool,
    /// Satır ayarında tüm bedenler (XS–XXL) yan yana gösterilsin
    tum_bedenler_yan_yana: bool,
    /// Yan yana görünümde hangi sütun düzenleniyor
    tum_beden_sutun: TumBedenSutun,
    /// Sırada bekleyen kayıt: (kalan kare, hepsi mi)
    bekleyen: Option<(u8, bool)>,
    onbellek: Option<(FormDocument, Ayar, Vec<(FormDocument, Arc<DocumentGeometry>)>)>,
}

impl Default for Durum {
    fn default() -> Self {
        Self {
            ayar: Ayar {
                baz: 1,
                baz_sabit: false,
                satir_bazli: true,
                elemanlar: Vec::new(),
                yog: None,
                satirlar: BTreeMap::new(),
            },
            adim_en: 5.0,
            adim_boy: 3.0,
            adim_yaka_en: 3.0,
            adim_yaka_boy: 2.0,
            goster: [false; 6],
            secili: 1,
            secili_eleman: 0,
            hiza: Hiza::Alt,
            zoom: 1.0,
            kaydir: egui::Vec2::ZERO,
            mesaj: String::new(),
            tablo: false,
            orgu_isareti: true,
            cm: false,
            isaretle: true,
            grid_oto_guncelle: true,
            izler: Vec::new(),
            asil: None,
            yazilan: None,
            uygulanan: None,
            kimlik: (None, String::new()),
            satir_sekme: true,
            tum_bedenler_yan_yana: false,
            tum_beden_sutun: TumBedenSutun::En,
            bekleyen: None,
            onbellek: None,
        }
    }
}

impl Durum {
    fn eleman_doldur(&self, el: &mut ElemanAyar) {
        let (step_en, step_boy) = if el.yaka {
            (self.adim_yaka_en, self.adim_yaka_boy)
        } else {
            (self.adim_en, self.adim_boy)
        };
        for i in 0..6 {
            let fark = i as f64 - self.ayar.baz as f64;
            el.en[i] = fark * step_en;
            el.boy[i] = fark * step_boy;
            el.art_boy[i] = 0.0;
            el.art_en[i] = 0.0;
            el.reg_boy[i] = 0.0;
            el.reg_en[i] = 0.0;
        }
    }

    fn adimdan_doldur(&mut self) {
        let baz = self.ayar.baz;
        let (adim_en, adim_boy, adim_yaka_en, adim_yaka_boy) = (
            self.adim_en,
            self.adim_boy,
            self.adim_yaka_en,
            self.adim_yaka_boy,
        );
        for el in &mut self.ayar.elemanlar {
            let (step_en, step_boy) = if el.yaka {
                (adim_yaka_en, adim_yaka_boy)
            } else {
                (adim_en, adim_boy)
            };
            for i in 0..6 {
                let fark = i as f64 - baz as f64;
                el.en[i] = fark * step_en;
                el.boy[i] = fark * step_boy;
                el.art_boy[i] = 0.0;
                el.art_en[i] = 0.0;
                el.reg_boy[i] = 0.0;
                el.reg_en[i] = 0.0;
            }
        }
    }

    fn baz_guncelle(&mut self, yeni_baz: usize) {
        self.ayar.baz = yeni_baz;
        self.ayar.satirlar.clear();
        for el in &mut self.ayar.elemanlar {
            el.kaydir_x = [0.0; 6];
        }
        self.adimdan_doldur();
        if self.grid_oto_guncelle {
            self.onbellek = None;
        }
    }
}

/// `b` bedeni orijinal kalıp olacak şekilde bütün farkları yeniden hesaplar.
fn yeniden_bazla(ayar: &mut Ayar, b: usize) {
    fn kaydir(d: &mut [f64; 6], b: usize) {
        let t = d[b];
        d.iter_mut().for_each(|v| *v -= t);
    }
    for el in &mut ayar.elemanlar {
        for (govde, ek) in [
            (&el.boy, &mut el.art_boy),
            (&el.en, &mut el.art_en),
            (&el.boy, &mut el.reg_boy),
            (&el.en, &mut el.reg_en),
        ] {
            let (gb, eb) = (govde[b], ek[b]);
            for i in 0..6 {
                let yeni_govde = (100.0 + govde[i]) / (100.0 + gb) * 100.0;
                let yeni_toplam = (100.0 + govde[i] + ek[i]) / (100.0 + gb + eb) * 100.0;
                ek[i] = yeni_toplam - yeni_govde;
            }
        }
        for dizi in [&mut el.en, &mut el.boy] {
            let yeni_baz = dizi[b];
            for v in dizi.iter_mut() {
                *v = ((100.0 + *v) / (100.0 + yeni_baz) - 1.0) * 100.0;
            }
        }
        kaydir(&mut el.kaydir_x, b);
    }
    for a in ayar.satirlar.values_mut() {
        for d in [
            &mut a.boy,
            &mut a.en,
            &mut a.kademe_y,
            &mut a.kademe_x,
            &mut a.faktor,
            &mut a.en_dar,
            &mut a.en_bitis,
            &mut a.grup,
        ] {
            kaydir(d, b);
        }
        a.yorum[b] = None;
    }
    ayar.baz = b;
    ayar.yog = None;
}

fn modul_genislik_oku(
    modules: &[ModuleAssignment],
    for_all_structures: i64,
    prefer_positive: bool,
) -> Option<i32> {
    if (0..=12).contains(&for_all_structures) {
        if let Some(m) = modules
            .iter()
            .find(|m| m.module_art_id == for_all_structures as i32)
        {
            return Some(m.width);
        }
    }
    modules
        .iter()
        .find(|m| m.module_art_id == 0)
        .or_else(|| {
            if prefer_positive {
                modules.iter().find(|m| m.module_art_id >= 0 && m.width > 0)
            } else {
                modules.iter().find(|m| m.module_art_id >= 0)
            }
        })
        .or_else(|| {
            if prefer_positive {
                modules.iter().find(|m| m.width > 0)
            } else {
                None
            }
        })
        .or_else(|| modules.first())
        .map(|m| m.width)
}

fn modul_genislik_yaz(
    modules: &mut Vec<ModuleAssignment>,
    for_all_structures: i64,
    val: i32,
    prefer_positive: bool,
) {
    let target_id = if (0..=12).contains(&for_all_structures) {
        for_all_structures as i32
    } else {
        0
    };
    let idx = modules
        .iter()
        .position(|m| m.module_art_id == target_id)
        .or_else(|| {
            if (0..=12).contains(&for_all_structures) {
                None
            } else if prefer_positive {
                modules
                    .iter()
                    .position(|m| m.module_art_id >= 0 && m.width > 0)
            } else {
                None
            }
        })
        .or_else(|| {
            if (0..=12).contains(&for_all_structures) {
                None
            } else {
                modules.iter().position(|m| m.module_art_id >= 0)
            }
        })
        .or_else(|| {
            if (0..=12).contains(&for_all_structures) || modules.is_empty() {
                None
            } else {
                Some(0)
            }
        });
    if let Some(i) = idx {
        modules[i].width = val;
    } else {
        modules.push(ModuleAssignment {
            module_art_id: target_id,
            width: val,
            ..Default::default()
        });
    }
}

fn satir_en_dar_degeri(line: &LineSegment) -> i32 {
    if line.function.to_id() == 2 {
        line.widening
            .as_ref()
            .and_then(|w| modul_genislik_oku(&w.modules, w.for_all_structures, true))
            .filter(|&w| w > 0)
            .or_else(|| {
                line.curve
                    .as_ref()
                    .and_then(|c| c.steps.first())
                    .map(|s| s.widening_width)
                    .filter(|&w| w > 0)
            })
            .unwrap_or(1)
    } else {
        line.narrowing
            .as_ref()
            .and_then(|n| modul_genislik_oku(&n.modules, n.for_all_structures, true))
            .filter(|&w| w > 0)
            .or_else(|| {
                line.curve
                    .as_ref()
                    .and_then(|c| c.steps.first())
                    .map(|s| s.narrowing_width)
                    .filter(|&w| w > 0)
            })
            .unwrap_or(0)
    }
}

fn satir_en_bitis_degeri(line: &LineSegment) -> i32 {
    line.fade_out
        .as_ref()
        .and_then(|f| modul_genislik_oku(&f.modules, f.for_all_structures, false))
        .or_else(|| {
            line.curve
                .as_ref()
                .and_then(|c| c.steps.first())
                .map(|s| s.fade_out_width)
        })
        .unwrap_or(0)
}

/// Bedene ait elle verilmiş satır farklarını tüm sütunlarıyla uygular.
fn satir_farklari(doc: &mut FormDocument, beden: usize, ayar: &Ayar) {
    let hdr = doc.header.clone();
    let mm_modu = hdr.input_format == InputFormat::Mm;
    for (&(ei, taraf, li), a) in &ayar.satirlar {
        let side = if taraf == 0 {
            LineSide::Left
        } else {
            LineSide::Right
        };
        let Some(el) = doc.elements.get_mut(ei) else {
            continue;
        };
        let tur = el.element_type();
        let kapanis = closing_line_index(el, side) == Some(li);
        let taban = li < el.lines(side).len() && el.is_base_line_row(side, li);
        let Some(line) = el.lines_mut(side).get_mut(li) else {
            continue;
        };
        let (boy, en) = (a.boy[beden], a.en[beden]);
        if boy != 0.0 || en != 0.0 {
            if mm_modu {
                line.height_mm = (line.height_mm + boy).max(0.0);
                line.width_mm += en;
                recalc_line_from_mm_for_side(line, &hdr, side);
            } else {
                line.rows = (line.rows + boy.round() as i32).max(0);
                line.stitches += en.round() as i32;
                recalc_line_from_stitches_and_rows_for_side(line, &hdr, side);
            }
        }
        let (ky, kx, f) = (a.kademe_y[beden], a.kademe_x[beden], a.faktor[beden]);
        if ky != 0.0 || kx != 0.0 || f != 0.0 {
            line.step_y = (line.step_y + ky.round() as i32).max(0);
            line.step_x += kx.round() as i32;
            if f != 0.0 {
                line.step_factor = (line.step_factor + f.round() as i32).max(1);
            }
            recalc_line_from_step_edit_for_element(
                line,
                &hdr,
                f != 0.0,
                taban,
                kapanis,
                side == LineSide::Left,
                tur,
            );
        }
        if a.en_dar[beden] != 0.0 {
            let yeni = (satir_en_dar_degeri(line) + a.en_dar[beden].round() as i32).max(0);
            if line.function.to_id() == 2 {
                let w = line.widening.get_or_insert_with(Default::default);
                let fa = w.for_all_structures;
                modul_genislik_yaz(&mut w.modules, fa, yeni, true);
                line.ensure_child_slot(KanteChildSlot::Widening);
                if let Some(ref mut cv) = line.curve {
                    for st in &mut cv.steps {
                        st.widening_width = yeni;
                    }
                }
            } else {
                let n = line.narrowing.get_or_insert_with(Default::default);
                let fa = n.for_all_structures;
                modul_genislik_yaz(&mut n.modules, fa, yeni, true);
                line.ensure_child_slot(KanteChildSlot::Narrowing);
                if let Some(ref mut cv) = line.curve {
                    for st in &mut cv.steps {
                        st.narrowing_width = yeni;
                    }
                }
            }
        }
        if a.en_bitis[beden] != 0.0 {
            let yeni = (satir_en_bitis_degeri(line) + a.en_bitis[beden].round() as i32).max(0);
            let f = line.fade_out.get_or_insert_with(Default::default);
            let fa = f.for_all_structures;
            modul_genislik_yaz(&mut f.modules, fa, yeni, false);
            line.ensure_child_slot(KanteChildSlot::FadeOut);
            if let Some(ref mut cv) = line.curve {
                for st in &mut cv.steps {
                    st.fade_out_width = yeni;
                }
            }
        }
        if a.grup[beden] != 0.0 {
            line.group = (line.group + a.grup[beden].round() as i32).clamp(0, 99);
        }
        if let Some(ref yorum) = a.yorum[beden] {
            line.comment = yorum.clone();
        }
    }
}

/// Bir satırdaki kaynak_beden farkını tüm bedenlere (XS..XXL) baz bedene göre kademeli dağıtır.
fn satir_farki_dagit(a: &mut SatirAyar, baz: usize, kaynak_beden: usize) {
    let adim_fark = kaynak_beden as f64 - baz as f64;
    if adim_fark.abs() < 0.5 {
        return;
    }
    for dizi in [
        &mut a.boy,
        &mut a.en,
        &mut a.kademe_y,
        &mut a.kademe_x,
        &mut a.faktor,
        &mut a.en_dar,
        &mut a.en_bitis,
        &mut a.grup,
    ] {
        let birim_adim = dizi[kaynak_beden] / adim_fark;
        if birim_adim.abs() > 1e-9 {
            for i in 0..6 {
                dizi[i] = birim_adim * (i as f64 - baz as f64);
            }
        }
    }
}

fn eleman_gorunen_ad(idx: usize, el: &ShapeElement) -> String {
    let tur = element_art_label_tr(el.art_tag_id);
    let ozel_ad = el.name.trim();
    if ozel_ad.is_empty() {
        format!("{}. {}", idx + 1, tur)
    } else {
        format!("{}. {} ({})", idx + 1, tur, ozel_ad)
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
    (
        d.header.density_x * 10.0 / baz,
        d.header.density_y * 10.0 / baz,
    )
}

fn olcekle(asil: &FormDocument, beden: usize, ayar: &Ayar) -> FormDocument {
    let bitis_mesafeleri = snapshot_endline_distances(asil);
    let mut doc = asil.clone();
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
    let hdr = doc.header.clone();
    let mm_modu = hdr.input_format == InputFormat::Mm;
    for ei in 0..doc.elements.len() {
        if ayar.elemanlar.get(ei).is_some_and(|e| e.ayri) && doc.elements[ei].mirrored {
            sync_mirrored_right_lines(&mut doc, ei);
            doc.elements[ei].mirrored = false;
        }
    }
    let (ana_fx, ana_fy) = if ayar.satir_bazli {
        (1.0, 1.0)
    } else {
        ayar.elemanlar
            .first()
            .map(|e| {
                if e.haric {
                    (1.0, 1.0)
                } else {
                    (1.0 + e.en[beden] / 100.0, 1.0 + e.boy[beden] / 100.0)
                }
            })
            .unwrap_or((1.0, 1.0))
    };
    for (ei, el) in doc.elements.iter_mut().enumerate() {
        let Some(el_ayar) = ayar.elemanlar.get(ei) else {
            continue;
        };
        let kay = el_ayar.kaydir_x[beden];
        if ei > 0 && kay != 0.0 {
            let ilmek_mm = hdr.density_base_mm.max(1.0) / hdr.density_x.max(0.01);
            let (st, mm) = if mm_modu {
                ((kay / ilmek_mm).round(), kay)
            } else {
                (kay.round(), kay.round() * ilmek_mm)
            };
            let bol = ana_fx.max(0.01);
            el.offset_x_mm += mm / bol;
            el.offset_x_mm_base += mm / bol;
            el.offset_x_stitches += st / (bol * kx).max(0.01);
            el.offset_x_stitches_base += st / (bol * kx).max(0.01);
        }
        if ayar.satir_bazli {
            continue;
        }
        let (fx, fy) = if el_ayar.haric {
            (1.0, 1.0)
        } else {
            (
                1.0 + el_ayar.en[beden] / 100.0,
                1.0 + el_ayar.boy[beden] / 100.0,
            )
        };
        let art = (
            fx + el_ayar.art_en[beden] / 100.0,
            fy + el_ayar.art_boy[beden] / 100.0,
        );
        let reg = (
            fx + el_ayar.reg_en[beden] / 100.0,
            fy + el_ayar.reg_boy[beden] / 100.0,
        );
        let ayni = |v: f64| (v - 1.0).abs() < 1e-9;
        if [fx, fy, kx, ky, art.0, art.1, reg.0, reg.1]
            .iter()
            .all(|&v| ayni(v))
            && kay == 0.0
        {
            continue;
        }
        let govde = !el_ayar.haric && !el_ayar.yaka;
        let aynali = el.mirrored;
        if ei > 0 {
            el.offset_x_mm *= ana_fx;
            el.offset_x_stitches = (el.offset_x_stitches * ana_fx * kx).round();
            el.offset_x_mm_base *= ana_fx;
            el.offset_x_stitches_base = (el.offset_x_stitches_base * ana_fx * kx).round();
            if el.y_ref_line == YReferenceLine::BaseLine {
                el.offset_y_mm *= ana_fy;
                el.offset_y_rows = (el.offset_y_rows * ana_fy * ky).round();
            }
        }
        for side in [LineSide::Left, LineSide::Right] {
            if aynali && side == LineSide::Right {
                continue;
            }
            let disa = if side == LineSide::Left { -1.0 } else { 1.0 };
            let mut yuv: [[Yuvarla; 2]; 3] = Default::default();
            let (mut asil_may, mut asil_mm) = (0i64, 0.0f64);
            for line in el.lines_mut(side).iter_mut() {
                let yon = if mm_modu {
                    line.width_mm * disa
                } else {
                    f64::from(line.stitches) * disa
                };
                let egik = if mm_modu {
                    line.height_mm > 0.0
                } else {
                    line.rows > 0
                };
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
            if !(govde && el_ayar.boy_sabit) {
                continue;
            }
            let lines = el.lines_mut(side);
            if mm_modu {
                let fark = asil_mm * fy - lines.iter().map(|l| l.height_mm).sum::<f64>();
                let duz = lines
                    .iter_mut()
                    .filter(|l| l.height_mm > 0.0 && l.width_mm == 0.0)
                    .max_by(|a, b| a.height_mm.total_cmp(&b.height_mm));
                if let Some(line) = duz.filter(|l| l.height_mm > 0.0 && fark.abs() > 0.01) {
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
                if let Some(line) = duz.filter(|l| l.rows > 0 && fark != 0) {
                    line.rows = (i64::from(line.rows) + fark).max(1) as i32;
                    recalc_line_from_stitches_and_rows_for_side(line, &hdr, side);
                }
            }
        }
        for pts in [&mut el.left_points, &mut el.right_points] {
            for pt in pts.iter_mut() {
                for o in pt.offsets.iter_mut() {
                    o.x = (f64::from(o.x) * fx * kx).round() as i32;
                    o.y = (f64::from(o.y) * fy * ky).round() as i32;
                }
            }
        }
    }
    satir_farklari(&mut doc, beden, ayar);
    sync_all_mirrored_elements(&mut doc);
    auto_sync_closing_lines(&mut doc);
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

fn kok_ad(d: &FormDocument) -> String {
    let ham = d
        .file_path
        .as_deref()
        .and_then(Path::file_stem)
        .map(|s| s.to_string_lossy().into_owned())
        .or_else(|| Some(d.header.name.trim().to_string()).filter(|s| !s.is_empty()))
        .unwrap_or_else(|| "Kalip".to_string());
    ham.chars()
        .map(|c| {
            if matches!(c, '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c as u32 == 92 {
                '_'
            } else {
                c
            }
        })
        .collect()
}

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

fn buyuk_yazi(ui: &mut egui::Ui) {
    let stil = ui.style_mut();
    for (tur, boyut) in [
        (egui::TextStyle::Small, 12.0),
        (egui::TextStyle::Body, 14.0),
        (egui::TextStyle::Button, 14.0),
        (egui::TextStyle::Monospace, 13.0),
        (egui::TextStyle::Heading, 16.0),
    ] {
        stil.text_styles
            .insert(tur, egui::FontId::proportional(boyut));
    }
    stil.spacing.interact_size.y = 20.0;
    stil.spacing.button_padding = vec2(7.0, 2.0);
    stil.spacing.item_spacing = vec2(6.0, 2.0);
    stil.spacing.slider_width = 140.0;
    stil.spacing.icon_width = 16.0;
}

fn eylem_butonu(
    ui: &mut egui::Ui,
    acik: bool,
    ikon: &str,
    baslik: &str,
    alt_etiket: &str,
    vurgu: Color32,
    dolgu: Color32,
) -> bool {
    let text_color = if acik {
        vurgu
    } else {
        Color32::from_gray(140)
    };
    let border_color = if acik {
        vurgu
    } else {
        Color32::from_gray(190)
    };
    let bg_color = if acik {
        dolgu
    } else {
        Color32::from_gray(245)
    };
    let mut job = egui::text::LayoutJob::default();
    job.append(
        &format!("{ikon} {baslik}"),
        0.0,
        egui::TextFormat {
            font_id: egui::FontId::proportional(14.0),
            color: text_color,
            ..Default::default()
        },
    );
    if !alt_etiket.is_empty() {
        job.append(
            &format!("\n{alt_etiket}"),
            0.0,
            egui::TextFormat {
                font_id: egui::FontId::proportional(11.0),
                color: text_color.linear_multiply(0.82),
                ..Default::default()
            },
        );
    }
    let buton = egui::Button::new(job)
        .fill(bg_color)
        .stroke(Stroke::new(1.8_f32, border_color))
        .corner_radius(6.0)
        .min_size(vec2(204.0, 40.0));
    ui.add_enabled(acik, buton).clicked()
}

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
                .stroke(Stroke::new(2.0_f32, RENKLER[i]))
                .corner_radius(6.0)
                .min_size(vec2(76.0, 30.0));
            if ui.add(buton).clicked() {
                s.secili = i;
                s.goster[i] = true;
            }
        }
    });
}

fn taraf_olculeri(
    segments: &[SegmentSpan],
    bitis: Option<usize>,
    cm: bool,
    mm: bool,
) -> [f64; 4] {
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
        let poly = if mm_kullan {
            &seg.polyline_mm
        } else {
            &seg.polyline_st
        };
        for nokta in poly {
            genis = genis.max((nokta.x - x0).abs() * olcek);
        }
    }
    [boy, alt, genis, ust]
}

fn grid_olculeri(
    d: &FormDocument,
    g: &DocumentGeometry,
    elem_idx: usize,
    cm: bool,
) -> ([f64; 4], [f64; 4], f64) {
    let idx = if elem_idx < d.elements.len() {
        elem_idx
    } else {
        d.elements
            .iter()
            .position(|e| e.element_type() == ElementType::BasicShape)
            .unwrap_or(0)
    };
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

fn yaz_sayi(v: f64, cm: bool, mm: bool) -> String {
    if cm || mm {
        format!("{v:.1}")
    } else {
        format!("{v:.0}")
    }
}

/// Fare tekerleği deltasını okur ve hücre üzerinde tüketerek ScrollArea'nın kaymasını engeller.
fn tekerlek_adimi(ui: &egui::Ui, rect: egui::Rect, adim: f64) -> f64 {
    let uzerinde = ui
        .input(|i| i.pointer.hover_pos())
        .is_some_and(|pos| rect.contains(pos));
    if !uzerinde {
        return 0.0;
    }
    let delta_y = ui.ctx().input_mut(|i| {
        let d = if i.raw_scroll_delta.y.abs() > 0.0 {
            i.raw_scroll_delta.y
        } else {
            i.smooth_scroll_delta.y
        };
        if d.abs() > 0.0 {
            i.raw_scroll_delta.y = 0.0;
            i.smooth_scroll_delta.y = 0.0;
        }
        d
    });
    if delta_y.abs() > 0.0 {
        let yon = if delta_y > 0.0 { 1.0 } else { -1.0 };
        ui.ctx().request_repaint();
        yon * adim
    } else {
        0.0
    }
}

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
        let resp = ui.add_sized(
            vec2(68.0, 22.0),
            egui::DragValue::new(deger)
                .speed(adim * 0.2)
                .range(en_az..=en_cok)
                .max_decimals(2)
                .suffix(ek),
        );
        let fark = tekerlek_adimi(ui, resp.rect, adim);
        if fark != 0.0 {
            *deger = (*deger + fark).clamp(en_az, en_cok);
        }
        if ui.add_sized(vec2(22.0, 22.0), egui::Button::new("+")).clicked() {
            *deger = (*deger + adim).min(en_cok);
        }
    });
    *deger != onceki
}

/// Satır tablosundaki tüm sayısal hücreler: sürükleme, tıklama ve fare tekerleği ile artıp eksilir.
fn satir_hucre_numeric(
    ui: &mut egui::Ui,
    aktif: bool,
    deger: &mut f64,
    adim: f64,
    (en_az, en_cok): (f64, f64),
    ondalik: usize,
) -> bool {
    let onceki = *deger;
    let resp = ui
        .add_enabled_ui(aktif, |ui| {
            ui.add(
                egui::DragValue::new(deger)
                    .speed(adim * 0.25)
                    .range(en_az..=en_cok)
                    .max_decimals(ondalik),
            )
        })
        .inner;
    if aktif {
        let fark = tekerlek_adimi(ui, resp.rect, adim);
        if fark != 0.0 {
            *deger = (*deger + fark).clamp(en_az, en_cok);
        }
    }
    (*deger - onceki).abs() > 1e-6
}

/// Seçili elemanın seçili bedendeki bütün sol/sağ satırlarını ve tüm sütunlarını ayrı ayrı ayarlar.
fn satir_ayari(ui: &mut egui::Ui, s: &mut Durum) {
    let (ei, beden, baz) = (s.secili_eleman, s.secili, s.ayar.baz);
    let acik = baz != beden || (beden == 1 && !s.ayar.baz_sabit);
    let cm = s.cm;
    let orgu_isareti = s.orgu_isareti;
    let Some((_, _, liste)) = &s.onbellek else {
        return;
    };
    let d = &liste[beden].0;
    let hdr = d.header.clone();
    let mm = hdr.input_format == InputFormat::Mm;
    let Some(el) = d.elements.get(ei) else {
        return;
    };
    let Some(el_ayar) = s.ayar.elemanlar.get_mut(ei) else {
        return;
    };
    ui.horizontal_wrapped(|ui| {
        ui.label(
            egui::RichText::new(format!("{} • {}", el_ayar.ad, ADLAR[beden]))
                .strong()
                .color(RENKLER[beden]),
        );
        ui.checkbox(&mut el_ayar.ayri, "Sol / Sağ ayrı");
        ui.separator();
        ui.selectable_value(&mut s.tum_bedenler_yan_yana, false, "Tek beden (tüm sütunlar)");
        ui.selectable_value(&mut s.tum_bedenler_yan_yana, true, "Tüm bedenler (XS–XXL)");
        ui.separator();
        ui.radio_value(&mut s.cm, false, if mm { "mm" } else { "İlmek / May" });
        ui.radio_value(&mut s.cm, true, "cm");
        ui.checkbox(&mut s.orgu_isareti, "Örgü işareti");
        if ui.button("Bu bedenin satırlarını sıfırla").clicked() {
            for (k, a) in s.ayar.satirlar.iter_mut() {
                if k.0 == ei {
                    for dizi in [
                        &mut a.boy,
                        &mut a.en,
                        &mut a.kademe_y,
                        &mut a.kademe_x,
                        &mut a.faktor,
                        &mut a.en_dar,
                        &mut a.en_bitis,
                        &mut a.grup,
                    ] {
                        dizi[beden] = 0.0;
                    }
                    a.yorum[beden] = None;
                }
            }
        }
    });
    if s.tum_bedenler_yan_yana {
        ui.horizontal_wrapped(|ui| {
            ui.strong("Karşılaştırılan sütun:");
            for (sutun, etiket) in [
                (TumBedenSutun::En, "En"),
                (TumBedenSutun::Boy, "Boy"),
                (TumBedenSutun::KademeY, "Kademe Y"),
                (TumBedenSutun::KademeX, "Kademe X"),
                (TumBedenSutun::Faktor, "Faktör"),
                (TumBedenSutun::EnDar, "En ---"),
                (TumBedenSutun::EnBitis, r"En \\"),
                (TumBedenSutun::Grup, "Grup"),
            ] {
                ui.selectable_value(&mut s.tum_beden_sutun, sutun, etiket);
            }
        });
    }
    if ei > 0 {
        ui.horizontal(|ui| {
            ui.label(if mm {
                "Elemanı sola − / sağa + (mm):"
            } else {
                "Elemanı sola − / sağa + (ilmek):"
            });
            ui.add_enabled_ui(acik, |ui| {
                numeric(ui, &mut el_ayar.kaydir_x[beden], 1.0, (-2000.0, 2000.0), "");
            });
        });
    }
    let yukseklik = ui.available_height().max(180.0);
    let satirlar = &mut s.ayar.satirlar;
    let baz_sabit = s.ayar.baz_sabit;
    let yan_yana = s.tum_bedenler_yan_yana;
    let secili_sutun = s.tum_beden_sutun;
    egui::ScrollArea::both()
        .id_salt("satir_ayari")
        .max_height(yukseklik)
        .show(ui, |ui| {
            for (taraf, side) in [LineSide::Left, LineSide::Right].into_iter().enumerate() {
                let ad = if taraf == 0 { "Sol" } else { "Sağ" };
                if taraf == 1 && el.mirrored {
                    ui.label("Sağ taraf solun aynası. Ayrı ayarlamak için 'Sol / Sağ ayrı' seçin.");
                    continue;
                }
                let x_isaret = if orgu_isareti {
                    orgu_isareti_hesapla(side, el)
                } else {
                    1
                };
                let k_isaret = f64::from(x_isaret);
                ui.strong(format!("{ad} çizgiler ({} sıra)", el.lines(side).len()));
                if yan_yana {
                    egui::Grid::new(("satir_grid_tum", ei, taraf))
                        .striped(true)
                        .spacing(vec2(6.0, 3.0))
                        .show(ui, |ui| {
                            ui.strong("No");
                            for b in 0..6 {
                                let baslik = if b == baz {
                                    format!("{} (baz)", ADLAR[b])
                                } else {
                                    ADLAR[b].to_string()
                                };
                                ui.label(egui::RichText::new(baslik).strong().color(RENKLER[b]));
                            }
                            ui.strong("Yorum");
                            ui.end_row();
                            let satir_sayisi = el.lines(side).len();
                            for li in 0..satir_sayisi {
                                let line = &el.lines(side)[li];
                                let taban = el.is_base_line_row(side, li);
                                let kapanis = closing_line_index(el, side) == Some(li);
                                let has_curve = line.is_curve();
                                let anahtar = (ei, taraf as u8, li);
                                let mut a = satirlar.get(&anahtar).cloned().unwrap_or_default();
                                let onceki = a.clone();
                                ui.label(line.index.to_string());
                                for b in 0..6 {
                                    let b_acik = baz != b || (b == 1 && !baz_sabit);
                                    let b_line = &liste[b].0.elements[ei].lines(side)[li];
                                    let (val, izin, ondalik, adim, aralik) = match secili_sutun {
                                        TumBedenSutun::En => (
                                            if cm {
                                                (b_line.width_mm / 10.0) * k_isaret
                                            } else if mm {
                                                b_line.width_mm * k_isaret
                                            } else {
                                                f64::from(b_line.stitches * x_isaret)
                                            },
                                            !has_curve && !kapanis,
                                            if cm || mm { 2 } else { 0 },
                                            if cm { 0.5 } else { 1.0 },
                                            (-2000.0, 2000.0),
                                        ),
                                        TumBedenSutun::Boy => (
                                            if cm {
                                                b_line.height_mm / 10.0
                                            } else if mm {
                                                b_line.height_mm
                                            } else {
                                                f64::from(b_line.rows)
                                            },
                                            !has_curve && !taban && !kapanis,
                                            if cm || mm { 2 } else { 0 },
                                            if cm { 0.5 } else { 1.0 },
                                            (0.0, 5000.0),
                                        ),
                                        TumBedenSutun::KademeY => (
                                            f64::from(b_line.step_y),
                                            !has_curve && !taban && !kapanis,
                                            0,
                                            1.0,
                                            (0.0, 999.0),
                                        ),
                                        TumBedenSutun::KademeX => (
                                            f64::from(b_line.step_x * x_isaret),
                                            !has_curve && !taban && !kapanis,
                                            0,
                                            1.0,
                                            (-999.0, 999.0),
                                        ),
                                        TumBedenSutun::Faktor => (
                                            f64::from(b_line.step_factor),
                                            !has_curve && !taban && !kapanis,
                                            0,
                                            1.0,
                                            (1.0, 999.0),
                                        ),
                                        TumBedenSutun::EnDar => (
                                            f64::from(satir_en_dar_degeri(b_line)),
                                            !taban && !kapanis,
                                            0,
                                            1.0,
                                            (0.0, 99.0),
                                        ),
                                        TumBedenSutun::EnBitis => (
                                            f64::from(satir_en_bitis_degeri(b_line)),
                                            !taban,
                                            0,
                                            1.0,
                                            (0.0, 99.0),
                                        ),
                                        TumBedenSutun::Grup => (
                                            f64::from(b_line.group),
                                            true,
                                            0,
                                            1.0,
                                            (0.0, 99.0),
                                        ),
                                    };
                                    let mut yeni = val;
                                    if satir_hucre_numeric(
                                        ui,
                                        b_acik && izin,
                                        &mut yeni,
                                        adim,
                                        aralik,
                                        ondalik,
                                    ) {
                                        match secili_sutun {
                                            TumBedenSutun::En => {
                                                if cm {
                                                    let yeni_mm = yeni * 10.0 * k_isaret;
                                                    if mm {
                                                        a.en[b] += yeni_mm - b_line.width_mm;
                                                    } else {
                                                        let yeni_ilmek =
                                                            mm_to_stitches(yeni_mm, &hdr);
                                                        a.en[b] +=
                                                            f64::from(yeni_ilmek - b_line.stitches);
                                                    }
                                                } else {
                                                    a.en[b] += (yeni - val) * k_isaret;
                                                }
                                            }
                                            TumBedenSutun::Boy => {
                                                if cm {
                                                    let yeni_mm = (yeni * 10.0).max(0.0);
                                                    if mm {
                                                        a.boy[b] += yeni_mm - b_line.height_mm;
                                                    } else {
                                                        let yeni_may = mm_to_rows(yeni_mm, &hdr);
                                                        a.boy[b] +=
                                                            f64::from(yeni_may - b_line.rows);
                                                    }
                                                } else {
                                                    a.boy[b] += yeni - val;
                                                }
                                            }
                                            TumBedenSutun::KademeY => a.kademe_y[b] += yeni - val,
                                            TumBedenSutun::KademeX => {
                                                a.kademe_x[b] += (yeni - val) * k_isaret;
                                            }
                                            TumBedenSutun::Faktor => a.faktor[b] += yeni - val,
                                            TumBedenSutun::EnDar => a.en_dar[b] += yeni - val,
                                            TumBedenSutun::EnBitis => a.en_bitis[b] += yeni - val,
                                            TumBedenSutun::Grup => a.grup[b] += yeni - val,
                                        }
                                    }
                                }
                                ui.label(&line.comment);
                                ui.end_row();
                                if a != onceki {
                                    satirlar.insert(anahtar, a);
                                }
                            }
                        });
                } else {
                    egui::Grid::new(("satir_grid", ei, taraf))
                        .striped(true)
                        .spacing(vec2(6.0, 3.0))
                        .show(ui, |ui| {
                            let basliklar = if cm {
                                [
                                    "No",
                                    "Boy cm",
                                    "En cm",
                                    "Kademe Y",
                                    "Kademe X",
                                    "Faktör",
                                    "En ---",
                                    r"En \\",
                                    "Grup",
                                    "Dağıt",
                                    "Yorum",
                                ]
                            } else if mm {
                                [
                                    "No",
                                    "Boy mm",
                                    "En mm",
                                    "Kademe Y",
                                    "Kademe X",
                                    "Faktör",
                                    "En ---",
                                    r"En \\",
                                    "Grup",
                                    "Dağıt",
                                    "Yorum",
                                ]
                            } else {
                                [
                                    "No",
                                    "Boy (may)",
                                    "En (ilmek)",
                                    "Kademe Y",
                                    "Kademe X",
                                    "Faktör",
                                    "En ---",
                                    r"En \\",
                                    "Grup",
                                    "Dağıt",
                                    "Yorum",
                                ]
                            };
                            for b in basliklar {
                                ui.strong(b);
                            }
                            ui.end_row();
                            for (li, line) in el.lines(side).iter().enumerate() {
                                let taban = el.is_base_line_row(side, li);
                                let kapanis = closing_line_index(el, side) == Some(li);
                                let has_curve = line.is_curve();
                                let anahtar = (ei, taraf as u8, li);
                                let mut a = satirlar.get(&anahtar).cloned().unwrap_or_default();
                                let onceki = a.clone();
                                let boy_goster = if cm {
                                    line.height_mm / 10.0
                                } else if mm {
                                    line.height_mm
                                } else {
                                    f64::from(line.rows)
                                };
                                let en_goster = if cm {
                                    (line.width_mm / 10.0) * k_isaret
                                } else if mm {
                                    line.width_mm * k_isaret
                                } else {
                                    f64::from(line.stitches * x_isaret)
                                };
                                let degisti_mi = a.boy[beden].abs() > 1e-6
                                    || a.en[beden].abs() > 1e-6
                                    || a.kademe_y[beden].abs() > 1e-6
                                    || a.kademe_x[beden].abs() > 1e-6
                                    || a.faktor[beden].abs() > 1e-6
                                    || a.en_dar[beden].abs() > 1e-6
                                    || a.en_bitis[beden].abs() > 1e-6
                                    || a.grup[beden].abs() > 1e-6
                                    || a.yorum[beden].is_some();
                                if degisti_mi {
                                    ui.label(
                                        egui::RichText::new(line.index.to_string())
                                            .strong()
                                            .color(RENKLER[beden]),
                                    );
                                } else {
                                    ui.label(line.index.to_string());
                                }
                                // 1. Boy
                                let mut yeni_boy = boy_goster;
                                if satir_hucre_numeric(
                                    ui,
                                    acik && !has_curve && !taban && !kapanis,
                                    &mut yeni_boy,
                                    if cm { 0.5 } else { 1.0 },
                                    (0.0, 5000.0),
                                    if cm || mm { 2 } else { 0 },
                                ) {
                                    if cm {
                                        let yeni_mm = (yeni_boy * 10.0).max(0.0);
                                        if mm {
                                            a.boy[beden] += yeni_mm - line.height_mm;
                                        } else {
                                            let yeni_may = mm_to_rows(yeni_mm, &hdr);
                                            a.boy[beden] += f64::from(yeni_may - line.rows);
                                        }
                                    } else {
                                        a.boy[beden] += yeni_boy - boy_goster;
                                    }
                                }
                                // 2. En
                                let mut yeni_en = en_goster;
                                if satir_hucre_numeric(
                                    ui,
                                    acik && !has_curve && !kapanis,
                                    &mut yeni_en,
                                    if cm { 0.5 } else { 1.0 },
                                    (-2000.0, 2000.0),
                                    if cm || mm { 2 } else { 0 },
                                ) {
                                    if cm {
                                        let yeni_mm = yeni_en * 10.0 * k_isaret;
                                        if mm {
                                            a.en[beden] += yeni_mm - line.width_mm;
                                        } else {
                                            let yeni_ilmek = mm_to_stitches(yeni_mm, &hdr);
                                            a.en[beden] += f64::from(yeni_ilmek - line.stitches);
                                        }
                                    } else {
                                        a.en[beden] += (yeni_en - en_goster) * k_isaret;
                                    }
                                }
                                // 3. Kademe Y
                                let ky_goster = f64::from(line.step_y);
                                let mut yeni_ky = ky_goster;
                                if satir_hucre_numeric(
                                    ui,
                                    acik && !has_curve && !taban && !kapanis,
                                    &mut yeni_ky,
                                    1.0,
                                    (0.0, 999.0),
                                    0,
                                ) {
                                    a.kademe_y[beden] += yeni_ky - ky_goster;
                                }
                                // 4. Kademe X
                                let kx_goster = f64::from(line.step_x * x_isaret);
                                let mut yeni_kx = kx_goster;
                                if satir_hucre_numeric(
                                    ui,
                                    acik && !has_curve && !taban && !kapanis,
                                    &mut yeni_kx,
                                    1.0,
                                    (-999.0, 999.0),
                                    0,
                                ) {
                                    a.kademe_x[beden] += (yeni_kx - kx_goster) * k_isaret;
                                }
                                // 5. Faktör
                                let f_goster = f64::from(line.step_factor);
                                let mut yeni_f = f_goster;
                                if satir_hucre_numeric(
                                    ui,
                                    acik && !has_curve && !taban && !kapanis,
                                    &mut yeni_f,
                                    1.0,
                                    (1.0, 999.0),
                                    0,
                                ) {
                                    a.faktor[beden] += yeni_f - f_goster;
                                }
                                // 6. En ---
                                let dar_goster = f64::from(satir_en_dar_degeri(line));
                                let mut yeni_dar = dar_goster;
                                if satir_hucre_numeric(
                                    ui,
                                    acik && !taban && !kapanis,
                                    &mut yeni_dar,
                                    1.0,
                                    (0.0, 99.0),
                                    0,
                                ) {
                                    a.en_dar[beden] += yeni_dar - dar_goster;
                                }
                                // 7. En \\
                                let bitis_goster = f64::from(satir_en_bitis_degeri(line));
                                let mut yeni_bitis = bitis_goster;
                                if satir_hucre_numeric(
                                    ui,
                                    acik && !taban,
                                    &mut yeni_bitis,
                                    1.0,
                                    (0.0, 99.0),
                                    0,
                                ) {
                                    a.en_bitis[beden] += yeni_bitis - bitis_goster;
                                }
                                // 8. Grup
                                let g_goster = f64::from(line.group);
                                let mut yeni_g = g_goster;
                                if satir_hucre_numeric(
                                    ui,
                                    acik,
                                    &mut yeni_g,
                                    1.0,
                                    (0.0, 99.0),
                                    0,
                                ) {
                                    a.grup[beden] += yeni_g - g_goster;
                                }
                                // 9. Kademeli dağıt
                                let dagit_acik = degisti_mi && beden != baz;
                                if ui
                                    .add_enabled(dagit_acik, egui::Button::new("⚡"))
                                    .on_hover_text(
                                        "Bu satıra girilen farkı baz bedene göre tüm bedenlere (XS–XXL) kademeli dağıt",
                                    )
                                    .clicked()
                                {
                                    satir_farki_dagit(&mut a, baz, beden);
                                    s.mesaj = format!(
                                        "Satır {} farkı tüm bedenlere kademeli dağıtıldı.",
                                        line.index
                                    );
                                }
                                // 10. Yorum
                                let mut yeni_yorum = line.comment.clone();
                                ui.add_enabled(
                                    acik,
                                    egui::TextEdit::singleline(&mut yeni_yorum).desired_width(100.0),
                                );
                                if yeni_yorum != line.comment {
                                    a.yorum[beden] = Some(yeni_yorum);
                                }
                                ui.end_row();
                                if a != onceki {
                                    satirlar.insert(anahtar, a);
                                }
                            }
                        });
                }
                ui.add_space(8.0);
            }
        });
}

fn ust_panel(
    ui: &mut egui::Ui,
    s: &mut Durum,
    doc: &FormDocument,
    e: &mut Eylem,
    (geri_var, ileri_var): (bool, bool),
) {
    let secili = s.secili;
    let ad = ADLAR[secili];
    let serbest = s.ayar.baz != secili || (secili == 1 && !s.ayar.baz_sabit);
    const ORAN: (f64, f64) = (-60.0, 100.0);
    ui.group(|ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.strong(format!(
                "Kalıp Elemanları ({}/{})",
                s.secili_eleman + 1,
                s.ayar.elemanlar.len()
            ));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .checkbox(&mut s.ayar.satir_bazli, "Sadece satır ayarı (% kapalı)")
                    .on_hover_text(
                        "Açıkken genel % ölçekleme yapılmaz; tablodaki her sırayı ayrı ayrı ayarlarsınız",
                    )
                    .changed()
                {
                    if s.ayar.satir_bazli {
                        s.satir_sekme = true;
                        s.tablo = false;
                        s.mesaj = "Satır bazlı mod açık: Her sırayı ve sütunu ayrı ayrı ayarlayabilirsiniz."
                            .to_string();
                    }
                    if s.grid_oto_guncelle {
                        s.onbellek = None;
                    }
                }
            });
        });
        egui::ScrollArea::vertical()
            .id_salt("beden_eleman_listesi")
            .max_height(130.0)
            .show(ui, |ui| {
                for (i, el_ayar) in s.ayar.elemanlar.iter_mut().enumerate() {
                    let aktif = s.secili_eleman == i;
                    ui.horizontal(|ui| {
                        let yazi = egui::RichText::new(&el_ayar.ad).strong().color(if aktif {
                            Color32::from_rgb(0x19, 0x76, 0xD2)
                        } else {
                            Color32::from_gray(40)
                        });
                        if ui.selectable_label(aktif, yazi).clicked() {
                            s.secili_eleman = i;
                        }
                        if !s.ayar.satir_bazli {
                            let mut dahil = !el_ayar.haric;
                            if ui.checkbox(&mut dahil, "Ölçekle").changed() {
                                el_ayar.haric = !dahil;
                            }
                            ui.checkbox(&mut el_ayar.yaka, "Yaka");
                            if !el_ayar.yaka {
                                ui.checkbox(&mut el_ayar.boy_sabit, "Boy sabit");
                            }
                        }
                    });
                }
            });
    });
    ui.add_space(4.0);
    if !s.ayar.satir_bazli {
        ui.horizontal_top(|ui| {
            ui.group(|ui| {
                ui.vertical(|ui| {
                    if let Some(el_ayar) = s.ayar.elemanlar.get_mut(s.secili_eleman) {
                        let baslik = if serbest {
                            format!("{} • {} (%)", el_ayar.ad, ad)
                        } else {
                            format!("{} • {} orijinal", el_ayar.ad, ad)
                        };
                        ui.label(egui::RichText::new(baslik).strong().color(RENKLER[secili]));
                        ui.add_enabled_ui(serbest && !el_ayar.haric, |ui| {
                            egui::Grid::new("oranlar").num_columns(2).show(ui, |ui| {
                                let (en_lbl, boy_lbl) = if el_ayar.yaka {
                                    ("Yaka açıklığı", "Yaka düşük.")
                                } else {
                                    ("Eleman en %", "Eleman boy %")
                                };
                                for (etiket, deger) in [
                                    (en_lbl, &mut el_ayar.en[secili]),
                                    (boy_lbl, &mut el_ayar.boy[secili]),
                                    ("Artırma eni", &mut el_ayar.art_en[secili]),
                                    ("Artırma boyu", &mut el_ayar.art_boy[secili]),
                                    ("Reglan eni", &mut el_ayar.reg_en[secili]),
                                    ("Reglan boyu", &mut el_ayar.reg_boy[secili]),
                                ] {
                                    ui.label(etiket);
                                    numeric(ui, deger, 0.5, ORAN, "");
                                    ui.end_row();
                                }
                            });
                        });
                    }
                });
            });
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
                        if s.grid_oto_guncelle {
                            s.onbellek = None;
                        }
                    }
                    if ui.button("Yoğunluğu sıfırla").clicked() {
                        s.ayar.yog = None;
                        if s.grid_oto_guncelle {
                            s.onbellek = None;
                        }
                    }
                });
            });
        });
    }
    ui.horizontal_wrapped(|ui| {
        ui.strong("Orijinal:");
        for i in 0..6 {
            let kilitli_s = s.ayar.baz_sabit && s.ayar.baz == 1 && i != 1;
            let mut radio = ui.radio(s.ayar.baz == i, ADLAR[i]);
            if kilitli_s {
                radio = radio.on_hover_text("S baz kilidi açık; değiştirmek için S kilidini açın.");
            }
            if radio.clicked() && s.ayar.baz != i {
                if kilitli_s {
                    s.mesaj = "S baz bedeni kilitli. Değiştirmek için 'S kilidi'ni açın.".to_string();
                } else {
                    s.baz_guncelle(i);
                    s.mesaj = format!("Baz beden {} olarak güncellendi.", ADLAR[i]);
                }
            }
        }
        let kilit_etiket = if s.ayar.baz_sabit {
            "🔒 S kilidi"
        } else {
            "🔓 S serbest"
        };
        if ui
            .selectable_label(s.ayar.baz_sabit, kilit_etiket)
            .on_hover_text("İsteğe bağlı: S baz bedenini kilitle veya serbest bırak")
            .clicked()
        {
            s.ayar.baz_sabit = !s.ayar.baz_sabit;
            if s.ayar.baz_sabit && s.ayar.baz != 1 {
                s.baz_guncelle(1);
            } else if s.grid_oto_guncelle {
                s.onbellek = None;
            }
            s.mesaj = if s.ayar.baz_sabit {
                "S baz kilitlendi; S ayarları değiştirilemez.".to_string()
            } else {
                "S baz serbest bırakıldı; S ayarları aktif.".to_string()
            };
        }
        let baz_yap_acik = s.ayar.baz != secili && !(secili == 1 && s.ayar.baz_sabit);
        if ui
            .add_enabled(baz_yap_acik, egui::Button::new(format!("↻ {ad} baz yap")))
            .on_hover_text("Seçili bedeni baz yapar, oranları doldurur ve grid'i günceller")
            .clicked()
        {
            s.baz_guncelle(secili);
            s.mesaj = format!("{ad} baz beden yapıldı ve grid güncellendi.");
        }
        if ui
            .checkbox(&mut s.grid_oto_guncelle, "Grid oto")
            .on_hover_text("Baz veya ayar değiştiğinde seçilen kalıp grid'ini otomatik güncelle")
            .changed()
        {
            if s.grid_oto_guncelle {
                s.onbellek = None;
            }
            s.mesaj = if s.grid_oto_guncelle {
                "Grid oto aktif: Uygula basmadan tablo güncellenir.".to_string()
            } else {
                "Grid oto kapalı.".to_string()
            };
        }
    });
    ui.separator();
    egui::Grid::new("islemler")
        .num_columns(2)
        .spacing(vec2(8.0, 6.0))
        .show(ui, |ui| {
            e.uygula |= eylem_butonu(
                ui,
                true,
                "✔",
                &format!("{ad} uygula"),
                "Ana forma işle",
                Color32::from_rgb(0x1B, 0x5E, 0x20),
                Color32::from_rgb(0xE8, 0xF5, 0xE9),
            );
            e.kaydet_secili |= eylem_butonu(
                ui,
                true,
                "💾",
                &format!("{ad} kaydet"),
                "Tek beden dosyası",
                Color32::from_rgb(0x0D, 0x47, 0xA1),
                Color32::from_rgb(0xE3, 0xF2, 0xFD),
            );
            ui.end_row();
            e.geri |= eylem_butonu(
                ui,
                geri_var,
                "↶",
                "Geri Al",
                "Önceki hal",
                Color32::from_rgb(0x37, 0x47, 0x4F),
                Color32::from_rgb(0xF5, 0xF7, 0xF8),
            );
            e.ileri |= eylem_butonu(
                ui,
                ileri_var,
                "↷",
                "İleri Al",
                "Sonraki hal",
                Color32::from_rgb(0x37, 0x47, 0x4F),
                Color32::from_rgb(0xF5, 0xF7, 0xF8),
            );
            ui.end_row();
            e.ac_secili |= eylem_butonu(
                ui,
                true,
                "⧉",
                &format!("{ad} sekme"),
                "Yeni sekmede aç",
                Color32::from_rgb(0x4A, 0x14, 0x8C),
                Color32::from_rgb(0xF3, 0xE5, 0xF5),
            );
            e.ac_hepsi |= eylem_butonu(
                ui,
                true,
                "⧉",
                "Tümü sekme",
                "XS–XXL yeni sekme",
                Color32::from_rgb(0x31, 0x1B, 0x92),
                Color32::from_rgb(0xED, 0xE7, 0xF6),
            );
            ui.end_row();
            e.kaydet_hepsi |= eylem_butonu(
                ui,
                true,
                "🗂",
                "Tümünü kaydet",
                "Klasöre 6 beden",
                Color32::from_rgb(0xBF, 0x36, 0x0C),
                Color32::from_rgb(0xFB, 0xE9, 0xE7),
            );
            ui.end_row();
        });
    if !s.mesaj.is_empty() {
        ui.label(&s.mesaj);
    }
    if let Some((_, _, l)) = &s.onbellek {
        let cm = s.cm;
        let mm = doc.header.input_format == InputFormat::Mm;
        let g0 = evaluate_document_geometry(doc);
        let eski = grid_olculeri(doc, &g0, s.secili_eleman, cm);
        let yeni = grid_olculeri(&l[secili].0, &l[secili].1, s.secili_eleman, cm);
        ui.separator();
        ui.horizontal(|ui| {
            ui.strong("Birim:");
            ui.radio_value(&mut s.cm, false, if mm { "mm" } else { "İlmek / May" });
            ui.radio_value(&mut s.cm, true, "cm");
        });
        if let Some(el_ayar) = s.ayar.elemanlar.get(s.secili_eleman) {
            ui.label(egui::RichText::new(format!("Ölçüler: {}", el_ayar.ad)).strong());
        }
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

pub fn show(
    ctx: &egui::Context,
    doc: &mut FormDocument,
    undo: &mut UndoStack,
) -> Vec<FormDocument> {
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
    let kimlik = (doc.file_path.clone(), doc.header.name.clone());
    if s.asil.is_some() && s.kimlik != kimlik {
        // Başka bir kalıp açıldı: eski ayarlar taşınmaz
        *s = Durum::default();
    }
    s.kimlik = kimlik;
    let mut guncel_elemanlar = Vec::with_capacity(doc.elements.len());
    for (idx, el) in doc.elements.iter().enumerate() {
        let gorunen_ad = eleman_gorunen_ad(idx, el);
        if let Some(mut mevcut) = s.ayar.elemanlar.get(idx).cloned() {
            mevcut.ad = gorunen_ad;
            guncel_elemanlar.push(mevcut);
        } else {
            let yaka_mi = matches!(el.art_tag_id, 2 | 7)
                || matches!(
                    el.element_type(),
                    ElementType::Neckline | ElementType::Armhole
                );
            let mut yeni_el = ElemanAyar {
                ad: gorunen_ad,
                haric: false,
                yaka: yaka_mi,
                boy_sabit: !yaka_mi,
                en: [0.0; 6],
                boy: [0.0; 6],
                art_boy: [0.0; 6],
                art_en: [0.0; 6],
                reg_boy: [0.0; 6],
                reg_en: [0.0; 6],
                kaydir_x: [0.0; 6],
                ayri: false,
            };
            s.eleman_doldur(&mut yeni_el);
            guncel_elemanlar.push(yeni_el);
        }
    }
    s.ayar.elemanlar = guncel_elemanlar;
    if s.secili_eleman >= s.ayar.elemanlar.len() {
        s.secili_eleman = 0;
    }
    let distan_degisti = s
        .yazilan
        .as_ref()
        .is_some_and(|(h, el)| *h != doc.header || *el != doc.elements);
    if s.asil.is_none() || distan_degisti {
        if let Some(iz) = s.izler.iter().flatten().rev().find(|iz| iz.ayni(doc)) {
            // Geri al / ileri al: o halin ayarlarına dön
            s.ayar = iz.ayar.clone();
            s.asil = Some(iz.asil.clone());
        } else {
            // Ana tabloda elle düzenleme: bu hal, seçili bedenin orijinali olur
            if distan_degisti {
                let b = s.secili;
                yeniden_bazla(&mut s.ayar, b);
                s.ayar.baz_sabit &= b == 1;
                let adet = doc.elements.len();
                s.ayar.satirlar.retain(|k, _| k.0 < adet);
            }
            s.asil = Some(Arc::new(doc.clone()));
        }
        s.yazilan = Some((doc.header.clone(), doc.elements.clone()));
        s.uygulanan = Some((s.ayar.clone(), s.secili));
        s.onbellek = None;
    }
    let asil = s.asil.clone().unwrap_or_else(|| Arc::new(doc.clone()));
    let geri_var = s.izler.iter().any(|p| p[1].ayni(doc));
    let ileri_var = s.izler.iter().any(|p| p[0].ayni(doc));
    let onceki_oto = s.grid_oto_guncelle;
    let mut acik = true;
    let mut e = Eylem::default();
    let guncel = s.onbellek.as_ref().is_some_and(|(d, a, _)| {
        d.header == asil.header && d.elements == asil.elements && *a == s.ayar
    });
    if !guncel {
        let liste = (0..6)
            .map(|i| {
                let d = olcekle(&asil, i, &s.ayar);
                let g = Arc::new(evaluate_document_geometry(&d));
                (d, g)
            })
            .collect();
        s.onbellek = Some(((*asil).clone(), s.ayar.clone(), liste));
        ctx.request_repaint();
    }
    let pencere = egui::ViewportBuilder::default()
        .with_title("Beden Seti")
        .with_inner_size([1160.0, 640.0])
        .with_min_inner_size([680.0, 380.0])
        .with_window_level(if s.bekleyen.is_some() {
            egui::WindowLevel::Normal
        } else {
            egui::WindowLevel::AlwaysOnTop
        });
    let mut fare_basili = false;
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
            fare_basili = ctx.input(|i| i.pointer.any_down());
            e.geri |= ctrl_z && geri_var;
            e.ileri |= ctrl_y && ileri_var;
            egui::CentralPanel::default().show(ctx, |ui| {
                buyuk_yazi(ui);
                beden_secici(ui, s);
                ui.separator();
                let yukseklik = ui.available_height();
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(470.0);
                        egui::ScrollArea::vertical()
                            .id_salt("beden_sol")
                            .max_height(yukseklik)
                            .show(ui, |ui| ust_panel(ui, s, &asil, &mut e, (geri_var, ileri_var)));
                    });
                    ui.separator();
                    ui.vertical(|ui| {
                        ui.horizontal_wrapped(|ui| {
                            if ui
                                .selectable_label(s.satir_sekme, "🎚 Satır ayarı")
                                .clicked()
                            {
                                (s.tablo, s.satir_sekme) = (false, true);
                            }
                            if ui
                                .selectable_label(!s.tablo && !s.satir_sekme, "📐 Çizim")
                                .clicked()
                            {
                                (s.tablo, s.satir_sekme) = (false, false);
                            }
                            if ui
                                .selectable_label(s.tablo, "📋 Değişen ölçüler")
                                .clicked()
                            {
                                (s.tablo, s.satir_sekme) = (true, false);
                            }
                            if s.tablo {
                                ui.separator();
                                ui.radio_value(&mut s.orgu_isareti, true, "Artırma + / Reglan −");
                                ui.radio_value(&mut s.orgu_isareti, false, "Sağa + / Sola −");
                            }
                        });
                        if s.satir_sekme {
                            satir_ayari(ui, s);
                            return;
                        }
                        if s.tablo {
                            olcu_tablosu(ui, s, &asil);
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
                        if onizleme(ui, s, &asil) {
                            e.kaydet_secili = true;
                        }
                    });
                });
            });
        },
    );
    if s.grid_oto_guncelle && (!onceki_oto || s.onbellek.is_none()) {
        s.onbellek = None;
        ctx.request_repaint();
    }
    let Eylem {
        uygula,
        geri,
        ileri,
        ac_secili,
        ac_hepsi,
        kaydet_secili,
        kaydet_hepsi,
    } = e;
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
        ctx.request_repaint();
    }
    let (kaydet_secili, kaydet_hepsi) = (simdi_secili, simdi_hepsi);
    if let Some((_, onbellek_ayar, liste)) = &s.onbellek {
        let taze = *onbellek_ayar == s.ayar;
        if !taze {
            ctx.request_repaint();
        }
        let hazirla = |i: usize| {
            let mut d = liste[i].0.clone();
            d.header.name = format!("{} {}", d.header.name, ADLAR[i]).trim().to_string();
            d.header.write_protected = false;
            d.file_path = None;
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
                .set_file_name(&format!("{}{}.{uz}", kok_ad(doc), ADLAR[i]))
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
            let mut pencere =
                rfd::FileDialog::new().set_title("Bedenlerin kaydedileceği klasör");
            if let Some(k) = doc.file_path.as_deref().and_then(Path::parent) {
                pencere = pencere.set_directory(k);
            }
            if let Some(klasor) = pencere.pick_folder() {
                let mut sayi = 0;
                let mut hatalar = Vec::new();
                for i in 0..6 {
                    let d = &liste[i].0;
                    let ad = format!("{}{}", kok_ad(doc), ADLAR[i]);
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
        let hedef = &liste[s.secili].0;
        let farkli = doc.header != hedef.header || doc.elements != hedef.elements;
        let degisti = s
            .uygulanan
            .as_ref()
            .is_none_or(|(a, b)| *a != s.ayar || *b != s.secili);
        let canli = taze && s.grid_oto_guncelle && degisti && !fare_basili && !geri && !ileri;
        if (uygula || canli) && farkli {
            let onceki_ayar = s
                .uygulanan
                .as_ref()
                .map_or_else(|| s.ayar.clone(), |u| u.0.clone());
            let onceki = Iz::al(doc, &onceki_ayar, &asil);
            undo.push("Beden uygula", doc);
            *doc = hedef.clone();
            doc.dirty = true;
            let mut yeni_asil = asil.clone();
            if uygula {
                yeniden_bazla(&mut s.ayar, s.secili);
                yeni_asil = Arc::new(doc.clone());
                s.asil = Some(yeni_asil.clone());
            }
            s.izler.push([onceki, Iz::al(doc, &s.ayar, &yeni_asil)]);
            s.yazilan = Some((doc.header.clone(), doc.elements.clone()));
            s.mesaj = format!("{} bedeni ana tabloya işlendi.", ADLAR[s.secili]);
            ctx.request_repaint();
        }
        if uygula || canli {
            s.uygulanan = Some((s.ayar.clone(), s.secili));
        }
    }
    if geri && undo.undo(doc) {
        doc.dirty = true;
        s.onbellek = None;
        s.mesaj = "Geri alındı.".to_string();
        ctx.request_repaint();
    } else if ileri && undo.redo(doc) {
        doc.dirty = true;
        s.onbellek = None;
        s.mesaj = "İleri alındı.".to_string();
        ctx.request_repaint();
    }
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

fn sinirlar(cizgiler: &[Vec<(f64, f64)>]) -> (f64, f64, f64, f64) {
    let mut s = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for &(x, y) in cizgiler.iter().flatten() {
        s = (s.0.min(x), s.1.min(y), s.2.max(x), s.3.max(y));
    }
    s
}

fn olcu(l: &LineSegment) -> (i32, i32) {
    (l.rows, l.stitches.abs())
}

fn olcu_tablosu(ui: &mut egui::Ui, s: &Durum, asil: &FormDocument) {
    let Some((_, _, liste)) = &s.onbellek else {
        return;
    };
    let yeni = &liste[s.secili].0;
    let (ex, ey) = kalip_yogunlugu(asil);
    let (yx, yy) = kalip_yogunlugu(yeni);
    let cm_ceviri = |v: i32, yog: f64| f64::from(v.abs()) / yog.max(0.01);
    let kirmizi = Color32::from_rgb(0xD8, 0x43, 0x15);
    let fark = |ui: &mut egui::Ui, eski: String, yeni: String| {
        if eski == yeni {
            ui.label(eski);
        } else {
            ui.label(
                egui::RichText::new(format!("{eski} → {yeni}"))
                    .color(kirmizi)
                    .strong(),
            );
        }
    };
    const TURLER: [&str; 4] = ["Taban/en", "Düz", "Artırma", "Reglan"];
    let mut toplam = [[(0i32, 0i32, 0i32, 0i32); 2]; 4];
    for (ei, (e1, e2)) in asil.elements.iter().zip(&yeni.elements).enumerate() {
        let yaka = s.ayar.elemanlar.get(ei).is_some_and(|e| e.yaka);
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
        egui::RichText::new(format!(
            "Baz {} → {} bedeni: sol / sağ çizgiler",
            ADLAR[s.ayar.baz], ADLAR[s.secili]
        ))
        .size(17.0)
        .strong()
        .color(RENKLER[s.secili]),
    );
    egui::ScrollArea::both().id_salt("olcu_tablosu").show(ui, |ui| {
        ui.strong("Tüm bedenler (seçili eleman)");
        let mm = asil.header.input_format == InputFormat::Mm;
        egui::Grid::new("tum_bedenler").striped(true).show(ui, |ui| {
            for b in [
                "Beden",
                "Sol boy",
                "Sol en geniş",
                "Sağ boy",
                "Sağ en geniş",
                "Toplam en",
            ] {
                ui.strong(b);
            }
            ui.end_row();
            for (i, (d, g)) in liste.iter().enumerate() {
                let (sol, sag, toplam_en) = grid_olculeri(d, g, s.secili_eleman, s.cm);
                ui.label(egui::RichText::new(ADLAR[i]).color(RENKLER[i]).strong());
                for v in [sol[0], sol[2], sag[0], sag[2], toplam_en] {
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
                    fark(
                        ui,
                        format!("{:.1}", cm_ceviri(m1, ey)),
                        format!("{:.1}", cm_ceviri(m2, yy)),
                    );
                    fark(ui, i1.to_string(), i2.to_string());
                    fark(
                        ui,
                        format!("{:.1}", cm_ceviri(i1, ex)),
                        format!("{:.1}", cm_ceviri(i2, yx)),
                    );
                    ui.end_row();
                }
            }
        });
        ui.add_space(8.0);
        for (ei, (e1, e2)) in asil.elements.iter().zip(&yeni.elements).enumerate() {
            let yaka = s.ayar.elemanlar.get(ei).is_some_and(|e| e.yaka);
            let el_baslik = s
                .ayar
                .elemanlar
                .get(ei)
                .map(|e| e.ad.clone())
                .unwrap_or_else(|| format!("Eleman {}", ei + 1));
            ui.horizontal_top(|ui| {
                for side in [LineSide::Left, LineSide::Right] {
                    ui.vertical(|ui| {
                        let taraf = if side == LineSide::Left { "Sol" } else { "Sağ" };
                        let isaret = if s.orgu_isareti {
                            orgu_isareti_hesapla(side, e1)
                        } else {
                            1
                        };
                        let ek = if yaka { " (yaka)" } else { "" };
                        ui.strong(format!("{el_baslik}{ek}  •  {taraf} çizgiler"));
                        egui::Grid::new(("olcu_satir", ei, taraf))
                            .striped(true)
                            .show(ui, |ui| {
                                for b in ["No", "Boy (may)", "En (ilmek)", "Boy cm", "En cm"] {
                                    ui.strong(b);
                                }
                                ui.end_row();
                                for (a, b) in e1.lines(side).iter().zip(e2.lines(side).iter()) {
                                    ui.label(a.index.to_string());
                                    fark(ui, a.rows.to_string(), b.rows.to_string());
                                    fark(
                                        ui,
                                        (a.stitches * isaret).to_string(),
                                        (b.stitches * isaret).to_string(),
                                    );
                                    let k = f64::from(isaret);
                                    fark(
                                        ui,
                                        format!("{:.2}", a.height_mm / 10.0),
                                        format!("{:.2}", b.height_mm / 10.0),
                                    );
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

fn orgu_isareti_hesapla(side: LineSide, el: &ShapeElement) -> i32 {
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

fn onizleme(ui: &mut egui::Ui, s: &mut Durum, asil: &FormDocument) -> bool {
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
    let mut sekiller = Vec::new();
    let baz = s.ayar.baz;
    let isaretle = s.isaretle;
    for i in (0..6).filter(|&i| s.goster[i] || i == s.secili) {
        let cizgiler = cizgi_noktalari(&liste[i].1);
        let (x0, y0, x1, y1) = sinirlar(&cizgiler);
        if x0 <= x1 {
            sekiller.push((i, cizgiler, x0, y0, x1, y1));
        }
    }
    let asil_cizgiler = cizgi_noktalari(&evaluate_document_geometry(asil));
    let (ax0, ay0, ax1, ay1) = sinirlar(&asil_cizgiler);
    let gen = sekiller
        .iter()
        .map(|k| k.4 - k.2)
        .fold((ax1 - ax0).max(1.0), f64::max);
    let yuk = sekiller
        .iter()
        .map(|k| k.5 - k.3)
        .fold((ay1 - ay0).max(1.0), f64::max);
    let olcek = ((f64::from(alan.width()) - 30.0) / gen)
        .min((f64::from(alan.height()) - 30.0) / yuk) as f32
        * s.zoom;
    let merkez = alan.center() + s.kaydir;
    let painter = painter.with_clip_rect(alan);
    sekiller.sort_by_key(|k| k.0 == s.secili);
    let imlec = resp.hover_pos();
    let mut yakin: Vec<usize> = Vec::new();
    let mut yer_secili = None;
    if isaretle && ax0 <= ax1 {
        let cx = (ax0 + ax1) * 0.5;
        let ky = match s.hiza {
            Hiza::Alt => ay0 + yuk * 0.5,
            Hiza::Orta => (ay0 + ay1) * 0.5,
            Hiza::Ust => ay1 - yuk * 0.5,
        };
        for c in &asil_cizgiler {
            let nokta: Vec<Pos2> = c
                .iter()
                .map(|&(x, y)| merkez + vec2((x - cx) as f32, -(y - ky) as f32) * olcek)
                .collect();
            let kalem = Stroke::new(2.0_f32, Color32::from_gray(120));
            painter.extend(egui::Shape::dashed_line(&nokta, kalem, 7.0, 4.0));
        }
    }
    for (i, cizgiler, x0, y0, x1, y1) in &sekiller {
        let cx = (x0 + x1) * 0.5;
        let kayma_y = match s.hiza {
            Hiza::Alt => y0 + yuk * 0.5,
            Hiza::Orta => (y0 + y1) * 0.5,
            Hiza::Ust => y1 - yuk * 0.5,
        };
        if *i == s.secili {
            yer_secili = Some((cx, kayma_y));
        }
        let kalinlik: f32 = if *i == s.secili { 3.8 } else { 1.6 };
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
            painter.add(egui::Shape::line(
                nokta,
                Stroke::new(kalinlik, RENKLER[*i]),
            ));
        }
    }
    if let (true, Some(ys)) = (isaretle, yer_secili) {
        let ekrana = |x: f64, y: f64, (cx, ky): (f64, f64)| {
            merkez + vec2((x - cx) as f32, -(y - ky) as f32) * olcek
        };
        let kirmizi = Color32::from_rgb(0xD5, 0x00, 0x00);
        let mut dolu: Vec<egui::Rect> = Vec::new();
        let (yeni_doc, yeni_geo) = (&liste[s.secili].0, &liste[s.secili].1);
        let asil_doc = asil;
        let mm = asil_doc.header.input_format == InputFormat::Mm;
        let belgeler = asil_doc.elements.iter().zip(&yeni_doc.elements);
        for ((d1, d2), eg) in belgeler.zip(&yeni_geo.elements) {
            for side in [LineSide::Left, LineSide::Right] {
                let segs = if side == LineSide::Left {
                    &eg.left_segments
                } else {
                    &eg.right_segments
                };
                let isaret = if s.orgu_isareti {
                    orgu_isareti_hesapla(side, d1)
                } else {
                    1
                };
                for seg in segs {
                    let li = seg.line_index;
                    let (Some(a), Some(b)) = (d1.lines(side).get(li), d2.lines(side).get(li))
                    else {
                        continue;
                    };
                    if side == LineSide::Right {
                        let ayni = |d: &ShapeElement, l: &LineSegment| {
                            d.lines(LineSide::Left)
                                .get(li)
                                .is_some_and(|sol| olcu(sol) == olcu(l))
                        };
                        if ayni(d1, a) && ayni(d2, b) {
                            continue;
                        }
                    }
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
                        } else {
                            satir.push(format!("{ad} {y}"));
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
                    let uc = if solda {
                        kutu.right_center()
                    } else {
                        kutu.left_center()
                    };
                    painter.line_segment(
                        [orta, uc],
                        Stroke::new(0.8_f32, Color32::from_gray(150)),
                    );
                    painter.rect_filled(kutu, 3.0, Color32::WHITE);
                    painter.galley(kutu.min + vec2(3.0, 1.0), yazi, kirmizi);
                }
            }
        }
        painter.text(
            alan.left_bottom() + vec2(10.0, -8.0),
            egui::Align2::LEFT_BOTTOM,
            format!(
                "Gri kesik: {} (orijinal)   •   Renkli: {}",
                ADLAR[baz], ADLAR[s.secili]
            ),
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
        s.secili = match yakin.iter().position(|&i| i == s.secili) {
            Some(k) => yakin[(k + 1) % yakin.len()],
            None => yakin[0],
        };
    }
    let adlar: Vec<&str> = yakin.iter().map(|&i| ADLAR[i]).collect();
    resp.on_hover_text_at_pointer(adlar.join(" / "));
    false
}

fn uzaklik(p: Pos2, a: Pos2, b: Pos2) -> f32 {
    let ab = b - a;
    let t = ((p - a).dot(ab) / ab.length_sq().max(1e-6)).clamp(0.0, 1.0);
    p.distance(a + ab * t)
}
