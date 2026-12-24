use egui::{
    pos2, vec2, Align2, Color32, CornerRadius, Frame, Key, Margin, PointerButton, Pos2, Rect,
    Sense, Stroke, StrokeKind, Ui,
};

use stoll_kalip_editoru::i18n::{is_en, tr_en};
use stoll_kalip_editoru::io::{load_form_curve, save_form_curve};
use stoll_kalip_editoru::math::{
    apply_curve_to_line, auto_detect_line_function_in_context, auto_sync_closing_line_for_side,
    check_curve_feasibility, curve_steps_sum_slice, detect_curve_formula_from_steps,
    detect_even_courses_from_steps, element_distance_from_top,
    generate_curve_steps, generate_curve_steps_with_row_multiple, normalize_curve_groups, recalc_line_from_stitches_and_rows_for_side,
    resample_user_curve, resolve_curve_module_widths, sync_endline_element_y,
    sync_mirrored_right_lines, CourseParityMode, CurveGenParams, CurveStepDrive,
};
use stoll_kalip_editoru::model::{
    compute_curve_steps_hash, CurveData, CurveEditorMeta, CurveForm, CurveStep, ElementType,
    FormDocument, Guidelines, KanteChildSlot, LineFunction, LineSegment, LineSide, UndoStack,
    YReferenceLine,
};

use crate::ui::icons::{paint_icon, IconKind};
use crate::ui::theme::{
    apply_pristine_zero_guard, bold_font, colors, cycle_combo_on_wheel, grid_border_color, regular_font, win32_button,
    win32_checkbox, win32_combo_scope, win32_numeric_text_edit, win32_radio,
};
use crate::ui::{CurveEditorRequest, LinePropsRequest, UiState};

/// Active step-driving axis in Curve Editor (`En basamak` vs `Boy basamak`, mutually exclusive).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StepAxisMode {
    Width,
    Height,
}

/// Modal `Çizgi editörü` (`DIALOG 4265`) for editing `[Kurve]` / `[KurvenLinie]` curve steps
/// with exact Stoll formulas (`Line`, `J-Curve`, `S-Curve`, `Reverse J-Curve`, `User Curve`),
/// `.FormCurve` load/save, multi-row grouping, and live 2D staircase plot.
#[derive(Debug, Clone)]
pub struct CurveEditorDialogState {
    active_req: Option<CurveEditorRequest>,
    orig_form: CurveForm,
    orig_steps: Vec<CurveStep>,
    pub curve_form: CurveForm,
    /// Active formula preset currently driving Row 2 parameters (`None` = manual `UserCurve`).
    pub active_formula: Option<CurveForm>,
    /// Active UI preset state for `Ters J eğrisi` (stored as `UserCurve` for Stoll `.shp` parity).
    pub reverse_j_active: bool,
    /// False when opened on a line that has NO `[Kurve]` yet until user clicks a formula or edits steps.
    pub has_chosen_formula: bool,
    /// True when the line already had a non-empty `[Kurve]` when the dialog opened (or after committing).
    had_initial_curve: bool,
    pub steps: Vec<CurveStep>,
    /// Target `(NadelZahl, Reihen)` of the parent `[Kante]`.
    pub target_dx: i32,
    pub target_dy: i32,
    /// Original `(NadelZahl, Reihen)` when the dialog opened (or after last `Uygula`)
    /// so the status bar shows live `Değişim: Boy +X | En +Y` for both row & header edits.
    initial_dx: i32,
    initial_dy: i32,
    /// Whether the parent line is a widening line (controls whether `En ---` edits `widening_width`).
    pub is_widening: bool,
    /// Mutually exclusive step-axis selector (`En basamak` vs `Boy basamak`).
    step_axis_mode: StepAxisMode,
    /// Horizontal step magnitude (`1..=99`) used when `step_axis_mode == StepAxisMode::Width`.
    pub step_x_mag: i32,
    /// Vertical step magnitude (`1..=99`) used when `step_axis_mode == StepAxisMode::Height`.
    pub step_y_mag: i32,
    /// `☑ Çift May` — even-course curve stepping (kept in sync with `row_multiple == 2`).
    pub even_courses: bool,
    /// `May Katı` (`1` = serbest/`-`, `2` = Çift May, `3..=99` = Çelik / çoklu örgü raporu).
    pub row_multiple: i32,
    /// `☑ Tek Sistem` — right side even courses, left side odd courses (1 course offset).
    pub single_system: bool,
    /// `Min May` (`0` = `-` disabled, `1..=9` = minimum vertical step height).
    pub min_step_height: i32,
    /// `J` / `Ters J` curvature depth (`-1` = Yumuşak, `0` = Normal, `1` = Derin, `2` = Çok Derin).
    pub j_depth: i32,
    /// Interactive normalized spline control points `(u, v)` in `(0, 1) x [0, 1]`.
    pub control_points: Vec<(f64, f64)>,
    dragging_ctrl_idx: Option<usize>,
    orig_single_system: bool,
    /// Preserved step-level module widths `(MindernBreite, ZunehmenBreite, AusblendenBreite)`.
    pub default_widths: (i32, i32, i32),
    /// Multi-row selection (`0`-based, sorted & deduplicated) for Delete / Copy / Group (`DLG-10`).
    pub selected_steps: Vec<usize>,
    /// Anchor row for `Shift+Click` and click-drag range selection.
    anchor_step: Option<usize>,
    /// Active click-drag selection anchor on the leftmost row-selector gutter.
    row_drag_selecting: Option<usize>,
    /// Focused `(row, col)` cell in the step matrix (`col` `0..=7`).
    focused_cell: Option<(usize, usize)>,
    /// Active inline cell editor `(row, col, buffer)`.
    editing_cell: Option<(usize, usize, String)>,
    /// True while active cell edit buffer has not yet received modifying input.
    editing_pristine: bool,
    /// Internal clipboard for multi-row copy/paste steps.
    pub copied_steps: Vec<CurveStep>,
    /// Live canvas zoom & pan.
    pub plot_zoom: f32,
    pub plot_pan: egui::Vec2,
    /// Hovered step index on the live 2D plot.
    hovered_plot_step: Option<usize>,
    /// Transient inline notice inside Curve Editor (e.g. `.crv` loaded/saved).
    pub notice: Option<(String, bool)>,
    /// Incremented whenever the dialog opens for a new request (resets toolbar text edit state).
    open_gen: u64,
    /// Incremented whenever `steps` are replaced/reordered outside cell editing (prevents stale egui IDs).
    table_gen: u64,
    /// Tracks whether `LinePropsDialog` was open on the previous frame so closing it refreshes `default_widths`.
    prev_line_props_open: bool,
    /// Remembered OS window position & size across close/reopen.
    saved_vp_pos: Option<Pos2>,
    saved_vp_size: Option<egui::Vec2>,
    /// Frozen initial position & size for the current open session (prevents SetWindowPos jitter loop!).
    vp_open_pos: Option<Pos2>,
    vp_open_size: Option<egui::Vec2>,
    vp_just_opened: bool,
    vp_owner_attached: bool,
    last_vp_always_on_top: Option<bool>,
    /// User-customized row height (via Ctrl + Mouse Wheel), persisted in `settings.ini`.
    curve_row_height: Option<f32>,
    /// Bold cell values toggle synced from `settings.ini`.
    bold_grid_values: bool,
}

impl Default for CurveEditorDialogState {
    fn default() -> Self {
        Self {
            active_req: None,
            orig_form: CurveForm::Line,
            orig_steps: Vec::new(),
            curve_form: CurveForm::Line,
            active_formula: None,
            reverse_j_active: false,
            has_chosen_formula: false,
            had_initial_curve: false,
            steps: Vec::new(),
            target_dx: 0,
            target_dy: 0,
            initial_dx: 0,
            initial_dy: 0,
            is_widening: false,
            step_axis_mode: StepAxisMode::Width,
            step_x_mag: 1,
            step_y_mag: 2,
            even_courses: false,
            row_multiple: 1,
            single_system: false,
            min_step_height: 0,
            j_depth: 0,
            control_points: Vec::new(),
            dragging_ctrl_idx: None,
            orig_single_system: false,
            default_widths: (0, 0, 0),
            selected_steps: Vec::new(),
            anchor_step: None,
            row_drag_selecting: None,
            focused_cell: None,
            editing_cell: None,
            editing_pristine: false,
            copied_steps: Vec::new(),
            plot_zoom: 1.0,
            plot_pan: egui::Vec2::ZERO,
            hovered_plot_step: None,
            notice: None,
            open_gen: 0,
            table_gen: 0,
            prev_line_props_open: false,
            saved_vp_pos: None,
            saved_vp_size: None,
            vp_open_pos: None,
            vp_open_size: None,
            vp_just_opened: false,
            vp_owner_attached: false,
            last_vp_always_on_top: None,
            curve_row_height: None,
            bold_grid_values: false,
        }
    }
}

impl CurveEditorDialogState {
    fn primary_step(&self) -> Option<usize> {
        self.selected_steps.first().copied()
    }

    fn select_single(&mut self, idx: usize) {
        self.selected_steps.clear();
        self.selected_steps.push(idx);
        self.anchor_step = Some(idx);
    }

    fn toggle_step_selection(&mut self, idx: usize) {
        if let Some(pos) = self.selected_steps.iter().position(|&x| x == idx) {
            if self.selected_steps.len() > 1 {
                self.selected_steps.remove(pos);
            }
        } else {
            self.selected_steps.push(idx);
            self.selected_steps.sort_unstable();
        }
        self.anchor_step = Some(idx);
    }

    fn active_curve_label(&self) -> &'static str {
        if !self.has_chosen_formula {
            tr_en("Seçilmedi", "Not selected")
        } else if self.reverse_j_active {
            tr_en("Ters J-eğrisi", "Reverse J-curve")
        } else {
            match self.curve_form {
                CurveForm::Line => tr_en("Düz çizgi", "Straight line"),
                CurveForm::Step => tr_en("Basamak", "Step"),
                CurveForm::JCurve => tr_en("J-eğrisi", "J-curve"),
                CurveForm::SCurve => tr_en("S-eğrisi", "S-curve"),
                CurveForm::UserCurve => tr_en("Kullanıcı eğrisi", "User curve"),
            }
        }
    }

    fn effective_stoll_curve_form(&self) -> CurveForm {
        let uses_custom_stepping = self.reverse_j_active
            || self.even_courses
            || self.row_multiple >= 2
            || self.single_system
            || self.min_step_height > 0
            || self.step_axis_mode == StepAxisMode::Height
            || self.step_x_mag != 1
            || !self.control_points.is_empty()
            || self.j_depth != 0;
        if uses_custom_stepping {
            CurveForm::UserCurve
        } else {
            self.curve_form
        }
    }

    fn has_pending_changes(&self) -> bool {
        if !self.had_initial_curve {
            self.has_chosen_formula
        } else {
            self.effective_stoll_curve_form() != self.orig_form
                || self.steps != self.orig_steps
                || self.single_system != self.orig_single_system
        }
    }

    /// Commit any in-progress inline cell edit before toolbar actions or dialog apply.
    fn flush_active_edit(&mut self) {
        if let Some((row_i, col_i, buf)) = self.editing_cell.take() {
            self.apply_cell_edit(row_i, col_i, &buf);
            self.editing_pristine = false;
        }
    }

    fn apply_cell_edit(&mut self, row_i: usize, col_i: usize, raw_text: &str) {
        let Some(parsed) = raw_text.trim().parse::<i32>().ok() else {
            return;
        };
        if row_i >= self.steps.len() {
            return;
        }
        let mut changed = false;
        match col_i {
            1 => {
                // Faktör Gruplandırılmış (`group_factor` stored on first row of group; `0` on continuation rows)
                let v = parsed.clamp(1, 99);
                let gid = self.steps[row_i].group_tag_id;
                if gid > 0 {
                    let cur_gf = self
                        .steps
                        .iter()
                        .filter(|s| s.group_tag_id == gid)
                        .map(|s| s.group_factor)
                        .max()
                        .unwrap_or(1);
                    if cur_gf != v {
                        let mut first = true;
                        for s in &mut self.steps {
                            if s.group_tag_id == gid {
                                s.group_factor = if first { v } else { 0 };
                                first = false;
                            }
                        }
                        changed = true;
                    }
                } else if self.steps[row_i].group_factor != v {
                    self.steps[row_i].group_factor = v;
                    changed = true;
                }
            }
            2 => {
                // Grup (`group_tag_id`)
                let v = parsed.clamp(0, 99);
                if self.steps[row_i].group_tag_id != v {
                    self.steps[row_i].group_tag_id = v;
                    if v == 0 {
                        self.steps[row_i].group_factor = 1;
                    } else {
                        let existing_gf = self
                            .steps
                            .iter()
                            .enumerate()
                            .filter(|&(idx, s)| idx != row_i && s.group_tag_id == v)
                            .map(|(_, s)| s.group_factor)
                            .max();
                        if let Some(gf) = existing_gf {
                            self.steps[row_i].group_factor = gf.max(2);
                        } else {
                            self.steps[row_i].group_factor = self.steps[row_i].group_factor.max(2);
                        }
                        normalize_curve_groups(&mut self.steps);
                    }
                    changed = true;
                }
            }
            3 => {
                // Boy Basamak (`step_height`)
                let v = parsed.clamp(-999, 999);
                if self.steps[row_i].step_height != v {
                    self.steps[row_i].step_height = v;
                    changed = true;
                }
            }
            4 => {
                // En Basamak (`step_width`)
                let v = parsed.clamp(-999, 999);
                if self.steps[row_i].step_width != v {
                    self.steps[row_i].step_width = v;
                    changed = true;
                }
            }
            5 => {
                // Faktör (`factor >= 1`)
                let v = parsed.clamp(1, 999);
                if self.steps[row_i].factor != v {
                    self.steps[row_i].factor = v;
                    changed = true;
                }
            }
            6 => {
                // En --- / En +++
                let v = parsed.clamp(0, 999);
                let width_ref = if self.is_widening {
                    &mut self.steps[row_i].widening_width
                } else {
                    &mut self.steps[row_i].narrowing_width
                };
                if *width_ref != v {
                    *width_ref = v;
                    changed = true;
                }
            }
            7 => {
                // En \\\ (`fade_out_width`)
                let v = parsed.clamp(0, 999);
                if self.steps[row_i].fade_out_width != v {
                    self.steps[row_i].fade_out_width = v;
                    changed = true;
                }
            }
            _ => {}
        }
        if changed {
            self.has_chosen_formula = true;
            self.active_formula = None;
            self.curve_form = CurveForm::UserCurve;
            self.reverse_j_active = false;
        }
    }

    fn effective_default_widths(
        line: &LineSegment,
        elem_type: ElementType,
        row_idx: usize,
        total_rows: usize,
        side: LineSide,
        guidelines: &Guidelines,
    ) -> (i32, i32, i32) {
        let mut probe = line.clone();
        if probe.function == LineFunction::None && !probe.user_set_function {
            let is_closing = row_idx > 0
                && row_idx + 1 == total_rows
                && probe.rows == 0
                && probe.default_widening == 1;
            auto_detect_line_function_in_context(
                &mut probe,
                row_idx == 0,
                is_closing,
                side == LineSide::Left,
                elem_type,
            );
        }
        resolve_curve_module_widths(
            &probe,
            guidelines.std_narrow_w,
            guidelines.std_widen_w,
            guidelines.std_fadeout_w,
        )
    }

    fn apply_detected_formula_state(
        &mut self,
        c: &CurveData,
        side: LineSide,
        single_sys_hint: bool,
        saved_meta: Option<&CurveEditorMeta>,
    ) {
        if let Some(m) = saved_meta {
            if compute_curve_steps_hash(&self.steps) == m.steps_hash {
                self.curve_form = m.form;
                self.active_formula = if m.form == CurveForm::UserCurve && !m.reverse_j {
                    None
                } else {
                    Some(m.form)
                };
                self.reverse_j_active = m.reverse_j;
                self.step_axis_mode = if m.drive_by_height {
                    StepAxisMode::Height
                } else {
                    StepAxisMode::Width
                };
                self.step_x_mag = m.step_x_mag.clamp(1, 99);
                self.step_y_mag = m.step_y_mag.clamp(1, 99);
                let rm = m.row_multiple.max(if m.even_courses { 2 } else { 1 }).clamp(1, 99);
                self.row_multiple = rm;
                self.even_courses = rm == 2 || m.even_courses;
                self.single_system = m.single_system || single_sys_hint;
                self.min_step_height = m.min_step_height.clamp(0, 99);
                self.j_depth = m.j_depth.clamp(-1, 2);
                self.control_points = m.control_points.clone();
                self.dragging_ctrl_idx = None;
                return;
            }
        }
        self.j_depth = 0;
        self.control_points.clear();
        self.dragging_ctrl_idx = None;
        if let Some(det) = detect_curve_formula_from_steps(c, side, single_sys_hint) {
            self.curve_form = det.form;
            self.active_formula = Some(det.form);
            self.reverse_j_active = det.reverse_j;
            self.step_axis_mode = match det.step_drive {
                CurveStepDrive::ByWidth => StepAxisMode::Width,
                CurveStepDrive::ByHeight => StepAxisMode::Height,
            };
            self.step_x_mag = det.step_x_mag.clamp(1, 99);
            self.step_y_mag = det.step_y_mag.clamp(1, 99);
            self.even_courses = det.even_courses;
            self.row_multiple = if det.even_courses { 2 } else { 1 };
            self.single_system = det.single_system || single_sys_hint;
            self.min_step_height = det.min_step_height;
        } else {
            self.curve_form = CurveForm::UserCurve;
            self.active_formula = None;
            self.reverse_j_active = false;
            self.even_courses = detect_even_courses_from_steps(&self.steps, single_sys_hint);
            self.row_multiple = if self.even_courses { 2 } else { 1 };
            self.step_y_mag = if self.even_courses { 2 } else { 1 };
            let mut dx_counts: std::collections::HashMap<i32, i32> = std::collections::HashMap::new();
            for s in &self.steps {
                if s.step_width != 0 {
                    *dx_counts.entry(s.step_width.abs()).or_insert(0) += s.factor.max(1);
                }
            }
            self.step_x_mag = dx_counts
                .into_iter()
                .max_by_key(|&(k, cnt)| (cnt, k))
                .map(|(k, _)| k)
                .unwrap_or(self.step_x_mag.max(1))
                .clamp(1, 99);
        }
    }

    fn format_step_cell(&self, row_i: usize, col_i: usize) -> String {
        let Some(st) = self.steps.get(row_i) else {
            return String::new();
        };
        match col_i {
            0 => format!("{}", row_i + 1),
            1 => {
                if st.group_tag_id > 0 && st.group_factor == 0 {
                    String::new()
                } else {
                    st.group_factor.to_string()
                }
            }
            2 => st.group_tag_id.to_string(),
            3 => st.step_height.to_string(),
            4 => st.step_width.to_string(),
            5 => st.factor.to_string(),
            6 => {
                if self.is_widening {
                    st.widening_width.to_string()
                } else {
                    st.narrowing_width.to_string()
                }
            }
            7 => st.fade_out_width.to_string(),
            _ => String::new(),
        }
    }

    /// Render `Çizgi editörü` (`DIALOG 4265`) when `state.curve_editor_req` is `Some`.
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        doc: &mut FormDocument,
        undo: &mut UndoStack,
        state: &mut UiState,
    ) {
        let Some(req) = state.curve_editor_req else {
            self.active_req = None;
            return;
        };

        if self.active_req != Some(req) {
            if let Some((line, elem_type, total_rows)) = doc
                .elements
                .get(req.elem_idx)
                .and_then(|e| e.lines(req.side).get(req.line_idx).map(|l| (l, e.element_type(), e.lines(req.side).len())))
            {
                self.active_req = Some(req);
                self.open_gen = self.open_gen.wrapping_add(1);
                self.table_gen = self.table_gen.wrapping_add(1);
                // Keep position/size in RAM for the current session; on first open after app start,
                // center Curve Editor over the main Kalıp Editörü window.
                self.vp_open_size = self.saved_vp_size;
                self.vp_open_pos = self.saved_vp_pos.or_else(|| {
                    ctx.input(|i| i.viewport().outer_rect).map(|main_r| {
                        let sz = self.vp_open_size.unwrap_or_else(|| vec2(860.0, 560.0));
                        pos2(
                            (main_r.center().x - sz.x * 0.5).round(),
                            (main_r.center().y - sz.y * 0.5).round(),
                        )
                    })
                });
                self.vp_just_opened = true;
                self.vp_owner_attached = false;
                self.last_vp_always_on_top = None;
                self.target_dx = line.stitches;
                self.target_dy = line.rows;
                self.initial_dx = line.stitches;
                self.initial_dy = line.rows;
                self.is_widening = line.function == LineFunction::Widening;
                self.default_widths = Self::effective_default_widths(
                    line,
                    elem_type,
                    req.line_idx,
                    total_rows,
                    req.side,
                    &doc.guidelines,
                );
                self.even_courses = state.user_settings.default_even_courses;
                self.row_multiple = if self.even_courses { 2 } else { 1 };
                self.single_system = line.single_system_curve;
                self.min_step_height = 0;
                self.orig_single_system = self.single_system;
                self.step_axis_mode = StepAxisMode::Width;
                self.step_y_mag = if self.even_courses { 2 } else { 1 };
                self.reverse_j_active = false;
                self.editing_cell = None;
                self.editing_pristine = false;
                self.row_drag_selecting = None;
                self.plot_zoom = 1.0;
                self.plot_pan = egui::Vec2::ZERO;
                self.hovered_plot_step = None;
                self.notice = None;

                if let Some(ref c) = line.curve.as_ref().filter(|c| !c.steps.is_empty()) {
                    self.had_initial_curve = true;
                    self.has_chosen_formula = true;
                    self.steps = c.steps.clone();
                    normalize_curve_groups(&mut self.steps);
                    self.apply_detected_formula_state(
                        c,
                        req.side,
                        line.single_system_curve,
                        line.curve_meta.as_ref(),
                    );
                } else {
                    self.had_initial_curve = false;
                    self.has_chosen_formula = true;
                    self.curve_form = CurveForm::Line;
                    self.active_formula = Some(CurveForm::Line);
                    self.j_depth = 0;
                    self.control_points.clear();
                    // Only reuse `line.step_x` when the straight line was actually stepped (`step_factor > 1`);
                    // unstepped single-segment lines store `step_x == stitches`, which would collapse curves to 1 step.
                    self.step_x_mag = if line.step_factor > 1 && line.step_x != 0 {
                        line.step_x.abs().clamp(1, 99)
                    } else {
                        1
                    };
                    let (nw, ww, fw) = self.default_widths;
                    self.steps = generate_curve_steps(&CurveGenParams {
                        curve_form: self.curve_form,
                        total_dx: self.target_dx,
                        total_dy: self.target_dy,
                        step_x: if self.target_dx < 0 {
                            -self.step_x_mag
                        } else {
                            self.step_x_mag
                        },
                        step_y: if self.target_dy < 0 {
                            -self.step_y_mag
                        } else {
                            self.step_y_mag
                        },
                        narrowing_width: nw,
                        widening_width: ww,
                        fade_out_width: fw,
                        parity_mode: self.parity_mode(req.side),
                        step_drive: self.step_drive(),
                        reverse_j: false,
                        min_step_height: self.min_step_height,
                        j_depth: self.j_depth,
                        control_points: self.control_points.clone(),
                    });
                }
                self.orig_form = self.effective_stoll_curve_form();
                self.orig_steps = self.steps.clone();
                self.selected_steps.clear();
                if !self.steps.is_empty() {
                    self.selected_steps.push(0);
                    self.anchor_step = Some(0);
                    self.focused_cell = Some((0, 1));
                } else {
                    self.anchor_step = None;
                    self.focused_cell = None;
                }
            } else {
                state.curve_editor_req = None;
                self.active_req = None;
                return;
            }
        }

        let line_props_open_now = state.line_props_req.is_some();
        self.curve_row_height = state.user_settings.curve_row_height;
        self.bold_grid_values = state.user_settings.bold_grid_values;
        let prev_curve_rh = self.curve_row_height;
        if self.prev_line_props_open && !line_props_open_now {
            if let Some((line, elem_type, total_rows)) = doc
                .elements
                .get(req.elem_idx)
                .and_then(|e| e.lines(req.side).get(req.line_idx).map(|l| (l, e.element_type(), e.lines(req.side).len())))
            {
                self.is_widening = line.function == LineFunction::Widening;
                self.default_widths = Self::effective_default_widths(
                    line,
                    elem_type,
                    req.line_idx,
                    total_rows,
                    req.side,
                    &doc.guidelines,
                );
            }
        }
        self.prev_line_props_open = line_props_open_now;

        let side_lbl = match req.side {
            LineSide::Left => tr_en("Sol", "Left"),
            LineSide::Right => tr_en("Sağ", "Right"),
        };
        let title = format!(
            "{} - {} No.: {} ({} - dX: {}, dY: {})",
            tr_en("Çizgi editörü", "Line editor"),
            side_lbl,
            req.line_idx + 1,
            self.active_curve_label(),
            self.target_dx,
            self.target_dy
        );

        let was_editing_cell = self.editing_cell.is_some();
        let mut do_apply = false;
        let mut do_close = !was_editing_cell
            && !line_props_open_now
            && !ctx.wants_keyboard_input()
            && ctx.input(|i| i.key_pressed(Key::Escape));
        let mut open_props_after = false;

        let screen_sz = ctx.screen_rect().size();
        let def_w = 880.0_f32.min((screen_sz.x - 24.0).max(680.0));
        let def_h = 560.0_f32.min((screen_sz.y - 24.0).max(440.0));
        let min_w = 540.0_f32.min(def_w);
        let min_h = 360.0_f32.min(def_h);
        let center = ctx.screen_rect().center();
        let def_pos = pos2(
            (center.x - def_w * 0.5).max(8.0),
            (center.y - def_h * 0.5).max(8.0),
        );

        let use_embedded =
            cfg!(test) || std::env::var_os("KALIPEDITOR_CAPTURE_DIR").is_some();

        if use_embedded {
            let win_id = egui::Id::new("curve_editor_modal");
            let cur_pos = crate::ui::theme::modal_window_pos(ctx, win_id, def_pos);
            egui::Window::new(&title)
                .id(win_id)
                .title_bar(false)
                .collapsible(false)
                .movable(false)
                .current_pos(cur_pos)
                .resizable(true)
                .default_size(vec2(def_w, def_h))
                .min_size(vec2(min_w, min_h))
                .frame(
                    Frame::NONE
                        .fill(colors::CHROME_BG)
                        .stroke(Stroke::new(1.0_f32, colors::BORDER_DARK))
                        .inner_margin(Margin::ZERO),
                )
                .show(ctx, |ui| {
                    ui.spacing_mut().item_spacing = vec2(6.0, 0.0);
                    if paint_win32_curve_titlebar(ui, &title, win_id, def_pos) {
                        do_close = true;
                    }
                    Frame::NONE
                        .fill(colors::CHROME_BG)
                        .inner_margin(Margin::same(6))
                        .show(ui, |ui| {
                            self.show_body_contents(
                                ui,
                                req.side,
                                &mut open_props_after,
                                &mut do_apply,
                                &mut do_close,
                            );
                        });
                });
        } else {
            let vp_id = egui::ViewportId::from_hash_of("curve_editor_os_viewport");
            // IMPORTANT: Use frozen `vp_open_pos` / `vp_open_size` so ViewportBuilder stays
            // constant while the window is open (prevents Windows SetWindowPos feedback jitter
            // and OpenGL clear-color black flashing!).
            let init_sz = self
                .vp_open_size
                .map(|s| vec2(s.x.max(min_w), s.y.max(min_h)))
                .unwrap_or_else(|| vec2(def_w, def_h));
            let mut vp_builder = egui::ViewportBuilder::default()
                .with_title(&title)
                .with_inner_size([init_sz.x, init_sz.y])
                .with_min_inner_size([min_w, min_h]);
            if let Some(pos) = self.vp_open_pos {
                vp_builder = vp_builder.with_position(pos);
            }
            ctx.show_viewport_immediate(vp_id, vp_builder, |vp_ctx, class| {
                if class == egui::ViewportClass::Embedded {
                    let win_id = egui::Id::new("curve_editor_modal");
                    let cur_pos = crate::ui::theme::modal_window_pos(vp_ctx, win_id, def_pos);
                    egui::Window::new(&title)
                        .id(win_id)
                        .title_bar(false)
                        .collapsible(false)
                        .movable(false)
                        .current_pos(cur_pos)
                        .resizable(true)
                        .default_size(vec2(def_w, def_h))
                        .min_size(vec2(min_w, min_h))
                        .frame(
                            Frame::NONE
                                .fill(colors::CHROME_BG)
                                .stroke(Stroke::new(1.0_f32, colors::BORDER_DARK))
                                .inner_margin(Margin::ZERO),
                        )
                        .show(vp_ctx, |ui| {
                            ui.spacing_mut().item_spacing = vec2(6.0, 0.0);
                            if paint_win32_curve_titlebar(ui, &title, win_id, def_pos) {
                                do_close = true;
                            }
                            Frame::NONE
                                .fill(colors::CHROME_BG)
                                .inner_margin(Margin::same(6))
                                .show(ui, |ui| {
                                    self.show_body_contents(
                                        ui,
                                        req.side,
                                        &mut open_props_after,
                                        &mut do_apply,
                                        &mut do_close,
                                    );
                                });
                        });
                } else {
                    // Paint full viewport background first so OpenGL swapchain never flashes black
                    vp_ctx.layer_painter(egui::LayerId::background()).rect_filled(
                        vp_ctx.screen_rect(),
                        0.0,
                        colors::CHROME_BG,
                    );

                    // Quietly record latest OS window position & size for the NEXT time it opens
                    let (outer_r, inner_r) = vp_ctx.input(|i| {
                        (i.viewport().outer_rect, i.viewport().inner_rect)
                    });
                    if let Some(or) = outer_r {
                        self.saved_vp_pos = Some(or.min);
                    }
                    if let Some(ir) = inner_r {
                        let sz = ir.size();
                        if sz.x >= min_w * 0.8 && sz.y >= min_h * 0.8 {
                            self.saved_vp_size = Some(sz);
                        }
                    }

                    // Attach main window as Win32 owner so Curve Editor ALWAYS stays above Kalıp Editörü
                    // (both in Normal mode and when AlwaysOnTop is active, even when clicking main window).
                    if !self.vp_owner_attached {
                        self.vp_owner_attached = attach_curve_window_owner(state.always_on_top);
                    }

                    // Match AlwaysOnTop state with main window
                    let want_top = state.always_on_top;
                    if self.last_vp_always_on_top != Some(want_top) {
                        self.last_vp_always_on_top = Some(want_top);
                        vp_ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(if want_top {
                            egui::WindowLevel::AlwaysOnTop
                        } else {
                            egui::WindowLevel::Normal
                        }));
                        // Re-assert Curve Editor above owner after z-band transition
                        self.vp_owner_attached = attach_curve_window_owner(want_top);
                    }
                    if self.vp_just_opened {
                        self.vp_just_opened = false;
                        vp_ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                    }

                    if vp_ctx.input(|i| i.viewport().close_requested()) {
                        do_close = true;
                    }
                    if !was_editing_cell
                        && !line_props_open_now
                        && !vp_ctx.wants_keyboard_input()
                        && vp_ctx.input(|i| i.key_pressed(Key::Escape))
                    {
                        do_close = true;
                    }
                    egui::CentralPanel::default()
                        .frame(
                            Frame::NONE
                                .fill(colors::CHROME_BG)
                                .inner_margin(Margin::same(6)),
                        )
                        .show(vp_ctx, |ui| {
                            self.show_body_contents(
                                ui,
                                req.side,
                                &mut open_props_after,
                                &mut do_apply,
                                &mut do_close,
                            );
                        });
                }
            });
        }

        if open_props_after {
            self.flush_active_edit();
            if self.has_pending_changes() {
                self.commit_to_doc(doc, undo, state, req);
            }
            let init_tab = doc
                .elements
                .get(req.elem_idx)
                .and_then(|e| e.lines(req.side).get(req.line_idx))
                .map(|l| crate::ui::line_function_default_tab(l.function.to_id()))
                .unwrap_or(0);
            state.line_props_req = Some(LinePropsRequest {
                elem_idx: req.elem_idx,
                side: req.side,
                line_idx: req.line_idx,
                initial_tab: init_tab,
            });
            // Prevent double-window collision: close Curve Editor when transferring to Line Properties
            state.curve_editor_req = None;
            self.active_req = None;
            return;
        } else if do_apply {
            self.flush_active_edit();
            self.commit_to_doc(doc, undo, state, req);
        }

        if self.curve_row_height != prev_curve_rh {
            state.user_settings.curve_row_height = self.curve_row_height;
            let _ = state.user_settings.save();
        }
        if do_close {
            handoff_focus_from_curve_editor();
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            state.curve_editor_req = None;
            self.active_req = None;
            self.editing_cell = None;
            self.row_drag_selecting = None;
            self.vp_owner_attached = false;
            self.last_vp_always_on_top = None;
        }
    }

    fn show_body_contents(
        &mut self,
        ui: &mut Ui,
        side: LineSide,
        open_props_after: &mut bool,
        do_apply: &mut bool,
        do_close: &mut bool,
    ) {
        ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
        // Lock layout width to the real viewport/parent rect BEFORE rendering toolbar so
        // `horizontal_wrapped` wraps cleanly and never stretches the split pane or footer off-screen.
        let total_w = ui.max_rect().width().floor().max(320.0);
        ui.set_max_width(total_w);

        // ── 1. Top Toolbar (`TOOLBAR 12105` + Load/Save `.FormCurve` + Presets) ──
        ui.allocate_ui_with_layout(
            vec2(total_w, 0.0),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_max_width(total_w);
                self.show_toolbar(ui, side, open_props_after);
            },
        );

        ui.add_space(4.0);

        // ── 2. Split View: Left Step Matrix Grid | Right Live Curve Plot ─
        let gap = 8.0_f32;
        let min_right = 180.0_f32.min(total_w * 0.42);
        let max_left = (total_w - gap - min_right).max(180.0);
        let min_left = 180.0_f32.min(max_left);
        let left_w = (total_w * 0.60).clamp(min_left, max_left).floor();
        let right_w = (total_w - left_w - gap).max(120.0).floor();

        let footer_box_h = if let Some((ref msg, _)) = self.notice {
            if msg.len() > 75 || total_w < 680.0 {
                68.0_f32
            } else {
                54.0_f32
            }
        } else {
            34.0_f32
        };
        let body_h = (ui.available_height() - footer_box_h - 4.0)
            .floor()
            .max(90.0);

        ui.allocate_ui_with_layout(
            vec2(total_w, body_h),
            egui::Layout::left_to_right(egui::Align::Min),
            |ui| {
                ui.spacing_mut().item_spacing = vec2(gap, 0.0);

                // Left Pane: Step Grid + Live Closure Badge
                ui.allocate_ui_with_layout(
                    vec2(left_w, body_h),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_clip_rect(ui.max_rect().intersect(ui.clip_rect()));
                        ui.spacing_mut().item_spacing = vec2(0.0, 4.0);
                        let closure_h = 28.0_f32;
                        let table_h = (body_h - closure_h - 4.0).max(56.0);
                        self.show_step_table(ui, left_w, table_h, side);
                        self.show_closure_bar(ui, left_w, closure_h);
                    },
                );

                // Right Pane: Live 2D Staircase Curve Canvas (`#F4F6FA`)
                self.show_curve_plot(ui, vec2(right_w, body_h), side);
            },
        );

        // ── 3. Footer: Notice + Tamam | İptal et | Uygula ────────────────
        ui.allocate_ui_with_layout(
            vec2(total_w, footer_box_h),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
                ui.separator();
                if let Some((ref msg, is_err)) = self.notice {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(msg)
                                .font(bold_font(11.5))
                                .color(if is_err {
                                    colors::STATUS_ERR_RED
                                } else {
                                    colors::STATUS_OK_GREEN
                                }),
                        )
                        .wrap(),
                    );
                }
                ui.with_layout(
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        if win32_button(ui, tr_en("Uygula", "Apply"), vec2(74.0, 23.0), true).clicked() {
                            *do_apply = true;
                        }
                        if win32_button(ui, tr_en("İptal et", "Cancel"), vec2(74.0, 23.0), true).clicked() {
                            *do_close = true;
                        }
                        let ok_btn = egui::Button::new(tr_en("Tamam", "OK"))
                            .fill(Color32::from_rgb(0xE1, 0xE1, 0xE1))
                            .stroke(Stroke::new(1.5_f32, colors::WIN_BLUE))
                            .corner_radius(CornerRadius::ZERO);
                        if ui.add_sized(vec2(74.0, 23.0), ok_btn).clicked() {
                            *do_apply = true;
                            *do_close = true;
                        }
                    },
                );
            },
        );
    }

    fn show_toolbar(&mut self, ui: &mut Ui, side: LineSide, open_props_after: &mut bool) {
        Frame::NONE
            .fill(colors::CHROME_BG)
            .stroke(Stroke::new(1.0_f32, colors::BORDER_LIGHT))
            .inner_margin(Margin::symmetric(4, 3))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 3.0;

                    // Slots 1..2 (`TOOLBAR 12105`): Load / Save `.FormCurve`
                    if tb_icon_btn(
                        ui,
                        CurveTbIcon::LoadCurve,
                        tr_en("Eğriyi/Bükümü yükle", "Load curve/bend"),
                        true,
                        false,
                    ) {
                        self.editing_cell = None;
                        let _topmost_guard =
                            stoll_kalip_editoru::catalog::suspend_topmost_for_native_dialog();
                        if let Some(path) = rfd::FileDialog::new()
                            .add_filter(
                                tr_en("Stoll Eğri Dosyası (*.FormCurve)", "Stoll Curve File (*.FormCurve)"),
                                &["FormCurve", "formcurve"],
                            )
                            .add_filter(tr_en("Tüm Dosyalar (*.*)", "All Files (*.*)"), &["*"])
                            .pick_file()
                        {
                            match load_form_curve(&path) {
                                Ok(mut loaded) => {
                                    self.has_chosen_formula = true;
                                    self.notice = None;
                                    normalize_curve_groups(&mut loaded.steps);
                                    let (sum_dx, _) = curve_steps_sum_slice(&loaded.steps);
                                    let sign_flipped = self.target_dx != 0
                                        && sum_dx != 0
                                        && sum_dx.signum() != self.target_dx.signum();
                                    let (nw, ww, fw) = self.default_widths;
                                    for st in &mut loaded.steps {
                                        if sign_flipped {
                                            st.step_width = -st.step_width;
                                        }
                                        if st.narrowing_width == 0
                                            && st.widening_width == 0
                                            && st.fade_out_width == 0
                                        {
                                            st.narrowing_width = nw;
                                            st.widening_width = ww;
                                            st.fade_out_width = fw;
                                        }
                                    }
                                    self.steps = loaded.steps.clone();
                                    self.renumber_local_steps();
                                    self.apply_detected_formula_state(
                                        &loaded,
                                        side,
                                        self.single_system,
                                        None,
                                    );
                                    self.table_gen = self.table_gen.wrapping_add(1);
                                    self.selected_steps.clear();
                                    if !self.steps.is_empty() {
                                        self.selected_steps.push(0);
                                        self.anchor_step = Some(0);
                                        self.focused_cell = Some((0, 1));
                                    } else {
                                        self.anchor_step = None;
                                        self.focused_cell = None;
                                    }
                                    self.notice = Some((
                                        if sign_flipped {
                                            if is_en() {
                                                format!(
                                                    "Curve loaded ({} steps, direction auto-adapted).",
                                                    self.steps.len()
                                                )
                                            } else {
                                                format!(
                                                    "Eğri yüklendi ({} basamak, yön otomatik uyarlandı).",
                                                    self.steps.len()
                                                )
                                            }
                                        } else if is_en() {
                                            format!("Curve loaded ({} steps).", self.steps.len())
                                        } else {
                                            format!("Eğri yüklendi ({} basamak).", self.steps.len())
                                        },
                                        false,
                                    ));
                                }
                                Err(e) => {
                                    self.notice = Some((
                                        if is_en() {
                                            format!("Load error: {e}")
                                        } else {
                                            format!("Yükleme hatası: {e}")
                                        },
                                        true,
                                    ));
                                }
                            }
                        }
                        focus_curve_editor_window();
                        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Focus);
                    }

                    if tb_icon_btn(
                        ui,
                        CurveTbIcon::SaveCurve,
                        tr_en("Eğriyi/Bükümü farklı kaydet", "Save curve/bend as"),
                        !self.steps.is_empty(),
                        false,
                    ) {
                        self.flush_active_edit();
                        let _topmost_guard =
                            stoll_kalip_editoru::catalog::suspend_topmost_for_native_dialog();
                        if let Some(path) = rfd::FileDialog::new()
                            .set_file_name(tr_en("egri.FormCurve", "curve.FormCurve"))
                            .add_filter(
                                tr_en("Stoll Eğri Dosyası (*.FormCurve)", "Stoll Curve File (*.FormCurve)"),
                                &["FormCurve", "formcurve"],
                            )
                            .save_file()
                        {
                            let mut steps_out = self.steps.clone();
                            normalize_curve_groups(&mut steps_out);
                            let data = CurveData {
                                function: self.effective_stoll_curve_form().to_id(),
                                steps: steps_out,
                                raw: Default::default(),
                            };
                            match save_form_curve(&path, &data) {
                                Ok(()) => {
                                    self.notice = Some((
                                        if is_en() {
                                            format!("Saved: {}", path.display())
                                        } else {
                                            format!("Kaydedildi: {}", path.display())
                                        },
                                        false,
                                    ));
                                }
                                Err(e) => {
                                    self.notice = Some((
                                        if is_en() {
                                            format!("Save error: {e}")
                                        } else {
                                            format!("Kaydetme hatası: {e}")
                                        },
                                        true,
                                    ));
                                }
                            }
                        }
                        focus_curve_editor_window();
                        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Focus);
                    }

                    ui.separator();

                    // Curve Formula Presets: Doğru, J, S, Ters J, Kullanıcı (`Düz çizgi üst` removed)
                    if tb_icon_btn(
                        ui,
                        CurveTbIcon::Line,
                        tr_en("Doğru oluştur", "Create straight line"),
                        true,
                        self.has_chosen_formula
                            && !self.reverse_j_active
                            && self.active_formula == Some(CurveForm::Line),
                    ) {
                        self.editing_cell = None;
                        self.control_points.clear();
                        self.dragging_ctrl_idx = None;
                        self.has_chosen_formula = true;
                        self.reverse_j_active = false;
                        self.curve_form = CurveForm::Line;
                        self.active_formula = Some(CurveForm::Line);
                        self.regenerate_formula(side);
                    }
                    if tb_icon_btn(
                        ui,
                        CurveTbIcon::JCurve,
                        tr_en("J-eğrisi oluştur", "Create J-curve"),
                        true,
                        self.has_chosen_formula
                            && !self.reverse_j_active
                            && self.active_formula == Some(CurveForm::JCurve),
                    ) {
                        self.editing_cell = None;
                        self.control_points.clear();
                        self.dragging_ctrl_idx = None;
                        self.has_chosen_formula = true;
                        self.reverse_j_active = false;
                        self.curve_form = CurveForm::JCurve;
                        self.active_formula = Some(CurveForm::JCurve);
                        self.regenerate_formula(side);
                    }
                    if tb_icon_btn(
                        ui,
                        CurveTbIcon::SCurve,
                        tr_en("S-eğrisi oluştur", "Create S-curve"),
                        true,
                        self.has_chosen_formula
                            && !self.reverse_j_active
                            && self.active_formula == Some(CurveForm::SCurve),
                    ) {
                        self.editing_cell = None;
                        self.control_points.clear();
                        self.dragging_ctrl_idx = None;
                        self.has_chosen_formula = true;
                        self.reverse_j_active = false;
                        self.curve_form = CurveForm::SCurve;
                        self.active_formula = Some(CurveForm::SCurve);
                        self.regenerate_formula(side);
                    }
                    if tb_icon_btn(
                        ui,
                        CurveTbIcon::ReverseJCurve,
                        tr_en("Ters J eğrisi oluştur", "Create reverse J-curve"),
                        true,
                        self.has_chosen_formula
                            && self.reverse_j_active
                            && self.active_formula == Some(CurveForm::JCurve),
                    ) {
                        self.editing_cell = None;
                        self.control_points.clear();
                        self.dragging_ctrl_idx = None;
                        self.has_chosen_formula = true;
                        self.reverse_j_active = true;
                        self.curve_form = CurveForm::JCurve;
                        self.active_formula = Some(CurveForm::JCurve);
                        self.regenerate_formula(side);
                    }
                    if tb_icon_btn(
                        ui,
                        CurveTbIcon::UserCurve,
                        tr_en("Kullanıcı eğrisi / Serbest mod", "User curve / Free mode"),
                        true,
                        self.has_chosen_formula && self.active_formula.is_none(),
                    ) {
                        self.flush_active_edit();
                        self.has_chosen_formula = true;
                        self.reverse_j_active = false;
                        self.curve_form = CurveForm::UserCurve;
                        self.active_formula = None;
                    }

                    ui.separator();

                    // Vertical Flip (`Boyuna`): reverses step order while keeping total (dX, dY) intact
                    if tb_icon_btn(
                        ui,
                        CurveTbIcon::FlipVertical,
                        tr_en("Dikey kavis yönünü çevir (J ↔ Ters J)", "Flip vertical curve direction (J ↔ Reverse J)"),
                        !self.steps.is_empty(),
                        false,
                    ) {
                        self.flush_active_edit();
                        if self.active_formula == Some(CurveForm::JCurve) {
                            self.has_chosen_formula = true;
                            self.reverse_j_active = !self.reverse_j_active;
                            self.regenerate_formula(side);
                        } else {
                            let saved_step_x = self.step_x_mag;
                            let saved_step_y = self.step_y_mag;
                            reverse_curve_steps_preserving_groups(&mut self.steps);
                            self.renumber_local_steps();
                            self.table_gen = self.table_gen.wrapping_add(1);
                            self.has_chosen_formula = true;
                            let tmp = CurveData {
                                function: CurveForm::UserCurve.to_id(),
                                steps: self.steps.clone(),
                                raw: Default::default(),
                            };
                            self.apply_detected_formula_state(&tmp, side, self.single_system, None);
                            if self.active_formula.is_none() {
                                self.step_x_mag = saved_step_x;
                                self.step_y_mag = saved_step_y;
                            }
                        }
                    }

                    // Horizontal Flip (`Enine`): negates `step_width` signs and adapts `target_dx`
                    if tb_icon_btn(
                        ui,
                        CurveTbIcon::FlipHorizontal,
                        tr_en("Yatay yönü çevir (+En ↔ -En)", "Flip horizontal direction (+Width ↔ -Width)"),
                        !self.steps.is_empty(),
                        false,
                    ) {
                        self.flush_active_edit();
                        let saved_step_x = self.step_x_mag;
                        let saved_step_y = self.step_y_mag;
                        for s in &mut self.steps {
                            s.step_width = -s.step_width;
                        }
                        self.target_dx = -self.target_dx;
                        self.renumber_local_steps();
                        self.table_gen = self.table_gen.wrapping_add(1);
                        self.has_chosen_formula = true;
                        if self.active_formula.is_none() {
                            let tmp = CurveData {
                                function: self.curve_form.to_id(),
                                steps: self.steps.clone(),
                                raw: Default::default(),
                            };
                            self.apply_detected_formula_state(&tmp, side, self.single_system, None);
                            if self.active_formula.is_none() {
                                self.step_x_mag = saved_step_x;
                                self.step_y_mag = saved_step_y;
                            }
                        }
                    }

                    ui.separator();

                    // Insert step before
                    if tb_icon_btn(
                        ui,
                        CurveTbIcon::InsertBefore,
                        tr_en("Seçilmişin önüne yeni satır ekle (Insert)", "Insert new row before selection (Insert)"),
                        true,
                        false,
                    ) {
                        self.flush_active_edit();
                        self.insert_step_at_cursor();
                    }

                    // Append step
                    if tb_icon_btn(ui, CurveTbIcon::Append, tr_en("Sona yeni satır ekle", "Append new row at end"), true, false) {
                        self.flush_active_edit();
                        let st = self.new_default_step();
                        self.steps.push(st);
                        self.renumber_local_steps();
                        self.table_gen = self.table_gen.wrapping_add(1);
                        let new_idx = self.steps.len() - 1;
                        self.select_single(new_idx);
                        self.focused_cell = Some((new_idx, 1));
                        self.has_chosen_formula = true;
                        self.active_formula = None;
                        self.curve_form = CurveForm::UserCurve;
                        self.reverse_j_active = false;
                    }

                    // Delete selected step(s) (multi-row aware; deleting all steps clears the curve)
                    let has_sel = self.selected_steps.iter().any(|&i| i < self.steps.len());
                    if tb_icon_btn(
                        ui,
                        CurveTbIcon::DeleteSelected,
                        tr_en("Seçilmiş satırları sil (Delete)", "Delete selected rows (Delete)"),
                        has_sel,
                        false,
                    ) {
                        self.delete_selected_steps();
                    }

                    // Clear all steps (allows committing 0 steps to remove [Kurve] cleanly)
                    if tb_icon_btn(
                        ui,
                        CurveTbIcon::ClearAll,
                        tr_en("Tüm satırları sil", "Clear all rows"),
                        !self.steps.is_empty(),
                        false,
                    ) {
                        self.editing_cell = None;
                        self.editing_pristine = false;
                        self.steps.clear();
                        self.table_gen = self.table_gen.wrapping_add(1);
                        self.selected_steps.clear();
                        self.anchor_step = None;
                        self.focused_cell = None;
                        self.has_chosen_formula = true;
                        self.active_formula = None;
                        self.curve_form = CurveForm::UserCurve;
                        self.reverse_j_active = false;
                    }

                    ui.separator();

                    // Copy selected step(s)
                    if tb_icon_btn(
                        ui,
                        CurveTbIcon::Copy,
                        tr_en("Seçili basamakları kopyala (Ctrl+C)", "Copy selected steps (Ctrl+C)"),
                        has_sel,
                        false,
                    ) {
                        self.flush_active_edit();
                        self.copy_selected_steps_to_clipboard();
                    }

                    // Paste step(s)
                    if tb_icon_btn(
                        ui,
                        CurveTbIcon::Paste,
                        tr_en("Kopyalanan basamakları yapıştır (Ctrl+V)", "Paste copied steps (Ctrl+V)"),
                        !self.copied_steps.is_empty(),
                        false,
                    ) {
                        self.flush_active_edit();
                        self.paste_steps_from_clipboard();
                    }

                    // Multi-row Group / Ungroup (`DLG-10`)
                    if tb_icon_btn(
                        ui,
                        CurveTbIcon::Group,
                        tr_en(
                            "Seçilmiş satırları gruplandır veya gruplandırmayı kaldır (Shift/Ctrl/Sürükleme ile çoklu seçim)",
                            "Group or ungroup selected rows (Shift/Ctrl/Drag for multi-select)",
                        ),
                        has_sel,
                        false,
                    ) {
                        self.flush_active_edit();
                        self.toggle_group_selected_steps();
                    }

                    // Open line properties / Zoom fit
                    if tb_icon_btn(
                        ui,
                        CurveTbIcon::Props,
                        tr_en("Çizgi özelliklerini aç", "Open line properties"),
                        true,
                        false,
                    ) {
                        *open_props_after = true;
                    }
                    if tb_icon_btn(
                        ui,
                        CurveTbIcon::ZoomFit,
                        tr_en("Grafiği sığdır (Yakınlaştırmayı sıfırla)", "Fit plot (Reset zoom)"),
                        true,
                        false,
                    ) {
                        self.plot_zoom = 1.0;
                        self.plot_pan = egui::Vec2::ZERO;
                    }
                });

                ui.add_space(4.0);
                ui.separator();
                ui.add_space(3.0);

                // Row 2: Mutually exclusive `En basamak (İğne)` & `Boy basamak (May)` spinners + `Çift May`, `Sol/Sağ Kayık`, `Min May`, `Kavis`.
                // Split cleanly into two rows below 860px so `Min May` and `Kavis` never clip on resize.
                let formula_params_enabled = self.active_formula.is_some() || !self.has_chosen_formula;
                let split_row2 = ui.available_width() < if is_en() { 790.0 } else { 740.0 };
                let row2_resp = ui.add_enabled_ui(formula_params_enabled, |ui| {
                    let mut regen = false;
                    let draw_spinners = |ui: &mut Ui, this: &mut Self, regen: &mut bool| {
                        if curve_step_axis_spinner(
                            ui,
                            &mut this.step_axis_mode,
                            StepAxisMode::Width,
                            tr_en("En basamak\n(İğne):", "Width step\n(Stitches):"),
                            ("curve_tb_step_x", this.open_gen),
                            &mut this.step_x_mag,
                        ) {
                            *regen = true;
                        }
                        ui.separator();
                        if curve_step_axis_spinner(
                            ui,
                            &mut this.step_axis_mode,
                            StepAxisMode::Height,
                            tr_en("Boy basamak\n(May):", "Height step\n(Rows):"),
                            ("curve_tb_step_y", this.open_gen),
                            &mut this.step_y_mag,
                        ) {
                            *regen = true;
                        }
                    };
                    let draw_options = |ui: &mut Ui, this: &mut Self, regen: &mut bool| {
                        // `May Katı:` dropdown-only (`-`, `2 (Çift May)`, `3..=20`, `24`, `30`)
                        let mult_tip = tr_en(
                            "Her kavis basamağının boyunu (may) seçilen sayının katı olarak hesaplar.\nÖrn: 2 = Çift May, 3 = Çelik.\nToplam boy seçilen sayının katı olmalıdır.",
                            "Calculates each curve step height (rows) as a multiple of the selected number.\nE.g.: 2 = Even Rows, 3 = 3-row repeat.\nTotal height must be a multiple of the selected number.",
                        );
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            ui.label(
                                egui::RichText::new(tr_en("May\nKatı:", "Row\nMult.:"))
                                    .font(regular_font(10.2))
                                    .color(colors::TEXT_BLACK),
                            )
                            .on_hover_text(mult_tip);

                            let cur_mult = this.row_multiple.max(1);
                            let sel_mult_txt = match cur_mult {
                                1 => "-".to_string(),
                                2 => tr_en("2 (Çift)", "2 (Even)").to_string(),
                                m => m.to_string(),
                            };
                            let prev_m = this.row_multiple;
                            let mult_opts: [i32; 22] = [
                                1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19,
                                20, 24, 30,
                            ];
                            let combo_resp = win32_combo_scope(ui, |ui| {
                                egui::ComboBox::from_id_salt(("curve_row_mult_dd", this.open_gen))
                                    .width(if is_en() { 72.0 } else { 66.0 })
                                    .selected_text(sel_mult_txt)
                                    .show_ui(ui, |ui| {
                                        for &m in &mult_opts {
                                            let lbl = match m {
                                                1 => "-".to_string(),
                                                2 => tr_en("2 (Çift May)", "2 (Even Rows)").to_string(),
                                                v => v.to_string(),
                                            };
                                            ui.selectable_value(&mut this.row_multiple, m, lbl);
                                        }
                                    })
                                    .response
                            });
                            cycle_combo_on_wheel(
                                ui,
                                &combo_resp,
                                &mut this.row_multiple,
                                &mult_opts,
                            );
                            if this.row_multiple != prev_m {
                                this.even_courses = this.row_multiple == 2;
                                if this.row_multiple >= 2 {
                                    this.single_system = false;
                                    this.min_step_height = this.row_multiple;
                                } else if prev_m >= 2 && this.min_step_height == prev_m {
                                    this.min_step_height = 1;
                                }
                                *regen = true;
                            }
                        });

                        ui.add_enabled_ui(this.row_multiple <= 1, |ui| {
                            if win32_checkbox(ui, &mut this.single_system, tr_en("Sol/Sağ\nKayık", "L/R\nOffset"))
                                .on_hover_text(tr_en(
                                    "Aynalamayı bozmadan sol çizgiler ile sağ çizgiler arasında 1 may kayık çizdirir,\nMekik tarafında reglan attırmak için ya da arttırmayı girişte kaptırmak için kullanabilirsiniz.",
                                    "Offsets left and right lines by 1 row without breaking mirroring,\nuseful for single-system narrowing or widening on the yarn carrier side.",
                                ))
                                .changed()
                            {
                                if this.single_system {
                                    this.even_courses = false;
                                    this.row_multiple = 1;
                                }
                                *regen = true;
                            }
                        });

                        ui.separator();

                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            ui.label(
                                egui::RichText::new(tr_en("Min\nMay:", "Min\nRows:"))
                                    .font(regular_font(10.2))
                                    .color(colors::TEXT_BLACK),
                            )
                            .on_hover_text(tr_en(
                                "Formüldeki en küçük boy (may) basamağını sınırla ('-' = serbest, 1..9 = en az o kadar may)\nÖrn: hesaplamaya göre 0 may istemiyorsan 1 yapabilirsin.",
                                "Clamp minimum row step height in formula ('-' = free, 1..9 = minimum rows).\nE.g.: set 1 to avoid 0-row steps.",
                            ));
                            let prev_min = this.min_step_height;
                            let sel_txt = if this.min_step_height <= 0 {
                                "-".to_string()
                            } else {
                                this.min_step_height.to_string()
                            };
                            let combo_resp = win32_combo_scope(ui, |ui| {
                                egui::ComboBox::from_id_salt(("curve_min_may", this.open_gen))
                                    .width(42.0)
                                    .selected_text(sel_txt)
                                    .show_ui(ui, |ui| {
                                        ui.selectable_value(&mut this.min_step_height, 0, "-");
                                        for m in 1..=9 {
                                            ui.selectable_value(
                                                &mut this.min_step_height,
                                                m,
                                                m.to_string(),
                                            );
                                        }
                                    })
                                    .response
                            });
                            let min_may_opts = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9];
                            cycle_combo_on_wheel(
                                ui,
                                &combo_resp,
                                &mut this.min_step_height,
                                &min_may_opts,
                            );
                            if this.min_step_height != prev_min {
                                *regen = true;
                            }

                            if this.active_formula == Some(CurveForm::JCurve)
                                || this.reverse_j_active
                            {
                                ui.add_space(6.0);
                                ui.separator();
                                ui.add_space(4.0);
                                ui.label(egui::RichText::new(tr_en("Kavis:", "Curve:")).font(regular_font(11.0)));
                                let prev_depth = this.j_depth;
                                let j_depth_label = |d: i32| -> &'static str {
                                    match d {
                                        -1 => tr_en("Yumuşak", "Gentle"),
                                        1 => tr_en("Derin", "Deep"),
                                        2 => tr_en("Çok Derin", "Very Deep"),
                                        _ => "Normal",
                                    }
                                };
                                let j_opts = [-1, 0, 1, 2];
                                let combo_resp = win32_combo_scope(ui, |ui| {
                                    egui::ComboBox::from_id_salt((
                                        "curve_j_depth",
                                        this.open_gen,
                                    ))
                                    .width(78.0)
                                    .selected_text(j_depth_label(this.j_depth))
                                    .show_ui(ui, |ui| {
                                        for &d in &j_opts {
                                            ui.selectable_value(
                                                &mut this.j_depth,
                                                d,
                                                j_depth_label(d),
                                            );
                                        }
                                    })
                                    .response
                                });
                                cycle_combo_on_wheel(ui, &combo_resp, &mut this.j_depth, &j_opts);
                                if this.j_depth != prev_depth {
                                    *regen = true;
                                }
                            }
                        });
                    };

                    if split_row2 {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            draw_spinners(ui, self, &mut regen);
                        });
                        ui.add_space(2.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            draw_options(ui, self, &mut regen);
                        });
                    } else {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            draw_spinners(ui, self, &mut regen);
                            ui.separator();
                            draw_options(ui, self, &mut regen);
                        });
                    }

                    if regen {
                        if self.active_formula.is_none() && !self.has_chosen_formula {
                            self.curve_form = CurveForm::Line;
                            self.active_formula = Some(CurveForm::Line);
                            self.reverse_j_active = false;
                        }
                        if self.active_formula.is_some() {
                            self.has_chosen_formula = true;
                            self.regenerate_formula(side);
                        }
                    }
                });
                if !formula_params_enabled {
                    row2_resp.response.on_disabled_hover_text(tr_en(
                        "Özel/elle düzenlenmiş eğride formül parametreleri pasiftir. Yeniden hesaplamak için üstten /, J, Ters J veya S seçin.",
                        "Formula parameters are disabled on a custom/manually edited curve. Select /, J, Reverse J, or S above to recalculate.",
                    ));
                }
            });
    }

    fn show_step_table(&mut self, ui: &mut Ui, width: f32, height: f32, side: LineSide) {
        let is_widening = self.is_widening;
        let open_gen = self.open_gen;
        let table_gen = self.table_gen;

        let w_hdr = if is_widening {
            tr_en("En\n+++", "W\n+++")
        } else {
            tr_en("En\n---", "W\n---")
        };
        let col_specs: [(&str, f32); 8] = [
            ("", 30.0),
            (tr_en("Faktör", "Factor"), 62.0),
            (tr_en("Grup", "Group"), 48.0),
            (tr_en("Boy", "Height"), 62.0),
            (tr_en("En", "Width"), 62.0),
            (tr_en("Faktör", "Factor"), 58.0),
            (w_hdr, 52.0),
            (tr_en("En\n\\\\\\", "W\n\\\\\\"), 52.0),
        ];
        let base_total_w: f32 = col_specs.iter().map(|(_, w)| *w).sum();

        // Responsive row & font scaling matching the main Lines Grid
        let scale = (width / 460.0).clamp(1.0, 1.45);
        let font_scale = (1.0 + (scale - 1.0) * 0.78).clamp(1.0, 1.35);
        let header_h = (32.0 * scale).round();
        let summary_h = (25.0 * scale).round();
        let base_row_h = (25.0 * scale).round();
        let row_h = self
            .curve_row_height
            .unwrap_or(base_row_h)
            .clamp(16.0, 48.0)
            .round();
        let header_font_sz = 11.5 * font_scale;
        let cell_font_sz = 13.0 * font_scale;
        let gutter_font_sz = 11.5 * font_scale;

        // Keyboard navigation when no cell TextEdit is active and toolbar input doesn't have focus
        let mut scroll_target = self.handle_step_table_keyboard(ui);

        let mut pending_commit: Option<(usize, usize, String, CurveEditMove)> = None;
        let mut pending_start_edit: Option<(usize, usize, String)> = None;
        let mut cancel_edit = false;
        let mut pending_ctx_delete = false;
        let mut pending_ctx_group = false;
        let edit_init_id = ui.id().with(("curve_step_edit_init", open_gen));
        if self.editing_cell.is_none() {
            ui.ctx().data_mut(|d| d.remove::<(u64, usize, usize)>(edit_init_id));
        }

        ui.allocate_ui_with_layout(
            vec2(width, height),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                Frame::NONE
                    .fill(colors::INPUT_BG)
                    .stroke(Stroke::new(1.0_f32, colors::BORDER_DARK))
                    .inner_margin(Margin::same(2))
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                        let inner_w = ui.available_width().floor().max(120.0);
                        let inner_h = ui.available_height().floor().max(50.0);
                        ui.set_width(inner_w);
                        ui.set_height(inner_h);

                        let scrollbar_w = (ui.spacing().scroll.bar_width + 2.0).max(12.0);
                        let target_table_w = (inner_w - scrollbar_w).max(120.0);
                        let gutter_w = col_specs[0].1.min(target_table_w * 0.14).max(18.0);
                        let rest_base = base_total_w - col_specs[0].1;
                        let rest_target = (target_table_w - gutter_w).max(40.0);
                        let col_widths: [f32; 8] = std::array::from_fn(|i| {
                            if i == 0 {
                                gutter_w
                            } else {
                                (col_specs[i].1 * (rest_target / rest_base)).floor().max(16.0)
                            }
                        });
                        let table_w: f32 = col_widths.iter().sum();

                        // ── Pinned Column Header + Totals Summary Row ──────────
                        let (top_rect, _) =
                            ui.allocate_exact_size(vec2(table_w, header_h + summary_h), Sense::hover());

                        let mut hx = top_rect.left();
                        for (ci, &(hdr_txt, _)) in col_specs.iter().enumerate() {
                            let cw = col_widths[ci];
                            let cell_r = Rect::from_min_size(pos2(hx, top_rect.top()), vec2(cw, header_h));
                            let mut hdr_bg = Color32::from_rgb(0xF1, 0xF5, 0xF9);
                            if !self.steps.is_empty() {
                                let hdr_resp = ui.interact(
                                    cell_r,
                                    ui.id().with(("ce_select_all_hdr", ci, open_gen, table_gen)),
                                    Sense::click(),
                                );
                                if hdr_resp.hovered() {
                                    hdr_bg = colors::WIN_BLUE_HOVER;
                                }
                                if hdr_resp.clicked() {
                                    self.flush_active_edit();
                                    self.selected_steps = (0..self.steps.len()).collect();
                                    self.focused_cell = Some((0, 0));
                                    self.anchor_step = Some(0);
                                }
                            }
                            let top_painter = ui.painter();
                            top_painter.rect_filled(
                                cell_r,
                                CornerRadius::ZERO,
                                hdr_bg,
                            );
                            top_painter.rect_stroke(
                                cell_r,
                                CornerRadius::ZERO,
                                Stroke::new(0.8_f32, colors::BORDER_DARK),
                                StrokeKind::Inside,
                            );
                            if !hdr_txt.is_empty() {
                                top_painter.text(
                                    cell_r.center(),
                                    Align2::CENTER_CENTER,
                                    hdr_txt,
                                    bold_font(header_font_sz),
                                    colors::TEXT_BLACK,
                                );
                            }
                            hx += cw;
                        }
                        let top_painter = ui.painter();

                        // Totals Summary Row background & divider first, then editable Boy/En boxes
                        let sum_y = top_rect.top() + header_h;
                        let mut sx = top_rect.left();
                        let mut boy_rect: Option<Rect> = None;
                        let mut en_rect: Option<Rect> = None;
                        for ci in 0..8 {
                            let cw = col_widths[ci];
                            let cell_r = Rect::from_min_size(pos2(sx, sum_y), vec2(cw, summary_h));
                            let fill = if ci == 3 || ci == 4 {
                                colors::INPUT_BG
                            } else {
                                Color32::from_rgb(0xD6, 0xDC, 0xE5)
                            };
                            top_painter.rect_filled(cell_r, CornerRadius::ZERO, fill);
                            top_painter.rect_stroke(
                                cell_r,
                                CornerRadius::ZERO,
                                Stroke::new(0.8_f32, colors::BORDER_DARK),
                                StrokeKind::Inside,
                            );
                            if ci == 3 {
                                boy_rect = Some(cell_r);
                            } else if ci == 4 {
                                en_rect = Some(cell_r);
                            }
                            sx += cw;
                        }
                        // Crisp divider line under totals row
                        top_painter.line_segment(
                            [
                                pos2(top_rect.left(), sum_y + summary_h),
                                pos2(top_rect.left() + table_w, sum_y + summary_h),
                            ],
                            Stroke::new(1.2_f32, colors::BORDER_DARK),
                        );
                        let mut pending_target_change = false;
                        let mut clear_table_focus_after = false;
                        let summary_font = bold_font(cell_font_sz + 1.5);
                        let boy_te_id = ui.id().with(("curve_summary_target_dy_te", open_gen));
                        let en_te_id = ui.id().with(("curve_summary_target_dx_te", open_gen));
                        let mut render_summary_num_box =
                            |cell_r: Rect,
                             salt: &str,
                             te_id: egui::Id,
                             cur_val: i32,
                             next_focus_id: Option<egui::Id>|
                             -> Option<i32> {
                                let mut out_val = None;
                                let mem_id = ui.make_persistent_id((salt, open_gen));
                                let mut buf: String = ui
                                    .ctx()
                                    .data_mut(|d| d.get_temp::<String>(mem_id))
                                    .unwrap_or_else(|| cur_val.to_string());
                                let had_focus_before = ui.ctx().memory(|m| m.has_focus(te_id));
                                let enter_before = had_focus_before
                                    && ui.input(|i| i.key_pressed(Key::Enter));
                                let right_tab_before = had_focus_before
                                    && next_focus_id.is_some()
                                    && ui.input_mut(|i| {
                                        i.consume_key(egui::Modifiers::NONE, Key::ArrowRight)
                                            || i.consume_key(egui::Modifiers::NONE, Key::Tab)
                                    });
                                let mut child = ui.new_child(
                                    egui::UiBuilder::new().max_rect(cell_r.shrink2(vec2(2.0, 1.5))),
                                );
                                let te_out = crate::ui::theme::win32_input_frame(true)
                                    .show(&mut child, |ui| {
                                        egui::TextEdit::singleline(&mut buf)
                                            .id(te_id)
                                            .font(summary_font.clone())
                                            .horizontal_align(egui::Align::RIGHT)
                                            .vertical_align(egui::Align::Center)
                                            .frame(false)
                                            .desired_width((cell_r.width() - 10.0).max(20.0))
                                            .show(ui)
                                    })
                                    .inner;
                                let resp = te_out.response;
                                let mut te_state = te_out.state;
                                if resp.gained_focus() {
                                    let len = buf.chars().count();
                                    te_state.cursor.set_char_range(Some(
                                        egui::text::CCursorRange::two(
                                            egui::text::CCursor::new(0),
                                            egui::text::CCursor::new(len),
                                        ),
                                    ));
                                    te_state.store(child.ctx(), resp.id);
                                }
                                let esc =
                                    resp.has_focus() && child.input(|i| i.key_pressed(Key::Escape));
                                if esc {
                                    child.ctx().data_mut(|d| d.remove::<String>(mem_id));
                                    resp.surrender_focus();
                                } else if enter_before || right_tab_before || resp.lost_focus() {
                                    if let Ok(v) = buf.trim().parse::<i32>() {
                                        out_val = Some(v.clamp(-9999, 9999));
                                    }
                                    child.ctx().data_mut(|d| d.remove::<String>(mem_id));
                                    if enter_before || right_tab_before {
                                        if let Some(next_id) = next_focus_id {
                                            child.ctx().memory_mut(|m| m.request_focus(next_id));
                                        } else {
                                            resp.surrender_focus();
                                            clear_table_focus_after = true;
                                        }
                                    }
                                } else if resp.has_focus() {
                                    child.ctx().data_mut(|d| d.insert_temp(mem_id, buf));
                                } else {
                                    child.ctx().data_mut(|d| d.remove::<String>(mem_id));
                                }
                                out_val
                            };
                        let (live_sum_dx, live_sum_dy) = curve_steps_sum_slice(&self.steps);
                        if let Some(cell_r) = boy_rect {
                            if let Some(nv) = render_summary_num_box(
                                cell_r,
                                "curve_summary_target_dy",
                                boy_te_id,
                                live_sum_dy,
                                Some(en_te_id),
                            ) {
                                if nv != live_sum_dy {
                                    self.target_dy = nv;
                                    pending_target_change = true;
                                }
                            }
                        }
                        if let Some(cell_r) = en_rect {
                            if let Some(nv) = render_summary_num_box(
                                cell_r,
                                "curve_summary_target_dx",
                                en_te_id,
                                live_sum_dx,
                                None,
                            ) {
                                if nv != live_sum_dx {
                                    self.target_dx = nv;
                                    pending_target_change = true;
                                }
                            }
                        }
                        if pending_target_change {
                            self.apply_target_size_change(side);
                            if clear_table_focus_after {
                                self.focused_cell = None;
                                self.selected_steps.clear();
                            }
                        } else if clear_table_focus_after {
                            self.focused_cell = None;
                            self.selected_steps.clear();
                        }

                        // Compute row_count AFTER both keyboard handling and summary target edits
                        let row_count = self.steps.len();

                        // ── Scrollable Data Rows ───────────────────────────────
                        let scroll_h = (inner_h - header_h - summary_h).max(40.0);
                        egui::ScrollArea::vertical()
                            .id_salt(("curve_steps_table_scroll", open_gen))
                            .max_height(scroll_h)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                let canvas_h = ((row_count as f32) * row_h).max(scroll_h);
                                let (rows_rect, _) =
                                    ui.allocate_exact_size(vec2(table_w, canvas_h), Sense::hover());

                                if ui.rect_contains_pointer(rows_rect) {
                                    let notch_steps: i32 = ui.input(|i| {
                                        let mut steps = 0i32;
                                        for ev in &i.events {
                                            if let egui::Event::MouseWheel { unit, delta, modifiers } = ev {
                                                if modifiers.ctrl && delta.y.abs() > 0.001 {
                                                    match unit {
                                                        egui::MouseWheelUnit::Line | egui::MouseWheelUnit::Page => {
                                                            steps += if delta.y > 0.0 { 1 } else { -1 };
                                                        }
                                                        egui::MouseWheelUnit::Point => {
                                                            let acc_id = ui.id().with("ce_ctrl_wheel_rh_acc");
                                                            let mut acc: f32 = ui.ctx().data_mut(|d| d.get_temp(acc_id).unwrap_or(0.0));
                                                            acc += delta.y;
                                                            while acc >= 24.0 {
                                                                steps += 1;
                                                                acc -= 24.0;
                                                            }
                                                            while acc <= -24.0 {
                                                                steps -= 1;
                                                                acc += 24.0;
                                                            }
                                                            ui.ctx().data_mut(|d| d.insert_temp(acc_id, acc));
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                        steps
                                    });
                                    if notch_steps != 0 {
                                        let cur = self.curve_row_height.unwrap_or(row_h);
                                        let next = (cur + notch_steps as f32).clamp(16.0, 48.0).round();
                                        if (next - cur).abs() > 0.5 || self.curve_row_height.is_none() {
                                            self.curve_row_height = Some(next);
                                        }
                                    }
                                }

                                // Click-drag across leftmost row-selector column
                                if let Some(drag_row) = self.update_gutter_drag_selection(
                                    ui,
                                    rows_rect.top(),
                                    rows_rect.left(),
                                    row_h,
                                    table_w,
                                ) {
                                    scroll_target = Some((drag_row, 0));
                                }

                                let (shift_down, ctrl_down, primary_pressed) = ui.input(|i| {
                                    (
                                        i.modifiers.shift,
                                        i.modifiers.ctrl,
                                        i.pointer.button_pressed(PointerButton::Primary),
                                    )
                                });

                                let painter = ui.painter().clone();
                                let clip_rect = ui.clip_rect();
                                let rows_top = rows_rect.top();
                                let first_vis = (((clip_rect.top() - rows_top) / row_h).floor()
                                    as isize
                                    - 1)
                                .max(0) as usize;
                                let last_vis = ((((clip_rect.bottom() - rows_top) / row_h).ceil()
                                    as isize
                                    + 1)
                                .max(0) as usize)
                                    .min(row_count);
                                let active_edit_row = self
                                    .editing_cell
                                    .as_ref()
                                    .map(|(er, _, _)| *er)
                                    .filter(|&er| er < row_count);
                                let mut rows_to_render: Vec<usize> = (first_vis..last_vis).collect();
                                if let Some(er) = active_edit_row {
                                    if er < first_vis || er >= last_vis {
                                        rows_to_render.push(er);
                                    }
                                }

                                for r in rows_to_render {
                                    if r >= self.steps.len() {
                                        continue;
                                    }
                                    let ry = rows_rect.top() + (r as f32) * row_h;
                                    let is_row_sel = self.selected_steps.contains(&r);
                                    let multi_sel = is_row_sel && self.selected_steps.len() > 1;
                                    let is_plot_hov = self.hovered_plot_step == Some(r);
                                    let step_group_zero = self.steps[r].group_tag_id == 0;

                                    let mut cx = rows_rect.left();
                                    for (ci, &cw) in col_widths.iter().enumerate() {
                                        let cell_r = Rect::from_min_size(pos2(cx, ry), vec2(cw, row_h));
                                        let is_focused = self.focused_cell == Some((r, ci));
                                        let is_editing = matches!(
                                            self.editing_cell,
                                            Some((er, ec, _)) if er == r && ec == ci
                                        );

                                        let bg = if ci == 0 {
                                            if multi_sel {
                                                Color32::from_rgb(0xBF, 0xDB, 0xFE)
                                            } else if is_row_sel {
                                                colors::ROW_SELECT_TINT
                                            } else if is_plot_hov {
                                                colors::WIN_BLUE_HOVER
                                            } else {
                                                colors::CHROME_BG
                                            }
                                        } else if multi_sel && !is_focused {
                                            colors::WIN_BLUE_FILL
                                        } else if is_row_sel && !is_focused {
                                            colors::ROW_SELECT_TINT
                                        } else if ci == 2 && step_group_zero {
                                            // Grey shaded `Grup` cell when 0 (matches Screenshot 2)
                                            Color32::from_rgb(0xD6, 0xDC, 0xE5)
                                        } else if is_plot_hov {
                                            colors::WIN_BLUE_HOVER
                                        } else {
                                            colors::INPUT_BG
                                        };

                                        painter.rect_filled(cell_r, CornerRadius::ZERO, bg);
                                        painter.rect_stroke(
                                            cell_r,
                                            CornerRadius::ZERO,
                                            Stroke::new(0.5_f32, grid_border_color()),
                                            StrokeKind::Inside,
                                        );

                                        if ci == 0 && is_row_sel {
                                            let bar = Rect::from_min_size(
                                                cell_r.min,
                                                vec2(3.0, cell_r.height()),
                                            );
                                            painter.rect_filled(bar, CornerRadius::ZERO, colors::WIN_BLUE);
                                        }

                                        if is_editing && ci > 0 {
                                            if let Some((_, _, ref mut buf)) = self.editing_cell {
                                                let te_id =
                                                    ui.id().with(("ce_cell_te", open_gen, table_gen, r, ci));
                                                match show_curve_cell_text_edit(
                                                    ui,
                                                    cell_r,
                                                    te_id,
                                                    edit_init_id,
                                                    (table_gen, r, ci),
                                                    buf,
                                                    &mut self.editing_pristine,
                                                    cell_font_sz,
                                                ) {
                                                    CurveCellEditOutcome::Cancel => {
                                                        cancel_edit = true;
                                                    }
                                                    CurveCellEditOutcome::Commit(mv) => {
                                                        pending_commit =
                                                            Some((r, ci, buf.clone(), mv));
                                                    }
                                                    CurveCellEditOutcome::Continue => {}
                                                }
                                            }
                                        } else {
                                            let txt = self.format_step_cell(r, ci);
                                            let (align, pos, font, txt_col) = if ci == 0 {
                                                (
                                                    Align2::CENTER_CENTER,
                                                    cell_r.center(),
                                                    if is_row_sel {
                                                        bold_font(gutter_font_sz)
                                                    } else {
                                                        regular_font(gutter_font_sz)
                                                    },
                                                    if multi_sel {
                                                        Color32::from_rgb(0x1E, 0x3A, 0x8A)
                                                    } else {
                                                        colors::TEXT_SECONDARY
                                                    },
                                                )
                                            } else {
                                                (
                                                    Align2::RIGHT_CENTER,
                                                    pos2(cell_r.right() - 6.0, cell_r.center().y),
                                                    if self.bold_grid_values {
                                                        bold_font(cell_font_sz)
                                                    } else {
                                                        regular_font(cell_font_sz)
                                                    },
                                                    colors::TEXT_BLACK,
                                                )
                                            };
                                            if !txt.is_empty() {
                                                painter.text(pos, align, txt, font, txt_col);
                                            }

                                            let sense = if ci == 0 {
                                                Sense::click_and_drag()
                                            } else {
                                                Sense::click()
                                            };
                                            let resp = ui.interact(
                                                cell_r,
                                                ui.id().with(("ce_cell", open_gen, table_gen, r, ci)),
                                                sense,
                                            );

                                            if ci == 0 {
                                                if primary_pressed && resp.hovered() {
                                                    self.flush_active_edit();
                                                    if shift_down {
                                                        let anchor = self
                                                            .anchor_step
                                                            .or_else(|| self.selected_steps.first().copied())
                                                            .unwrap_or(r);
                                                        let (a, b) = if anchor <= r {
                                                            (anchor, r)
                                                        } else {
                                                            (r, anchor)
                                                        };
                                                        self.selected_steps = (a..=b).collect();
                                                        self.focused_cell = Some((r, 0));
                                                        self.row_drag_selecting = Some(anchor);
                                                    } else if ctrl_down {
                                                        self.toggle_step_selection(r);
                                                        self.focused_cell = Some((r, 0));
                                                    } else {
                                                        self.select_single(r);
                                                        self.focused_cell = Some((r, 0));
                                                        self.row_drag_selecting = Some(r);
                                                    }
                                                }
                                            } else if resp.clicked() {
                                                // Commit any previous edited cell before switching
                                                if let Some((er, ec, prev_buf)) = self.editing_cell.take() {
                                                    if (er, ec) != (r, ci) {
                                                        self.apply_cell_edit(er, ec, &prev_buf);
                                                    }
                                                }
                                                if shift_down {
                                                    let anchor = self
                                                        .anchor_step
                                                        .or_else(|| self.selected_steps.first().copied())
                                                        .unwrap_or(r);
                                                    let (a, b) = if anchor <= r {
                                                        (anchor, r)
                                                    } else {
                                                        (r, anchor)
                                                    };
                                                    self.selected_steps = (a..=b).collect();
                                                    self.focused_cell = Some((r, ci));
                                                } else if ctrl_down {
                                                    self.toggle_step_selection(r);
                                                    self.focused_cell = Some((r, ci));
                                                } else {
                                                    self.select_single(r);
                                                    self.focused_cell = Some((r, ci));
                                                    pending_start_edit =
                                                        Some((r, ci, self.format_step_cell(r, ci)));
                                                }
                                            }
                                            if resp.secondary_clicked() {
                                                self.flush_active_edit();
                                                if !self.selected_steps.contains(&r) {
                                                    self.select_single(r);
                                                    self.focused_cell = Some((r, ci));
                                                }
                                            }
                                            resp.context_menu(|ui| {
                                                let valid_sel: Vec<usize> = self
                                                    .selected_steps
                                                    .iter()
                                                    .copied()
                                                    .filter(|&i| i < self.steps.len())
                                                    .collect();
                                                let can_del = !valid_sel.is_empty();
                                                if ui
                                                    .add_enabled(can_del, egui::Button::new(tr_en("Satır Sil", "Delete Row")))
                                                    .clicked()
                                                {
                                                    pending_ctx_delete = true;
                                                    ui.close_menu();
                                                }
                                                let all_grouped = !valid_sel.is_empty()
                                                    && valid_sel
                                                        .iter()
                                                        .all(|&i| Self::is_step_grouped(&self.steps, i));
                                                let can_group = all_grouped
                                                    || (valid_sel.len() >= 2
                                                        && valid_sel.windows(2).all(|w| w[1] == w[0] + 1));
                                                let grp_lbl = if all_grouped {
                                                    tr_en("Gruplandırmayı Kaldır", "Ungroup")
                                                } else {
                                                    tr_en("Grupla", "Group")
                                                };
                                                if ui
                                                    .add_enabled(can_group, egui::Button::new(grp_lbl))
                                                    .clicked()
                                                {
                                                    pending_ctx_group = true;
                                                    ui.close_menu();
                                                }
                                            });
                                        }

                                        if is_focused {
                                            painter.rect_stroke(
                                                cell_r.shrink(0.5),
                                                CornerRadius::ZERO,
                                                Stroke::new(2.0_f32, colors::CELL_FOCUS_BLUE),
                                                StrokeKind::Inside,
                                            );
                                        }

                                        cx += cw;
                                    }
                                }

                                let pending_scroll_id =
                                    ui.id().with(("curve_pending_scroll", open_gen));
                                if scroll_target.is_none() {
                                    scroll_target = ui.ctx().data_mut(|d| {
                                        let val = d.get_temp::<(usize, usize)>(pending_scroll_id);
                                        if val.is_some() {
                                            d.remove::<(usize, usize)>(pending_scroll_id);
                                        }
                                        val
                                    });
                                }
                                if let Some((sr, sc)) = scroll_target {
                                    let col_x: f32 = col_widths.iter().take(sc).sum();
                                    let col_w = col_widths.get(sc).copied().unwrap_or(44.0);
                                    let target_r = Rect::from_min_size(
                                        pos2(rows_rect.left() + col_x, rows_rect.top() + (sr as f32) * row_h),
                                        vec2(col_w, row_h),
                                    );
                                    ui.scroll_to_rect(target_r, None);
                                }
                            });
                    });
            },
        );

        if pending_ctx_delete {
            self.flush_active_edit();
            self.delete_selected_steps();
            pending_commit = None;
            pending_start_edit = None;
            cancel_edit = false;
        } else if pending_ctx_group {
            self.flush_active_edit();
            self.toggle_group_selected_steps();
        }
        if cancel_edit {
            self.editing_cell = None;
            self.editing_pristine = false;
            ui.ctx().data_mut(|d| d.remove::<(u64, usize, usize)>(edit_init_id));
        } else if let Some((row_i, col_i, new_val, move_kind)) = pending_commit {
            self.apply_cell_edit(row_i, col_i, &new_val);
            self.editing_cell = None;
            self.editing_pristine = false;
            ui.ctx().data_mut(|d| d.remove::<(u64, usize, usize)>(edit_init_id));
            let row_count = self.steps.len();
            if pending_start_edit.is_none() && row_count > 0 {
                let pending_scroll_id = ui.id().with(("curve_pending_scroll", open_gen));
                match move_kind {
                    CurveEditMove::Stay => {}
                    CurveEditMove::Tab(forward) => {
                        let (nr, nc) = next_curve_editable_cell(row_count, row_i, col_i, forward);
                        self.focused_cell = Some((nr, nc));
                        if nr != row_i {
                            self.select_single(nr);
                        }
                        ui.ctx().data_mut(|d| d.insert_temp(pending_scroll_id, (nr, nc)));
                    }
                    CurveEditMove::Delta(dr, dc) => {
                        let nr = (row_i as i32 + dr).clamp(0, (row_count - 1) as i32) as usize;
                        let nc = (col_i as i32 + dc).clamp(1, 7) as usize;
                        self.focused_cell = Some((nr, nc));
                        if nr != row_i {
                            self.select_single(nr);
                        }
                        ui.ctx().data_mut(|d| d.insert_temp(pending_scroll_id, (nr, nc)));
                    }
                }
            }
        }

        if let Some((sr, sc, init)) = pending_start_edit {
            self.editing_cell = Some((sr, sc, init));
            self.editing_pristine = true;
            ui.ctx().data_mut(|d| d.remove::<(u64, usize, usize)>(edit_init_id));
        }
    }

    fn handle_step_table_keyboard(&mut self, ui: &Ui) -> Option<(usize, usize)> {
        if self.editing_cell.is_some() || ui.ctx().wants_keyboard_input() || self.steps.is_empty() {
            return None;
        }
        let row_count = self.steps.len();
        let (r, c) = self.focused_cell.unwrap_or((0, 1));
        if r >= row_count || c > 7 {
            self.focused_cell = Some((r.min(row_count - 1), c.min(7)));
            return None;
        }

        let (ctrl_a, ctrl_c, ctrl_v, del_key, ins_key, down, up, right, left, tab_fwd, tab_back, enter_f2_bs, typed_txt) =
            ui.ctx().input_mut(|i| {
                let none = egui::Modifiers::NONE;
                let shift = egui::Modifiers::SHIFT;
                let ctrl_a = i.consume_key(egui::Modifiers::CTRL, Key::A);
                let copy_ev = i.events.iter().any(|e| matches!(e, egui::Event::Copy));
                let paste_ev = i.events.iter().any(|e| matches!(e, egui::Event::Paste(_)));
                let ctrl_c = copy_ev || i.consume_key(egui::Modifiers::CTRL, Key::C);
                let ctrl_v = paste_ev || i.consume_key(egui::Modifiers::CTRL, Key::V);
                let del_key = i.consume_key(none, Key::Delete);
                let ins_key = i.consume_key(none, Key::Insert);
                let down = i.consume_key(none, Key::ArrowDown);
                let up = i.consume_key(none, Key::ArrowUp);
                let right = i.consume_key(none, Key::ArrowRight);
                let left = i.consume_key(none, Key::ArrowLeft);
                let tab_back = i.consume_key(shift, Key::Tab);
                let tab_fwd = !tab_back && i.consume_key(none, Key::Tab);
                let f2 = i.consume_key(none, Key::F2);
                let ent = i.consume_key(none, Key::Enter);
                let bs = i.consume_key(none, Key::Backspace);
                let enter_f2_bs = if bs {
                    Some(true)
                } else if f2 || ent {
                    Some(false)
                } else {
                    None
                };
                let typed = if !i.modifiers.ctrl && !i.modifiers.alt {
                    i.events.iter().find_map(|ev| match ev {
                        egui::Event::Text(txt) => {
                            let ch = txt.chars().next()?;
                            if ch.is_ascii_digit() || ch == '-' || ch == '+' {
                                Some(txt.clone())
                            } else {
                                None
                            }
                        }
                        _ => None,
                    })
                } else {
                    None
                };
                (ctrl_a, ctrl_c, ctrl_v, del_key, ins_key, down, up, right, left, tab_fwd, tab_back, enter_f2_bs, typed)
            });

        let mut moved_to: Option<(usize, usize)> = None;
        if ctrl_a {
            self.selected_steps = (0..row_count).collect();
        } else if ctrl_c {
            self.copy_selected_steps_to_clipboard();
            if !self.copied_steps.is_empty() {
                let txt: String = self
                    .copied_steps
                    .iter()
                    .map(|s| format!("{}\t{}", s.step_height, s.step_width))
                    .collect::<Vec<_>>()
                    .join("\n");
                ui.ctx().copy_text(txt);
            }
        } else if ctrl_v && !self.copied_steps.is_empty() {
            self.paste_steps_from_clipboard();
        } else if del_key {
            self.delete_selected_steps();
        } else if ins_key {
            self.insert_step_at_cursor();
        } else if down {
            let nr = (r + 1).min(row_count - 1);
            self.focused_cell = Some((nr, c));
            self.select_single(nr);
            moved_to = Some((nr, c));
        } else if up {
            let nr = r.saturating_sub(1);
            self.focused_cell = Some((nr, c));
            self.select_single(nr);
            moved_to = Some((nr, c));
        } else if right {
            let nc = (c + 1).min(7);
            self.focused_cell = Some((r, nc));
            moved_to = Some((r, nc));
        } else if left {
            let nc = c.saturating_sub(1);
            self.focused_cell = Some((r, nc));
            moved_to = Some((r, nc));
        } else if tab_fwd || tab_back {
            let (nr, nc) = next_curve_editable_cell(row_count, r, c, tab_fwd);
            self.focused_cell = Some((nr, nc));
            if nr != r {
                self.select_single(nr);
            }
            moved_to = Some((nr, nc));
        } else if let Some(clear_init) = enter_f2_bs {
            let edit_col = if c == 0 { 1 } else { c };
            let init = if clear_init {
                String::new()
            } else {
                self.format_step_cell(r, edit_col)
            };
            self.focused_cell = Some((r, edit_col));
            self.editing_cell = Some((r, edit_col, init));
            self.editing_pristine = !clear_init;
        } else if let Some(txt) = typed_txt {
            let edit_col = if c == 0 { 1 } else { c };
            self.focused_cell = Some((r, edit_col));
            self.editing_cell = Some((r, edit_col, txt));
            self.editing_pristine = false;
        }
        moved_to
    }

    fn update_gutter_drag_selection(
        &mut self,
        ui: &Ui,
        rows_top: f32,
        rows_left: f32,
        row_h: f32,
        table_w: f32,
    ) -> Option<usize> {
        let anchor = self.row_drag_selecting?;
        let row_count = self.steps.len();
        if row_count == 0 || !ui.input(|i| i.pointer.primary_down()) {
            self.row_drag_selecting = None;
            return None;
        }
        let pos = ui.input(|i| i.pointer.interact_pos())?;
        if pos.x < rows_left - 24.0 || pos.x > rows_left + table_w + 24.0 {
            return None;
        }
        let hr = ((pos.y - rows_top) / row_h)
            .floor()
            .clamp(0.0, (row_count - 1) as f32) as usize;
        let anchor_clamped = anchor.min(row_count - 1);
        let (lo, hi) = if anchor_clamped <= hr {
            (anchor_clamped, hr)
        } else {
            (hr, anchor_clamped)
        };
        self.selected_steps = (lo..=hi).collect();
        self.focused_cell = Some((hr, 0));
        Some(hr)
    }

    fn show_closure_bar(&mut self, ui: &mut Ui, max_width: f32, bar_height: f32) {
        let (sum_dx, sum_dy) = curve_steps_sum_slice(&self.steps);
        let diff_dy = sum_dy - self.initial_dy;
        let diff_dx = sum_dx - self.initial_dx;
        let exact = diff_dx == 0 && diff_dy == 0;

        let (bg, border, fg) = if exact {
            (
                Color32::from_rgb(0xE4, 0xF5, 0xE6),
                colors::STATUS_OK_GREEN,
                colors::STATUS_OK_GREEN,
            )
        } else {
            (
                Color32::from_rgb(0xFC, 0xE8, 0xE8),
                colors::STATUS_ERR_RED,
                colors::STATUS_ERR_RED,
            )
        };

        ui.allocate_ui_with_layout(
            vec2(max_width, bar_height),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                Frame::NONE
                    .fill(bg)
                    .stroke(Stroke::new(1.0_f32, border))
                    .inner_margin(Margin::symmetric(6, 3))
                    .show(ui, |ui| {
                        let inner_w = ui.available_width().floor().max(40.0);
                        ui.set_width(inner_w);
                        ui.horizontal(|ui| {
                            // Procedurally paint status icon (green checkmark or red `!` triangle — zero missing font glyphs)
                            let (icon_r, _) =
                                ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
                            let p = ui.painter();
                            let c = icon_r.center();
                            if exact {
                                let st = Stroke::new(2.0_f32, fg);
                                p.line_segment([pos2(c.x - 4.5, c.y), pos2(c.x - 1.2, c.y + 3.5)], st);
                                p.line_segment([pos2(c.x - 1.2, c.y + 3.5), pos2(c.x + 5.0, c.y - 4.0)], st);
                            } else {
                                let st = Stroke::new(1.5_f32, fg);
                                p.line_segment([pos2(c.x, c.y - 5.0), pos2(c.x + 5.0, c.y + 4.5)], st);
                                p.line_segment([pos2(c.x + 5.0, c.y + 4.5), pos2(c.x - 5.0, c.y + 4.5)], st);
                                p.line_segment([pos2(c.x - 5.0, c.y + 4.5), pos2(c.x, c.y - 5.0)], st);
                                p.line_segment([pos2(c.x, c.y - 1.8), pos2(c.x, c.y + 1.4)], st);
                                p.circle_filled(pos2(c.x, c.y + 3.0), 0.9, fg);
                            }

                            let fmt_diff = |d: i32| -> String {
                                if d == 0 {
                                    "0".to_string()
                                } else {
                                    format!("{:+}", d)
                                }
                            };
                            ui.label(
                                egui::RichText::new(if is_en() {
                                    format!(
                                        "Change: Height {}   |   Width {}",
                                        fmt_diff(diff_dy),
                                        fmt_diff(diff_dx)
                                    )
                                } else {
                                    format!(
                                        "Değişim: Boy {}   |   En {}",
                                        fmt_diff(diff_dy),
                                        fmt_diff(diff_dx)
                                    )
                                })
                                .font(bold_font(10.5))
                                .color(fg),
                            );
                        });
                    });
            },
        );
    }

    fn show_curve_plot(&mut self, ui: &mut Ui, size: egui::Vec2, side: LineSide) {
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
        let painter = ui.painter().with_clip_rect(rect);

        // Light Studio drafting canvas `#F4F6FA`
        painter.rect_filled(rect, CornerRadius::ZERO, Color32::from_rgb(0xF4, 0xF6, 0xFA));
        painter.rect_stroke(
            rect,
            CornerRadius::ZERO,
            Stroke::new(1.0_f32, colors::BORDER_DARK),
            StrokeKind::Inside,
        );

        // Zoom on plot (cursor-centered zoom)
        let inner_probe = rect.shrink(28.0);
        if resp.hovered() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            if scroll.abs() > 0.1 {
                let factor = (1.0 + scroll * 0.0025).clamp(0.75, 1.35);
                let old_zoom = self.plot_zoom;
                let new_zoom = (self.plot_zoom * factor).clamp(0.4, 12.0);
                if let Some(hp) = resp.hover_pos() {
                    let rel = hp - (inner_probe.center() + self.plot_pan);
                    let ratio = new_zoom / old_zoom;
                    self.plot_pan -= rel * (ratio - 1.0);
                }
                self.plot_zoom = new_zoom;
            }
        }
        if resp.double_clicked() {
            self.plot_zoom = 1.0;
            self.plot_pan = egui::Vec2::ZERO;
        }

        // Build per-step staircase polylines from `(0, 0)` (expanding Stoll `GruppenFaktor` blocks)
        let mut step_paths: Vec<(usize, Vec<(f64, f64)>)> = Vec::new();
        let mut cx = 0i64;
        let mut cy = 0i64;
        let mut vertex_budget: usize = 4_000;
        let mut min_x = 0.0_f64.min(self.target_dx as f64);
        let mut max_x = 0.0_f64.max(self.target_dx as f64);
        let mut min_y = 0.0_f64.min(self.target_dy as f64);
        let mut max_y = 0.0_f64.max(self.target_dy as f64);

        let mut i = 0usize;
        while i < self.steps.len() {
            let gid = self.steps[i].group_tag_id;
            let (run_end, group_reps) = if gid > 0 {
                let mut end = i + 1;
                while end < self.steps.len() && self.steps[end].group_tag_id == gid {
                    end += 1;
                }
                let gf = self.steps[i..end]
                    .iter()
                    .map(|s| s.group_factor)
                    .max()
                    .unwrap_or(1)
                    .max(1);
                (end, gf)
            } else if self.steps[i].group_factor > 1
                && self
                    .steps
                    .get(i + 1)
                    .is_some_and(|n| n.group_tag_id == 0 && n.group_factor == 0)
            {
                let mut end = i + 1;
                while end < self.steps.len()
                    && self.steps[end].group_tag_id == 0
                    && self.steps[end].group_factor == 0
                {
                    end += 1;
                }
                (end, self.steps[i].group_factor.max(1))
            } else {
                (i + 1, self.steps[i].group_factor.max(1))
            };

            let draw_group_reps = if vertex_budget > 0 {
                group_reps.min(200)
            } else {
                0
            };
            let mut drawn_groups = 0i32;
            for _ in 0..draw_group_reps {
                if vertex_budget == 0 {
                    break;
                }
                drawn_groups += 1;
                for row_idx in i..run_end {
                    let s = &self.steps[row_idx];
                    let mut pts = vec![(cx as f64, cy as f64)];
                    let reps = s.factor.max(1) as i64;
                    let sw = s.step_width as i64;
                    let sh = s.step_height as i64;
                    if sh == 0 || sw == 0 || vertex_budget < 4 {
                        cx = cx.saturating_add(sw.saturating_mul(reps));
                        cy = cy.saturating_add(sh.saturating_mul(reps));
                        pts.push((cx as f64, cy as f64));
                        vertex_budget = vertex_budget.saturating_sub(2);
                    } else {
                        let max_by_budget = (vertex_budget / 2) as i64;
                        let draw_reps = reps.min(500).min(max_by_budget);
                        for _ in 0..draw_reps {
                            cy = cy.saturating_add(sh);
                            pts.push((cx as f64, cy as f64));
                            cx = cx.saturating_add(sw);
                            pts.push((cx as f64, cy as f64));
                        }
                        vertex_budget = vertex_budget.saturating_sub((draw_reps * 2) as usize);
                        if reps > draw_reps {
                            let rem = reps - draw_reps;
                            cx = cx.saturating_add(sw.saturating_mul(rem));
                            cy = cy.saturating_add(sh.saturating_mul(rem));
                            pts.push((cx as f64, cy as f64));
                        }
                    }
                    for &(px, py) in &pts {
                        min_x = min_x.min(px);
                        max_x = max_x.max(px);
                        min_y = min_y.min(py);
                        max_y = max_y.max(py);
                    }
                    step_paths.push((row_idx, pts));
                }
            }
            if group_reps > drawn_groups {
                let rem_g = (group_reps - drawn_groups) as i64;
                for row_idx in i..run_end {
                    let s = &self.steps[row_idx];
                    let pts_start = (cx as f64, cy as f64);
                    let reps = (s.factor.max(1) as i64).saturating_mul(rem_g);
                    cx = cx.saturating_add((s.step_width as i64).saturating_mul(reps));
                    cy = cy.saturating_add((s.step_height as i64).saturating_mul(reps));
                    let pts_end = (cx as f64, cy as f64);
                    min_x = min_x.min(pts_end.0);
                    max_x = max_x.max(pts_end.0);
                    min_y = min_y.min(pts_end.1);
                    max_y = max_y.max(pts_end.1);
                    step_paths.push((row_idx, vec![pts_start, pts_end]));
                }
            }
            i = run_end;
        }

        let pad = 28.0;
        let inner = rect.shrink(pad);
        let span_x = (max_x - min_x).max(4.0);
        let span_y = (max_y - min_y).max(4.0);
        let base_scale = (inner.width() as f64 / span_x)
            .min(inner.height() as f64 / span_y)
            .max(1e-3);
        let scale = base_scale * (self.plot_zoom as f64);
        let wcx = (min_x + max_x) * 0.5;
        let wcy = (min_y + max_y) * 0.5;
        let scx = inner.center().x + self.plot_pan.x;
        let scy = inner.center().y + self.plot_pan.y;

        let to_screen = |wx: f64, wy: f64| -> Pos2 {
            pos2(
                scx + ((wx - wcx) * scale) as f32,
                scy - ((wy - wcy) * scale) as f32,
            )
        };
        let from_screen = |sp: Pos2| -> (f64, f64) {
            (
                wcx + ((sp.x - scx) as f64) / scale,
                wcy - ((sp.y - scy) as f64) / scale,
            )
        };

        // Interactive spline control points: hit-test, left-drag, right-click add/remove, else pan
        let mut hovered_ctrl: Option<usize> = None;
        if let Some(hp) = resp.hover_pos() {
            if self.target_dx != 0 && self.target_dy != 0 {
                let mut best: Option<(f32, usize)> = None;
                for (ci, &(u, v)) in self.control_points.iter().enumerate() {
                    let sp = to_screen(u * self.target_dx as f64, v * self.target_dy as f64);
                    let d = hp.distance(sp);
                    if d <= 11.0 && best.map(|(b, _)| d < b).unwrap_or(true) {
                        best = Some((d, ci));
                    }
                }
                hovered_ctrl = best.map(|(_, ci)| ci);
            }
        }
        if resp.drag_started_by(PointerButton::Primary) {
            if let Some(ci) = hovered_ctrl {
                self.dragging_ctrl_idx = Some(ci);
            }
        }
        if let Some(ci) = self.dragging_ctrl_idx {
            if resp.dragged_by(PointerButton::Primary) {
                if let Some(cp) = resp.interact_pointer_pos() {
                    if ci < self.control_points.len() && self.target_dx != 0 && self.target_dy != 0 {
                        let (wx, wy) = from_screen(cp);
                        let min_u = if ci == 0 {
                            0.02
                        } else {
                            self.control_points[ci - 1].0 + 0.015
                        };
                        let max_u = if ci + 1 >= self.control_points.len() {
                            0.98
                        } else {
                            self.control_points[ci + 1].0 - 0.015
                        };
                        let min_v = if ci == 0 {
                            0.0
                        } else {
                            self.control_points[ci - 1].1
                        };
                        let max_v = if ci + 1 >= self.control_points.len() {
                            1.0
                        } else {
                            self.control_points[ci + 1].1
                        };
                        let u = (wx / self.target_dx as f64).clamp(min_u, max_u.max(min_u));
                        let v = (wy / self.target_dy as f64).clamp(min_v, max_v.max(min_v));
                        self.control_points[ci] = (u, v);
                        self.has_chosen_formula = true;
                        self.reverse_j_active = false;
                        self.curve_form = CurveForm::UserCurve;
                        self.active_formula = Some(CurveForm::UserCurve);
                        self.regenerate_formula(side);
                    }
                }
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            }
            if resp.drag_stopped() {
                self.dragging_ctrl_idx = None;
            }
        } else {
            if resp.dragged_by(PointerButton::Middle)
                || resp.dragged_by(PointerButton::Secondary)
            {
                self.plot_pan += resp.drag_delta();
            }
            if hovered_ctrl.is_some() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
            }
        }
        if resp.secondary_clicked() && self.target_dx != 0 && self.target_dy != 0 {
            let click_ctrl = resp.interact_pointer_pos().and_then(|cp| {
                let mut best: Option<(f32, usize)> = None;
                for (ci, &(u, v)) in self.control_points.iter().enumerate() {
                    let sp = to_screen(u * self.target_dx as f64, v * self.target_dy as f64);
                    let d = cp.distance(sp);
                    if d <= 13.0 && best.map(|(b, _)| d < b).unwrap_or(true) {
                        best = Some((d, ci));
                    }
                }
                best.map(|(_, ci)| ci)
            }).or(hovered_ctrl);
            if let Some(ci) = click_ctrl {
                self.control_points.remove(ci);
                self.dragging_ctrl_idx = None;
                if !self.control_points.is_empty() {
                    self.regenerate_formula(side);
                } else {
                    self.active_formula = None;
                    self.curve_form = CurveForm::UserCurve;
                }
            } else if let Some(hp) = resp.interact_pointer_pos() {
                let near_step = step_paths.iter().any(|(_, pts)| {
                    let spts: Vec<Pos2> = pts.iter().map(|&(x, y)| to_screen(x, y)).collect();
                    dist_to_poly(hp, &spts) <= 14.0
                });
                let near_guide = if !self.control_points.is_empty() {
                    let gpts: Vec<Pos2> = (0..=64)
                        .map(|k| {
                            let u = k as f64 / 64.0;
                            let v = stoll_kalip_editoru::math::curves::eval_pchip_norm(
                                u,
                                &self.control_points,
                            );
                            to_screen(u * self.target_dx as f64, v * self.target_dy as f64)
                        })
                        .collect();
                    dist_to_poly(hp, &gpts) <= 14.0
                } else {
                    false
                };
                if !near_step && !near_guide {
                    // Only allow adding control points on or near the curve itself
                } else {
                    let (wx, wy) = from_screen(hp);
                    let mut u = (wx / self.target_dx as f64).clamp(0.03, 0.97);
                    let mut v = (wy / self.target_dy as f64).clamp(0.0, 1.0);
                    // Avoid colliding with an existing control point's u
                    if self.control_points.iter().all(|&(eu, _)| (eu - u).abs() >= 0.015) {
                        let ins = self
                            .control_points
                            .partition_point(|&(eu, _)| eu < u);
                        let min_v = if ins == 0 {
                            0.0
                        } else {
                            self.control_points[ins - 1].1
                        };
                        let max_v = if ins >= self.control_points.len() {
                            1.0
                        } else {
                            self.control_points[ins].1
                        };
                        u = u.clamp(
                            if ins == 0 { 0.02 } else { self.control_points[ins - 1].0 + 0.015 },
                            if ins >= self.control_points.len() { 0.98 } else { self.control_points[ins].0 - 0.015 },
                        );
                        v = v.clamp(min_v, max_v.max(min_v));
                        self.control_points.insert(ins, (u, v));
                        // Keep the current curve form intact while placing points;
                        // PCHIP regeneration runs once the user drags a point.
                    }
                }
            }
        }

        // Subtle gridlines
        let g_step = ((span_x.max(span_y)) / 6.0).ceil().max(1.0);
        let gx0 = (min_x / g_step).floor() as i32;
        let gx1 = (max_x / g_step).ceil() as i32;
        let gy0 = (min_y / g_step).floor() as i32;
        let gy1 = (max_y / g_step).ceil() as i32;
        let grid_col = Color32::from_rgb(0xE4, 0xE9, 0xF2);
        for gx in gx0..=gx1 {
            let sx = to_screen(gx as f64 * g_step, 0.0).x;
            if sx >= rect.left() && sx <= rect.right() {
                painter.line_segment(
                    [pos2(sx, rect.top()), pos2(sx, rect.bottom())],
                    Stroke::new(1.0_f32, grid_col),
                );
            }
        }
        for gy in gy0..=gy1 {
            let sy = to_screen(0.0, gy as f64 * g_step).y;
            if sy >= rect.top() && sy <= rect.bottom() {
                painter.line_segment(
                    [pos2(rect.left(), sy), pos2(rect.right(), sy)],
                    Stroke::new(1.0_f32, grid_col),
                );
            }
        }

        let (plot_end_dx, plot_end_dy) =
            if self.curve_form == CurveForm::UserCurve && self.active_formula.is_none() && (cx != 0 || cy != 0) {
                (cx as i32, cy as i32)
            } else {
                (self.target_dx, self.target_dy)
            };

        // Target chord dashed line `(0,0) -> (plot_end_dx, plot_end_dy)`
        let p0 = to_screen(0.0, 0.0);
        let p1 = to_screen(plot_end_dx as f64, plot_end_dy as f64);
        draw_dashed_line(&painter, p0, p1, Stroke::new(1.0_f32, Color32::from_rgb(0x94, 0xA3, 0xB8)));

        // Origin & target markers
        painter.circle_filled(p0, 3.5, Color32::from_rgb(0x0F, 0x76, 0x6E));
        painter.circle_filled(p1, 4.0, colors::WIN_BLUE);

        // Hit-test & draw staircase steps
        let hover_pos = resp.hover_pos();
        let mut closest_step: Option<(f32, usize)> = None;

        for (step_idx, pts) in &step_paths {
            let spts: Vec<Pos2> = pts.iter().map(|&(x, y)| to_screen(x, y)).collect();
            if let Some(hp) = hover_pos {
                let d = dist_to_poly(hp, &spts);
                if d < 9.0 && closest_step.map(|(b, _)| d < b).unwrap_or(true) {
                    closest_step = Some((d, *step_idx));
                }
            }

            let is_sel = self.selected_steps.contains(step_idx);
            let is_hov = self.hovered_plot_step == Some(*step_idx);
            let (col, width): (Color32, f32) = if is_sel {
                (colors::WIN_BLUE, 3.0_f32)
            } else if is_hov {
                (colors::SELECTED_LINE_RED, 2.5_f32)
            } else {
                (Color32::from_rgb(0x0F, 0x76, 0x6E), 2.0_f32)
            };

            if spts.len() >= 2 {
                painter.add(egui::Shape::line(spts, Stroke::new(width, col)));
            }
        }

        self.hovered_plot_step = closest_step.map(|(_, idx)| idx);
        if resp.clicked() {
            if let Some((_, idx)) = closest_step {
                self.select_single(idx);
            }
        }

        // Optional smooth PCHIP guide curve & interactive control points
        if !self.control_points.is_empty() && plot_end_dx != 0 && plot_end_dy != 0 {
            let mut guide_pts = Vec::with_capacity(65);
            for k in 0..=64 {
                let u = k as f64 / 64.0;
                let v = stoll_kalip_editoru::math::curves::eval_pchip_norm(u, &self.control_points);
                guide_pts.push(to_screen(
                    u * plot_end_dx as f64,
                    v * plot_end_dy as f64,
                ));
            }
            painter.add(egui::Shape::line(
                guide_pts,
                Stroke::new(1.5_f32, Color32::from_rgb(0x3B, 0x82, 0xF6)),
            ));
            for (ci, &(u, v)) in self.control_points.iter().enumerate() {
                let sp = to_screen(u * plot_end_dx as f64, v * plot_end_dy as f64);
                let active = self.dragging_ctrl_idx == Some(ci) || hovered_ctrl == Some(ci);
                let stroke_col = if active {
                    colors::SELECTED_LINE_RED
                } else {
                    colors::WIN_BLUE
                };
                painter.circle_filled(sp, 5.5, Color32::WHITE);
                painter.circle_stroke(sp, 5.5, Stroke::new(2.0_f32, stroke_col));
            }
        }

        // Top-left caption badge
        let title_txt = format!(
            "{} ({} {})",
            self.active_curve_label(),
            self.steps.len(),
            tr_en("basamak", "steps")
        );
        painter.text(
            pos2(rect.left() + 6.0, rect.top() + 5.0),
            Align2::LEFT_TOP,
            title_txt,
            bold_font(10.5),
            colors::TEXT_BLACK,
        );

        // Top-right "Noktaları temizle" button when spline control points are active
        if !self.control_points.is_empty() {
            let clr_rect = Rect::from_min_size(pos2(rect.right() - 104.0, rect.top() + 4.0), vec2(98.0, 18.0));
            let clr_resp = ui.interact(clr_rect, ui.id().with("curve_clear_ctrl_pts"), egui::Sense::click());
            let bg = if clr_resp.hovered() {
                Color32::from_rgb(0xFE, 0xE2, 0xE2)
            } else {
                Color32::WHITE
            };
            painter.rect_filled(clr_rect, CornerRadius::same(2), bg);
            painter.rect_stroke(
                clr_rect,
                CornerRadius::same(2),
                Stroke::new(1.0_f32, colors::BORDER_MID),
                StrokeKind::Inside,
            );
            painter.text(
                clr_rect.center(),
                Align2::CENTER_CENTER,
                tr_en("Noktaları temizle", "Clear points"),
                regular_font(9.5),
                colors::TEXT_BLACK,
            );
            if clr_resp.clicked() {
                self.control_points.clear();
                self.dragging_ctrl_idx = None;
                self.active_formula = None;
                self.curve_form = CurveForm::UserCurve;
            }
        }

        // Bottom-left endpoint readout + bottom-right hint
        painter.text(
            pos2(rect.left() + 6.0, rect.bottom() - 5.0),
            Align2::LEFT_BOTTOM,
            format!("(0, 0) -> ({}, {})", self.target_dx, self.target_dy),
            regular_font(10.0),
            colors::TEXT_SECONDARY,
        );
        painter.text(
            pos2(rect.right() - 6.0, rect.bottom() - 5.0),
            Align2::RIGHT_BOTTOM,
            tr_en(
                "Sağ tık: nokta ekle/sil • Sürükle: kavis",
                "Right-click: add/remove point • Drag: curve",
            ),
            regular_font(9.5),
            colors::TEXT_SECONDARY,
        );
        if hovered_ctrl.is_some() {
            resp.on_hover_text(tr_en(
                "Sürükle: kavis ayarla • Sağ tık: bu noktayı sil",
                "Drag: adjust curve • Right-click: remove point",
            ));
        }
    }

    fn parity_mode(&self, side: LineSide) -> CourseParityMode {
        if self.single_system {
            match side {
                LineSide::Left => CourseParityMode::SingleSystemLeftOdd,
                LineSide::Right => CourseParityMode::SingleSystemRightEven,
            }
        } else if self.even_courses {
            CourseParityMode::EvenCourses
        } else {
            CourseParityMode::Any
        }
    }

    fn step_drive(&self) -> CurveStepDrive {
        match self.step_axis_mode {
            StepAxisMode::Width => CurveStepDrive::ByWidth,
            StepAxisMode::Height => CurveStepDrive::ByHeight,
        }
    }

    fn apply_target_size_change(&mut self, side: LineSide) {
        if self.active_formula.is_some() || !self.control_points.is_empty() {
            self.has_chosen_formula = true;
            self.regenerate_formula(side);
        } else if !self.steps.is_empty() {
            self.editing_cell = None;
            self.editing_pristine = false;
            let tmp = CurveData {
                function: CurveForm::UserCurve.to_id(),
                steps: self.steps.clone(),
                raw: Default::default(),
            };
            self.steps = resample_user_curve(&tmp, self.target_dx, self.target_dy);
            self.renumber_local_steps();
            self.table_gen = self.table_gen.wrapping_add(1);
            let len = self.steps.len();
            self.selected_steps.retain(|&i| i < len);
            if len == 0 {
                self.anchor_step = None;
                self.focused_cell = None;
            } else {
                if let Some(a) = self.anchor_step {
                    self.anchor_step = Some(a.min(len - 1));
                }
                if let Some((r, c)) = self.focused_cell {
                    self.focused_cell = Some((r.min(len - 1), c.min(7)));
                }
            }
            self.has_chosen_formula = true;
        }
    }

    fn regenerate_formula(&mut self, side: LineSide) {
        self.editing_cell = None;
        self.editing_pristine = false;
        let (nw, ww, fw) = self.default_widths;
        let sx = if self.target_dx < 0 {
            -self.step_x_mag
        } else {
            self.step_x_mag
        };
        let sy = if self.target_dy < 0 {
            -self.step_y_mag
        } else {
            self.step_y_mag
        };
        let params = CurveGenParams {
            curve_form: if self.reverse_j_active {
                CurveForm::JCurve
            } else {
                self.curve_form
            },
            total_dx: self.target_dx,
            total_dy: self.target_dy,
            step_x: sx,
            step_y: sy,
            narrowing_width: nw,
            widening_width: ww,
            fade_out_width: fw,
            parity_mode: self.parity_mode(side),
            step_drive: self.step_drive(),
            reverse_j: self.reverse_j_active,
            min_step_height: self.min_step_height,
            j_depth: self.j_depth,
            control_points: self.control_points.clone(),
        };
        let eff_mult = if self.row_multiple >= 2 {
            self.row_multiple
        } else if self.even_courses {
            2
        } else {
            1
        };
        if eff_mult >= 3 {
            let abs_dy = self.target_dy.abs();
            let (steps, rem_dy) = generate_curve_steps_with_row_multiple(&params, eff_mult);
            let mut msgs: Vec<String> = Vec::new();
            if params.min_step_height > 0 {
                let eff_min_h = ((params.min_step_height + eff_mult - 1) / eff_mult) * eff_mult;
                let feas_params = CurveGenParams {
                    parity_mode: CourseParityMode::Any,
                    min_step_height: eff_min_h,
                    control_points: Vec::new(),
                    ..params
                };
                let feas = check_curve_feasibility(&feas_params);
                if !feas.feasible {
                    if let Some(w) = feas.warning_tr {
                        msgs.push(w);
                    }
                }
            }
            if rem_dy != 0 {
                let rem_abs = rem_dy.abs();
                msgs.push(if is_en() {
                    format!(
                        "Total height must be a multiple of {eff_mult} for Row Mult. {eff_mult} (current: {abs_dy}). Remainder {rem_abs} rows added to last step."
                    )
                } else {
                    format!(
                        "May Katı {eff_mult} için toplam boy {eff_mult}'ün katı olmalıdır (mevcut: {abs_dy}). Artan {rem_abs} may son basamağa eklendi."
                    )
                });
            }
            self.notice = if msgs.is_empty() {
                None
            } else {
                Some((msgs.join("\n"), true))
            };
            self.steps = steps;
        } else {
            let feas = check_curve_feasibility(&params);
            if !feas.feasible {
                self.notice = feas.warning_tr.map(|w| (w, true));
            } else {
                self.notice = None;
            }
            self.steps = generate_curve_steps(&params);
        }
        let (gen_dx, gen_dy) = curve_steps_sum_slice(&self.steps);
        if (self.target_dx != 0 || self.target_dy != 0)
            && (gen_dx != self.target_dx || gen_dy != self.target_dy)
        {
            self.notice = Some((
                if is_en() {
                    format!(
                        "Warning: Formula total ({gen_dy}×{gen_dx}) does not match target ({}×{})! Please check the table before clicking OK.",
                        self.target_dy, self.target_dx
                    )
                } else {
                    format!(
                        "Uyarı: Formül toplamı ({gen_dy}×{gen_dx}) hedef ölçüyle ({}×{}) uyuşmuyor! Tamam'a basmadan önce tabloyu kontrol edin.",
                        self.target_dy, self.target_dx
                    )
                },
                true,
            ));
        }
        self.table_gen = self.table_gen.wrapping_add(1);
        self.selected_steps.clear();
        if !self.steps.is_empty() {
            self.selected_steps.push(0);
            self.anchor_step = Some(0);
            self.focused_cell = Some((0, 1));
        } else {
            self.anchor_step = None;
            self.focused_cell = None;
        }
    }

    fn insert_step_at_cursor(&mut self) {
        let pos = self.primary_step().unwrap_or(0).min(self.steps.len());
        let mut st = self.new_default_step();
        st.index = (pos + 1) as i32;
        self.steps.insert(pos, st);
        self.renumber_local_steps();
        self.table_gen = self.table_gen.wrapping_add(1);
        self.select_single(pos);
        self.focused_cell = Some((pos, 1));
        self.has_chosen_formula = true;
        self.active_formula = None;
        self.curve_form = CurveForm::UserCurve;
        self.reverse_j_active = false;
    }

    fn is_step_grouped(steps: &[CurveStep], idx: usize) -> bool {
        let s = &steps[idx];
        s.group_tag_id > 0
            || (s.group_tag_id == 0 && s.group_factor == 0)
            || (s.group_tag_id == 0
                && s.group_factor > 1
                && steps
                    .get(idx + 1)
                    .is_some_and(|n| n.group_tag_id == 0 && n.group_factor == 0))
    }

    fn toggle_group_selected_steps(&mut self) {
        let valid: Vec<usize> = self
            .selected_steps
            .iter()
            .copied()
            .filter(|&i| i < self.steps.len())
            .collect();
        if valid.is_empty() {
            return;
        }
        let all_grouped = valid.iter().all(|&i| Self::is_step_grouped(&self.steps, i));
        if all_grouped {
            for &i in &valid {
                self.steps[i].group_tag_id = 0;
                self.steps[i].group_factor = 1;
            }
            normalize_curve_groups(&mut self.steps);
            self.has_chosen_formula = true;
            self.active_formula = None;
            self.curve_form = CurveForm::UserCurve;
            self.reverse_j_active = false;
            self.notice = None;
        } else if valid.len() < 2 {
            self.notice = Some((
                tr_en(
                    "Gruplamak için en az 2 bitişik satır seçin.",
                    "Select at least 2 adjacent rows to group.",
                )
                .into(),
                true,
            ));
        } else if !valid.windows(2).all(|w| w[1] == w[0] + 1) {
            self.notice = Some((
                tr_en(
                    "Gruplamak için bitişik satırları seçin.",
                    "Select adjacent rows to group.",
                )
                .into(),
                true,
            ));
        } else {
            let next_g = self
                .steps
                .iter()
                .map(|s| s.group_tag_id)
                .max()
                .unwrap_or(0)
                + 1;
            let head_gf = self.steps[valid[0]].group_factor.max(1);
            for (k, &i) in valid.iter().enumerate() {
                self.steps[i].group_tag_id = next_g;
                self.steps[i].group_factor = if k == 0 { head_gf } else { 0 };
            }
            normalize_curve_groups(&mut self.steps);
            self.has_chosen_formula = true;
            self.active_formula = None;
            self.curve_form = CurveForm::UserCurve;
            self.reverse_j_active = false;
            self.notice = None;
        }
    }

    fn delete_selected_steps(&mut self) {
        self.editing_cell = None;
        self.editing_pristine = false;
        if self.steps.len() <= 1 {
            return;
        }
        let mut to_del: Vec<usize> = self
            .selected_steps
            .iter()
            .copied()
            .filter(|&i| i < self.steps.len())
            .collect();
        if to_del.is_empty() {
            return;
        }
        to_del.sort_unstable();
        to_del.dedup();
        let first_deleted = to_del.first().copied().unwrap_or(0);
        for idx in to_del.into_iter().rev() {
            self.steps.remove(idx);
        }
        normalize_curve_groups(&mut self.steps);
        self.renumber_local_steps();
        self.table_gen = self.table_gen.wrapping_add(1);
        self.selected_steps.clear();
        if !self.steps.is_empty() {
            let next_r = first_deleted.min(self.steps.len() - 1);
            self.select_single(next_r);
            self.focused_cell = Some((next_r, 1));
        } else {
            self.anchor_step = None;
            self.focused_cell = None;
        }
        self.has_chosen_formula = true;
        self.active_formula = None;
        self.curve_form = CurveForm::UserCurve;
        self.reverse_j_active = false;
    }

    fn copy_selected_steps_to_clipboard(&mut self) {
        let mut idxs: Vec<usize> = self
            .selected_steps
            .iter()
            .copied()
            .filter(|&i| i < self.steps.len())
            .collect();
        idxs.sort_unstable();
        idxs.dedup();
        if !idxs.is_empty() {
            self.copied_steps = idxs.into_iter().map(|i| self.steps[i].clone()).collect();
        }
    }

    fn paste_steps_from_clipboard(&mut self) {
        if self.copied_steps.is_empty() {
            return;
        }
        let pos = self
            .selected_steps
            .iter()
            .max()
            .map(|&i| (i + 1).min(self.steps.len()))
            .unwrap_or(self.steps.len());
        let count = self.copied_steps.len();
        for (k, cp) in self.copied_steps.clone().into_iter().enumerate() {
            self.steps.insert(pos + k, cp);
        }
        self.renumber_local_steps();
        self.table_gen = self.table_gen.wrapping_add(1);
        self.selected_steps = (pos..pos + count).collect();
        self.anchor_step = Some(pos);
        self.focused_cell = Some((pos, 1));
        self.has_chosen_formula = true;
        self.active_formula = None;
        self.curve_form = CurveForm::UserCurve;
        self.reverse_j_active = false;
    }

    fn new_default_step(&self) -> CurveStep {
        let (nw, ww, fw) = self.default_widths;
        CurveStep {
            step_width: 0,
            step_height: 0,
            factor: 1,
            narrowing_width: nw,
            widening_width: ww,
            fade_out_width: fw,
            ..CurveStep::default()
        }
    }

    fn renumber_local_steps(&mut self) {
        for (i, s) in self.steps.iter_mut().enumerate() {
            s.index = (i + 1) as i32;
            s.tag_id = s.index;
            if s.factor < 1 {
                s.factor = 1;
            }
            s.raw.original_header = Some(format!("[KurvenLinie] = {}", s.index));
        }
    }

    fn commit_to_doc(
        &mut self,
        doc: &mut FormDocument,
        undo: &mut UndoStack,
        state: &mut UiState,
        req: CurveEditorRequest,
    ) {
        if !self.has_pending_changes() {
            return;
        }
        undo.push(tr_en("Çizgi editörü", "Line editor"), doc);
        let hdr = doc.header.clone();
        let is_mm_doc = hdr.input_format == stoll_kalip_editoru::model::InputFormat::Mm;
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
        if let Some(el) = doc.elements.get_mut(req.elem_idx) {
            let elem_type = el.element_type();
            let line_count = el.lines(req.side).len();
            let is_last_row = req.line_idx > 0 && req.line_idx + 1 == line_count;
            let sum_x_others: i32 = el
                .lines(req.side)
                .iter()
                .enumerate()
                .filter(|&(i, _)| i != req.line_idx)
                .map(|(_, l)| l.stitches)
                .sum();
            let guidelines = doc.guidelines.clone();
            if let Some(line) = el.lines_mut(req.side).get_mut(req.line_idx) {
                line.single_system_curve = self.single_system;
                if self.steps.is_empty() {
                    line.curve = None;
                    line.curve_meta = None;
                    line.kurven_form = 0;
                    line.child_order
                        .retain(|s| !matches!(s, KanteChildSlot::Curve));
                    line.stitches = self.target_dx;
                    line.rows = self.target_dy;
                    recalc_line_from_stitches_and_rows_for_side(line, &hdr, req.side);
                    stoll_kalip_editoru::math::apply_default_stufung_with_step(
                        line,
                        self.step_x_mag.max(1),
                    );
                } else {
                    normalize_curve_groups(&mut self.steps);
                    let prev_fn = line.function;
                    let save_form = self.effective_stoll_curve_form();
                    apply_curve_to_line(line, &hdr, save_form, self.steps.clone());
                    let is_closing = is_last_row
                        && line.rows == 0
                        && (line.default_widening == 1 || sum_x_others + line.stitches == 0);
                    auto_detect_line_function_in_context(
                        line,
                        req.line_idx == 0,
                        is_closing,
                        req.side == LineSide::Left,
                        elem_type,
                    );
                    let (fn_nw, fn_ww, fn_fw) = Self::effective_default_widths(
                        line,
                        elem_type,
                        req.line_idx,
                        line_count,
                        req.side,
                        &guidelines,
                    );
                    self.default_widths = (fn_nw, fn_ww, fn_fw);
                    self.is_widening = line.function == LineFunction::Widening;
                    // Preserve user's per-step width edits; only normalize opposite/unused width columns
                    // or populate defaults if the line's function changed.
                    if let Some(ref mut cv) = line.curve {
                        let fn_changed = line.function != prev_fn;
                        for st in &mut cv.steps {
                            match line.function {
                                LineFunction::Narrowing | LineFunction::NarrowingMulti => {
                                    if fn_changed && st.narrowing_width == 0 {
                                        st.narrowing_width = fn_nw;
                                    }
                                    st.widening_width = 0;
                                }
                                LineFunction::Widening => {
                                    st.narrowing_width = 0;
                                    if fn_changed && st.widening_width == 0 {
                                        st.widening_width = fn_ww;
                                    }
                                }
                                LineFunction::FadeOut => {
                                    st.narrowing_width = 0;
                                    st.widening_width = 0;
                                    if fn_changed && st.fade_out_width == 0 {
                                        st.fade_out_width = fn_fw;
                                    }
                                }
                                _ => {}
                            }
                        }
                        self.steps = cv.steps.clone();
                        // If all curve steps share a uniform narrowing/widening/fade-out width,
                        // keep the line's active module width (respecting `FuerAlleStrickarten`)
                        // synchronized so the main grid and M1plus stay 1:1 consistent.
                        if let Some(first_st) = cv.steps.first() {
                            let uniform_nw = cv
                                .steps
                                .iter()
                                .all(|s| s.narrowing_width == first_st.narrowing_width)
                                .then_some(first_st.narrowing_width);
                            let uniform_ww = cv
                                .steps
                                .iter()
                                .all(|s| s.widening_width == first_st.widening_width)
                                .then_some(first_st.widening_width);
                            let uniform_fw = cv
                                .steps
                                .iter()
                                .all(|s| s.fade_out_width == first_st.fade_out_width)
                                .then_some(first_st.fade_out_width);
                            match line.function {
                                LineFunction::Narrowing | LineFunction::NarrowingMulti => {
                                    if let (Some(w), Some(ref mut n)) =
                                        (uniform_nw, line.narrowing.as_mut())
                                    {
                                        stoll_kalip_editoru::math::operations::set_active_module_width_on_list(
                                            &mut n.modules,
                                            n.for_all_structures,
                                            w,
                                        );
                                    }
                                }
                                LineFunction::Widening => {
                                    if let (Some(w), Some(ref mut wd)) =
                                        (uniform_ww, line.widening.as_mut())
                                    {
                                        stoll_kalip_editoru::math::operations::set_active_module_width_on_list(
                                            &mut wd.modules,
                                            wd.for_all_structures,
                                            w,
                                        );
                                    }
                                }
                                _ => {}
                            }
                            if let (Some(w), Some(ref mut f)) = (uniform_fw, line.fade_out.as_mut())
                            {
                                stoll_kalip_editoru::math::operations::set_active_module_width_on_list(
                                    &mut f.modules,
                                    f.for_all_structures,
                                    w,
                                );
                            }
                        }
                        line.curve_meta = Some(CurveEditorMeta {
                            form: self.curve_form,
                            reverse_j: self.reverse_j_active,
                            drive_by_height: self.step_axis_mode == StepAxisMode::Height,
                            step_x_mag: self.step_x_mag,
                            step_y_mag: self.step_y_mag,
                            even_courses: self.even_courses || self.row_multiple == 2,
                            row_multiple: self.row_multiple.max(1),
                            single_system: self.single_system,
                            min_step_height: self.min_step_height,
                            j_depth: self.j_depth,
                            control_points: self.control_points.clone(),
                            steps_hash: compute_curve_steps_hash(&cv.steps),
                        });
                    }
                    self.target_dx = line.stitches;
                    self.target_dy = line.rows;
                }
                doc.dirty = true;
            }
            auto_sync_closing_line_for_side(doc, req.elem_idx, req.side);
            if req.side == LineSide::Left && doc.elements[req.elem_idx].mirrored {
                sync_mirrored_right_lines(doc, req.elem_idx);
            }
        }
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
        self.orig_form = self.effective_stoll_curve_form();
        self.orig_steps = self.steps.clone();
        self.orig_single_system = self.single_system;
        let (committed_dx, committed_dy) = if self.steps.is_empty() {
            (self.target_dx, self.target_dy)
        } else {
            curve_steps_sum_slice(&self.steps)
        };
        self.initial_dx = committed_dx;
        self.initial_dy = committed_dy;
        self.had_initial_curve = !self.steps.is_empty();
        state.set_status(
            if is_en() {
                format!(
                    "Curve updated (Row {}, {} - {} steps).",
                    req.line_idx + 1,
                    self.active_curve_label(),
                    self.steps.len()
                )
            } else {
                format!(
                    "Eğri güncellendi (Satır {}, {} - {} basamak).",
                    req.line_idx + 1,
                    self.active_curve_label(),
                    self.steps.len()
                )
            },
            false,
        );
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CurveTbIcon {
    LoadCurve,
    SaveCurve,
    Line,
    JCurve,
    SCurve,
    ReverseJCurve,
    UserCurve,
    FlipVertical,
    FlipHorizontal,
    InsertBefore,
    Append,
    DeleteSelected,
    ClearAll,
    Copy,
    Paste,
    Group,
    Props,
    ZoomFit,
}

fn tb_icon_btn(ui: &mut Ui, icon: CurveTbIcon, tooltip: &str, enabled: bool, active: bool) -> bool {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(vec2(26.0, 22.0), sense);
    let bg = if active {
        colors::WIN_BLUE_FILL
    } else if enabled && resp.hovered() {
        colors::WIN_BLUE_HOVER
    } else if enabled {
        Color32::from_rgb(0xE1, 0xE1, 0xE1)
    } else {
        Color32::from_rgb(0xE8, 0xE8, 0xE8)
    };
    let border = if active || (enabled && resp.hovered()) {
        colors::WIN_BLUE
    } else {
        colors::BORDER_MID
    };
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::ZERO, bg);
    painter.rect_stroke(
        rect,
        CornerRadius::ZERO,
        Stroke::new(1.0_f32, border),
        StrokeKind::Inside,
    );
    // Use exact original Stoll `formtable.dll` PE bitmap icons wherever available (`#48.6`)
    if let Some(stoll_icon) = match icon {
        CurveTbIcon::LoadCurve => Some(IconKind::CurveLoad),
        CurveTbIcon::SaveCurve => Some(IconKind::CurveSave),
        CurveTbIcon::Line => Some(IconKind::CurveLine),
        CurveTbIcon::JCurve => Some(IconKind::CurveJ),
        CurveTbIcon::ReverseJCurve => Some(IconKind::CurveReverseJ),
        CurveTbIcon::SCurve => Some(IconKind::CurveS),
        CurveTbIcon::UserCurve => Some(IconKind::CurveUser),
        CurveTbIcon::InsertBefore => Some(IconKind::CurveInsert),
        CurveTbIcon::Append => Some(IconKind::CurveAppend),
        CurveTbIcon::DeleteSelected => Some(IconKind::CurveDelete),
        CurveTbIcon::Copy => Some(IconKind::CurveCopy),
        CurveTbIcon::Paste => Some(IconKind::CurvePaste),
        CurveTbIcon::Group => Some(IconKind::CurveGroup),
        _ => None,
    } {
        paint_icon(painter, rect.shrink(2.0), stoll_icon, enabled);
    } else {
        paint_curve_tb_icon(painter, rect.shrink(4.0), icon, enabled, active);
    }
    let resp = resp.on_hover_text(tooltip);
    enabled && resp.clicked()
}

fn paint_curve_tb_icon(
    painter: &egui::Painter,
    r: Rect,
    icon: CurveTbIcon,
    enabled: bool,
    active: bool,
) {
    let dim = |c: Color32| -> Color32 {
        if enabled {
            c
        } else {
            Color32::from_rgb(0x98, 0x98, 0x98)
        }
    };
    let blk = dim(Color32::from_rgb(0x1E, 0x1E, 0x1E));
    let blu = dim(if active {
        colors::CURVE_GLYPH_BLUE
    } else {
        Color32::from_rgb(0x00, 0x45, 0xC8)
    });
    let red = dim(Color32::from_rgb(0xC8, 0x18, 0x18));
    let grn = dim(Color32::from_rgb(0x10, 0x82, 0x24));
    let c = r.center();

    match icon {
        CurveTbIcon::FlipVertical => {
            // Vertical flip `↕` (up & down arrows)
            let st = Stroke::new(1.4_f32, blk);
            let lx = c.x - 3.2;
            painter.line_segment([pos2(lx, r.bottom() - 1.0), pos2(lx, r.top() + 1.5)], st);
            painter.line_segment([pos2(lx, r.top() + 1.5), pos2(lx - 2.3, r.top() + 4.2)], st);
            painter.line_segment([pos2(lx, r.top() + 1.5), pos2(lx + 2.3, r.top() + 4.2)], st);
            let rx = c.x + 3.2;
            painter.line_segment([pos2(rx, r.top() + 1.0), pos2(rx, r.bottom() - 1.5)], st);
            painter.line_segment([pos2(rx, r.bottom() - 1.5), pos2(rx - 2.3, r.bottom() - 4.2)], st);
            painter.line_segment([pos2(rx, r.bottom() - 1.5), pos2(rx + 2.3, r.bottom() - 4.2)], st);
        }
        CurveTbIcon::FlipHorizontal => {
            // Horizontal flip `↔` (left & right arrows)
            let st = Stroke::new(1.4_f32, blk);
            let ty = c.y - 3.2;
            painter.line_segment([pos2(r.right() - 1.0, ty), pos2(r.left() + 1.5, ty)], st);
            painter.line_segment([pos2(r.left() + 1.5, ty), pos2(r.left() + 4.2, ty - 2.3)], st);
            painter.line_segment([pos2(r.left() + 1.5, ty), pos2(r.left() + 4.2, ty + 2.3)], st);
            let by = c.y + 3.2;
            painter.line_segment([pos2(r.left() + 1.0, by), pos2(r.right() - 1.5, by)], st);
            painter.line_segment([pos2(r.right() - 1.5, by), pos2(r.right() - 4.2, by - 2.3)], st);
            painter.line_segment([pos2(r.right() - 1.5, by), pos2(r.right() - 4.2, by + 2.3)], st);
        }
        CurveTbIcon::ClearAll => {
            // Stacked rows with red strike-through X
            for dy in [-3.5_f32, 0.0, 3.5] {
                painter.line_segment(
                    [pos2(r.left() + 1.0, c.y + dy), pos2(r.right() - 1.0, c.y + dy)],
                    Stroke::new(1.0_f32, blk),
                );
            }
            let st = Stroke::new(1.6_f32, red);
            painter.line_segment([pos2(r.left() + 2.0, r.top() + 1.5), pos2(r.right() - 2.0, r.bottom() - 1.5)], st);
            painter.line_segment([pos2(r.right() - 2.0, r.top() + 1.5), pos2(r.left() + 2.0, r.bottom() - 1.5)], st);
        }
        CurveTbIcon::Props => {
            // Classic sliders / properties card
            painter.rect_filled(r.shrink(1.0), CornerRadius::ZERO, Color32::WHITE);
            painter.rect_stroke(r.shrink(1.0), CornerRadius::ZERO, Stroke::new(1.0_f32, blk), StrokeKind::Inside);
            painter.line_segment([pos2(r.left() + 3.0, c.y - 2.5), pos2(r.right() - 3.0, c.y - 2.5)], Stroke::new(1.2_f32, blu));
            painter.line_segment([pos2(r.left() + 3.0, c.y + 1.5), pos2(r.right() - 3.0, c.y + 1.5)], Stroke::new(1.2_f32, blk));
            painter.circle_filled(pos2(c.x + 1.5, c.y - 2.5), 1.6, blu);
            painter.circle_filled(pos2(c.x - 1.5, c.y + 1.5), 1.6, blk);
        }
        CurveTbIcon::ZoomFit => {
            let st = Stroke::new(1.4_f32, blk);
            // Four outward corner brackets
            let d = 3.5;
            painter.line_segment([r.left_top(), pos2(r.left() + d, r.top())], st);
            painter.line_segment([r.left_top(), pos2(r.left(), r.top() + d)], st);
            painter.line_segment([r.right_top(), pos2(r.right() - d, r.top())], st);
            painter.line_segment([r.right_top(), pos2(r.right(), r.top() + d)], st);
            painter.line_segment([r.left_bottom(), pos2(r.left() + d, r.bottom())], st);
            painter.line_segment([r.left_bottom(), pos2(r.left(), r.bottom() - d)], st);
            painter.line_segment([r.right_bottom(), pos2(r.right() - d, r.bottom())], st);
            painter.line_segment([r.right_bottom(), pos2(r.right(), r.bottom() - d)], st);
            painter.circle_stroke(c, 2.2, Stroke::new(1.2_f32, blu));
        }
        CurveTbIcon::LoadCurve
        | CurveTbIcon::SaveCurve
        | CurveTbIcon::Line
        | CurveTbIcon::JCurve
        | CurveTbIcon::ReverseJCurve
        | CurveTbIcon::SCurve
        | CurveTbIcon::UserCurve
        | CurveTbIcon::InsertBefore
        | CurveTbIcon::Append
        | CurveTbIcon::DeleteSelected
        | CurveTbIcon::Copy
        | CurveTbIcon::Paste
        | CurveTbIcon::Group => {
            // Handled via `paint_icon` above; fallback keeps match exhaustive without dead code.
            let _ = grn;
        }
    }
}

/// Mutually exclusive step-axis control: radio toggle + `[-]` + editable numeric input + `[+]`.
fn curve_step_axis_spinner(
    ui: &mut Ui,
    active_mode: &mut StepAxisMode,
    my_mode: StepAxisMode,
    label: &str,
    edit_id: (&'static str, u64),
    val: &mut i32,
) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 3.0;
        if win32_radio(ui, active_mode, my_mode, label).changed() {
            changed = true;
        }
        let enabled = *active_mode == my_mode;
        if win32_button(ui, "-", vec2(18.0, 20.0), enabled && *val > 1).clicked() {
            *val = (*val - 1).clamp(1, 99);
            changed = true;
        }
        if let Some(txt) = win32_numeric_text_edit(ui, edit_id, val.to_string(), 34.0, enabled) {
            if let Ok(parsed) = txt.trim().parse::<i32>() {
                let clamped = parsed.clamp(1, 99);
                if clamped != *val {
                    *val = clamped;
                    changed = true;
                }
            }
        }
        if win32_button(ui, "+", vec2(18.0, 20.0), enabled && *val < 99).clicked() {
            *val = (*val + 1).clamp(1, 99);
            changed = true;
        }
    });
    changed
}

#[derive(Clone, Copy)]
enum CurveEditMove {
    Stay,
    Delta(i32, i32),
    Tab(bool),
}

enum CurveEditNavAction {
    None,
    Cancel,
    Move(CurveEditMove),
}

enum CurveCellEditOutcome {
    Continue,
    Cancel,
    Commit(CurveEditMove),
}

fn next_curve_editable_cell(
    row_count: usize,
    cur_r: usize,
    cur_c: usize,
    forward: bool,
) -> (usize, usize) {
    if row_count == 0 {
        return (cur_r, cur_c);
    }
    let mut r = cur_r.min(row_count - 1);
    let mut c = cur_c.clamp(0, 7);
    if forward {
        if c < 7 {
            c = (c + 1).max(1);
            return (r, c);
        }
        if r + 1 < row_count {
            r += 1;
            return (r, 1);
        }
    } else {
        if c > 1 {
            return (r, c - 1);
        }
        if r > 0 {
            r -= 1;
            return (r, 7);
        }
    }
    (cur_r, cur_c)
}

fn show_curve_cell_text_edit(
    ui: &mut Ui,
    cell_r: Rect,
    te_id: egui::Id,
    edit_init_id: egui::Id,
    cell_key: (u64, usize, usize),
    buf: &mut String,
    pristine: &mut bool,
    font_sz: f32,
) -> CurveCellEditOutcome {
    let already_inited = ui
        .ctx()
        .data(|d| d.get_temp::<(u64, usize, usize)>(edit_init_id))
        == Some(cell_key);

    let nav = if already_inited {
        consume_curve_text_edit_nav_keys(ui.ctx(), te_id, buf)
    } else {
        CurveEditNavAction::None
    };

    match nav {
        CurveEditNavAction::Cancel => return CurveCellEditOutcome::Cancel,
        CurveEditNavAction::Move(mv) => return CurveCellEditOutcome::Commit(mv),
        CurveEditNavAction::None => {}
    }

    if !already_inited {
        ui.ctx().memory_mut(|m| m.request_focus(te_id));
        let mut pre_state = egui::TextEdit::load_state(ui.ctx(), te_id).unwrap_or_default();
        let len = buf.chars().count();
        pre_state.cursor.set_char_range(Some(
            egui::text::CCursorRange::two(
                egui::text::CCursor::new(0),
                egui::text::CCursor::new(len),
            ),
        ));
        pre_state.store(ui.ctx(), te_id);
    } else if ui.input(|i| {
        i.key_pressed(Key::ArrowLeft)
            || i.key_pressed(Key::ArrowRight)
            || i.key_pressed(Key::Home)
            || i.key_pressed(Key::End)
            || i.key_pressed(Key::Backspace)
            || i.key_pressed(Key::Delete)
    }) {
        *pristine = false;
    }

    let prev_buf = buf.clone();
    let edit_rect = cell_r.shrink(1.0);
    let mut child_ui = ui.new_child(egui::UiBuilder::new().max_rect(edit_rect));
    let te = egui::TextEdit::singleline(buf)
        .id(te_id)
        .font(regular_font(font_sz))
        .horizontal_align(egui::Align::RIGHT)
        .frame(false)
        .desired_width(edit_rect.width());
    let output = te.show(&mut child_ui);
    let resp = output.response;
    let mut te_state = output.state;

    if apply_pristine_zero_guard(&prev_buf, buf, pristine) {
        let len = buf.chars().count();
        te_state.cursor.set_char_range(Some(
            egui::text::CCursorRange::one(egui::text::CCursor::new(len)),
        ));
        te_state.clone().store(ui.ctx(), resp.id);
    } else if *buf != prev_buf {
        *pristine = false;
    }

    if !already_inited {
        resp.request_focus();
        if *pristine {
            let len = buf.chars().count();
            te_state.cursor.set_char_range(Some(
                egui::text::CCursorRange::two(
                    egui::text::CCursor::new(0),
                    egui::text::CCursor::new(len),
                ),
            ));
            te_state.store(ui.ctx(), resp.id);
        }
        ui.ctx().data_mut(|d| d.insert_temp(edit_init_id, cell_key));
    } else if resp.lost_focus() {
        return CurveCellEditOutcome::Commit(CurveEditMove::Stay);
    }

    CurveCellEditOutcome::Continue
}

fn consume_curve_text_edit_nav_keys(
    ctx: &egui::Context,
    te_id: egui::Id,
    buf: &str,
) -> CurveEditNavAction {
    let char_len = buf.chars().count();
    let (at_start, at_end) = if let Some(te_state) = egui::TextEdit::load_state(ctx, te_id) {
        if let Some(range) = te_state.cursor.char_range() {
            let p = range.primary.index;
            let s = range.secondary.index;
            (p == 0 && s == 0, p == char_len && s == char_len)
        } else {
            (true, true)
        }
    } else {
        (true, true)
    };

    ctx.input_mut(|i| {
        let none = egui::Modifiers::NONE;
        let shift = egui::Modifiers::SHIFT;
        if i.consume_key(none, Key::Escape) {
            return CurveEditNavAction::Cancel;
        }
        if i.consume_key(none, Key::Enter) || i.consume_key(shift, Key::Enter) {
            return CurveEditNavAction::Move(CurveEditMove::Delta(1, 0));
        }
        if i.consume_key(none, Key::ArrowUp) {
            return CurveEditNavAction::Move(CurveEditMove::Delta(-1, 0));
        }
        if i.consume_key(none, Key::ArrowDown) {
            return CurveEditNavAction::Move(CurveEditMove::Delta(1, 0));
        }
        if i.consume_key(shift, Key::Tab) {
            return CurveEditNavAction::Move(CurveEditMove::Tab(false));
        }
        if i.consume_key(none, Key::Tab) {
            return CurveEditNavAction::Move(CurveEditMove::Tab(true));
        }
        if at_start && i.consume_key(none, Key::ArrowLeft) {
            return CurveEditNavAction::Move(CurveEditMove::Delta(0, -1));
        }
        if at_end && i.consume_key(none, Key::ArrowRight) {
            return CurveEditNavAction::Move(CurveEditMove::Delta(0, 1));
        }
        CurveEditNavAction::None
    })
}

fn paint_win32_curve_titlebar(
    ui: &mut Ui,
    title: &str,
    win_id: egui::Id,
    default_pos: egui::Pos2,
) -> bool {
    let w = ui.available_width().floor().max(240.0);
    let (bar_rect, _) = ui.allocate_exact_size(vec2(w, 26.0), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(bar_rect, CornerRadius::ZERO, Color32::WHITE);
    painter.line_segment(
        [bar_rect.left_bottom(), bar_rect.right_bottom()],
        Stroke::new(1.0_f32, Color32::from_rgb(0xDC, 0xDC, 0xDC)),
    );

    let close_rect = Rect::from_min_max(
        pos2(bar_rect.right() - 34.0, bar_rect.top()),
        pos2(bar_rect.right(), bar_rect.bottom() - 1.0),
    );
    let close_resp = ui.interact(close_rect, ui.id().with("curve_close_x"), Sense::click());
    crate::ui::theme::handle_titlebar_drag(ui, win_id, bar_rect, close_rect, default_pos);
    let hov = close_resp.hovered();
    if hov {
        painter.rect_filled(close_rect, CornerRadius::ZERO, Color32::from_rgb(0xE8, 0x11, 0x23));
    }
    let xc = close_rect.center();
    let x_st = Stroke::new(1.1_f32, if hov { Color32::WHITE } else { colors::TEXT_BLACK });
    painter.line_segment([pos2(xc.x - 4.5, xc.y - 4.5), pos2(xc.x + 4.5, xc.y + 4.5)], x_st);
    painter.line_segment([pos2(xc.x - 4.5, xc.y + 4.5), pos2(xc.x + 4.5, xc.y - 4.5)], x_st);

    let text_clip = Rect::from_min_max(
        pos2(bar_rect.left() + 8.0, bar_rect.top()),
        pos2(close_rect.left() - 6.0, bar_rect.bottom()),
    );
    painter.with_clip_rect(text_clip).text(
        pos2(text_clip.left(), bar_rect.center().y),
        Align2::LEFT_CENTER,
        title,
        regular_font(11.5),
        colors::TEXT_BLACK,
    );
    close_resp.clicked()
}

fn draw_dashed_line(painter: &egui::Painter, a: Pos2, b: Pos2, stroke: Stroke) {
    let delta = b - a;
    let len = delta.length();
    if len < 1.0 {
        return;
    }
    let dir = delta / len;
    let dash = 5.0;
    let gap = 4.0;
    let mut t = 0.0;
    while t < len {
        let t2 = (t + dash).min(len);
        painter.line_segment([a + dir * t, a + dir * t2], stroke);
        t += dash + gap;
    }
}

fn dist_to_poly(p: Pos2, pts: &[Pos2]) -> f32 {
    let mut best = f32::INFINITY;
    for w in pts.windows(2) {
        let ab = w[1] - w[0];
        let lsq = ab.length_sq();
        let d = if lsq < 1e-6 {
            p.distance(w[0])
        } else {
            let t = ((p - w[0]).dot(ab) / lsq).clamp(0.0, 1.0);
            p.distance(w[0] + ab * t)
        };
        if d < best {
            best = d;
        }
    }
    best
}

/// Attach the main `Kalıp Editörü` window as the Win32 owner (`GWLP_HWNDPARENT`) of the
/// `Çizgi editörü` OS window so Windows ALWAYS keeps `Çizgi editörü` above `Kalıp Editörü`
/// in both Normal and AlwaysOnTop modes (even when the user clicks `Kalıp Editörü`).
#[cfg(windows)]
fn attach_curve_window_owner(always_on_top: bool) -> bool {
    type Hwnd = isize;
    const GWLP_HWNDPARENT: i32 = -8;
    const HWND_TOP: Hwnd = 0;
    const HWND_TOPMOST: Hwnd = -1;
    const SWP_NOSIZE: u32 = 0x0001;
    const SWP_NOMOVE: u32 = 0x0002;
    const SWP_NOACTIVATE: u32 = 0x0010;

    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentThreadId() -> u32;
    }

    #[link(name = "user32")]
    extern "system" {
        fn EnumThreadWindows(
            dw_thread_id: u32,
            lpfn: extern "system" fn(Hwnd, isize) -> i32,
            lparam: isize,
        ) -> i32;
        fn IsWindowVisible(hwnd: Hwnd) -> i32;
        fn GetWindowTextW(hwnd: Hwnd, lp_string: *mut u16, n_max_count: i32) -> i32;
        fn SetWindowLongPtrW(hwnd: Hwnd, n_index: i32, dw_new_long: isize) -> isize;
        fn SetWindowPos(
            hwnd: Hwnd,
            hwnd_insert_after: Hwnd,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            u_flags: u32,
        ) -> i32;
    }

    struct Found {
        main_hwnd: Hwnd,
        curve_hwnd: Hwnd,
    }

    extern "system" fn enum_proc(hwnd: Hwnd, lparam: isize) -> i32 {
        unsafe {
            if IsWindowVisible(hwnd) == 0 {
                return 1;
            }
            let mut buf = [0u16; 256];
            let len = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
            if len <= 0 {
                return 1;
            }
            let title = String::from_utf16_lossy(&buf[..len as usize]);
            let found = &mut *(lparam as *mut Found);
            if title.starts_with("Çizgi editörü") || title.starts_with("Line editor") {
                found.curve_hwnd = hwnd;
            } else if title.contains("Kalıp Editörü")
                || title.contains("Shape Editor")
                || title.contains("Pattern Editor")
                || found.main_hwnd == 0
            {
                found.main_hwnd = hwnd;
            }
        }
        1
    }

    let mut found = Found {
        main_hwnd: 0,
        curve_hwnd: 0,
    };
    unsafe {
        let tid = GetCurrentThreadId();
        EnumThreadWindows(tid, enum_proc, (&mut found as *mut Found) as isize);
        if found.curve_hwnd != 0 && found.main_hwnd != 0 && found.curve_hwnd != found.main_hwnd {
            SetWindowLongPtrW(found.curve_hwnd, GWLP_HWNDPARENT, found.main_hwnd);
            let insert_after = if always_on_top { HWND_TOPMOST } else { HWND_TOP };
            SetWindowPos(
                found.curve_hwnd,
                insert_after,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
            return true;
        }
    }
    false
}

#[cfg(not(windows))]
fn attach_curve_window_owner(_always_on_top: bool) -> bool {
    true
}

/// Detach Win32 owner and explicitly activate `Kalıp Editörü` right before `Çizgi editörü`
/// is destroyed so Windows never drops `Kalıp Editörü` behind other apps (e.g. Explorer).
#[cfg(windows)]
fn handoff_focus_from_curve_editor() {
    type Hwnd = isize;
    const GWLP_HWNDPARENT: i32 = -8;

    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentThreadId() -> u32;
    }

    #[link(name = "user32")]
    extern "system" {
        fn EnumThreadWindows(
            dw_thread_id: u32,
            lpfn: extern "system" fn(Hwnd, isize) -> i32,
            lparam: isize,
        ) -> i32;
        fn IsWindowVisible(hwnd: Hwnd) -> i32;
        fn GetWindowTextW(hwnd: Hwnd, lp_string: *mut u16, n_max_count: i32) -> i32;
        fn SetWindowLongPtrW(hwnd: Hwnd, n_index: i32, dw_new_long: isize) -> isize;
        fn BringWindowToTop(hwnd: Hwnd) -> i32;
        fn SetForegroundWindow(hwnd: Hwnd) -> i32;
    }

    struct Found {
        main_hwnd: Hwnd,
        curve_hwnd: Hwnd,
        props_hwnd: Hwnd,
    }

    extern "system" fn enum_proc(hwnd: Hwnd, lparam: isize) -> i32 {
        unsafe {
            if IsWindowVisible(hwnd) == 0 {
                return 1;
            }
            let mut buf = [0u16; 256];
            let len = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
            if len <= 0 {
                return 1;
            }
            let title = String::from_utf16_lossy(&buf[..len as usize]);
            let found = &mut *(lparam as *mut Found);
            if title.starts_with("Çizgi editörü") || title.starts_with("Line editor") {
                found.curve_hwnd = hwnd;
            } else if title.starts_with("Sol çizgiler")
                || title.starts_with("Sağ çizgiler")
                || title.starts_with("Left lines")
                || title.starts_with("Right lines")
            {
                found.props_hwnd = hwnd;
            } else if title.contains("Kalıp Editörü")
                || title.contains("Shape Editor")
                || title.contains("Pattern Editor")
                || found.main_hwnd == 0
            {
                found.main_hwnd = hwnd;
            }
        }
        1
    }

    let mut found = Found {
        main_hwnd: 0,
        curve_hwnd: 0,
        props_hwnd: 0,
    };
    unsafe {
        let tid = GetCurrentThreadId();
        EnumThreadWindows(tid, enum_proc, (&mut found as *mut Found) as isize);
        // Re-parent any open LinePropsDialog window from Curve Editor back to Main Window
        if found.props_hwnd != 0 && found.main_hwnd != 0 {
            SetWindowLongPtrW(found.props_hwnd, GWLP_HWNDPARENT, found.main_hwnd);
        }
        if found.curve_hwnd != 0 {
            SetWindowLongPtrW(found.curve_hwnd, GWLP_HWNDPARENT, 0);
        }
        if found.main_hwnd != 0 {
            BringWindowToTop(found.main_hwnd);
            SetForegroundWindow(found.main_hwnd);
        }
    }
}

#[cfg(not(windows))]
fn handoff_focus_from_curve_editor() {}

/// Re-focus `Çizgi editörü` after an OS `rfd::FileDialog` closes.
#[cfg(windows)]
fn focus_curve_editor_window() {
    type Hwnd = isize;

    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentThreadId() -> u32;
    }

    #[link(name = "user32")]
    extern "system" {
        fn EnumThreadWindows(
            dw_thread_id: u32,
            lpfn: extern "system" fn(Hwnd, isize) -> i32,
            lparam: isize,
        ) -> i32;
        fn IsWindowVisible(hwnd: Hwnd) -> i32;
        fn GetWindowTextW(hwnd: Hwnd, lp_string: *mut u16, n_max_count: i32) -> i32;
        fn BringWindowToTop(hwnd: Hwnd) -> i32;
        fn SetForegroundWindow(hwnd: Hwnd) -> i32;
    }

    extern "system" fn enum_proc(hwnd: Hwnd, lparam: isize) -> i32 {
        unsafe {
            if IsWindowVisible(hwnd) == 0 {
                return 1;
            }
            let mut buf = [0u16; 256];
            let len = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
            if len <= 0 {
                return 1;
            }
            let title = String::from_utf16_lossy(&buf[..len as usize]);
            if title.starts_with("Çizgi editörü") || title.starts_with("Line editor") {
                *(lparam as *mut Hwnd) = hwnd;
            }
        }
        1
    }

    let mut curve_hwnd: Hwnd = 0;
    unsafe {
        let tid = GetCurrentThreadId();
        EnumThreadWindows(tid, enum_proc, (&mut curve_hwnd as *mut Hwnd) as isize);
        if curve_hwnd != 0 {
            BringWindowToTop(curve_hwnd);
            SetForegroundWindow(curve_hwnd);
        }
    }
}

#[cfg(not(windows))]
fn focus_curve_editor_window() {}

#[cfg(test)]
mod tests {
    use super::*;
    use stoll_kalip_editoru::math::expand_curve_steps;

    #[test]
    fn reverse_j_curve_closes_exactly_and_is_steep_then_gentle() {
        for (dx, dy, sx) in [(20, 60, 2), (-20, 60, -2), (17, 45, 3), (8, 40, 1)] {
            let steps = generate_curve_steps(&CurveGenParams {
                curve_form: CurveForm::JCurve,
                total_dx: dx,
                total_dy: dy,
                step_x: sx,
                narrowing_width: 6,
                reverse_j: true,
                ..Default::default()
            });
            let data = CurveData {
                function: CurveForm::UserCurve.to_id(),
                steps: steps.clone(),
                raw: Default::default(),
            };
            assert_eq!(curve_steps_sum_slice(&data.steps), (dx, dy), "closure failed for ({dx},{dy},{sx})");
            assert!(
                steps.first().unwrap().step_height >= steps.last().unwrap().step_height,
                "reverse J must start steeper than it ends for ({dx},{dy},{sx}): {steps:?}"
            );
        }
    }

    #[test]
    fn curve_editor_window_does_not_grow_across_frames() {
        let ctx = egui::Context::default();
        crate::ui::theme::configure_fonts(&ctx);
        crate::ui::theme::apply_win32_theme(&ctx);
        let mut doc = FormDocument::new_default_template();
        // Add a basic shape with a curved narrowing line
        stoll_kalip_editoru::math::add_element(&mut doc, stoll_kalip_editoru::model::ElementType::BasicShape, None);
        let steps = generate_curve_steps(&CurveGenParams {
            curve_form: CurveForm::JCurve,
            total_dx: 20,
            total_dy: 60,
            step_x: 2,
            ..Default::default()
        });
        if let Some(el) = doc.elements.get_mut(0) {
            let mut seg = stoll_kalip_editoru::model::LineSegment::default();
            seg.stitches = 20;
            seg.rows = 60;
            stoll_kalip_editoru::math::apply_curve_to_line(&mut seg, &doc.header, CurveForm::JCurve, steps);
            el.left_lines.push(seg);
        }
        let mut undo = UndoStack::default();
        let mut state = UiState::default();
        state.curve_editor_req = Some(CurveEditorRequest {
            elem_idx: 0,
            side: LineSide::Left,
            line_idx: doc.elements[0].left_lines.len() - 1,
        });
        let mut dlg = CurveEditorDialogState::default();

        let mut sizes: Vec<egui::Vec2> = Vec::new();
        let raw_input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1280.0, 860.0))),
            ..Default::default()
        };
        for _ in 0..25 {
            let _ = ctx.run(raw_input.clone(), |ctx| {
                dlg.show(ctx, &mut doc, &mut undo, &mut state);
            });
            if let Some(area) = ctx.memory(|m| m.area_rect(egui::Id::new("curve_editor_modal"))) {
                sizes.push(area.size());
            }
        }
        assert!(sizes.len() >= 20);
        let first_stable = sizes[2];
        for (frame_idx, sz) in sizes.iter().enumerate().skip(2) {
            assert!(
                (sz.x - first_stable.x).abs() < 0.5 && (sz.y - first_stable.y).abs() < 0.5,
                "window grew on frame {frame_idx}: first_stable={first_stable:?}, got={sz:?}, all={sizes:?}"
            );
        }
    }

    #[test]
    fn unselected_initial_preset_slash_commit_and_cift_may_reopen() {
        let ctx = egui::Context::default();
        crate::ui::theme::configure_fonts(&ctx);
        crate::ui::theme::apply_win32_theme(&ctx);

        let mut doc = FormDocument::new_default_template();
        let hdr = doc.header.clone();
        let mut seg = stoll_kalip_editoru::model::LineSegment {
            index: 1,
            tag_id: 1,
            stitches: 10,
            rows: 30,
            function: LineFunction::Narrowing,
            ..Default::default()
        };
        recalc_line_from_stitches_and_rows_for_side(&mut seg, &hdr, LineSide::Left);
        doc.elements[0].left_lines.push(seg);

        let mut undo = UndoStack::default();
        let mut state = UiState::default();
        state.user_settings.default_even_courses = false;
        let req = CurveEditorRequest {
            elem_idx: 0,
            side: LineSide::Left,
            line_idx: 0,
        };
        state.curve_editor_req = Some(req);

        let mut dlg = CurveEditorDialogState::default();
        let raw_input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1280.0, 860.0))),
            ..Default::default()
        };
        let _ = ctx.run(raw_input.clone(), |ctx| {
            dlg.show(ctx, &mut doc, &mut undo, &mut state);
        });

        // 1. Opening on a line with NO [Kurve]: `/` (CurveForm::Line) is pre-selected
        assert!(dlg.has_chosen_formula);
        assert!(!dlg.had_initial_curve);
        assert_eq!(dlg.curve_form, CurveForm::Line);
        assert_eq!(dlg.active_formula, Some(CurveForm::Line));
        assert!(!dlg.steps.is_empty());
        assert_eq!(curve_steps_sum_slice(&dlg.steps), (10, 30));

        // Clicking Tamam immediately without extra clicks commits plain `/` (`Line` = 1)
        dlg.commit_to_doc(&mut doc, &mut undo, &mut state, req);

        let plain_curve = doc.elements[0].left_lines[0]
            .curve
            .as_ref()
            .expect("Tamam with pre-selected '/' must commit [Kurve]");
        assert_eq!(plain_curve.function, CurveForm::Line.to_id());

        // Cancel on a line without [Kurve] must still leave `line.curve == None`
        let mut doc_cancel = FormDocument::new_default_template();
        let mut cancel_seg = stoll_kalip_editoru::model::LineSegment {
            index: 1,
            tag_id: 1,
            stitches: 10,
            rows: 30,
            function: LineFunction::Narrowing,
            ..Default::default()
        };
        recalc_line_from_stitches_and_rows_for_side(&mut cancel_seg, &hdr, LineSide::Left);
        doc_cancel.elements[0].left_lines.push(cancel_seg);
        let mut state_cancel = UiState::default();
        state_cancel.curve_editor_req = Some(req);
        let mut dlg_cancel = CurveEditorDialogState::default();
        let _ = ctx.run(raw_input.clone(), |ctx| {
            dlg_cancel.show(ctx, &mut doc_cancel, &mut undo, &mut state_cancel);
        });
        assert!(dlg_cancel.has_chosen_formula);
        assert!(doc_cancel.elements[0].left_lines[0].curve.is_none());

        // 2b. User chooses `J` with `Çift May` and `step_x_mag = 2` -> commit saves UserCurve (5) so Stoll vecformeditor preserves exact steps
        dlg.curve_form = CurveForm::JCurve;
        dlg.even_courses = true;
        dlg.step_x_mag = 2;
        dlg.regenerate_formula(LineSide::Left);
        dlg.commit_to_doc(&mut doc, &mut undo, &mut state, req);

        let saved_curve = doc.elements[0].left_lines[0]
            .curve
            .as_ref()
            .expect("custom-stepped curve must be committed");
        assert_eq!(saved_curve.function, CurveForm::UserCurve.to_id());
        assert!(saved_curve.steps.iter().all(|s| s.step_height % 2 == 0));
        assert!(saved_curve.steps.iter().all(|s| s.step_width.abs() == 2));

        // 3. Reopening a fresh dialog with default_even_courses = false auto-detects `Çift May` = true, JCurve formula, while still saving as UserCurve (5)
        let mut dlg2 = CurveEditorDialogState::default();
        state.curve_editor_req = Some(req);
        let _ = ctx.run(raw_input, |ctx| {
            dlg2.show(ctx, &mut doc, &mut undo, &mut state);
        });
        assert!(dlg2.has_chosen_formula);
        assert!(dlg2.had_initial_curve);
        assert!(dlg2.even_courses, "Çift May must auto-detect on reopen from even step heights");
        assert_eq!(dlg2.active_formula, Some(CurveForm::JCurve));
        assert_eq!(dlg2.effective_stoll_curve_form(), CurveForm::UserCurve);
    }

    #[test]
    fn effective_stoll_curve_form_marks_pchip_and_j_depth_as_user_curve() {
        let mut dlg = CurveEditorDialogState::default();
        dlg.curve_form = CurveForm::Line;
        dlg.step_x_mag = 1;
        assert_eq!(dlg.effective_stoll_curve_form(), CurveForm::Line);

        dlg.control_points.push((0.5, 0.25));
        assert_eq!(dlg.effective_stoll_curve_form(), CurveForm::UserCurve);

        dlg.control_points.clear();
        dlg.j_depth = 3;
        assert_eq!(dlg.effective_stoll_curve_form(), CurveForm::UserCurve);
    }

    #[test]
    fn flip_vertical_preserves_native_zero_tag_repeat_blocks() {
        let mut steps = vec![
            CurveStep {
                index: 1,
                step_width: 1,
                step_height: 4,
                factor: 1,
                group_tag_id: 0,
                group_factor: 1,
                ..Default::default()
            },
            CurveStep {
                index: 2,
                step_width: 2,
                step_height: 2,
                factor: 1,
                group_tag_id: 0,
                group_factor: 3,
                ..Default::default()
            },
            CurveStep {
                index: 3,
                step_width: 1,
                step_height: 6,
                factor: 1,
                group_tag_id: 0,
                group_factor: 0,
                ..Default::default()
            },
            CurveStep {
                index: 4,
                step_width: 3,
                step_height: 2,
                factor: 1,
                group_tag_id: 0,
                group_factor: 1,
                ..Default::default()
            },
        ];
        let before_sum = curve_steps_sum_slice(&steps);
        let mut expected_rev = expand_curve_steps(&steps);
        expected_rev.reverse();

        reverse_curve_steps_preserving_groups(&mut steps);

        assert_eq!(curve_steps_sum_slice(&steps), before_sum);
        assert_eq!(expand_curve_steps(&steps), expected_rev);
        assert_eq!(steps[1].group_factor, 3);
        assert_eq!(steps[2].group_factor, 0);
    }

    #[test]
    fn delete_selected_steps_allows_clearing_all_steps() {
        let mut dlg = CurveEditorDialogState::default();
        dlg.steps = vec![
            CurveStep { index: 1, step_width: 1, step_height: 2, factor: 1, ..Default::default() },
            CurveStep { index: 2, step_width: 2, step_height: 4, factor: 1, ..Default::default() },
        ];
        dlg.selected_steps = vec![0, 1];
        dlg.delete_selected_steps();
        assert!(dlg.steps.is_empty());
        assert!(dlg.selected_steps.is_empty());
    }

    #[test]
    fn may_kati_3_preserves_exact_total_height_and_warns_on_remainder() {
        for (form, rev_j) in [
            (CurveForm::Line, false),
            (CurveForm::JCurve, false),
            (CurveForm::JCurve, true),
            (CurveForm::SCurve, false),
        ] {
            let mut dlg = CurveEditorDialogState::default();
            dlg.target_dy = 50;
            dlg.target_dx = 20;
            dlg.active_formula = Some(form);
            dlg.curve_form = form;
            dlg.reverse_j_active = rev_j;
            dlg.row_multiple = 3;
            dlg.step_x_mag = 1;
            dlg.regenerate_formula(LineSide::Left);

            let (sum_dx, sum_dy) = curve_steps_sum_slice(&dlg.steps);
            assert_eq!(sum_dx, 20, "dx mismatch for {form:?} rev={rev_j}");
            assert_eq!(sum_dy, 50, "dy mismatch for {form:?} rev={rev_j}");
            assert!(
                dlg.notice.as_ref().is_some_and(|(m, is_err)| *is_err && m.contains("Artan 2 may")),
                "expected remainder warning for {form:?}"
            );
            // Every step except possibly the last must be a multiple of 3
            for st in dlg.steps.iter().take(dlg.steps.len().saturating_sub(1)) {
                assert_eq!(st.step_height % 3, 0, "non-multiple step before tail: {st:?}");
            }
        }

        // Exact multiple (48 x 20 with May Katı = 3): all steps multiple of 3, no warning
        let mut dlg_exact = CurveEditorDialogState::default();
        dlg_exact.target_dy = 48;
        dlg_exact.target_dx = 20;
        dlg_exact.active_formula = Some(CurveForm::Line);
        dlg_exact.curve_form = CurveForm::Line;
        dlg_exact.row_multiple = 3;
        dlg_exact.regenerate_formula(LineSide::Left);
        assert_eq!(curve_steps_sum_slice(&dlg_exact.steps), (20, 48));
        assert!(dlg_exact.notice.is_none());
        assert!(dlg_exact.steps.iter().all(|s| s.step_height % 3 == 0));
    }
}

fn reverse_curve_steps_preserving_groups(steps: &mut Vec<CurveStep>) {
    let mut blocks: Vec<(Vec<CurveStep>, i32)> = Vec::new();
    let mut i = 0usize;
    while i < steps.len() {
        let gid = steps[i].group_tag_id;
        if gid > 0 {
            let mut end = i + 1;
            while end < steps.len() && steps[end].group_tag_id == gid {
                end += 1;
            }
            let gf = steps[i..end]
                .iter()
                .map(|s| s.group_factor)
                .max()
                .unwrap_or(1)
                .max(1);
            blocks.push((steps[i..end].to_vec(), gf));
            i = end;
        } else if steps[i].group_factor > 1
            && steps
                .get(i + 1)
                .is_some_and(|n| n.group_tag_id == 0 && n.group_factor == 0)
        {
            let gf = steps[i].group_factor.max(1);
            let mut end = i + 1;
            while end < steps.len() && steps[end].group_tag_id == 0 && steps[end].group_factor == 0
            {
                end += 1;
            }
            blocks.push((steps[i..end].to_vec(), gf));
            i = end;
        } else {
            let gf = steps[i].group_factor.max(1);
            blocks.push((vec![steps[i].clone()], gf));
            i += 1;
        }
    }
    blocks.reverse();
    steps.clear();
    for (mut block, gf) in blocks {
        block.reverse();
        if let Some(first) = block.first_mut() {
            first.group_factor = gf;
        }
        for s in block.iter_mut().skip(1) {
            s.group_factor = 0;
        }
        steps.extend(block);
    }
    normalize_curve_groups(steps);
}
