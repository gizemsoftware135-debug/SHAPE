pub mod curves;
pub mod geometry;
pub mod operations;
pub mod units;

pub use curves::{
    apply_curve_to_line, check_curve_feasibility, compress_pairs_to_steps, curve_steps_sum,
    curve_steps_sum_slice, detect_curve_formula_from_steps, detect_even_courses_from_steps,
    expand_curve_steps, extract_curve_module_widths, generate_curve_steps,
    generate_curve_steps_with_row_multiple,
    mirror_curve_steps_single_system, normalize_curve_groups, resample_user_curve,
    resolve_curve_module_widths, CourseParityMode, CurveFeasibility, CurveGenParams,
    CurveStepDrive, DetectedCurveFormula, DEFAULT_STD_FADEOUT_WIDTH, DEFAULT_STD_NARROW_WIDTH,
    DEFAULT_STD_WIDEN_WIDTH,
};
pub use geometry::{
    compute_range_summary, element_distance_from_top, evaluate_document_geometry,
    evaluate_row_errors, set_element_distance_from_bottom, set_element_distance_from_top,
    snapshot_endline_distances, sync_all_endline_elements, sync_endline_element_y,
    validate_document, DocumentGeometry, ElementGeometry, RangeSummary, SegmentSpan,
    ValidationIssue, ValidationReport, ValidationSeverity, Vec2,
};
pub use operations::{
    add_element, append_line, apply_directives_to_lines, apply_guidelines,
    apply_standard_preset_to_line, apply_standard_widths_to_all, auto_sync_closing_line_for_side,
    refresh_line_point_tag_ids,
    auto_sync_closing_lines, can_use_doubling_margins, clear_doubling_margins_always,
    clear_doubling_margins_if_synthetic,
    closing_line_index, compose_comment_with_np_names, copy_line, copy_markers, delete_element,
    delete_line, duplicate_element, element_auto_detects_shaping, element_has_base_line, ensure_all_closing_lines,
    ensure_closing_line_for_side, extract_np_names, import_external_table_lines, insert_cloned_element, insert_line_before,
    is_doubling_line, lookup_np_definition_in_doc, multiply_marking_points, parse_external_table_lines, paste_insert_line,
    paste_insert_markers, paste_line, paste_replace_markers, recalc_all_auto_line_functions,
    renumber_points, set_visible_line_comment, swap_left_right, swap_left_right_all, sync_all_mirrored_elements,
    sync_curve_fade_out_width, sync_doubling_settings_for_line, sync_mirrored_right_lines,
    sync_np_name_across_matching_lines,
    transliterate_turkish_to_ascii, update_or_append_closing_line,
    visible_line_comment,
};
pub use units::{
    apply_default_stufung_for_guidelines, apply_default_stufung_with_step,
    apply_stufung_for_directives,
    auto_detect_line_function, auto_detect_line_function_for_element,
    auto_detect_line_function_in_context, calculate_and_set_stufung, convert_input_format,
    mm_to_rows, mm_to_stitches, recalc_document_for_density_change, recalc_line_from_mm,
    recalc_line_from_mm_for_side, recalc_line_from_step_edit,
    recalc_line_from_step_edit_for_element, recalc_line_from_steps,
    recalc_line_from_stitches_and_rows, recalc_line_from_stitches_and_rows_for_side, round2,
    rows_to_mm, stitches_to_mm, stoll_round,
};
