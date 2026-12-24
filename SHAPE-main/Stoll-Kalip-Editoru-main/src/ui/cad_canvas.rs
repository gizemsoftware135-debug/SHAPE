use egui::{
    pos2, vec2, Align2, Color32, CornerRadius, CursorIcon, Frame, Margin, PointerButton, Pos2,
    Rect, Sense, Stroke, StrokeKind, Ui,
};

use stoll_kalip_editoru::i18n::{is_en, tr_en};
use stoll_kalip_editoru::math::{
    auto_detect_line_function_in_context, auto_sync_closing_line_for_side,
    element_distance_from_top, evaluate_row_errors, mm_to_rows, mm_to_stitches,
    rows_to_mm, stitches_to_mm, sync_endline_element_y, sync_mirrored_right_lines,
    DocumentGeometry, SegmentSpan,
};
use stoll_kalip_editoru::model::{
    ElementType, FormDocument, LineSegment, LineSide, UndoStack, YReferenceLine,
};

use crate::ui::theme::{bold_font, colors, is_classic_theme, regular_font};
use crate::ui::{
    line_function_default_tab, line_function_grid_label_tr, CurveEditorRequest, LinePropsRequest,
    TableMode, UiState,
};

/// Light Studio CAD palette constants (no dark mode).
mod studio {
    use egui::Color32;

    pub const CANVAS_BG: Color32 = Color32::from_rgb(0xEE, 0xF2, 0xF7);
    pub const GRID_LINE: Color32 = Color32::from_rgb(0xDF, 0xE5, 0xEE);
    pub const AXIS_LINE: Color32 = Color32::from_rgb(0x94, 0xA3, 0xB8);
    pub const AXIS_TEXT: Color32 = Color32::from_rgb(0x47, 0x55, 0x69);
    pub const MIRROR_AXIS: Color32 = Color32::from_rgb(0x64, 0x74, 0x8B);

    pub const PRIMARY_CONTOUR: Color32 = Color32::from_rgb(0x0F, 0x76, 0x6E);
    pub const PRIMARY_FILL: Color32 = Color32::from_rgba_premultiplied(0x0F, 0x76, 0x6E, 10);
    pub const NECKLINE_COLOR: Color32 = Color32::from_rgb(0x25, 0x63, 0xEB);
    pub const HOLE_COLOR: Color32 = Color32::from_rgb(0xD9, 0x77, 0x06);
    pub const GORE_COLOR: Color32 = Color32::from_rgb(0x93, 0x33, 0xEA);

    pub const SELECTED_BLUE: Color32 = Color32::from_rgb(0x25, 0x63, 0xEB);
    pub const HOVER_RED: Color32 = Color32::from_rgb(0xEF, 0x44, 0x44);

    pub const DIM_LINE: Color32 = Color32::from_rgb(0x47, 0x55, 0x69);
    pub const DIM_PILL_BG: Color32 = Color32::from_rgba_premultiplied(255, 255, 255, 238);
    pub const DIM_PILL_BORDER: Color32 = Color32::from_rgb(0xCB, 0xD5, 0xE1);

    pub const HUD_BG: Color32 = Color32::from_rgba_premultiplied(255, 255, 255, 240);
    pub const HUD_BORDER: Color32 = Color32::from_rgb(0xCB, 0xD5, 0xE1);
    pub const HUD_TEXT: Color32 = Color32::from_rgb(0x1E, 0x29, 0x3B);
    pub const HUD_MUTED: Color32 = Color32::from_rgb(0x64, 0x74, 0x8B);
    pub const HUD_ACTIVE_BG: Color32 = Color32::from_rgb(0xDB, 0xEA, 0xFE);
    pub const HUD_ACTIVE_BORDER: Color32 = Color32::from_rgb(0x25, 0x63, 0xEB);

    pub const RULER_COLOR: Color32 = Color32::from_rgb(0xD9, 0x77, 0x06);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HandleKind {
    VertexEnd,
    Midpoint,
    Edge,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct HoverTarget {
    elem_idx: usize,
    side: LineSide,
    line_idx: usize,
    kind: HandleKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DragAxis {
    Horizontal,
    Vertical,
}

/// Resolves orthogonal axis lock during vertex or element dragging:
/// - Default (`!free_2d`): locks to `Horizontal` or `Vertical` once pointer moves >= 5 px
///   from drag start (resets if returned within 3 px so the user can re-pick without releasing).
/// - Holding `Shift` (`free_2d == true`) unlocks free 2D movement.
fn resolve_axis_locked_delta(
    delta_px: egui::Vec2,
    locked_axis: &mut Option<DragAxis>,
    free_2d: bool,
) -> (egui::Vec2, &'static str) {
    if free_2d {
        *locked_axis = None;
        return (delta_px, tr_en(" [Serbest]", " [Free]"));
    }
    let ax = delta_px.x.abs();
    let ay = delta_px.y.abs();
    if ax.max(ay) < 3.0 {
        *locked_axis = None;
    } else if locked_axis.is_none() && ax.max(ay) >= 5.0 {
        *locked_axis = Some(if ax >= ay {
            DragAxis::Horizontal
        } else {
            DragAxis::Vertical
        });
    }
    let active = locked_axis.unwrap_or_else(|| {
        if ax >= ay {
            DragAxis::Horizontal
        } else {
            DragAxis::Vertical
        }
    });
    match active {
        DragAxis::Horizontal => (egui::vec2(delta_px.x, 0.0), tr_en(" [Yatay Kilit]", " [Horiz Lock]")),
        DragAxis::Vertical => (egui::vec2(0.0, delta_px.y), tr_en(" [Dikey Kilit]", " [Vert Lock]")),
    }
}

#[derive(Debug, Clone)]
struct DragState {
    elem_idx: usize,
    side: LineSide,
    line_idx: usize,
    orig_line: LineSegment,
    start_pointer_pos: Pos2,
    locked_axis: Option<DragAxis>,
    undo_pushed: bool,
}

#[derive(Debug, Clone)]
struct MovingElemState {
    elem_idx: usize,
    side_sign: i32,
    dragging: bool,
    start_pointer_pos: Pos2,
    locked_axis: Option<DragAxis>,
    orig_offset_x_st: f64,
    orig_offset_x_mm: f64,
    orig_offset_y_rows: f64,
    orig_offset_y_mm: f64,
    undo_pushed: bool,
}

/// Primary interactive Light Studio CAD canvas (`cad_canvas.rs`).
/// Supports Seçenek 1 (neighbor-preserving) vertex & midpoint dragging, live mirror sync,
/// dual stitches + cm dimension overlays, cursor-centered zoom/pan, and Shift+Drag ruler.
#[derive(Debug, Clone)]
pub struct CadCanvasState {
    pub zoom: f32,
    pub pan_px: egui::Vec2,
    pub show_grid: bool,
    pub show_markers: bool,
    pub show_line_numbers: bool,
    pub show_mirror_axis: bool,
    hovered_target: Option<HoverTarget>,
    drag_state: Option<DragState>,
    moving_elem: Option<MovingElemState>,
    context_target_elem: Option<(usize, i32)>,
    measure_world: Option<((f64, f64), (f64, f64))>,
    dragging_measure_end: Option<usize>,
    crosshair_world: Option<(f64, f64)>,
    dragging_crosshair: bool,
}

impl Default for CadCanvasState {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            pan_px: egui::Vec2::ZERO,
            show_grid: true,
            show_markers: false,
            show_line_numbers: true,
            show_mirror_axis: true,
            hovered_target: None,
            drag_state: None,
            moving_elem: None,
            context_target_elem: None,
            measure_world: None,
            dragging_measure_end: None,
            crosshair_world: None,
            dragging_crosshair: false,
        }
    }
}

impl CadCanvasState {
    pub fn reset_view(&mut self) {
        self.zoom = 1.0;
        self.pan_px = egui::Vec2::ZERO;
        self.measure_world = None;
        self.dragging_measure_end = None;
        self.crosshair_world = None;
        self.dragging_crosshair = false;
    }

    pub fn clear_drag(&mut self) {
        self.drag_state = None;
        self.moving_elem = None;
        self.hovered_target = None;
        self.dragging_measure_end = None;
        self.dragging_crosshair = false;
    }

    /// Render the interactive CAD canvas inside the given `ui`.
    /// Returns `true` if `doc` was mutated (so `app.rs` marks dirty and recomputes geometry).
    pub fn show(
        &mut self,
        ui: &mut Ui,
        doc: &mut FormDocument,
        geom: &DocumentGeometry,
        undo: &mut UndoStack,
        state: &mut UiState,
    ) -> bool {
        let mut doc_mutated = false;

        let avail = ui.available_size();
        let canvas_size = vec2(avail.x.max(240.0), avail.y.max(220.0));
        let (rect, response) = ui.allocate_exact_size(canvas_size, Sense::click_and_drag());

        let classic = is_classic_theme();
        let canvas_bg = if classic {
            colors::CANVAS_BLUE
        } else {
            studio::CANVAS_BG
        };
        let grid_col = if classic {
            Color32::from_rgb(0x8E, 0xB2, 0xD6)
        } else {
            studio::GRID_LINE
        };
        let axis_col = if classic {
            Color32::from_rgb(0xD8, 0xE6, 0xF4)
        } else {
            studio::AXIS_LINE
        };
        let axis_text_col = if classic {
            Color32::WHITE
        } else {
            studio::AXIS_TEXT
        };
        let mirror_axis_col = if classic {
            Color32::WHITE
        } else {
            studio::MIRROR_AXIS
        };

        let painter = ui.painter().with_clip_rect(rect);
        painter.rect_filled(rect, CornerRadius::ZERO, canvas_bg);

        // Compute world bounds in physical mm so X/Y have true garment proportions
        let (mut min_x_mm, mut max_x_mm, mut min_y_mm, mut max_y_mm) =
            if geom.bounds.0.is_finite() {
                geom.bounds
            } else {
                (-250.0, 250.0, 0.0, 500.0)
            };

        let max_abs_x = min_x_mm.abs().max(max_x_mm.abs()).max(80.0);
        if min_x_mm < 0.0 && max_x_mm > 0.0 {
            min_x_mm = -max_abs_x;
            max_x_mm = max_abs_x;
        }
        min_y_mm = min_y_mm.min(0.0);
        max_y_mm = max_y_mm.max(120.0);

        // Balanced margins so the garment sits dead-center in the left CAD canvas
        let pad_left = 44.0;
        let pad_right = 44.0;
        let pad_top = 48.0;
        let pad_bottom = 44.0;

        let plot_rect = Rect::from_min_max(
            pos2(rect.left() + pad_left, rect.top() + pad_top),
            pos2(
                (rect.right() - pad_right).max(rect.left() + pad_left + 60.0),
                (rect.bottom() - pad_bottom).max(rect.top() + pad_top + 60.0),
            ),
        );

        let span_x_mm = (max_x_mm - min_x_mm).max(20.0);
        let span_y_mm = (max_y_mm - min_y_mm).max(20.0);

        let base_scale = ((plot_rect.width() as f64 / span_x_mm)
            .min(plot_rect.height() as f64 / span_y_mm))
        .max(1e-4);
        let scale = base_scale * (self.zoom as f64);

        let world_cx_mm = (min_x_mm + max_x_mm) * 0.5;
        let world_cy_mm = (min_y_mm + max_y_mm) * 0.5;
        let screen_cx = plot_rect.center().x + self.pan_px.x;
        let screen_cy = plot_rect.center().y + self.pan_px.y;

        let world_to_screen = |wx_mm: f64, wy_mm: f64| -> Pos2 {
            let sx = screen_cx + ((wx_mm - world_cx_mm) * scale) as f32;
            let sy = screen_cy - ((wy_mm - world_cy_mm) * scale) as f32;
            pos2(sx, sy)
        };

        let screen_to_world_mm = |p: Pos2| -> (f64, f64) {
            let wx = world_cx_mm + ((p.x - screen_cx) as f64) / scale;
            let wy = world_cy_mm - ((p.y - screen_cy) as f64) / scale;
            (wx, wy)
        };

        // ── 1. Light Studio Engineering Grid & Axes (in cm / mm) ─────────────────
        let (vis_x0, vis_y1) = screen_to_world_mm(rect.left_top());
        let (vis_x1, vis_y0) = screen_to_world_mm(rect.right_bottom());

        let step_mm = nice_axis_step_mm((vis_x1 - vis_x0) / 8.0);
        let ix0 = (vis_x0 / step_mm).floor() as i64 - 1;
        let ix1 = (vis_x1 / step_mm).ceil() as i64 + 1;
        let iy0 = (vis_y0 / step_mm).floor() as i64 - 1;
        let iy1 = (vis_y1 / step_mm).ceil() as i64 + 1;

        if self.show_grid {
            let grid_stroke = Stroke::new(1.0_f32, grid_col);
            for ix in ix0..=ix1 {
                let wx = ix as f64 * step_mm;
                let sx = world_to_screen(wx, 0.0).x;
                if sx >= rect.left() && sx <= rect.right() {
                    painter.line_segment([pos2(sx, rect.top()), pos2(sx, rect.bottom())], grid_stroke);
                }
            }
            for iy in iy0..=iy1 {
                let wy = iy as f64 * step_mm;
                let sy = world_to_screen(0.0, wy).y;
                if sy >= rect.top() && sy <= rect.bottom() {
                    painter.line_segment([pos2(rect.left(), sy), pos2(rect.right(), sy)], grid_stroke);
                }
            }
        }

        // Baseline X axis (y = 0) & subtle left axis ticks
        let axis_stroke = Stroke::new(1.0_f32, axis_col);
        let y_zero_screen = world_to_screen(0.0, 0.0).y;
        if y_zero_screen >= rect.top() + 36.0 && y_zero_screen <= rect.bottom() - 12.0 {
            painter.line_segment(
                [pos2(rect.left() + 40.0, y_zero_screen), pos2(rect.right() - 16.0, y_zero_screen)],
                axis_stroke,
            );
        }

        // Subtle cm ticks on left edge (only when stitch density is configured > 0)
        let show_cm_ruler = doc.header.density_x > 0.0 && doc.header.density_y > 0.0;
        let mut last_y_lbl = f32::INFINITY;
        if show_cm_ruler {
            for iy in iy0..=iy1 {
                let wy = iy as f64 * step_mm;
                if wy < -1e-6 {
                    continue;
                }
                let sy = world_to_screen(0.0, wy).y;
                if sy < rect.top() + 44.0 || sy > rect.bottom() - 22.0 {
                    continue;
                }
                if sy + 24.0 < last_y_lbl {
                    let cm_val = wy / 10.0;
                    let lbl = if (cm_val - cm_val.round()).abs() < 0.05 {
                        format!("{:.0} cm", cm_val.round())
                    } else {
                        format!("{cm_val:.1} cm")
                    };
                    painter.text(
                        pos2(rect.left() + 6.0, sy),
                        Align2::LEFT_CENTER,
                        lbl,
                        regular_font(9.5),
                        axis_text_col,
                    );
                    last_y_lbl = sy;
                }
            }
        }

        // Center mirror axis (X = 0)
        if self.show_mirror_axis {
            let ax = world_to_screen(0.0, 0.0).x;
            if ax >= rect.left() && ax <= rect.right() {
                draw_vertical_dashed(
                    &painter,
                    ax,
                    rect.top() + 42.0,
                    rect.bottom() - 18.0,
                    mirror_axis_col,
                );
            }
        }

        // ── 2. Pre-project segments once + Hit-Testing for Vertex Handles, Midpoints, and Edges ──
        let modal_open = state.any_modal_open_except_curve();
        let read_only_measure = state.curve_editor_req.is_some();
        let projected_elems: Vec<(Vec<Vec<Pos2>>, Vec<Vec<Pos2>>)> = geom
            .elements
            .iter()
            .map(|eg| {
                if eg.hidden {
                    return (Vec::new(), Vec::new());
                }
                let l_pts = eg
                    .left_segments
                    .iter()
                    .map(|seg| {
                        seg.polyline_mm
                            .iter()
                            .map(|p| world_to_screen(p.x, p.y))
                            .collect()
                    })
                    .collect();
                let r_pts = eg
                    .right_segments
                    .iter()
                    .map(|seg| {
                        seg.polyline_mm
                            .iter()
                            .map(|p| world_to_screen(p.x, p.y))
                            .collect()
                    })
                    .collect();
                (l_pts, r_pts)
            })
            .collect();

        let hover_pos = if modal_open { None } else { response.hover_pos() };
        let shift_held = ui.input(|i| i.modifiers.shift);
        let mut best_handle: Option<(f32, HoverTarget)> = None;
        let mut best_edge: Option<(f32, HoverTarget)> = None;

        let active_elem = state.selected_elem;
        let active_side = state.active_table_side;

        if modal_open {
            self.hovered_target = None;
        } else if self.drag_state.is_none() && !shift_held {
            if let Some(hp) = hover_pos {
                for (ei, eg) in geom.elements.iter().enumerate() {
                    if eg.hidden || (!state.all_elements_selected && ei != state.selected_elem) {
                        continue;
                    }
                    let (ref l_pts, ref r_pts) = projected_elems[ei];
                    let sides: [(LineSide, &[SegmentSpan], &[Vec<Pos2>]); 2] = [
                        (LineSide::Left, &eg.left_segments, l_pts),
                        (LineSide::Right, &eg.right_segments, r_pts),
                    ];
                    for (side, segs, pts_list) in sides {
                        for (seg, screen_pts) in segs.iter().zip(pts_list.iter()) {
                            if screen_pts.len() < 2 {
                                continue;
                            }
                            let end_pt = *screen_pts.last().unwrap();
                            let mid_pt = polyline_midpoint(screen_pts);

                            let d_end = hp.distance(end_pt);
                            if d_end < 9.0
                                && best_handle.map(|(b, _)| d_end < b).unwrap_or(true)
                            {
                                best_handle = Some((
                                    d_end,
                                    HoverTarget {
                                        elem_idx: ei,
                                        side,
                                        line_idx: seg.line_index,
                                        kind: HandleKind::VertexEnd,
                                    },
                                ));
                            }

                            let d_mid = hp.distance(mid_pt);
                            if d_mid < 8.0
                                && best_handle.map(|(b, _)| d_mid < b).unwrap_or(true)
                            {
                                best_handle = Some((
                                    d_mid,
                                    HoverTarget {
                                        elem_idx: ei,
                                        side,
                                        line_idx: seg.line_index,
                                        kind: HandleKind::Midpoint,
                                    },
                                ));
                            }

                            let d_edge = dist_to_polyline(hp, screen_pts);
                            if d_edge < 7.5
                                && best_edge.map(|(b, _)| d_edge < b).unwrap_or(true)
                            {
                                best_edge = Some((
                                    d_edge,
                                    HoverTarget {
                                        elem_idx: ei,
                                        side,
                                        line_idx: seg.line_index,
                                        kind: HandleKind::Edge,
                                    },
                                ));
                            }
                        }
                    }
                }
            }
            self.hovered_target = best_handle.or(best_edge).map(|(_, t)| t);
        }

        // ── 3. Interactive Vertex/Midpoint Dragging, Crosshair Drag & Measure Ruler ──
        if !modal_open && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.measure_world = None;
            self.dragging_measure_end = None;
            self.crosshair_world = None;
            self.dragging_crosshair = false;
            self.drag_state = None;
            self.moving_elem = None;
        }
        if let Some(ref mv) = self.moving_elem {
            if mv.elem_idx == 0 || mv.elem_idx >= doc.elements.len() {
                self.moving_elem = None;
            }
        }

        // Keyboard arrow-key nudging while Eleman Taşı mode is active (consumed before grid_table)
        if !modal_open && !ui.ctx().wants_keyboard_input() && self.moving_elem.is_some() {
            let (dx_dir, dy_dir, finish_enter) = ui.ctx().input_mut(|i| {
                let mods = if i.modifiers.shift {
                    egui::Modifiers::SHIFT
                } else {
                    egui::Modifiers::NONE
                };
                let mut dx = 0i32;
                let mut dy = 0i32;
                if i.consume_key(mods, egui::Key::ArrowLeft) {
                    dx -= 1;
                }
                if i.consume_key(mods, egui::Key::ArrowRight) {
                    dx += 1;
                }
                if i.consume_key(mods, egui::Key::ArrowUp) {
                    dy += 1;
                }
                if i.consume_key(mods, egui::Key::ArrowDown) {
                    dy -= 1;
                }
                let enter = i.consume_key(egui::Modifiers::NONE, egui::Key::Enter);
                (dx, dy, enter)
            });

            if finish_enter {
                self.moving_elem = None;
            } else if dx_dir != 0 || dy_dir != 0 {
                let step = if shift_held { 10 } else { 1 };
                let dx_st = dx_dir * step;
                let dy_rows = dy_dir * step;
                if let Some(ref mut mv) = self.moving_elem {
                    let hdr = doc.header.clone();
                    let is_mm_mode =
                        hdr.input_format == stoll_kalip_editoru::model::InputFormat::Mm;
                    let basic_h_rows: i32 = doc
                        .basic_element()
                        .map(|e| e.left_lines.iter().map(|l| l.rows).sum())
                        .unwrap_or(0);
                    let el_h_rows: i32 = doc
                        .elements
                        .get(mv.elem_idx)
                        .map(|e| e.left_lines.iter().map(|l| l.rows).sum())
                        .unwrap_or(0);
                    let max_y_rows = (basic_h_rows - el_h_rows).max(0) as f64;

                    if let Some(el) = doc.elements.get(mv.elem_idx) {
                        let (new_x_st, new_x_mm) = if dx_st != 0 {
                            let xs = (el.offset_x_stitches + (mv.side_sign * dx_st) as f64).round();
                            let xm = stoll_kalip_editoru::math::round2(stitches_to_mm(
                                xs as i32, &hdr,
                            ));
                            (xs, xm)
                        } else {
                            (el.offset_x_stitches, el.offset_x_mm)
                        };
                        let (new_y_rows, new_y_mm) = if dy_rows != 0 {
                            let yr = (el.offset_y_rows + dy_rows as f64)
                                .round()
                                .clamp(0.0, max_y_rows);
                            let ym = if is_mm_mode {
                                stoll_kalip_editoru::math::round2(rows_to_mm(yr as i32, &hdr))
                            } else {
                                el.offset_y_mm
                            };
                            (yr, ym)
                        } else {
                            (el.offset_y_rows, el.offset_y_mm)
                        };
                        let changed = (el.offset_x_stitches - new_x_st).abs() > 1e-6
                            || (el.offset_y_rows - new_y_rows).abs() > 1e-6
                            || (is_mm_mode
                                && ((el.offset_x_mm - new_x_mm).abs() > 1e-6
                                    || (el.offset_y_mm - new_y_mm).abs() > 1e-6));
                        if changed {
                            if !mv.undo_pushed {
                                undo.push(tr_en("Eleman taşı", "Move element"), doc);
                                mv.undo_pushed = true;
                            }
                            if let Some(el_mut) = doc.elements.get_mut(mv.elem_idx) {
                                el_mut.offset_x_stitches = new_x_st;
                                el_mut.offset_x_mm = new_x_mm;
                                el_mut.offset_y_rows = new_y_rows;
                                if is_mm_mode && dy_rows != 0 {
                                    el_mut.offset_y_mm = new_y_mm;
                                }
                            }
                            mv.orig_offset_x_st = new_x_st;
                            mv.orig_offset_x_mm = new_x_mm;
                            mv.orig_offset_y_rows = new_y_rows;
                            mv.orig_offset_y_mm = new_y_mm;
                            doc_mutated = true;
                        }
                    }
                }
            }
        }

        if !modal_open && response.secondary_clicked() {
            self.context_target_elem = response.interact_pointer_pos().and_then(|p| {
                let (wx_mm, wy_mm) = screen_to_world_mm(p);
                let mut found: Option<usize> = None;
                for (ei, eg) in geom.elements.iter().enumerate().skip(1) {
                    if eg.hidden {
                        continue;
                    }
                    if build_element_polygons_mm(eg, false)
                        .into_iter()
                        .any(|poly| poly.len() >= 3 && point_in_poly_mm(wx_mm, wy_mm, &poly))
                    {
                        found = Some(ei);
                        break;
                    }
                }
                if found.is_none() {
                    if let Some(t) = self.hovered_target {
                        if t.elem_idx >= 1 {
                            found = Some(t.elem_idx);
                        }
                    }
                }
                found.map(|ei| {
                    let el = &doc.elements[ei];
                    let base_x_mm = if doc.header.input_format == stoll_kalip_editoru::model::InputFormat::Mm {
                        el.offset_x_mm_base
                    } else {
                        stoll_kalip_editoru::math::stitches_to_mm(el.offset_x_stitches_base.round() as i32, &doc.header)
                    };
                    let sign = if el.mirrored && wx_mm < base_x_mm { -1 } else { 1 };
                    (ei, sign)
                })
            });
        }

        // Check hover over crosshair center handle or measure ruler endpoints
        let hover_crosshair_center = !modal_open
            && hover_pos.is_some()
            && self.crosshair_world.is_some_and(|(cx, cy)| {
                hover_pos.unwrap().distance(world_to_screen(cx, cy)) <= 10.0
            });
        let hover_measure_end: Option<usize> = if !modal_open {
            if let (Some(hp), Some(((ax, ay), (bx, by)))) = (hover_pos, self.measure_world) {
                let da = hp.distance(world_to_screen(ax, ay));
                let db = hp.distance(world_to_screen(bx, by));
                if da <= 10.0 && da <= db {
                    Some(0)
                } else if db <= 10.0 {
                    Some(1)
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };

        if !modal_open && response.hovered() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            if scroll.abs() > 0.1 {
                let factor = (1.0 + scroll * 0.0025).clamp(0.75, 1.35);
                let old_zoom = self.zoom;
                let new_zoom = (self.zoom * factor).clamp(0.25, 25.0);
                if let Some(hp) = response.hover_pos() {
                    let rel = hp - (plot_rect.center() + self.pan_px);
                    let ratio = new_zoom / old_zoom;
                    self.pan_px -= rel * (ratio - 1.0);
                }
                self.zoom = new_zoom;
            }
        }

        if !modal_open && self.drag_state.is_none() && response.drag_started_by(PointerButton::Primary) {
            let press_pos = ui
                .input(|i| i.pointer.press_origin())
                .or_else(|| response.interact_pointer_pos());
            if shift_held {
                // Start Shift+Drag measure ruler at the EXACT initial press origin (zero jump!)
                if let Some(p0) = press_pos {
                    let w0 = screen_to_world_mm(p0);
                    let w1 = response
                        .interact_pointer_pos()
                        .map(&screen_to_world_mm)
                        .unwrap_or(w0);
                    self.measure_world = Some((w0, w1));
                    self.dragging_measure_end = Some(1);
                }
            } else if let Some(p0) = press_pos {
                // Priority 0: Active Eleman Taşı mode
                if let Some(ref mut mv) = self.moving_elem {
                    if let Some(el) = doc.elements.get(mv.elem_idx) {
                        mv.dragging = true;
                        mv.start_pointer_pos = p0;
                        mv.locked_axis = None;
                        mv.orig_offset_x_st = el.offset_x_stitches;
                        mv.orig_offset_x_mm = el.offset_x_mm;
                        mv.orig_offset_y_rows = el.offset_y_rows;
                        mv.orig_offset_y_mm = el.offset_y_mm;
                        mv.undo_pushed = false;
                        state.selected_elem = mv.elem_idx;
                        state.editing_cell = None;
                    }
                } else {
                // Priority 1: Drag crosshair center handle
                if let Some((cx, cy)) = self.crosshair_world {
                    if p0.distance(world_to_screen(cx, cy)) <= 12.0 {
                        self.dragging_crosshair = true;
                    }
                }
                // Priority 2: Drag either endpoint of existing measure ruler
                if !self.dragging_crosshair {
                    if let Some(((ax, ay), (bx, by))) = self.measure_world {
                        let da = p0.distance(world_to_screen(ax, ay));
                        let db = p0.distance(world_to_screen(bx, by));
                        if da <= 12.0 && da <= db {
                            self.dragging_measure_end = Some(0);
                        } else if db <= 12.0 {
                            self.dragging_measure_end = Some(1);
                        }
                    }
                }
                // Priority 3: Vertex / midpoint handle drag (disabled while Curve Editor is open)
                if !read_only_measure && !self.dragging_crosshair && self.dragging_measure_end.is_none() {
                    if let Some(target) = self.hovered_target {
                        if matches!(target.kind, HandleKind::VertexEnd | HandleKind::Midpoint) {
                            let is_mirrored = doc
                                .elements
                                .get(target.elem_idx)
                                .map(|e| e.mirrored)
                                .unwrap_or(true);
                            let effective_side = if is_mirrored {
                                LineSide::Left
                            } else {
                                target.side
                            };
                            if let Some(line) = doc
                                .elements
                                .get(target.elem_idx)
                                .and_then(|e| e.lines(effective_side).get(target.line_idx))
                            {
                                self.drag_state = Some(DragState {
                                    elem_idx: target.elem_idx,
                                    side: target.side,
                                    line_idx: target.line_idx,
                                    orig_line: line.clone(),
                                    start_pointer_pos: p0,
                                    locked_axis: None,
                                    undo_pushed: false,
                                });
                                state.selected_elem = target.elem_idx;
                                state.active_table_side = effective_side;
                                state.table_mode = match effective_side {
                                    LineSide::Left => TableMode::LeftLines,
                                    LineSide::Right => TableMode::RightLines,
                                };
                                state.select_single_row(target.line_idx);
                                state.focused_cell = Some((target.line_idx, 2));
                                state.editing_cell = None;
                            }
                        }
                    }
                }
                }
            }
        }

        let mut active_drag_pill: Option<(Pos2, String)> = None;

        if response.dragged_by(PointerButton::Primary) {
            if let Some(ref mut mv) = self.moving_elem.as_mut().filter(|m| m.dragging) {
                if let Some(cur_pos) = response.interact_pointer_pos() {
                    let raw_delta_px = cur_pos - mv.start_pointer_pos;
                    let (eff_delta_px, lock_hint) =
                        resolve_axis_locked_delta(raw_delta_px, &mut mv.locked_axis, shift_held);
                    let dx_mm = (eff_delta_px.x as f64) / scale;
                    let dy_mm = -(eff_delta_px.y as f64) / scale;

                    let hdr = doc.header.clone();
                    let is_mm_mode = hdr.input_format == stoll_kalip_editoru::model::InputFormat::Mm;
                    let dx_st = mm_to_stitches(dx_mm, &hdr);
                    let dy_st = mm_to_rows(dy_mm, &hdr);

                    let basic_h_rows: i32 = doc
                        .basic_element()
                        .map(|e| e.left_lines.iter().map(|l| l.rows).sum())
                        .unwrap_or(0);
                    let el_h_rows: i32 = doc
                        .elements
                        .get(mv.elem_idx)
                        .map(|e| e.left_lines.iter().map(|l| l.rows).sum())
                        .unwrap_or(0);
                    let max_y_rows = (basic_h_rows - el_h_rows).max(0) as f64;

                    let (new_x_st, new_x_mm) = if dx_st != 0 || (is_mm_mode && dx_mm.abs() > 1e-6) {
                        let xs = (mv.orig_offset_x_st + (mv.side_sign * dx_st) as f64).round();
                        let xm = if is_mm_mode {
                            stoll_kalip_editoru::math::round2(
                                mv.orig_offset_x_mm + (mv.side_sign as f64) * dx_mm,
                            )
                        } else {
                            stoll_kalip_editoru::math::round2(stitches_to_mm(xs as i32, &hdr))
                        };
                        (xs, xm)
                    } else {
                        (mv.orig_offset_x_st, mv.orig_offset_x_mm)
                    };
                    let y_moved = dy_st != 0;
                    let (new_y_rows, new_y_mm) = if y_moved {
                        let yr = (mv.orig_offset_y_rows + dy_st as f64)
                            .round()
                            .clamp(0.0, max_y_rows);
                        let ym = if is_mm_mode {
                            stoll_kalip_editoru::math::round2(rows_to_mm(yr as i32, &hdr))
                        } else {
                            mv.orig_offset_y_mm
                        };
                        (yr, ym)
                    } else {
                        (mv.orig_offset_y_rows, mv.orig_offset_y_mm)
                    };

                    if let Some(el) = doc.elements.get(mv.elem_idx) {
                        let changed = (el.offset_x_stitches - new_x_st).abs() > 1e-6
                            || (el.offset_y_rows - new_y_rows).abs() > 1e-6
                            || (is_mm_mode
                                && ((el.offset_x_mm - new_x_mm).abs() > 1e-6
                                    || (y_moved && (el.offset_y_mm - new_y_mm).abs() > 1e-6)));
                        if changed {
                            if !mv.undo_pushed {
                                undo.push(tr_en("Eleman taşı", "Move element"), doc);
                                mv.undo_pushed = true;
                            }
                            if let Some(el_mut) = doc.elements.get_mut(mv.elem_idx) {
                                el_mut.offset_x_stitches = new_x_st;
                                el_mut.offset_x_mm = new_x_mm;
                                el_mut.offset_y_rows = new_y_rows;
                                if is_mm_mode && y_moved {
                                    el_mut.offset_y_mm = new_y_mm;
                                }
                            }
                            doc_mutated = true;
                        }
                    }

                    if let Some(el) = doc.elements.get(mv.elem_idx) {
                        let (dist_top_rows, _) = element_distance_from_top(doc, mv.elem_idx);
                        let rows_u = tr_en("may", "rows");
                        let y_lbl = match el.y_ref_line {
                            YReferenceLine::EndLine => {
                                format!("{}: {:.0} {rows_u}", tr_en("Bitiş çizgisi", "End line"), dist_top_rows)
                            }
                            YReferenceLine::BaseLine => {
                                format!("{}: {:.0} {rows_u}", tr_en("Zemin çizgi", "Base line"), el.offset_y_rows)
                            }
                        };
                        let pill_txt = if is_en() {
                            format!(
                                "Move Element {}{} | Center axis: {:.0} sts | {}",
                                mv.elem_idx + 1,
                                lock_hint,
                                el.offset_x_stitches,
                                y_lbl
                            )
                        } else {
                            format!(
                                "Eleman {} Taşı{} | Orta eksen: {:.0} iğne | {}",
                                mv.elem_idx + 1,
                                lock_hint,
                                el.offset_x_stitches,
                                y_lbl
                            )
                        };
                        active_drag_pill = Some((cur_pos, pill_txt));
                    }
                }
                ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
            } else if self.dragging_crosshair {
                if let Some(hp) = response.interact_pointer_pos() {
                    let w = screen_to_world_mm(hp);
                    let only_elem = (!state.all_elements_selected).then_some(state.selected_elem);
                    if compute_crosshair_spans(geom, w.0, w.1, only_elem).is_some() {
                        self.crosshair_world = Some(w);
                    }
                }
                ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
            } else if let Some(end_idx) = self.dragging_measure_end {
                if let (Some((a, b)), Some(hp)) = (self.measure_world, response.interact_pointer_pos()) {
                    let w = screen_to_world_mm(hp);
                    self.measure_world = Some(if end_idx == 0 { (w, b) } else { (a, w) });
                }
                ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
            } else if let Some(ref mut ds) = self.drag_state {
                if let Some(cur_pos) = response.interact_pointer_pos() {
                    let is_mirrored = doc
                        .elements
                        .get(ds.elem_idx)
                        .map(|e| e.mirrored)
                        .unwrap_or(true);
                    let effective_side = if is_mirrored {
                        LineSide::Left
                    } else {
                        ds.side
                    };
                    let is_base_row = doc
                        .elements
                        .get(ds.elem_idx)
                        .map(|e| e.is_base_line_row(effective_side, ds.line_idx))
                        .unwrap_or(ds.line_idx == 0);
                    let is_orig_closing =
                        ds.orig_line.rows == 0 && ds.orig_line.default_widening == 1;
                    let lock_rows = is_base_row || is_orig_closing;
                    if lock_rows && !shift_held {
                        ds.locked_axis = Some(DragAxis::Horizontal);
                    }

                    let raw_delta_px = cur_pos - ds.start_pointer_pos;
                    let (eff_delta_px, lock_hint) =
                        resolve_axis_locked_delta(raw_delta_px, &mut ds.locked_axis, shift_held);
                    let dx_mm = (eff_delta_px.x as f64) / scale;
                    let dy_mm = -(eff_delta_px.y as f64) / scale;

                    let dx_st = mm_to_stitches(dx_mm, &doc.header);
                    let dy_st = mm_to_rows(dy_mm, &doc.header);

                    let dx_st = if is_mirrored && ds.side == LineSide::Right {
                        -dx_st
                    } else {
                        dx_st
                    };

                    let new_stitches = ds.orig_line.stitches + dx_st;
                    let new_rows = if lock_rows {
                        ds.orig_line.rows
                    } else {
                        (ds.orig_line.rows + dy_st).max(0)
                    };

                    let cur_st_rows = doc
                        .elements
                        .get(ds.elem_idx)
                        .and_then(|e| e.lines(effective_side).get(ds.line_idx))
                        .map(|l| (l.stitches, l.rows));

                    let mut pill_label = None;
                    let header_copy = doc.header.clone();
                    // Closing row's horizontal stitches are auto-computed; don't push a no-op undo when only stitches changed
                    let effective_change = cur_st_rows != Some((new_stitches, new_rows))
                        && !(is_orig_closing && new_rows == 0);
                    if effective_change {
                        if !ds.undo_pushed {
                            undo.push(tr_en("Nokta sürükle", "Drag vertex"), doc);
                            ds.undo_pushed = true;
                        }
                        let is_mm_doc =
                            header_copy.input_format == stoll_kalip_editoru::model::InputFormat::Mm;
                        let endline_dists_mm = if is_mm_doc {
                            stoll_kalip_editoru::math::geometry::snapshot_endline_distances_mm(doc)
                        } else {
                            Vec::new()
                        };
                        let endline_dists: Vec<(usize, f64)> = if !is_mm_doc {
                            (0..doc.elements.len())
                                .filter(|&ei| doc.elements[ei].y_ref_line == YReferenceLine::EndLine)
                                .map(|ei| (ei, element_distance_from_top(doc, ei).0))
                                .collect()
                        } else {
                            Vec::new()
                        };
                        if let Some(el) = doc.elements.get_mut(ds.elem_idx) {
                            let elem_type = el.element_type();
                            let line_count = el.lines(effective_side).len();
                            let was_closing = ds.line_idx > 0
                                && ds.line_idx + 1 == line_count
                                && is_orig_closing;
                            if let Some(line) = el.lines_mut(effective_side).get_mut(ds.line_idx) {
                                *line = ds.orig_line.clone();
                                line.stitches = new_stitches;
                                line.rows = new_rows;
                                stoll_kalip_editoru::math::recalc_line_from_stitches_and_rows_for_side(
                                    line,
                                    &header_copy,
                                    effective_side,
                                );
                                auto_detect_line_function_in_context(
                                    line,
                                    ds.line_idx == 0,
                                    was_closing,
                                    effective_side == LineSide::Left,
                                    elem_type,
                                );
                                doc_mutated = true;
                            }
                        }
                        if doc_mutated {
                            auto_sync_closing_line_for_side(doc, ds.elem_idx, effective_side);
                            if is_mm_doc {
                                stoll_kalip_editoru::math::geometry::sync_all_endline_elements_mm(
                                    doc,
                                    &endline_dists_mm,
                                );
                            } else {
                                for (ei, dist_top) in endline_dists {
                                    sync_endline_element_y(doc, ei, dist_top);
                                }
                            }
                        }
                    }
                    if doc_mutated && is_mirrored {
                        sync_mirrored_right_lines(doc, ds.elem_idx);
                    }
                    if let Some(line) = doc
                        .elements
                        .get(ds.elem_idx)
                        .and_then(|e| e.lines(effective_side).get(ds.line_idx))
                    {
                        let func_lbl = line_function_grid_label_tr(line.function.to_id());
                        let func_part = if func_lbl.is_empty() {
                            String::new()
                        } else {
                            format!(" ({func_lbl})")
                        };
                        let show_cm_drag =
                            header_copy.density_x > 0.0 && header_copy.density_y > 0.0;
                        let w_cm = stitches_to_mm(line.stitches, &header_copy) / 10.0;
                        let h_cm = rows_to_mm(line.rows, &header_copy) / 10.0;
                        pill_label = Some(if show_cm_drag {
                            if is_en() {
                                format!(
                                    "Row {}{}{} | Height: {} rows ({:.1} cm) | Width: {:+} sts ({:+.1} cm)",
                                    ds.line_idx + 1,
                                    func_part,
                                    lock_hint,
                                    line.rows,
                                    h_cm,
                                    line.stitches,
                                    w_cm
                                )
                            } else {
                                format!(
                                    "Satır {}{}{} | Boy: {} may ({:.1} cm) | En: {:+} iğne ({:+.1} cm)",
                                    ds.line_idx + 1,
                                    func_part,
                                    lock_hint,
                                    line.rows,
                                    h_cm,
                                    line.stitches,
                                    w_cm
                                )
                            }
                        } else if is_en() {
                            format!(
                                "Row {}{}{} | Height: {} rows | Width: {:+} sts",
                                ds.line_idx + 1,
                                func_part,
                                lock_hint,
                                line.rows,
                                line.stitches
                            )
                        } else {
                            format!(
                                "Satır {}{}{} | Boy: {} may | En: {:+} iğne",
                                ds.line_idx + 1,
                                func_part,
                                lock_hint,
                                line.rows,
                                line.stitches
                            )
                        });
                    }
                    if let Some(lbl) = pill_label {
                        active_drag_pill = Some((cur_pos, lbl));
                    }
                }
                ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
            } else if !shift_held
                && self.hovered_target.is_none()
                && state.selected_rows.is_empty()
            {
                // Pan only when no line or handle is selected/hovered (prevents accidental pan while dragging handles)
                self.pan_px += response.drag_delta();
                ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
            }
        } else if (response.dragged_by(PointerButton::Middle)
            || response.dragged_by(PointerButton::Secondary))
            && self.drag_state.is_none()
            && self.hovered_target.is_none()
        {
            self.pan_px += response.drag_delta();
            ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
        }

        if doc_mutated {
            doc.dirty = true;
        }

        if response.drag_stopped() {
            self.drag_state = None;
            if let Some(ref mut mv) = self.moving_elem {
                mv.dragging = false;
            }
            self.dragging_crosshair = false;
            self.dragging_measure_end = None;
        }

        if response.hovered() && self.drag_state.is_none() && !self.dragging_crosshair && self.dragging_measure_end.is_none() {
            if self.moving_elem.is_some() {
                ui.ctx().set_cursor_icon(CursorIcon::AllScroll);
            } else if shift_held {
                ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
            } else if hover_crosshair_center || hover_measure_end.is_some() {
                ui.ctx().set_cursor_icon(CursorIcon::Grab);
            } else if let Some(t) = self.hovered_target {
                match t.kind {
                    HandleKind::VertexEnd | HandleKind::Midpoint => {
                        ui.ctx().set_cursor_icon(CursorIcon::Grab);
                    }
                    HandleKind::Edge => {
                        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                    }
                }
            }
        }

        // ── 4. Draw Shape Contours & Selection Handles ───────────────────────────
        let mut placed_num_rects: Vec<Rect> = Vec::new();
        for (ei, eg) in geom.elements.iter().enumerate() {
            if eg.hidden {
                continue;
            }
            if !state.all_elements_selected && ei != active_elem && geom.elements.len() > 1 {
                // Single-element view when user clicked an element thumbnail (shows only selected element)
                continue;
            }

            let base_color = if ei == 0 || eg.element_type == ElementType::BasicShape {
                if classic {
                    colors::CONTOUR_GREEN
                } else {
                    studio::PRIMARY_CONTOUR
                }
            } else {
                match eg.element_type {
                    ElementType::Neckline | ElementType::NecklineMarking => {
                        if classic {
                            colors::SECONDARY_YELLOW
                        } else {
                            studio::NECKLINE_COLOR
                        }
                    }
                    ElementType::Hole
                    | ElementType::HoleMarking
                    | ElementType::Opening
                    | ElementType::OpeningMarking => studio::HOLE_COLOR,
                    ElementType::Gore | ElementType::Dart => studio::GORE_COLOR,
                    _ => {
                        if classic {
                            colors::SECONDARY_YELLOW
                        } else {
                            studio::NECKLINE_COLOR
                        }
                    }
                }
            };

            // Subtle translucent fill for closed mirrored BasicShape (supports concave armholes/necklines!)
            if !classic
                && (ei == 0 || eg.element_type == ElementType::BasicShape)
                && !eg.left_polyline.is_empty()
                && !eg.right_polyline.is_empty()
            {
                let mut poly: Vec<Pos2> = eg
                    .left_polyline
                    .iter()
                    .map(|p| world_to_screen(p.x, p.y))
                    .collect();
                for p in eg.right_polyline.iter().rev() {
                    poly.push(world_to_screen(p.x, p.y));
                }
                paint_concave_polygon_fill(&painter, &poly, studio::PRIMARY_FILL);
            }

            let (left_errs, right_errs) = doc
                .elements
                .get(ei)
                .map(|el| evaluate_row_errors(el, eg))
                .unwrap_or_default();

            let (ref l_pts, ref r_pts) = projected_elems[ei];
            let sides: [(LineSide, &[SegmentSpan], &[Vec<Pos2>]); 2] = [
                (LineSide::Left, &eg.left_segments, l_pts),
                (LineSide::Right, &eg.right_segments, r_pts),
            ];

            for (side, segs, pts_list) in sides {
                let side_errs = match side {
                    LineSide::Left => &left_errs,
                    LineSide::Right => &right_errs,
                };
                for (seg, screen_pts) in segs.iter().zip(pts_list.iter()) {
                    if screen_pts.len() < 2 {
                        continue;
                    }

                    let has_err = side_errs
                        .get(seg.line_index)
                        .and_then(|o| o.as_ref())
                        .is_some();
                    let is_selected = ei == active_elem
                        && (side == active_side || (eg.mirrored && active_side == LineSide::Left))
                        && state.selected_rows.contains(&seg.line_index);
                    let is_hovered = self
                        .hovered_target
                        .map(|t| t.elem_idx == ei && t.side == side && t.line_idx == seg.line_index)
                        .unwrap_or(false);

                    let (stroke_col, stroke_w) = if has_err {
                        (colors::STATUS_ERR_RED, if is_selected { 3.2_f32 } else { 2.6_f32 })
                    } else if is_selected {
                        (studio::SELECTED_BLUE, 3.0_f32)
                    } else if is_hovered {
                        (studio::HOVER_RED, 2.5_f32)
                    } else {
                        (base_color, if ei == 0 { 2.0_f32 } else { 1.8_f32 })
                    };

                    painter.add(egui::Shape::line(
                        screen_pts.clone(),
                        Stroke::new(stroke_w, stroke_col),
                    ));

                    // Line number label with collision avoidance & outward offset on horizontal edges
                    if self.show_line_numbers && screen_pts.len() >= 2 {
                        let first_pt = *screen_pts.first().unwrap();
                        let last_pt = *screen_pts.last().unwrap();
                        let seg_px_len = first_pt.distance(last_pt);
                        // Skip duplicate mirrored horizontal center-closing label on Right side if near X=0
                        let is_horizontal = seg.delta_st.1 == 0;
                        let skip_dup_mirrored_horiz = eg.mirrored
                            && side == LineSide::Right
                            && is_horizontal
                            && seg.start_st.0.abs().min(seg.end_st.0.abs()) <= 2;

                        if seg_px_len >= 14.0 && !skip_dup_mirrored_horiz {
                            let mid = polyline_midpoint(&screen_pts);
                            let dir = last_pt - first_pt;
                            let len = dir.length().max(1.0);
                            // Normal pointing outward from shape
                            let base_pos = if is_horizontal {
                                let at_bottom = (seg.start_mm.y - eg.bounds.2).abs() < 2.0;
                                let dy_off = if at_bottom { 11.0 } else { -11.0 };
                                let dx_off = if eg.mirrored {
                                    // Place centered near X=0 for top closing line or offset cleanly
                                    0.0
                                } else {
                                    0.0
                                };
                                pos2(mid.x + dx_off, mid.y + dy_off)
                            } else {
                                // Outward perpendicular offset (left side -> -X, right side -> +X)
                                let nx = if side == LineSide::Left { -12.0 } else { 12.0 };
                                let ny = if (dir.x / len).abs() > 0.7 {
                                    if side == LineSide::Left { -6.0 } else { -6.0 }
                                } else {
                                    0.0
                                };
                                pos2(mid.x + nx, mid.y + ny)
                            };

                            let num_txt = format!("{}", seg.line_index + 1);
                            let font = bold_font(9.5);
                            let galley = painter.layout_no_wrap(
                                num_txt.clone(),
                                font,
                                if is_selected {
                                    studio::SELECTED_BLUE
                                } else {
                                    axis_text_col
                                },
                            );
                            let sz = galley.size() + vec2(4.0, 2.0);
                            let candidates = [
                                base_pos,
                                pos2(base_pos.x, base_pos.y - 12.0),
                                pos2(base_pos.x, base_pos.y + 12.0),
                            ];
                            for cand in candidates {
                                let cand_rect = Rect::from_center_size(cand, sz);
                                if rect.contains_rect(cand_rect)
                                    && !placed_num_rects.iter().any(|r| r.intersects(cand_rect))
                                {
                                    painter.galley(
                                        cand_rect.min + vec2(2.0, 1.0),
                                        galley,
                                        if is_selected {
                                            studio::SELECTED_BLUE
                                        } else {
                                            axis_text_col
                                        },
                                    );
                                    placed_num_rects.push(cand_rect);
                                    break;
                                }
                            }
                        }
                    }

                    // Draw interactive vertex & midpoint handles on selected or hovered segments
                    if is_selected || is_hovered {
                        let end_pt = *screen_pts.last().unwrap();
                        let mid_pt = polyline_midpoint(&screen_pts);

                        let end_hot = self
                            .hovered_target
                            .map(|t| {
                                t.elem_idx == ei
                                    && t.side == side
                                    && t.line_idx == seg.line_index
                                    && t.kind == HandleKind::VertexEnd
                            })
                            .unwrap_or(false)
                            || self
                                .drag_state
                                .as_ref()
                                .map(|d| {
                                    d.elem_idx == ei
                                        && d.side == side
                                        && d.line_idx == seg.line_index
                                })
                                .unwrap_or(false);

                        let mid_hot = self
                            .hovered_target
                            .map(|t| {
                                t.elem_idx == ei
                                    && t.side == side
                                    && t.line_idx == seg.line_index
                                    && t.kind == HandleKind::Midpoint
                            })
                            .unwrap_or(false);

                        // Vertex handle (r = 5px, white fill, #2563EB stroke; #EF4444 on hover/drag)
                        let v_stroke = if end_hot {
                            studio::HOVER_RED
                        } else {
                            studio::SELECTED_BLUE
                        };
                        painter.circle_filled(end_pt, 5.0, Color32::WHITE);
                        painter.circle_stroke(end_pt, 5.0, Stroke::new(2.0_f32, v_stroke));

                        // Edge midpoint handle
                        let m_stroke = if mid_hot {
                            studio::HOVER_RED
                        } else {
                            studio::SELECTED_BLUE
                        };
                        painter.circle_filled(mid_pt, 4.0, Color32::WHITE);
                        painter.circle_stroke(mid_pt, 4.0, Stroke::new(1.5_f32, m_stroke));
                    }
                }
            }

            if self.show_markers || state.table_mode.is_markers() {
                if let Some(el_doc) = doc.elements.get(ei) {
                    paint_element_markers(&painter, doc, el_doc, eg, &world_to_screen);
                }
            }
        }

        // ── 5. Dual Stitches + cm CAD Dimension Overlays ─────────────────────────
        if state.show_dimensions {
            paint_cad_dimensions(
                &painter,
                doc,
                geom,
                state,
                &world_to_screen,
                rect,
            );
        }

        // ── 6. Click / Double-click Selection, Crosshair & Dialog Launch ─────────
        if !modal_open && response.double_clicked() {
            if let Some(t) = self.hovered_target {
                let is_mirrored = doc
                    .elements
                    .get(t.elem_idx)
                    .map(|e| e.mirrored)
                    .unwrap_or(true);
                let effective_side = if is_mirrored {
                    LineSide::Left
                } else {
                    t.side
                };
                state.selected_elem = t.elem_idx;
                state.active_table_side = effective_side;
                state.table_mode = match effective_side {
                    LineSide::Left => TableMode::LeftLines,
                    LineSide::Right => TableMode::RightLines,
                };
                state.select_single_row(t.line_idx);
                state.focused_cell =
                    Some((t.line_idx, if state.show_detail_columns { 11 } else { 6 }));
                state.editing_cell = None;

                if let Some(line) = doc
                    .elements
                    .get(t.elem_idx)
                    .and_then(|e| e.lines(effective_side).get(t.line_idx))
                {
                    if line.curve.as_ref().map(|c| !c.steps.is_empty()).unwrap_or(false) {
                        state.curve_editor_req = Some(CurveEditorRequest {
                            elem_idx: t.elem_idx,
                            side: effective_side,
                            line_idx: t.line_idx,
                        });
                    } else {
                        state.line_props_req = Some(LinePropsRequest {
                            elem_idx: t.elem_idx,
                            side: effective_side,
                            line_idx: t.line_idx,
                            initial_tab: line_function_default_tab(line.function.to_id()),
                        });
                    }
                }
            } else {
                self.reset_view();
            }
        } else if !modal_open && response.clicked() {
            if let Some(t) = self.hovered_target {
                let is_mirrored = doc
                    .elements
                    .get(t.elem_idx)
                    .map(|e| e.mirrored)
                    .unwrap_or(true);
                let effective_side = if is_mirrored {
                    LineSide::Left
                } else {
                    t.side
                };
                let already_selected = state.selected_elem == t.elem_idx
                    && state.active_table_side == effective_side
                    && state.selected_rows.contains(&t.line_idx);

                if already_selected {
                    state.selected_rows.clear();
                    state.row_select_anchor = None;
                    state.focused_cell = None;
                    state.editing_cell = None;
                } else {
                    state.selected_elem = t.elem_idx;
                    state.active_table_side = effective_side;
                    state.table_mode = match effective_side {
                        LineSide::Left => TableMode::LeftLines,
                        LineSide::Right => TableMode::RightLines,
                    };
                    state.select_single_row(t.line_idx);
                    state.focused_cell = Some((t.line_idx, 2));
                    state.editing_cell = None;
                }
            } else if !shift_held {
                if let Some(click_pos) = response.interact_pointer_pos() {
                    let (wx_mm, wy_mm) = screen_to_world_mm(click_pos);
                    let on_crosshair_center = self.crosshair_world.is_some_and(|(cx, cy)| {
                        click_pos.distance(world_to_screen(cx, cy)) <= 12.0
                    });
                    if on_crosshair_center {
                        self.crosshair_world = None;
                    } else if compute_crosshair_spans(
                        geom,
                        wx_mm,
                        wy_mm,
                        (!state.all_elements_selected).then_some(state.selected_elem),
                    )
                    .is_some()
                    {
                        if self.crosshair_world.is_some() {
                            self.crosshair_world = None;
                        } else {
                            self.crosshair_world = Some((wx_mm, wy_mm));
                        }
                    }
                }
            }
        }

        // ── 7. Shift+Drag Measure Ruler & Click-Inside `+` Crosshair Overlay ─────
        if let Some(((ax, ay), (bx, by))) = self.measure_world {
            let pa = world_to_screen(ax, ay);
            let pb = world_to_screen(bx, by);
            draw_dashed_segment(&painter, pa, pb, Stroke::new(1.8_f32, studio::RULER_COLOR));
            for (idx, p) in [pa, pb].into_iter().enumerate() {
                let hot = self.dragging_measure_end == Some(idx) || hover_measure_end == Some(idx);
                let col = if hot { studio::HOVER_RED } else { studio::RULER_COLOR };
                painter.circle_filled(p, 5.0, Color32::WHITE);
                painter.circle_stroke(p, 5.0, Stroke::new(2.0_f32, col));
            }
            let dmx = bx - ax;
            let dmy = by - ay;
            let dst = mm_to_stitches(dmx, &doc.header);
            let drw = mm_to_rows(dmy, &doc.header);
            let dist_cm = (dmx * dmx + dmy * dmy).sqrt() / 10.0;
            let show_cm = doc.header.density_x > 0.0 && doc.header.density_y > 0.0;
            let lbl = if show_cm {
                if is_en() {
                    format!(
                        "Measure: dX={} sts ({:.1} cm) | dY={} rows ({:.1} cm) | L={:.1} cm",
                        dst,
                        dmx / 10.0,
                        drw,
                        dmy / 10.0,
                        dist_cm
                    )
                } else {
                    format!(
                        "Ölçüm: dX={} iğne ({:.1} cm) | dY={} may ({:.1} cm) | L={:.1} cm",
                        dst,
                        dmx / 10.0,
                        drw,
                        dmy / 10.0,
                        dist_cm
                    )
                }
            } else if is_en() {
                format!("Measure: dX={} sts | dY={} rows", dst, drw)
            } else {
                format!("Ölçüm: dX={} iğne | dY={} may", dst, drw)
            };
            paint_pill_label(
                &painter,
                pos2((pa.x + pb.x) * 0.5, (pa.y + pb.y) * 0.5 - 18.0),
                &lbl,
                studio::HUD_TEXT,
                studio::DIM_PILL_BG,
                studio::RULER_COLOR,
                rect,
            );
        }

        if let Some((cx_mm, cy_mm)) = self.crosshair_world {
            paint_inside_crosshair_ruler(
                &painter,
                doc,
                geom,
                cx_mm,
                cy_mm,
                (!state.all_elements_selected).then_some(state.selected_elem),
                hover_crosshair_center || self.dragging_crosshair,
                &world_to_screen,
                rect,
            );
        }

        // ── 8. Floating Live Drag Pill ───────────────────────────────────────────
        if let Some((cursor, lbl)) = active_drag_pill {
            paint_pill_label(
                &painter,
                pos2(cursor.x + 12.0, cursor.y - 26.0),
                &lbl,
                Color32::WHITE,
                studio::SELECTED_BLUE,
                studio::SELECTED_BLUE,
                rect,
            );
        }

        // ── 9. Top-Left Overlay Strip + Top-Right Live Cursor Readout ────────────
        self.paint_top_overlay_strip(ui, rect, doc, state, hover_pos, &screen_to_world_mm);

        if let Some(ref mv) = self.moving_elem {
            let banner_w = 500.0_f32.min(rect.width() - 24.0);
            let banner_r = Rect::from_center_size(
                pos2(rect.center().x, rect.top() + 56.0),
                vec2(banner_w, 26.0),
            );
            ui.painter().rect_filled(banner_r, CornerRadius::same(6), colors::WIN_BLUE_FILL);
            ui.painter().rect_stroke(
                banner_r,
                CornerRadius::same(6),
                Stroke::new(1.0_f32, colors::WIN_BLUE),
                StrokeKind::Inside,
            );
            let mut finish_move = false;
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(banner_r.shrink2(vec2(8.0, 2.0)))
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            );
            let pos_hint = doc
                .elements
                .get(mv.elem_idx)
                .map(|el| {
                    let (dist_top, _) = element_distance_from_top(doc, mv.elem_idx);
                    let y_val = match el.y_ref_line {
                        YReferenceLine::EndLine => format!("{}:{:.0}", tr_en("Bitiş", "End"), dist_top),
                        YReferenceLine::BaseLine => format!("{}:{:.0}", tr_en("Zemin", "Base"), el.offset_y_rows),
                    };
                    format!("  [X:{:.0} | {}]", el.offset_x_stitches, y_val)
                })
                .unwrap_or_default();
            let banner_txt = if is_en() {
                format!(
                    "Move: Element {} — Drag / Arrow keys (Shift: ±10){}",
                    mv.elem_idx + 1,
                    pos_hint
                )
            } else {
                format!(
                    "Taşıma: Eleman {} — Sürükle / Ok tuşları (Shift: ±10){}",
                    mv.elem_idx + 1,
                    pos_hint
                )
            };
            child.label(
                egui::RichText::new(banner_txt)
                    .font(bold_font(10.5))
                    .color(colors::TEXT_BLACK),
            );
            child.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button(tr_en("Bitir", "Done")).clicked() {
                    finish_move = true;
                }
            });
            if finish_move {
                self.moving_elem = None;
            }
        }

        // ── 10. Right-Click Context Menu ─────────────────────────────────────────
        response.context_menu(|ui| {
            ui.set_min_width(210.0);
            if let Some((ei, side_sign)) = self.context_target_elem {
                if ei >= 1 && ei < doc.elements.len() {
                    let el_name = doc.elements[ei].name.clone();
                    let lbl = if el_name.is_empty() {
                        if is_en() {
                            format!("Element {} — Move (Horiz / Vert)", ei + 1)
                        } else {
                            format!("Eleman {} — Taşı (Yatay / Dikey)", ei + 1)
                        }
                    } else if is_en() {
                        format!("Element {} ({}) — Move (Horiz / Vert)", ei + 1, el_name)
                    } else {
                        format!("Eleman {} ({}) — Taşı (Yatay / Dikey)", ei + 1, el_name)
                    };
                    if ui.button(lbl).clicked() {
                        let el = &doc.elements[ei];
                        self.moving_elem = Some(MovingElemState {
                            elem_idx: ei,
                            side_sign,
                            dragging: false,
                            start_pointer_pos: Pos2::ZERO,
                            locked_axis: None,
                            orig_offset_x_st: el.offset_x_stitches,
                            orig_offset_x_mm: el.offset_x_mm,
                            orig_offset_y_rows: el.offset_y_rows,
                            orig_offset_y_mm: el.offset_y_mm,
                            undo_pushed: false,
                        });
                        state.selected_elem = ei;
                        self.crosshair_world = None;
                        ui.close_menu();
                    }
                    ui.separator();
                }
            }
            if self.moving_elem.is_some()
                && ui
                    .button(tr_en("Taşımayı bitir (Esc)", "Finish moving (Esc)"))
                    .clicked()
            {
                self.moving_elem = None;
                ui.close_menu();
            }
            if ui
                .button(tr_en("Sığdır (Görünümü Sıfırla)", "Fit (Reset View)"))
                .clicked()
            {
                self.reset_view();
                ui.close_menu();
            }
            if (self.measure_world.is_some() || self.crosshair_world.is_some())
                && ui
                    .button(tr_en(
                        "Ölçümü / Artı cetvelini temizle",
                        "Clear measurement / crosshair ruler",
                    ))
                    .clicked()
            {
                self.measure_world = None;
                self.crosshair_world = None;
                ui.close_menu();
            }
            ui.separator();
            ui.checkbox(&mut self.show_grid, tr_en("Izgara", "Grid"));
            ui.checkbox(
                &mut state.show_dimensions,
                tr_en("Ölçüler (İğne + cm)", "Dimensions (Stitches + cm)"),
            );
            ui.checkbox(
                &mut self.show_line_numbers,
                tr_en("Çizgi numaraları", "Line numbers"),
            );
            ui.checkbox(&mut self.show_markers, tr_en("İşaretler", "Markers"));
            ui.checkbox(
                &mut self.show_mirror_axis,
                tr_en("Orta eksen (X=0)", "Center axis (X=0)"),
            );
        });

        doc_mutated
    }

    fn paint_top_overlay_strip(
        &mut self,
        ui: &mut Ui,
        canvas_rect: Rect,
        _doc: &FormDocument,
        state: &mut UiState,
        _hover_pos: Option<Pos2>,
        _screen_to_world_mm: &impl Fn(Pos2) -> (f64, f64),
    ) {
        let strip_rect = Rect::from_min_max(
            pos2(canvas_rect.left() + 10.0, canvas_rect.top() + 8.0),
            pos2(canvas_rect.right() - 10.0, canvas_rect.top() + 36.0),
        );

        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(strip_rect)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );

        Frame::NONE
            .fill(studio::HUD_BG)
            .stroke(Stroke::new(1.0_f32, studio::HUD_BORDER))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(Margin::symmetric(8, 3))
            .show(&mut child, |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;

                if hud_chip_button(ui, tr_en("Sığdır", "Fit"), false).clicked() {
                    self.reset_view();
                }

                ui.label(
                    egui::RichText::new(format!("{:.0}%", self.zoom * 100.0))
                        .font(bold_font(11.0))
                        .color(studio::HUD_MUTED),
                );

                ui.separator();

                if hud_chip_button(ui, tr_en("Izgara", "Grid"), self.show_grid).clicked() {
                    self.show_grid = !self.show_grid;
                }
                if hud_chip_button(ui, tr_en("Ölçüler", "Dims"), state.show_dimensions).clicked() {
                    state.show_dimensions = !state.show_dimensions;
                }
            });
    }
}

fn hud_chip_button(ui: &mut Ui, label: &str, active: bool) -> egui::Response {
    let bg = if active {
        studio::HUD_ACTIVE_BG
    } else {
        Color32::TRANSPARENT
    };
    let border = if active {
        studio::HUD_ACTIVE_BORDER
    } else {
        studio::HUD_BORDER
    };
    let text_col = if active {
        studio::SELECTED_BLUE
    } else {
        studio::HUD_TEXT
    };
    let btn = egui::Button::new(egui::RichText::new(label).font(bold_font(10.5)).color(text_col))
        .fill(bg)
        .stroke(Stroke::new(1.0_f32, border))
        .corner_radius(CornerRadius::same(4))
        .min_size(vec2(0.0, 20.0));
    ui.add(btn)
}

fn paint_cad_dimensions(
    painter: &egui::Painter,
    doc: &FormDocument,
    geom: &DocumentGeometry,
    state: &UiState,
    world_to_screen: &impl Fn(f64, f64) -> Pos2,
    canvas_rect: Rect,
) {
    // Show clean dimensions ONLY for the selected element: Başlangıç Eni, Bitiş Eni, Toplam Boy
    let Some(eg) = geom
        .elements
        .get(state.selected_elem)
        .filter(|e| !e.hidden && e.bounds.0.is_finite())
        .or_else(|| geom.elements.first().filter(|e| !e.hidden && e.bounds.0.is_finite()))
    else {
        return;
    };

    let (min_x_mm, max_x_mm, min_y_mm, max_y_mm) = eg.bounds;
    let total_h_rows = eg.total_height_rows;
    let show_cm = doc.header.density_x > 0.0 && doc.header.density_y > 0.0;
    let total_h_cm = eg.total_height_mm / 10.0;
    let poly = build_element_polygons_mm(eg, eg.element_index == 0)
        .into_iter()
        .next()
        .unwrap_or_default();

    let dim_stroke = Stroke::new(1.2_f32, studio::DIM_LINE);
    let mut placed_dim_rects: Vec<Rect> = Vec::new();
    let safe_dim_rect = Rect::from_min_max(
        pos2(canvas_rect.left() + 4.0, canvas_rect.top() + 42.0),
        pos2(canvas_rect.right() - 4.0, canvas_rect.bottom() - 4.0),
    );

    // 1. Başlangıç Eni (bottom width at min_y)
    let (bot_l_mm, bot_r_mm) = horizontal_outer_span_at_boundary(&poly, min_y_mm, 1.0)
        .unwrap_or((min_x_mm, max_x_mm));
    let bot_w_mm = (bot_r_mm - bot_l_mm).abs();
    let bot_w_st = mm_to_stitches(bot_w_mm, &doc.header);
    let bl = world_to_screen(bot_l_mm, min_y_mm);
    let br = world_to_screen(bot_r_mm, min_y_mm);
    let y_dim = (bl.y.max(br.y) + 20.0).min(canvas_rect.bottom() - 16.0);
    if (br.x - bl.x).abs() > 14.0 && bot_w_st > 0 {
        painter.line_segment([pos2(bl.x, y_dim), pos2(br.x, y_dim)], dim_stroke);
        painter.line_segment([pos2(bl.x, y_dim - 5.0), pos2(bl.x, y_dim + 5.0)], dim_stroke);
        painter.line_segment([pos2(br.x, y_dim - 5.0), pos2(br.x, y_dim + 5.0)], dim_stroke);
        let w_lbl = if show_cm {
            if is_en() {
                format!("Start Width: {} sts | {:.1} cm", bot_w_st, bot_w_mm / 10.0)
            } else {
                format!("Başlangıç Eni: {} iğne | {:.1} cm", bot_w_st, bot_w_mm / 10.0)
            }
        } else if is_en() {
            format!("Start Width: {} sts", bot_w_st)
        } else {
            format!("Başlangıç Eni: {} iğne", bot_w_st)
        };
        let r = paint_pill_label(
            painter,
            pos2((bl.x + br.x) * 0.5, y_dim),
            &w_lbl,
            studio::HUD_TEXT,
            studio::DIM_PILL_BG,
            studio::DIM_PILL_BORDER,
            safe_dim_rect,
        );
        placed_dim_rects.push(r);
    }

    // 2. Bitiş Eni (top width at max_y)
    let (top_l_mm, top_r_mm) = horizontal_outer_span_at_boundary(&poly, max_y_mm, -1.0)
        .unwrap_or((min_x_mm, max_x_mm));
    let top_w_mm = (top_r_mm - top_l_mm).abs();
    let top_w_st = mm_to_stitches(top_w_mm, &doc.header);
    if top_w_st > 0 {
        let tl = world_to_screen(top_l_mm, max_y_mm);
        let tr = world_to_screen(top_r_mm, max_y_mm);
        let y_top_dim = (tl.y.min(tr.y) - 16.0).max(safe_dim_rect.top() + 12.0);
        if (tr.x - tl.x).abs() > 14.0 {
            painter.line_segment([pos2(tl.x, y_top_dim), pos2(tr.x, y_top_dim)], dim_stroke);
            painter.line_segment([pos2(tl.x, y_top_dim - 4.0), pos2(tl.x, y_top_dim + 4.0)], dim_stroke);
            painter.line_segment([pos2(tr.x, y_top_dim - 4.0), pos2(tr.x, y_top_dim + 4.0)], dim_stroke);
            let lbl = if show_cm {
                if is_en() {
                    format!("End Width: {} sts | {:.1} cm", top_w_st, top_w_mm / 10.0)
                } else {
                    format!("Bitiş Eni: {} iğne | {:.1} cm", top_w_st, top_w_mm / 10.0)
                }
            } else if is_en() {
                format!("End Width: {} sts", top_w_st)
            } else {
                format!("Bitiş Eni: {} iğne", top_w_st)
            };
            let r = place_non_overlapping_pill(
                painter,
                &[
                    pos2((tl.x + tr.x) * 0.5, y_top_dim - 12.0),
                    pos2((tl.x + tr.x) * 0.5, y_top_dim),
                    pos2((tl.x + tr.x) * 0.5, y_top_dim + 16.0),
                ],
                &lbl,
                studio::HUD_TEXT,
                studio::DIM_PILL_BG,
                studio::DIM_PILL_BORDER,
                safe_dim_rect,
                &placed_dim_rects,
            );
            placed_dim_rects.push(r);
        }
    }

    // 3. Toplam Boy (right vertical height)
    let rt = world_to_screen(max_x_mm, max_y_mm);
    let rb = world_to_screen(max_x_mm, min_y_mm);
    let x_dim = (rt.x.max(rb.x) + 16.0).min(canvas_rect.right() - 14.0);
    if (rb.y - rt.y).abs() > 14.0 {
        painter.line_segment([pos2(x_dim, rt.y), pos2(x_dim, rb.y)], dim_stroke);
        painter.line_segment([pos2(x_dim - 5.0, rt.y), pos2(x_dim + 5.0, rt.y)], dim_stroke);
        painter.line_segment([pos2(x_dim - 5.0, rb.y), pos2(x_dim + 5.0, rb.y)], dim_stroke);
        let h_lbl = if show_cm {
            if is_en() {
                format!("Total Height: {} rows\n{:.1} cm", total_h_rows, total_h_cm)
            } else {
                format!("Toplam Boy: {} may\n{:.1} cm", total_h_rows, total_h_cm)
            }
        } else if is_en() {
            format!("Total Height: {} rows", total_h_rows)
        } else {
            format!("Toplam Boy: {} may", total_h_rows)
        };
        let galley = painter.layout_no_wrap(h_lbl, bold_font(10.5), studio::HUD_TEXT);
        let sz = galley.size() + vec2(10.0, 5.0);
        let pill_cx = (x_dim + 8.0 + sz.x * 0.5)
            .min(safe_dim_rect.right() - sz.x * 0.5 - 2.0)
            .max(safe_dim_rect.left() + sz.x * 0.5 + 2.0);
        let pill_cy = ((rt.y + rb.y) * 0.5)
            .clamp(safe_dim_rect.top() + sz.y * 0.5 + 2.0, safe_dim_rect.bottom() - sz.y * 0.5 - 2.0);
        let brect = Rect::from_center_size(pos2(pill_cx, pill_cy), sz);
        painter.rect_filled(brect, CornerRadius::same(4), studio::DIM_PILL_BG);
        painter.rect_stroke(
            brect,
            CornerRadius::same(4),
            Stroke::new(1.0_f32, studio::DIM_PILL_BORDER),
            StrokeKind::Inside,
        );
        painter.galley(brect.min + vec2(5.0, 2.5), galley, studio::HUD_TEXT);
        let _ = placed_dim_rects;
    }
}

fn place_non_overlapping_pill(
    painter: &egui::Painter,
    candidates: &[Pos2],
    text: &str,
    text_color: Color32,
    bg_color: Color32,
    border_color: Color32,
    clamp_rect: Rect,
    placed: &[Rect],
) -> Rect {
    let galley = painter.layout_no_wrap(text.to_string(), bold_font(10.5), text_color);
    let sz = galley.size() + vec2(10.0, 5.0);
    let mut chosen = candidates.first().copied().unwrap_or(clamp_rect.center());
    for &c in candidates {
        let cx = c
            .x
            .clamp(clamp_rect.left() + sz.x * 0.5 + 4.0, clamp_rect.right() - sz.x * 0.5 - 4.0);
        let cy = c
            .y
            .clamp(clamp_rect.top() + sz.y * 0.5 + 4.0, clamp_rect.bottom() - sz.y * 0.5 - 4.0);
        let probe = Rect::from_center_size(pos2(cx, cy), sz);
        if !placed.iter().any(|p| p.intersects(probe)) {
            chosen = pos2(cx, cy);
            break;
        }
    }
    paint_pill_label(
        painter,
        chosen,
        text,
        text_color,
        bg_color,
        border_color,
        clamp_rect,
    )
}

/// Compute element-aware horizontal `(x_left, x_right)` and vertical `(y_bot, y_top)` spans
/// for a crosshair at `(cx_mm, cy_mm)`:
/// - If `(cx_mm, cy_mm)` lies inside a secondary element (e.g. Neckline/Hole), measures strictly inside it.
/// - If inside Element 0 (`Ana Kesim`) outside secondary elements, clips rays at any secondary element boundary
///   so the ruler stops at cutouts instead of passing through them.
fn compute_crosshair_spans(
    geom: &DocumentGeometry,
    cx_mm: f64,
    cy_mm: f64,
    only_elem: Option<usize>,
) -> Option<((f64, f64), (f64, f64))> {
    if let Some(ei) = only_elem {
        let eg = geom.elements.get(ei).filter(|e| !e.hidden)?;
        for poly in build_element_polygons_mm(eg, ei == 0) {
            if poly.len() >= 3 && point_in_poly_mm(cx_mm, cy_mm, &poly) {
                let hx = horizontal_span_at_y(cx_mm, cy_mm, &poly)?;
                let vy = vertical_span_at_x(cx_mm, cy_mm, &poly)?;
                return Some((hx, vy));
            }
        }
        return None;
    }

    // 1. Check secondary elements first (innermost cutout wins)
    for eg in geom.elements.iter().skip(1) {
        if eg.hidden {
            continue;
        }
        for poly in build_element_polygons_mm(eg, false) {
            if poly.len() >= 3 && point_in_poly_mm(cx_mm, cy_mm, &poly) {
                let hx = horizontal_span_at_y(cx_mm, cy_mm, &poly)?;
                let vy = vertical_span_at_x(cx_mm, cy_mm, &poly)?;
                return Some((hx, vy));
            }
        }
    }

    // 2. Otherwise check primary Element 0 and clip against any secondary element boundaries
    let eg0 = geom.elements.first().filter(|e| !e.hidden)?;
    let poly0 = build_element_polygons_mm(eg0, true).into_iter().next()?;
    if poly0.len() < 3 || !point_in_poly_mm(cx_mm, cy_mm, &poly0) {
        return None;
    }
    let (mut x_left, mut x_right) = horizontal_span_at_y(cx_mm, cy_mm, &poly0)?;
    let (mut y_bot, mut y_top) = vertical_span_at_x(cx_mm, cy_mm, &poly0)?;

    for sec_eg in geom.elements.iter().skip(1) {
        if sec_eg.hidden {
            continue;
        }
        for sec_poly in build_element_polygons_mm(sec_eg, false) {
            if sec_poly.len() < 3 {
                continue;
            }
            for x in ray_crossings_horizontal(cy_mm, &sec_poly) {
                if x >= x_left && x < cx_mm {
                    x_left = x_left.max(x);
                } else if x > cx_mm && x <= x_right {
                    x_right = x_right.min(x);
                }
            }
            for y in ray_crossings_vertical(cx_mm, &sec_poly) {
                if y >= y_bot && y < cy_mm {
                    y_bot = y_bot.max(y);
                } else if y > cy_mm && y <= y_top {
                    y_top = y_top.min(y);
                }
            }
        }
    }

    Some(((x_left, x_right), (y_bot, y_top)))
}

fn paint_inside_crosshair_ruler(
    painter: &egui::Painter,
    doc: &FormDocument,
    geom: &DocumentGeometry,
    cx_mm: f64,
    cy_mm: f64,
    only_elem: Option<usize>,
    center_hot: bool,
    world_to_screen: &impl Fn(f64, f64) -> Pos2,
    canvas_rect: Rect,
) {
    let Some(((x_left, x_right), (y_bot, y_top))) =
        compute_crosshair_spans(geom, cx_mm, cy_mm, only_elem)
    else {
        return;
    };

    let cross_col = Color32::from_rgb(0x02, 0x84, 0xC7);
    let stroke = Stroke::new(1.5_f32, cross_col);

    let p_left = world_to_screen(x_left, cy_mm);
    let p_right = world_to_screen(x_right, cy_mm);
    let p_bot = world_to_screen(cx_mm, y_bot);
    let p_top = world_to_screen(cx_mm, y_top);
    let p_center = world_to_screen(cx_mm, cy_mm);

    // Horizontal & vertical crosshair lines spanning the shape (clipped at element boundaries)
    painter.line_segment([p_left, p_right], stroke);
    painter.line_segment([p_bot, p_top], stroke);

    // End ticks on shape boundary
    painter.line_segment([pos2(p_left.x, p_left.y - 4.0), pos2(p_left.x, p_left.y + 4.0)], stroke);
    painter.line_segment([pos2(p_right.x, p_right.y - 4.0), pos2(p_right.x, p_right.y + 4.0)], stroke);
    painter.line_segment([pos2(p_bot.x - 4.0, p_bot.y), pos2(p_bot.x + 4.0, p_bot.y)], stroke);
    painter.line_segment([pos2(p_top.x - 4.0, p_top.y), pos2(p_top.x + 4.0, p_top.y)], stroke);

    // Draggable `+` center handle
    let handle_col = if center_hot { studio::HOVER_RED } else { cross_col };
    painter.circle_filled(p_center, 5.5, Color32::WHITE);
    painter.circle_stroke(p_center, 5.5, Stroke::new(2.0_f32, handle_col));

    let safe_rect = Rect::from_min_max(
        pos2(canvas_rect.left() + 6.0, canvas_rect.top() + 44.0),
        pos2(canvas_rect.right() - 6.0, canvas_rect.bottom() - 6.0),
    );

    let width_mm = (x_right - x_left).abs();
    let show_cm_xhair = doc.header.density_x > 0.0 && doc.header.density_y > 0.0;
    let width_st = mm_to_stitches(width_mm, &doc.header);
    let w_lbl = if show_cm_xhair {
        if is_en() {
            format!("Width: {} sts ({:.1} cm)", width_st, width_mm / 10.0)
        } else {
            format!("En: {} iğne ({:.1} cm)", width_st, width_mm / 10.0)
        }
    } else if is_en() {
        format!("Width: {} sts", width_st)
    } else {
        format!("En: {} iğne", width_st)
    };

    // Full vertical span height from bottom boundary to top boundary (clipped at secondary elements)
    let height_mm = (y_top - y_bot).abs();
    let height_rows = mm_to_rows(height_mm, &doc.header);
    let h_lbl = if show_cm_xhair {
        if is_en() {
            format!("Height: {} rows ({:.1} cm)", height_rows, height_mm / 10.0)
        } else {
            format!("Boy: {} may ({:.1} cm)", height_rows, height_mm / 10.0)
        }
    } else if is_en() {
        format!("Height: {} rows", height_rows)
    } else {
        format!("Boy: {} may", height_rows)
    };

    let w_mid_x = (p_left.x + p_right.x) * 0.5;
    let w_rect = place_non_overlapping_pill(
        painter,
        &[
            pos2(w_mid_x, p_center.y - 18.0),
            pos2(w_mid_x, p_center.y + 18.0),
            pos2(p_right.x - 56.0, p_center.y - 18.0),
        ],
        &w_lbl,
        cross_col,
        studio::DIM_PILL_BG,
        cross_col,
        safe_rect,
        &[],
    );

    let h_mid_y = (p_top.y + p_bot.y) * 0.5;
    let _ = place_non_overlapping_pill(
        painter,
        &[
            pos2(p_center.x + 68.0, h_mid_y),
            pos2(p_center.x - 68.0, h_mid_y),
            pos2(p_center.x + 68.0, p_center.y + 22.0),
            pos2(p_center.x - 68.0, p_center.y + 22.0),
        ],
        &h_lbl,
        cross_col,
        studio::DIM_PILL_BG,
        cross_col,
        safe_rect,
        &[w_rect],
    );
}

fn build_element_polygons_mm(
    eg: &stoll_kalip_editoru::math::ElementGeometry,
    is_primary: bool,
) -> Vec<Vec<(f64, f64)>> {
    if eg.left_polyline.is_empty() && eg.right_polyline.is_empty() {
        return Vec::new();
    }
    if !is_primary {
        if let (Some(lf), Some(ll), Some(rf), Some(rl)) = (
            eg.left_polyline.first(),
            eg.left_polyline.last(),
            eg.right_polyline.first(),
            eg.right_polyline.last(),
        ) {
            let start_gap = (lf.x - rf.x).hypot(lf.y - rf.y);
            let end_gap = (ll.x - rl.x).hypot(ll.y - rl.y);
            // Off-axis secondary elements (e.g. shifted Holes/Gores with AbstandX > 0)
            // consist of two disconnected left/right loops rather than one spanning polygon.
            if start_gap > 0.5 && end_gap > 0.5 {
                let mut polys = Vec::new();
                if eg.left_polyline.len() >= 3 {
                    polys.push(eg.left_polyline.iter().map(|p| (p.x, p.y)).collect());
                }
                if eg.right_polyline.len() >= 3 {
                    polys.push(eg.right_polyline.iter().map(|p| (p.x, p.y)).collect());
                }
                if !polys.is_empty() {
                    return polys;
                }
            }
        }
    }
    if eg.left_polyline.is_empty() || eg.right_polyline.is_empty() {
        return Vec::new();
    }
    let mut poly: Vec<(f64, f64)> = eg.left_polyline.iter().map(|p| (p.x, p.y)).collect();
    for p in eg.right_polyline.iter().rev() {
        poly.push((p.x, p.y));
    }
    vec![poly]
}

fn point_in_poly_mm(x: f64, y: f64, poly: &[(f64, f64)]) -> bool {
    let n = poly.len();
    if n < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = n - 1;
    for i in 0..n {
        let (xi, yi) = poly[i];
        let (xj, yj) = poly[j];
        let intersects = ((yi > y) != (yj > y))
            && (x < (xj - xi) * (y - yi) / ((yj - yi) + 1e-18) + xi);
        if intersects {
            inside = !inside;
        }
        j = i;
    }
    inside
}

fn ray_crossings_horizontal(y: f64, poly: &[(f64, f64)]) -> Vec<f64> {
    let n = poly.len();
    let mut xs = Vec::new();
    let mut j = n - 1;
    for i in 0..n {
        let (xi, yi) = poly[i];
        let (xj, yj) = poly[j];
        if (yi <= y && yj > y) || (yj <= y && yi > y) {
            let t = (y - yi) / (yj - yi);
            xs.push(xi + t * (xj - xi));
        }
        j = i;
    }
    xs.sort_by(|a, b| a.total_cmp(b));
    xs
}

fn horizontal_span_at_y(x: f64, y: f64, poly: &[(f64, f64)]) -> Option<(f64, f64)> {
    let xs = ray_crossings_horizontal(y, poly);
    for pair in xs.chunks_exact(2) {
        if x >= pair[0] - 1e-4 && x <= pair[1] + 1e-4 {
            return Some((pair[0], pair[1]));
        }
    }
    if xs.len() >= 2 {
        Some((xs[0], *xs.last().unwrap()))
    } else {
        None
    }
}

fn horizontal_outer_span_at_boundary(
    poly: &[(f64, f64)],
    target_y: f64,
    inward_sign: f64,
) -> Option<(f64, f64)> {
    let mut poly_min_y = f64::INFINITY;
    let mut poly_max_y = f64::NEG_INFINITY;
    for &(_, y) in poly {
        poly_min_y = poly_min_y.min(y);
        poly_max_y = poly_max_y.max(y);
    }
    let span_y = (poly_max_y - poly_min_y).max(0.0);
    let y_tol = 1e-4_f64.max(span_y * 1e-6);

    let mut exact_min = f64::INFINITY;
    let mut exact_max = f64::NEG_INFINITY;
    let mut count = 0usize;
    for &(x, y) in poly {
        if (y - target_y).abs() <= y_tol {
            exact_min = exact_min.min(x);
            exact_max = exact_max.max(x);
            count += 1;
        }
    }
    if count >= 2 && (exact_max - exact_min) > 1e-4 {
        return Some((exact_min, exact_max));
    }

    let eps = (span_y * 1e-4).clamp(1e-4, 0.05);
    horizontal_outer_span_near_y(poly, target_y + inward_sign * eps)
}

#[cfg(test)]
mod hem_width_tests {
    use super::*;

    #[test]
    fn doubling_1_row_diagonal_keeps_exact_hem_width() {
        // Mirrors Yeni.shp: 200-needle hem (-333.33..+333.33 mm) at y=0,
        // immediately followed by 1-row Doubling (width 66.67 mm, height 3.33 mm -> ±266.66 mm),
        // then straight body up to y=403.33 mm.
        let poly = vec![
            (-333.33, 0.0),
            (-266.66, 3.33),
            (-266.66, 403.33),
            (266.66, 403.33),
            (266.66, 3.33),
            (333.33, 0.0),
        ];
        let (bl, br) = horizontal_outer_span_at_boundary(&poly, 0.0, 1.0).unwrap();
        assert!((bl - (-333.33)).abs() < 1e-3 && (br - 333.33).abs() < 1e-3);
        let (tl, tr) = horizontal_outer_span_at_boundary(&poly, 403.33, -1.0).unwrap();
        assert!((tl - (-266.66)).abs() < 1e-3 && (tr - 266.66).abs() < 1e-3);
    }

    #[test]
    fn pointed_bottom_falls_back_to_adaptive_epsilon() {
        let poly = vec![(0.0, 0.0), (-100.0, 200.0), (100.0, 200.0)];
        let (bl, br) = horizontal_outer_span_at_boundary(&poly, 0.0, 1.0).unwrap();
        assert!((br - bl) < 0.05);
        let (tl, tr) = horizontal_outer_span_at_boundary(&poly, 200.0, -1.0).unwrap();
        assert!((tl - (-100.0)).abs() < 1e-3 && (tr - 100.0).abs() < 1e-3);
    }
}

fn horizontal_outer_span_near_y(poly: &[(f64, f64)], y: f64) -> Option<(f64, f64)> {
    let xs = ray_crossings_horizontal(y, poly);
    if xs.len() >= 2 {
        Some((xs[0], *xs.last().unwrap()))
    } else {
        None
    }
}

fn ray_crossings_vertical(x: f64, poly: &[(f64, f64)]) -> Vec<f64> {
    let n = poly.len();
    let mut ys = Vec::new();
    let mut j = n - 1;
    for i in 0..n {
        let (xi, yi) = poly[i];
        let (xj, yj) = poly[j];
        if (xi <= x && xj > x) || (xj <= x && xi > x) {
            let t = (x - xi) / (xj - xi);
            ys.push(yi + t * (yj - yi));
        }
        j = i;
    }
    ys.sort_by(|a, b| a.total_cmp(b));
    ys
}

fn vertical_span_at_x(x: f64, y: f64, poly: &[(f64, f64)]) -> Option<(f64, f64)> {
    let ys = ray_crossings_vertical(x, poly);
    for pair in ys.chunks_exact(2) {
        if y >= pair[0] - 1e-4 && y <= pair[1] + 1e-4 {
            return Some((pair[0], pair[1]));
        }
    }
    if ys.len() >= 2 {
        Some((ys[0], *ys.last().unwrap()))
    } else {
        None
    }
}

fn paint_pill_label(
    painter: &egui::Painter,
    center: Pos2,
    text: &str,
    text_color: Color32,
    bg_color: Color32,
    border_color: Color32,
    clamp_rect: Rect,
) -> Rect {
    let galley = painter.layout_no_wrap(text.to_string(), bold_font(10.5), text_color);
    let sz = galley.size() + vec2(10.0, 5.0);
    let cx = center
        .x
        .clamp(clamp_rect.left() + sz.x * 0.5 + 4.0, clamp_rect.right() - sz.x * 0.5 - 4.0);
    let cy = center
        .y
        .clamp(clamp_rect.top() + sz.y * 0.5 + 4.0, clamp_rect.bottom() - sz.y * 0.5 - 4.0);
    let brect = Rect::from_center_size(pos2(cx, cy), sz);
    painter.rect_filled(brect, CornerRadius::same(4), bg_color);
    painter.rect_stroke(
        brect,
        CornerRadius::same(4),
        Stroke::new(1.0_f32, border_color),
        StrokeKind::Inside,
    );
    painter.galley(brect.min + vec2(5.0, 2.5), galley, text_color);
    brect
}

/// Ear-clipping triangulation fill so concave garments (armholes, necklines, waist) fill cleanly without fan artifacts.
fn paint_concave_polygon_fill(painter: &egui::Painter, raw_pts: &[Pos2], fill: Color32) {
    if raw_pts.len() < 3 {
        return;
    }
    let mut pts: Vec<Pos2> = Vec::with_capacity(raw_pts.len());
    for &p in raw_pts {
        if pts.last().map(|q| q.distance_sq(p) > 0.25).unwrap_or(true) {
            pts.push(p);
        }
    }
    if pts.len() >= 2 && pts.first().unwrap().distance_sq(*pts.last().unwrap()) <= 0.25 {
        pts.pop();
    }
    if pts.len() < 3 {
        return;
    }

    let area2: f32 = pts
        .windows(2)
        .map(|w| w[0].x * w[1].y - w[1].x * w[0].y)
        .sum::<f32>()
        + (pts.last().unwrap().x * pts[0].y - pts[0].x * pts.last().unwrap().y);
    if area2.abs() < 1.0 {
        return;
    }
    if area2 < 0.0 {
        pts.reverse();
    }

    let mut mesh = egui::Mesh::default();
    for &p in &pts {
        mesh.colored_vertex(p, fill);
    }

    let mut idx: Vec<u32> = (0..pts.len() as u32).collect();
    let mut guard = 0usize;
    let max_iter = pts.len() * pts.len() + 8;

    while idx.len() > 3 && guard < max_iter {
        guard += 1;
        let m = idx.len();
        let mut clipped = false;
        for i in 0..m {
            let i0 = idx[(i + m - 1) % m];
            let i1 = idx[i];
            let i2 = idx[(i + 1) % m];
            let a = pts[i0 as usize];
            let b = pts[i1 as usize];
            let c = pts[i2 as usize];
            let cross = (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
            if cross <= 1e-4 {
                continue;
            }
            let any_inside = idx.iter().any(|&k| {
                if k == i0 || k == i1 || k == i2 {
                    return false;
                }
                point_in_triangle(pts[k as usize], a, b, c)
            });
            if !any_inside {
                mesh.add_triangle(i0, i1, i2);
                idx.remove(i);
                clipped = true;
                break;
            }
        }
        if !clipped {
            break;
        }
    }
    if idx.len() == 3 {
        mesh.add_triangle(idx[0], idx[1], idx[2]);
    }
    if !mesh.indices.is_empty() {
        painter.add(egui::Shape::mesh(mesh));
    }
}

fn point_in_triangle(p: Pos2, a: Pos2, b: Pos2, c: Pos2) -> bool {
    let c1 = (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x);
    let c2 = (c.x - b.x) * (p.y - b.y) - (c.y - b.y) * (p.x - b.x);
    let c3 = (a.x - c.x) * (p.y - c.y) - (a.y - c.y) * (p.x - c.x);
    c1 >= -1e-4 && c2 >= -1e-4 && c3 >= -1e-4
}

fn nice_axis_step_mm(raw_step: f64) -> f64 {
    if raw_step <= 0.0 || !raw_step.is_finite() {
        return 50.0;
    }
    let exp = raw_step.log10().floor();
    let mag = 10.0_f64.powf(exp);
    let norm = raw_step / mag;
    let nice = if norm <= 1.2 {
        1.0
    } else if norm <= 2.2 {
        2.0
    } else if norm <= 5.0 {
        5.0
    } else {
        10.0
    };
    (nice * mag).max(10.0)
}

fn draw_vertical_dashed(painter: &egui::Painter, x: f32, y_top: f32, y_bot: f32, color: Color32) {
    let stroke = Stroke::new(1.1_f32, color);
    let mut y = y_top;
    while y < y_bot {
        let end = (y + 8.0).min(y_bot);
        painter.line_segment([pos2(x, y), pos2(x, end)], stroke);
        y += 14.0;
    }
}

fn draw_dashed_segment(painter: &egui::Painter, a: Pos2, b: Pos2, stroke: Stroke) {
    let delta = b - a;
    let len = delta.length();
    if len < 1.0 {
        return;
    }
    let dir = delta / len;
    let mut t = 0.0;
    while t < len {
        let t2 = (t + 6.0).min(len);
        painter.line_segment([a + dir * t, a + dir * t2], stroke);
        t += 10.0;
    }
}

fn polyline_midpoint(pts: &[Pos2]) -> Pos2 {
    if pts.is_empty() {
        return Pos2::ZERO;
    }
    if pts.len() == 1 {
        return pts[0];
    }
    let first = pts.first().unwrap();
    let last = pts.last().unwrap();
    pos2((first.x + last.x) * 0.5, (first.y + last.y) * 0.5)
}

fn paint_element_markers(
    painter: &egui::Painter,
    doc: &FormDocument,
    el_doc: &stoll_kalip_editoru::model::ShapeElement,
    eg: &stoll_kalip_editoru::math::ElementGeometry,
    world_to_screen: &impl Fn(f64, f64) -> Pos2,
) {
    let marker_col = Color32::from_rgb(0xD9, 0x77, 0x06);
    let marker_border = Color32::WHITE;

    let draw_diamond = |p: Pos2| {
        let r = 4.5;
        let pts = vec![
            pos2(p.x, p.y - r),
            pos2(p.x + r, p.y),
            pos2(p.x, p.y + r),
            pos2(p.x - r, p.y),
        ];
        painter.add(egui::Shape::convex_polygon(
            pts,
            marker_col,
            Stroke::new(1.2_f32, marker_border),
        ));
    };

    for pts in [&el_doc.left_points, &el_doc.right_points] {
        for pt in pts {
            for off in &pt.offsets {
                let wx = eg.origin_mm.x + stitches_to_mm(off.x, &doc.header);
                let wy = eg.origin_mm.y + rows_to_mm(off.y, &doc.header);
                draw_diamond(world_to_screen(wx, wy));
            }
        }
    }

    let paint_side_line_markers = |lines: &[LineSegment], segs: &[SegmentSpan], mirror_x: bool| {
        for (line, seg) in lines.iter().zip(segs.iter()) {
            for pt in &line.points {
                let has_mod = pt
                    .modules
                    .iter()
                    .any(|m| m.id != "{00000000-0000-0000-0000-000000000000}" && !m.id.is_empty());
                let has_off = pt.offsets.iter().any(|o| o.x != 0 || o.y != 0);
                if !has_mod && !has_off {
                    continue;
                }
                let anchor = if pt.index == 0 {
                    (seg.start_mm.x, seg.start_mm.y)
                } else {
                    (seg.end_mm.x, seg.end_mm.y)
                };
                let (raw_ox, oy) = pt.offsets.first().map(|o| (o.x, o.y)).unwrap_or((0, 0));
                let ox = if mirror_x { -raw_ox } else { raw_ox };
                let wx = anchor.0 + stitches_to_mm(ox, &doc.header);
                let wy = anchor.1 + rows_to_mm(oy, &doc.header);
                draw_diamond(world_to_screen(wx, wy));
            }
        }
    };

    paint_side_line_markers(&el_doc.left_lines, &eg.left_segments, false);
    if el_doc.right_lines.is_empty() && el_doc.mirrored && !eg.right_segments.is_empty() {
        paint_side_line_markers(&el_doc.left_lines, &eg.right_segments, true);
    } else {
        paint_side_line_markers(&el_doc.right_lines, &eg.right_segments, false);
    }
}

fn dist_to_polyline(p: Pos2, pts: &[Pos2]) -> f32 {
    let mut best = f32::INFINITY;
    for w in pts.windows(2) {
        let d = dist_to_segment(p, w[0], w[1]);
        if d < best {
            best = d;
        }
    }
    best
}

fn dist_to_segment(p: Pos2, a: Pos2, b: Pos2) -> f32 {
    let ab = b - a;
    let len_sq = ab.length_sq();
    if len_sq < 1e-6 {
        return p.distance(a);
    }
    let t = ((p - a).dot(ab) / len_sq).clamp(0.0, 1.0);
    let proj = a + ab * t;
    p.distance(proj)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crosshair_polygon_spans_are_exact() {
        // Symmetric sweater body: width 400mm at y=0..200, narrowing to 240mm at y=400
        let poly = vec![
            (-200.0, 0.0),
            (-200.0, 200.0),
            (-120.0, 400.0),
            (120.0, 400.0),
            (200.0, 200.0),
            (200.0, 0.0),
        ];
        assert!(point_in_poly_mm(0.0, 100.0, &poly));
        assert!(point_in_poly_mm(-50.0, 300.0, &poly));
        assert!(!point_in_poly_mm(-190.0, 350.0, &poly));

        let (xl, xr) = horizontal_span_at_y(0.0, 100.0, &poly).unwrap();
        assert!((xl - (-200.0)).abs() < 1e-6 && (xr - 200.0).abs() < 1e-6);

        let (xl2, xr2) = horizontal_span_at_y(10.0, 300.0, &poly).unwrap();
        assert!((xl2 - (-160.0)).abs() < 1e-6 && (xr2 - 160.0).abs() < 1e-6);

        let (yb, yt) = vertical_span_at_x(0.0, 150.0, &poly).unwrap();
        assert!(yb.abs() < 1e-6 && (yt - 400.0).abs() < 1e-6);
    }
}
