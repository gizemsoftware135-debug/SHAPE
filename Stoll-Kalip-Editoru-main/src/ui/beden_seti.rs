//! Beden Seti (XS … XXL): % oranıyla en/boy büyütme-küçültme ve üst üste canlı ön izleme.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use egui::{vec2, Color32, Pos2, Sense, Stroke};

use stoll_kalip_editoru::io::prepare_and_save_doc;
use stoll_kalip_editoru::math::{
    auto_detect_line_function_in_context, auto_sync_closing_lines, closing_line_index,
    evaluate_document_geometry, recalc_line_from_mm_for_side,
    recalc_line_from_step_edit_for_element, recalc_line_from_stitches_and_rows_for_side,
    snapshot_endline_distances, sync_all_endline_elements, sync_all_mirrored_elements,
    sync_mirrored_right_lines, DocumentGeometry, SegmentSpan,
};
use stoll_kalip_editoru::model::{
    CurveStep, ElementType, FormDocument, FormHeader, InputFormat, KanteChildSlot, LineFunction,
    LineSegment, LineSide, ModuleAssignment, ShapeElement, UndoStack, YReferenceLine,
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

#[derive(Clone, PartialEq)]
struct ElemanAyar {
    ad: String,
    haric: bool,
    yaka: bool,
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

/// Tek bir çizgi satırının beden bazında elle verilen farkları.
#[derive(Clone, Default, PartialEq)]
struct SatirAyar {
    boy: [f64; 6],
    en: [f64; 6],
    kademe_y: [f64; 6],
    kademe_x: [f64; 6],
    faktor: [f64; 6],
    grup: [f64; 6],
    genislik: [f64; 6],
    sondurme: [f64; 6],
    yorum: [Option<String>; 6],
    fonksiyon: [Option<LineFunction>; 6],
}

/// (eleman, taraf: 0 = sol / 1 = sağ, satır)
type SatirAnahtar = (usize, u8, usize);

#[derive(Clone, PartialEq)]
struct Ayar {
    baz: usize,
    /// İsteğe bağlı baz (S) kilidi: false iken S üzerinde de ayar yapılabilir.
    baz_sabit: bool,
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
    secili_grup: usize,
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
    /// Sürükleme / yazma sürüyor: tek bir geri alma adımı tutulur
    oturum: bool,
    /// 0: tümü, 1: en/omuz (may 0), 2: düz, 3: artırma, 4: reglan
    filtre: usize,
    /// Sırada bekleyen kayıt: (kalan kare, hepsi mi)
    bekleyen: Option<(u8, bool)>,
    onbellek: Option<(
        FormDocument,
        Ayar,
        Vec<(FormDocument, Arc<DocumentGeometry>)>,
    )>,
}

impl Default for Durum {
    fn default() -> Self {
        Self {
            ayar: Ayar {
                baz: 1,
                baz_sabit: false,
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
            secili_grup: 0,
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
            oturum: false,
            filtre: 0,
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

fn eleman_grup_adi(el: &ShapeElement, ayar: &ElemanAyar) -> String {
    if ayar.haric {
        return "Hariç Tutulanlar".to_string();
    }
    if ayar.yaka {
        return "Yaka / Kol Oyuğu".to_string();
    }
    let tur = element_art_label_tr(el.art_tag_id);
    if tur.trim().is_empty() {
        "Diğer".to_string()
    } else {
        tur.to_string()
    }
}

/// `b` bedeni orijinal kalıp olacak şekilde bütün farkları yeniden hesaplar.
fn yeniden_bazla(ayar: &mut Ayar, b: usize) {
    fn kaydir(d: &mut [f64; 6], b: usize) {
        let t = d[b];
        d.iter_mut().for_each(|v| *v -= t);
    }
    for el in &mut ayar.elemanlar {
        for dizi in [
            &mut el.en,
            &mut el.boy,
            &mut el.art_en,
            &mut el.art_boy,
            &mut el.reg_en,
            &mut el.reg_boy,
        ] {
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
            &mut a.grup,
            &mut a.genislik,
            &mut a.sondurme,
        ] {
            kaydir(d, b);
        }
    }
    ayar.baz = b;
    ayar.yog = None;
}

/// Izgaradaki "genişlik" sütunlarında görünen etkin modül genişliği.
fn modul_genisligi(modules: &[ModuleAssignment], hepsi: i64) -> Option<i32> {
    modules
        .iter()
        .find(|m| i64::from(m.module_art_id) == hepsi)
        .or_else(|| modules.iter().find(|m| m.module_art_id == 0))
        .or_else(|| modules.iter().find(|m| m.module_art_id >= 0 && m.width > 0))
        .or_else(|| modules.first())
        .map(|m| m.width)
}

fn modul_genisligi_yaz(modules: &mut [ModuleAssignment], hepsi: i64, deger: i32) {
    let hedef = if (0..=12).contains(&hepsi) { hepsi } else { 0 };
    if let Some(m) = modules
        .iter_mut()
        .find(|m| i64::from(m.module_art_id) == hedef)
    {
        m.width = deger;
    }
}

/// (artırma/reglan genişliği, söndürme genişliği); None: o satırda etkin değil.
fn genislikler(line: &LineSegment) -> (Option<i32>, Option<i32>) {
    let etkin = |h: i64| (0..=12).contains(&h);
    let dar = if line.function.to_id() == 2 {
        line.widening
            .as_ref()
            .filter(|w| etkin(w.for_all_structures))
            .map(|w| modul_genisligi(&w.modules, w.for_all_structures).unwrap_or(1))
    } else {
        line.narrowing
            .as_ref()
            .filter(|n| etkin(n.for_all_structures))
            .map(|n| modul_genisligi(&n.modules, n.for_all_structures).unwrap_or(0))
    };
    let son = line
        .fade_out
        .as_ref()
        .filter(|f| etkin(f.for_all_structures))
        .map(|f| modul_genisligi(&f.modules, f.for_all_structures).unwrap_or(0));
    (dar, son)
}

fn genislik_uygula(line: &mut LineSegment, dar_fark: f64, son_fark: f64) {
    let (dar, son) = genislikler(line);
    if let Some(v) = dar.filter(|_| dar_fark != 0.0) {
        let v = (v + dar_fark.round() as i32).max(0);
        if line.function.to_id() == 2 {
            if let Some(w) = line.widening.as_mut() {
                let h = w.for_all_structures;
                modul_genisligi_yaz(&mut w.modules, h, v);
            }
            line.ensure_child_slot(KanteChildSlot::Widening);
            if let Some(cv) = line.curve.as_mut() {
                cv.steps.iter_mut().for_each(|a| a.widening_width = v);
            }
        } else {
            if let Some(n) = line.narrowing.as_mut() {
                let h = n.for_all_structures;
                modul_genisligi_yaz(&mut n.modules, h, v);
            }
            line.ensure_child_slot(KanteChildSlot::Narrowing);
            if let Some(cv) = line.curve.as_mut() {
                cv.steps.iter_mut().for_each(|a| a.narrowing_width = v);
            }
        }
    }
    if let Some(v) = son.filter(|_| son_fark != 0.0) {
        let v = (v + son_fark.round() as i32).max(0);
        if let Some(f) = line.fade_out.as_mut() {
            let h = f.for_all_structures;
            modul_genisligi_yaz(&mut f.modules, h, v);
        }
        line.ensure_child_slot(KanteChildSlot::FadeOut);
        if let Some(cv) = line.curve.as_mut() {
            cv.steps.iter_mut().for_each(|a| a.fade_out_width = v);
        }
    }
}

/// Satırın türü: 1 en/omuz (may 0), 2 düz, 3 artırma, 4 reglan.
fn satir_turu(line: &LineSegment, side: LineSide) -> usize {
    let disa = if side == LineSide::Left { -1 } else { 1 };
    if line.rows == 0 && line.height_mm.abs() < 0.01 {
        1
    } else if line.stitches == 0 && line.width_mm.abs() < 0.01 {
        2
    } else if line.stitches.signum() == disa {
        3
    } else {
        4
    }
}

/// Eğri adımlarının toplamını `fark` kadar değiştirir; dağıtılabilen miktarı döndürür.
fn egri_dagit(adimlar: &mut Vec<CurveStep>, fark: i32, boy: bool, yon: i32) -> i32 {
    let art = fark.signum();
    let mut kalan = fark.abs();
    let mut etiket = adimlar.iter().map(|a| a.tag_id).max().unwrap_or(0);
    while kalan > 0 {
        let mut ilerledi = false;
        let mut i = adimlar.len();
        while i > 0 && kalan > 0 {
            i -= 1;
            let a = &adimlar[i];
            let deger = if boy { a.step_height } else { a.step_width };
            let en_az = i32::from(boy);
            if a.group_factor > 1 || a.factor < 1 || (art < 0 && deger.abs() <= en_az) {
                continue;
            }
            let al = kalan.min(a.factor);
            let isaret = if deger != 0 { deger.signum() } else { yon };
            let yeni = (deger.abs() + art) * isaret;
            let mut parca = a.clone();
            parca.factor = al;
            if boy {
                parca.step_height = yeni;
            } else {
                parca.step_width = yeni;
            }
            if al < adimlar[i].factor {
                etiket += 1;
                parca.tag_id = etiket;
                adimlar[i].factor -= al;
                adimlar.insert(i + 1, parca);
            } else {
                adimlar[i] = parca;
            }
            kalan -= al;
            ilerledi = true;
        }
        if !ilerledi {
            break;
        }
    }
    for (n, a) in adimlar.iter_mut().enumerate() {
        a.index = n as i32 + 1;
    }
    (fark.abs() - kalan) * art
}

/// Eğri (kademeli) sıranın boy ve enini adımlarıyla birlikte değiştirir.
fn egri_ayarla(line: &mut LineSegment, hdr: &FormHeader, boy: i32, en: i32) {
    let (eski_boy, eski_en) = (line.rows, line.stitches);
    if boy == eski_boy && en == eski_en {
        return;
    }
    let Some(egri) = line.curve.as_mut() else {
        return;
    };
    let yon = if en != 0 {
        en.signum()
    } else {
        eski_en.signum()
    };
    let d_boy = egri_dagit(&mut egri.steps, boy - eski_boy, true, 1);
    let d_en = egri_dagit(&mut egri.steps, en.abs() - eski_en.abs(), false, yon);
    line.rows = eski_boy + d_boy;
    line.stitches = (eski_en.abs() + d_en) * yon;
    let taban = hdr.density_base_mm.max(1.0);
    line.height_mm = f64::from(line.rows) * taban / hdr.density_y.max(0.01);
    line.width_mm = f64::from(line.stitches) * taban / hdr.density_x.max(0.01);
    line.curve_meta = None;
}

/// Bedene ait elle verilmiş satır farklarını uygular.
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
        let egri = line.is_curve();
        if egri && (boy != 0.0 || en != 0.0) {
            let (may, ilmek) = if mm_modu {
                let taban = hdr.density_base_mm.max(1.0);
                (
                    ((line.height_mm + boy) * hdr.density_y / taban).round() as i32,
                    ((line.width_mm + en) * hdr.density_x / taban).round() as i32,
                )
            } else {
                (
                    line.rows + boy.round() as i32,
                    line.stitches + en.round() as i32,
                )
            };
            egri_ayarla(line, &hdr, may.max(0), ilmek);
        } else if boy != 0.0 || en != 0.0 {
            if mm_modu {
                line.height_mm = (line.height_mm + boy).max(0.0);
                line.width_mm += en;
                recalc_line_from_mm_for_side(line, &hdr, side);
            } else {
                line.rows = (line.rows + boy.round() as i32).max(0);
                line.stitches += en.round() as i32;
                recalc_line_from_stitches_and_rows_for_side(line, &hdr, side);
            }
            auto_detect_line_function_in_context(
                line,
                li == 0,
                kapanis,
                side == LineSide::Left,
                tur,
            );
        }
        let (ky, kx, f) = (a.kademe_y[beden], a.kademe_x[beden], a.faktor[beden]);
        if !egri && (ky != 0.0 || kx != 0.0 || f != 0.0) {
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
        if a.grup[beden] != 0.0 {
            line.group = (line.group + a.grup[beden].round() as i32).clamp(0, 99);
        }
        if let Some(f) = a.fonksiyon[beden].filter(|_| !taban) {
            line.function = f;
            line.user_set_function = true;
        }
        genislik_uygula(line, a.genislik[beden], a.sondurme[beden]);
        if let Some(y) = &a.yorum[beden] {
            line.comment = y.clone();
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
    let (ana_fx, ana_fy) = ayar
        .elemanlar
        .first()
        .map(|e| {
            if e.haric {
                (1.0, 1.0)
            } else {
                (1.0 + e.en[beden] / 100.0, 1.0 + e.boy[beden] / 100.0)
            }
        })
        .unwrap_or((1.0, 1.0));

    for (ei, el) in doc.elements.iter_mut().enumerate() {
        let Some(el_ayar) = ayar.elemanlar.get(ei) else {
            continue;
        };
        let (fx, fy) = if el_ayar.haric {
            (1.0, 1.0)
        } else {
            (
                1.0 + el_ayar.en[beden] / 100.0,
                1.0 + el_ayar.boy[beden] / 100.0,
            )
        };
        let art = (
            1.0 + el_ayar.art_en[beden] / 100.0,
            1.0 + el_ayar.art_boy[beden] / 100.0,
        );
        let reg = (
            1.0 + el_ayar.reg_en[beden] / 100.0,
            1.0 + el_ayar.reg_boy[beden] / 100.0,
        );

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

        let ayni = |v: f64| (v - 1.0).abs() < 1e-9;
        if [fx, fy, kx, ky, art.0, art.1, reg.0, reg.1]
            .iter()
            .all(|&v| ayni(v))
            && kay == 0.0
        {
            continue;
        }

        let govde = !el_ayar.haric;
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
            let taban: Vec<bool> = (0..el.lines(side).len())
                .map(|li| el.is_base_line_row(side, li))
                .collect();
            for (li, line) in el.lines_mut(side).iter_mut().enumerate() {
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
                    _ if taban[li] => (0, (fx, 1.0)),
                    _ if egik && yon == 0.0 => (0, (1.0, fy)),
                    _ => (0, (1.0, 1.0)),
                };
                if mm_modu {
                    if line.is_curve() && (ly != 1.0 || lx != 1.0) {
                        let taban = hdr.density_base_mm.max(1.0);
                        let may = (line.height_mm * ly * hdr.density_y / taban).round() as i32;
                        let ilmek = (line.width_mm * lx * hdr.density_x / taban).round() as i32;
                        egri_ayarla(line, &hdr, may, ilmek);
                    } else if ly != 1.0 || lx != 1.0 {
                        line.height_mm *= ly;
                        line.width_mm *= lx;
                        recalc_line_from_mm_for_side(line, &hdr, side);
                    }
                } else {
                    let boy = yuv[tur][0].al(line.rows, ly * ky);
                    let en = yuv[tur][1].al(line.stitches, lx * kx);
                    if line.is_curve() {
                        egri_ayarla(line, &hdr, boy, en);
                    } else if boy != line.rows || en != line.stitches {
                        line.rows = boy;
                        line.stitches = en;
                        recalc_line_from_stitches_and_rows_for_side(line, &hdr, side);
                    }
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
            if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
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
    let text_color = if acik { vurgu } else { Color32::from_gray(140) };
    let border_color = if acik { vurgu } else { Color32::from_gray(190) };
    let bg_color = if acik { dolgu } else { Color32::from_gray(245) };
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
        .stroke(Stroke::new(1.8, border_color))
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
                .stroke(Stroke::new(2.0, RENKLER[i]))
                .corner_radius(6.0)
                .min_size(vec2(76.0, 30.0));
            if ui.add(buton).clicked() {
                s.secili = i;
                s.goster[i] = true;
            }
        }
    });
}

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
        if ui
            .add_sized(vec2(22.0, 22.0), egui::Button::new("−"))
            .clicked()
        {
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
        if ui
            .add_sized(vec2(22.0, 22.0), egui::Button::new("+"))
            .clicked()
        {
            *deger = (*deger + adim).min(en_cok);
        }
    });
    *deger != onceki
}

fn fonksiyon_secimi(
    ui: &mut egui::Ui,
    kimlik: (usize, usize, usize),
    mevcut: LineFunction,
    secim: &mut Option<LineFunction>,
    acik: bool,
) {
    let ad = |f: LineFunction| {
        if f == LineFunction::None {
            "Düz (boş)"
        } else {
            f.label_tr()
        }
    };
    ui.add_enabled_ui(acik, |ui| {
        egui::ComboBox::from_id_salt(("satir_fonk", kimlik))
            .selected_text(ad(mevcut))
            .width(120.0)
            .show_ui(ui, |ui| {
                for f in [
                    LineFunction::None,
                    LineFunction::Narrowing,
                    LineFunction::Widening,
                    LineFunction::BindOff,
                    LineFunction::FadeOut,
                    LineFunction::Gore,
                ] {
                    if ui.selectable_label(mevcut == f, ad(f)).clicked() {
                        *secim = Some(f);
                    }
                }
            });
    });
}

fn satir_ayari(ui: &mut egui::Ui, s: &mut Durum) {
    let beden = s.secili;
    let acik = s.ayar.baz != beden || beden == 1;
    let Some((_, _, liste)) = &s.onbellek else {
        return;
    };
    let d = &liste[beden].0;
    let mm = d.header.input_format == InputFormat::Mm;
    let filtre = &mut s.filtre;
    ui.horizontal_wrapped(|ui| {
        ui.label(
            egui::RichText::new(format!("{} bedeni", ADLAR[beden]))
                .strong()
                .color(RENKLER[beden]),
        );
        for (i, ad) in ["Tümü", "En / Omuz düz", "Düz boy", "Artırma", "Reglan"]
            .into_iter()
            .enumerate()
        {
            ui.selectable_value(filtre, i, ad);
        }
        if ui.button("Bu bedenin satır farklarını sıfırla").clicked() {
            for a in s.ayar.satirlar.values_mut() {
                for dizi in [
                    &mut a.boy,
                    &mut a.en,
                    &mut a.kademe_y,
                    &mut a.kademe_x,
                    &mut a.faktor,
                    &mut a.grup,
                    &mut a.genislik,
                    &mut a.sondurme,
                ] {
                    dizi[beden] = 0.0;
                }
                a.yorum[beden] = None;
                a.fonksiyon[beden] = None;
            }
        }
    });
    let filtre = s.filtre;
    let satirlar = &mut s.ayar.satirlar;
    let elemanlar = &mut s.ayar.elemanlar;
    let yukseklik = (ui.available_height() * 0.62).max(200.0);
    egui::ScrollArea::both()
        .id_salt("satir_ayari")
        .max_height(yukseklik)
        .show(ui, |ui| {
            for (ei, (el, el_ayar)) in d.elements.iter().zip(elemanlar.iter_mut()).enumerate() {
                egui::CollapsingHeader::new(el_ayar.ad.clone())
                    .id_salt(("satir_el", ei))
                    .default_open(true)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.checkbox(&mut el_ayar.ayri, "Sol / Sağ ayrı");
                            if ei > 0 {
                                ui.label(if mm {
                                    "Sola − / sağa + (mm):"
                                } else {
                                    "Sola − / sağa + (ilmek):"
                                });
                                ui.add_enabled_ui(acik, |ui| {
                                    numeric(
                                        ui,
                                        &mut el_ayar.kaydir_x[beden],
                                        1.0,
                                        (-2000.0, 2000.0),
                                        "",
                                    );
                                });
                            }
                        });
                        for (taraf, side) in
                            [LineSide::Left, LineSide::Right].into_iter().enumerate()
                        {
                            if taraf == 1 && el.mirrored {
                                ui.label("Sağ taraf solun aynası ('Sol / Sağ ayrı' ile açılır).");
                                continue;
                            }
                            let isaret = f64::from(orgu_isareti(side, el));
                            ui.strong(if taraf == 0 {
                                "Sol çizgiler"
                            } else {
                                "Sağ çizgiler"
                            });
                            egui::Grid::new(("satir_grid", ei, taraf))
                                .striped(true)
                                .show(ui, |ui| {
                                    for b in [
                                        "No",
                                        if mm { "Boy mm" } else { "Boy (may)" },
                                        if mm { "En mm" } else { "En (ilmek)" },
                                        "Kademe Y",
                                        "Kademe X",
                                        "Faktör",
                                        "Kalan Y",
                                        "Kalan X",
                                        "Genişlik",
                                        "Söndürme",
                                        "Fonksiyon",
                                        "Grup",
                                        "Açıklama",
                                    ] {
                                        ui.strong(b);
                                    }
                                    ui.end_row();
                                    for (li, line) in el.lines(side).iter().enumerate() {
                                        if filtre != 0 && satir_turu(line, side) != filtre {
                                            continue;
                                        }
                                        let taban = el.is_base_line_row(side, li);
                                        let kapanis = closing_line_index(el, side) == Some(li);
                                        let serbest = !kapanis;
                                        let kademeli = serbest && !line.is_curve();
                                        let anahtar = (ei, taraf as u8, li);
                                        let mut a =
                                            satirlar.get(&anahtar).cloned().unwrap_or_default();
                                        let onceki = a.clone();
                                        let hucre = |ui: &mut egui::Ui,
                                                     deger: f64,
                                                     fark: &mut f64,
                                                     izin: bool| {
                                            let mut yeni = deger;
                                            ui.add_enabled(
                                                acik && izin,
                                                egui::DragValue::new(&mut yeni)
                                                    .speed(0.2)
                                                    .max_decimals(1),
                                            );
                                            if yeni != deger {
                                                *fark += yeni - deger;
                                            }
                                        };
                                        let (boy, en) = if mm {
                                            (line.height_mm, line.width_mm)
                                        } else {
                                            (f64::from(line.rows), f64::from(line.stitches))
                                        };
                                        ui.label(line.index.to_string());
                                        hucre(ui, boy, &mut a.boy[beden], serbest && !taban);
                                        let mut en_fark = 0.0;
                                        hucre(ui, en * isaret, &mut en_fark, serbest);
                                        a.en[beden] += en_fark * isaret;
                                        hucre(
                                            ui,
                                            f64::from(line.step_y),
                                            &mut a.kademe_y[beden],
                                            kademeli && !taban,
                                        );
                                        let mut x_fark = 0.0;
                                        hucre(
                                            ui,
                                            f64::from(line.step_x) * isaret,
                                            &mut x_fark,
                                            kademeli && !taban,
                                        );
                                        a.kademe_x[beden] += x_fark * isaret;
                                        hucre(
                                            ui,
                                            f64::from(line.step_factor),
                                            &mut a.faktor[beden],
                                            kademeli && !taban,
                                        );
                                        ui.label(line.rest_y.to_string());
                                        ui.label(format!("{:.0}", f64::from(line.rest_x) * isaret));
                                        let (dar, son) = genislikler(line);
                                        for (v, fark) in [
                                            (dar, &mut a.genislik[beden]),
                                            (son, &mut a.sondurme[beden]),
                                        ] {
                                            match v {
                                                Some(v) if !taban => {
                                                    hucre(ui, f64::from(v), fark, true)
                                                }
                                                _ => {
                                                    ui.label("—");
                                                }
                                            }
                                        }
                                        fonksiyon_secimi(
                                            ui,
                                            (ei, taraf, li),
                                            line.function,
                                            &mut a.fonksiyon[beden],
                                            acik && !taban,
                                        );
                                        hucre(ui, f64::from(line.group), &mut a.grup[beden], true);
                                        let mut yorum = line.comment.clone();
                                        if ui
                                            .add_enabled(
                                                acik,
                                                egui::TextEdit::singleline(&mut yorum)
                                                    .desired_width(90.0),
                                            )
                                            .changed()
                                        {
                                            a.yorum[beden] = Some(yorum);
                                        }
                                        ui.end_row();
                                        if a != onceki {
                                            satirlar.insert(anahtar, a);
                                        }
                                    }
                                });
                        }
                    });
            }
        });
}

/// Bütün elemanların bütün sıraları. − / + yalnız o sıranın, o bedendeki değerini değiştirir.
fn sira_listesi(ui: &mut egui::Ui, s: &mut Durum) {
    let beden = s.secili;
    let acik = s.ayar.baz != beden || beden == 1;
    let Some((_, _, liste)) = &s.onbellek else {
        return;
    };
    let d = &liste[beden].0;
    let mm = d.header.input_format == InputFormat::Mm;
    let satirlar = &mut s.ayar.satirlar;
    let elemanlar = &mut s.ayar.elemanlar;
    ui.group(|ui| {
        ui.set_width(ui.available_width());
        ui.label(
            egui::RichText::new(format!("Sıralar • {}", ADLAR[beden]))
                .strong()
                .color(RENKLER[beden]),
        );
        egui::ScrollArea::vertical()
            .id_salt("sira_listesi")
            .max_height(420.0)
            .show(ui, |ui| {
                for (ei, (el, el_ayar)) in d.elements.iter().zip(elemanlar.iter_mut()).enumerate() {
                    egui::CollapsingHeader::new(el_ayar.ad.clone())
                        .id_salt(("sira_eleman", ei))
                        .default_open(true)
                        .show(ui, |ui| {
                            ui.checkbox(&mut el_ayar.ayri, "Sol / Sağ ayrı");
                            for (taraf, side) in
                                [LineSide::Left, LineSide::Right].into_iter().enumerate()
                            {
                                if taraf == 1 && el.mirrored {
                                    ui.label(
                                        "Sağ sıralar solun aynası ('Sol / Sağ ayrı' ile açılır).",
                                    );
                                    continue;
                                }
                                let isaret = f64::from(orgu_isareti(side, el));
                                ui.strong(format!(
                                    "{} çizgiler: {} sıra",
                                    if taraf == 0 { "Sol" } else { "Sağ" },
                                    el.lines(side).len()
                                ));
                                egui::Grid::new(("sira_grid", ei, taraf))
                                    .striped(true)
                                    .show(ui, |ui| {
                                        for b in [
                                            "Sıra",
                                            "Fonksiyon",
                                            if mm { "Boy mm" } else { "Boy (may)" },
                                            if mm { "En mm" } else { "En (ilmek)" },
                                        ] {
                                            ui.strong(b);
                                        }
                                        ui.end_row();
                                        for (li, line) in el.lines(side).iter().enumerate() {
                                            let taban = el.is_base_line_row(side, li);
                                            let kapanis = closing_line_index(el, side) == Some(li);
                                            let (boy, en) = if mm {
                                                (line.height_mm, line.width_mm * isaret)
                                            } else {
                                                (
                                                    f64::from(line.rows),
                                                    f64::from(line.stitches) * isaret,
                                                )
                                            };
                                            ui.label(line.index.to_string());
                                            ui.label(if kapanis {
                                                "Kapanış"
                                            } else {
                                                line.function.label_tr()
                                            });
                                            let anahtar = (ei, taraf as u8, li);
                                            let serbest = acik && !kapanis;
                                            let (mut yeni_boy, mut yeni_en) = (boy, en);
                                            if serbest && !taban {
                                                numeric(
                                                    ui,
                                                    &mut yeni_boy,
                                                    1.0,
                                                    (0.0, 100_000.0),
                                                    "",
                                                );
                                            } else {
                                                ui.label(format!("{boy:.0}"));
                                            }
                                            if serbest {
                                                numeric(
                                                    ui,
                                                    &mut yeni_en,
                                                    1.0,
                                                    (-100_000.0, 100_000.0),
                                                    "",
                                                );
                                            } else {
                                                ui.label(format!("{en:.0}"));
                                            }
                                            if yeni_boy != boy || yeni_en != en {
                                                let a = satirlar.entry(anahtar).or_default();
                                                a.boy[beden] += yeni_boy - boy;
                                                a.en[beden] += (yeni_en - en) * isaret;
                                            }
                                            ui.end_row();
                                        }
                                    });
                            }
                        });
                }
            });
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
    let serbest = s.ayar.baz != secili || secili == 1;
    const ORAN: (f64, f64) = (-60.0, 100.0);

    let mut gruplar: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (idx, el_ayar) in s.ayar.elemanlar.iter().enumerate() {
        let grup_adi = doc
            .elements
            .get(idx)
            .map(|el| eleman_grup_adi(el, el_ayar))
            .unwrap_or_else(|| "Diğer".to_string());
        gruplar.entry(grup_adi).or_default().push(idx);
    }
    let grup_isimleri: Vec<String> = gruplar.keys().cloned().collect();
    if s.secili_grup >= grup_isimleri.len() {
        s.secili_grup = 0;
    }
    let aktif_grup_adi = grup_isimleri
        .get(s.secili_grup)
        .cloned()
        .unwrap_or_default();
    let aktif_grup_elemanlar = gruplar.get(&aktif_grup_adi).cloned().unwrap_or_default();
    let secili_grup_set: BTreeSet<usize> = aktif_grup_elemanlar.iter().copied().collect();

    ui.group(|ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.strong(format!(
                "Kalıp Elemanları ({}/{})",
                s.secili_eleman + 1,
                s.ayar.elemanlar.len()
            ));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("Arayı tüm elemanlara uygula").clicked() {
                    s.adimdan_doldur();
                    if s.grid_oto_guncelle {
                        s.onbellek = None;
                    }
                }
            });
        });
        ui.horizontal_wrapped(|ui| {
            for (gi, g_ad) in grup_isimleri.iter().enumerate() {
                let adet = gruplar.get(g_ad).map_or(0, Vec::len);
                let etiket = format!("{g_ad} ({adet})");
                if ui.selectable_label(s.secili_grup == gi, etiket).clicked() {
                    s.secili_grup = gi;
                    if let Some(&ilk) = gruplar.get(g_ad).and_then(|v| v.first()) {
                        if !secili_grup_set.contains(&s.secili_eleman) {
                            s.secili_eleman = ilk;
                        }
                    }
                }
            }
        });
        ui.separator();
        egui::ScrollArea::vertical()
            .id_salt(("beden_eleman_listesi", &aktif_grup_adi))
            .max_height(130.0)
            .show(ui, |ui| {
                for &i in &aktif_grup_elemanlar {
                    let Some(el_ayar) = s.ayar.elemanlar.get_mut(i) else {
                        continue;
                    };
                    let aktif = s.secili_eleman == i;
                    ui.horizontal(|ui| {
                        let yazi = egui::RichText::new(&el_ayar.ad).strong().color(if aktif {
                            Color32::from_rgb(0x19, 0x76, 0xD2)
                        } else {
                            Color32::from_gray(40)
                        });
                        let resp = ui.selectable_label(aktif, yazi);
                        if aktif {
                            resp.scroll_to_me(Some(egui::Align::Center));
                        }
                        if resp.clicked() {
                            s.secili_eleman = i;
                        }
                        let mut dahil = !el_ayar.haric;
                        if ui.checkbox(&mut dahil, "Ölçekle").changed() {
                            el_ayar.haric = !dahil;
                        }
                        ui.checkbox(&mut el_ayar.yaka, "Yaka");
                    });
                }
            });
    });
    ui.add_space(4.0);
    sira_listesi(ui, s);
    ui.add_space(4.0);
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
                                ("Taban eni %", "Tüm düz boylar %")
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
                    s.mesaj =
                        "S baz bedeni kilitli. Değiştirmek için 'S kilidi'ni açın.".to_string();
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
                "S baz kilitlendi; S değerleri yine değiştirilebilir.".to_string()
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
            for (k, etiket) in ["Boy", "Alt en", "En geniş", "Üst en"]
                .into_iter()
                .enumerate()
            {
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
            s.ayar = iz.ayar.clone();
            s.asil = Some(iz.asil.clone());
        } else {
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
        .with_inner_size([1000.0, 600.0])
        .with_min_inner_size([640.0, 360.0])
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
            fare_basili = ctx.input(|i| i.pointer.any_down()) || ctx.wants_keyboard_input();
            e.geri |= ctrl_z && geri_var;
            e.ileri |= ctrl_y && ileri_var;
            egui::CentralPanel::default().show(ctx, |ui| {
                buyuk_yazi(ui);
                beden_secici(ui, s);
                ui.separator();
                let yukseklik = ui.available_height();
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(480.0);
                        egui::ScrollArea::vertical()
                            .id_salt("beden_sol")
                            .max_height(yukseklik)
                            .show(ui, |ui| {
                                ust_panel(ui, s, &asil, &mut e, (geri_var, ileri_var))
                            });
                    });
                    ui.separator();
                    ui.vertical(|ui| {
                        ui.horizontal_wrapped(|ui| {
                            if ui
                                .selectable_label(!s.tablo && !s.satir_sekme, "📐 Çizim")
                                .clicked()
                            {
                                (s.tablo, s.satir_sekme) = (false, false);
                            }
                            if ui.selectable_label(s.tablo, "📋 Değişen ölçüler").clicked() {
                                (s.tablo, s.satir_sekme) = (true, false);
                            }
                            if ui
                                .selectable_label(s.satir_sekme, "🎚 Sol / Sağ tablo")
                                .clicked()
                            {
                                (s.tablo, s.satir_sekme) = (false, true);
                            }
                            if s.tablo {
                                ui.separator();
                                ui.radio_value(&mut s.orgu_isareti, true, "Artırma + / Reglan −");
                                ui.radio_value(&mut s.orgu_isareti, false, "Sağa + / Sola −");
                            }
                        });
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
                        if s.satir_sekme {
                            satir_ayari(ui, s);
                            ui.separator();
                        }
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
        kaydet_secili: talep_secili,
        kaydet_hepsi: talep_hepsi,
    } = e;
    let (mut simdi_secili, mut simdi_hepsi) = (false, false);
    match s.bekleyen {
        Some((0, hepsi)) => {
            s.bekleyen = None;
            simdi_secili = !hepsi;
            simdi_hepsi = hepsi;
        }
        Some((n, hepsi)) => s.bekleyen = Some((n - 1, hepsi)),
        None if talep_secili || talep_hepsi => s.bekleyen = Some((2, talep_hepsi)),
        None => {}
    }
    if s.bekleyen.is_some() || simdi_secili || simdi_hepsi {
        ctx.request_repaint();
    }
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
        if simdi_secili {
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
        if simdi_hepsi {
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
        let hedef = if taze {
            liste[s.secili].0.clone()
        } else {
            olcekle(&asil, s.secili, &s.ayar)
        };
        let farkli = doc.header != hedef.header || doc.elements != hedef.elements;
        let degisti = s
            .uygulanan
            .as_ref()
            .is_none_or(|(a, b)| *a != s.ayar || *b != s.secili);
        let canli = s.grid_oto_guncelle && degisti && !geri && !ileri;
        if (uygula || canli) && farkli {
            let onceki_ayar = s
                .uygulanan
                .as_ref()
                .map_or_else(|| s.ayar.clone(), |u| u.0.clone());
            let onceki = Iz::al(doc, &onceki_ayar, &asil);
            let devam = s.oturum && !uygula && !s.izler.is_empty();
            if !devam {
                undo.push("Beden uygula", doc);
            }
            *doc = hedef;
            doc.dirty = true;
            let mut yeni_asil = asil.clone();
            if uygula {
                yeniden_bazla(&mut s.ayar, s.secili);
                yeni_asil = Arc::new(doc.clone());
                s.asil = Some(yeni_asil.clone());
            }
            let sonraki = Iz::al(doc, &s.ayar, &yeni_asil);
            match s.izler.last_mut() {
                Some(iz) if devam => iz[1] = sonraki,
                _ => s.izler.push([onceki, sonraki]),
            }
            s.oturum = fare_basili;
            s.yazilan = Some((doc.header.clone(), doc.elements.clone()));
            s.mesaj = format!("{} bedeni ana tabloya işlendi.", ADLAR[s.secili]);
            ctx.request_repaint();
        }
        if uygula || canli {
            s.uygulanan = Some((s.ayar.clone(), s.secili));
        }
    }
    if !fare_basili {
        s.oturum = false;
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
    egui::ScrollArea::both()
        .id_salt("olcu_tablosu")
        .show(ui, |ui| {
            ui.strong("Tüm bedenler (seçili eleman)");
            let mm = asil.header.input_format == InputFormat::Mm;
            egui::Grid::new("tum_bedenler")
                .striped(true)
                .show(ui, |ui| {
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
                        let (sol, sag, toplam) = grid_olculeri(d, g, s.secili_eleman, s.cm);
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
                            let taraf = if side == LineSide::Left {
                                "Sol"
                            } else {
                                "Sağ"
                            };
                            let isaret = if s.orgu_isareti {
                                orgu_isareti(side, e1)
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
                                            format!("{:.2}", a.width_mm / 10.0 * k),
                                            format!("{:.2}", b.width_mm / 10.0 * k),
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

fn orgu_isareti(side: LineSide, el: &ShapeElement) -> i32 {
    let ana = el.element_type() == ElementType::BasicShape;
    let temel = match (ana, side) {
        (true, LineSide::Left) | (false, LineSide::Right) => -1,
        _ => 1,
    };
    if !ana {
        if let Some(cl) = closing_line_index(el, side).and_then(|i| el.lines(side).get(i)) {
            if cl.stitches * temel < 0 || (cl.stitches == 0 && cl.width_mm * f64::from(temel) < 0.0)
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
            let kalem = Stroke::new(2.0, Color32::from_gray(120));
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
            painter.add(egui::Shape::line(nokta, Stroke::new(kalinlik, RENKLER[*i])));
        }
    }
    if let (true, Some(ys)) = (isaretle, yer_secili) {
        let ekrana = |x: f64, y: f64, (cx, ky): (f64, f64)| {
            merkez + vec2((x - cx) as f32, -(y - ky) as f32) * olcek
        };
        let kirmizi = Color32::from_rgb(0xD5, 0x00, 0x00);
        let mut dolu: Vec<egui::Rect> = Vec::new();
        let (yeni_doc, yeni_geo) = (&liste[s.secili].0, &liste[s.secili].1);
        let mm = asil.header.input_format == InputFormat::Mm;
        for ((d1, d2), eg) in asil
            .elements
            .iter()
            .zip(&yeni_doc.elements)
            .zip(&yeni_geo.elements)
        {
            for side in [LineSide::Left, LineSide::Right] {
                let segs = if side == LineSide::Left {
                    &eg.left_segments
                } else {
                    &eg.right_segments
                };
                let isaret = if s.orgu_isareti {
                    orgu_isareti(side, d1)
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
                    painter.line_segment([orta, uc], Stroke::new(0.8, Color32::from_gray(150)));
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
        format!(
            "{}  •  çizgiye tıkla: seç, çift tıkla: kaydet",
            ADLAR[s.secili]
        ),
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
