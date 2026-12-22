use std::path::PathBuf;

use egui::{
    pos2, vec2, Align2, Color32, CornerRadius, Frame, Margin, PointerButton, Pos2, Rect,
    ScrollArea, Sense, Stroke, StrokeKind,
};

use stoll_kalip_editoru::i18n::{is_en, tr_en};
use stoll_kalip_editoru::io::load_file;
use stoll_kalip_editoru::math::{
    auto_sync_closing_lines, evaluate_document_geometry, mm_to_rows, mm_to_stitches,
    recalc_document_for_density_change, sync_all_mirrored_elements, DocumentGeometry, Vec2,
};
use stoll_kalip_editoru::model::{ElementType, FormDocument, LineSegment};

use crate::ui::line_function_grid_label_tr;
use crate::ui::theme::{bold_font, card_bg, colors, regular_font, win32_button};

const BORDER_COL: Color32 = Color32::from_rgb(0xE2, 0xE8, 0xF0);

/// Distinct, high-contrast Light Studio palette for overlaid pattern layers.
const LAYER_PALETTE: &[Color32] = &[
    Color32::from_rgb(0x0F, 0x76, 0x6E), // 0: Teal (Primary)
    Color32::from_rgb(0x25, 0x63, 0xEB), // 1: Royal Blue
    Color32::from_rgb(0xEA, 0x58, 0x0C), // 2: Burnt Orange
    Color32::from_rgb(0x7C, 0x3A, 0xED), // 3: Violet
    Color32::from_rgb(0xDC, 0x26, 0x26), // 4: Crimson
    Color32::from_rgb(0x05, 0x96, 0x69), // 5: Emerald
    Color32::from_rgb(0xD9, 0x77, 0x06), // 6: Amber
    Color32::from_rgb(0x08, 0x91, 0xB2), // 7: Cyan
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompareAlign {
    /// Align all patterns at bottom hem (`Y = 0`, `X = 0`).
    BottomCenter,
    /// Align all patterns at top shoulder/neck (`Y = top_ref`, `X = 0`).
    TopCenter,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompareDiffMode {
    /// Compare every layer against the selected Base layer.
    VsBase,
    /// Compare each layer against the previous visible layer (S->M, M->L, L->XL grading jumps).
    VsPrevious,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompareSidebarTab {
    Summary,
    RowDiffs,
}

#[derive(Debug, Clone)]
pub struct CompareLayer {
    pub path: PathBuf,
    pub label: String,
    pub doc: FormDocument,
    pub geom: DocumentGeometry,
    pub orig_density_x: f64,
    pub orig_density_y: f64,
    pub color: Color32,
    pub visible: bool,
    pub ghost: bool,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct LayerMetrics {
    pub width_mm: f64,
    pub height_mm: f64,
    pub width_st: i32,
    pub height_rows: i32,
    pub neck_width_mm: Option<f64>,
    pub neck_depth_mm: Option<f64>,
    pub neck_width_st: Option<i32>,
    pub neck_depth_rows: Option<i32>,
}

/// Actions emitted by the Compare View back to `KalipEditorApp` (read-only: no editing!).
#[derive(Debug, Clone)]
pub enum CompareViewAction {
    AddFilesDialog,
    ExitCompare,
}

pub struct CompareState {
    pub active: bool,
    pub layers: Vec<CompareLayer>,
    pub base_index: usize,
    pub align: CompareAlign,
    pub diff_mode: CompareDiffMode,
    pub sidebar_tab: CompareSidebarTab,
    pub selected_elem_idx: usize,
    pub pinned_row: Option<(usize, usize)>, // (elem_idx, line_index)
    pub hovered_layer: Option<usize>,
    /// `None` = tüm elemanlar (`Tümü`), `Some(idx)` = yalnızca ilgili eleman.
    pub elem_filter: Option<usize>,
    pub density_overridden: bool,
    pub zoom: f32,
    pub pan: egui::Vec2,
    pub need_autofit: bool,
    next_color_idx: usize,
}

impl Default for CompareState {
    fn default() -> Self {
        Self {
            active: false,
            layers: Vec::new(),
            base_index: 0,
            align: CompareAlign::BottomCenter,
            diff_mode: CompareDiffMode::VsBase,
            sidebar_tab: CompareSidebarTab::Summary,
            selected_elem_idx: 0,
            pinned_row: None,
            hovered_layer: None,
            elem_filter: None,
            density_overridden: false,
            zoom: 1.0,
            pan: egui::Vec2::ZERO,
            need_autofit: true,
            next_color_idx: 0,
        }
    }
}

impl CompareState {
    /// Active `(density_x, density_y, density_base_mm)` shown in the top toolbar while comparing.
    pub fn active_density(&self) -> Option<(f64, f64, f64)> {
        let base = self
            .layers
            .get(self.base_index)
            .or_else(|| self.layers.first())?;
        Some((
            base.doc.header.density_x,
            base.doc.header.density_y,
            base.doc.header.density_base_mm,
        ))
    }

    /// Sort layers from smallest to largest by `(total width, total height)` and set Base to 0.
    pub fn sort_small_to_large(&mut self) {
        self.layers.sort_by(|a, b| {
            let ma = extract_layer_metrics(&a.geom);
            let mb = extract_layer_metrics(&b.geom);
            ma.width_mm
                .partial_cmp(&mb.width_mm)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| {
                    ma.height_mm
                        .partial_cmp(&mb.height_mm)
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
        });
        self.base_index = 0;
        for (i, l) in self.layers.iter_mut().enumerate() {
            l.ghost = i > 0;
        }
        self.need_autofit = true;
    }

    /// Apply a new `1 cm` density (stored as `per density_base_mm`) to ALL loaded compare layers,
    /// properly scaling each layer's own `density_base_mm` (10mm vs 100mm), and recalculate geometry.
    pub fn apply_density(&mut self, density_x: Option<f64>, density_y: Option<f64>) {
        if self.layers.is_empty() {
            return;
        }
        let ref_base = self
            .active_density()
            .map(|(_, _, b)| b)
            .unwrap_or(100.0)
            .max(1.0);
        for layer in &mut self.layers {
            let scale = layer.doc.header.density_base_mm.max(1.0) / ref_base;
            if let Some(dx) = density_x.filter(|v| v.is_finite() && *v > 0.0) {
                layer.doc.header.density_x = dx * scale;
            }
            if let Some(dy) = density_y.filter(|v| v.is_finite() && *v > 0.0) {
                layer.doc.header.density_y = dy * scale;
            }
            recalc_document_for_density_change(&mut layer.doc);
            sync_all_mirrored_elements(&mut layer.doc);
            auto_sync_closing_lines(&mut layer.doc);
            layer.geom = evaluate_document_geometry(&layer.doc);
        }
        self.density_overridden = true;
    }

    /// Restore each layer's original file density and recalculate geometry.
    pub fn reset_original_densities(&mut self) {
        for layer in &mut self.layers {
            layer.doc.header.density_x = layer.orig_density_x;
            layer.doc.header.density_y = layer.orig_density_y;
            recalc_document_for_density_change(&mut layer.doc);
            sync_all_mirrored_elements(&mut layer.doc);
            auto_sync_closing_lines(&mut layer.doc);
            layer.geom = evaluate_document_geometry(&layer.doc);
        }
        self.density_overridden = false;
    }

    /// Load and add a `.shp` / `.shv` file as a comparison layer.
    pub fn add_path(&mut self, path: PathBuf) -> Result<bool, String> {
        let p_str = path.to_string_lossy();
        if self
            .layers
            .iter()
            .any(|l| l.path.to_string_lossy().eq_ignore_ascii_case(&p_str))
        {
            return Ok(false);
        }
        let mut doc = load_file(&path).map_err(|e| e.to_string())?;
        let orig_dx = doc.header.density_x;
        let orig_dy = doc.header.density_y;
        if self.density_overridden {
            if let Some((cur_dx, cur_dy, cur_base)) = self.active_density() {
                let scale = doc.header.density_base_mm.max(1.0) / cur_base.max(1.0);
                doc.header.density_x = cur_dx * scale;
                doc.header.density_y = cur_dy * scale;
                recalc_document_for_density_change(&mut doc);
                sync_all_mirrored_elements(&mut doc);
                auto_sync_closing_lines(&mut doc);
            }
        }
        let geom = evaluate_document_geometry(&doc);
        let label = path
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| doc.header.name.clone());
        let color = LAYER_PALETTE[self.next_color_idx % LAYER_PALETTE.len()];
        self.next_color_idx += 1;
        let is_first = self.layers.is_empty();
        self.layers.push(CompareLayer {
            path,
            label,
            doc,
            geom,
            orig_density_x: orig_dx,
            orig_density_y: orig_dy,
            color,
            visible: true,
            ghost: !is_first,
        });
        if is_first {
            self.base_index = 0;
        }
        self.need_autofit = true;
        Ok(true)
    }

    /// Add an already-loaded document as a layer if not present.
    pub fn add_loaded_doc(&mut self, path: PathBuf, mut doc: FormDocument) {
        let p_str = path.to_string_lossy();
        if self
            .layers
            .iter()
            .any(|l| l.path.to_string_lossy().eq_ignore_ascii_case(&p_str))
        {
            return;
        }
        let orig_dx = doc.header.density_x;
        let orig_dy = doc.header.density_y;
        if self.density_overridden {
            if let Some((cur_dx, cur_dy, cur_base)) = self.active_density() {
                let scale = doc.header.density_base_mm.max(1.0) / cur_base.max(1.0);
                doc.header.density_x = cur_dx * scale;
                doc.header.density_y = cur_dy * scale;
                recalc_document_for_density_change(&mut doc);
                sync_all_mirrored_elements(&mut doc);
                auto_sync_closing_lines(&mut doc);
            }
        }
        let geom = evaluate_document_geometry(&doc);
        let label = path
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| {
                if doc.header.name.is_empty() {
                    tr_en("Açık Kalıp", "Open Pattern").to_string()
                } else {
                    doc.header.name.clone()
                }
            });
        let color = LAYER_PALETTE[self.next_color_idx % LAYER_PALETTE.len()];
        self.next_color_idx += 1;
        let is_first = self.layers.is_empty();
        self.layers.push(CompareLayer {
            path,
            label,
            doc,
            geom,
            orig_density_x: orig_dx,
            orig_density_y: orig_dy,
            color,
            visible: true,
            ghost: !is_first,
        });
        if is_first {
            self.base_index = 0;
        }
        self.need_autofit = true;
    }

    pub fn clear(&mut self) {
        self.layers.clear();
        self.base_index = 0;
        self.next_color_idx = 0;
        self.density_overridden = false;
        self.pinned_row = None;
        self.hovered_layer = None;
        self.selected_elem_idx = 0;
        self.need_autofit = true;
    }

    #[allow(dead_code)]
    pub fn remove_layer(&mut self, idx: usize) {
        if idx >= self.layers.len() {
            return;
        }
        let was_base = idx == self.base_index;
        self.layers.remove(idx);
        if self.layers.is_empty() {
            self.base_index = 0;
            self.density_overridden = false;
            self.pinned_row = None;
            self.elem_filter = None;
        } else {
            if self.base_index >= self.layers.len() {
                self.base_index = self.layers.len() - 1;
            } else if idx < self.base_index {
                self.base_index -= 1;
            }
            if was_base {
                self.set_base(self.base_index);
            }
        }
        self.need_autofit = true;
    }

    /// Select `idx` as the Base pattern: Base becomes solid (`ghost = false`) and
    /// all other layers automatically become dashed ghosts (`ghost = true`).
    pub fn set_base(&mut self, idx: usize) {
        if idx >= self.layers.len() {
            return;
        }
        self.base_index = idx;
        for (i, l) in self.layers.iter_mut().enumerate() {
            l.ghost = i != idx;
        }
        self.need_autofit = true;
    }

    /// Refresh an already-loaded compare layer from a live in-memory open document
    /// (preserving any temporary Compare Mode density override without touching the real doc).
    pub fn sync_from_open_doc(&mut self, path: &std::path::Path, live_doc: &FormDocument) {
        let p_str = path.to_string_lossy();
        let active_density = if self.density_overridden {
            self.active_density()
        } else {
            None
        };
        for layer in &mut self.layers {
            if layer.path.to_string_lossy().eq_ignore_ascii_case(&p_str) {
                let mut cloned = live_doc.clone();
                layer.orig_density_x = cloned.header.density_x;
                layer.orig_density_y = cloned.header.density_y;
                if let Some((dx, dy, cur_base)) = active_density {
                    let scale = cloned.header.density_base_mm.max(1.0) / cur_base.max(1.0);
                    cloned.header.density_x = dx * scale;
                    cloned.header.density_y = dy * scale;
                    recalc_document_for_density_change(&mut cloned);
                    sync_all_mirrored_elements(&mut cloned);
                    auto_sync_closing_lines(&mut cloned);
                }
                layer.geom = evaluate_document_geometry(&cloned);
                layer.doc = cloned;
            }
        }
    }

    /// Path of the currently selected Base layer (used when returning to the Editor).
    pub fn base_layer_path(&self) -> Option<&std::path::Path> {
        self.layers
            .get(self.base_index)
            .or_else(|| self.layers.first())
            .map(|l| l.path.as_path())
    }

    /// Status-bar metrics `(label, elem_count, width_st, width_cm, height_rows, height_cm)`
    /// for the currently selected Base layer (respecting active Compare density).
    pub fn base_status_summary(&self) -> Option<(String, usize, i32, f64, i32, f64)> {
        let base = self
            .layers
            .get(self.base_index)
            .or_else(|| self.layers.first())?;
        let ei = self.elem_filter.unwrap_or(0);
        let eg = base
            .geom
            .elements
            .get(ei)
            .or_else(|| base.geom.elements.first())?;
        Some((
            base.label.clone(),
            base.geom.elements.len(),
            eg.max_width_stitches,
            eg.max_width_mm / 10.0,
            eg.total_height_rows,
            eg.total_height_mm / 10.0,
        ))
    }

    pub fn ensure_valid_base(&mut self) {
        if self.layers.is_empty() {
            self.base_index = 0;
        } else if self.base_index >= self.layers.len() {
            self.set_base(0);
        }
    }
}

/// Resolve the reference layer index for `idx` under `diff_mode`.
/// - `VsBase`: returns `Some(base_index)` for non-base layers, `None` for the base layer.
/// - `VsPrevious`: returns the previous visible layer index `< idx`, or `None` for the first visible layer.
pub fn reference_layer_for(
    layers: &[CompareLayer],
    idx: usize,
    base_index: usize,
    diff_mode: CompareDiffMode,
) -> Option<usize> {
    match diff_mode {
        CompareDiffMode::VsBase => {
            if idx == base_index {
                None
            } else if base_index < layers.len() {
                Some(base_index)
            } else {
                None
            }
        }
        CompareDiffMode::VsPrevious => (0..idx).rev().find(|&j| layers[j].visible),
    }
}

/// Extract headline width, height, and optional neckline width/depth for a layer.
pub fn extract_layer_metrics(geom: &DocumentGeometry) -> LayerMetrics {
    let mut m = LayerMetrics::default();
    if let Some(el0) = geom.elements.first() {
        m.width_mm = el0.max_width_mm;
        m.height_mm = el0.total_height_mm;
        m.width_st = el0.max_width_stitches;
        m.height_rows = el0.total_height_rows;
    }
    if let Some(neck) = geom
        .elements
        .iter()
        .find(|e| e.element_type == ElementType::Neckline)
    {
        m.neck_width_mm = Some(neck.max_width_mm);
        m.neck_depth_mm = Some(neck.total_height_mm);
        m.neck_width_st = Some(neck.max_width_stitches);
        m.neck_depth_rows = Some(neck.total_height_rows);
    }
    m
}

/// Element-filter-aware vertical shift in mm under `align` relative to `ref_top_mm`.
pub fn layer_y_shift_mm_for_elem(
    geom: &DocumentGeometry,
    align: CompareAlign,
    ref_top_mm: f64,
    elem_filter: Option<usize>,
) -> f64 {
    match align {
        CompareAlign::BottomCenter => 0.0,
        CompareAlign::TopCenter => {
            let top = elem_filter
                .and_then(|ei| geom.elements.get(ei))
                .or_else(|| geom.elements.first())
                .map(|e| e.bounds.3)
                .unwrap_or(0.0);
            ref_top_mm - top
        }
    }
}

/// Return `(ElementType, ordinal_within_type)` for element `ei` in `doc`.
fn element_type_and_ordinal(doc: &FormDocument, ei: usize) -> Option<(ElementType, usize)> {
    let target_ty = doc.elements.get(ei)?.element_type();
    let ord = doc.elements[..ei]
        .iter()
        .filter(|e| e.element_type() == target_ty)
        .count();
    Some((target_ty, ord))
}

/// Find the element index in `doc` matching `(target_ty, target_ord)` so patterns with
/// different element orderings still compare Neckline-to-Neckline and Armhole-to-Armhole.
fn match_element_index(
    doc: &FormDocument,
    target_ty: ElementType,
    target_ord: usize,
) -> Option<usize> {
    let mut seen = 0usize;
    for (idx, el) in doc.elements.iter().enumerate() {
        if el.element_type() == target_ty {
            if seen == target_ord {
                return Some(idx);
            }
            seen += 1;
        }
    }
    None
}

/// Horizontal span `(x_left_mm, x_right_mm)` of element `elem_idx` at `world_y_mm`
/// (already shifted by `y_shift_mm`).
pub fn horizontal_span_at_y_mm(
    geom: &DocumentGeometry,
    elem_idx: usize,
    y_shift_mm: f64,
    world_y_mm: f64,
) -> Option<(f64, f64)> {
    let el = geom.elements.get(elem_idx)?;
    let local_y = world_y_mm - y_shift_mm;
    let mut min_x = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;

    let mut scan_poly = |poly: &[Vec2]| {
        for w in poly.windows(2) {
            let (a, b) = (w[0], w[1]);
            let y0 = a.y.min(b.y);
            let y1 = a.y.max(b.y);
            if local_y >= y0 - 1e-4 && local_y <= y1 + 1e-4 {
                let dy = b.y - a.y;
                if dy.abs() < 1e-6 {
                    min_x = min_x.min(a.x.min(b.x));
                    max_x = max_x.max(a.x.max(b.x));
                } else {
                    let t = ((local_y - a.y) / dy).clamp(0.0, 1.0);
                    let x = a.x + t * (b.x - a.x);
                    min_x = min_x.min(x);
                    max_x = max_x.max(x);
                }
            }
        }
    };

    scan_poly(&el.left_polyline);
    scan_poly(&el.right_polyline);

    if min_x.is_finite() && max_x.is_finite() && max_x >= min_x {
        Some((min_x, max_x))
    } else {
        None
    }
}

fn element_display_name(layers: &[CompareLayer], elem_idx: usize) -> String {
    for l in layers {
        if let Some(el) = l.doc.elements.get(elem_idx) {
            let custom = el.name.trim();
            if !custom.is_empty() && !custom.eq_ignore_ascii_case("Grundform") {
                return custom.to_string();
            }
            return element_title_tr(el.element_type(), elem_idx);
        }
    }
    format!("{} {}", tr_en("Eleman", "Element"), elem_idx + 1)
}

fn element_title_tr(el_type: ElementType, elem_idx: usize) -> String {
    match el_type {
        ElementType::BasicShape => tr_en("Temel Şekil", "Basic Shape").to_string(),
        ElementType::Neckline => tr_en("Yaka Kesimi", "Neckline").to_string(),
        ElementType::NecklineMarking => tr_en("Yaka İşaretleme", "Neckline Marking").to_string(),
        ElementType::Armhole => tr_en("Kol Oyuntusu", "Armhole").to_string(),
        ElementType::Hole => tr_en("Delik", "Hole").to_string(),
        ElementType::HoleMarking => tr_en("Delik İşaretleme", "Hole Marking").to_string(),
        ElementType::Opening => tr_en("Açıklık", "Opening").to_string(),
        ElementType::OpeningMarking => tr_en("Açıklık İşaretleme", "Opening Marking").to_string(),
        ElementType::Gore => tr_en("Tiktak", "Gore").to_string(),
        ElementType::Dart => tr_en("Pens", "Dart").to_string(),
        _ => format!("{} {}", tr_en("Eleman", "Element"), elem_idx + 1),
    }
}

/// Extract row `(abs_width_mm, abs_stitches, height_mm, rows, func_id)` for `(elem_idx, row_idx)`.
fn layer_row_dims(layer: &CompareLayer, elem_idx: usize, row_idx: usize) -> Option<(f64, i32, f64, i32, i32)> {
    let el = layer.doc.elements.get(elem_idx)?;
    let line: &LineSegment = el.left_lines.get(row_idx)?;
    // If mirrored, total horizontal width across both halves for BaseLine / closing rows is 2x,
    // while per-side shaping width (reglan/omuz/yaka) is magnitude on that side.
    let is_full_span = el.mirrored
        && (el.is_base_line_row(stoll_kalip_editoru::model::LineSide::Left, row_idx)
            || stoll_kalip_editoru::math::operations::closing_line_index(
                el,
                stoll_kalip_editoru::model::LineSide::Left,
            ) == Some(row_idx));
    let factor = if is_full_span { 2.0 } else { 1.0 };
    let st_factor = if is_full_span { 2 } else { 1 };
    Some((
        line.width_mm.abs() * factor,
        line.stitches.abs() * st_factor,
        line.height_mm,
        line.rows,
        line.function.to_id(),
    ))
}

fn format_delta_cm(diff_mm: f64) -> String {
    let cm = diff_mm / 10.0;
    if cm.abs() < 0.05 {
        "0.0 cm".to_string()
    } else if cm > 0.0 {
        format!("+{:.1} cm", cm)
    } else {
        format!("{:.1} cm", cm)
    }
}

fn format_delta_int(diff: i32, unit: &str) -> String {
    if diff == 0 {
        format!("0 {unit}")
    } else if diff > 0 {
        format!("+{diff} {unit}")
    } else {
        format!("{diff} {unit}")
    }
}

fn dist_point_to_segment(p: Pos2, a: Pos2, b: Pos2) -> f32 {
    let ab = b - a;
    let len_sq = ab.length_sq();
    if len_sq < 1e-4 {
        return p.distance(a);
    }
    let t = ((p - a).dot(ab) / len_sq).clamp(0.0, 1.0);
    let proj = a + ab * t;
    p.distance(proj)
}

fn paint_dashed_polyline(
    painter: &egui::Painter,
    pts: &[Pos2],
    stroke: Stroke,
    dash_len: f32,
    gap_len: f32,
) {
    if pts.len() < 2 {
        return;
    }
    let pattern = (dash_len + gap_len).max(2.0);
    let mut dist = 0.0_f32;
    for w in pts.windows(2) {
        let a = w[0];
        let b = w[1];
        let delta = b - a;
        let seg_len = delta.length();
        if seg_len < 0.5 {
            continue;
        }
        let dir = delta / seg_len;
        let mut cursor = 0.0_f32;
        while cursor < seg_len {
            let phase = (dist + cursor) % pattern;
            if phase < dash_len {
                let rem = (dash_len - phase).min(seg_len - cursor);
                let p0 = a + dir * cursor;
                let p1 = a + dir * (cursor + rem);
                painter.line_segment([p0, p1], stroke);
                cursor += rem;
            } else {
                let rem = (pattern - phase).min(seg_len - cursor);
                cursor += rem;
            }
        }
        dist += seg_len;
    }
}

/// Render the full-screen, read-only Multi-Pattern Ghost Comparison View.
pub fn show_compare_view(
    ctx: &egui::Context,
    compare: &mut CompareState,
) -> Vec<CompareViewAction> {
    compare.ensure_valid_base();
    let mut out_actions: Vec<CompareViewAction> = Vec::new();
    let mut frame_hovered_layer: Option<usize> = None;
    let mut frame_hovered_row: Option<(usize, usize)> = None;

    let ref_top_mm: f64 = compare
        .layers
        .get(compare.base_index)
        .and_then(|l| {
            compare
                .elem_filter
                .and_then(|ei| l.geom.elements.get(ei))
                .or_else(|| l.geom.elements.first())
        })
        .map(|e| e.bounds.3)
        .unwrap_or(0.0);

    // Precompute layer metrics for all layers
    let all_metrics: Vec<LayerMetrics> = compare
        .layers
        .iter()
        .map(|l| extract_layer_metrics(&l.geom))
        .collect();

    // ── Right Sidebar: Controls + Summary / Row Diffs Tabs ──────────────
    egui::SidePanel::right("compare_sidebar_panel")
        .default_width(390.0)
        .min_width(325.0)
        .max_width(520.0)
        .resizable(true)
        .frame(
            Frame::NONE
                .fill(card_bg())
                .inner_margin(Margin::same(10))
                .stroke(Stroke::new(1.0_f32, BORDER_COL)),
        )
        .show(ctx, |ui| {
            // Header row
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(tr_en("Kalıp Karşılaştırma", "Pattern Compare"))
                        .font(bold_font(13.5))
                        .color(colors::TEXT_BLACK),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if win32_button(ui, tr_en("Editöre Dön", "Exit Compare"), vec2(96.0, 24.0), true).clicked() {
                        out_actions.push(CompareViewAction::ExitCompare);
                    }
                });
            });

            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if win32_button(ui, tr_en("+ Kalıp Ekle...", "+ Add Pattern..."), vec2(110.0, 24.0), true).clicked() {
                    out_actions.push(CompareViewAction::AddFilesDialog);
                }
                if ui
                    .add_enabled(
                        compare.layers.len() >= 2,
                        egui::Button::new(
                            egui::RichText::new(tr_en("Sırala ↑", "Sort ↑")).font(regular_font(11.0)),
                        )
                        .min_size(vec2(64.0, 24.0)),
                    )
                    .on_hover_text(tr_en(
                        "Kalıpları küçükten büyüğe (En/Boy) sırala",
                        "Sort patterns smallest to largest (Width/Height)",
                    ))
                    .clicked()
                {
                    compare.sort_small_to_large();
                }
                if ui
                    .add_enabled(
                        !compare.layers.is_empty(),
                        egui::Button::new(
                            egui::RichText::new(tr_en("Temizle", "Clear")).font(regular_font(11.0)),
                        )
                        .min_size(vec2(60.0, 24.0)),
                    )
                    .clicked()
                {
                    compare.clear();
                }
                if win32_button(ui, tr_en("Sığdır", "Fit"), vec2(54.0, 24.0), true).clicked() {
                    compare.need_autofit = true;
                }
            });

            if compare.density_overridden {
                ui.add_space(6.0);
                Frame::NONE
                    .fill(Color32::from_rgb(0xEF, 0xF6, 0xFF))
                    .stroke(Stroke::new(1.0_f32, Color32::from_rgb(0xBF, 0xDB, 0xFE)))
                    .corner_radius(CornerRadius::same(4))
                    .inner_margin(Margin::symmetric(8, 4))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(tr_en(
                                    "Üst yoğunluk tüm kalıplara uygulandı",
                                    "Top density applied to all patterns",
                                ))
                                .font(regular_font(10.5))
                                .color(Color32::from_rgb(0x1D, 0x4E, 0xD8)),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui.small_button(tr_en("Orijinale Dön", "Reset")).clicked() {
                                        compare.reset_original_densities();
                                    }
                                },
                            );
                        });
                    });
            }

            ui.add_space(6.0);
            ui.separator();
            ui.add_space(6.0);

            // Alignment row
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(tr_en("Hizalama:", "Align:"))
                        .font(bold_font(11.0))
                        .color(colors::TEXT_SECONDARY),
                );
                if ui
                    .selectable_label(
                        compare.align == CompareAlign::BottomCenter,
                        egui::RichText::new(tr_en("Alt", "Bottom")).font(regular_font(11.0)),
                    )
                    .clicked()
                {
                    compare.align = CompareAlign::BottomCenter;
                    compare.need_autofit = true;
                }
                if ui
                    .selectable_label(
                        compare.align == CompareAlign::TopCenter,
                        egui::RichText::new(tr_en("Üst", "Top")).font(regular_font(11.0)),
                    )
                    .clicked()
                {
                    compare.align = CompareAlign::TopCenter;
                    compare.need_autofit = true;
                }
            });

            ui.add_space(3.0);
            // Diff Mode row (VsBase vs VsPrevious grading steps)
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(tr_en("Fark Modu:", "Diff Mode:"))
                        .font(bold_font(11.0))
                        .color(colors::TEXT_SECONDARY),
                );
                if ui
                    .selectable_label(
                        compare.diff_mode == CompareDiffMode::VsBase,
                        egui::RichText::new(tr_en("Baz'a Göre", "vs. Base")).font(regular_font(11.0)),
                    )
                    .on_hover_text(tr_en(
                        "Tüm bedenleri seçili Baz kalıba göre kıyasla",
                        "Compare all sizes against the selected Base pattern",
                    ))
                    .clicked()
                {
                    compare.diff_mode = CompareDiffMode::VsBase;
                }
                if ui
                    .selectable_label(
                        compare.diff_mode == CompareDiffMode::VsPrevious,
                        egui::RichText::new(tr_en("Önceki Bedene Göre", "vs. Previous")).font(regular_font(11.0)),
                    )
                    .on_hover_text(tr_en(
                        "Ardışık beden sıçramasını göster (S→M, M→L, L→XL)",
                        "Show consecutive grading steps (S→M, M→L, L→XL)",
                    ))
                    .clicked()
                {
                    compare.diff_mode = CompareDiffMode::VsPrevious;
                }
            });

            ui.add_space(4.0);
            // Element filter selector (`Tümü` default + individual element names)
            let max_elems_all = compare
                .layers
                .iter()
                .map(|l| l.doc.elements.len())
                .max()
                .unwrap_or(0);
            if let Some(f_ei) = compare.elem_filter {
                if f_ei >= max_elems_all {
                    compare.elem_filter = None;
                }
            }
            if max_elems_all > 1 {
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        egui::RichText::new(tr_en("Eleman:", "Element:"))
                            .font(bold_font(11.0))
                            .color(colors::TEXT_SECONDARY),
                    );
                    if ui
                        .selectable_label(
                            compare.elem_filter.is_none(),
                            egui::RichText::new(tr_en("Tümü", "All")).font(regular_font(11.0)),
                        )
                        .clicked()
                    {
                        compare.elem_filter = None;
                        compare.need_autofit = true;
                    }
                    for ei in 0..max_elems_all {
                        let name = element_display_name(&compare.layers, ei);
                        if ui
                            .selectable_label(
                                compare.elem_filter == Some(ei),
                                egui::RichText::new(name).font(regular_font(11.0)),
                            )
                            .clicked()
                        {
                            compare.elem_filter = Some(ei);
                            compare.selected_elem_idx = ei;
                            compare.need_autofit = true;
                        }
                    }
                });
            }

            ui.add_space(6.0);
            // Sidebar Tab Bar: Özet | Satır Farkları
            ui.horizontal(|ui| {
                if ui
                    .selectable_label(
                        compare.sidebar_tab == CompareSidebarTab::Summary,
                        egui::RichText::new(format!("{} ({})", tr_en("Özet", "Summary"), compare.layers.len()))
                            .font(bold_font(11.5)),
                    )
                    .clicked()
                {
                    compare.sidebar_tab = CompareSidebarTab::Summary;
                }
                ui.add_space(6.0);
                if ui
                    .selectable_label(
                        compare.sidebar_tab == CompareSidebarTab::RowDiffs,
                        egui::RichText::new(tr_en("Satır Farkları", "Row Diffs")).font(bold_font(11.5)),
                    )
                    .on_hover_text(tr_en(
                        "Omuz, kol evi, yaka gibi her satırın bedenler arası farkı",
                        "Per-row differences across sizes (shoulder, armhole, neckline, etc.)",
                    ))
                    .clicked()
                {
                    compare.sidebar_tab = CompareSidebarTab::RowDiffs;
                }
                if compare.pinned_row.is_some() {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .small_button(tr_en("Seçimi Kaldır", "Unpin"))
                            .clicked()
                        {
                            compare.pinned_row = None;
                        }
                    });
                }
            });

            ui.separator();
            ui.add_space(6.0);

            if compare.layers.is_empty() {
                ui.add_space(16.0);
                ui.label(
                    egui::RichText::new(tr_en(
                        "Karşılaştırmak için birden fazla .shp / .shv dosyasını bu pencereye sürükleyip bırakın veya '+ Kalıp Ekle...' butonunu kullanın.",
                        "Drag and drop multiple .shp / .shv files here or click '+ Add Pattern...' to compare.",
                    ))
                    .font(regular_font(11.5))
                    .color(colors::TEXT_SECONDARY),
                );
            } else if compare.sidebar_tab == CompareSidebarTab::Summary {
                // ── TAB 1: SUMMARY LAYER CARDS ──────────────────────────────
                let mut new_base: Option<usize> = None;
                let drag_id = ui.make_persistent_id("cmp_card_drag_src");
                let mut drag_src: Option<usize> = ui.ctx().data_mut(|d| d.get_temp(drag_id));
                let mut drag_drop_target: Option<usize> = None;
                let mut drop_commit: Option<(usize, usize)> = None;

                // Snapshot reference indices before mutable loop
                let ref_indices: Vec<Option<usize>> = (0..compare.layers.len())
                    .map(|idx| {
                        reference_layer_for(
                            &compare.layers,
                            idx,
                            compare.base_index,
                            compare.diff_mode,
                        )
                    })
                    .collect();

                ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        for (idx, layer) in compare.layers.iter_mut().enumerate() {
                            let is_base = idx == compare.base_index;
                            let metrics = all_metrics[idx];
                            let ref_metrics = ref_indices[idx].map(|ri| all_metrics[ri]);

                            let card_bg = if is_base {
                                Color32::from_rgb(0xF0, 0xFD, 0xFA)
                            } else {
                                Color32::from_rgb(0xFA, 0xFB, 0xFC)
                            };
                            let border_col = if is_base { layer.color } else { BORDER_COL };
                            let mut inner_control_clicked = false;

                            let card_resp = Frame::NONE
                                .fill(card_bg)
                                .stroke(Stroke::new(
                                    if is_base { 1.5_f32 } else { 1.0_f32 },
                                    border_col,
                                ))
                                .corner_radius(CornerRadius::ZERO)
                                .inner_margin(Margin::symmetric(8, 7))
                                .show(ui, |ui| {
                                    let hdr_resp = ui
                                        .horizontal(|ui| {
                                            ui.label(
                                                egui::RichText::new("⋮⋮")
                                                    .font(bold_font(11.0))
                                                    .color(colors::TEXT_DISABLED),
                                            );
                                            let (swatch_r, _) = ui.allocate_exact_size(
                                                vec2(12.0, 12.0),
                                                Sense::hover(),
                                            );
                                            ui.painter().rect_filled(
                                                swatch_r,
                                                CornerRadius::same(3),
                                                layer.color,
                                            );
                                            ui.add(
                                                egui::Label::new(
                                                    egui::RichText::new(&layer.label)
                                                        .font(bold_font(11.5))
                                                        .color(colors::TEXT_BLACK),
                                                )
                                                .truncate(),
                                            );
                                            if is_base {
                                                ui.label(
                                                    egui::RichText::new(tr_en("BAZ", "BASE"))
                                                        .font(bold_font(9.5))
                                                        .color(layer.color),
                                                );
                                            }
                                            ui.allocate_space(vec2(ui.available_width().max(0.0), 14.0));
                                        })
                                        .response
                                        .interact(Sense::click_and_drag());
                                    if hdr_resp.hovered() {
                                        ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
                                    }
                                    if hdr_resp.drag_started() {
                                        drag_src = Some(idx);
                                        ui.ctx().data_mut(|d| d.insert_temp(drag_id, idx));
                                    }
                                    if hdr_resp.dragged() {
                                        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                                    }
                                    if hdr_resp.clicked() {
                                        new_base = Some(idx);
                                    }

                                    ui.add_space(3.0);
                                    ui.horizontal(|ui| {
                                        if ui
                                            .checkbox(
                                                &mut layer.visible,
                                                egui::RichText::new(tr_en("Göster", "Show"))
                                                    .font(regular_font(10.5)),
                                            )
                                            .clicked()
                                        {
                                            inner_control_clicked = true;
                                        }
                                        if ui
                                            .radio(
                                                is_base,
                                                egui::RichText::new(tr_en("Baz", "Base")).font(regular_font(10.5)),
                                            )
                                            .clicked()
                                        {
                                            new_base = Some(idx);
                                            inner_control_clicked = true;
                                        }
                                        if ui
                                            .checkbox(
                                                &mut layer.ghost,
                                                egui::RichText::new(tr_en("Hayalet", "Ghost"))
                                                    .font(regular_font(10.5)),
                                            )
                                            .clicked()
                                        {
                                            inner_control_clicked = true;
                                        }
                                    });

                                    ui.add_space(5.0);
                                    egui::Grid::new(("cmp_metrics_grid", idx))
                                        .num_columns(3)
                                        .spacing([8.0, 3.0])
                                        .show(ui, |ui| {
                                            // EN row
                                            ui.label(
                                                egui::RichText::new(tr_en("En:", "Width:"))
                                                    .font(bold_font(10.5))
                                                    .color(colors::TEXT_SECONDARY),
                                            );
                                            ui.label(
                                                egui::RichText::new(format!(
                                                    "{:.1} cm ({} {})",
                                                    metrics.width_mm / 10.0,
                                                    metrics.width_st,
                                                    tr_en("iğne", "st"),
                                                ))
                                                .font(regular_font(10.5))
                                                .color(colors::TEXT_BLACK),
                                            );
                                            if let Some(rm) = ref_metrics {
                                                ui.label(
                                                    egui::RichText::new(format!(
                                                        "{} / {}",
                                                        format_delta_cm(
                                                            metrics.width_mm - rm.width_mm
                                                        ),
                                                        format_delta_int(
                                                            metrics.width_st - rm.width_st,
                                                            tr_en("iğne", "st")
                                                        )
                                                    ))
                                                    .font(bold_font(10.5))
                                                    .color(layer.color),
                                                );
                                            } else {
                                                ui.label(
                                                    egui::RichText::new(tr_en("Referans", "Base"))
                                                        .font(regular_font(10.0))
                                                        .color(colors::TEXT_SECONDARY),
                                                );
                                            }
                                            ui.end_row();

                                            // BOY row
                                            ui.label(
                                                egui::RichText::new(tr_en("Boy:", "Height:"))
                                                    .font(bold_font(10.5))
                                                    .color(colors::TEXT_SECONDARY),
                                            );
                                            ui.label(
                                                egui::RichText::new(format!(
                                                    "{:.1} cm ({} {})",
                                                    metrics.height_mm / 10.0,
                                                    metrics.height_rows,
                                                    tr_en("may", "rows"),
                                                ))
                                                .font(regular_font(10.5))
                                                .color(colors::TEXT_BLACK),
                                            );
                                            if let Some(rm) = ref_metrics {
                                                ui.label(
                                                    egui::RichText::new(format!(
                                                        "{} / {}",
                                                        format_delta_cm(
                                                            metrics.height_mm - rm.height_mm
                                                        ),
                                                        format_delta_int(
                                                            metrics.height_rows - rm.height_rows,
                                                            tr_en("may", "rows")
                                                        )
                                                    ))
                                                    .font(bold_font(10.5))
                                                    .color(layer.color),
                                                );
                                            } else {
                                                ui.label(
                                                    egui::RichText::new(tr_en("Referans", "Base"))
                                                        .font(regular_font(10.0))
                                                        .color(colors::TEXT_SECONDARY),
                                                );
                                            }
                                            ui.end_row();

                                            // Optional YAKA row
                                            if let (Some(nw_mm), Some(nd_mm)) =
                                                (metrics.neck_width_mm, metrics.neck_depth_mm)
                                            {
                                                ui.label(
                                                    egui::RichText::new(tr_en("Yaka:", "Neck:"))
                                                        .font(bold_font(10.5))
                                                        .color(colors::TEXT_SECONDARY),
                                                );
                                                ui.label(
                                                    egui::RichText::new(format!(
                                                        "{:.1}×{:.1} cm ({}×{})",
                                                        nw_mm / 10.0,
                                                        nd_mm / 10.0,
                                                        metrics.neck_width_st.unwrap_or(0),
                                                        metrics.neck_depth_rows.unwrap_or(0),
                                                    ))
                                                    .font(regular_font(10.0))
                                                    .color(colors::TEXT_BLACK),
                                                );
                                                if let Some(rm) = ref_metrics {
                                                    if let (Some(rnw), Some(rnd)) =
                                                        (rm.neck_width_mm, rm.neck_depth_mm)
                                                    {
                                                        ui.label(
                                                            egui::RichText::new(format!(
                                                                "{} / {}",
                                                                format_delta_cm(nw_mm - rnw),
                                                                format_delta_cm(nd_mm - rnd),
                                                            ))
                                                            .font(bold_font(10.0))
                                                            .color(layer.color),
                                                        );
                                                    }
                                                }
                                                ui.end_row();
                                            }
                                        });
                                })
                                .response;

                            if card_resp.hovered() {
                                frame_hovered_layer = Some(idx);
                            }
                            if let Some(src) = drag_src {
                                if let Some(p) = ui.input(|i| i.pointer.hover_pos()) {
                                    if card_resp.rect.contains(p) {
                                        let insert_at = if p.y < card_resp.rect.center().y {
                                            idx
                                        } else {
                                            idx + 1
                                        };
                                        drag_drop_target = Some(insert_at);
                                        let line_y = if p.y < card_resp.rect.center().y {
                                            card_resp.rect.top()
                                        } else {
                                            card_resp.rect.bottom()
                                        };
                                        ui.painter().line_segment(
                                            [
                                                egui::pos2(card_resp.rect.left(), line_y),
                                                egui::pos2(card_resp.rect.right(), line_y),
                                            ],
                                            Stroke::new(2.0_f32, colors::WIN_BLUE),
                                        );
                                    }
                                }
                                if ui.input(|i| i.pointer.any_released()) {
                                    if let Some(dst) = drag_drop_target {
                                        drop_commit = Some((src, dst));
                                    }
                                }
                            }
                            let _ = inner_control_clicked;
                        }
                    });

                if ui.input(|i| i.pointer.any_released()) {
                    ui.ctx().data_mut(|d| d.remove::<usize>(drag_id));
                }
                if let Some((src, dst)) = drop_commit {
                    if src < compare.layers.len() {
                        let target = dst.min(compare.layers.len());
                        if target != src && target != src + 1 {
                            let item = compare.layers.remove(src);
                            let ins = if target > src { target - 1 } else { target };
                            compare.layers.insert(ins, item);
                            if compare.base_index == src {
                                compare.base_index = ins;
                            } else if src < compare.base_index && ins >= compare.base_index {
                                compare.base_index -= 1;
                            } else if src > compare.base_index && ins <= compare.base_index {
                                compare.base_index += 1;
                            }
                        }
                    }
                }
                if let Some(nb) = new_base {
                    compare.set_base(nb);
                }
            } else {
                // ── TAB 2: PER-ROW DIFFS (Omuz, Kol Evi, Yaka, Ense...) ─────
                let max_elems = compare
                    .layers
                    .iter()
                    .map(|l| l.doc.elements.len())
                    .max()
                    .unwrap_or(0);
                if max_elems > 0 && compare.selected_elem_idx >= max_elems {
                    compare.selected_elem_idx = 0;
                }

                // Element selector pills
                if max_elems > 1 {
                    ui.horizontal_wrapped(|ui| {
                        for ei in 0..max_elems {
                            let el_type = compare
                                .layers
                                .iter()
                                .find_map(|l| l.doc.elements.get(ei).map(|e| e.element_type()))
                                .unwrap_or(ElementType::BasicShape);
                            let title = element_title_tr(el_type, ei);
                            if ui
                                .selectable_label(
                                    compare.selected_elem_idx == ei,
                                    egui::RichText::new(title).font(regular_font(11.0)),
                                )
                                .clicked()
                            {
                                compare.selected_elem_idx = ei;
                            }
                        }
                    });
                    ui.add_space(4.0);
                }

                let ei = compare.selected_elem_idx;
                let base_elem_key = compare
                    .layers
                    .get(compare.base_index)
                    .or_else(|| compare.layers.first())
                    .and_then(|l| element_type_and_ordinal(&l.doc, ei));
                let resolve_ei = |layer: &CompareLayer| -> usize {
                    base_elem_key
                        .and_then(|(ty, ord)| match_element_index(&layer.doc, ty, ord))
                        .unwrap_or(ei)
                };
                let max_rows = compare
                    .layers
                    .iter()
                    .filter(|l| l.visible)
                    .filter_map(|l| l.doc.elements.get(resolve_ei(l)).map(|e| e.left_lines.len()))
                    .max()
                    .unwrap_or(0);

                if max_rows == 0 {
                    ui.label(
                        egui::RichText::new(tr_en(
                            "Bu elemanda karşılaştırılacak satır yok.",
                            "No rows to compare in this element.",
                        ))
                        .font(regular_font(11.0))
                        .color(colors::TEXT_SECONDARY),
                    );
                } else {
                    ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            for ri in 0..max_rows {
                                // Check if any visible layer differs from its reference on this row
                                let mut has_any_diff = false;
                                let mut func_label = String::new();
                                for (li, layer) in compare.layers.iter().enumerate() {
                                    if !layer.visible {
                                        continue;
                                    }
                                    if let Some((w_mm, w_st, h_mm, h_r, fid)) =
                                        layer_row_dims(layer, resolve_ei(layer), ri)
                                    {
                                        if func_label.is_empty() && fid != 0 {
                                            func_label =
                                                line_function_grid_label_tr(fid).to_string();
                                        }
                                        if let Some(ref_i) = reference_layer_for(
                                            &compare.layers,
                                            li,
                                            compare.base_index,
                                            compare.diff_mode,
                                        ) {
                                            let ref_layer = &compare.layers[ref_i];
                                            if let Some((rw_mm, rw_st, rh_mm, rh_r, _)) =
                                                layer_row_dims(ref_layer, resolve_ei(ref_layer), ri)
                                            {
                                                if (w_mm - rw_mm).abs() > 0.4
                                                    || w_st != rw_st
                                                    || (h_mm - rh_mm).abs() > 0.4
                                                    || h_r != rh_r
                                                {
                                                    has_any_diff = true;
                                                }
                                            } else {
                                                has_any_diff = true;
                                            }
                                        }
                                    }
                                }

                                let is_pinned = compare.pinned_row == Some((ei, ri));
                                let bg = if is_pinned {
                                    Color32::from_rgb(0xEF, 0xF6, 0xFF)
                                } else if has_any_diff {
                                    Color32::from_rgb(0xFF, 0xFB, 0xEB)
                                } else {
                                    Color32::from_rgb(0xFA, 0xFB, 0xFC)
                                };
                                let border = if is_pinned {
                                    Color32::from_rgb(0x25, 0x63, 0xEB)
                                } else if has_any_diff {
                                    Color32::from_rgb(0xFB, 0xBF, 0x24)
                                } else {
                                    BORDER_COL
                                };

                                let row_resp = Frame::NONE
                                    .fill(bg)
                                    .stroke(Stroke::new(
                                        if is_pinned { 1.5_f32 } else { 1.0_f32 },
                                        border,
                                    ))
                                    .corner_radius(CornerRadius::same(5))
                                    .inner_margin(Margin::symmetric(8, 5))
                                    .show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            let hdr = if func_label.is_empty() {
                                                format!("{} {}", tr_en("Satır", "Row"), ri + 1)
                                            } else {
                                                format!(
                                                    "{} {}  •  {}",
                                                    tr_en("Satır", "Row"),
                                                    ri + 1,
                                                    func_label
                                                )
                                            };
                                            ui.label(
                                                egui::RichText::new(hdr)
                                                    .font(bold_font(11.0))
                                                    .color(colors::TEXT_BLACK),
                                            );
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    if !has_any_diff {
                                                        ui.label(
                                                            egui::RichText::new(tr_en("Fark yok", "No diff"))
                                                                .font(regular_font(9.5))
                                                                .color(colors::TEXT_SECONDARY),
                                                        );
                                                    } else {
                                                        ui.label(
                                                            egui::RichText::new(tr_en("Farklı", "Differs"))
                                                                .font(bold_font(9.5))
                                                                .color(Color32::from_rgb(
                                                                    0xB4, 0x53, 0x09,
                                                                )),
                                                        );
                                                    }
                                                },
                                            );
                                        });

                                        ui.add_space(2.0);
                                        for (li, layer) in compare.layers.iter().enumerate() {
                                            if !layer.visible {
                                                continue;
                                            }
                                            let Some((w_mm, w_st, h_mm, h_r, _)) =
                                                layer_row_dims(layer, resolve_ei(layer), ri)
                                            else {
                                                continue;
                                            };
                                            let ref_dims = reference_layer_for(
                                                &compare.layers,
                                                li,
                                                compare.base_index,
                                                compare.diff_mode,
                                            )
                                            .and_then(|ri_l| {
                                                let rl = &compare.layers[ri_l];
                                                layer_row_dims(rl, resolve_ei(rl), ri)
                                            });

                                            ui.horizontal(|ui| {
                                                let (dot_r, _) = ui.allocate_exact_size(
                                                    vec2(8.0, 8.0),
                                                    Sense::hover(),
                                                );
                                                ui.painter().circle_filled(
                                                    dot_r.center(),
                                                    3.5,
                                                    layer.color,
                                                );
                                                let base_txt = if is_en() {
                                                    format!(
                                                        "{}: W {:.1} cm ({} st) | H {:.1} cm ({} r)",
                                                        layer.label,
                                                        w_mm / 10.0,
                                                        w_st,
                                                        h_mm / 10.0,
                                                        h_r,
                                                    )
                                                } else {
                                                    format!(
                                                        "{}: En {:.1} cm ({} i) | Boy {:.1} cm ({} m)",
                                                        layer.label,
                                                        w_mm / 10.0,
                                                        w_st,
                                                        h_mm / 10.0,
                                                        h_r,
                                                    )
                                                };
                                                ui.label(
                                                    egui::RichText::new(base_txt)
                                                        .font(regular_font(10.0))
                                                        .color(colors::TEXT_BLACK),
                                                );
                                            });
                                            if let Some((rw_mm, rw_st, rh_mm, rh_r, _)) = ref_dims {
                                                let dw_st = w_st - rw_st;
                                                let dh_r = h_r - rh_r;
                                                let dw_mm = w_mm - rw_mm;
                                                let dh_mm = h_mm - rh_mm;
                                                if dw_st != 0
                                                    || dh_r != 0
                                                    || dw_mm.abs() > 0.4
                                                    || dh_mm.abs() > 0.4
                                                {
                                                    ui.label(
                                                        egui::RichText::new(if is_en() {
                                                            format!(
                                                                "   Δ W: {} ({})   |   Δ H: {} ({})",
                                                                format_delta_cm(dw_mm),
                                                                format_delta_int(dw_st, "st"),
                                                                format_delta_cm(dh_mm),
                                                                format_delta_int(dh_r, "rows"),
                                                            )
                                                        } else {
                                                            format!(
                                                                "   Δ En: {} ({})   |   Δ Boy: {} ({})",
                                                                format_delta_cm(dw_mm),
                                                                format_delta_int(dw_st, "iğne"),
                                                                format_delta_cm(dh_mm),
                                                                format_delta_int(dh_r, "may"),
                                                            )
                                                        })
                                                        .font(bold_font(10.0))
                                                        .color(layer.color),
                                                    );
                                                }
                                            }
                                        }
                                    })
                                    .response;

                                if row_resp.hovered() {
                                    frame_hovered_row = Some((ei, ri));
                                }
                                if row_resp.interact(Sense::click()).clicked() {
                                    compare.pinned_row = if is_pinned { None } else { Some((ei, ri)) };
                                }
                                ui.add_space(5.0);
                            }
                        });
                }
            }
        });

    compare.hovered_layer = frame_hovered_layer;

    // ── Central Panel: Full-Screen Ghost Overlay CAD Canvas ─────────────
    egui::CentralPanel::default()
        .frame(Frame::NONE.fill(Color32::from_rgb(0xEE, 0xF2, 0xF7)))
        .show(ctx, |ui| {
            let rect = ui.available_rect_before_wrap();
            let resp = ui.allocate_rect(rect, Sense::click_and_drag());
            let painter = ui.painter_at(rect);

            // Compute combined bounding box of all visible layers (after alignment shift)
            let mut min_x = f64::INFINITY;
            let mut max_x = f64::NEG_INFINITY;
            let mut min_y = f64::INFINITY;
            let mut max_y = f64::NEG_INFINITY;

            for layer in &compare.layers {
                if !layer.visible {
                    continue;
                }
                let y_shift = layer_y_shift_mm_for_elem(&layer.geom, compare.align, ref_top_mm, compare.elem_filter);
                for (ei, eg) in layer.geom.elements.iter().enumerate() {
                    if eg.hidden || compare.elem_filter.is_some_and(|f| f != ei) {
                        continue;
                    }
                    for p in eg.left_polyline.iter().chain(eg.right_polyline.iter()) {
                        min_x = min_x.min(p.x);
                        max_x = max_x.max(p.x);
                        min_y = min_y.min(p.y + y_shift);
                        max_y = max_y.max(p.y + y_shift);
                    }
                }
            }

            if !min_x.is_finite() {
                min_x = -250.0;
                max_x = 250.0;
                min_y = 0.0;
                max_y = 600.0;
            }

            let world_w = (max_x - min_x).max(50.0);
            let world_h = (max_y - min_y).max(50.0);
            let cx = (min_x + max_x) * 0.5;
            let cy = (min_y + max_y) * 0.5;

            if compare.need_autofit && rect.width() > 40.0 && rect.height() > 40.0 {
                compare.zoom = 1.0;
                compare.pan = egui::Vec2::ZERO;
                compare.need_autofit = false;
            }

            // Zoom & Pan interaction
            if resp.hovered() {
                let scroll_y = ui.input(|i| i.smooth_scroll_delta.y);
                if scroll_y.abs() > 0.1 {
                    let factor = (1.0 + scroll_y * 0.0018).clamp(0.75, 1.35);
                    compare.zoom = (compare.zoom * factor).clamp(0.2, 12.0);
                }
            }
            if resp.dragged_by(PointerButton::Primary)
                || resp.dragged_by(PointerButton::Middle)
                || resp.dragged_by(PointerButton::Secondary)
            {
                compare.pan += resp.drag_delta();
            }

            let pad = 52.0_f32;
            let usable_w = (rect.width() - pad * 2.0).max(40.0);
            let usable_h = (rect.height() - pad * 2.0).max(40.0);
            let base_scale = ((usable_w as f64 / world_w).min(usable_h as f64 / world_h)) as f32;
            let scale = (base_scale * compare.zoom).max(0.05);

            let center_screen = rect.center() + compare.pan;
            let world_to_screen = |wx: f64, wy: f64| -> Pos2 {
                pos2(
                    center_screen.x + ((wx - cx) as f32) * scale,
                    center_screen.y - ((wy - cy) as f32) * scale,
                )
            };
            let screen_to_world_y = |sy: f32| -> f64 {
                cy + ((center_screen.y - sy) / scale) as f64
            };

            // Dynamic light grid (scales up cleanly on zoom-out so at most ~60 lines draw per axis)
            let vis_min_x = cx - ((center_screen.x - rect.left()) / scale) as f64;
            let vis_max_x = cx + ((rect.right() - center_screen.x) / scale) as f64;
            let vis_min_y = cy - ((rect.bottom() - center_screen.y) / scale) as f64;
            let vis_max_y = cy + ((center_screen.y - rect.top()) / scale) as f64;
            let max_span = (vis_max_x - vis_min_x)
                .abs()
                .max((vis_max_y - vis_min_y).abs());
            let mut grid_step_mm = 50.0_f64;
            while max_span.is_finite() && (max_span / grid_step_mm) > 80.0 && grid_step_mm < 10_000.0
            {
                grid_step_mm *= 2.0;
            }

            let gx0 = (vis_min_x / grid_step_mm).floor().clamp(-1000.0, 1000.0) as i32;
            let gx1 = (vis_max_x / grid_step_mm).ceil().clamp(-1000.0, 1000.0) as i32;
            for gx in gx0..=gx1 {
                let wx = gx as f64 * grid_step_mm;
                let sx = world_to_screen(wx, 0.0).x;
                let col = if gx == 0 {
                    Color32::from_rgb(0x38, 0xBD, 0xF8) // Centerline X=0
                } else if gx % 2 == 0 {
                    BORDER_COL
                } else {
                    Color32::from_rgb(0xE3, 0xE8, 0xF0)
                };
                painter.line_segment(
                    [pos2(sx, rect.top()), pos2(sx, rect.bottom())],
                    Stroke::new(if gx == 0 { 1.2_f32 } else { 1.0_f32 }, col),
                );
            }

            let gy0 = (vis_min_y / grid_step_mm).floor().clamp(-1000.0, 1000.0) as i32;
            let gy1 = (vis_max_y / grid_step_mm).ceil().clamp(-1000.0, 1000.0) as i32;
            for gy in gy0..=gy1 {
                let wy = gy as f64 * grid_step_mm;
                let sy = world_to_screen(0.0, wy).y;
                let col = if gy == 0 {
                    Color32::from_rgb(0x94, 0xA3, 0xB8)
                } else if gy % 2 == 0 {
                    BORDER_COL
                } else {
                    Color32::from_rgb(0xE3, 0xE8, 0xF0)
                };
                painter.line_segment(
                    [pos2(rect.left(), sy), pos2(rect.right(), sy)],
                    Stroke::new(1.0_f32, col),
                );
                if gy % 2 == 0 {
                    painter.text(
                        pos2(rect.left() + 8.0, sy - 2.0),
                        Align2::LEFT_BOTTOM,
                        format!("{:.0} cm", wy / 10.0),
                        regular_font(9.5),
                        Color32::from_rgb(0x64, 0x74, 0x8B),
                    );
                }
            }

            // Detect nearest hovered segment `(elem_idx, line_index, type_ord)` on canvas
            let base_doc_ref = compare
                .layers
                .get(compare.base_index)
                .or_else(|| compare.layers.first())
                .map(|l| &l.doc);
            let mut canvas_hovered_row: Option<(usize, usize, Option<(ElementType, usize)>)> = None;
            if let Some(hover_pos) = resp.hover_pos() {
                let mut best_dist = 10.0_f32;
                for layer in &compare.layers {
                    if !layer.visible {
                        continue;
                    }
                    let y_shift = layer_y_shift_mm_for_elem(&layer.geom, compare.align, ref_top_mm, compare.elem_filter);
                    for (ei, eg) in layer.geom.elements.iter().enumerate() {
                        if eg.hidden || compare.elem_filter.is_some_and(|f| f != ei) {
                            continue;
                        }
                        let key = element_type_and_ordinal(&layer.doc, ei);
                        for seg in eg.left_segments.iter().chain(eg.right_segments.iter()) {
                            for w in seg.polyline_mm.windows(2) {
                                let pa = world_to_screen(w[0].x, w[0].y + y_shift);
                                let pb = world_to_screen(w[1].x, w[1].y + y_shift);
                                let d = dist_point_to_segment(hover_pos, pa, pb);
                                if d < best_dist {
                                    best_dist = d;
                                    let mapped_ei = key
                                        .and_then(|(ty, ord)| {
                                            base_doc_ref.and_then(|bd| match_element_index(bd, ty, ord))
                                        })
                                        .unwrap_or(ei);
                                    canvas_hovered_row = Some((mapped_ei, seg.line_index, key));
                                }
                            }
                        }
                    }
                }
            }

            let (active_row_focus, active_focus_key): (Option<(usize, usize)>, Option<(ElementType, usize)>) =
                if let Some((ei, ri)) = frame_hovered_row {
                    (Some((ei, ri)), base_doc_ref.and_then(|bd| element_type_and_ordinal(bd, ei)))
                } else if let Some((ei, ri, k)) = canvas_hovered_row {
                    (Some((ei, ri)), k.or_else(|| base_doc_ref.and_then(|bd| element_type_and_ordinal(bd, ei))))
                } else if let Some((ei, ri)) = compare.pinned_row {
                    (Some((ei, ri)), base_doc_ref.and_then(|bd| element_type_and_ordinal(bd, ei)))
                } else {
                    (None, None)
                };

            // Draw layers (ghosts first, solid next, base/hovered on top)
            let mut draw_order: Vec<usize> = (0..compare.layers.len()).collect();
            draw_order.sort_by_key(|&i| {
                let l = &compare.layers[i];
                if compare.hovered_layer == Some(i) {
                    3u8
                } else if i == compare.base_index {
                    2u8
                } else if !l.ghost {
                    1u8
                } else {
                    0u8
                }
            });

            for idx in draw_order {
                let layer = &compare.layers[idx];
                if !layer.visible {
                    continue;
                }
                let is_base = idx == compare.base_index;
                let is_hover_focus = compare.hovered_layer == Some(idx);
                let dimmed = compare.hovered_layer.is_some() && !is_hover_focus;
                let y_shift = layer_y_shift_mm_for_elem(&layer.geom, compare.align, ref_top_mm, compare.elem_filter);

                let alpha = if dimmed {
                    75u8
                } else if layer.ghost && !is_hover_focus {
                    190u8
                } else {
                    255u8
                };
                let stroke_col = Color32::from_rgba_unmultiplied(
                    layer.color.r(),
                    layer.color.g(),
                    layer.color.b(),
                    alpha,
                );
                let stroke_w = if is_hover_focus {
                    3.4_f32
                } else if is_base {
                    2.6_f32
                } else if layer.ghost {
                    1.8_f32
                } else {
                    2.2_f32
                };

                for (ei, eg) in layer.geom.elements.iter().enumerate() {
                    if eg.hidden || compare.elem_filter.is_some_and(|f| f != ei) {
                        continue;
                    }
                    let elem_w = if ei == 0 {
                        stroke_w
                    } else {
                        (stroke_w - 0.5).max(1.2)
                    };
                    let stroke = Stroke::new(elem_w, stroke_col);

                    for poly in [&eg.left_polyline, &eg.right_polyline] {
                        if poly.len() < 2 {
                            continue;
                        }
                        let screen_pts: Vec<Pos2> = poly
                            .iter()
                            .map(|p| world_to_screen(p.x, p.y + y_shift))
                            .collect();
                        if layer.ghost && !is_hover_focus {
                            paint_dashed_polyline(&painter, &screen_pts, stroke, 7.0, 4.5);
                        } else {
                            painter.add(egui::Shape::line(screen_pts, stroke));
                        }
                    }

                    // Highlight focused/hovered row segment across ALL visible layers!
                    if let Some((focus_ei, focus_ri)) = active_row_focus {
                        let target_ei = active_focus_key
                            .and_then(|(ty, ord)| match_element_index(&layer.doc, ty, ord))
                            .unwrap_or(focus_ei);
                        if target_ei == ei {
                            let hi_stroke = Stroke::new(3.8_f32, layer.color);
                            for seg in eg.left_segments.iter().chain(eg.right_segments.iter()) {
                                if seg.line_index == focus_ri && seg.polyline_mm.len() >= 2 {
                                    let pts: Vec<Pos2> = seg
                                        .polyline_mm
                                        .iter()
                                        .map(|p| world_to_screen(p.x, p.y + y_shift))
                                        .collect();
                                    painter.add(egui::Shape::line(pts, hi_stroke));
                                }
                            }
                        }
                    }
                }
            }

            // ── Top-Left Floating HUDs: Live Crosshair Width + Hovered Row Diff Card ──
            // Scale HUD boxes & text smoothly as the user zooms in (1.0x -> up to 1.55x)
            // so measurements remain effortless to read even on dense zoomed-in contours.
            let hud_scale = (1.0 + (compare.zoom - 1.0).max(0.0) * 0.25).clamp(1.0, 1.55);
            let mut hud_y_cursor = rect.top() + 14.0;
            let hud_w = (420.0 * hud_scale).min((rect.width() - 28.0).max(260.0));
            let hud_pad_x = (10.0 * hud_scale).round();
            let hud_pad_y = (8.0 * hud_scale).round();
            let hud_header_h = (29.0 * hud_scale).round();
            let hud_dot_x = (14.0 * hud_scale).round();
            let hud_dot_r = 4.0 * hud_scale;
            let hud_text_x = (25.0 * hud_scale).round();

            if let Some(hover_pos) = resp.hover_pos() {
                if !compare.layers.is_empty() {
                    let wy = screen_to_world_y(hover_pos.y);
                    painter.line_segment(
                        [
                            pos2(rect.left(), hover_pos.y),
                            pos2(rect.right(), hover_pos.y),
                        ],
                        Stroke::new(
                            1.0_f32,
                            Color32::from_rgba_unmultiplied(0x0F, 0x17, 0x2A, 90),
                        ),
                    );

                    // (idx, w_mm, w_stitches)
                    let mut spans: Vec<(usize, f64, i32)> = Vec::new();
                    for (idx, layer) in compare.layers.iter().enumerate() {
                        if !layer.visible {
                            continue;
                        }
                        let y_shift = layer_y_shift_mm_for_elem(&layer.geom, compare.align, ref_top_mm, compare.elem_filter);
                        let span_key = compare
                            .elem_filter
                            .and_then(|f_ei| base_doc_ref.and_then(|bd| element_type_and_ordinal(bd, f_ei)));
                        let span_ei = span_key
                            .and_then(|(ty, ord)| match_element_index(&layer.doc, ty, ord))
                            .unwrap_or_else(|| compare.elem_filter.unwrap_or(0));
                        if let Some((xl, xr)) =
                            horizontal_span_at_y_mm(&layer.geom, span_ei, y_shift, wy)
                        {
                            let pl = world_to_screen(xl, wy);
                            let pr = world_to_screen(xr, wy);
                            painter.circle_filled(pl, 3.5, layer.color);
                            painter.circle_filled(pr, 3.5, layer.color);
                            let w_mm = xr - xl;
                            let w_st = mm_to_stitches(w_mm, &layer.doc.header).abs();
                            spans.push((idx, w_mm, w_st));
                        }
                    }

                    if !spans.is_empty() {
                        let base_hdr = compare
                            .layers
                            .get(compare.base_index)
                            .map(|l| &l.doc.header);
                        let wy_rows = base_hdr.map(|h| mm_to_rows(wy, h)).unwrap_or(0);

                        let line_h = (20.0 * hud_scale).round();
                        let hud_h = hud_header_h + (spans.len() as f32) * line_h + hud_pad_y;
                        let hud_rect = Rect::from_min_size(
                            pos2(rect.left() + 14.0, hud_y_cursor),
                            vec2(hud_w, hud_h),
                        );

                        painter.rect(
                            hud_rect,
                            CornerRadius::same(6),
                            Color32::from_rgba_unmultiplied(255, 255, 255, 242),
                            Stroke::new(1.0_f32, BORDER_COL),
                            StrokeKind::Inside,
                        );
                        painter.text(
                            pos2(hud_rect.left() + hud_pad_x, hud_rect.top() + hud_pad_y),
                            Align2::LEFT_TOP,
                            format!(
                                "{}: {:.1} cm ({} {})",
                                tr_en("Yükseklik", "Height"),
                                wy / 10.0,
                                wy_rows,
                                tr_en("may", "rows"),
                            ),
                            bold_font(11.5 * hud_scale),
                            colors::TEXT_BLACK,
                        );

                        for (row_i, (idx, w_mm, w_st)) in spans.iter().enumerate() {
                            let layer = &compare.layers[*idx];
                            let y_row = hud_rect.top() + hud_header_h + (row_i as f32) * line_h;
                            painter.circle_filled(
                                pos2(hud_rect.left() + hud_dot_x, y_row + line_h * 0.38),
                                hud_dot_r,
                                layer.color,
                            );
                            let ref_span = reference_layer_for(
                                &compare.layers,
                                *idx,
                                compare.base_index,
                                compare.diff_mode,
                            )
                            .and_then(|ri| spans.iter().find(|(s_idx, _, _)| *s_idx == ri))
                            .map(|(_, wm, ws)| (*wm, *ws));

                            let diff_txt = if let Some((rw_mm, rw_st)) = ref_span {
                                format!(
                                    "  {} / {}",
                                    format_delta_cm(w_mm - rw_mm),
                                    format_delta_int(w_st - rw_st, tr_en("iğne", "st"))
                                )
                            } else {
                                tr_en("  Baz", "  Base").to_string()
                            };
                            let val_txt = format!(
                                "{}: {:.1} cm ({} {}){}",
                                layer.label,
                                w_mm / 10.0,
                                w_st,
                                tr_en("iğne", "st"),
                                diff_txt
                            );
                            painter.with_clip_rect(hud_rect.shrink(4.0)).text(
                                pos2(hud_rect.left() + hud_text_x, y_row),
                                Align2::LEFT_TOP,
                                val_txt,
                                regular_font(11.0 * hud_scale),
                                colors::TEXT_BLACK,
                            );
                        }
                        hud_y_cursor = hud_rect.bottom() + (8.0 * hud_scale).round();
                    }
                }
            }

            // Focused / Hovered Row Diff Card (Omuz, Kol Evi, Yaka, Ense...)
            if let Some((focus_ei, focus_ri)) = active_row_focus {
                let mut rows_info: Vec<(usize, f64, i32, f64, i32)> = Vec::new();
                let mut func_lbl = String::new();
                let el_type = active_focus_key
                    .map(|(ty, _)| ty)
                    .or_else(|| {
                        compare
                            .layers
                            .iter()
                            .find_map(|l| l.doc.elements.get(focus_ei).map(|e| e.element_type()))
                    })
                    .unwrap_or(ElementType::BasicShape);

                for (idx, layer) in compare.layers.iter().enumerate() {
                    if !layer.visible {
                        continue;
                    }
                    let target_ei = active_focus_key
                        .and_then(|(ty, ord)| match_element_index(&layer.doc, ty, ord))
                        .unwrap_or(focus_ei);
                    if let Some((w_mm, w_st, h_mm, h_r, fid)) =
                        layer_row_dims(layer, target_ei, focus_ri)
                    {
                        if func_lbl.is_empty() && fid != 0 {
                            func_lbl = line_function_grid_label_tr(fid).to_string();
                        }
                        rows_info.push((idx, w_mm, w_st, h_mm, h_r));
                    }
                }

                if !rows_info.is_empty() {
                    let line_h = (21.0 * hud_scale).round();
                    let card_h = hud_header_h + (rows_info.len() as f32) * line_h + hud_pad_y;
                    let card_rect = Rect::from_min_size(
                        pos2(rect.left() + 14.0, hud_y_cursor),
                        vec2(hud_w, card_h),
                    );
                    painter.rect(
                        card_rect,
                        CornerRadius::same(6),
                        Color32::from_rgba_unmultiplied(255, 251, 235, 245),
                        Stroke::new(1.2_f32, Color32::from_rgb(0xFB, 0xBF, 0x24)),
                        StrokeKind::Inside,
                    );
                    let title = if func_lbl.is_empty() {
                        format!(
                            "{}  •  {} {}",
                            element_title_tr(el_type, focus_ei),
                            tr_en("Satır", "Row"),
                            focus_ri + 1
                        )
                    } else {
                        format!(
                            "{}  •  {} {} ({})",
                            element_title_tr(el_type, focus_ei),
                            tr_en("Satır", "Row"),
                            focus_ri + 1,
                            func_lbl
                        )
                    };
                    painter.text(
                        pos2(card_rect.left() + hud_pad_x, card_rect.top() + hud_pad_y),
                        Align2::LEFT_TOP,
                        title,
                        bold_font(11.5 * hud_scale),
                        Color32::from_rgb(0x92, 0x40, 0x0E),
                    );

                    for (r_i, (idx, w_mm, w_st, h_mm, h_r)) in rows_info.iter().enumerate() {
                        let layer = &compare.layers[*idx];
                        let y_row = card_rect.top() + hud_header_h + (r_i as f32) * line_h;
                        painter.circle_filled(
                            pos2(card_rect.left() + hud_dot_x, y_row + line_h * 0.38),
                            hud_dot_r,
                            layer.color,
                        );
                        let ref_row = reference_layer_for(
                            &compare.layers,
                            *idx,
                            compare.base_index,
                            compare.diff_mode,
                        )
                        .and_then(|ri| rows_info.iter().find(|(s_idx, ..)| *s_idx == ri));

                        let txt = if let Some((_, rw_mm, _rw_st, rh_mm, _rh_r)) = ref_row {
                            let dw = w_mm - rw_mm;
                            let dh = h_mm - rh_mm;
                            let diff_part = if dw.abs() < 0.5 && dh.abs() < 0.5 {
                                tr_en("  Aynı", "  Same").to_string()
                            } else if dw.abs() < 0.5 {
                                format!("  {} {}", tr_en("Boy", "H"), format_delta_cm(dh))
                            } else if dh.abs() < 0.5 {
                                format!("  {} {}", tr_en("En", "W"), format_delta_cm(dw))
                            } else {
                                format!(
                                    "  {} {}, {} {}",
                                    tr_en("En", "W"),
                                    format_delta_cm(dw),
                                    tr_en("Boy", "H"),
                                    format_delta_cm(dh),
                                )
                            };
                            format!(
                                "{}: {} {:.1} ({}) | {} {:.1} ({}){}",
                                layer.label,
                                tr_en("En", "W"),
                                w_mm / 10.0,
                                w_st,
                                tr_en("Boy", "H"),
                                h_mm / 10.0,
                                h_r,
                                diff_part,
                            )
                        } else {
                            format!(
                                "{}: {} {:.1} ({}) | {} {:.1} ({})  {}",
                                layer.label,
                                tr_en("En", "W"),
                                w_mm / 10.0,
                                w_st,
                                tr_en("Boy", "H"),
                                h_mm / 10.0,
                                h_r,
                                tr_en("Baz", "Base"),
                            )
                        };
                        painter.with_clip_rect(card_rect.shrink(4.0)).text(
                            pos2(card_rect.left() + hud_text_x, y_row),
                            Align2::LEFT_TOP,
                            txt,
                            regular_font(10.5 * hud_scale),
                            colors::TEXT_BLACK,
                        );
                    }
                }
            }

            // Bottom-left zoom badge
            let badge_rect = Rect::from_min_size(
                pos2(rect.left() + 12.0, rect.bottom() - 32.0),
                vec2(148.0, 22.0),
            );
            painter.rect(
                badge_rect,
                CornerRadius::same(4),
                Color32::from_rgba_unmultiplied(255, 255, 255, 224),
                Stroke::new(1.0_f32, BORDER_COL),
                StrokeKind::Inside,
            );
            painter.text(
                badge_rect.center(),
                Align2::CENTER_CENTER,
                format!("{}: {:.0}%", tr_en("Yakınlaştırma", "Zoom"), compare.zoom * 100.0),
                regular_font(10.5),
                colors::TEXT_SECONDARY,
            );
        });

    out_actions
}

#[cfg(test)]
mod tests {
    use super::*;
    use stoll_kalip_editoru::math::{
        append_line, recalc_line_from_stitches_and_rows, sync_mirrored_right_lines,
    };
    use stoll_kalip_editoru::model::LineSide;

    fn make_rect_doc(half_stitches: i32, rows: i32) -> FormDocument {
        let mut doc = FormDocument::new_default_template();
        let hdr = doc.header.clone();
        doc.elements[0].left_lines.clear();
        let p0 = append_line(&mut doc, 0, LineSide::Left).unwrap();
        doc.elements[0].left_lines[p0].stitches = -half_stitches;
        doc.elements[0].left_lines[p0].rows = 0;
        recalc_line_from_stitches_and_rows(&mut doc.elements[0].left_lines[p0], &hdr);

        let p1 = append_line(&mut doc, 0, LineSide::Left).unwrap();
        doc.elements[0].left_lines[p1].stitches = 0;
        doc.elements[0].left_lines[p1].rows = rows;
        recalc_line_from_stitches_and_rows(&mut doc.elements[0].left_lines[p1], &hdr);

        sync_mirrored_right_lines(&mut doc, 0);
        doc
    }

    #[test]
    fn compare_alignment_density_sort_and_grading_refs() {
        let large = make_rect_doc(80, 130);
        let small = make_rect_doc(60, 100);
        let medium = make_rect_doc(70, 115);

        let mut cmp = CompareState::default();
        cmp.add_loaded_doc(PathBuf::from("L.shp"), large);
        cmp.add_loaded_doc(PathBuf::from("S.shp"), small);
        cmp.add_loaded_doc(PathBuf::from("M.shp"), medium);

        // Sort Small -> Medium -> Large
        cmp.sort_small_to_large();
        assert_eq!(cmp.layers[0].label, "S");
        assert_eq!(cmp.layers[1].label, "M");
        assert_eq!(cmp.layers[2].label, "L");

        // Grading mode VsPrevious: S has None, M refs S (0), L refs M (1)
        assert_eq!(
            reference_layer_for(&cmp.layers, 0, 0, CompareDiffMode::VsPrevious),
            None
        );
        assert_eq!(
            reference_layer_for(&cmp.layers, 1, 0, CompareDiffMode::VsPrevious),
            Some(0)
        );
        assert_eq!(
            reference_layer_for(&cmp.layers, 2, 0, CompareDiffMode::VsPrevious),
            Some(1)
        );

        // Selecting a new Base automatically clears ghost on Base and ghosts all others
        cmp.set_base(1);
        assert_eq!(cmp.base_index, 1);
        assert!(cmp.layers[0].ghost);
        assert!(!cmp.layers[1].ghost);
        assert!(cmp.layers[2].ghost);
        cmp.set_base(0);
        assert!(!cmp.layers[0].ghost);
        assert!(cmp.layers[1].ghost);
        assert!(cmp.layers[2].ghost);

        // Density override recalculates all layers cleanly
        let old_w_mm = extract_layer_metrics(&cmp.layers[0].geom).width_mm;
        cmp.apply_density(Some(60.0), Some(60.0));
        let new_w_mm = extract_layer_metrics(&cmp.layers[0].geom).width_mm;
        assert!((new_w_mm - old_w_mm * 0.5).abs() < 1.0);
        cmp.reset_original_densities();
        assert!((extract_layer_metrics(&cmp.layers[0].geom).width_mm - old_w_mm).abs() < 1.0);
    }

    #[test]
    fn compare_density_scales_10mm_and_100mm_bases_consistently() {
        let mut doc100 = make_rect_doc(100, 100);
        doc100.header.density_base_mm = 100.0;
        doc100.header.density_x = 100.0;
        doc100.header.density_y = 100.0;

        let mut doc10 = make_rect_doc(100, 100);
        doc10.header.density_base_mm = 10.0;
        doc10.header.density_x = 10.0;
        doc10.header.density_y = 10.0;

        let mut cmp = CompareState::default();
        cmp.add_loaded_doc(PathBuf::from("Base100.shp"), doc100);
        cmp.add_loaded_doc(PathBuf::from("Layer10.shp"), doc10);

        // Apply 200 per 100mm (= 20 per 10mm) — both layers must shrink to the exact same physical width!
        cmp.apply_density(Some(200.0), Some(200.0));
        let w100 = extract_layer_metrics(&cmp.layers[0].geom).width_mm;
        let w10 = extract_layer_metrics(&cmp.layers[1].geom).width_mm;
        assert!(
            (w100 - w10).abs() < 0.5,
            "100mm-base ({w100}mm) and 10mm-base ({w10}mm) layers must match after apply_density"
        );

        // Adding another 10mm-base doc while density_overridden is active must also inherit the scaled density
        let mut doc10_b = make_rect_doc(100, 100);
        doc10_b.header.density_base_mm = 10.0;
        doc10_b.header.density_x = 10.0;
        doc10_b.header.density_y = 10.0;
        cmp.add_loaded_doc(PathBuf::from("Layer10_Late.shp"), doc10_b);
        let w10_late = extract_layer_metrics(&cmp.layers[2].geom).width_mm;
        assert!(
            (w100 - w10_late).abs() < 0.5,
            "Late-added 10mm-base layer ({w10_late}mm) must inherit scaled density ({w100}mm)"
        );
    }
}
