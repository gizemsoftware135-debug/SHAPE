use crate::math::units::{round2, rows_to_mm, stitches_to_mm, stoll_round};
use crate::model::{
    CurveData, CurveForm, CurveStep, FormHeader, KanteChildSlot, LineFunction, LineSegment,
};

/// Default document standard narrowing module width (`MindernBreite`).
pub const DEFAULT_STD_NARROW_WIDTH: i32 = 6;
/// Default document standard widening module width (`ZunehmenBreite`).
pub const DEFAULT_STD_WIDEN_WIDTH: i32 = 1;
/// Default document standard fade-out module width (`AusblendenBreite`).
pub const DEFAULT_STD_FADEOUT_WIDTH: i32 = 0;

/// Course-height parity constraint for generated curve steps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CourseParityMode {
    /// Normal Stoll formula (`1, 2, 3...` any integer courses).
    #[default]
    Any,
    /// `Çift May`: all generated curve step heights are even (`2, 4, 6...`).
    EvenCourses,
    /// `Tek Sistem` (Left side): shaping steps land on odd courses (`1, 3, 5...`),
    /// providing a 1-course offset relative to Right's even courses (`2, 4, 6...`).
    SingleSystemLeftOdd,
    /// `Tek Sistem` (Right side): shaping steps land on even courses (`2, 4, 6...`).
    SingleSystemRightEven,
}

/// Driving axis for curve step generation (`En Basamak` vs `Boy Basamak`, mutually exclusive).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CurveStepDrive {
    /// Step by horizontal stitch width (`En Basamak`, `step_x`).
    #[default]
    ByWidth,
    /// Step by vertical course height (`Boy Basamak`, `step_y`).
    ByHeight,
}

/// Exact Stoll `formaccess.dll` curve generator parameters.
#[derive(Debug, Clone)]
pub struct CurveGenParams {
    pub curve_form: CurveForm,
    /// Total horizontal delta in stitches (`NadelZahl`, signed).
    pub total_dx: i32,
    /// Total vertical delta in rows (`Reihen`, signed, typically >= 0).
    pub total_dy: i32,
    /// Horizontal step size (`step_x`, same sign as `total_dx`; if 0 and `step_y == 0`, defaults to `sign(total_dx)`).
    pub step_x: i32,
    /// Vertical step size (`step_y`) used when `step_drive == CurveStepDrive::ByHeight` (or `step_x == 0 && step_y != 0`).
    pub step_y: i32,
    /// Preserved step-level narrowing module width (`MindernBreite`, Kural 45).
    pub narrowing_width: i32,
    /// Preserved step-level widening module width (`ZunehmenBreite`).
    pub widening_width: i32,
    /// Preserved step-level fade-out/edge width (`AusblendenBreite`).
    pub fade_out_width: i32,
    /// Course parity constraint (`Any`, `EvenCourses`, `SingleSystemLeftOdd`, `SingleSystemRightEven`).
    pub parity_mode: CourseParityMode,
    /// Mutually exclusive driving mode (`ByWidth` = `En Basamak`, `ByHeight` = `Boy Basamak`).
    pub step_drive: CurveStepDrive,
    /// When true, generates mirrored/symmetric `Ters J` (`y(x) = dy - J(dx - x)`).
    pub reverse_j: bool,
    /// Minimum vertical step height (`0` = disabled / `-`, `1..=9` = no step may have `|step_height| < min_step_height`).
    pub min_step_height: i32,
    /// Curvature depth for `J` / `Reverse J` (`-1` = Yumuşak, `0` = Normal (Stoll default), `1` = Derin, `2` = Çok Derin).
    pub j_depth: i32,
    /// Optional normalized spline control points `(u, v)` in `(0, 1) x [0, 1]` (sorted by `u`).
    pub control_points: Vec<(f64, f64)>,
}

/// Feasibility result for `min_step_height` (`Min May`) under strict `En Basamağı` (`step_x`) preservation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CurveFeasibility {
    pub feasible: bool,
    pub num_steps: i32,
    pub effective_min_height: i32,
    pub required_min_dy: i32,
    pub actual_dy: i32,
    pub warning_tr: Option<String>,
}

/// Detect whether an existing `[Kurve]` step list uses `Çift May` (all non-zero `step_height` are even)
/// without needing any extra non-Stoll fields in `.shp`.
pub fn detect_even_courses_from_steps(steps: &[CurveStep], single_system: bool) -> bool {
    if single_system {
        return false;
    }
    let mut has_nonzero = false;
    for s in steps {
        if s.step_height != 0 {
            has_nonzero = true;
            if s.step_height % 2 != 0 {
                return false;
            }
        }
    }
    has_nonzero
}

/// Check whether `params.min_step_height` (`Min May`) can be satisfied while strictly preserving
/// `En Basamağı` (`step_x`) and `CourseParityMode` without merging/altering `step_x`.
pub fn check_curve_feasibility(params: &CurveGenParams) -> CurveFeasibility {
    let abs_dx = params.total_dx.abs();
    let abs_dy = params.total_dy.abs();
    let min_h = params.min_step_height;

    if params.parity_mode == CourseParityMode::EvenCourses && abs_dy > 0 && abs_dy % 2 != 0 {
        return CurveFeasibility {
            feasible: false,
            num_steps: 0,
            effective_min_height: min_h.max(2),
            required_min_dy: abs_dy + 1,
            actual_dy: abs_dy,
            warning_tr: Some(if crate::i18n::is_en() {
                format!(
                    "Total height must be an even number for Even Rows mode (current: {abs_dy}). Increase or decrease height by 1 row."
                )
            } else {
                format!(
                    "Çift May modu için toplam boy çift sayı olmalıdır (mevcut: {abs_dy}). Boyu 1 may artırın veya azaltın."
                )
            }),
        };
    }

    if min_h <= 0 || abs_dx == 0 || abs_dy == 0 {
        return CurveFeasibility {
            feasible: true,
            num_steps: 0,
            effective_min_height: min_h.max(0),
            required_min_dy: 0,
            actual_dy: abs_dy,
            warning_tr: None,
        };
    }

    let drive_by_height = params.step_drive == CurveStepDrive::ByHeight
        || (params.step_x == 0 && params.step_y != 0);

    let even_mode = matches!(
        params.parity_mode,
        CourseParityMode::EvenCourses | CourseParityMode::SingleSystemRightEven
    );

    if drive_by_height {
        let (eff_min, required_dy) = match params.parity_mode {
            CourseParityMode::SingleSystemLeftOdd => {
                let first_min = if min_h % 2 == 0 { min_h + 1 } else { min_h };
                let trailing = if params.total_dy % 2 == 0 { 1 } else { 0 };
                (first_min, first_min + trailing)
            }
            CourseParityMode::SingleSystemRightEven => {
                let em = if min_h % 2 != 0 { min_h + 1 } else { min_h };
                let trailing = if params.total_dy % 2 != 0 { 1 } else { 0 };
                (em, em + trailing)
            }
            CourseParityMode::EvenCourses | CourseParityMode::Any => {
                let em = if even_mode && min_h % 2 != 0 { min_h + 1 } else { min_h };
                (em, em)
            }
        };
        let feasible = required_dy <= abs_dy;
        let warning_tr = if feasible {
            None
        } else {
            Some(if crate::i18n::is_en() {
                format!(
                    "Min Rows = {} requires at least {} rows of height (current: {}). Increase height or lower Min Rows.",
                    min_h, required_dy, abs_dy
                )
            } else {
                format!(
                    "Min May = {} için en az {} may boy gerekir (mevcut: {}). Boyu uzatın veya Min May değerini düşürün.",
                    min_h, required_dy, abs_dy
                )
            })
        };
        return CurveFeasibility {
            feasible,
            num_steps: 1,
            effective_min_height: eff_min,
            required_min_dy: required_dy,
            actual_dy: abs_dy,
            warning_tr,
        };
    }

    let step_x_mag = params.step_x.abs().max(1).min(abs_dx);
    let num_full = abs_dx / step_x_mag;
    let rem_x = abs_dx - num_full * step_x_mag;
    let num_steps = num_full + if rem_x != 0 { 1 } else { 0 };

    let (eff_min, required_dy) = match params.parity_mode {
        CourseParityMode::SingleSystemLeftOdd => {
            let first_min = if min_h % 2 == 0 { min_h + 1 } else { min_h };
            let sub_min = if min_h % 2 != 0 { min_h + 1 } else { min_h };
            let trailing = if params.total_dy % 2 == 0 { 1 } else { 0 };
            let req = first_min + (num_steps - 1).max(0) * sub_min + trailing;
            (sub_min, req)
        }
        CourseParityMode::SingleSystemRightEven => {
            let em = if min_h % 2 != 0 { min_h + 1 } else { min_h };
            let trailing = if params.total_dy % 2 != 0 { 1 } else { 0 };
            (em, num_steps * em + trailing)
        }
        CourseParityMode::EvenCourses | CourseParityMode::Any => {
            let em = if even_mode && min_h % 2 != 0 { min_h + 1 } else { min_h };
            (em, num_steps * em)
        }
    };

    let feasible = required_dy <= abs_dy;
    let warning_tr = if feasible {
        None
    } else if even_mode && eff_min != min_h {
        Some(if crate::i18n::is_en() {
            format!(
                "This width step ({}) and Min Rows = {} (Even Rows: {}) require at least {} rows of height (current: {}). Increase height or width step.",
                step_x_mag, min_h, eff_min, required_dy, abs_dy
            )
        } else {
            format!(
                "Bu en basamağı ({}) ve Min May = {} (Çift May: {}) için en az {} may boy gerekir (mevcut: {}). Boyu uzatın veya en basamağını artırın.",
                step_x_mag, min_h, eff_min, required_dy, abs_dy
            )
        })
    } else {
        Some(if crate::i18n::is_en() {
            format!(
                "This width step ({}) and Min Rows = {} require at least {} rows of height (current: {}). Increase height or width step.",
                step_x_mag, min_h, required_dy, abs_dy
            )
        } else {
            format!(
                "Bu en basamağı ({}) ve Min May = {} için en az {} may boy gerekir (mevcut: {}). Boyu uzatın veya en basamağını artırın.",
                step_x_mag, min_h, required_dy, abs_dy
            )
        })
    };

    CurveFeasibility {
        feasible,
        num_steps,
        effective_min_height: eff_min,
        required_min_dy: required_dy,
        actual_dy: abs_dy,
        warning_tr,
    }
}

impl Default for CurveGenParams {
    fn default() -> Self {
        Self {
            curve_form: CurveForm::Line,
            total_dx: 0,
            total_dy: 0,
            step_x: 1,
            step_y: 0,
            narrowing_width: 0,
            widening_width: 0,
            fade_out_width: 0,
            parity_mode: CourseParityMode::Any,
            step_drive: CurveStepDrive::ByWidth,
            reverse_j: false,
            min_step_height: 0,
            j_depth: 0,
            control_points: Vec::new(),
        }
    }
}

fn active_module_width(
    modules: &[crate::model::ModuleAssignment],
    for_all_structures: i64,
) -> i32 {
    if (0..=12).contains(&for_all_structures) {
        let target_id = for_all_structures as i32;
        if let Some(m) = modules.iter().find(|m| m.module_art_id == target_id) {
            return m.width;
        }
    }
    modules
        .iter()
        .find(|m| m.module_art_id == 0)
        .or_else(|| modules.iter().find(|m| m.module_art_id >= 0 && m.width > 0))
        .or_else(|| modules.iter().find(|m| m.width > 0))
        .or_else(|| modules.first())
        .map(|m| m.width)
        .unwrap_or(0)
}

/// Resolve `(MindernBreite, ZunehmenBreite, AusblendenBreite)` for a `LineSegment` using its
/// `LineFunction`, existing module/curve widths, and document standard defaults
/// `(std_narrow_w, std_widen_w, std_fadeout_w)`.
///
/// Never defaults `Narrowing`/`NarrowingMulti` (Reglan) curves to `(0, 1, 0)`.
pub fn resolve_curve_module_widths(
    line: &LineSegment,
    std_narrow_w: i32,
    std_widen_w: i32,
    std_fadeout_w: i32,
) -> (i32, i32, i32) {
    let step_first = line.curve.as_ref().and_then(|c| c.steps.first());

    let mod_nw = line
        .narrowing
        .as_ref()
        .map(|n| active_module_width(&n.modules, n.for_all_structures))
        .unwrap_or(0);
    let mod_ww = line
        .widening
        .as_ref()
        .map(|w| active_module_width(&w.modules, w.for_all_structures))
        .unwrap_or(0);
    let explicit_fw = line.fade_out.as_ref().and_then(|f| {
        if f.no_auto_fade_out {
            return Some(0);
        }
        if (0..=12).contains(&f.for_all_structures) {
            let tid = f.for_all_structures as i32;
            return f
                .modules
                .iter()
                .find(|m| m.module_art_id == tid)
                .map(|m| m.width.max(0));
        }
        f.modules
            .iter()
            .find(|m| m.module_art_id == 0)
            .or_else(|| f.modules.iter().find(|m| m.module_art_id == -1))
            .map(|m| m.width.max(0))
    });
    let mod_fw = line
        .fade_out
        .as_ref()
        .map(|f| active_module_width(&f.modules, f.for_all_structures))
        .unwrap_or(0);

    let step_nw = step_first.map(|s| s.narrowing_width).unwrap_or(0);
    let step_ww = step_first.map(|s| s.widening_width).unwrap_or(0);
    let step_fw = step_first.map(|s| s.fade_out_width).unwrap_or(0);
    let resolve_fw = || {
        if let Some(fw) = explicit_fw {
            fw
        } else if mod_fw > 0 {
            mod_fw
        } else if step_fw > 0 {
            step_fw
        } else {
            std_fadeout_w.max(0)
        }
    };

    match line.function {
        LineFunction::Narrowing | LineFunction::NarrowingMulti => {
            let nw = if mod_nw > 0 {
                mod_nw
            } else if step_nw > 0 {
                step_nw
            } else {
                std_narrow_w.max(0)
            };
            let fw = resolve_fw();
            (nw, 0, fw)
        }
        LineFunction::Widening => {
            let ww = if mod_ww > 0 {
                mod_ww
            } else if step_ww > 0 {
                step_ww
            } else {
                std_widen_w.max(0)
            };
            let fw = resolve_fw();
            (0, ww, fw)
        }
        LineFunction::FadeOut => {
            let fw = resolve_fw();
            (0, 0, fw)
        }
        _ => {
            let nw = if mod_nw > 0 {
                mod_nw
            } else if step_nw > 0 {
                step_nw
            } else {
                std_narrow_w.max(0)
            };
            let ww = if mod_ww > 0 {
                mod_ww
            } else {
                step_ww
            };
            let fw = resolve_fw();
            (nw, ww, fw)
        }
    }
}

/// Extract step-level module widths `(MindernBreite, ZunehmenBreite, AusblendenBreite)` from a line,
/// respecting `LineFunction` defaults (`6` for Reglan, `1` for Artırma) when unpopulated.
pub fn extract_curve_module_widths(line: &LineSegment) -> (i32, i32, i32) {
    resolve_curve_module_widths(
        line,
        DEFAULT_STD_NARROW_WIDTH,
        DEFAULT_STD_WIDEN_WIDTH,
        DEFAULT_STD_FADEOUT_WIDTH,
    )
}

/// Expand `[KurvenLinie]` steps into elementary `(dx, dy)` step pairs, repeating
/// contiguous grouped blocks (`GruppenTagId > 0`, or Stoll `GruppenFaktor > 1` followed by `0` rows).
pub fn expand_curve_steps(steps: &[CurveStep]) -> Vec<(i32, i32)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < steps.len() {
        let gid = steps[i].group_tag_id;
        if gid > 0 {
            let start = i;
            while i < steps.len() && steps[i].group_tag_id == gid {
                i += 1;
            }
            let block = &steps[start..i];
            let gf = block
                .iter()
                .map(|s| s.group_factor)
                .find(|&f| f > 0)
                .unwrap_or(1);
            for _ in 0..gf {
                for s in block {
                    let reps = s.factor.max(1);
                    for _ in 0..reps {
                        out.push((s.step_width, s.step_height));
                    }
                }
            }
        } else if steps[i].group_factor > 1
            && steps.get(i + 1).is_some_and(|n| n.group_tag_id == 0 && n.group_factor == 0)
        {
            let start = i;
            let gf = steps[i].group_factor.max(1);
            i += 1;
            while i < steps.len() && steps[i].group_tag_id == 0 && steps[i].group_factor == 0 {
                i += 1;
            }
            let block = &steps[start..i];
            for _ in 0..gf {
                for s in block {
                    let reps = s.factor.max(1);
                    for _ in 0..reps {
                        out.push((s.step_width, s.step_height));
                    }
                }
            }
        } else {
            let gf = steps[i].group_factor.max(1);
            let reps = steps[i].factor.max(1) * gf;
            for _ in 0..reps {
                out.push((steps[i].step_width, steps[i].step_height));
            }
            i += 1;
        }
    }
    out
}

/// Normalize `GruppenFaktor` / `GruppenTagId` across `[KurvenLinie]` rows to match Stoll's format:
/// - First row of a contiguous `GruppenTagId > 0` block holds `GruppenFaktor = N >= 1`.
/// - Continuation rows of that block hold `GruppenFaktor = 0`.
/// - Stoll `GruppenTagId == 0, GruppenFaktor > 1` blocks followed by `GruppenTagId == 0, GruppenFaktor == 0`
///   continuation rows are preserved intact.
/// - Standalone ungrouped rows (`GruppenTagId == 0`) keep `GruppenFaktor >= 1`.
pub fn normalize_curve_groups(steps: &mut [CurveStep]) {
    let mut i = 0;
    while i < steps.len() {
        let gid = steps[i].group_tag_id;
        if gid > 0 {
            let start = i;
            while i < steps.len() && steps[i].group_tag_id == gid {
                i += 1;
            }
            let gf = steps[start..i]
                .iter()
                .map(|s| s.group_factor)
                .max()
                .unwrap_or(1)
                .max(1);
            steps[start].group_factor = gf;
            for s in &mut steps[start + 1..i] {
                s.group_factor = 0;
            }
        } else if steps[i].group_factor > 1
            && steps
                .get(i + 1)
                .is_some_and(|n| n.group_tag_id == 0 && n.group_factor == 0)
        {
            // Preserve native Stoll GruppenTagId=0 multi-row repeat block
            i += 1;
            while i < steps.len() && steps[i].group_tag_id == 0 && steps[i].group_factor == 0 {
                i += 1;
            }
        } else {
            steps[i].group_tag_id = 0;
            steps[i].group_factor = steps[i].group_factor.max(1);
            i += 1;
        }
    }
}

/// Compute exact `(sum_dx, sum_dy)` of a `[Kurve]` step slice accounting for `Faktor`, `GruppenTagId`, and `GruppenFaktor`.
pub fn curve_steps_sum_slice(steps: &[CurveStep]) -> (i32, i32) {
    let mut tot_dx = 0i32;
    let mut tot_dy = 0i32;
    let mut i = 0;
    while i < steps.len() {
        let gid = steps[i].group_tag_id;
        if gid > 0 {
            let start = i;
            while i < steps.len() && steps[i].group_tag_id == gid {
                i += 1;
            }
            let block = &steps[start..i];
            let gf = block
                .iter()
                .map(|s| s.group_factor)
                .find(|&f| f > 0)
                .unwrap_or(1);
            for s in block {
                let mult = s.factor.max(0) * gf;
                tot_dx += s.step_width * mult;
                tot_dy += s.step_height * mult;
            }
        } else if steps[i].group_factor > 1
            && steps.get(i + 1).is_some_and(|n| n.group_tag_id == 0 && n.group_factor == 0)
        {
            let start = i;
            let gf = steps[i].group_factor.max(1);
            i += 1;
            while i < steps.len() && steps[i].group_tag_id == 0 && steps[i].group_factor == 0 {
                i += 1;
            }
            for s in &steps[start..i] {
                let mult = s.factor.max(0) * gf;
                tot_dx += s.step_width * mult;
                tot_dy += s.step_height * mult;
            }
        } else {
            let gf = steps[i].group_factor.max(1);
            let mult = steps[i].factor.max(0) * gf;
            tot_dx += steps[i].step_width * mult;
            tot_dy += steps[i].step_height * mult;
            i += 1;
        }
    }
    (tot_dx, tot_dy)
}

/// Compute exact `(sum_dx, sum_dy)` of a `[Kurve]` accounting for `Faktor`, `GruppenTagId`, and `GruppenFaktor`.
pub fn curve_steps_sum(curve: &CurveData) -> (i32, i32) {
    curve_steps_sum_slice(&curve.steps)
}

/// Convert a Left/Right single-system (`Tek Sistem`) curve's steps to the opposite side:
/// - Negates `step_width` for mirroring.
/// - Preserves per-step `(narrowing_width, widening_width, fade_out_width)` and horizontal `dy == 0` steps.
/// - Shifts shaping course heights by `+1` course (`SingleSystemLeftOdd -> SingleSystemRightEven`)
///   or `-1` course (`SingleSystemRightEven -> SingleSystemLeftOdd`) while keeping `sum_dy` identical.
pub fn mirror_curve_steps_single_system(
    steps: &[CurveStep],
    target_right_even: bool,
) -> Vec<CurveStep> {
    if steps.is_empty() {
        return Vec::new();
    }
    // Expand preserving per-step module widths: (dx, dy, nw, ww, fw)
    let mut expanded: Vec<(i32, i32, i32, i32, i32)> = Vec::new();
    let mut i = 0usize;
    while i < steps.len() {
        let gid = steps[i].group_tag_id;
        if gid > 0 {
            let start = i;
            while i < steps.len() && steps[i].group_tag_id == gid {
                i += 1;
            }
            let block = &steps[start..i];
            let gf = block
                .iter()
                .map(|s| s.group_factor)
                .find(|&f| f > 0)
                .unwrap_or(1);
            for _ in 0..gf {
                for s in block {
                    for _ in 0..s.factor.max(1) {
                        expanded.push((
                            s.step_width,
                            s.step_height,
                            s.narrowing_width,
                            s.widening_width,
                            s.fade_out_width,
                        ));
                    }
                }
            }
        } else if steps[i].group_factor > 1
            && steps
                .get(i + 1)
                .is_some_and(|n| n.group_tag_id == 0 && n.group_factor == 0)
        {
            let start = i;
            let gf = steps[i].group_factor.max(1);
            i += 1;
            while i < steps.len() && steps[i].group_tag_id == 0 && steps[i].group_factor == 0 {
                i += 1;
            }
            let block = &steps[start..i];
            for _ in 0..gf {
                for s in block {
                    for _ in 0..s.factor.max(1) {
                        expanded.push((
                            s.step_width,
                            s.step_height,
                            s.narrowing_width,
                            s.widening_width,
                            s.fade_out_width,
                        ));
                    }
                }
            }
        } else {
            let s = &steps[i];
            let reps = s.factor.max(1) * s.group_factor.max(1);
            for _ in 0..reps {
                expanded.push((
                    s.step_width,
                    s.step_height,
                    s.narrowing_width,
                    s.widening_width,
                    s.fade_out_width,
                ));
            }
            i += 1;
        }
    }
    if expanded.is_empty() {
        return Vec::new();
    }

    let compress_rich = |items: &[(i32, i32, i32, i32, i32)]| -> Vec<CurveStep> {
        let mut out: Vec<CurveStep> = Vec::new();
        for &(dx, dy, nw, ww, fw) in items {
            if let Some(last) = out.last_mut() {
                if last.step_width == dx
                    && last.step_height == dy
                    && last.narrowing_width == nw
                    && last.widening_width == ww
                    && last.fade_out_width == fw
                {
                    last.factor += 1;
                    continue;
                }
            }
            let idx = (out.len() + 1) as i32;
            out.push(CurveStep {
                index: idx,
                tag_id: idx,
                step_width: dx,
                step_height: dy,
                factor: 1,
                narrowing_width: nw,
                widening_width: ww,
                fade_out_width: fw,
                group_factor: 1,
                group_tag_id: 0,
                ..CurveStep::default()
            });
        }
        out
    };

    let total_dy: i32 = expanded.iter().map(|&(_, dy, _, _, _)| dy).sum();
    let has_shaping = expanded.iter().any(|&(dx, dy, _, _, _)| dx != 0 && dy != 0);
    if total_dy == 0 || !has_shaping {
        let mirrored: Vec<(i32, i32, i32, i32, i32)> = expanded
            .into_iter()
            .map(|(dx, dy, nw, ww, fw)| (-dx, dy, nw, ww, fw))
            .collect();
        return compress_rich(&mirrored);
    }

    let sign_y = total_dy.signum();
    let mut rich_pairs: Vec<(i32, i32, i32, i32, i32)> = Vec::with_capacity(expanded.len() + 1);
    let mut cur_src_y = 0i32;
    let mut cur_dst_y = 0i32;
    let last_shaping_idx = expanded
        .iter()
        .rposition(|&(dx, dy, _, _, _)| dx != 0 && dy != 0)
        .unwrap();
    let mut last_widths = (
        steps[0].narrowing_width,
        steps[0].widening_width,
        steps[0].fade_out_width,
    );

    let expanded_len = expanded.len();
    let even_bound = if total_dy % 2 != 0 {
        total_dy - sign_y
    } else {
        total_dy
    };
    let odd_bound = if total_dy % 2 == 0 {
        total_dy - sign_y
    } else {
        total_dy
    };

    for (idx, (dx, dy, nw, ww, fw)) in expanded.into_iter().enumerate() {
        cur_src_y += dy;
        last_widths = (nw, ww, fw);
        if dx == 0 {
            if dy == 0 || (idx + 1 == expanded_len && cur_src_y == total_dy) {
                continue;
            }
            let target_y = if target_right_even {
                let cand = if cur_src_y % 2 != 0 {
                    cur_src_y + sign_y
                } else {
                    cur_src_y
                };
                if sign_y > 0 {
                    cand.min(even_bound)
                } else {
                    cand.max(even_bound)
                }
            } else {
                let shifted = cur_src_y - sign_y;
                if sign_y > 0 {
                    shifted.max(sign_y).min(odd_bound)
                } else {
                    shifted.min(sign_y).max(odd_bound)
                }
            };
            let new_dy = target_y - cur_dst_y;
            if new_dy != 0 {
                cur_dst_y += new_dy;
                rich_pairs.push((0, new_dy, nw, ww, fw));
            }
            continue;
        }
        if dy == 0 {
            // Preserve intentional horizontal (dy == 0) bind-off steps without shifting course height
            rich_pairs.push((-dx, 0, nw, ww, fw));
            continue;
        }
        let target_y = if target_right_even {
            let shifted = cur_src_y + sign_y;
            if sign_y > 0 {
                shifted.min(even_bound)
            } else {
                shifted.max(even_bound)
            }
        } else {
            let is_last = idx == last_shaping_idx;
            let shifted = cur_src_y - sign_y;
            if is_last && total_dy % 2 == 0 {
                total_dy - sign_y
            } else if sign_y > 0 {
                shifted.max(sign_y).min(total_dy)
            } else {
                shifted.min(sign_y).max(total_dy)
            }
        };
        let new_dy = target_y - cur_dst_y;
        cur_dst_y += new_dy;
        rich_pairs.push((-dx, new_dy, nw, ww, fw));
    }

    if cur_dst_y != total_dy {
        rich_pairs.push((0, total_dy - cur_dst_y, last_widths.0, last_widths.1, last_widths.2));
    }

    compress_rich(&rich_pairs)
}

#[inline]
fn round_even_with_sign(v: f64) -> i32 {
    2 * stoll_round(v * 0.5)
}

#[inline]
fn s_curve_norm(u: f64) -> f64 {
    let t = u * 9.28;
    let p = -0.018432 * t * t * t + 0.224866 * t * t + 0.592899 * t - 0.187795;
    ((p + 0.18) / 10.18).clamp(0.0, 1.0)
}

/// Monotone cubic Hermite spline (Fritsch-Carlson PCHIP) through `(0, 0)`, sorted
/// `control_points` in `(0, 1) x [0, 1]`, and `(1, 1)`. Never overshoots or reverses.
pub fn eval_pchip_norm(u_raw: f64, control_points: &[(f64, f64)]) -> f64 {
    let u = u_raw.clamp(0.0, 1.0);
    if control_points.is_empty() {
        return u;
    }
    let mut pts: Vec<(f64, f64)> = Vec::with_capacity(control_points.len() + 2);
    pts.push((0.0, 0.0));
    let mut prev_u = 0.0f64;
    let mut prev_v = 0.0f64;
    for &(cu, cv) in control_points {
        if !cu.is_finite() || !cv.is_finite() {
            continue;
        }
        let lo = prev_u + 1e-4;
        if lo >= 0.999 {
            break;
        }
        let uu = cu.clamp(lo, 0.999);
        let vv = cv.clamp(prev_v, 1.0);
        if uu < 0.9995 {
            pts.push((uu, vv));
            prev_u = uu;
            prev_v = vv;
        }
    }
    pts.push((1.0, 1.0));

    let n = pts.len();
    let mut h = Vec::with_capacity(n - 1);
    let mut delta = Vec::with_capacity(n - 1);
    for i in 0..(n - 1) {
        let hi = (pts[i + 1].0 - pts[i].0).max(1e-6);
        let di = (pts[i + 1].1 - pts[i].1) / hi;
        h.push(hi);
        delta.push(di);
    }

    let mut d = vec![0.0f64; n];
    if n == 2 {
        d[0] = delta[0];
        d[1] = delta[0];
    } else {
        for k in 1..(n - 1) {
            if delta[k - 1] * delta[k] > 0.0 {
                let w1 = 2.0 * h[k] + h[k - 1];
                let w2 = h[k] + 2.0 * h[k - 1];
                d[k] = (w1 + w2) / (w1 / delta[k - 1] + w2 / delta[k]);
            }
        }
        // Endpoint slopes with monotonicity clamp
        let mut d0 = ((2.0 * h[0] + h[1]) * delta[0] - h[0] * delta[1]) / (h[0] + h[1]);
        if d0 * delta[0] <= 0.0 {
            d0 = 0.0;
        } else if delta[0].abs() > 1e-9 && d0.abs() > 3.0 * delta[0].abs() {
            d0 = 3.0 * delta[0];
        }
        d[0] = d0;

        let m = n - 2;
        let mut dn = ((2.0 * h[m] + h[m - 1]) * delta[m] - h[m] * delta[m - 1]) / (h[m] + h[m - 1]);
        if dn * delta[m] <= 0.0 {
            dn = 0.0;
        } else if delta[m].abs() > 1e-9 && dn.abs() > 3.0 * delta[m].abs() {
            dn = 3.0 * delta[m];
        }
        d[n - 1] = dn;
    }

    // Locate segment
    let mut seg = n - 2;
    for i in 0..(n - 1) {
        if u <= pts[i + 1].0 {
            seg = i;
            break;
        }
    }
    let t = ((u - pts[seg].0) / h[seg]).clamp(0.0, 1.0);
    let t2 = t * t;
    let t3 = t2 * t;
    let h00 = 2.0 * t3 - 3.0 * t2 + 1.0;
    let h10 = t3 - 2.0 * t2 + t;
    let h01 = -2.0 * t3 + 3.0 * t2;
    let h11 = t3 - t2;
    (h00 * pts[seg].1 + h10 * h[seg] * d[seg] + h01 * pts[seg + 1].1 + h11 * h[seg] * d[seg + 1])
        .clamp(0.0, 1.0)
}

/// Normalized `J`-curve `v(t)` for `t in [0, 1]`:
/// - `-1` (`Yumuşak`): `(t^2 + 1.5*t) / 2.5`
/// - `0` (`Normal`, exact Stoll `formaccess.dll`): `(t^2 + 0.6*t) / 1.6`
/// - `1` (`Derin`, Bisiklet Yaka): `(t^3 + 0.25*t) / 1.25`
/// - `2` (`Çok Derin`): `(t^4 + 0.12*t) / 1.12`
#[inline]
fn eval_j_norm(t_raw: f64, j_depth: i32) -> f64 {
    let t = t_raw.clamp(0.0, 1.0);
    match j_depth.clamp(-1, 2) {
        -1 => (t * t + 1.5 * t) / 2.5,
        1 => (t * t * t + 0.25 * t) / 1.25,
        2 => (t * t * t * t + 0.12 * t) / 1.12,
        _ => (t * t + 0.6 * t) / 1.6,
    }
}

#[inline]
fn eval_norm_u_for_v(
    curve_form: CurveForm,
    reverse_j: bool,
    j_depth: i32,
    control_points: &[(f64, f64)],
    v_raw: f64,
) -> f64 {
    let v = v_raw.clamp(0.0, 1.0);
    if !control_points.is_empty() {
        let mut lo = 0.0f64;
        let mut hi = 1.0f64;
        for _ in 0..26 {
            let mid = 0.5 * (lo + hi);
            if eval_pchip_norm(mid, control_points) < v {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        return 0.5 * (lo + hi);
    }
    if reverse_j {
        if j_depth == 0 {
            return (1.3 - (0.09 + 1.6 * (1.0 - v)).sqrt()).clamp(0.0, 1.0);
        }
        let target = 1.0 - v;
        let mut lo = 0.0f64;
        let mut hi = 1.0f64;
        for _ in 0..26 {
            let mid = 0.5 * (lo + hi);
            if eval_j_norm(mid, j_depth) < target {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        return (1.0 - 0.5 * (lo + hi)).clamp(0.0, 1.0);
    }
    match curve_form {
        CurveForm::Line | CurveForm::Step | CurveForm::UserCurve => v,
        CurveForm::JCurve => {
            if j_depth == 0 {
                (-0.3 + (0.09 + 1.6 * v).sqrt()).clamp(0.0, 1.0)
            } else {
                let mut lo = 0.0f64;
                let mut hi = 1.0f64;
                for _ in 0..26 {
                    let mid = 0.5 * (lo + hi);
                    if eval_j_norm(mid, j_depth) < v {
                        lo = mid;
                    } else {
                        hi = mid;
                    }
                }
                0.5 * (lo + hi)
            }
        }
        CurveForm::SCurve => {
            let mut lo = 0.0f64;
            let mut hi = 1.0f64;
            for _ in 0..26 {
                let mid = 0.5 * (lo + hi);
                if s_curve_norm(mid) < v {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            0.5 * (lo + hi)
        }
    }
}

/// Generate `[KurvenLinie]` steps using exact disassembled `formaccess.dll` formulas:
/// - `CurveForm::Line` (1): `CalcFormula_Line` (RVA `0x51BE0`)
/// - `CurveForm::Step` (2): `CalcFormula_LineOben` (RVA `0x51FC0`)
/// - `CurveForm::JCurve` (3): `CalcFormula_J` (RVA `0x51900`) — `(x^2 + 0.6*dx*x) * dy / (1.6*dx^2)`
/// - `CurveForm::SCurve` (4): `CalcFormula_S` (RVA `0x522E0`) — exact cubic polynomial in `u = 9.28*x/dx`
/// - `CurveForm::UserCurve` (5) with `reverse_j = true`: symmetric `Ters J` (`y(x) = dy - J(dx - x)`)
/// - `CurveForm::UserCurve` (5) with `reverse_j = false`: defaults to `CalcFormula_Line` when creating fresh
///
/// Supports `CourseParityMode` (`Çift May` & `Tek Sistem`) and mutually exclusive `CurveStepDrive` (`ByWidth` / `ByHeight`).
pub fn generate_curve_steps(params: &CurveGenParams) -> Vec<CurveStep> {
    let dx = params.total_dx;
    let dy = params.total_dy;

    if dx == 0 && dy == 0 {
        return Vec::new();
    }
    if dx == 0 {
        return compress_pairs_to_steps(
            &[(0, dy)],
            params.narrowing_width,
            params.widening_width,
            params.fade_out_width,
        );
    }
    if dy == 0 {
        return compress_pairs_to_steps(
            &[(dx, 0)],
            params.narrowing_width,
            params.widening_width,
            params.fade_out_width,
        );
    }

    let drive_by_height = params.step_drive == CurveStepDrive::ByHeight
        || (params.step_x == 0 && params.step_y != 0);

    if drive_by_height {
        let feas = check_curve_feasibility(params);
        let eff_step_y = if params.min_step_height > 0 && feas.feasible {
            let sign_y = dy.signum();
            sign_y * params.step_y.abs().max(feas.effective_min_height)
        } else {
            params.step_y
        };
        let mut pairs = calc_formula_y_driven(
            params.curve_form,
            params.reverse_j,
            params.j_depth,
            &params.control_points,
            dx,
            dy,
            eff_step_y,
            params.parity_mode,
        );
        if params.min_step_height > 0 && feas.feasible && pairs.len() > 1 {
            // In ByHeight mode, fold a trailing shaping remainder smaller than effective_min_height
            // into the previous step. For SingleSystemLeftOdd/RightEven, temporarily detach the
            // unshaped `(0, ±1)` trailing course so the preceding shaping step is still checked.
            let min_h = feas.effective_min_height;
            let trailing_ss = pairs
                .last()
                .copied()
                .filter(|&(ldx, ldy)| {
                    matches!(
                        params.parity_mode,
                        CourseParityMode::SingleSystemLeftOdd
                            | CourseParityMode::SingleSystemRightEven
                    ) && ldx == 0
                        && ldy.abs() == 1
                })
                .map(|_| pairs.pop().unwrap());
            if pairs.len() > 1 {
                if let Some(&(_, last_dy)) = pairs.last() {
                    if last_dy.abs() < min_h {
                        let (ldx, ldy) = pairs.pop().unwrap();
                        if let Some(prev) = pairs.last_mut() {
                            prev.0 += ldx;
                            prev.1 += ldy;
                        }
                    }
                }
            }
            if let Some(tail) = trailing_ss {
                pairs.push(tail);
            }
        }
        return compress_pairs_to_steps(
            &pairs,
            params.narrowing_width,
            params.widening_width,
            params.fade_out_width,
        );
    }

    let step_x_mag = params.step_x.abs().max(1).min(dx.abs());
    let sx = if dx < 0 { -step_x_mag } else { step_x_mag };

    let eval_curve = |x: f64, eff_dx: f64, eff_dy: f64| -> f64 {
        if !params.control_points.is_empty() {
            let t = (x / eff_dx).clamp(0.0, 1.0);
            eff_dy * eval_pchip_norm(t, &params.control_points)
        } else if params.reverse_j {
            let t = ((eff_dx - x) / eff_dx).clamp(0.0, 1.0);
            eff_dy * (1.0 - eval_j_norm(t, params.j_depth))
        } else {
            match params.curve_form {
                CurveForm::Line | CurveForm::Step | CurveForm::UserCurve => x * (eff_dy / eff_dx),
                CurveForm::JCurve => {
                    let t = (x / eff_dx).clamp(0.0, 1.0);
                    eff_dy * eval_j_norm(t, params.j_depth)
                }
                CurveForm::SCurve => {
                    let u = x * (9.28 / eff_dx);
                    let p = -0.018432 * u * u * u + 0.224866 * u * u + 0.592899 * u - 0.187795;
                    ((p + 0.18) / 10.18) * eff_dy
                }
            }
        }
    };

    let first_step_guard = params.reverse_j || params.curve_form != CurveForm::Step;
    let base_pairs =
        calc_formula_x_driven(dx, dy, sx, first_step_guard, params.parity_mode, &eval_curve);

    // Strict `En Basamağı` preservation with `Min May`:
    // Start from the unconstrained formula (`base_pairs`), and if any shaping step
    // violates `Min May`, lift it by borrowing `q` (`1`, or `2` in even/single-system parity)
    // from the nearest shaping neighbor with surplus (`|py_j| - q >= req_min_j`).
    // This keeps the original curve's shape/belly intact while guaranteeing closure and parity.
    let mut pairs = base_pairs;
    if params.min_step_height > 0 {
        let feas = check_curve_feasibility(params);
        if feas.feasible {
            lift_pairs_to_min_height(&mut pairs, params.min_step_height, params.parity_mode);
        }
    }

    if !params.reverse_j && params.curve_form == CurveForm::Step && !pairs.is_empty() {
        let dx0 = pairs[0].0;
        pairs[0].0 = 0;
        // Keep trailing single-system unshaped course `(0, ±1)` at the very end
        if pairs.len() >= 2
            && matches!(
                params.parity_mode,
                CourseParityMode::SingleSystemLeftOdd | CourseParityMode::SingleSystemRightEven
            )
            && pairs
                .last()
                .is_some_and(|&(ldx, ldy)| ldx == 0 && ldy.abs() == 1)
        {
            let tail = pairs.pop().unwrap();
            pairs.push((dx0, 0));
            pairs.push(tail);
        } else {
            pairs.push((dx0, 0));
        }
    }

    compress_pairs_to_steps(
        &pairs,
        params.narrowing_width,
        params.widening_width,
        params.fade_out_width,
    )
}

/// Generate curve steps honoring `May Katı` (`row_multiple >= 3`).
///
/// For `row_multiple <= 2`, delegates directly to `generate_curve_steps(params)` and returns `(steps, 0)`.
/// For `row_multiple >= 3`, scales `total_dy` by `1 / row_multiple`, generates steps, scales each step height
/// back by `row_multiple`, and adds any remainder (`total_dy % row_multiple`) onto the final step so total
/// `(dx, dy)` is ALWAYS preserved 1:1. Returns `(steps, remainder_dy)`.
pub fn generate_curve_steps_with_row_multiple(
    params: &CurveGenParams,
    row_multiple: i32,
) -> (Vec<CurveStep>, i32) {
    let eff_mult = row_multiple.max(1);
    if eff_mult < 3 {
        return (generate_curve_steps(params), 0);
    }

    let scaled_dy = params.total_dy / eff_mult;
    let rem_dy = params.total_dy - scaled_dy * eff_mult;
    let scaled_min_h = if params.min_step_height > 0 {
        (params.min_step_height + eff_mult - 1) / eff_mult
    } else {
        0
    };
    let scaled_step_y = ((params.step_y.abs() + eff_mult - 1) / eff_mult).max(1)
        * if params.step_y < 0 { -1 } else { 1 };

    let mut pairs: Vec<(i32, i32)> = if scaled_dy != 0 {
        let scaled_params = CurveGenParams {
            total_dy: scaled_dy,
            step_y: scaled_step_y,
            parity_mode: CourseParityMode::Any,
            min_step_height: scaled_min_h,
            control_points: params.control_points.clone(),
            ..*params
        };
        let s = generate_curve_steps(&scaled_params);
        expand_curve_steps(&s)
            .into_iter()
            .map(|(px, py)| (px, py * eff_mult))
            .collect()
    } else {
        Vec::new()
    };

    let sum_x: i32 = pairs.iter().map(|(x, _)| *x).sum();
    let sum_y: i32 = pairs.iter().map(|(_, y)| *y).sum();
    let final_rem_x = params.total_dx - sum_x;
    let final_rem_y = params.total_dy - sum_y;
    if final_rem_x != 0 || final_rem_y != 0 {
        if pairs.is_empty() {
            if params.total_dx != 0 || params.total_dy != 0 {
                pairs.push((params.total_dx, params.total_dy));
            }
        } else if !params.reverse_j
            && params.curve_form == CurveForm::Step
            && final_rem_y != 0
            && pairs.last().is_some_and(|&(_, ly)| ly == 0)
        {
            if let Some(last) = pairs.last_mut() {
                last.0 += final_rem_x;
            }
            if let Some(prev_y) = pairs.iter_mut().rev().find(|(_, py)| *py != 0) {
                prev_y.1 += final_rem_y;
            } else {
                let insert_at = pairs.len() - 1;
                pairs.insert(insert_at, (0, final_rem_y));
            }
        } else if let Some(last) = pairs.last_mut() {
            last.0 += final_rem_x;
            last.1 += final_rem_y;
        }
    }

    let steps = compress_pairs_to_steps(
        &pairs,
        params.narrowing_width,
        params.widening_width,
        params.fade_out_width,
    );
    (steps, rem_dy)
}

/// Lift any shaping step (`px != 0`) below `Min May` by borrowing `q` courses from the nearest
/// shaping neighbor that has surplus (`|py_j| - q >= req_min_j`), preserving total `(dx, dy)`,
/// exact `En basamak` (`step_x`), `CourseParityMode`, and the overall curve profile.
fn lift_pairs_to_min_height(
    pairs: &mut [(i32, i32)],
    min_step_height: i32,
    parity_mode: CourseParityMode,
) {
    if min_step_height <= 0 || pairs.is_empty() {
        return;
    }
    let total_dy: i32 = pairs.iter().map(|&(_, y)| y).sum();
    if total_dy == 0 {
        return;
    }
    let sign_y = total_dy.signum();

    let (first_min, sub_min, quantum) = match parity_mode {
        CourseParityMode::SingleSystemLeftOdd => {
            let fm = if min_step_height % 2 == 0 {
                min_step_height + 1
            } else {
                min_step_height
            };
            let sm = if min_step_height % 2 != 0 {
                min_step_height + 1
            } else {
                min_step_height
            };
            (fm, sm, 2)
        }
        CourseParityMode::EvenCourses | CourseParityMode::SingleSystemRightEven => {
            let em = if min_step_height % 2 != 0 {
                min_step_height + 1
            } else {
                min_step_height
            };
            (em, em, 2)
        }
        CourseParityMode::Any => (min_step_height, min_step_height, 1),
    };

    let shaping_indices: Vec<usize> = pairs
        .iter()
        .enumerate()
        .filter(|&(_, &(px, _))| px != 0)
        .map(|(idx, _)| idx)
        .collect();
    if shaping_indices.is_empty() {
        return;
    }

    let req_min_at_pos = |pos: usize| -> i32 {
        if pos == 0 {
            first_min
        } else {
            sub_min
        }
    };

    for pos_i in 0..shaping_indices.len() {
        let idx_i = shaping_indices[pos_i];
        let req_i = req_min_at_pos(pos_i);
        while pairs[idx_i].1.abs() < req_i {
            // Two-tier nearest-neighbor search:
            // Tier 1: prefer the nearest donor with `surplus >= 2 * quantum` so it stays
            //         strictly above `req_min` instead of flattening an adjacent step into
            //         a long run of `Min May` steps (e.g. borrowing 1 from a `3` instead of
            //         turning a neighboring `2` into `1`).
            // Tier 2: fall back to any nearest donor with `surplus >= quantum`.
            let max_dist = shaping_indices.len();
            let mut best_donor: Option<usize> = None;
            for min_surplus in [2 * quantum, quantum] {
                for dist in 1..max_dist {
                    let mut candidates = [None, None];
                    if pos_i >= dist {
                        let p_left = pos_i - dist;
                        let idx_l = shaping_indices[p_left];
                        let surplus_l = pairs[idx_l].1.abs() - req_min_at_pos(p_left);
                        if surplus_l >= min_surplus {
                            candidates[0] = Some((idx_l, surplus_l));
                        }
                    }
                    if pos_i + dist < shaping_indices.len() {
                        let p_right = pos_i + dist;
                        let idx_r = shaping_indices[p_right];
                        let surplus_r = pairs[idx_r].1.abs() - req_min_at_pos(p_right);
                        if surplus_r >= min_surplus {
                            candidates[1] = Some((idx_r, surplus_r));
                        }
                    }
                    match (candidates[0], candidates[1]) {
                        (Some((il, sl)), Some((ir, sr))) => {
                            best_donor = Some(if sl >= sr { il } else { ir });
                            break;
                        }
                        (Some((il, _)), None) => {
                            best_donor = Some(il);
                            break;
                        }
                        (None, Some((ir, _))) => {
                            best_donor = Some(ir);
                            break;
                        }
                        (None, None) => {}
                    }
                }
                if best_donor.is_some() {
                    break;
                }
            }
            let Some(donor_idx) = best_donor else {
                break;
            };
            pairs[idx_i].1 += sign_y * quantum;
            pairs[donor_idx].1 -= sign_y * quantum;
        }
    }
}

/// Shared X-driven stepping loop matching `formaccess.dll` (`CalcFormula_Line`, `_J`, `_S`, `_RevJ`),
/// extended cleanly with `CourseParityMode` (`Any`, `EvenCourses`, `SingleSystemLeftOdd`, `SingleSystemRightEven`).
fn calc_formula_x_driven<F>(
    dx: i32,
    dy: i32,
    sx: i32,
    first_step_guard: bool,
    parity_mode: CourseParityMode,
    eval_y: F,
) -> Vec<(i32, i32)>
where
    F: Fn(f64, f64, f64) -> f64,
{
    let mut pairs: Vec<(i32, i32)> = Vec::new();
    let abs_dx = dx.abs();
    let abs_sx = sx.abs();
    let num_full = abs_dx / abs_sx;
    let rem_x = dx - sx * num_full;
    let sign_y = dy.signum();

    if parity_mode == CourseParityMode::SingleSystemLeftOdd {
        if dy.abs() <= 1 {
            pairs.push((dx, dy));
            return pairs;
        }
        // Target odd course for the final shaping step: dy - 1 if dy is even, else dy.
        let target_last_shaping = if dy % 2 == 0 { dy - sign_y } else { dy };
        let mut cur_x = 0i32;
        let mut cur_y = 0i32;
        let mut eff_dx = dx as f64;
        let mut eff_dy = dy as f64;
        let mut x_offset = 0.0f64;
        // Keep `even_offset` strictly EVEN so `even_offset + round_even(...)` is always even
        // and `even_y - sign_y` is guaranteed odd on every shaping step.
        let mut even_offset = 0i32;

        for i in 1..=num_full {
            let x_i = sx * i;
            let is_final = x_i.abs() == abs_dx && rem_x == 0;
            let y_i = if is_final {
                target_last_shaping
            } else {
                let mut even_y =
                    even_offset + round_even_with_sign(eval_y(x_i as f64 - x_offset, eff_dx, eff_dy));
                if i == 1 && first_step_guard && even_y == 0 && !is_final && dy.abs() >= 2 {
                    let e1 = 2 * sign_y;
                    even_y = e1;
                    x_offset = sx as f64;
                    even_offset = e1;
                    eff_dx = (dx - sx) as f64;
                    eff_dy = (dy - e1) as f64;
                }
                let odd_val = if even_y == 0 { 0 } else { even_y - sign_y };
                if sign_y > 0 {
                    odd_val.clamp(0, target_last_shaping)
                } else {
                    odd_val.clamp(target_last_shaping, 0)
                }
            };

            let mut delta_y = y_i - cur_y;
            if dy >= 0 && delta_y < 0 {
                delta_y = 0;
            } else if dy < 0 && delta_y > 0 {
                delta_y = 0;
            }
            pairs.push((sx, delta_y));
            cur_x += sx;
            cur_y += delta_y;
        }

        if rem_x != 0 {
            let delta_y = target_last_shaping - cur_y;
            let clamped_dy = if (dy >= 0 && delta_y < 0) || (dy < 0 && delta_y > 0) {
                0
            } else {
                delta_y
            };
            pairs.push((rem_x, clamped_dy));
            cur_x += rem_x;
            cur_y += clamped_dy;
        }

        if cur_x != dx {
            if let Some(last) = pairs.last_mut() {
                last.0 += dx - cur_x;
            }
        }
        if cur_y != dy {
            pairs.push((0, dy - cur_y));
        }
        return pairs;
    }

    let is_ss_right = parity_mode == CourseParityMode::SingleSystemRightEven;
    let even_mode = matches!(
        parity_mode,
        CourseParityMode::EvenCourses | CourseParityMode::SingleSystemRightEven
    );
    let even_target_dy = if is_ss_right && dy % 2 != 0 {
        dy - sign_y
    } else {
        dy
    };

    let mut cur_y = 0i32;
    let mut cur_x = 0i32;
    let mut eff_dx = dx as f64;
    let mut eff_dy = dy as f64;
    let mut x_offset = 0.0f64;
    let mut y_offset = 0i32;

    for i in 1..=num_full {
        let x_i = sx * i;
        let is_final = x_i.abs() == abs_dx && rem_x == 0;

        let mut y_i = if is_final {
            even_target_dy
        } else {
            let raw_y = eval_y(x_i as f64 - x_offset, eff_dx, eff_dy);
            let rounded = if even_mode {
                round_even_with_sign(raw_y)
            } else {
                stoll_round(raw_y)
            };
            let raw_sum = y_offset + rounded;
            if dy >= 0 {
                raw_sum.clamp(0, even_target_dy)
            } else {
                raw_sum.clamp(even_target_dy, 0)
            }
        };

        if i == 1 && first_step_guard && y_i == 0 && !is_final && even_target_dy != 0 {
            let min_first = if even_mode && even_target_dy.abs() >= 2 {
                2
            } else {
                1
            };
            let y1 = sign_y * min_first;
            y_i = y1;
            x_offset = sx as f64;
            y_offset = y1;
            eff_dx = (dx - sx) as f64;
            eff_dy = (dy - y1) as f64;
        }

        let mut delta_y = y_i - cur_y;
        if dy >= 0 && delta_y < 0 {
            delta_y = 0;
        } else if dy < 0 && delta_y > 0 {
            delta_y = 0;
        }

        pairs.push((sx, delta_y));
        cur_x += sx;
        cur_y += delta_y;
    }

    if rem_x != 0 {
        let delta_y = even_target_dy - cur_y;
        let clamped_dy = if (dy >= 0 && delta_y < 0) || (dy < 0 && delta_y > 0) {
            0
        } else {
            delta_y
        };
        pairs.push((rem_x, clamped_dy));
        cur_x += rem_x;
        cur_y += clamped_dy;
    }

    if cur_x != dx || cur_y != even_target_dy {
        if let Some(last) = pairs.last_mut() {
            last.0 += dx - cur_x;
            last.1 += even_target_dy - cur_y;
            cur_y = even_target_dy;
        }
    }

    if is_ss_right && cur_y != dy {
        pairs.push((0, dy - cur_y));
    }

    pairs
}

fn calc_formula_y_driven(
    curve_form: CurveForm,
    reverse_j: bool,
    j_depth: i32,
    control_points: &[(f64, f64)],
    dx: i32,
    dy: i32,
    step_y: i32,
    parity_mode: CourseParityMode,
) -> Vec<(i32, i32)> {
    let abs_dy = dy.abs();
    let sign_y = dy.signum();

    if parity_mode == CourseParityMode::SingleSystemLeftOdd {
        if abs_dy <= 1 {
            return vec![(dx, dy)];
        }
        // Round UP to even so Min May (e.g. 3 -> sy_even=4, first_mag=3) is strictly respected
        let sy_even = ((step_y.abs() + 1) / 2).max(1) * 2;
        let target_last_shaping = if dy % 2 == 0 { dy - sign_y } else { dy };
        let abs_target = target_last_shaping.abs();

        // Generate odd cumulative course milestones: (sy_even - 1), +sy_even, ..., target_last_shaping
        let mut y_milestones: Vec<i32> = Vec::new();
        let first_mag = (sy_even - 1).min(abs_target).max(1);
        let mut m = first_mag;
        while m < abs_target {
            y_milestones.push(m * sign_y);
            m += sy_even;
        }
        y_milestones.push(target_last_shaping);

        let mut pairs = Vec::with_capacity(y_milestones.len() + 1);
        let mut cur_x = 0i32;
        let mut cur_y = 0i32;
        let last_idx = y_milestones.len() - 1;
        for (idx, y_i) in y_milestones.into_iter().enumerate() {
            let x_i = if idx == last_idx {
                dx
            } else {
                let v = (y_i as f64) / (target_last_shaping as f64);
                stoll_round(
                    (dx as f64)
                        * eval_norm_u_for_v(curve_form, reverse_j, j_depth, control_points, v),
                )
            };
            let mut delta_x = x_i - cur_x;
            if dx >= 0 && delta_x < 0 {
                delta_x = 0;
            } else if dx < 0 && delta_x > 0 {
                delta_x = 0;
            }
            let delta_y = y_i - cur_y;
            pairs.push((delta_x, delta_y));
            cur_x += delta_x;
            cur_y += delta_y;
        }
        if cur_x != dx {
            if let Some(last) = pairs.last_mut() {
                last.0 += dx - cur_x;
            }
        }
        if cur_y != dy {
            pairs.push((0, dy - cur_y));
        }
        return pairs;
    }

    let even_mode = matches!(
        parity_mode,
        CourseParityMode::EvenCourses | CourseParityMode::SingleSystemRightEven
    );
    // For SingleSystemRightEven with odd total |dy| >= 3, reserve the final odd course
    // as an unshaped `(0, sign_y)` tail so every shaping step keeps even course parity.
    let eff_abs_dy = if parity_mode == CourseParityMode::SingleSystemRightEven
        && abs_dy % 2 == 1
        && abs_dy >= 3
    {
        abs_dy - 1
    } else {
        abs_dy
    };
    let eff_dy = sign_y * eff_abs_dy;
    let abs_sy = if even_mode && eff_abs_dy >= 2 {
        let max_even = (eff_abs_dy / 2) * 2;
        ((step_y.abs() / 2).max(1) * 2).min(max_even)
    } else {
        step_y.abs().max(1).min(eff_abs_dy)
    };
    let sy = sign_y * abs_sy;
    let num_full = eff_abs_dy / abs_sy;

    let mut pairs = Vec::new();
    let mut cur_x = 0i32;
    let mut cur_y = 0i32;

    for i in 1..=num_full {
        let y_i = sy * i;
        let x_i = if y_i.abs() == eff_abs_dy {
            dx
        } else {
            let v = (y_i as f64) / (eff_dy as f64);
            stoll_round(
                (dx as f64) * eval_norm_u_for_v(curve_form, reverse_j, j_depth, control_points, v),
            )
        };
        let mut delta_x = x_i - cur_x;
        if dx >= 0 && delta_x < 0 {
            delta_x = 0;
        } else if dx < 0 && delta_x > 0 {
            delta_x = 0;
        }
        pairs.push((delta_x, sy));
        cur_x += delta_x;
        cur_y += sy;
    }

    if cur_y != eff_dy || cur_x != dx {
        if cur_y != eff_dy {
            pairs.push((dx - cur_x, eff_dy - cur_y));
            cur_y = eff_dy;
        } else if let Some(last) = pairs.last_mut() {
            last.0 += dx - cur_x;
        }
    }
    if cur_y != dy {
        pairs.push((0, dy - cur_y));
    }
    pairs
}

/// Expand `[KurvenLinie]` steps preserving per-step module widths `(dx, dy, nw, ww, fw)`.
fn expand_curve_steps_rich(steps: &[CurveStep]) -> Vec<(i32, i32, i32, i32, i32)> {
    let mut expanded = Vec::new();
    let mut i = 0usize;
    while i < steps.len() {
        let gid = steps[i].group_tag_id;
        if gid > 0 {
            let start = i;
            while i < steps.len() && steps[i].group_tag_id == gid {
                i += 1;
            }
            let block = &steps[start..i];
            let gf = block
                .iter()
                .map(|s| s.group_factor)
                .find(|&f| f > 0)
                .unwrap_or(1);
            for _ in 0..gf {
                for s in block {
                    for _ in 0..s.factor.max(1) {
                        expanded.push((
                            s.step_width,
                            s.step_height,
                            s.narrowing_width,
                            s.widening_width,
                            s.fade_out_width,
                        ));
                    }
                }
            }
        } else if steps[i].group_factor > 1
            && steps
                .get(i + 1)
                .is_some_and(|n| n.group_tag_id == 0 && n.group_factor == 0)
        {
            let start = i;
            let gf = steps[i].group_factor.max(1);
            i += 1;
            while i < steps.len() && steps[i].group_tag_id == 0 && steps[i].group_factor == 0 {
                i += 1;
            }
            let block = &steps[start..i];
            for _ in 0..gf {
                for s in block {
                    for _ in 0..s.factor.max(1) {
                        expanded.push((
                            s.step_width,
                            s.step_height,
                            s.narrowing_width,
                            s.widening_width,
                            s.fade_out_width,
                        ));
                    }
                }
            }
        } else {
            let s = &steps[i];
            let reps = s.factor.max(1) * s.group_factor.max(1);
            for _ in 0..reps {
                expanded.push((
                    s.step_width,
                    s.step_height,
                    s.narrowing_width,
                    s.widening_width,
                    s.fade_out_width,
                ));
            }
            i += 1;
        }
    }
    expanded
}

/// Run-length compress consecutive identical `(dx, dy, nw, ww, fw)` entries into `[KurvenLinie]` structs.
fn compress_rich_pairs_to_steps(pairs: &[(i32, i32, i32, i32, i32)]) -> Vec<CurveStep> {
    let mut steps: Vec<CurveStep> = Vec::new();
    for &(dx, dy, nw, ww, fw) in pairs {
        if dx == 0 && dy == 0 {
            continue;
        }
        if let Some(last) = steps.last_mut() {
            if last.step_width == dx
                && last.step_height == dy
                && last.narrowing_width == nw
                && last.widening_width == ww
                && last.fade_out_width == fw
            {
                last.factor += 1;
                continue;
            }
        }
        let idx = (steps.len() + 1) as i32;
        steps.push(CurveStep {
            index: idx,
            tag_id: idx,
            group_factor: 1,
            group_tag_id: 0,
            step_width: dx,
            step_height: dy,
            factor: 1,
            suppress_first_y: Some(0),
            narrowing_width: nw,
            widening_width: ww,
            fade_out_width: fw,
            raw: Default::default(),
        });
    }
    compress_repeating_groups(&mut steps);
    renumber_steps(&mut steps);
    steps
}

/// Proportionally resample a User Curve (`Kurve.Funktion = 5`) to `(new_dx, new_dy)`
/// preserving its normalized profile, intentional `StufungHoehe == 0` bind-off steps, and per-step module widths (Kural 10 / 49 / 54).
pub fn resample_user_curve(existing: &CurveData, new_dx: i32, new_dy: i32) -> Vec<CurveStep> {
    if existing.steps.is_empty() {
        return generate_curve_steps(&CurveGenParams {
            curve_form: CurveForm::Line,
            total_dx: new_dx,
            total_dy: new_dy,
            step_x: if new_dx < 0 { -1 } else { 1 },
            ..Default::default()
        });
    }

    let nw = existing
        .steps
        .iter()
        .find(|s| s.narrowing_width > 0)
        .map(|s| s.narrowing_width)
        .unwrap_or(existing.steps[0].narrowing_width);
    let ww = existing
        .steps
        .iter()
        .find(|s| s.widening_width > 0)
        .map(|s| s.widening_width)
        .unwrap_or(existing.steps[0].widening_width);
    let fw = existing
        .steps
        .iter()
        .find(|s| s.fade_out_width > 0)
        .map(|s| s.fade_out_width)
        .unwrap_or(existing.steps[0].fade_out_width);

    let expanded = expand_curve_steps_rich(&existing.steps);
    let (old_dx, old_dy) = curve_steps_sum(existing);
    if old_dx == 0 || old_dy == 0 || expanded.is_empty() {
        return generate_curve_steps(&CurveGenParams {
            curve_form: CurveForm::Line,
            total_dx: new_dx,
            total_dy: new_dy,
            step_x: if new_dx < 0 { -1 } else { 1 },
            narrowing_width: nw,
            widening_width: ww,
            fade_out_width: fw,
            ..Default::default()
        });
    }

    // Build cumulative normalized profile (u_k = x_k / old_dx, v_k = y_k / old_dy)
    let mut cum_x = 0i32;
    let mut cum_y = 0i32;
    let mut new_pairs: Vec<(i32, i32, i32, i32, i32)> = Vec::with_capacity(expanded.len());
    let mut prev_nx = 0i32;
    let mut prev_ny = 0i32;
    let n_steps = expanded.len();

    for (idx, &(edx, edy, snw, sww, sfw)) in expanded.iter().enumerate() {
        cum_x += edx;
        cum_y += edy;
        let is_last = idx + 1 == n_steps;
        let target_nx = if is_last {
            new_dx
        } else {
            stoll_round((cum_x as f64 / old_dx as f64) * new_dx as f64)
        };
        let target_ny = if is_last {
            new_dy
        } else if edy == 0 {
            // Preserve intentional bind-off 0-row steps (Kural 49)
            prev_ny
        } else {
            stoll_round((cum_y as f64 / old_dy as f64) * new_dy as f64)
        };
        let dnx = target_nx - prev_nx;
        let dny = target_ny - prev_ny;
        if dnx != 0 || dny != 0 {
            new_pairs.push((dnx, dny, snw, sww, sfw));
            prev_nx = target_nx;
            prev_ny = target_ny;
        }
    }

    // Guarantee exact closure
    let sum_x: i32 = new_pairs.iter().map(|(x, _, _, _, _)| *x).sum();
    let sum_y: i32 = new_pairs.iter().map(|(_, y, _, _, _)| *y).sum();
    if let Some(last) = new_pairs.last_mut() {
        last.0 += new_dx - sum_x;
        last.1 += new_dy - sum_y;
    } else if new_dx != 0 || new_dy != 0 {
        new_pairs.push((new_dx, new_dy, nw, ww, fw));
    }

    compress_rich_pairs_to_steps(&new_pairs)
}

/// Run-length compress consecutive identical `(dx, dy)` pairs into Stoll `[KurvenLinie]` structs (`Faktor >= 1`).
pub fn compress_pairs_to_steps(
    pairs: &[(i32, i32)],
    narrowing_width: i32,
    widening_width: i32,
    fade_out_width: i32,
) -> Vec<CurveStep> {
    let mut steps: Vec<CurveStep> = Vec::new();
    for &(dx, dy) in pairs {
        if dx == 0 && dy == 0 {
            continue;
        }
        if let Some(last) = steps.last_mut() {
            if last.step_width == dx && last.step_height == dy {
                last.factor += 1;
                continue;
            }
        }
        let idx = (steps.len() + 1) as i32;
        steps.push(CurveStep {
            index: idx,
            tag_id: idx,
            group_factor: 1,
            group_tag_id: 0,
            step_width: dx,
            step_height: dy,
            factor: 1,
            suppress_first_y: Some(0),
            narrowing_width,
            widening_width,
            fade_out_width,
            raw: Default::default(),
        });
    }
    compress_repeating_groups(&mut steps);
    renumber_steps(&mut steps);
    steps
}

/// Collapse consecutive repeating multi-row patterns (period 2..=6, >= 2 repeats)
/// into Stoll `GruppenTagId` / `GruppenFaktor` groups so formulas stay compact.
fn compress_repeating_groups(steps: &mut Vec<CurveStep>) {
    if steps.len() < 4 {
        return;
    }
    let key = |s: &CurveStep| {
        (
            s.step_width,
            s.step_height,
            s.factor,
            s.narrowing_width,
            s.widening_width,
            s.fade_out_width,
            s.suppress_first_y,
        )
    };
    let mut out: Vec<CurveStep> = Vec::with_capacity(steps.len());
    let mut next_gid = 1i32;
    let mut i = 0usize;
    while i < steps.len() {
        let mut matched = false;
        let max_p = ((steps.len() - i) / 2).min(6);
        for p in 2..=max_p {
            let mut reps = 1usize;
            while i + (reps + 1) * p <= steps.len()
                && (0..p).all(|k| key(&steps[i + k]) == key(&steps[i + reps * p + k]))
            {
                reps += 1;
            }
            if reps >= 2 {
                let gid = next_gid;
                next_gid += 1;
                for k in 0..p {
                    let mut st = steps[i + k].clone();
                    st.group_tag_id = gid;
                    st.group_factor = if k == 0 { reps as i32 } else { 0 };
                    out.push(st);
                }
                i += reps * p;
                matched = true;
                break;
            }
        }
        if !matched {
            out.push(steps[i].clone());
            i += 1;
        }
    }
    *steps = out;
}

fn renumber_steps(steps: &mut [CurveStep]) {
    for (i, s) in steps.iter_mut().enumerate() {
        s.index = (i + 1) as i32;
        s.tag_id = s.index;
        if s.factor < 1 {
            s.factor = 1;
        }
        s.raw.original_header = Some(format!("[KurvenLinie] = {}", s.index));
    }
}

/// Apply generated/edited curve steps onto a `LineSegment`, setting `[Kurve].Funktion = curve_form`
/// and synchronizing `NadelZahl`, `Reihen`, `Breite`, `Höhe` (`StepsSum == Header`, Kural 54).
pub fn apply_curve_to_line(
    line: &mut LineSegment,
    header: &FormHeader,
    curve_form: CurveForm,
    mut steps: Vec<CurveStep>,
) {
    renumber_steps(&mut steps);
    let mut curve = line.curve.take().unwrap_or_default();
    curve.function = curve_form.to_id();
    curve.steps = steps;

    let (sum_dx, sum_dy) = curve_steps_sum(&curve);
    let preserve_mm_x = header.input_format == crate::model::InputFormat::Mm
        && line.stitches == sum_dx
        && (line.width_mm != 0.0 || sum_dx == 0);
    let preserve_mm_y = header.input_format == crate::model::InputFormat::Mm
        && line.rows == sum_dy
        && (line.height_mm != 0.0 || sum_dy == 0);
    line.stitches = sum_dx;
    line.rows = sum_dy;
    if !preserve_mm_x {
        line.width_mm = round2(stitches_to_mm(sum_dx, header));
    }
    if !preserve_mm_y {
        line.height_mm = round2(rows_to_mm(sum_dy, header));
    }
    // Stoll zeroes step columns when a multi-step [Kurve] is active
    line.step_x = 0;
    line.step_y = 0;
    line.step_factor = 0;
    line.rest_x = 0;
    line.rest_y = 0;

    line.curve = Some(curve);
    line.ensure_child_slot(KanteChildSlot::Curve);
}

/// Recovered curve formula & parameters from an existing `[Kurve]` step table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DetectedCurveFormula {
    pub form: CurveForm,
    pub reverse_j: bool,
    pub step_drive: CurveStepDrive,
    pub step_x_mag: i32,
    pub step_y_mag: i32,
    pub even_courses: bool,
    pub row_multiple: i32,
    pub single_system: bool,
    pub min_step_height: i32,
}

/// Recover the generating formula (`Line`, `JCurve`, `SCurve`, `ReverseJ`, `Step`) and parameters
/// (`En basamak`, `Boy basamak`, `Çift May`, `Tek Sistem`, `Min May`) from a `[Kurve]` stored on disk
/// (even when stored under Stoll `Funktion = 5` to protect custom steps in `vecformeditor.exe`).
pub fn detect_curve_formula_from_steps(
    curve: &CurveData,
    side: crate::model::LineSide,
    single_system_hint: bool,
) -> Option<DetectedCurveFormula> {
    use crate::model::LineSide;

    if curve.steps.is_empty() {
        return None;
    }
    let deltas = expand_curve_steps(&curve.steps);
    if deltas.is_empty() {
        return None;
    }
    let total_dx: i32 = deltas.iter().map(|d| d.0).sum();
    let total_dy: i32 = deltas.iter().map(|d| d.1).sum();
    if total_dx == 0 && total_dy == 0 {
        return None;
    }

    let push_uniq = |v: &mut Vec<i32>, x: i32| {
        if x >= 1 && !v.contains(&x) {
            v.push(x);
        }
    };

    // Most common non-zero |dx| and |dy|
    let mut dx_counts: std::collections::HashMap<i32, usize> = std::collections::HashMap::new();
    let mut dy_counts: std::collections::HashMap<i32, usize> = std::collections::HashMap::new();
    for &(dx, dy) in &deltas {
        if dx != 0 {
            *dx_counts.entry(dx.abs()).or_insert(0) += 1;
        }
        if dy != 0 {
            *dy_counts.entry(dy.abs()).or_insert(0) += 1;
        }
    }
    let mode_dx = dx_counts
        .into_iter()
        .max_by_key(|&(k, cnt)| (cnt, k))
        .map(|(k, _)| k)
        .unwrap_or(1);
    let mode_dy = dy_counts
        .into_iter()
        .max_by_key(|&(k, cnt)| (cnt, k))
        .map(|(k, _)| k)
        .unwrap_or(1);

    let mut sx_cands = Vec::new();
    push_uniq(&mut sx_cands, mode_dx);
    if let Some(&(dx0, _)) = deltas.iter().find(|&&(dx, _)| dx != 0) {
        push_uniq(&mut sx_cands, dx0.abs());
    }
    push_uniq(&mut sx_cands, 1);

    let mut sy_cands = Vec::new();
    push_uniq(&mut sy_cands, mode_dy);
    if let Some(&(_, dy0)) = deltas.iter().find(|&&(_, dy)| dy != 0) {
        push_uniq(&mut sy_cands, dy0.abs());
    }
    push_uniq(&mut sy_cands, 1);
    push_uniq(&mut sy_cands, 2);

    let all_even_y = deltas.iter().any(|&(_, dy)| dy != 0)
        && deltas.iter().all(|&(_, dy)| dy % 2 == 0);
    let left_odd_pattern = side == LineSide::Left
        && deltas.len() >= 2
        && deltas[0].1 % 2 != 0
        && deltas[1..]
            .iter()
            .all(|&(dx, dy)| dx == 0 || dy % 2 == 0);

    let mut parity_cands: Vec<(bool, bool)> = Vec::new();
    let mut push_parity = |ev: bool, ss: bool| {
        if !parity_cands.contains(&(ev, ss)) {
            parity_cands.push((ev, ss));
        }
    };
    if single_system_hint {
        push_parity(false, true);
    }
    if left_odd_pattern {
        push_parity(false, true);
    }
    if all_even_y {
        push_parity(true, false);
        if side == LineSide::Right {
            push_parity(false, true);
        }
    }
    push_parity(false, false);

    let mut min_h_cands: Vec<i32> = vec![0];
    if let Some(mh) = deltas
        .iter()
        .filter(|&&(dx, _)| dx != 0)
        .map(|&(_, dy)| dy.abs())
        .min()
    {
        if (1..=9).contains(&mh) {
            min_h_cands.push(mh);
            if mh == 2 && all_even_y {
                min_h_cands.push(1);
            }
        }
    }

    let uniform_dx = deltas.len() >= 2 && {
        let target = deltas[0].0.abs();
        target > 0
            && deltas[..deltas.len() - 1]
                .iter()
                .all(|&(dx, _)| dx.abs() == target)
            && deltas.last().unwrap().0.abs() <= target
    };
    let uniform_dy = deltas.len() >= 2 && {
        let target = deltas[0].1.abs();
        target > 0
            && deltas[..deltas.len() - 1]
                .iter()
                .all(|&(_, dy)| dy.abs() == target)
            && deltas.last().unwrap().1.abs() <= target
    };
    let drives: [CurveStepDrive; 2] = if uniform_dy && !uniform_dx {
        [CurveStepDrive::ByHeight, CurveStepDrive::ByWidth]
    } else {
        [CurveStepDrive::ByWidth, CurveStepDrive::ByHeight]
    };

    let stored_form = CurveForm::from_id(curve.function);
    let formulas: Vec<(CurveForm, bool)> = match stored_form {
        CurveForm::Line => vec![
            (CurveForm::Line, false),
            (CurveForm::JCurve, false),
            (CurveForm::JCurve, true),
            (CurveForm::SCurve, false),
            (CurveForm::Step, false),
        ],
        CurveForm::JCurve => vec![
            (CurveForm::JCurve, false),
            (CurveForm::Line, false),
            (CurveForm::JCurve, true),
            (CurveForm::SCurve, false),
        ],
        CurveForm::SCurve => vec![
            (CurveForm::SCurve, false),
            (CurveForm::Line, false),
            (CurveForm::JCurve, false),
            (CurveForm::JCurve, true),
        ],
        CurveForm::Step => vec![(CurveForm::Step, false), (CurveForm::Line, false)],
        CurveForm::UserCurve => vec![
            (CurveForm::Line, false),
            (CurveForm::JCurve, false),
            (CurveForm::JCurve, true),
            (CurveForm::SCurve, false),
        ],
    };

    let make_parity = |ev: bool, ss: bool| -> CourseParityMode {
        if ss {
            match side {
                LineSide::Left => CourseParityMode::SingleSystemLeftOdd,
                LineSide::Right => CourseParityMode::SingleSystemRightEven,
            }
        } else if ev {
            CourseParityMode::EvenCourses
        } else {
            CourseParityMode::Any
        }
    };

    // Pass 1: exact delta sequence match
    for &(form, rev_j) in &formulas {
        for &drive in &drives {
            let mut drive_x_list = if drive == CurveStepDrive::ByWidth {
                sx_cands.clone()
            } else {
                vec![sx_cands[0]]
            };
            if drive_x_list.is_empty() {
                drive_x_list.push(1);
            }
            let mut drive_y_list = if drive == CurveStepDrive::ByHeight {
                sy_cands.clone()
            } else {
                vec![sy_cands.first().copied().unwrap_or(1)]
            };
            if drive_y_list.is_empty() {
                drive_y_list.push(1);
            }

            for &(ev, ss) in &parity_cands {
                let pm = make_parity(ev, ss);
                for &mh in &min_h_cands {
                    for &sx_mag in &drive_x_list {
                        for &sy_mag in &drive_y_list {
                            let sx_signed = if total_dx < 0 { -sx_mag } else { sx_mag };
                            let sy_signed = if total_dy < 0 { -sy_mag } else { sy_mag };
                            let cand_steps = generate_curve_steps(&CurveGenParams {
                                curve_form: form,
                                total_dx,
                                total_dy,
                                step_x: sx_signed,
                                step_y: sy_signed,
                                narrowing_width: 0,
                                widening_width: 0,
                                fade_out_width: 0,
                                parity_mode: pm,
                                step_drive: drive,
                                reverse_j: rev_j,
                                min_step_height: mh,
                                j_depth: 0,
                                control_points: Vec::new(),
                            });
                            let cand_deltas = expand_curve_steps(&cand_steps);
                            if cand_deltas == deltas {
                                return Some(DetectedCurveFormula {
                                    form,
                                    reverse_j: rev_j,
                                    step_drive: drive,
                                    step_x_mag: sx_mag.clamp(1, 99),
                                    step_y_mag: sy_mag.clamp(1, 99),
                                    even_courses: ev,
                                    row_multiple: if ev { 2 } else { 1 },
                                    single_system: ss,
                                    min_step_height: mh,
                                });
                            }
                        }
                    }
                }
            }
        }
    }

    // Pass 2: pre-monotonicity legacy curves (exact same step widths and same step count / multiset,
    // cumulative error <= 2) OR explicit Stoll formula tag (Funktion = 1, 2, 3, 4)
    if uniform_dx || uniform_dy {
        let mut sorted_actual = deltas.clone();
        sorted_actual.sort_unstable();
        for &(form, rev_j) in &formulas {
            let drive = if uniform_dy && !uniform_dx {
                CurveStepDrive::ByHeight
            } else {
                CurveStepDrive::ByWidth
            };
            let sx_mag = sx_cands[0];
            let sy_mag = sy_cands[0];
            for &(ev, ss) in &parity_cands {
                let pm = make_parity(ev, ss);
                for &mh in &min_h_cands {
                    let cand_steps = generate_curve_steps(&CurveGenParams {
                        curve_form: form,
                        total_dx,
                        total_dy,
                        step_x: if total_dx < 0 { -sx_mag } else { sx_mag },
                        step_y: if total_dy < 0 { -sy_mag } else { sy_mag },
                        narrowing_width: 0,
                        widening_width: 0,
                        fade_out_width: 0,
                        parity_mode: pm,
                        step_drive: drive,
                        reverse_j: rev_j,
                        min_step_height: mh,
                        j_depth: 0,
                        control_points: Vec::new(),
                    });
                    let cand_deltas = expand_curve_steps(&cand_steps);
                    if cand_deltas.len() == deltas.len()
                        && cand_deltas.iter().zip(deltas.iter()).all(|(a, b)| a.0 == b.0)
                    {
                        let mut sorted_cand = cand_deltas.clone();
                        sorted_cand.sort_unstable();
                        let mut cum_ax = 0i32;
                        let mut cum_cx = 0i32;
                        let mut cum_ay = 0i32;
                        let mut cum_cy = 0i32;
                        let cum_ok = cand_deltas.iter().zip(deltas.iter()).all(|(c, a)| {
                            cum_cx += c.0;
                            cum_ax += a.0;
                            cum_cy += c.1;
                            cum_ay += a.1;
                            (cum_cx - cum_ax).abs() <= 2 && (cum_cy - cum_ay).abs() <= 2
                        });
                        if sorted_cand == sorted_actual && cum_ok {
                            return Some(DetectedCurveFormula {
                                form,
                                reverse_j: rev_j,
                                step_drive: drive,
                                step_x_mag: sx_mag.clamp(1, 99),
                                step_y_mag: sy_mag.clamp(1, 99),
                                even_courses: ev,
                                row_multiple: if ev { 2 } else { 1 },
                                single_system: ss,
                                min_step_height: mh,
                            });
                        }
                    }
                }
            }
        }
    }

    if matches!(
        stored_form,
        CurveForm::Line | CurveForm::JCurve | CurveForm::SCurve | CurveForm::Step
    ) {
        let drive = if uniform_dy && !uniform_dx {
            CurveStepDrive::ByHeight
        } else {
            CurveStepDrive::ByWidth
        };
        let ss = single_system_hint || left_odd_pattern;
        let ev = !ss && all_even_y;
        return Some(DetectedCurveFormula {
            form: stored_form,
            reverse_j: false,
            step_drive: drive,
            step_x_mag: sx_cands.first().copied().unwrap_or(1).clamp(1, 99),
            step_y_mag: sy_cands.first().copied().unwrap_or(1).clamp(1, 99),
            even_courses: ev,
            row_multiple: if ev { 2 } else { 1 },
            single_system: ss,
            min_step_height: 0,
        });
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::LineSide;

    #[test]
    fn test_stoll_curve_formulas_closure_parity_and_first_step_guard() {
        // Pure Stoll JCurve cumulative rounding for dX=22, dY=40, En basamak=2, Çift May=true
        let steps_j = generate_curve_steps(&CurveGenParams {
            curve_form: CurveForm::JCurve,
            total_dx: 22,
            total_dy: 40,
            step_x: 2,
            parity_mode: CourseParityMode::EvenCourses,
            reverse_j: false,
            ..Default::default()
        });
        let deltas_j = expand_curve_steps(&steps_j);
        assert_eq!(
            deltas_j,
            vec![(2, 2), (2, 2), (2, 2), (2, 2), (2, 4), (2, 4), (2, 4), (2, 4), (2, 6), (2, 4), (2, 6)]
        );
        assert_eq!(curve_steps_sum_slice(&steps_j), (22, 40));

        // Shallow JCurve (dX=20, dY=10, En=1): first_step_guard keeps step 0 non-zero (must NOT be sorted to 0)
        let shallow_j = generate_curve_steps(&CurveGenParams {
            curve_form: CurveForm::JCurve,
            total_dx: 20,
            total_dy: 10,
            step_x: 1,
            parity_mode: CourseParityMode::Any,
            reverse_j: false,
            ..Default::default()
        });
        let shallow_deltas = expand_curve_steps(&shallow_j);
        assert!(shallow_deltas[0].1 > 0, "first_step_guard must keep step 0 > 0: {shallow_deltas:?}");
        assert_eq!(curve_steps_sum_slice(&shallow_j), (20, 10));

        // Sweep combinations for J, ReverseJ, SCurve with EvenCourses, SingleSystemLeftOdd, MinMay
        for &form in &[CurveForm::Line, CurveForm::JCurve, CurveForm::SCurve] {
            for &(dx, dy) in &[(22, 40), (-22, 40), (15, 34), (10, 26), (18, 52), (30, 60)] {
                for &sx in &[1, 2, 3] {
                    for &rev in &[false, true] {
                        if rev && form != CurveForm::JCurve {
                            continue;
                        }
                        for &pm in &[CourseParityMode::Any, CourseParityMode::EvenCourses, CourseParityMode::SingleSystemLeftOdd] {
                            for &min_h in &[0, 1, 2] {
                                let params = CurveGenParams {
                                    curve_form: form,
                                    total_dx: dx,
                                    total_dy: dy,
                                    step_x: if dx < 0 { -sx } else { sx },
                                    parity_mode: pm,
                                    reverse_j: rev,
                                    min_step_height: min_h,
                                    ..Default::default()
                                };
                                let steps = generate_curve_steps(&params);
                                assert_eq!(curve_steps_sum_slice(&steps), (dx, dy), "closure mismatch for {params:?}");
                                let deltas = expand_curve_steps(&steps);
                                if pm == CourseParityMode::EvenCourses {
                                    assert!(deltas.iter().all(|&(_, h)| h % 2 == 0));
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn test_detect_curve_formula_roundtrip() {
        for &(form, rev, drive, sx, sy, ev, ss, mh) in &[
            (CurveForm::Line, false, CurveStepDrive::ByWidth, 2, 1, true, false, 0),
            (CurveForm::JCurve, false, CurveStepDrive::ByWidth, 2, 1, true, false, 0),
            (CurveForm::JCurve, true, CurveStepDrive::ByWidth, 2, 1, false, false, 0),
            (CurveForm::SCurve, false, CurveStepDrive::ByWidth, 1, 1, false, true, 0),
            (CurveForm::JCurve, false, CurveStepDrive::ByHeight, 1, 2, true, false, 0),
            (CurveForm::Line, false, CurveStepDrive::ByWidth, 2, 1, false, false, 2),
        ] {
            let side = LineSide::Left;
            let pm = if ss {
                CourseParityMode::SingleSystemLeftOdd
            } else if ev {
                CourseParityMode::EvenCourses
            } else {
                CourseParityMode::Any
            };
            let steps = generate_curve_steps(&CurveGenParams {
                curve_form: form,
                total_dx: 22,
                total_dy: 40,
                step_x: sx,
                step_y: sy,
                parity_mode: pm,
                step_drive: drive,
                reverse_j: rev,
                min_step_height: mh,
                ..Default::default()
            });
            let data = CurveData {
                function: CurveForm::UserCurve.to_id(),
                steps,
                raw: Default::default(),
            };
            let det = detect_curve_formula_from_steps(&data, side, ss)
                .unwrap_or_else(|| panic!("failed to detect ({form:?}, rev={rev}, drive={drive:?}, sx={sx}, sy={sy}, ev={ev}, ss={ss}, mh={mh})"));
            assert_eq!(det.form, form);
            assert_eq!(det.reverse_j, rev);
            assert_eq!(det.step_drive, drive);
            if drive == CurveStepDrive::ByWidth {
                assert_eq!(det.step_x_mag, sx);
            } else {
                assert_eq!(det.step_y_mag, sy);
            }
            assert_eq!(det.even_courses, ev);
            assert_eq!(det.single_system, ss);
        }

        // Legacy v1.0.2 pre-monotonicity steps [2,2,2,2,4,4,4,4,6,4,6] still detect as JCurve (En=2, Çift May)
        let legacy = CurveData {
            function: 5,
            steps: compress_pairs_to_steps(
                &[(2,2),(2,2),(2,2),(2,2),(2,4),(2,4),(2,4),(2,4),(2,6),(2,4),(2,6)],
                6,
                0,
                0,
            ),
            raw: Default::default(),
        };
        let det_legacy = detect_curve_formula_from_steps(&legacy, LineSide::Left, false).unwrap();
        assert_eq!(det_legacy.form, CurveForm::JCurve);
        assert!(!det_legacy.reverse_j);
        assert_eq!(det_legacy.step_x_mag, 2);
        assert!(det_legacy.even_courses);

        // Arbitrary manual curve stays None (UserCurve)
        let manual = CurveData {
            function: 5,
            steps: compress_pairs_to_steps(&[(1, 10), (7, 2), (2, 12), (4, 1)], 6, 0, 0),
            raw: Default::default(),
        };
        assert!(detect_curve_formula_from_steps(&manual, LineSide::Left, false).is_none());
    }

    #[test]
    fn test_step_curve_grouping_and_single_system_right_even_odd_dy() {
        // 1. CurveForm::Step with repeating leading pattern must keep exact closure & valid group structure
        let step_params = CurveGenParams {
            curve_form: CurveForm::Step,
            total_dx: 16,
            total_dy: 40,
            step_x: 1,
            narrowing_width: 6,
            ..Default::default()
        };
        let steps = generate_curve_steps(&step_params);
        assert_eq!(curve_steps_sum_slice(&steps), (16, 40));
        assert_eq!(steps[0].step_width, 0);
        assert_eq!(steps.last().unwrap().step_height, 0);
        // Verify group headers are well-formed (every group_tag_id > 0 block starts with group_factor >= 2)
        let mut seen_gids = std::collections::HashSet::new();
        for s in &steps {
            if s.group_tag_id > 0 && seen_gids.insert(s.group_tag_id) {
                assert!(s.group_factor >= 2);
            }
        }

        // 2. SingleSystemRightEven + ByWidth + odd total_dy keeps every shaping step even and ends with (0, 1)
        let ss_params = CurveGenParams {
            curve_form: CurveForm::JCurve,
            total_dx: -12,
            total_dy: 15,
            step_x: -1,
            step_drive: CurveStepDrive::ByWidth,
            parity_mode: CourseParityMode::SingleSystemRightEven,
            min_step_height: 2,
            ..Default::default()
        };
        let feas = check_curve_feasibility(&CurveGenParams {
            total_dy: 24,
            min_step_height: 2,
            ..ss_params.clone()
        });
        assert!(feas.feasible);
        let infeas_odd = check_curve_feasibility(&CurveGenParams {
            total_dy: 23,
            min_step_height: 2,
            ..ss_params.clone()
        });
        assert!(!infeas_odd.feasible);
        assert_eq!(infeas_odd.required_min_dy, 25);

        let ss_steps = generate_curve_steps(&ss_params);
        assert_eq!(curve_steps_sum_slice(&ss_steps), (-12, 15));
        for (dx_s, dy_s) in expand_curve_steps(&ss_steps) {
            if dx_s != 0 {
                assert_eq!(dy_s % 2, 0, "Right shaping step must be even, got ({dx_s}, {dy_s})");
            }
        }

        // 3. mirror_curve_steps_single_system preserves mid-curve dx == 0 vertical segment & odd dy parity
        let left_custom = compress_pairs_to_steps(&[(2, 1), (0, 4), (2, 2), (2, 2)], 6, 0, 0);
        let right_mir = mirror_curve_steps_single_system(&left_custom, true);
        assert_eq!(curve_steps_sum_slice(&right_mir), (-6, 9));
        let exp_mir = expand_curve_steps(&right_mir);
        assert!(exp_mir.iter().any(|&(dx_s, dy_s)| dx_s == 0 && dy_s >= 2));
        for &(dx_s, dy_s) in &exp_mir {
            if dx_s != 0 {
                assert_eq!(dy_s % 2, 0, "Mirrored right shaping step must be even: {exp_mir:?}");
            }
        }
    }

    #[test]
    fn test_apply_curve_to_line_preserves_mm_when_totals_match() {
        let mut hdr = FormHeader::default();
        hdr.input_format = crate::model::InputFormat::Mm;
        let mut line = LineSegment {
            stitches: 10,
            rows: 30,
            width_mm: 10.42,
            height_mm: 30.37,
            ..Default::default()
        };
        let steps = generate_curve_steps(&CurveGenParams {
            curve_form: CurveForm::Line,
            total_dx: 10,
            total_dy: 30,
            step_x: 1,
            ..Default::default()
        });
        apply_curve_to_line(&mut line, &hdr, CurveForm::Line, steps);
        assert!((line.width_mm - 10.42).abs() < 1e-6);
        assert!((line.height_mm - 30.37).abs() < 1e-6);
    }

    #[test]
    fn test_step_single_system_and_row_multiple_preserve_geometry() {
        // Step + SingleSystemLeftOdd keeps trailing (0, 1) at the very end
        let steps = generate_curve_steps(&CurveGenParams {
            curve_form: CurveForm::Step,
            total_dx: 10,
            total_dy: 20,
            step_x: 2,
            parity_mode: CourseParityMode::SingleSystemLeftOdd,
            narrowing_width: 6,
            ..Default::default()
        });
        assert_eq!(curve_steps_sum_slice(&steps), (10, 20));
        let exp = expand_curve_steps(&steps);
        assert_eq!(exp.last().copied(), Some((0, 1)));
        assert_eq!(exp[exp.len() - 2].1, 0);

        // May Katı >= 3 with Step curve keeps trailing step horizontal (dy == 0)
        let (rm_steps, rem_dy) = generate_curve_steps_with_row_multiple(
            &CurveGenParams {
                curve_form: CurveForm::Step,
                total_dx: 8,
                total_dy: 20,
                step_x: 2,
                narrowing_width: 6,
                ..Default::default()
            },
            3,
        );
        assert_eq!(rem_dy, 2);
        assert_eq!(curve_steps_sum_slice(&rm_steps), (8, 20));
        assert_eq!(rm_steps.last().unwrap().step_height, 0);
    }

    #[test]
    fn test_resample_and_group_preserve_per_step_widths_and_manual_curve_guard() {
        // Resample preserves widths even when step 0 is a (0, 4) lead-in with width 0
        // and preserves mixed narrowing widths across steps
        let existing = CurveData {
            function: CurveForm::UserCurve.to_id(),
            steps: vec![
                CurveStep {
                    index: 1,
                    tag_id: 1,
                    group_factor: 1,
                    step_width: 0,
                    step_height: 4,
                    factor: 1,
                    narrowing_width: 0,
                    ..Default::default()
                },
                CurveStep {
                    index: 2,
                    tag_id: 2,
                    group_factor: 1,
                    step_width: 2,
                    step_height: 4,
                    factor: 1,
                    narrowing_width: 6,
                    ..Default::default()
                },
                CurveStep {
                    index: 3,
                    tag_id: 3,
                    group_factor: 1,
                    step_width: 2,
                    step_height: 4,
                    factor: 1,
                    narrowing_width: 4,
                    ..Default::default()
                },
            ],
            raw: Default::default(),
        };
        let resampled = resample_user_curve(&existing, 8, 24);
        assert_eq!(curve_steps_sum_slice(&resampled), (8, 24));
        assert!(resampled.iter().any(|s| s.narrowing_width == 6));
        assert!(resampled.iter().any(|s| s.narrowing_width == 4));

        // compress_repeating_groups must NOT merge blocks with different module widths
        let mut mixed = vec![
            CurveStep { step_width: 2, step_height: 2, factor: 1, narrowing_width: 6, group_factor: 1, ..Default::default() },
            CurveStep { step_width: 2, step_height: 4, factor: 1, narrowing_width: 6, group_factor: 1, ..Default::default() },
            CurveStep { step_width: 2, step_height: 2, factor: 1, narrowing_width: 4, group_factor: 1, ..Default::default() },
            CurveStep { step_width: 2, step_height: 4, factor: 1, narrowing_width: 4, group_factor: 1, ..Default::default() },
        ];
        compress_repeating_groups(&mut mixed);
        assert_eq!(mixed.len(), 4);
        assert!(mixed.iter().all(|s| s.group_tag_id == 0));

        // Pass 2 must NOT misclassify a scrambled manual UserCurve with the same multiset as JCurve
        let scrambled = vec![
            (2, 6), (2, 2), (2, 6), (2, 2), (2, 4), (2, 2),
            (2, 4), (2, 2), (2, 4), (2, 4), (2, 4),
        ];
        let manual = CurveData {
            function: CurveForm::UserCurve.to_id(),
            steps: compress_pairs_to_steps(&scrambled, 6, 0, 0),
            raw: Default::default(),
        };
        assert_eq!(curve_steps_sum(&manual), (22, 40));
        assert!(detect_curve_formula_from_steps(&manual, LineSide::Left, false).is_none());
    }
}
