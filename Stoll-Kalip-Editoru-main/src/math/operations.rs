use crate::math::curves::{
    apply_curve_to_line, detect_curve_formula_from_steps, generate_curve_steps,
    mirror_curve_steps_single_system, resolve_curve_module_widths, CourseParityMode, CurveGenParams,
    CurveStepDrive,
};
use crate::math::geometry::{
    snapshot_endline_distances, sync_all_endline_elements,
};
use crate::math::units::{
    auto_detect_line_function_for_element, auto_detect_line_function_in_context,
    calculate_and_set_stufung, recalc_line_from_stitches_and_rows, round2,
    rows_to_mm,
};
use crate::model::{
    CurveForm, ElementType, FormDocument, FormHeader, InputFormat, KanteChildSlot, LineFunction,
    LineSegment, LineSide, ModuleAssignment, PointEntry, PointOffset, ShapeElement, YReferenceLine,
};

/// Returns `true` only for element types whose Row 1 (`index 0`) is a locked `Temel` (`BaseLine`).
#[inline]
pub fn element_has_base_line(elem_type: ElementType) -> bool {
    elem_type == ElementType::BasicShape
}

/// Returns `true` if lines in `elem_type` participate in automatic `Reglan`/`Artırma` edge shaping detection.
/// `Tiktak` (`Gore`) and `*Marking` elements default lines to `LineFunction::None` unless user explicitly sets one.
#[inline]
pub fn element_auto_detects_shaping(elem_type: ElementType) -> bool {
    !matches!(
        elem_type,
        ElementType::Gore
            | ElementType::NecklineMarking
            | ElementType::HoleMarking
            | ElementType::OpeningMarking
    )
}

/// Re-evaluate automatic `LineFunction` (`user_set_function == false`) across all lines of `el`.
pub fn recalc_all_auto_line_functions(el: &mut ShapeElement) {
    let elem_type = el.element_type();
    if elem_type != ElementType::BasicShape {
        for l in el.left_lines.iter_mut().chain(el.right_lines.iter_mut()) {
            if l.function == LineFunction::BaseLine {
                l.function = LineFunction::None;
                l.user_set_function = false;
            }
        }
    }
    let sides = [LineSide::Left, LineSide::Right];
    for side in sides {
        let count = el.lines(side).len();
        if count == 0 {
            continue;
        }
        let closing = closing_line_index(el, side);
        let lines = el.lines_mut(side);
        for (i, line) in lines.iter_mut().enumerate() {
            auto_detect_line_function_in_context(
                line,
                i == 0,
                closing == Some(i),
                side == LineSide::Left,
                elem_type,
            );
        }
    }
}

/// Insert a new empty line segment BEFORE `row_idx` (`Yeni Çizgiyi Öne Ekle`, `Insert`, `50574`).
pub fn insert_line_before(
    doc: &mut FormDocument,
    elem_idx: usize,
    side: LineSide,
    row_idx: usize,
) -> Option<usize> {
    let endline_dists = snapshot_endline_distances(doc);

    let hdr = doc.header.clone();
    let tag_id = doc.next_line_tag_id();
    let el = doc.elements.get_mut(elem_idx)?;
    let has_base = element_has_base_line(el.element_type());
    let lines = el.lines_mut(side);
    let pos = row_idx.min(lines.len());
    let default_func = if pos == 0 && has_base {
        LineFunction::BaseLine
    } else {
        LineFunction::None
    };
    let mut new_line = LineSegment {
        tag_id,
        function: default_func,
        ..LineSegment::default()
    };
    if pos == 0 && has_base {
        new_line.rows = 0;
        new_line.stitches = if side == LineSide::Left { -100 } else { 100 };
        recalc_line_from_stitches_and_rows(&mut new_line, &hdr);
    }
    new_line.index = (pos + 1) as i32;
    lines.insert(pos, new_line);
    if side == LineSide::Right {
        el.has_right_lines_section = true;
    } else {
        el.has_left_lines_section = true;
    }
    el.renumber_lines(side);
    sync_all_endline_elements(doc, &endline_dists);
    doc.dirty = true;
    Some(pos)
}

/// Append a new line segment at the end of the shaping rows (`Yeni Çizgiyi Sona Ekle`, `50573`).
/// When a closing horizontal row (`rows == 0`, `sum_x == 0`) already exists at the bottom,
/// inserts the new row directly ABOVE the closing row so the closing row shifts down intact.
pub fn append_line(doc: &mut FormDocument, elem_idx: usize, side: LineSide) -> Option<usize> {
    let el = doc.elements.get(elem_idx)?;
    let insert_at = closing_line_index(el, side).unwrap_or_else(|| el.lines(side).len());
    insert_line_before(doc, elem_idx, side, insert_at)
}

/// Delete the selected line segment (`Seçilen Çizgileri Sil`, `Delete`, `50570`).
pub fn delete_line(
    doc: &mut FormDocument,
    elem_idx: usize,
    side: LineSide,
    row_idx: usize,
) -> Option<LineSegment> {
    let endline_dists = snapshot_endline_distances(doc);

    let el = doc.elements.get_mut(elem_idx)?;
    let lines = el.lines_mut(side);
    if row_idx >= lines.len() {
        return None;
    }
    let removed = lines.remove(row_idx);
    el.renumber_lines(side);
    sync_all_endline_elements(doc, &endline_dists);
    doc.dirty = true;
    Some(removed)
}

/// Copy a line segment (`Çizgi Kopyala`, `Ctrl+C`, `50575`).
pub fn copy_line(doc: &FormDocument, elem_idx: usize, side: LineSide, row_idx: usize) -> Option<LineSegment> {
    doc.elements.get(elem_idx)?.lines(side).get(row_idx).cloned()
}

/// Paste/replace a line segment (`Çizgi Değiştir`, `Ctrl+V`, `50576`).
/// Assigns fresh GUIDs & TagID so Stoll never encounters duplicate IDs.
/// Protects `BaseLine` (`Temel`) invariant: refuses to overwrite a locked `Temel` row unless source is `BaseLine`,
/// and remaps `BaseLine` -> `None` when pasting onto `row_idx > 0`.
pub fn paste_line(
    doc: &mut FormDocument,
    elem_idx: usize,
    side: LineSide,
    row_idx: usize,
    source: &LineSegment,
) -> bool {
    let endline_dists = snapshot_endline_distances(doc);
    let Some(el_check) = doc.elements.get(elem_idx) else {
        return false;
    };
    if row_idx >= el_check.lines(side).len() {
        return false;
    }
    let has_base = element_has_base_line(el_check.element_type());
    if el_check.is_base_line_row(side, row_idx) && source.function != LineFunction::BaseLine {
        return false;
    }
    let tag_id = doc.next_line_tag_id();
    let mut cloned = source.clone();
    for pt in &mut cloned.points {
        pt.punkt_tag_id = doc.next_point_tag_id();
    }
    let Some(el) = doc.elements.get_mut(elem_idx) else {
        return false;
    };
    let lines = el.lines_mut(side);
    if (row_idx > 0 || !has_base) && cloned.function == LineFunction::BaseLine {
        cloned.function = LineFunction::None;
    }
    cloned.tag_id = tag_id;
    cloned.guid_id = format!("{{{}}}", uuid::Uuid::new_v4().to_string().to_uppercase());
    cloned.param_guid_id = format!("{{{}}}", uuid::Uuid::new_v4().to_string().to_uppercase());
    lines[row_idx] = cloned;
    el.renumber_lines(side);
    sync_all_endline_elements(doc, &endline_dists);
    doc.dirty = true;
    true
}

/// Insert a cloned line segment BEFORE `row_idx` (`Ekle+Yapıştır`, `Ctrl+Shift+V`) with a single fresh `TagID` & GUIDs.
pub fn paste_insert_line(
    doc: &mut FormDocument,
    elem_idx: usize,
    side: LineSide,
    row_idx: usize,
    source: &LineSegment,
) -> Option<usize> {
    let endline_dists = snapshot_endline_distances(doc);
    let tag_id = doc.next_line_tag_id();
    let mut cloned = source.clone();
    for pt in &mut cloned.points {
        pt.punkt_tag_id = doc.next_point_tag_id();
    }
    let el = doc.elements.get_mut(elem_idx)?;
    let has_base = element_has_base_line(el.element_type());
    let lines = el.lines_mut(side);
    let pos = row_idx.min(lines.len());
    if (pos > 0 || !has_base) && cloned.function == LineFunction::BaseLine {
        cloned.function = LineFunction::None;
    }
    cloned.tag_id = tag_id;
    cloned.guid_id = format!("{{{}}}", uuid::Uuid::new_v4().to_string().to_uppercase());
    cloned.param_guid_id = format!("{{{}}}", uuid::Uuid::new_v4().to_string().to_uppercase());
    cloned.index = (pos + 1) as i32;
    lines.insert(pos, cloned);
    if side == LineSide::Right {
        el.has_right_lines_section = true;
    } else {
        el.has_left_lines_section = true;
    }
    el.renumber_lines(side);
    sync_all_endline_elements(doc, &endline_dists);
    doc.dirty = true;
    Some(pos)
}

/// Add a new shape element (`Yeni Eleman`, `50560`) matching Stoll VecFormEditor 1:1 (`[ENG-03]`):
/// creates a blank secondary element with 0 lines, blank `Ad:` (when `name` is `None`),
/// `mirrored: true`, and `y_ref_line = EndLine` (for `Neckline`) or `BaseLine` (for others).
pub fn add_element(doc: &mut FormDocument, element_type: ElementType, name: Option<String>) -> usize {
    let next_idx = (doc.elements.len() + 1) as i32;
    let el_name = name.unwrap_or_default();

    let y_ref = if element_type == ElementType::BasicShape {
        YReferenceLine::BaseLine
    } else {
        YReferenceLine::EndLine
    };

    let (init_y_rows, init_y_mm) = if y_ref == YReferenceLine::EndLine {
        let basic_h_rows: i32 = doc
            .basic_element()
            .map(|e| e.left_lines.iter().map(|l| l.rows).sum())
            .unwrap_or(0);
        let basic_h_mm = if doc.header.input_format == InputFormat::Mm {
            round2(rows_to_mm(basic_h_rows, &doc.header))
        } else {
            0.0
        };
        (basic_h_rows as f64, basic_h_mm)
    } else {
        (0.0, 0.0)
    };

    let init_start_width = if element_type == ElementType::Gore {
        doc.basic_element()
            .map(|e| e.start_width)
            .filter(|&w| w > 0.0)
            .unwrap_or(500.0)
    } else {
        0.0
    };

    let mut el = ShapeElement {
        index: next_idx,
        name: el_name,
        art_tag_id: element_type.to_id(),
        mirrored: true,
        start_width: init_start_width,
        offset_y_rows: init_y_rows,
        offset_y_mm: init_y_mm,
        y_ref_line: y_ref,
        has_left_lines_section: true,
        left_lines: Vec::new(),
        has_right_lines_section: false,
        right_lines: Vec::new(),
        ..ShapeElement::default()
    };
    el.raw.original_header = Some(format!("[Element] = {next_idx}"));

    doc.elements.push(el);
    doc.renumber_elements();
    doc.dirty = true;
    doc.elements.len() - 1
}

/// Delete a shape element (`Elemanı Sil`, `50561`). Refuses to delete Element 1 (`BasicShape`) or the last remaining element.
pub fn delete_element(doc: &mut FormDocument, elem_idx: usize) -> Option<ShapeElement> {
    if elem_idx == 0 || doc.elements.len() <= 1 || elem_idx >= doc.elements.len() {
        return None;
    }
    let removed = doc.elements.remove(elem_idx);
    doc.renumber_elements();
    doc.dirty = true;
    Some(removed)
}

/// Assign fresh, document-unique `PunktTagId` values to all `[Punkt]` entries on a line
/// (e.g. after copying points from a standard preset or reference line).
pub fn refresh_line_point_tag_ids(
    doc: &mut FormDocument,
    elem_idx: usize,
    side: LineSide,
    row: usize,
) {
    let count = doc
        .elements
        .get(elem_idx)
        .and_then(|el| el.lines(side).get(row))
        .map(|l| l.points.len())
        .unwrap_or(0);
    if count == 0 {
        return;
    }
    let fresh_ids: Vec<i32> = (0..count).map(|_| doc.next_point_tag_id()).collect();
    if let Some(line) = doc
        .elements
        .get_mut(elem_idx)
        .and_then(|el| el.lines_mut(side).get_mut(row))
    {
        for (pt, id) in line.points.iter_mut().zip(fresh_ids) {
            pt.punkt_tag_id = id;
        }
    }
}

/// Adopt ("Standart özellikler -> devir al") knitting properties (`[Ausblenden]`, `[Mindern]`,
/// `[Zunehmen]`, `[Abketteln]`, `[Punkt]`) from a standard preset `[Kante]` into a target line segment.
/// Preserves the target line's own geometry (`Breite`, `Höhe`, `NadelZahl`, `Reihen`, `Stufung*`, `Curve`).
pub fn apply_standard_preset_to_line(target: &mut LineSegment, preset: &LineSegment) {
    target.fade_out = preset.fade_out.clone();
    target.narrowing = preset.narrowing.clone();
    target.widening = preset.widening.clone();
    target.binding_off = preset.binding_off.clone();
    if !preset.points.is_empty() {
        target.points = preset.points.clone();
    }
    if preset.connection_points.is_some() {
        target.connection_points = preset.connection_points.clone();
    }
    target.ml_np_front = preset.ml_np_front;
    target.ml_np_back = preset.ml_np_back;
    target.second_stitch_length = preset.second_stitch_length;
    target.ml_npz_front = preset.ml_npz_front;
    target.ml_npz_back = preset.ml_npz_back;
    target.ml_np_front_index = preset.ml_np_front_index;
    target.ml_np_back_index = preset.ml_np_back_index;
    target.ml_width = preset.ml_width;
    target.change_attrib = preset.change_attrib;
    target.default_used = preset.index;
    if target.comment.is_empty() && !preset.comment.is_empty() {
        target.comment = preset.comment.clone();
    }

    if target.fade_out.is_some() {
        target.ensure_child_slot(KanteChildSlot::FadeOut);
    }
    if target.narrowing.is_some() {
        target.ensure_child_slot(KanteChildSlot::Narrowing);
    }
    if target.widening.is_some() {
        target.ensure_child_slot(KanteChildSlot::Widening);
    }
    if target.binding_off.is_some() {
        target.ensure_child_slot(KanteChildSlot::BindingOff);
    }
    for i in 0..target.points.len() {
        target.ensure_child_slot(KanteChildSlot::Point(i));
    }

    // If the target line is a curve, propagate the preset's module widths into its curve steps
    // so `En ---` / `En \\\` immediately reflect the applied Stoll or Custom preset (1:1 Stoll behavior).
    if target.curve.is_some() {
        let (nw, ww, fw) = crate::math::curves::extract_curve_module_widths(target);
        if let Some(ref mut cv) = target.curve {
            for st in &mut cv.steps {
                match target.function {
                    LineFunction::Widening => {
                        st.narrowing_width = 0;
                        st.widening_width = ww;
                        st.fade_out_width = fw;
                    }
                    LineFunction::Narrowing | LineFunction::NarrowingMulti => {
                        st.narrowing_width = nw;
                        st.widening_width = 0;
                        st.fade_out_width = fw;
                    }
                    LineFunction::FadeOut => {
                        st.narrowing_width = 0;
                        st.widening_width = 0;
                        st.fade_out_width = fw;
                    }
                    _ => {
                        if nw > 0 {
                            st.narrowing_width = nw;
                        }
                        if ww > 0 {
                            st.widening_width = ww;
                        }
                        if fw > 0 {
                            st.fade_out_width = fw;
                        }
                    }
                }
            }
        }
    }
}

/// Apply guidelines ("Yönergeler -> devir al") across either the selected element or all elements.
/// Normalizes even rows if `prefer_even_rows` is active, enforces `step_factor >= 1`,
/// applies `min_width_stitches` / `max_narrowing_step` bounds when configured, and re-syncs mirrored sides.
pub fn apply_guidelines(doc: &mut FormDocument, selected_elem_idx: usize) -> usize {
    let endline_dists = snapshot_endline_distances(doc);
    let g = doc.guidelines.clone();
    let hdr = doc.header.clone();
    let mut modified_count = 0usize;
    let mut mirrored_to_sync: Vec<usize> = Vec::new();

    for (idx, el) in doc.elements.iter_mut().enumerate() {
        if !g.apply_to_all_elements && idx != selected_elem_idx {
            continue;
        }
        let mut elem_changed = false;
        let sides: &[LineSide] = if el.mirrored {
            &[LineSide::Left]
        } else {
            &[LineSide::Left, LineSide::Right]
        };
        for &side in sides {
            for line in el.lines_mut(side).iter_mut() {
                let mut changed = false;
                if line.step_factor < 1 {
                    line.step_factor = 1;
                    changed = true;
                }
                if g.prefer_even_rows && line.rows != 0 && line.rows % 2 != 0 {
                    line.rows += if line.rows > 0 { 1 } else { -1 };
                    crate::math::units::recalc_line_from_stitches_and_rows_for_side(line, &hdr, side);
                    changed = true;
                }
                if g.max_narrowing_step > 0
                    && matches!(
                        line.function,
                        LineFunction::Narrowing | LineFunction::NarrowingMulti
                    )
                    && line.step_x.abs() > g.max_narrowing_step
                    && !line.is_curve()
                {
                    let sign = line.step_x.signum();
                    let new_sx = sign * g.max_narrowing_step;
                    calculate_and_set_stufung(line, new_sx, line.step_y);
                    changed = true;
                }
                if g.min_width_stitches > 0
                    && line.function == LineFunction::BaseLine
                    && line.stitches.abs() < g.min_width_stitches
                {
                    let sign = if line.stitches < 0 { -1 } else { 1 };
                    line.stitches = sign * g.min_width_stitches;
                    crate::math::units::recalc_line_from_stitches_and_rows_for_side(line, &hdr, side);
                    changed = true;
                }
                if changed {
                    modified_count += 1;
                    elem_changed = true;
                }
            }
        }
        if elem_changed && el.mirrored {
            mirrored_to_sync.push(idx);
        }
    }

    for idx in mirrored_to_sync {
        sync_mirrored_right_lines(doc, idx);
    }

    if modified_count > 0 {
        sync_all_endline_elements(doc, &endline_dists);
        doc.dirty = true;
    }
    modified_count
}

/// Multiply marking points (`Noktaları Çoğalt`, Dialog 4277): adds `count` offsets stepped by `(dx, dy)`
/// starting from `(start_x, start_y)` onto a line's `[Punkt]` entry (creating one if absent).
pub fn multiply_marking_points(
    line: &mut LineSegment,
    point_index: usize,
    start_x: i32,
    start_y: i32,
    dx: i32,
    dy: i32,
    count: usize,
) {
    if count == 0 {
        return;
    }
    let mut next_tag = line
        .points
        .iter()
        .map(|p| p.punkt_tag_id)
        .max()
        .unwrap_or(0)
        .max(0)
        + 1;
    while line.points.len() <= point_index {
        let p_idx = line.points.len();
        let tag_id = next_tag;
        next_tag += 1;
        line.points.push(PointEntry {
            index: p_idx as i32,
            punkt_tag_id: tag_id,
            ..PointEntry::default()
        });
        line.ensure_child_slot(KanteChildSlot::Point(p_idx));
    }
    let pt = &mut line.points[point_index];
    if pt.punkt_tag_id <= 0 {
        pt.punkt_tag_id = next_tag;
    }
    pt.offsets.clear();
    for i in 0..count {
        pt.offsets.push(PointOffset {
            index: i as i32,
            x: start_x + dx * (i as i32),
            y: start_y + dy * (i as i32),
            raw: Default::default(),
        });
    }
    pt.number_of_marks = Some(count as i32);
}

/// Document-aware variant of `multiply_marking_points` assigning document-unique `PunktTagId`s.
#[allow(clippy::too_many_arguments)]
pub fn multiply_marking_points_in_doc(
    doc: &mut FormDocument,
    elem_idx: usize,
    side: LineSide,
    row: usize,
    point_index: usize,
    start_x: i32,
    start_y: i32,
    dx: i32,
    dy: i32,
    count: usize,
) {
    if count == 0 {
        return;
    }
    let existing_len = doc
        .elements
        .get(elem_idx)
        .and_then(|el| el.lines(side).get(row))
        .map(|l| l.points.len())
        .unwrap_or(0);
    let mut new_tags = Vec::new();
    for _ in existing_len..=point_index {
        new_tags.push(doc.next_point_tag_id());
    }
    let existing_needs_tag = doc
        .elements
        .get(elem_idx)
        .and_then(|el| el.lines(side).get(row))
        .and_then(|l| l.points.get(point_index))
        .is_some_and(|p| p.punkt_tag_id <= 0);
    let replacement_tag = if existing_needs_tag {
        Some(doc.next_point_tag_id())
    } else {
        None
    };

    let Some(line) = doc
        .elements
        .get_mut(elem_idx)
        .and_then(|el| el.lines_mut(side).get_mut(row))
    else {
        return;
    };
    for tid in new_tags {
        let p_idx = line.points.len();
        line.points.push(PointEntry {
            index: p_idx as i32,
            punkt_tag_id: tid,
            ..PointEntry::default()
        });
        line.ensure_child_slot(KanteChildSlot::Point(p_idx));
    }
    let pt = &mut line.points[point_index];
    if let Some(tid) = replacement_tag {
        pt.punkt_tag_id = tid;
    }
    pt.offsets.clear();
    for i in 0..count {
        pt.offsets.push(PointOffset {
            index: i as i32,
            x: start_x + dx * (i as i32),
            y: start_y + dy * (i as i32),
            raw: Default::default(),
        });
    }
    pt.number_of_marks = Some(count as i32);
    doc.dirty = true;
}

/// Synchronize `[LinienRechts]` as the exact horizontal mirror of `[LinienLinks]` when `Gespiegelt == 1`
/// (per `MATH_AND_CURVES_SPEC.md` Section 5.2).
pub fn sync_mirrored_right_lines(doc: &mut FormDocument, elem_idx: usize) {
    let Some(is_mirrored) = doc.elements.get(elem_idx).map(|e| e.mirrored) else {
        return;
    };
    if !is_mirrored {
        return;
    }

    let left_count = doc.elements[elem_idx].left_lines.len();
    let mut new_tag_ids = Vec::with_capacity(left_count);
    for i in 0..left_count {
        let existing_tag = doc.elements[elem_idx]
            .right_lines
            .get(i)
            .map(|l| l.tag_id)
            .filter(|&t| t > 0);
        let tag = existing_tag.unwrap_or_else(|| doc.next_line_tag_id());
        new_tag_ids.push(tag);
    }

    let mut line_pt_tag_ids: Vec<Vec<i32>> = Vec::with_capacity(doc.elements[elem_idx].left_lines.len());
    for i in 0..doc.elements[elem_idx].left_lines.len() {
        let p_cnt = doc.elements[elem_idx].left_lines[i].points.len();
        let mut ids = Vec::with_capacity(p_cnt);
        for j in 0..p_cnt {
            let existing = doc.elements[elem_idx]
                .right_lines
                .get(i)
                .and_then(|rl| rl.points.get(j))
                .map(|p| p.punkt_tag_id)
                .filter(|&t| t > 0);
            ids.push(existing.unwrap_or_else(|| doc.next_point_tag_id()));
        }
        line_pt_tag_ids.push(ids);
    }

    let el = &mut doc.elements[elem_idx];
    let mut mirrored_right = Vec::with_capacity(el.left_lines.len());
    for (i, left) in el.left_lines.iter().enumerate() {
        let mut r = left.clone();
        r.tag_id = new_tag_ids[i];
        // Mirrored right lines in Stoll M1plus always share the same GuidId & ParamGuidId as their Left twin.
        r.width_mm = -left.width_mm;
        r.stitches = -left.stitches;
        r.step_x = -left.step_x;
        r.rest_x = -left.rest_x;
        if let Some(ref mut c) = r.curve {
            if left.single_system_curve && !c.steps.is_empty() {
                c.steps = mirror_curve_steps_single_system(&c.steps, true);
                for (idx, s) in c.steps.iter_mut().enumerate() {
                    s.index = (idx + 1) as i32;
                    s.tag_id = s.index;
                    s.raw.original_header = Some(format!("[KurvenLinie] = {}", s.index));
                }
            } else {
                for s in &mut c.steps {
                    s.step_width = -s.step_width;
                }
            }
            if let Some(ref mut meta) = r.curve_meta {
                meta.steps_hash = crate::model::compute_curve_steps_hash(&c.steps);
            }
        }
        for (j, pt) in r.points.iter_mut().enumerate() {
            if let Some(&tid) = line_pt_tag_ids.get(i).and_then(|v| v.get(j)) {
                pt.punkt_tag_id = tid;
            }
            for off in &mut pt.offsets {
                off.x = -off.x;
            }
        }
        // Preserve per-side Normal (`punkt_art_tag_id == 0`) Başlama/Bitiş points when the
        // existing right twin (`same guid_id`) intentionally differed from the left line
        // (e.g. user enabled only `Sol çizgiler` or only `Sağ çizgiler` without un-mirroring).
        if let Some(old_r) = el.right_lines.get(i) {
            if !left.guid_id.is_empty() && old_r.guid_id == left.guid_id {
                for slot in [0i32, 1i32] {
                    let old_r_pt = old_r
                        .points
                        .iter()
                        .find(|p| p.index == slot && p.punkt_art_tag_id == 0);
                    let new_r_has_normal = r
                        .points
                        .iter()
                        .any(|p| p.index == slot && p.punkt_art_tag_id == 0);
                    if new_r_has_normal && old_r_pt.is_none() {
                        r.points.retain(|p| !(p.index == slot && p.punkt_art_tag_id == 0));
                    } else if !new_r_has_normal {
                        if let Some(kept) = old_r_pt {
                            r.points.push(kept.clone());
                        }
                    }
                }
            }
        }
        mirrored_right.push(r);
    }
    el.right_lines = mirrored_right;
    el.has_right_lines_section = !el.right_lines.is_empty();
    el.renumber_lines(LineSide::Right);

    // Also mirror standalone markers (`[PunkteLinks]` -> `[PunkteRechts]`), preserving/allocating unique PunktTagIds
    let left_pt_count = doc.elements[elem_idx].left_points.len();
    let mut new_pt_tag_ids = Vec::with_capacity(left_pt_count);
    for i in 0..left_pt_count {
        let existing_pt_tag = doc.elements[elem_idx]
            .right_points
            .get(i)
            .map(|p| p.punkt_tag_id)
            .filter(|&t| t > 0);
        let tag = existing_pt_tag.unwrap_or_else(|| doc.next_point_tag_id());
        new_pt_tag_ids.push(tag);
    }

    let el = &mut doc.elements[elem_idx];
    let mut mirrored_pts = Vec::with_capacity(el.left_points.len());
    for (i, pt) in el.left_points.iter().enumerate() {
        let mut rpt = pt.clone();
        rpt.punkt_tag_id = new_pt_tag_ids[i];
        for off in &mut rpt.offsets {
            off.x = -off.x;
        }
        mirrored_pts.push(rpt);
    }
    el.right_points = mirrored_pts;
    el.has_right_points_section = !el.right_points.is_empty();
    renumber_points(&mut el.right_points);

    doc.dirty = true;
}

/// Synchronize all mirrored elements in the document (`[ENG-04]`).
pub fn sync_all_mirrored_elements(doc: &mut FormDocument) {
    for idx in 0..doc.elements.len() {
        if doc.elements[idx].mirrored {
            sync_mirrored_right_lines(doc, idx);
        }
    }
}

/// Swap left and right sides of an asymmetric (`!el.mirrored`) element (`[ENG-05]`),
/// mirroring horizontal deltas, curve steps, line point offsets, and standalone markers.
pub fn swap_left_right(doc: &mut FormDocument, elem_idx: usize) -> bool {
    let Some(el) = doc.elements.get_mut(elem_idx) else {
        return false;
    };

    // Ana kesimin orta eksenine göre X kaydırmasını karşı tarafa al (aynalı ve aynasız tüm elemanlar için)
    el.offset_x_stitches_base = -el.offset_x_stitches_base;
    el.offset_x_mm_base = -el.offset_x_mm_base;

    if el.mirrored {
        doc.dirty = true;
        return true;
    }

    let rem = el.distance_halves.rem_euclid(2);
    if rem != 0 {
        el.offset_x_stitches_base -= rem as f64;
        if doc.header.density_x.abs() > 1e-9 {
            let half_st_mm = 0.5 * doc.header.density_base_mm / doc.header.density_x;
            el.offset_x_mm_base -= (rem as f64) * half_st_mm;
        }
    }

    std::mem::swap(&mut el.left_lines, &mut el.right_lines);
    std::mem::swap(&mut el.left_points, &mut el.right_points);

    let flip_side = |lines: &mut [LineSegment], target_right_even: bool| {
        for l in lines.iter_mut() {
            l.stitches = -l.stitches;
            l.width_mm = -l.width_mm;
            l.step_x = -l.step_x;
            l.rest_x = -l.rest_x;
            if let Some(ref mut c) = l.curve {
                if l.single_system_curve && !c.steps.is_empty() {
                    c.steps = mirror_curve_steps_single_system(&c.steps, target_right_even);
                    for (idx, s) in c.steps.iter_mut().enumerate() {
                        s.index = (idx + 1) as i32;
                        s.tag_id = s.index;
                        s.raw.original_header = Some(format!("[KurvenLinie] = {}", s.index));
                    }
                } else {
                    for s in &mut c.steps {
                        s.step_width = -s.step_width;
                    }
                }
                if let Some(ref mut meta) = l.curve_meta {
                    meta.steps_hash = crate::model::compute_curve_steps_hash(&c.steps);
                }
            }
            for pt in &mut l.points {
                for off in &mut pt.offsets {
                    off.x = -off.x;
                }
            }
        }
    };
    flip_side(&mut el.left_lines, false);
    flip_side(&mut el.right_lines, true);

    for pt in el.left_points.iter_mut().chain(el.right_points.iter_mut()) {
        for off in &mut pt.offsets {
            off.x = -off.x;
        }
    }

    el.has_left_lines_section = !el.left_lines.is_empty();
    el.has_right_lines_section = !el.right_lines.is_empty();
    el.has_left_points_section = !el.left_points.is_empty();
    el.has_right_points_section = !el.right_points.is_empty();
    el.renumber_lines(LineSide::Left);
    el.renumber_lines(LineSide::Right);
    renumber_points(&mut el.left_points);
    renumber_points(&mut el.right_points);
    doc.dirty = true;
    true
}


/// Apply `Yönergeler` (`Reglan`, `Artırma`, `Boy`) to selected lines (`[ENG-08]`):
/// - Non-curve lines (`row > 0`): calls `calculate_and_set_stufung` (preserving `N` and `R`) and sets `default_*` flags.
/// - Formula curves (`Line`, `Step`, `JCurve`, `SCurve`): regenerates curve steps with directive `step_x`.
/// - Mirrors right lines automatically when `el.mirrored && side == LineSide::Left`.
pub fn apply_directives_to_lines(
    doc: &mut FormDocument,
    elem_idx: usize,
    side: LineSide,
    rows: &[usize],
    directive_narrowing: i32,
    directive_widening: i32,
    directive_height: i32,
) -> usize {
    let hdr = doc.header.clone();
    let std_nw = doc.guidelines.std_narrow_w;
    let std_ww = doc.guidelines.std_widen_w;
    let std_fw = doc.guidelines.std_fadeout_w;
    let mut modified = 0usize;
    let is_mirrored;

    {
        let Some(el) = doc.elements.get_mut(elem_idx) else {
            return 0;
        };
        is_mirrored = el.mirrored;
        let is_basic = el.element_type() == ElementType::BasicShape;
        let lines = el.lines_mut(side);
        let target_rows: Vec<usize> = if rows.is_empty() {
            lines
                .iter()
                .enumerate()
                .filter(|&(i, l)| {
                    !(is_basic && i == 0)
                        && l.function != LineFunction::BaseLine
                        && !(l.rows == 0 && l.default_widening == 1)
                })
                .map(|(i, _)| i)
                .collect()
        } else {
            rows.iter()
                .copied()
                .filter(|&r| {
                    !(is_basic && r == 0)
                        && lines
                            .get(r)
                            .map(|l| l.function != LineFunction::BaseLine)
                            .unwrap_or(false)
                })
                .collect()
        };

        for r in target_rows {
            let Some(line) = lines.get_mut(r) else {
                continue;
            };
            if let Some(ref c) = line.curve {
                if !c.steps.is_empty() {
                    let stored_form = CurveForm::from_id(c.function);
                    let valid_meta = line
                        .curve_meta
                        .as_ref()
                        .filter(|m| m.steps_hash == crate::model::compute_curve_steps_hash(&c.steps))
                        .cloned();
                    let detected = detect_curve_formula_from_steps(c, side, line.single_system_curve);
                    let eff_form = valid_meta
                        .as_ref()
                        .map(|m| m.form)
                        .or_else(|| detected.map(|d| d.form))
                        .unwrap_or(stored_form);
                    if matches!(
                        eff_form,
                        CurveForm::Line | CurveForm::Step | CurveForm::JCurve | CurveForm::SCurve
                    ) {
                        let step_mag = match line.function {
                            LineFunction::Narrowing | LineFunction::NarrowingMulti => {
                                directive_narrowing.abs().max(1)
                            }
                            LineFunction::Widening => directive_widening.abs().max(1),
                            _ => valid_meta
                                .as_ref()
                                .map(|m| m.step_x_mag.abs().max(1))
                                .or_else(|| detected.map(|d| d.step_x_mag))
                                .unwrap_or(1),
                        };
                        let (nw, ww, fw) =
                            resolve_curve_module_widths(line, std_nw, std_ww, std_fw);
                        let parity_mode = if line.single_system_curve {
                            match side {
                                LineSide::Left => CourseParityMode::SingleSystemLeftOdd,
                                LineSide::Right => CourseParityMode::SingleSystemRightEven,
                            }
                        } else if valid_meta.as_ref().is_some_and(|m| m.even_courses)
                            || detected.is_some_and(|d| d.even_courses)
                        {
                            CourseParityMode::EvenCourses
                        } else {
                            CourseParityMode::Any
                        };
                        let reverse_j = valid_meta
                            .as_ref()
                            .map(|m| m.reverse_j)
                            .unwrap_or_else(|| detected.is_some_and(|d| d.reverse_j));
                        let min_h = valid_meta
                            .as_ref()
                            .map(|m| m.min_step_height)
                            .unwrap_or_else(|| detected.map(|d| d.min_step_height).unwrap_or(0));
                        let drive = valid_meta
                            .as_ref()
                            .map(|m| {
                                if m.drive_by_height {
                                    CurveStepDrive::ByHeight
                                } else {
                                    CurveStepDrive::ByWidth
                                }
                            })
                            .or_else(|| detected.map(|d| d.step_drive))
                            .unwrap_or(CurveStepDrive::ByWidth);
                        let j_depth = valid_meta.as_ref().map(|m| m.j_depth).unwrap_or(0);
                        let control_points = valid_meta
                            .as_ref()
                            .map(|m| m.control_points.clone())
                            .unwrap_or_default();
                        let sy = if drive == CurveStepDrive::ByHeight {
                            if directive_height > 0 {
                                directive_height.abs()
                            } else {
                                valid_meta
                                    .as_ref()
                                    .map(|m| m.step_y_mag.abs().max(1))
                                    .or_else(|| detected.map(|d| d.step_y_mag))
                                    .unwrap_or(1)
                            }
                        } else {
                            directive_height.max(0)
                        };
                        let steps = generate_curve_steps(&CurveGenParams {
                            curve_form: eff_form,
                            total_dx: line.stitches,
                            total_dy: line.rows,
                            step_x: if line.stitches < 0 {
                                -step_mag
                            } else {
                                step_mag
                            },
                            step_y: sy,
                            narrowing_width: nw,
                            widening_width: ww,
                            fade_out_width: fw,
                            parity_mode,
                            step_drive: drive,
                            reverse_j,
                            min_step_height: min_h,
                            j_depth,
                            control_points: control_points.clone(),
                        });
                        let new_hash = crate::model::compute_curve_steps_hash(&steps);
                        let custom = reverse_j
                            || parity_mode != CourseParityMode::Any
                            || min_h > 0
                            || drive == CurveStepDrive::ByHeight
                            || step_mag != 1
                            || j_depth != 0
                            || !control_points.is_empty();
                        let save_form = if custom { CurveForm::UserCurve } else { eff_form };
                        apply_curve_to_line(line, &hdr, save_form, steps);
                        if valid_meta.is_some() || j_depth != 0 || !control_points.is_empty() {
                            line.curve_meta = Some(crate::model::CurveEditorMeta {
                                form: eff_form,
                                reverse_j,
                                drive_by_height: drive == CurveStepDrive::ByHeight,
                                step_x_mag: step_mag,
                                step_y_mag: sy.max(1),
                                even_courses: parity_mode == CourseParityMode::EvenCourses,
                                row_multiple: valid_meta
                                    .as_ref()
                                    .map(|m| m.row_multiple.max(1))
                                    .unwrap_or(if parity_mode == CourseParityMode::EvenCourses {
                                        2
                                    } else {
                                        1
                                    }),
                                single_system: line.single_system_curve,
                                min_step_height: min_h,
                                j_depth,
                                control_points,
                                steps_hash: new_hash,
                            });
                        }
                        modified += 1;
                    }
                    continue;
                }
            }

            match line.function {
                LineFunction::Narrowing | LineFunction::NarrowingMulti if line.stitches != 0 => {
                    let sx = directive_narrowing.abs().max(1) * line.stitches.signum();
                    let sy = if directive_height <= 1 { 0 } else { directive_height };
                    calculate_and_set_stufung(line, sx, sy);
                    line.default_narrowing = true;
                    modified += 1;
                }
                LineFunction::Widening if line.stitches != 0 => {
                    let sx = directive_widening.abs().max(1) * line.stitches.signum();
                    let sy = if directive_height <= 1 { 0 } else { directive_height };
                    calculate_and_set_stufung(line, sx, sy);
                    modified += 1;
                }
                _ if line.stitches == 0 && line.rows != 0 && directive_height > 0 => {
                    let sy = if directive_height <= 1 { 0 } else { directive_height };
                    calculate_and_set_stufung(line, 0, sy);
                    line.default_height = 1;
                    modified += 1;
                }
                _ => {}
            }
        }
    }

    if modified > 0 {
        if is_mirrored && side == LineSide::Left {
            sync_mirrored_right_lines(doc, elem_idx);
        }
        doc.dirty = true;
    }
    modified
}

/// Renumber standalone marking points (`[Punkt] = 1..=P`).
pub fn renumber_points(pts: &mut [PointEntry]) {
    for (i, pt) in pts.iter_mut().enumerate() {
        pt.index = (i + 1) as i32;
        pt.raw.original_header = Some(format!("[Punkt] = {}", pt.index));
    }
}

/// Copy selected standalone markers (`[ENG-12]`).
pub fn copy_markers(
    doc: &FormDocument,
    elem_idx: usize,
    side: LineSide,
    rows: &[usize],
) -> Vec<PointEntry> {
    let Some(el) = doc.elements.get(elem_idx) else {
        return Vec::new();
    };
    let pts = match side {
        LineSide::Left => &el.left_points,
        LineSide::Right => &el.right_points,
    };
    let mut sorted = rows.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    sorted
        .into_iter()
        .filter_map(|r| pts.get(r).cloned())
        .collect()
}

/// Paste/replace standalone markers starting at `start_row` (`[ENG-12]`).
pub fn paste_replace_markers(
    doc: &mut FormDocument,
    elem_idx: usize,
    side: LineSide,
    start_row: usize,
    source: &[PointEntry],
) -> usize {
    if source.is_empty() || elem_idx >= doc.elements.len() {
        return 0;
    }
    let mut cloned_list: Vec<PointEntry> = Vec::with_capacity(source.len());
    for src in source {
        let mut pt = src.clone();
        pt.punkt_tag_id = doc.next_point_tag_id();
        cloned_list.push(pt);
    }
    let is_mirrored;
    let count = cloned_list.len();
    {
        let el = &mut doc.elements[elem_idx];
        is_mirrored = el.mirrored;
        let pts = match side {
            LineSide::Left => {
                el.has_left_points_section = true;
                &mut el.left_points
            }
            LineSide::Right => {
                el.has_right_points_section = true;
                &mut el.right_points
            }
        };
        for (i, pt) in cloned_list.into_iter().enumerate() {
            let idx = start_row + i;
            if idx < pts.len() {
                pts[idx] = pt;
            } else {
                pts.push(pt);
            }
        }
        renumber_points(pts);
    }
    if is_mirrored && side == LineSide::Left {
        sync_mirrored_right_lines(doc, elem_idx);
    }
    doc.dirty = true;
    count
}

/// Paste/insert standalone markers before `before_row` (`[ENG-12]`).
pub fn paste_insert_markers(
    doc: &mut FormDocument,
    elem_idx: usize,
    side: LineSide,
    before_row: usize,
    source: &[PointEntry],
) -> usize {
    if source.is_empty() || elem_idx >= doc.elements.len() {
        return 0;
    }
    let mut cloned_list: Vec<PointEntry> = Vec::with_capacity(source.len());
    for src in source {
        let mut pt = src.clone();
        pt.punkt_tag_id = doc.next_point_tag_id();
        cloned_list.push(pt);
    }
    let is_mirrored;
    let count = cloned_list.len();
    {
        let el = &mut doc.elements[elem_idx];
        is_mirrored = el.mirrored;
        let pts = match side {
            LineSide::Left => {
                el.has_left_points_section = true;
                &mut el.left_points
            }
            LineSide::Right => {
                el.has_right_points_section = true;
                &mut el.right_points
            }
        };
        let base = before_row.min(pts.len());
        for (i, pt) in cloned_list.into_iter().enumerate() {
            pts.insert(base + i, pt);
        }
        renumber_points(pts);
    }
    if is_mirrored && side == LineSide::Left {
        sync_mirrored_right_lines(doc, elem_idx);
    }
    doc.dirty = true;
    count
}

/// Parse CSV/TSV/semicolon external table text into `LineSegment`s (`[ENG-11]`).
/// Supported row formats:
/// - `Boy, En`
/// - `Boy, En, BoyBasamak, EnBasamak, Faktor[, Yorum]`
pub fn parse_external_table_lines(
    text: &str,
    header: &FormHeader,
    side: LineSide,
) -> Vec<LineSegment> {
    let mut result = Vec::new();
    let is_left = side == LineSide::Left;

    for raw_line in text.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let sep = if trimmed.contains('\t') {
            '\t'
        } else if trimmed.contains(';') {
            ';'
        } else {
            ','
        };
        let cols: Vec<&str> = trimmed.split(sep).map(|s| s.trim()).collect();
        if cols.len() < 2 {
            continue;
        }

        let parse_f = |s: &str| -> Option<f64> {
            s.replace(',', ".")
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite())
        };
        let Some(boy_val) = parse_f(cols[0]) else {
            continue; // skip header or non-finite row
        };
        let Some(en_val) = parse_f(cols[1]) else {
            continue;
        };

        let mut seg = LineSegment {
            index: (result.len() + 1) as i32,
            ..LineSegment::default()
        };

        let side = if is_left { LineSide::Left } else { LineSide::Right };
        if header.input_format == InputFormat::Mm {
            seg.height_mm = boy_val.clamp(-100_000.0, 100_000.0);
            seg.width_mm = en_val.clamp(-100_000.0, 100_000.0);
            crate::math::units::recalc_line_from_mm_for_side(&mut seg, header, side);
        } else {
            seg.rows = boy_val.round().clamp(-100_000.0, 100_000.0) as i32;
            seg.stitches = en_val.round().clamp(-100_000.0, 100_000.0) as i32;
            let mut has_explicit_steps = false;
            if cols.len() >= 5 {
                if let (Some(sy), Some(sx)) = (
                    cols[2].parse::<i32>().ok(),
                    cols[3].parse::<i32>().ok(),
                ) {
                    seg.step_y = sy;
                    seg.step_x = sx;
                    seg.step_factor = cols[4].parse::<i32>().unwrap_or(1).max(1);
                    seg.rest_x = seg.stitches - seg.step_x * seg.step_factor;
                    seg.rest_y = seg.rows - seg.step_y * seg.step_factor;
                    seg.width_mm = crate::math::units::round2(crate::math::units::stitches_to_mm(
                        seg.stitches,
                        header,
                    ));
                    seg.height_mm = crate::math::units::round2(crate::math::units::rows_to_mm(
                        seg.rows,
                        header,
                    ));
                    has_explicit_steps = true;
                }
            }
            if !has_explicit_steps {
                crate::math::units::recalc_line_from_stitches_and_rows_for_side(
                    &mut seg, header, side,
                );
            }
        }

        if cols.len() >= 6 && !cols[5].is_empty() {
            seg.comment = cols[5].to_string();
        }
        auto_detect_line_function_for_element(&mut seg, result.is_empty(), is_left, ElementType::BasicShape);
        result.push(seg);
    }

    result
}

/// Import CSV/TSV external table rows into an element (`[ENG-11]`), assigning fresh `TagID`s
/// and syncing mirrored right lines when `el.mirrored && side == LineSide::Left`.
pub fn import_external_table_lines(
    doc: &mut FormDocument,
    elem_idx: usize,
    side: LineSide,
    text: &str,
    replace_existing: bool,
) -> usize {
    let endline_dists = snapshot_endline_distances(doc);

    let hdr = doc.header.clone();
    let elem_type = doc
        .elements
        .get(elem_idx)
        .map(|e| e.element_type())
        .unwrap_or(ElementType::BasicShape);
    let mut parsed = parse_external_table_lines(text, &hdr, side);
    if parsed.is_empty() {
        return 0;
    }
    let existing_len = doc
        .elements
        .get(elem_idx)
        .map(|e| if replace_existing { 0 } else { e.lines(side).len() })
        .unwrap_or(0);
    for (i, seg) in parsed.iter_mut().enumerate() {
        seg.tag_id = doc.next_line_tag_id();
        auto_detect_line_function_for_element(
            seg,
            existing_len + i == 0,
            side == LineSide::Left,
            elem_type,
        );
    }
    let count = parsed.len();
    let is_mirrored;
    {
        let Some(el) = doc.elements.get_mut(elem_idx) else {
            return 0;
        };
        is_mirrored = el.mirrored;
        let lines = el.lines_mut(side);
        if replace_existing {
            *lines = parsed;
        } else {
            lines.extend(parsed);
        }
        if side == LineSide::Left {
            el.has_left_lines_section = true;
        } else {
            el.has_right_lines_section = true;
        }
        el.renumber_lines(side);
    }
    sync_all_endline_elements(doc, &endline_dists);
    if is_mirrored && side == LineSide::Left {
        sync_mirrored_right_lines(doc, elem_idx);
    }
    doc.dirty = true;
    count
}

/// Smart closing-line helper matching Stoll `vecformeditor.exe` 1:1:
/// - If `sum_x == 0`, does nothing and returns `None`.
/// - If the last row (`len >= 2`) is already a horizontal closing row (`rows == 0 && function != BaseLine`),
///   adjusts its `stitches` (`-= sum_x`), sets `last_line = 0` and `default_widening = 1` (`DefaultZunehmen = 1`).
/// - Otherwise appends a clean closing horizontal row (`stitches = -sum_x, rows = 0, last_line = 0, default_widening = 1, default_used = 0`, zero sub-sections).
/// Automatically recalculates `mm`/`Stufung` and syncs mirrored right lines if `el.mirrored`.
pub fn update_or_append_closing_line(
    doc: &mut FormDocument,
    elem_idx: usize,
    side: LineSide,
) -> Option<usize> {
    let (sum_x, existing_closing_idx, is_mirrored) = {
        let el = doc.elements.get(elem_idx)?;
        let lines = el.lines(side);
        let sum_x: i32 = lines.iter().map(|l| l.stitches).sum();
        if sum_x == 0 {
            return None;
        }
        let closing_idx = if lines.len() >= 2 {
            let last_i = lines.len() - 1;
            let last = &lines[last_i];
            if last.rows == 0 && last.function != LineFunction::BaseLine {
                Some(last_i)
            } else {
                None
            }
        } else {
            None
        };
        (sum_x, closing_idx, el.mirrored)
    };

    let hdr = doc.header.clone();
    let target_idx = if let Some(idx) = existing_closing_idx {
        let el = doc.elements.get_mut(elem_idx)?;
        let lines = el.lines_mut(side);
        for (i, l) in lines.iter_mut().enumerate() {
            if i != idx && l.default_widening == 1 {
                l.default_widening = 0;
            }
        }
        if let Some(line) = lines.get_mut(idx) {
            line.stitches -= sum_x;
            line.rows = 0;
            line.last_line = 0;
            line.default_widening = 1;
            if !line.user_set_function {
                line.default_used = 0;
                line.function = LineFunction::None;
            }
            crate::math::units::recalc_line_from_stitches_and_rows_for_side(line, &hdr, side);
        }
        idx
    } else {
        let pos = append_line(doc, elem_idx, side)?;
        let el = doc.elements.get_mut(elem_idx)?;
        let lines = el.lines_mut(side);
        for (i, l) in lines.iter_mut().enumerate() {
            if i != pos && l.default_widening == 1 {
                l.default_widening = 0;
            }
        }
        if let Some(line) = lines.get_mut(pos) {
            line.stitches = -sum_x;
            line.rows = 0;
            line.last_line = 0;
            line.default_widening = 1;
            line.default_used = 0;
            line.comment.clear();
            line.function = LineFunction::None;
            line.user_set_function = false;
            line.fade_out = None;
            line.narrowing = None;
            line.widening = None;
            line.binding_off = None;
            line.connection_points = None;
            line.child_order.clear();
            crate::math::units::recalc_line_from_stitches_and_rows_for_side(line, &hdr, side);
        }
        pos
    };

    if is_mirrored && side == LineSide::Left {
        sync_mirrored_right_lines(doc, elem_idx);
    }
    doc.dirty = true;
    Some(target_idx)
}

#[inline]
fn unmirrored_side_starts(el: &ShapeElement, hdr: &FormHeader) -> (i32, i32, f64, f64) {
    let axis_x_st = el.offset_x_stitches.round() as i32;
    let left_gap = el.distance_halves / 2;
    let right_gap = el.distance_halves - left_gap;
    let left_start_st = -(axis_x_st + left_gap);
    let right_start_st = axis_x_st + right_gap;
    let half_gap_mm = if hdr.density_x.abs() > 1e-9 {
        (el.distance_halves as f64 * 0.5) * hdr.density_base_mm / hdr.density_x
    } else {
        0.0
    };
    let left_start_mm = -(el.offset_x_mm + half_gap_mm);
    let right_start_mm = el.offset_x_mm + half_gap_mm;
    (left_start_st, right_start_st, left_start_mm, right_start_mm)
}

/// Returns `Some(last_idx)` if the last line on `side` of `el` is an active horizontal closing row
/// (`rows == 0 && function != BaseLine`, and either `default_widening == 1` (`DefaultZunehmen = 1`)
/// or it is already a non-zero horizontal row closing the contour).
/// Never hijacks a freshly added blank row (`rows == 0 && stitches == 0 && default_widening == 0`).
pub fn closing_line_index(el: &ShapeElement, side: LineSide) -> Option<usize> {
    let lines = el.lines(side);
    if lines.len() < 2 {
        return None;
    }
    let last_i = lines.len() - 1;
    let last = &lines[last_i];
    if last.rows != 0 || last.function == LineFunction::BaseLine {
        return None;
    }
    if last.default_widening == 1 {
        return Some(last_i);
    }
    if last.stitches == 0 {
        return None;
    }
    if el.mirrored || el.right_lines.is_empty() {
        let sum_side: i32 = lines.iter().map(|l| l.stitches).sum();
        if sum_side == 0 {
            return Some(last_i);
        }
    } else {
        let axis_x = el.offset_x_stitches.round() as i32;
        let left_gap = el.distance_halves / 2;
        let right_gap = el.distance_halves - left_gap;
        let sum_l: i32 = el.left_lines.iter().map(|l| l.stitches).sum();
        let sum_r: i32 = el.right_lines.iter().map(|l| l.stitches).sum();
        let left_end = -(axis_x + left_gap) + sum_l;
        let right_end = (axis_x + right_gap) + sum_r;
        if left_end == right_end {
            return Some(last_i);
        }
    }
    None
}

fn closing_targets_for_side(
    el: &ShapeElement,
    hdr: &FormHeader,
    side: LineSide,
    prefix_end: usize,
) -> (i32, f64) {
    let lines = el.lines(side);
    let sum_others_st: i32 = lines[..prefix_end].iter().map(|l| l.stitches).sum();
    let sum_others_mm: f64 = lines[..prefix_end].iter().map(|l| l.width_mm).sum();
    let independent_halves = el.mirrored
        || el.right_lines.is_empty()
        || matches!(
            el.element_type(),
            ElementType::Gore
                | ElementType::Hole
                | ElementType::Opening
                | ElementType::Dart
                | ElementType::HoleMarking
                | ElementType::OpeningMarking
        )
        || (el.element_type() != ElementType::BasicShape
            && (el.offset_x_stitches.abs() > 1e-6 || el.offset_x_mm.abs() > 1e-6));
    if independent_halves {
        (-sum_others_st, round2(-sum_others_mm))
    } else {
        let opp_side = match side {
            LineSide::Left => LineSide::Right,
            LineSide::Right => LineSide::Left,
        };
        let opp_sum_st: i32 = el.lines(opp_side).iter().map(|l| l.stitches).sum();
        let opp_sum_mm: f64 = el.lines(opp_side).iter().map(|l| l.width_mm).sum();
        let (l_start_st, r_start_st, l_start_mm, r_start_mm) = unmirrored_side_starts(el, hdr);
        match side {
            LineSide::Left => {
                let opp_end_st = r_start_st + opp_sum_st;
                let opp_end_mm = r_start_mm + opp_sum_mm;
                (
                    opp_end_st - (l_start_st + sum_others_st),
                    round2(opp_end_mm - (l_start_mm + sum_others_mm)),
                )
            }
            LineSide::Right => {
                let opp_end_st = l_start_st + opp_sum_st;
                let opp_end_mm = l_start_mm + opp_sum_mm;
                (
                    opp_end_st - (r_start_st + sum_others_st),
                    round2(opp_end_mm - (r_start_mm + sum_others_mm)),
                )
            }
        }
    }
}

/// Automatically recalculate an EXISTING closing horizontal row on `(elem_idx, side)`
/// so the contour stays closed (`sum_x == 0` when mirrored/single-sided, or `left_end_x == right_end_x`
/// when unmirrored with both sides), preserving any user-chosen `LineFunction` on the closing row.
/// Also clears any stale `default_widening = 1` on non-closing rows and cleans leftover template blocks
/// when a manual row becomes a closing line.
/// Does NOT append a new closing row if none exists yet (use `ensure_closing_line_for_side` for that).
pub fn auto_sync_closing_line_for_side(
    doc: &mut FormDocument,
    elem_idx: usize,
    side: LineSide,
) -> bool {
    let hdr = doc.header.clone();
    let (existing_closing, is_mirrored, targets) = {
        let Some(el) = doc.elements.get(elem_idx) else {
            return false;
        };
        if el.lines(side).is_empty() {
            return false;
        }
        let closing = closing_line_index(el, side);
        let t = closing.map(|c_idx| closing_targets_for_side(el, &hdr, side, c_idx));
        (closing, el.mirrored, t)
    };

    let mut changed = false;
    {
        let el = &mut doc.elements[elem_idx];
        let lines = el.lines_mut(side);
        for (i, line) in lines.iter_mut().enumerate() {
            if Some(i) != existing_closing && line.default_widening == 1 {
                line.default_widening = 0;
                changed = true;
            }
        }
        if let (Some(c_idx), Some((target_stitches, target_width_mm))) = (existing_closing, targets) {
            let use_mm = hdr.input_format == InputFormat::Mm;
            if let Some(line) = lines.get_mut(c_idx) {
                let was_not_closing = line.default_widening != 1;
                let has_leftover_blocks = was_not_closing
                    && !line.user_set_function
                    && line.function == LineFunction::None
                    && (line.fade_out.is_some()
                        || line.narrowing.is_some()
                        || line.widening.is_some()
                        || line.binding_off.is_some()
                        || line
                            .connection_points
                            .as_ref()
                            .is_some_and(|cp| cp.points.is_empty()));
                let needs_update = if use_mm {
                    (line.width_mm - target_width_mm).abs() > 1e-3
                        || line.height_mm.abs() > 1e-3
                        || line.rows != 0
                        || line.last_line != 0
                        || was_not_closing
                        || has_leftover_blocks
                } else {
                    line.stitches != target_stitches
                        || line.rows != 0
                        || line.last_line != 0
                        || was_not_closing
                        || has_leftover_blocks
                };
                if needs_update {
                    line.last_line = 0;
                    line.default_widening = 1;
                    if was_not_closing && !line.user_set_function && line.function == LineFunction::None {
                        line.comment.clear();
                        line.default_used = 0;
                        line.fade_out = None;
                        line.narrowing = None;
                        line.widening = None;
                        line.binding_off = None;
                        if line
                            .connection_points
                            .as_ref()
                            .is_some_and(|cp| cp.points.is_empty())
                        {
                            line.connection_points = None;
                        }
                        line.child_order.retain(|s| {
                            !matches!(
                                s,
                                KanteChildSlot::FadeOut
                                    | KanteChildSlot::Narrowing
                                    | KanteChildSlot::Widening
                                    | KanteChildSlot::BindingOff
                            ) && !(matches!(s, KanteChildSlot::ConnectionPoints)
                                && line.connection_points.is_none())
                        });
                    }
                    if use_mm {
                        line.width_mm = target_width_mm;
                        line.height_mm = 0.0;
                        crate::math::units::recalc_line_from_mm_for_side(line, &hdr, side);
                    } else {
                        line.stitches = target_stitches;
                        line.rows = 0;
                        crate::math::units::recalc_line_from_stitches_and_rows_for_side(
                            line, &hdr, side,
                        );
                    }
                    changed = true;
                }
            }
        }
    }

    if changed {
        if is_mirrored && side == LineSide::Left {
            sync_mirrored_right_lines(doc, elem_idx);
        }
        doc.dirty = true;
    }
    changed
}

/// Ensure a closing horizontal row exists and closes the contour on `(elem_idx, side)`
/// (`sum_x == 0` when mirrored/single-sided, or `left_end_x == right_end_x` when unmirrored with both sides).
pub fn ensure_closing_line_for_side(
    doc: &mut FormDocument,
    elem_idx: usize,
    side: LineSide,
) -> bool {
    if auto_sync_closing_line_for_side(doc, elem_idx, side) {
        return true;
    }
    let hdr = doc.header.clone();
    let use_mm = hdr.input_format == InputFormat::Mm;
    let (existing_closing, has_height, target_st, target_mm, is_mirrored) = {
        let Some(el) = doc.elements.get(elem_idx) else {
            return false;
        };
        let lines = el.lines(side);
        if lines.is_empty() {
            return false;
        }
        let closing = closing_line_index(el, side);
        let has_h = lines.iter().any(|l| l.rows != 0 || l.height_mm.abs() > 1e-3)
            || (!el.mirrored
                && !el.right_lines.is_empty()
                && el.right_lines
                    .iter()
                    .any(|l| l.rows != 0 || l.height_mm.abs() > 1e-3));
        let (ts, tm) = closing_targets_for_side(el, &hdr, side, lines.len());
        (closing, has_h, ts, tm, el.mirrored)
    };
    let is_open = if use_mm { target_mm.abs() > 0.05 } else { target_st != 0 };
    if existing_closing.is_some() || !has_height || !is_open {
        return false;
    }
    let tag_id = doc.next_line_tag_id();
    let el = &mut doc.elements[elem_idx];
    let lines = el.lines_mut(side);
    for l in lines.iter_mut() {
        if l.default_widening == 1 {
            l.default_widening = 0;
        }
    }
    let pos = lines.len();
    let mut closing = LineSegment {
        index: (pos + 1) as i32,
        tag_id,
        stitches: target_st,
        width_mm: target_mm,
        rows: 0,
        height_mm: 0.0,
        function: LineFunction::None,
        user_set_function: false,
        last_line: 0,
        default_used: 0,
        default_widening: 1,
        connection_points: None,
        child_order: Vec::new(),
        ..LineSegment::default()
    };
    if use_mm {
        crate::math::units::recalc_line_from_mm_for_side(&mut closing, &hdr, side);
    } else {
        crate::math::units::recalc_line_from_stitches_and_rows_for_side(&mut closing, &hdr, side);
    }
    lines.push(closing);
    if side == LineSide::Right {
        el.has_right_lines_section = true;
    } else {
        el.has_left_lines_section = true;
    }
    el.renumber_lines(side);
    if is_mirrored && side == LineSide::Left {
        sync_mirrored_right_lines(doc, elem_idx);
    }
    doc.dirty = true;
    true
}

fn unmirrored_sync_order(doc: &FormDocument, elem_idx: usize) -> [LineSide; 2] {
    let Some(el) = doc.elements.get(elem_idx) else {
        return [LineSide::Left, LineSide::Right];
    };
    let hdr = &doc.header;
    let c_left = closing_line_index(el, LineSide::Left);
    let c_right = closing_line_index(el, LineSide::Right);
    match (c_left, c_right) {
        (None, Some(_)) => [LineSide::Right, LineSide::Left],
        (Some(_), None) => [LineSide::Left, LineSide::Right],
        (Some(_), Some(_)) => {
            let (l_start_st, r_start_st, l_start_mm, r_start_mm) = unmirrored_side_starts(el, hdr);
            if hdr.input_format == InputFormat::Mm {
                let l_end = l_start_mm + el.left_lines.iter().map(|l| l.width_mm).sum::<f64>();
                let r_end = r_start_mm + el.right_lines.iter().map(|l| l.width_mm).sum::<f64>();
                if l_end.abs() <= 1e-3 && r_end.abs() > 1e-3 {
                    [LineSide::Right, LineSide::Left]
                } else {
                    [LineSide::Left, LineSide::Right]
                }
            } else {
                let l_end = l_start_st + el.left_lines.iter().map(|l| l.stitches).sum::<i32>();
                let r_end = r_start_st + el.right_lines.iter().map(|l| l.stitches).sum::<i32>();
                if l_end == 0 && r_end != 0 {
                    [LineSide::Right, LineSide::Left]
                } else {
                    [LineSide::Left, LineSide::Right]
                }
            }
        }
        (None, None) => [LineSide::Left, LineSide::Right],
    }
}

/// Ensure every closed-contour element and active side in `doc` has a closing row before saving.
/// Open elements (Gore/Tiktak, Opening/Açıklık, Dart/Pens, *Marking) are NOT auto-closed on save,
/// though users may still add a closing line manually via `ensure_closing_line_for_side`.
pub fn ensure_all_closing_lines(doc: &mut FormDocument) -> bool {
    let mut any_changed = false;
    for elem_idx in 0..doc.elements.len() {
        let Some(el) = doc.elements.get(elem_idx) else {
            continue;
        };
        let is_closed_contour = matches!(
            el.element_type(),
            ElementType::BasicShape
                | ElementType::Neckline
                | ElementType::Armhole
                | ElementType::Hole
        );
        if !is_closed_contour {
            continue;
        }
        let is_unmirrored_dual = !el.mirrored && !el.right_lines.is_empty();
        if is_unmirrored_dual {
            let [first_side, _second_side] = unmirrored_sync_order(doc, elem_idx);
            if ensure_closing_line_for_side(doc, elem_idx, first_side) {
                any_changed = true;
            }
        } else if ensure_closing_line_for_side(doc, elem_idx, LineSide::Left) {
            any_changed = true;
        }
    }
    any_changed
}

/// Automatically synchronize the closing horizontal row (`En / İğne`) on every element and side
/// whenever any line changes so every contour stays mathematically closed,
/// keeping any user-chosen function on the closing line (default `LineFunction::None`).
pub fn auto_sync_closing_lines(doc: &mut FormDocument) -> bool {
    let mut any_changed = false;
    for elem_idx in 0..doc.elements.len() {
        let is_unmirrored_dual = doc
            .elements
            .get(elem_idx)
            .is_some_and(|el| !el.mirrored && !el.right_lines.is_empty());
        if is_unmirrored_dual {
            let [first_side, second_side] = unmirrored_sync_order(doc, elem_idx);
            if auto_sync_closing_line_for_side(doc, elem_idx, first_side) {
                any_changed = true;
            }
            if auto_sync_closing_line_for_side(doc, elem_idx, second_side) {
                any_changed = true;
            }
        } else if auto_sync_closing_line_for_side(doc, elem_idx, LineSide::Left) {
            any_changed = true;
        }
    }
    any_changed
}

pub fn set_active_module_width_on_list(
    modules: &mut Vec<ModuleAssignment>,
    for_all_structures: i64,
    width: i32,
) {
    if (0..=12).contains(&for_all_structures) {
        let target_id = for_all_structures as i32;
        if let Some(m) = modules.iter_mut().find(|m| m.module_art_id == target_id) {
            m.width = width;
        } else {
            modules.push(ModuleAssignment {
                module_art_id: target_id,
                width,
                ..ModuleAssignment::default()
            });
        }
        return;
    }

    if let Some(m) = modules.iter_mut().find(|m| m.module_art_id == 0) {
        m.width = width;
    } else if let Some(m) = modules.iter_mut().find(|m| m.module_art_id >= 0) {
        m.width = width;
    } else if let Some(m) = modules.first_mut() {
        m.width = width;
    } else {
        modules.push(ModuleAssignment {
            module_art_id: 0,
            width,
            ..ModuleAssignment::default()
        });
    }
}

/// Apply global standard widths & height (`Standart özellikler` -> `çevir al`) across ALL elements
/// and sides in `doc`:
/// - Updates `doc.guidelines.std_narrow_w` / `std_widen_w`.
/// - Updates `[Mindern]` / `[Zunehmen]` module widths AND `[KurvenLinie]` rows (`MindernBreite`,
///   `ZunehmenBreite`) on `Narrowing`/`NarrowingMulti` (`reglan_w`) and `Widening` (`artirma_w`) lines.
/// - Updates vertical step height (`StufungY` / `boy_h`) on straight vertical lines (`stitches == 0 && rows != 0`).
/// - Syncs mirrored right lines automatically.
pub fn apply_standard_widths_to_all(
    doc: &mut FormDocument,
    reglan_w: i32,
    artirma_w: i32,
    boy_h: i32,
) -> usize {
    let nw = reglan_w.max(0);
    let ww = artirma_w.max(0);
    let bh = boy_h.max(0);

    doc.guidelines.std_narrow_w = nw;
    doc.guidelines.std_widen_w = ww;

    let mut modified_count = 0usize;
    let elem_count = doc.elements.len();

    for ei in 0..elem_count {
        let is_mirrored = doc.elements[ei].mirrored;
        let is_basic = doc.elements[ei].element_type() == ElementType::BasicShape;
        let sides: &[LineSide] = if is_mirrored {
            &[LineSide::Left]
        } else {
            &[LineSide::Left, LineSide::Right]
        };

        let mut elem_changed = false;
        for &side in sides {
            let lines = doc.elements[ei].lines_mut(side);
            for (r_idx, line) in lines.iter_mut().enumerate() {
                if (is_basic && r_idx == 0)
                    || line.function == LineFunction::BaseLine
                    || (r_idx > 0 && line.rows == 0 && line.default_widening == 1)
                {
                    continue;
                }

                let mut line_changed = false;
                match line.function {
                    LineFunction::Narrowing => {
                        let is_multistage = line.narrowing.as_ref().is_some_and(|n| {
                            n.modules
                                .iter()
                                .any(|m| m.fair_isle_status == 1 || m.fair_isle_status == 2)
                        });
                        if !is_multistage {
                            let nar = line.narrowing.get_or_insert_with(Default::default);
                            let fa = nar.for_all_structures;
                            set_active_module_width_on_list(&mut nar.modules, fa, nw);
                            line.ensure_child_slot(KanteChildSlot::Narrowing);
                            line.default_narrowing = true;
                            if let Some(ref mut cv) = line.curve {
                                for st in &mut cv.steps {
                                    st.narrowing_width = nw;
                                    st.widening_width = 0;
                                }
                            }
                            line_changed = true;
                        }
                    }
                    LineFunction::NarrowingMulti => {}
                    LineFunction::Widening => {
                        let wid = line.widening.get_or_insert_with(Default::default);
                        let fa = wid.for_all_structures;
                        set_active_module_width_on_list(&mut wid.modules, fa, ww);
                        line.ensure_child_slot(KanteChildSlot::Widening);
                        if let Some(ref mut cv) = line.curve {
                            for st in &mut cv.steps {
                                st.widening_width = ww;
                                st.narrowing_width = 0;
                            }
                        }
                        line_changed = true;
                    }
                    _ if line.stitches == 0 && line.rows != 0 && bh > 0 && !line.is_curve() => {
                        calculate_and_set_stufung(line, 0, bh);
                        line.default_height = 1;
                        line_changed = true;
                    }
                    _ => {}
                }

                if line_changed {
                    modified_count += 1;
                    elem_changed = true;
                }
            }
        }

        if elem_changed && is_mirrored {
            sync_mirrored_right_lines(doc, ei);
        }
    }

    if modified_count > 0 {
        doc.dirty = true;
    }
    modified_count
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::geometry::set_element_distance_from_bottom;

    #[test]
    fn test_gore_and_marking_elements_have_no_baseline_or_auto_raglan() {
        let mut doc = FormDocument::new_default_template();
        let hdr = doc.header.clone();
        // Basic element with height 260 rows
        let b0 = append_line(&mut doc, 0, LineSide::Left).unwrap();
        assert_eq!(doc.elements[0].left_lines[b0].function, LineFunction::BaseLine);
        let b1 = append_line(&mut doc, 0, LineSide::Left).unwrap();
        doc.elements[0].left_lines[b1].rows = 260;
        recalc_line_from_stitches_and_rows(&mut doc.elements[0].left_lines[b1], &hdr);

        // Add Tiktak (Gore = 5) and append a line (40, 16)
        let gore_idx = add_element(&mut doc, ElementType::Gore, None);
        assert!((doc.elements[gore_idx].start_width - 500.0).abs() < 1e-6);
        let g0 = append_line(&mut doc, gore_idx, LineSide::Left).unwrap();
        assert_ne!(doc.elements[gore_idx].left_lines[g0].function, LineFunction::BaseLine);
        assert_eq!(doc.elements[gore_idx].left_lines[g0].rows, 0);

        doc.elements[gore_idx].left_lines[g0].stitches = 40;
        doc.elements[gore_idx].left_lines[g0].rows = 16;
        recalc_line_from_stitches_and_rows(&mut doc.elements[gore_idx].left_lines[g0], &hdr);
        auto_detect_line_function_in_context(
            &mut doc.elements[gore_idx].left_lines[g0],
            true,
            false,
            true,
            ElementType::Gore,
        );
        assert_eq!(doc.elements[gore_idx].left_lines[g0].function, LineFunction::None);

        // Setting Y offset from bottom updates offset_y_rows (keeping offset_y_mm untouched in Stitches mode, matching Stoll BUG-02)
        // and updates offset_y_mm when in Mm mode.
        set_element_distance_from_bottom(&mut doc, gore_idx, 200.0, false).unwrap();
        assert_eq!(doc.elements[gore_idx].offset_y_rows, 200.0);
        set_element_distance_from_bottom(&mut doc, gore_idx, 100.0, true).unwrap();
        assert!((doc.elements[gore_idx].offset_y_mm - 100.0).abs() < 0.02);
    }

    #[test]
    fn test_asymmetric_closing_sync_paste_and_marker_tag_ids() {
        // 1. Unmirrored off-center asymmetric contour stays closed (left_end_x == right_end_x != 0)
        let mut doc = FormDocument::new_default_template();
        let hdr = doc.header.clone();
        doc.elements[0].mirrored = false;
        doc.elements[0].offset_x_stitches = 5.0;
        doc.elements[0].distance_halves = 2; // left starts at -(5+1)=-6, right at +(5+1)=+6
        doc.elements[0].left_lines = vec![
            LineSegment {
                index: 1,
                tag_id: 1,
                stitches: -50,
                rows: 0,
                function: LineFunction::BaseLine,
                ..Default::default()
            },
            LineSegment {
                index: 2,
                tag_id: 2,
                stitches: 10,
                rows: 40,
                ..Default::default()
            },
            LineSegment {
                index: 3,
                tag_id: 3,
                stitches: 56, // ends at -6 - 50 + 10 + 56 = +10
                rows: 0,
                default_widening: 1,
                ..Default::default()
            },
        ];
        doc.elements[0].right_lines = vec![
            LineSegment {
                index: 1,
                tag_id: 4,
                stitches: 50,
                rows: 0,
                function: LineFunction::BaseLine,
                ..Default::default()
            },
            LineSegment {
                index: 2,
                tag_id: 5,
                stitches: -46, // ends at +6 + 50 - 46 = +10
                rows: 40,
                ..Default::default()
            },
        ];
        doc.elements[0].has_right_lines_section = true;

        // Already closed off-center at X=+10: ensure_all_closing_lines & auto_sync_closing_lines preserve it!
        assert!(!auto_sync_closing_lines(&mut doc));
        assert!(!ensure_all_closing_lines(&mut doc));
        assert_eq!(doc.elements[0].left_lines[2].stitches, 56);

        // Editing left row 2 shifts closure; auto_sync updates left closing line to match right_end_x=+10
        doc.elements[0].left_lines[1].stitches = 16;
        assert!(auto_sync_closing_lines(&mut doc));
        assert_eq!(doc.elements[0].left_lines[2].stitches, 50); // -6 - 50 + 16 + 50 = +10
        assert!(crate::math::geometry::validate_document(&doc).errors().next().is_none());

        // 2. paste_line strips BaseLine when pasting onto row 0 of Neckline
        let neck_idx = add_element(&mut doc, ElementType::Neckline, None);
        let _ = append_line(&mut doc, neck_idx, LineSide::Left);
        let base_src = doc.elements[0].left_lines[0].clone();
        assert!(paste_line(&mut doc, neck_idx, LineSide::Left, 0, &base_src));
        assert_eq!(doc.elements[neck_idx].left_lines[0].function, LineFunction::None);

        // 3. multiply_marking_points & multiply_marking_points_in_doc never leave punkt_tag_id == 0
        multiply_marking_points(&mut doc.elements[0].left_lines[1], 0, 0, 0, 2, 4, 3);
        assert!(doc.elements[0].left_lines[1].points[0].punkt_tag_id > 0);
        multiply_marking_points_in_doc(&mut doc, 0, LineSide::Left, 1, 1, 0, 0, 1, 2, 2);
        assert!(doc.elements[0].left_lines[1].points[1].punkt_tag_id > 0);

        // 4. Manual closing row cleans leftover template comment, module blocks, and empty connection_points
        let mut clean_doc = FormDocument::new_default_template();
        clean_doc.elements[0].left_lines = vec![
            LineSegment {
                index: 1,
                tag_id: 1,
                stitches: -80,
                function: LineFunction::BaseLine,
                ..Default::default()
            },
            LineSegment {
                index: 2,
                tag_id: 2,
                stitches: 0,
                rows: 40,
                ..Default::default()
            },
            LineSegment {
                index: 3,
                tag_id: 3,
                stitches: 80,
                rows: 0,
                default_widening: 0,
                default_used: 2,
                comment: "CMS  >6< / <1>".to_string(),
                narrowing: Some(Default::default()),
                connection_points: Some(Default::default()),
                child_order: vec![KanteChildSlot::Narrowing, KanteChildSlot::ConnectionPoints],
                ..Default::default()
            },
        ];
        recalc_line_from_stitches_and_rows(&mut clean_doc.elements[0].left_lines[2], &hdr);
        assert!(auto_sync_closing_lines(&mut clean_doc));
        let cl = &clean_doc.elements[0].left_lines[2];
        assert_eq!(cl.default_widening, 1);
        assert_eq!(cl.default_used, 0);
        assert!(cl.comment.is_empty());
        assert!(cl.narrowing.is_none());
        assert!(cl.connection_points.is_none());
        assert!(cl.child_order.is_empty());

        // 5. Configuring Kenar düzeltme ([Ausblenden]) on an already-closing row (without changing Genel Function)
        // must NEVER be wiped by auto_sync_closing_lines!
        clean_doc.elements[0].left_lines[2].fade_out = Some(crate::model::FadeOutProps {
            use_module_color: true,
            for_all_structures: 0,
            ..Default::default()
        });
        clean_doc.elements[0].left_lines[2].ensure_child_slot(KanteChildSlot::FadeOut);
        assert!(!auto_sync_closing_lines(&mut clean_doc));
        let cl_after = &clean_doc.elements[0].left_lines[2];
        assert!(cl_after.fade_out.as_ref().is_some_and(|f| f.use_module_color));
    }
}

