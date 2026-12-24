use std::path::Path;

use stoll_kalip_editoru::catalog::{
    clamp_rect_to_work_area, export_settings_bundle_with_template_path,
    import_settings_bundle_to_dir, knitting_structure_name_tr, relocate_rect_into_work_area,
    ModuleCategory, MonitorWorkRect, StollCatalog, UserSettings, KNITTING_STRUCTURES,
};
use stoll_kalip_editoru::io::bitmap::{decode_muster_bitmap, render_muster_bitmap};
use stoll_kalip_editoru::io::parser::decode_form_utf16le;
use stoll_kalip_editoru::io::serializer::{encode_form_utf16le, serialize_form_text};
use stoll_kalip_editoru::io::{
    load_file, load_form_curve, load_form_curve_from_bytes, load_from_bytes, parse_dxf_contour,
    save_file, save_form_curve, save_form_curve_to_bytes, save_to_bytes,
    save_to_bytes_with_options, SaveOptions,
};
use stoll_kalip_editoru::math::{
    add_element, append_line, apply_curve_to_line, apply_directives_to_lines, apply_guidelines,
    apply_standard_preset_to_line, apply_standard_widths_to_all,
    auto_detect_line_function_for_element, auto_sync_closing_lines, calculate_and_set_stufung,
    check_curve_feasibility, closing_line_index, compute_range_summary, convert_input_format,
    copy_line, copy_markers, curve_steps_sum, delete_element, delete_line,
    detect_even_courses_from_steps, element_distance_from_top, evaluate_document_geometry,
    expand_curve_steps, extract_curve_module_widths, generate_curve_steps,
    import_external_table_lines, insert_line_before, mirror_curve_steps_single_system, mm_to_rows,
    mm_to_stitches, multiply_marking_points, normalize_curve_groups, paste_insert_markers,
    paste_line, paste_replace_markers, recalc_document_for_density_change, recalc_line_from_mm,
    recalc_line_from_step_edit, recalc_line_from_steps, recalc_line_from_stitches_and_rows,
    resample_user_curve, resolve_curve_module_widths, rows_to_mm, set_element_distance_from_top,
    stitches_to_mm, swap_left_right, sync_mirrored_right_lines, update_or_append_closing_line,
    validate_document, CourseParityMode, CurveGenParams, CurveStepDrive,
};
use stoll_kalip_editoru::model::{
    BindingOffProps, CurveData, CurveForm, ElementType, FormDocument, InputFormat, KanteChildSlot,
    LineFunction, LineSegment, LineSide, ModuleAssignment, NarrowingProps, PointEntry,
    ShapeCutType, UndoStack, WideningProps, YReferenceLine,
};

fn make_sample_rect_doc() -> FormDocument {
    let mut doc = FormDocument::new_default_template();
    doc.header.name = "Sample_Rect".to_string();
    let hdr = doc.header.clone();
    let mut l1 = LineSegment {
        index: 1,
        tag_id: 1,
        stitches: -75,
        rows: 0,
        function: LineFunction::BaseLine,
        ..Default::default()
    };
    recalc_line_from_stitches_and_rows(&mut l1, &hdr);
    let mut l2 = LineSegment {
        index: 2,
        tag_id: 2,
        stitches: 0,
        rows: 180,
        function: LineFunction::None,
        ..Default::default()
    };
    recalc_line_from_stitches_and_rows(&mut l2, &hdr);
    let mut l3 = LineSegment {
        index: 3,
        tag_id: 3,
        stitches: 75,
        rows: 0,
        function: LineFunction::None,
        last_line: 0,
        default_widening: 1,
        ..Default::default()
    };
    recalc_line_from_stitches_and_rows(&mut l3, &hdr);
    doc.elements[0].left_lines = vec![l1, l2, l3];
    doc
}

fn assert_lossless_roundtrip_file(path: &str) {
    if !Path::new(path).exists() {
        eprintln!("Skipping missing test corpus file: {path}");
        return;
    }

    let orig_bytes = std::fs::read(path).expect("read original shp/shv");
    let orig_doc = load_from_bytes(&orig_bytes).expect("parse original shp/shv");

    let orig_form_bytes = {
        let mut comp = cfb::CompoundFile::open(std::io::Cursor::new(&orig_bytes)).unwrap();
        let mut s = comp.open_stream("/Form").unwrap();
        let mut buf = Vec::new();
        std::io::Read::read_to_end(&mut s, &mut buf).unwrap();
        buf
    };
    let (orig_text, orig_bom, _) = decode_form_utf16le(&orig_form_bytes).unwrap();
    assert!(!orig_bom, "Stoll Form stream must not have BOM: {path}");

    let rt_text = serialize_form_text(&orig_doc);
    let rt_form_bytes = encode_form_utf16le(&rt_text, orig_doc.ole.form_had_bom);

    let orig_lines: Vec<&str> = orig_text.lines().collect();
    let rt_lines: Vec<&str> = rt_text.lines().collect();
    assert_eq!(
        orig_lines.len(),
        rt_lines.len(),
        "Line count mismatch in {path}: orig={} vs rt={}",
        orig_lines.len(),
        rt_lines.len()
    );
    for (idx, (a, b)) in orig_lines.iter().zip(rt_lines.iter()).enumerate() {
        assert_eq!(
            a,
            b,
            "Line {} mismatch in {path}:\n  orig: {:?}\n  rt:   {:?}",
            idx + 1,
            a,
            b
        );
    }
    assert_eq!(
        orig_form_bytes, rt_form_bytes,
        "UTF-16LE Form stream byte mismatch in {path}"
    );

    let saved_ole = save_to_bytes_with_options(
        &orig_doc,
        SaveOptions {
            regenerate_bitmap: false,
            bitmap_max_dim: 202,
        },
    )
    .expect("save OLE2 bytes");
    let reloaded = load_from_bytes(&saved_ole).expect("reload saved OLE2");
    assert_eq!(orig_doc.header.name, reloaded.header.name);
    assert_eq!(orig_doc.elements.len(), reloaded.elements.len());
    assert_eq!(orig_doc.ole.summary_info, reloaded.ole.summary_info);
    assert_eq!(
        serialize_form_text(&orig_doc),
        serialize_form_text(&reloaded),
        "Re-parsed OLE2 Form text differs for {path}"
    );
}

#[test]
fn test_real_stoll_corpus_lossless_roundtrip() {
    let corpus = [
        r"D:\Stoll\M1plus\8.0.010\ConfigData\defaultform.shp",
        r"D:\Stoll\M1plus\8.0.010\ConfigData\defaultform_user.shp",
        r"D:\Stoll\M1plus\8.0.010\ConfigData\defaultformk&wbody.shp",
        r"D:\Stoll\M1plus\8.0.010\ConfigData\defaultformk&wneck.shp",
        r"D:\Stoll\M1plus\8.0.010\ConfigData\defaultformk&wsleeve.shp",
        r"D:\DESEN\SU-TEKSTIL\HW27-28\SUW27-06\SUW27-06-ON_ARKA.shp",
        r"D:\Stoll\M1plus\8.0.010\Form\1_raglan-back-38.shv",
        r"D:\Stoll\M1plus\8.0.010\Form\1_raglan-front-38.shv",
        r"D:\Stoll\M1plus\8.0.010\Form\1_raglan-sleeve-38.shv",
        r"D:\Stoll\M1plus\8.0.010\Form\2_set-in-front-v-neck-38.shv",
        r"D:\Stoll\M1plus\8.0.010\Form\3_set-in-l-round-front-r-neck-38.shv",
        r"D:\Stoll\M1plus\8.0.010\Form\5_top-front.shv",
        r"D:\Stoll\M1plus\8.0.010\Form\6_french-front-v.shv",
    ];
    for path in corpus {
        assert_lossless_roundtrip_file(path);
    }

    // Also sweep ALL .shv/.shp files directly inside D:\Stoll\M1plus\8.0.010\Form
    let form_dir = Path::new(r"D:\Stoll\M1plus\8.0.010\Form");
    if form_dir.exists() {
        let mut count = 0usize;
        if let Ok(entries) = std::fs::read_dir(form_dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if let Some(ext) = p.extension().and_then(|e| e.to_str()) {
                    if ext.eq_ignore_ascii_case("shp") || ext.eq_ignore_ascii_case("shv") {
                        assert_lossless_roundtrip_file(&p.to_string_lossy());
                        count += 1;
                    }
                }
            }
        }
        assert!(count >= 10, "Expected >=10 real Stoll Form files tested, got {count}");
    }
}

#[test]
fn test_exact_disassembled_j_and_s_curves() {
    // Verified reference vector from SUW27-06-ON_ARKA.shp Kante 6:
    // Input: dx = 14, dy = 30, step_x = 2
    // Expected: (2,2)x1, (2,3)x2, (2,5)x3, (2,7)x1
    let j_steps = generate_curve_steps(&CurveGenParams {
        curve_form: CurveForm::JCurve,
        total_dx: 14,
        total_dy: 30,
        step_x: 2,
        step_y: 0,
        narrowing_width: 2,
        widening_width: 0,
        fade_out_width: 2,
        ..Default::default()
    });
    let j_tuples: Vec<(i32, i32, i32)> = j_steps
        .iter()
        .map(|s| (s.step_width, s.step_height, s.factor))
        .collect();
    assert_eq!(j_tuples, vec![(2, 2, 1), (2, 3, 2), (2, 5, 3), (2, 7, 1)]);

    // Verified S-curve vector from MATH_AND_CURVES_SPEC.md Section 4.5:
    // Input: dx = 20, dy = 40, step_x = 2
    // Expected: (2,3)x1, (2,4)x1, (2,5)x2, (2,6)x1, (2,5)x2, (2,3)x2, (2,1)x1
    let s_steps = generate_curve_steps(&CurveGenParams {
        curve_form: CurveForm::SCurve,
        total_dx: 20,
        total_dy: 40,
        step_x: 2,
        step_y: 0,
        narrowing_width: 6,
        widening_width: 0,
        fade_out_width: 2,
        ..Default::default()
    });
    let s_tuples: Vec<(i32, i32, i32)> = s_steps
        .iter()
        .map(|s| (s.step_width, s.step_height, s.factor))
        .collect();
    assert_eq!(
        s_tuples,
        vec![
            (2, 3, 1),
            (2, 4, 1),
            (2, 5, 2),
            (2, 6, 1),
            (2, 5, 2),
            (2, 3, 2),
            (2, 1, 1)
        ]
    );
}

#[test]
fn test_unit_conversions_and_calculate_and_set_stufung() {
    let mut doc = make_sample_rect_doc();
    doc.header.density_base_mm = 100.0;
    doc.header.density_x = 26.0;
    doc.header.density_y = 45.0;

    assert_eq!(mm_to_stitches(100.0, &doc.header), 26);
    assert_eq!(mm_to_rows(100.0, &doc.header), 45);
    assert!((stitches_to_mm(26, &doc.header) - 100.0).abs() < 1e-6);
    assert!((rows_to_mm(45, &doc.header) - 100.0).abs() < 1e-6);

    let line = &mut doc.elements[0].left_lines[1];
    line.step_x = 1;
    line.step_y = 4;
    line.step_factor = 15;
    line.rest_x = 0;
    line.rest_y = 2;
    recalc_line_from_steps(line, &doc.header);
    assert_eq!(line.stitches, 15);
    assert_eq!(line.rows, 62);
    assert!((line.width_mm - 57.69).abs() < 0.02);
    assert!((line.height_mm - 137.78).abs() < 0.02);

    // CalculateAndSetStufung exact cases
    line.stitches = 20;
    line.rows = 83;
    calculate_and_set_stufung(line, 2, 0);
    assert_eq!(line.step_factor, 10);
    assert_eq!(line.step_x, 2);
    assert_eq!(line.step_y, 8);
    assert_eq!(line.rest_x, 0);
    assert_eq!(line.rest_y, 3);

    line.width_mm = 100.0;
    line.height_mm = 200.0;
    recalc_line_from_mm(line, &doc.header);
    assert_eq!(line.stitches, 26);
    assert_eq!(line.rows, 90);

    doc.header.density_x = 30.0;
    recalc_document_for_density_change(&mut doc);
    convert_input_format(&mut doc, InputFormat::Stitches);
    assert_eq!(doc.header.input_format, InputFormat::Stitches);
    convert_input_format(&mut doc, InputFormat::Steps);
    assert_eq!(doc.header.input_format, InputFormat::Steps);
    convert_input_format(&mut doc, InputFormat::Mm);
    assert_eq!(doc.header.input_format, InputFormat::Mm);
}

#[test]
fn test_all_curve_forms_closure_and_resampling() {
    let cases = [
        (CurveForm::Line, 35, 112, 1),
        (CurveForm::Line, -28, 84, 2),
        (CurveForm::Step, 20, 60, 2),
        (CurveForm::JCurve, 40, 120, 2),
        (CurveForm::JCurve, -18, 52, 2),
        (CurveForm::SCurve, 32, 96, 2),
        (CurveForm::SCurve, -24, 68, 2),
    ];

    for (form, dx, dy, sx) in cases {
        let params = CurveGenParams {
            curve_form: form,
            total_dx: dx,
            total_dy: dy,
            step_x: sx,
            step_y: 0,
            narrowing_width: 6,
            widening_width: 0,
            fade_out_width: 2,
            ..Default::default()
        };
        let steps = generate_curve_steps(&params);
        assert!(!steps.is_empty(), "Curve steps must not be empty for {form:?}");
        for s in &steps {
            assert!(s.factor >= 1, "Faktor must be >= 1");
            assert_eq!(s.narrowing_width, 6);
            assert_eq!(s.fade_out_width, 2);
        }
        let curve = CurveData {
            function: form.to_id(),
            steps,
            raw: Default::default(),
        };
        let (sum_x, sum_y) = curve_steps_sum(&curve);
        assert_eq!(sum_x, dx, "dx sum mismatch for {form:?}");
        assert_eq!(sum_y, dy, "dy sum mismatch for {form:?}");

        let resampled = resample_user_curve(&curve, dx + dx.signum() * 4, dy + 8);
        let r_curve = CurveData {
            function: CurveForm::UserCurve.to_id(),
            steps: resampled,
            raw: Default::default(),
        };
        let (rx, ry) = curve_steps_sum(&r_curve);
        assert_eq!(rx, dx + dx.signum() * 4);
        assert_eq!(ry, dy + 8);
    }

    let mut doc = make_sample_rect_doc();
    let steps = generate_curve_steps(&CurveGenParams {
        curve_form: CurveForm::JCurve,
        total_dx: 30,
        total_dy: 100,
        step_x: 2,
        ..Default::default()
    });
    let hdr = doc.header.clone();
    apply_curve_to_line(&mut doc.elements[0].left_lines[1], &hdr, CurveForm::JCurve, steps);
    doc.elements[0].left_lines[2].stitches = 45;
    recalc_line_from_stitches_and_rows(&mut doc.elements[0].left_lines[2], &hdr);
    sync_mirrored_right_lines(&mut doc, 0);

    let report = validate_document(&doc);
    assert!(
        !report.has_errors(),
        "Expected 0 validation errors, got: {:?}",
        report.issues
    );
}

#[test]
fn test_geometry_bitmap_catalog_and_operations() {
    // Blank new document starts with 0 lines (#48 item 5)
    let blank = FormDocument::new_default_template();
    assert!(blank.elements[0].left_lines.is_empty());
    assert_eq!(blank.elements[0].name, "");

    let mut doc = make_sample_rect_doc();
    let mut undo = UndoStack::default();

    let geom = evaluate_document_geometry(&doc);
    assert_eq!(geom.elements.len(), 1);
    assert_eq!(geom.elements[0].total_height_rows, 180);
    let span = compute_range_summary(&geom.elements[0], LineSide::Left, 0, 2).unwrap();
    assert_eq!(span.row_start, 1);
    assert_eq!(span.row_end, 3);
    assert_eq!(span.delta_st, (0, 180));

    let bmp = render_muster_bitmap(&doc, 202);
    let decoded = decode_muster_bitmap(&bmp).expect("valid rendered MusterBitmap");
    assert_eq!(decoded.height, 202);
    assert!(decoded.width >= 32);

    let bytes = save_to_bytes(&doc).expect("save new doc");
    let reloaded = load_from_bytes(&bytes).expect("reload new doc");
    assert_eq!(reloaded.header.name, doc.header.name);
    assert_eq!(reloaded.elements[0].left_lines.len(), 3);

    undo.push("Insert line", &doc);
    let pos = insert_line_before(&mut doc, 0, LineSide::Left, 1).unwrap();
    assert_eq!(pos, 1);
    assert_eq!(doc.elements[0].left_lines.len(), 4);
    assert!(undo.undo(&mut doc));
    assert_eq!(doc.elements[0].left_lines.len(), 3);
    assert!(undo.redo(&mut doc));
    assert_eq!(doc.elements[0].left_lines.len(), 4);

    let copied = copy_line(&doc, 0, LineSide::Left, 0).unwrap();
    assert!(paste_line(&mut doc, 0, LineSide::Left, 1, &copied));
    assert!(delete_line(&mut doc, 0, LineSide::Left, 1).is_some());
    assert!(append_line(&mut doc, 0, LineSide::Left).is_some());

    let neck_idx = add_element(&mut doc, ElementType::Neckline, None);
    assert_eq!(neck_idx, 1);
    assert_eq!(doc.elements.len(), 2);
    assert_eq!(doc.elements[neck_idx].name, "");
    assert!(delete_element(&mut doc, neck_idx).is_some());
    assert_eq!(doc.elements.len(), 1);

    multiply_marking_points(&mut doc.elements[0].left_lines[0], 0, 10, 5, 4, 2, 3);
    assert_eq!(doc.elements[0].left_lines[0].points[0].offsets.len(), 3);
    let _ = apply_guidelines(&mut doc, 0);

    let mut cat = StollCatalog::load_with_autodetect();
    assert!(!cat.stoll_presets.is_empty());
    assert_eq!(KNITTING_STRUCTURES.len(), 13);
    assert_eq!(knitting_structure_name_tr(0), "Strüktür tekplaka");
    assert_eq!(knitting_structure_name_tr(12), "Pelüş");
    apply_standard_preset_to_line(
        &mut doc.elements[0].left_lines[0],
        &cat.stoll_presets[0].template_line,
    );
    let mod_name = cat.module_name("{70037774-DA09-11d3-BE14-00A0C9D4B941}");
    assert!(!mod_name.is_empty() && mod_name != "(Modül yok)");
    let _ = cat.resolve_module("{70037774-DA09-11d3-BE14-00A0C9D4B941}");
    if cat.stoll_data_root.is_some() {
        let deleted_mod = cat
            .resolve_module("{A0EB0C74-54C4-4295-9B98-63BC5E75BECF}")
            .expect("resolve .M1_Module_Deleted fallback");
        assert!(!deleted_mod.name.is_empty());
        assert!(
            deleted_mod.thumbnail.is_some(),
            "expected real M3_UTL_Bitmap thumbnail from .M1_Module_Deleted"
        );
    }

    let real_path = r"D:\DESEN\SU-TEKSTIL\HW27-28\SUW27-06\SUW27-06-ON_ARKA.shp";
    if Path::new(real_path).exists() {
        let real_doc = load_file(real_path).unwrap();
        let mb = real_doc.ole.muster_bitmap.as_ref().expect("MusterBitmap present");
        let img = decode_muster_bitmap(mb).expect("decode real MusterBitmap");
        assert_eq!(img.width, 103);
        assert_eq!(img.height, 202);
    }
}

#[test]
fn test_phase2_engine_parity_eng01_to_eng13() {
    // [ENG-01] & [ENG-02] Stoll DB category indexing & cut-type preset reload
    let mut cat = StollCatalog::load_with_autodetect();
    if cat.stoll_data_root.is_some() {
        assert!(cat.modules_for_category(ModuleCategory::Narrowing).len() >= 25);
        assert!(cat.modules_for_category(ModuleCategory::NarrowingMultistage).len() == 6);
        assert!(cat.modules_for_category(ModuleCategory::Widening).len() >= 10);
        assert!(cat.modules_for_category(ModuleCategory::BindOff).len() >= 10);
        assert!(cat.modules_for_category(ModuleCategory::FadeOut).len() >= 5);
        assert!(cat.modules_for_category(ModuleCategory::Start).len() >= 5);
        assert!(cat.modules_for_category(ModuleCategory::End).len() >= 2);
        assert!(cat.modules_for_category(ModuleCategory::Point).len() >= 2);
        assert!(
            cat.modules_for_category_and_structure(ModuleCategory::Narrowing, 0)
                .len()
                >= 20
        );
        // Empty structure slot must NOT leak modules from other knitting structures
        assert!(
            cat.modules_for_category_and_structure(ModuleCategory::Widening, 2)
                .is_empty()
        );

        cat.reload_for_cut_type(ShapeCutType::KwBodyFront);
        assert_eq!(cat.active_cut_type, ShapeCutType::KwBodyFront);
        assert!(!cat.stoll_presets.is_empty());
        cat.reload_for_cut_type(ShapeCutType::Standard);
        assert_eq!(cat.active_cut_type, ShapeCutType::Standard);
    }

    // [ENG-03] Blank secondary element on add_element
    let mut doc = make_sample_rect_doc();
    let neck_idx = add_element(&mut doc, ElementType::Neckline, None);
    assert!(doc.elements[neck_idx].left_lines.is_empty());
    assert_eq!(doc.elements[neck_idx].name, "");
    assert_eq!(element_distance_from_top(&doc, neck_idx), (0.0, 0.0));

    // [ENG-07] Bitiş çizgisi positioning & Error 13655 overflow guard
    let _ = append_line(&mut doc, neck_idx, LineSide::Left);
    doc.elements[neck_idx].left_lines[0].rows = 40;
    doc.elements[neck_idx].left_lines[0].stitches = 20;
    assert!(set_element_distance_from_top(&mut doc, neck_idx, 10.0, false).is_ok());
    assert_eq!(doc.elements[neck_idx].offset_y_rows, 130.0); // 180 - 40 - 10
    assert!(set_element_distance_from_top(&mut doc, neck_idx, 200.0, false).is_err());

    // [ENG-04] & [ENG-05] Mirroring + SwapLeftRight (lines + points + curves)
    doc.elements[0].left_points.push(PointEntry {
        index: 1,
        ..PointEntry::default()
    });
    doc.elements[0].left_points[0].offsets[0].x = -12;
    sync_mirrored_right_lines(&mut doc, 0);
    assert_eq!(doc.elements[0].right_lines.len(), 3);
    assert_eq!(doc.elements[0].right_points.len(), 1);
    assert_eq!(doc.elements[0].right_points[0].offsets[0].x, 12);

    doc.elements[0].mirrored = false;
    assert!(swap_left_right(&mut doc, 0));
    assert_eq!(doc.elements[0].left_points[0].offsets[0].x, -12);

    // [ENG-06] StepX/StepY edit preserves N/R in İlmekler mode; Factor edit updates N/R
    let hdr = doc.header.clone();
    let line = &mut doc.elements[0].left_lines[1];
    line.stitches = 20;
    line.rows = 83;
    line.step_x = 2;
    line.step_y = 0;
    recalc_line_from_step_edit(line, &hdr, false, false, true);
    assert_eq!(line.stitches, 20);
    assert_eq!(line.rows, 83);
    assert_eq!(line.step_factor, 10);
    assert_eq!(line.rest_y, 3);
    line.step_factor = 12;
    recalc_line_from_step_edit(line, &hdr, true, false, true);
    assert_eq!(line.stitches, 24);
    assert_eq!(line.rows, 99);

    // [ENG-08] ApplyDirectives
    doc.elements[0].left_lines[1].function = LineFunction::Narrowing;
    let changed = apply_directives_to_lines(&mut doc, 0, LineSide::Left, &[1], 2, 1, 4);
    assert_eq!(changed, 1);
    assert_eq!(doc.elements[0].left_lines[1].step_x, 2);
    assert_eq!(doc.elements[0].left_lines[1].step_y, 4);

    // [ENG-09] Remayözleme (`[Abketteln]`): NEVER emits non-existent `AbkettelTyp`, and
    // catalog distinguishes `Modül` (`BindOff`) vs `RA` (`BindOffCa`) by GUID root.
    doc.elements[0].left_lines[1].binding_off = Some(BindingOffProps {
        modules: vec![ModuleAssignment {
            module_art_id: 0,
            id: "{0A4C87EC-24EB-4C71-90AC-F3FB9793E0A4}".to_string(),
            ..Default::default()
        }],
        ..BindingOffProps::default()
    });
    let saved = save_to_bytes(&doc).unwrap();
    let reloaded = load_from_bytes(&saved).unwrap();
    let reloaded_bo = reloaded.elements[0].left_lines[1].binding_off.as_ref().unwrap();
    assert!(reloaded_bo.raw.get_raw("AbkettelTyp").is_none());
    assert_eq!(reloaded_bo.modules[0].id, "{0A4C87EC-24EB-4C71-90AC-F3FB9793E0A4}");
    let offline_cat = StollCatalog::load_from_root(None, ShapeCutType::Standard);
    assert_eq!(offline_cat.bind_off_type_for_guid("{0A4C87EC-24EB-4C71-90AC-F3FB9793E0A4}"), 1);
    assert_eq!(offline_cat.bind_off_type_for_guid("{A372A90F-50DD-11D4-BE63-00A0C9ECEF97}"), 0);
    if cat.stoll_data_root.is_some() {
        let mod_list = cat.modules_for_category_and_structure(ModuleCategory::BindOff, 0);
        let ra_list = cat.modules_for_category_and_structure(ModuleCategory::BindOffCa, 0);
        assert_eq!(mod_list.len(), 16);
        assert_eq!(ra_list.len(), 61);
        assert_ne!(mod_list[0].guid, ra_list[0].guid);
        assert_eq!(cat.bind_off_type_for_guid(&mod_list[0].guid), 0);
        assert_eq!(cat.bind_off_type_for_guid(&ra_list[0].guid), 1);
    }

    // [ENG-10] .FormCurve (OLE2 CFB v3) save & load round-trip
    let crv_steps = generate_curve_steps(&CurveGenParams {
        curve_form: CurveForm::JCurve,
        total_dx: 14,
        total_dy: 30,
        step_x: 2,
        narrowing_width: 6,
        ..Default::default()
    });
    let crv = CurveData {
        function: CurveForm::JCurve.to_id(),
        steps: crv_steps,
        raw: Default::default(),
    };
    let tmp_crv = std::env::temp_dir().join("kalipeditor_test_curve.FormCurve");
    save_form_curve(&tmp_crv, &crv).unwrap();
    let loaded_crv = load_form_curve(&tmp_crv).unwrap();
    let _ = std::fs::remove_file(&tmp_crv);
    assert_eq!(loaded_crv.function, CurveForm::JCurve.to_id());
    assert_eq!(curve_steps_sum(&loaded_crv), (14, 30));

    // [ENG-11] External CSV/TSV table import
    let csv = "Boy;En;BoyBas;EnBas;Faktor;Yorum\n0;-60;0;-60;1;Taban\n100;20;4;1;20;Reglan\n";
    let imported = import_external_table_lines(&mut doc, neck_idx, LineSide::Left, csv, true);
    assert_eq!(imported, 2);
    assert_eq!(doc.elements[neck_idx].left_lines[0].stitches, -60);
    assert_eq!(doc.elements[neck_idx].left_lines[1].comment, "Reglan");

    // [ENG-12] Real marker clipboard
    let copied_pts = copy_markers(&doc, 0, LineSide::Left, &[0]);
    assert_eq!(copied_pts.len(), 1);
    assert_eq!(paste_insert_markers(&mut doc, 0, LineSide::Left, 0, &copied_pts), 1);
    assert_eq!(doc.elements[0].left_points.len(), 2);
    assert_eq!(paste_replace_markers(&mut doc, 0, LineSide::Left, 1, &copied_pts), 1);

    // [ENG-13] ASCII DXF contour import
    let dxf = "0\nSECTION\n2\nENTITIES\n0\nLWPOLYLINE\n10\n0.0\n20\n0.0\n10\n-200.0\n20\n0.0\n10\n-200.0\n20\n500.0\n10\n0.0\n20\n500.0\n0\nENDSEC\n0\nEOF\n";
    let dxf_doc = parse_dxf_contour(dxf, "TestDXF").unwrap();
    assert_eq!(dxf_doc.header.input_format, InputFormat::Mm);
    assert_eq!(dxf_doc.elements[0].left_lines.len(), 3);
}

#[test]
fn test_bucket1_regression_new_shp_validation_curves_and_neck() {
    // 1. Brand-new blank .shp creation -> Temel Row 1 -> lines + J-curve -> Neckline EndLine -> save -> reload -> validate
    let mut doc = FormDocument::new_default_template();
    assert_eq!(doc.elements[0].start_width, 500.0);

    // Row 1 defaults to BaseLine (Temel)
    let r0 = append_line(&mut doc, 0, LineSide::Left).unwrap();
    assert_eq!(r0, 0);
    assert_eq!(doc.elements[0].left_lines[0].function, LineFunction::BaseLine);

    let hdr = doc.header.clone();
    doc.elements[0].left_lines[0].stitches = -90;
    doc.elements[0].left_lines[0].rows = 0;
    recalc_line_from_stitches_and_rows(&mut doc.elements[0].left_lines[0], &hdr);
    auto_detect_line_function_for_element(
        &mut doc.elements[0].left_lines[0],
        true,
        true,
        ElementType::BasicShape,
    );
    assert_eq!(doc.elements[0].left_lines[0].function, LineFunction::BaseLine);

    // Row 2: straight side (140 rows)
    let r1 = append_line(&mut doc, 0, LineSide::Left).unwrap();
    doc.elements[0].left_lines[r1].stitches = 0;
    doc.elements[0].left_lines[r1].rows = 140;
    recalc_line_from_stitches_and_rows(&mut doc.elements[0].left_lines[r1], &hdr);

    // Row 3: J-curve armhole (+20 stitches, +40 rows) -> [Kurve] must be first in child_order!
    let r2 = append_line(&mut doc, 0, LineSide::Left).unwrap();
    let j_steps = generate_curve_steps(&CurveGenParams {
        curve_form: CurveForm::JCurve,
        total_dx: 20,
        total_dy: 40,
        step_x: 2,
        narrowing_width: 4,
        ..Default::default()
    });
    apply_curve_to_line(
        &mut doc.elements[0].left_lines[r2],
        &hdr,
        CurveForm::JCurve,
        j_steps,
    );
    auto_detect_line_function_for_element(
        &mut doc.elements[0].left_lines[r2],
        false,
        true,
        ElementType::BasicShape,
    );
    assert_eq!(doc.elements[0].left_lines[r2].function, LineFunction::Narrowing);
    assert!(matches!(
        doc.elements[0].left_lines[r2].child_order.first(),
        Some(KanteChildSlot::Curve)
    ));

    // Unclosed mirrored shape MUST trigger validation warning EVEN AFTER sync_mirrored_right_lines!
    sync_mirrored_right_lines(&mut doc, 0);
    let warn_report = validate_document(&doc);
    assert!(
        warn_report
            .warnings()
            .any(|i| i.message.contains("kapanmıyor")),
        "Expected closure warning on unclosed mirrored shape even with right_lines populated"
    );

    // Smart closing line: appends closing row (+70 stitches), then adjusts it if another line changes
    let r3 = update_or_append_closing_line(&mut doc, 0, LineSide::Left).unwrap();
    assert_eq!(r3, 3);
    assert_eq!(doc.elements[0].left_lines[r3].stitches, 70);
    // Modify row 2 stitches and call update_or_append_closing_line again -> adjusts row 4 in-place!
    doc.elements[0].left_lines[r1].stitches = -10;
    recalc_line_from_stitches_and_rows(&mut doc.elements[0].left_lines[r1], &hdr);
    let r3_adj = update_or_append_closing_line(&mut doc, 0, LineSide::Left).unwrap();
    assert_eq!(r3_adj, 3);
    assert_eq!(doc.elements[0].left_lines.len(), 4);
    assert_eq!(doc.elements[0].left_lines[3].stitches, 80);

    // Secondary Neckline element anchored at EndLine (Bitiş çizgisi) keeps dist_from_top == 0 when lines are added!
    let neck_idx = add_element(&mut doc, ElementType::Neckline, None);
    assert_eq!(doc.elements[neck_idx].y_ref_line, YReferenceLine::EndLine);
    assert_eq!(doc.elements[neck_idx].offset_y_rows, 180.0);
    assert_eq!(element_distance_from_top(&doc, neck_idx), (0.0, 0.0));

    let n0 = append_line(&mut doc, neck_idx, LineSide::Left).unwrap();
    doc.elements[neck_idx].left_lines[n0].stitches = -20;
    doc.elements[neck_idx].left_lines[n0].rows = 30;
    recalc_line_from_stitches_and_rows(&mut doc.elements[neck_idx].left_lines[n0], &hdr);
    // Simulate re-anchoring after height edit & check EndLine on insert/delete
    stoll_kalip_editoru::math::sync_endline_element_y(&mut doc, neck_idx, 0.0);
    assert_eq!(doc.elements[neck_idx].offset_y_rows, 150.0);
    assert_eq!(element_distance_from_top(&doc, neck_idx).0, 0.0);

    // Cutout auto-detection: -20 on left side of Neckline is Narrowing (Reglan), NOT Widening!
    auto_detect_line_function_for_element(
        &mut doc.elements[neck_idx].left_lines[n0],
        true,
        true,
        ElementType::Neckline,
    );
    assert_eq!(
        doc.elements[neck_idx].left_lines[n0].function,
        LineFunction::Narrowing
    );
    let n1 = update_or_append_closing_line(&mut doc, neck_idx, LineSide::Left).unwrap();
    assert_eq!(n1, 1);
    sync_mirrored_right_lines(&mut doc, neck_idx);

    // Save to disk with empty header.name -> populates Name from file stem & passes validation cleanly
    let tmp_shp = std::env::temp_dir().join("yeni_kalip_e2e_test.shp");
    save_file(&doc, &tmp_shp).unwrap();
    let reloaded = load_file(&tmp_shp).unwrap();
    let _ = std::fs::remove_file(&tmp_shp);
    assert_eq!(reloaded.header.name, "yeni_kalip_e2e_test");
    let final_report = validate_document(&reloaded);
    assert!(
        final_report.issues.is_empty(),
        "Expected 0 issues on valid brand-new saved .shp, got: {:?}",
        final_report.issues
    );

    // 2. CurveForm::Step preserves step_x_mag > 1 on resize and clears empty [Kurve] on (0,0)
    let mut step_line = LineSegment {
        stitches: 20,
        rows: 40,
        ..Default::default()
    };
    let step_curve = generate_curve_steps(&CurveGenParams {
        curve_form: CurveForm::Step,
        total_dx: 20,
        total_dy: 40,
        step_x: 2,
        ..Default::default()
    });
    assert_eq!(step_curve[0].step_width, 0); // CalcFormula_LineOben leading vertical step
    apply_curve_to_line(&mut step_line, &hdr, CurveForm::Step, step_curve);
    step_line.stitches = 24;
    step_line.rows = 48;
    recalc_line_from_stitches_and_rows(&mut step_line, &hdr);
    let first_nonzero_sx = step_line
        .curve
        .as_ref()
        .unwrap()
        .steps
        .iter()
        .find(|s| s.step_width != 0)
        .map(|s| s.step_width.abs())
        .unwrap();
    assert_eq!(first_nonzero_sx, 2);
    step_line.stitches = 0;
    step_line.rows = 0;
    recalc_line_from_stitches_and_rows(&mut step_line, &hdr);
    assert!(step_line.curve.is_none());

    // 3. validate_document catches sign-inverted curve & y_off==0 overflow
    let mut bad_doc = doc.clone();
    bad_doc.elements[0].left_lines[r2].stitches = -20; // opposite sign of +20 curve sum!
    bad_doc.elements[neck_idx].offset_y_rows = 0.0;
    bad_doc.elements[neck_idx].left_lines[n0].rows = 250; // 0 + 250 > 180!
    let bad_rep = validate_document(&bad_doc);
    assert!(bad_rep.errors().any(|e| e.message.contains("Kavis basamak toplamı")));
    assert!(bad_rep.errors().any(|e| e.message.contains("0x3557")));

    // 4. Clearing Kommentar omits it from serialized Form text instead of leaving blank `Kommentar = `
    bad_doc.header.raw.push_raw("Kommentar".to_string(), "Eski yorum".to_string());
    bad_doc.header.comment.clear();
    let ser = serialize_form_text(&bad_doc);
    assert!(!ser.contains("Kommentar ="));

    // 5. Odd AbstandHaelften = 1 preserves 0.5-stitch mm offset per side
    let mut gap_doc = FormDocument::new_default_template();
    gap_doc.elements[0].distance_halves = 1;
    let _ = append_line(&mut gap_doc, 0, LineSide::Left);
    gap_doc.elements[0].left_lines[0].stitches = -10;
    let g = evaluate_document_geometry(&gap_doc);
    assert!(g.elements[0].left_segments[0].start_mm.x < -1.0);
}

#[test]
fn test_5_fixes_axis_geometry_row1_closing_none_and_settings_bundle() {
    use stoll_kalip_editoru::math::auto_detect_line_function_in_context;
    use stoll_kalip_editoru::model::NarrowingProps;

    // 1. SUW26-168_ARKA-38.shp Element 2 geometry (-126 -> -76 -> -126 left, +126 -> +76 -> +126 right) + lossless roundtrip
    let suw_path = r"D:\DESEN\SU-TEKSTIL\2027 YAZLIK KATALOG\İMALAT\SUW26-168\SUW26-168_ARKA-38.shp";
    if Path::new(suw_path).exists() {
        assert_lossless_roundtrip_file(suw_path);
        let suw_doc = load_file(suw_path).unwrap();
        let geom = evaluate_document_geometry(&suw_doc);
        let el2 = &geom.elements[1];
        assert_eq!(el2.element_index, 1);
        assert!(!el2.mirrored);
        assert_eq!(el2.left_segments.len(), 4);
        assert_eq!(el2.right_segments.len(), 4);

        // Left side starts at base(0) - offset_x(126) = -126, moves +50 to -76, returns -50 to -126
        assert_eq!(el2.left_segments[0].start_st.0, -126);
        assert_eq!(el2.left_segments[1].end_st.0, -76);
        assert_eq!(el2.left_segments[3].end_st.0, -126);

        // Right side starts at base(0) + offset_x(126) = +126, moves -50 to +76, returns +50 to +126
        assert_eq!(el2.right_segments[0].start_st.0, 126);
        assert_eq!(el2.right_segments[1].end_st.0, 76);
        assert_eq!(el2.right_segments[3].end_st.0, 126);
    }

    // Also test synthetic Orta eksen + Ana kesimin orta ekseni on both Element 1 & secondary Element 2
    let mut axis_doc = FormDocument::new_default_template();
    axis_doc.elements[0].offset_x_stitches = 10.0;
    axis_doc.elements[0].offset_x_mm = stitches_to_mm(10, &axis_doc.header);
    let _ = append_line(&mut axis_doc, 0, LineSide::Left);
    // 2. Row 1 (Temel) defaults to -100 on Left side
    assert_eq!(axis_doc.elements[0].left_lines[0].function, LineFunction::BaseLine);
    assert_eq!(axis_doc.elements[0].left_lines[0].stitches, -100);
    sync_mirrored_right_lines(&mut axis_doc, 0);
    assert_eq!(axis_doc.elements[0].right_lines[0].stitches, 100);

    let axis_geom = evaluate_document_geometry(&axis_doc);
    assert_eq!(axis_geom.elements[0].left_segments[0].start_st.0, -10);
    assert_eq!(axis_geom.elements[0].left_segments[0].end_st.0, -110);
    assert_eq!(axis_geom.elements[0].right_segments[0].start_st.0, 10);
    assert_eq!(axis_geom.elements[0].right_segments[0].end_st.0, 110);

    let sec = add_element(&mut axis_doc, ElementType::Gore, Some("Tiktak".into()));
    axis_doc.elements[sec].mirrored = false;
    axis_doc.elements[sec].offset_x_stitches = 126.0;
    axis_doc.elements[sec].offset_x_stitches_base = 20.0;
    let l0 = append_line(&mut axis_doc, sec, LineSide::Left).unwrap();
    axis_doc.elements[sec].left_lines[l0].stitches = 50;
    axis_doc.elements[sec].left_lines[l0].rows = 24;
    let r0 = append_line(&mut axis_doc, sec, LineSide::Right).unwrap();
    axis_doc.elements[sec].right_lines[r0].stitches = -50;
    axis_doc.elements[sec].right_lines[r0].rows = 24;
    let sec_geom = evaluate_document_geometry(&axis_doc);
    // Left starts at 20 - 126 = -106; Right starts at 20 + 126 = +146
    assert_eq!(sec_geom.elements[sec].left_segments[0].start_st.0, -106);
    assert_eq!(sec_geom.elements[sec].left_segments[0].end_st.0, -56);
    assert_eq!(sec_geom.elements[sec].right_segments[0].start_st.0, 146);
    assert_eq!(sec_geom.elements[sec].right_segments[0].end_st.0, 96);

    // 3. Closing rows MUST have LineFunction::None and user_set_function == false
    let mut close_doc = FormDocument::new_default_template();
    let _ = append_line(&mut close_doc, 0, LineSide::Left);
    assert_eq!(close_doc.elements[0].left_lines[0].stitches, -100);
    let side_row = append_line(&mut close_doc, 0, LineSide::Left).unwrap();
    close_doc.elements[0].left_lines[side_row].rows = 120;
    close_doc.elements[0].left_lines[side_row].stitches = 0;
    recalc_line_from_stitches_and_rows(&mut close_doc.elements[0].left_lines[side_row], &close_doc.header);

    let close_idx = update_or_append_closing_line(&mut close_doc, 0, LineSide::Left).unwrap();
    assert_eq!(close_idx, 2);
    assert_eq!(close_doc.elements[0].left_lines[close_idx].stitches, 100);
    assert_eq!(close_doc.elements[0].left_lines[close_idx].rows, 0);
    assert_eq!(close_doc.elements[0].left_lines[close_idx].function, LineFunction::None);
    assert!(!close_doc.elements[0].left_lines[close_idx].user_set_function);

    // Editing closing row via auto_detect must keep LineFunction::None
    close_doc.elements[0].left_lines[close_idx].stitches = 75;
    auto_detect_line_function_for_element(
        &mut close_doc.elements[0].left_lines[close_idx],
        false,
        true,
        ElementType::BasicShape,
    );
    assert_eq!(close_doc.elements[0].left_lines[close_idx].function, LineFunction::None);

    let mut plain_closing = LineSegment {
        stitches: 80,
        rows: 0,
        last_line: 0,
        ..Default::default()
    };
    auto_detect_line_function_in_context(
        &mut plain_closing,
        false,
        true,
        true,
        ElementType::BasicShape,
    );
    assert_eq!(plain_closing.function, LineFunction::None);

    // 4. UserSettings + custom template save/delete + export/import bundle in temp directory
    let tmp_root = std::env::temp_dir().join(format!("kalipeditor_settings_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_root);
    std::fs::create_dir_all(&tmp_root).unwrap();

    let src_dir = tmp_root.join("src");
    let dst_dir = tmp_root.join("dst");
    std::fs::create_dir_all(&src_dir).unwrap();
    std::fs::create_dir_all(&dst_dir).unwrap();

    let settings = UserSettings {
        default_density_x_per_cm: 3.25,
        default_density_y_per_cm: 4.5,
        default_template_is_user: true,
        default_template_index: 0,
        auto_apply_default_template: true,
        snap_even_rows: true,
        default_even_courses: true,
        splitter_width: Some(540.0),
        grid_row_height: Some(26.0),
        curve_row_height: Some(28.0),
        bold_grid_values: true,
        elements_panel_height: Some(210.0),
        show_dimensions: false,
        show_detail_columns: true,
        sign_mode_knitting: true,
        custom_stoll_defaultform_path: Some(Path::new(r"D:\Stoll\M1plus\8.0.010\ConfigData\defaultform.shp").to_path_buf()),
        cached_stoll_data_root: Some(Path::new(r"D:\Stoll\M1plus\8.0.010").to_path_buf()),
        cached_m1_bin_dir: Some(Path::new(r"C:\Program Files (x86)\Stoll\M1plus\8.0.010\bin").to_path_buf()),
        window_x: Some(-1800),
        window_y: Some(120),
        window_w: Some(1400),
        window_h: Some(900),
        window_maximized: true,
        always_on_top: true,
        ignored_update_version: Some("v1.0.1".to_string()),
        telemetry_client_id: None,
        last_telemetry_date: None,
        telemetry_opt_out_version: None,
        m1_prompt_last_date: None,
        m1_prompt_skip_version: None,
        ui_theme: stoll_kalip_editoru::catalog::UiTheme::Modern,
        language: stoll_kalip_editoru::i18n::LangPreference::En,
        default_doubling_multiple: 2,
        default_doubling_spread: false,
        default_doubling_seq: true,
    };
    let ini_path = src_dir.join("settings.ini");
    settings.save_to_path(&ini_path).unwrap();
    let loaded_settings = UserSettings::load_from_path(&ini_path);
    assert_eq!(loaded_settings, settings);

    // Window geometry work-area clamping & off-screen rejection (secondary monitor with negative X)
    let secondary_work = MonitorWorkRect {
        left: -1920,
        top: 0,
        right: 0,
        bottom: 1040,
    };
    assert_eq!(
        clamp_rect_to_work_area(-1800, 120, 1400, 900, secondary_work),
        Some((-1800, 120, 1400, 900))
    );
    // Oversized / partially shifted window clamps cleanly within secondary monitor work area
    assert_eq!(
        clamp_rect_to_work_area(-1000, 500, 1600, 800, secondary_work),
        Some((-1600, 240, 1600, 800))
    );
    // Completely disconnected monitor rect returns None
    assert_eq!(
        clamp_rect_to_work_area(3000, 100, 1360, 860, secondary_work),
        None
    );
    // Relocating a maximized window moved to a secondary monitor preserves size and centers in work area
    assert_eq!(
        relocate_rect_into_work_area(1360, 860, secondary_work),
        (-1640, 90, 1360, 860)
    );

    let mut cat = StollCatalog::load_from_root(None, ShapeCutType::Standard);
    cat.user_presets.clear(); // Isolate from host %APPDATA%\kalipeditor\defaultform_user.shp
    let mut sample_tpl = LineSegment::default();
    sample_tpl.narrowing = Some(NarrowingProps {
        stitch_count: 2,
        ..Default::default()
    });
    sample_tpl.ml_np_front = 115;
    let user_shp = src_dir.join("defaultform_user.shp");
    let idx0 = cat
        .save_line_as_user_preset_to(&user_shp, "Benim Ozel Sablon", &sample_tpl)
        .unwrap();
    assert_eq!(idx0, 0);
    assert_eq!(cat.user_presets.len(), 1);
    assert!(cat.user_presets[0].display_name.contains("Benim Ozel Sablon"));
    assert_eq!(cat.user_presets[0].template_line.ml_np_front, 115);

    let bundle_path = tmp_root.join("yedek.kalipcfg");
    export_settings_bundle_with_template_path(&settings, &user_shp, &bundle_path).unwrap();
    let (imported_settings, templates_imported) =
        import_settings_bundle_to_dir(&bundle_path, &dst_dir).unwrap();
    assert!(templates_imported);
    assert_eq!(imported_settings, settings);

    let mut cat2 = StollCatalog::load_from_root(None, ShapeCutType::Standard);
    cat2.reload_user_presets_from(&dst_dir.join("defaultform_user.shp"));
    assert_eq!(cat2.user_presets.len(), 1);
    assert_eq!(cat2.user_presets[0].template_line.ml_np_front, 115);

    cat2.delete_user_preset_from(&dst_dir.join("defaultform_user.shp"), 0)
        .unwrap();
    assert!(cat2.user_presets.is_empty());

    let _ = std::fs::remove_dir_all(&tmp_root);
}

#[cfg(target_os = "windows")]
fn assert_windows_stg_open_storage_ok(path: &Path) {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "ole32")]
    extern "system" {
        fn StgOpenStorage(
            pwcs_name: *const u16,
            pstg_priority: *mut c_void,
            grf_mode: u32,
            snb_exclude: *mut c_void,
            reserved: u32,
            ppstg_open: *mut *mut c_void,
        ) -> i32;
    }

    const STGM_READ_SHARE_DENY_WRITE: u32 = 0x0000_0020;
    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut stg: *mut c_void = std::ptr::null_mut();
    let hr = unsafe {
        StgOpenStorage(
            wide.as_ptr(),
            std::ptr::null_mut(),
            STGM_READ_SHARE_DENY_WRITE,
            std::ptr::null_mut(),
            0,
            &mut stg,
        )
    };
    assert_eq!(
        hr,
        0,
        "Windows StgOpenStorage failed on {} with HRESULT {:#010x}",
        path.display(),
        hr as u32
    );
    if !stg.is_null() {
        unsafe {
            let vtbl = *(stg as *const *const *const c_void);
            let release: extern "system" fn(*mut c_void) -> u32 =
                std::mem::transmute(*vtbl.add(2));
            release(stg);
        }
    }
}

fn assert_ole2_v3_valid(bytes: &[u8], expect_summary: bool, label: &str) {
    assert!(bytes.len() >= 512, "{label}: CFB smaller than 512B");
    assert_eq!(
        &bytes[0..8],
        &[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1],
        "{label}: bad OLE2 signature"
    );
    let major_ver = u16::from_le_bytes([bytes[26], bytes[27]]);
    let sector_shift = u16::from_le_bytes([bytes[30], bytes[31]]);
    let num_dir_sectors = u32::from_le_bytes([bytes[40], bytes[41], bytes[42], bytes[43]]);
    assert_eq!(major_ver, 3, "{label}: must be CFB v3");
    assert_eq!(sector_shift, 9, "{label}: must use 512-byte sectors");
    assert_eq!(
        num_dir_sectors, 0,
        "{label}: MS-CFB v3 requires num_dir_sectors == 0"
    );

    let mut comp = cfb::CompoundFile::open(std::io::Cursor::new(bytes)).unwrap();
    assert!(comp.exists("/Form"), "{label}: missing /Form");
    assert!(comp.exists("/MusterBitmap"), "{label}: missing /MusterBitmap");
    if expect_summary {
        assert!(
            comp.exists("/\x05SummaryInformation"),
            "{label}: missing /\\x05SummaryInformation"
        );
    }
    let mut bmp_bytes = Vec::new();
    std::io::Read::read_to_end(&mut comp.open_stream("/MusterBitmap").unwrap(), &mut bmp_bytes)
        .unwrap();
    assert!(
        decode_muster_bitmap(&bmp_bytes).is_some(),
        "{label}: MusterBitmap failed to decode"
    );
}

#[test]
fn test_ole2_v3_stoll_compatibility() {
    let tmp_dir = std::env::temp_dir().join(format!("kalipeditor_ole2_v3_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).unwrap();

    // 1. Small newly-created document (Form < 4096B -> uses MiniStream/MiniFAT, no SummaryInfo)
    let sample_doc = make_sample_rect_doc();
    let sample_bytes = save_to_bytes(&sample_doc).unwrap();
    assert_ole2_v3_valid(&sample_bytes, false, "sample_rect");
    let sample_path = tmp_dir.join("sample_rect.shp");
    save_file(&sample_doc, &sample_path).unwrap();
    #[cfg(target_os = "windows")]
    assert_windows_stg_open_storage_ok(&sample_path);
    let sample_reloaded = load_file(&sample_path).unwrap();
    assert_eq!(
        serialize_form_text(&sample_doc),
        serialize_form_text(&sample_reloaded)
    );

    // 2. Default blank template
    let blank_doc = FormDocument::new_default_template();
    let blank_path = tmp_dir.join("blank.shp");
    save_file(&blank_doc, &blank_path).unwrap();
    assert_ole2_v3_valid(&std::fs::read(&blank_path).unwrap(), false, "blank_template");
    #[cfg(target_os = "windows")]
    assert_windows_stg_open_storage_ok(&blank_path);

    // 3. Real Stoll corpus file (including user-reported SUW26-168_ARKA-40-orjinal.shp if present)
    for real_path in [
        r"C:\Users\gokha\Desktop\TEST\SUW26-168_ARKA-40-orjinal.shp",
        r"D:\Stoll\M1plus\8.0.010\ConfigData\defaultform.shp",
    ] {
        if Path::new(real_path).exists() {
            let doc = load_file(real_path).unwrap();
            let has_summary = doc.ole.summary_info.is_some();
            let out_bytes = save_to_bytes(&doc).unwrap();
            assert_ole2_v3_valid(&out_bytes, has_summary, real_path);
            let out_path = tmp_dir.join(
                Path::new(real_path)
                    .file_name()
                    .unwrap_or_default(),
            );
            save_file(&doc, &out_path).unwrap();
            #[cfg(target_os = "windows")]
            assert_windows_stg_open_storage_ok(&out_path);
            let reloaded = load_file(&out_path).unwrap();
            assert_eq!(
                serialize_form_text(&doc),
                serialize_form_text(&reloaded),
                "Form roundtrip mismatch after OLE2 save/load for {real_path}"
            );
        }
    }

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn test_audit_bug_fixes_elemanlar_math_and_ops() {
    // BUG-01 & BUG-02: element_distance_from_top & offset_y_mm preservation in Stitches vs Mm mode
    let mut doc = make_sample_rect_doc(); // InputFormat::Stitches, H_base = 180 rows, density_y = 200 -> 0.5 mm/row
    let neck_idx = add_element(&mut doc, ElementType::Neckline, None);
    assert_eq!(doc.elements[neck_idx].offset_y_mm, 0.0); // BUG-02: stays 0.0 in Stitches mode
    let _ = append_line(&mut doc, neck_idx, LineSide::Left);
    doc.elements[neck_idx].left_lines[0].rows = 30;
    doc.elements[neck_idx].left_lines[0].stitches = -20;
    // Simulate real Stoll .shp: offset_y_rows = 120, offset_y_mm = 0.0
    doc.elements[neck_idx].offset_y_rows = 120.0;
    doc.elements[neck_idx].offset_y_mm = 0.0;
    let (d_rows, d_mm) = element_distance_from_top(&doc, neck_idx);
    assert_eq!(d_rows, 30.0); // 180 - (120 + 30)
    assert_eq!(d_mm, stoll_kalip_editoru::math::round2(rows_to_mm(30, &doc.header)));

    assert!(set_element_distance_from_top(&mut doc, neck_idx, 10.0, false).is_ok());
    assert_eq!(doc.elements[neck_idx].offset_y_rows, 140.0);
    assert_eq!(doc.elements[neck_idx].offset_y_mm, 0.0); // BUG-02: untouched in Stitches mode

    assert!(stoll_kalip_editoru::math::set_element_distance_from_bottom(&mut doc, neck_idx, 130.0, false).is_ok());
    assert_eq!(doc.elements[neck_idx].offset_y_rows, 130.0);
    assert_eq!(doc.elements[neck_idx].offset_y_mm, 0.0);

    // BUG-01 in Mm mode: uses explicit height_mm sum
    let mut mm_doc = make_sample_rect_doc();
    mm_doc.header.input_format = InputFormat::Mm;
    mm_doc.elements[0].left_lines[1].height_mm = 100.0; // explicit mm differs from rows_to_mm(180)=90
    let mm_neck = add_element(&mut mm_doc, ElementType::Neckline, None);
    let _ = append_line(&mut mm_doc, mm_neck, LineSide::Left);
    mm_doc.elements[mm_neck].left_lines[0].rows = 20;
    mm_doc.elements[mm_neck].left_lines[0].height_mm = 12.5;
    assert!(set_element_distance_from_top(&mut mm_doc, mm_neck, 7.5, true).is_ok());
    assert!((mm_doc.elements[mm_neck].offset_y_mm - 80.0).abs() < 1e-6); // 100 - 12.5 - 7.5
    let (_, mm_top) = element_distance_from_top(&mm_doc, mm_neck);
    assert!((mm_top - 7.5).abs() < 1e-6);

    // BUG-03: is_base_line_row & apply_directives_to_lines on secondary element Row 0
    assert!(doc.elements[0].is_base_line_row(LineSide::Left, 0));
    assert!(!doc.elements[0].is_base_line_row(LineSide::Left, 1));
    assert!(!doc.elements[neck_idx].is_base_line_row(LineSide::Left, 0));
    doc.elements[neck_idx].left_lines[0].function = LineFunction::Narrowing;
    doc.elements[neck_idx].left_lines[0].curve = Some(CurveData {
        function: 1,
        steps: stoll_kalip_editoru::math::generate_curve_steps(&CurveGenParams {
            curve_form: CurveForm::Line,
            total_dx: -20,
            total_dy: 30,
            step_x: -1,
            step_y: 0,
            narrowing_width: 1,
            widening_width: 0,
            fade_out_width: 0,
            ..Default::default()
        }),
        ..Default::default()
    });
    let updated_dirs = stoll_kalip_editoru::math::apply_directives_to_lines(
        &mut doc,
        neck_idx,
        LineSide::Left,
        &[],
        2,
        1,
        1,
    );
    assert_eq!(updated_dirs, 1);
    assert!(doc.elements[neck_idx].left_lines[0]
        .curve
        .as_ref()
        .unwrap()
        .steps
        .iter()
        .all(|s| s.step_width == -2 || s.step_width == 0));

    // BUG-05: delete_element refuses Element 0
    assert!(delete_element(&mut doc, 0).is_none());
    assert!(doc.elements.len() >= 2);

    // BUG-07: negative y_bottom rejected even when Element 1 height == 0; apply_guidelines keeps EndLine anchored
    let mut empty_base = FormDocument::new_default_template();
    let sec = add_element(&mut empty_base, ElementType::Hole, None);
    assert!(stoll_kalip_editoru::math::set_element_distance_from_bottom(&mut empty_base, sec, -5.0, false).is_err());

    let mut guide_doc = make_sample_rect_doc();
    guide_doc.elements[0].left_lines[1].rows = 179; // odd rows
    let g_neck = add_element(&mut guide_doc, ElementType::Neckline, None);
    let _ = append_line(&mut guide_doc, g_neck, LineSide::Left);
    guide_doc.elements[g_neck].left_lines[0].rows = 20;
    assert!(set_element_distance_from_top(&mut guide_doc, g_neck, 5.0, false).is_ok());
    guide_doc.guidelines.prefer_even_rows = true;
    guide_doc.guidelines.apply_to_all_elements = true;
    let mod_cnt = stoll_kalip_editoru::math::apply_guidelines(&mut guide_doc, 0);
    assert!(mod_cnt >= 1);
    assert_eq!(element_distance_from_top(&guide_doc, g_neck).0, 5.0);

    // BUG-08: recalc_line_from_step_edit_for_element respects cutout polarity and closing context
    let mut cutout_line = LineSegment {
        step_x: -2,
        step_y: 4,
        step_factor: 5,
        ..LineSegment::default()
    };
    stoll_kalip_editoru::math::recalc_line_from_step_edit_for_element(
        &mut cutout_line,
        &doc.header,
        true,
        true,
        false,
        true,
        ElementType::Neckline,
    );
    assert_eq!(cutout_line.stitches, -10);
    assert_eq!(cutout_line.rows, 20);
    assert_eq!(cutout_line.function, LineFunction::Narrowing);

    let mut closing_line = LineSegment {
        step_x: 20,
        step_y: 0,
        step_factor: 1,
        last_line: 1,
        ..LineSegment::default()
    };
    stoll_kalip_editoru::math::recalc_line_from_step_edit_for_element(
        &mut closing_line,
        &doc.header,
        true,
        false,
        true,
        true,
        ElementType::Neckline,
    );
    assert_eq!(closing_line.function, LineFunction::None);

    // Real corpus check if present
    let real_suw = r"C:\Users\gokha\Desktop\TEST\SUW26-168_ARKA-40-orjinal.shp";
    if Path::new(real_suw).exists() {
        let suw = load_file(real_suw).unwrap();
        if suw.elements.len() > 1 {
            let (dr, dm) = element_distance_from_top(&suw, 1);
            let expected_mm = stoll_kalip_editoru::math::round2(rows_to_mm(dr.round() as i32, &suw.header));
            assert!((dm - expected_mm).abs() < 1e-6);
            assert!(!suw.elements[1].is_base_line_row(LineSide::Left, 0));
        }
    }
}

#[test]
fn test_sweep_serializer_emits_newly_added_optional_fields() {
    use stoll_kalip_editoru::io::parser::parse_form_text;
    let raw_form = concat!(
        "[Form] = 0\r\n",
        "Name = PartialLoaded\r\n",
        "TagId = {11111111-1111-1111-1111-111111111111}\r\n",
        "Version = M1 SHX-Version 0.36\r\n",
        "SchnittArt = -1\r\n",
        "ErstellDatum = 1700000000\r\n",
        "EingabeFormat = Raster\r\n",
        "EingabeDisplayFormat = mm\r\n",
        "MaschenDichteAuf = 100.00\r\n",
        "MaschenDichteX = 30.00\r\n",
        "MaschenDichteY = 30.00\r\n",
        "LastFreeLinienTagId = 0\r\n",
        "[Element] = 1\r\n",
        "Name = Grundform\r\n",
        "ArtTagId = 1\r\n",
        "Gespiegelt = 1\r\n",
        "AnfangsBreite = 500.00\r\n",
        "[LinienLinks]\r\n",
        "[Kante] = 1\r\n",
        "TagID = 1\r\n",
        "Breite = -100.00\r\n",
        "Höhe = 100.00\r\n",
        "NadelZahl = -30\r\n",
        "Reihen = 30\r\n",
        "Funktion = 1\r\n",
        "StufungX = -1\r\n",
        "StufungY = 1\r\n",
        "StufungFaktor = 30\r\n",
        "RestX = 0\r\n",
        "RestY = 0\r\n",
        "[Ausblenden]\r\n",
        "ModulFarbeVerwenden = ja\r\n",
        "[Mindern]\r\n",
        "ModulFarbeVerwenden = ja\r\n",
        "[ModuleArt] = 0\r\n",
        "ID = {D52E8466-70AD-11D3-BE0D-00A0C9ECEF97}\r\n",
        "Breite = 6\r\n",
        "[Punkt] = 0\r\n",
        "PunktTagId = 1\r\n",
        "PunktArtTagId = 0\r\n",
        "[Kurve]\r\n",
        "Funktion = 3\r\n",
        "[KurvenLinie] = 1\r\n",
        "TagID = 1\r\n",
        "StufungBreite = -30\r\n",
        "StufungHoehe = 30\r\n",
        "Faktor = 1\r\n",
    );

    let mut doc = parse_form_text(raw_form, stoll_kalip_editoru::model::OlePreservedStreams::default()).unwrap();
    let next_lid = doc.next_line_tag_id();
    assert_eq!(next_lid, 2);
    let next_pid = doc.next_point_tag_id();
    assert_eq!(next_pid, 2);

    let line = &mut doc.elements[0].left_lines[0];
    line.with_bind_off = Some(1);
    line.gore_knitting = Some(1);
    line.gore_rows_additional = Some(4);
    line.gore_rows_in_gore = Some(6);
    line.gore_align_rows = Some(2);
    line.start_ref_element = Some(1);
    line.is_hand_knitting_suppress_first_y = Some(1);
    line.gks_line_state = Some(3);
    line.fill_color = Some(255);

    let fo = line.fade_out.as_mut().unwrap();
    fo.no_auto_fade_out = true;
    fo.offset_x = 5;

    let nar = line.narrowing.as_mut().unwrap();
    nar.stitch_count = 12;
    nar.modules[0].bind_off_limit = 8;
    nar.modules[0].narrowing_position = 2;

    line.points[0].mark_ke_alignment = Some(2);
    line.points[0].number_of_marks = Some(3);
    line.curve.as_mut().unwrap().steps[0].suppress_first_y = Some(1);

    let out_text = serialize_form_text(&doc);
    let reparsed = parse_form_text(&out_text, stoll_kalip_editoru::model::OlePreservedStreams::default()).unwrap();

    assert_eq!(reparsed.header.last_line_tag_id, Some(2));
    assert_eq!(reparsed.header.last_point_tag_id, Some(2));
    let rl = &reparsed.elements[0].left_lines[0];
    assert_eq!(rl.with_bind_off, Some(1));
    assert_eq!(rl.gore_knitting, Some(1));
    assert_eq!(rl.gore_rows_additional, Some(4));
    assert_eq!(rl.gore_rows_in_gore, Some(6));
    assert_eq!(rl.gore_align_rows, Some(2));
    assert_eq!(rl.start_ref_element, Some(1));
    assert_eq!(rl.is_hand_knitting_suppress_first_y, Some(1));
    assert_eq!(rl.gks_line_state, Some(3));
    assert_eq!(rl.fill_color, Some(255));
    assert!(rl.fade_out.as_ref().unwrap().no_auto_fade_out);
    assert_eq!(rl.fade_out.as_ref().unwrap().offset_x, 5);
    assert_eq!(rl.narrowing.as_ref().unwrap().stitch_count, 12);
    assert_eq!(rl.narrowing.as_ref().unwrap().modules[0].bind_off_limit, 8);
    assert_eq!(rl.narrowing.as_ref().unwrap().modules[0].narrowing_position, 2);
    assert_eq!(rl.points[0].mark_ke_alignment, Some(2));
    assert_eq!(rl.points[0].number_of_marks, Some(3));
    assert_eq!(rl.curve.as_ref().unwrap().steps[0].suppress_first_y, Some(1));
}

#[test]
fn test_sweep_point_tag_ids_paste_baseline_and_undo_arc_ole() {
    use std::collections::HashSet;
    use std::sync::Arc;
    use stoll_kalip_editoru::math::paste_insert_line;
    use stoll_kalip_editoru::model::PointOffset;

    let mut doc = make_sample_rect_doc();
    let p1 = doc.next_point_tag_id();
    assert_eq!(p1, 1);
    doc.elements[0].left_points.push(PointEntry {
        index: 1,
        punkt_tag_id: p1,
        offsets: vec![PointOffset {
            index: 0,
            x: -20,
            y: 40,
            ..Default::default()
        }],
        ..Default::default()
    });
    sync_mirrored_right_lines(&mut doc, 0);
    let copied = copy_markers(&doc, 0, LineSide::Left, &[0]);
    assert_eq!(paste_insert_markers(&mut doc, 0, LineSide::Left, 0, &copied), 1);
    assert_eq!(paste_replace_markers(&mut doc, 0, LineSide::Left, 1, &copied), 1);

    let mut seen_tags = HashSet::new();
    for pt in doc.elements[0]
        .left_points
        .iter()
        .chain(doc.elements[0].right_points.iter())
    {
        assert!(pt.punkt_tag_id > 0);
        assert!(seen_tags.insert(pt.punkt_tag_id), "duplicate PunktTagId {}", pt.punkt_tag_id);
    }
    assert_eq!(
        doc.header.last_point_tag_id,
        seen_tags.iter().copied().max()
    );

    // BaseLine protection in paste_line / paste_insert_line
    let base_src = copy_line(&doc, 0, LineSide::Left, 0).unwrap();
    let straight_src = copy_line(&doc, 0, LineSide::Left, 1).unwrap();
    assert!(!paste_line(&mut doc, 0, LineSide::Left, 0, &straight_src));
    let before_tag = doc.header.last_line_tag_id.unwrap();
    let ins_pos = paste_insert_line(&mut doc, 0, LineSide::Left, 1, &base_src).unwrap();
    assert_eq!(ins_pos, 1);
    assert_eq!(doc.elements[0].left_lines[1].function, LineFunction::None);
    assert_eq!(doc.header.last_line_tag_id.unwrap(), before_tag + 1);

    // UndoStack shares Arc<OlePreservedStreams> without cloning binary buffers
    let mut undo = UndoStack::new(10);
    let ole_ptr = Arc::as_ptr(&doc.ole);
    undo.push("Test", &doc);
    doc.header.name = "Changed".to_string();
    assert!(undo.undo(&mut doc));
    assert_eq!(Arc::as_ptr(&doc.ole), ole_ptr);
}

#[test]
fn test_sweep_dxf_csv_validation_settings_and_updater() {
    // 1. DXF zero-length first segment + out-of-order LINE chaining + NaN filtering
    let dxf_zero_start = "0\nSECTION\n2\nENTITIES\n0\nLWPOLYLINE\n10\n0.0\n20\n0.0\n10\n0.0\n20\n0.0\n10\n-150.0\n20\n0.0\n10\n-150.0\n20\n300.0\n0\nENDSEC\n0\nEOF\n";
    let d_doc = parse_dxf_contour(dxf_zero_start, "ZeroStart").unwrap();
    assert_eq!(d_doc.elements[0].left_lines[0].function, LineFunction::BaseLine);

    let dxf_lines = "0\nSECTION\n2\nENTITIES\n\
        0\nLINE\n10\n-100.0\n20\n200.0\n11\n-100.0\n21\n0.0\n\
        0\nLINE\n10\n0.0\n20\n0.0\n11\n-100.0\n21\n0.0\n\
        0\nLINE\n10\n-100.0\n20\n200.0\n11\n0.0\n21\n200.0\n\
        0\nENDSEC\n0\nEOF\n";
    let l_doc = parse_dxf_contour(dxf_lines, "LineChain").unwrap();
    assert_eq!(l_doc.elements[0].left_lines.len(), 3);
    assert_eq!(l_doc.elements[0].left_lines[0].function, LineFunction::BaseLine);

    // 2. External CSV table rejects NaN/inf
    let hdr = stoll_kalip_editoru::model::FormHeader::default();
    let parsed_csv = stoll_kalip_editoru::math::parse_external_table_lines(
        "NaN;10\ninf;20\n20;-10\n",
        &hdr,
        LineSide::Left,
    );
    assert_eq!(parsed_csv.len(), 1);
    assert_eq!(parsed_csv[0].rows, 20);
    assert_eq!(parsed_csv[0].stitches, -10);

    // 3. Stoll 13656 odd start width warning
    let mut odd_doc = make_sample_rect_doc();
    odd_doc.elements[0].start_width = 501.0;
    let rep = validate_document(&odd_doc);
    assert!(rep.warnings().any(|w| w.message.contains("13656")));

    // 4. Updater URL scheme validation + surrogate pair decoding
    let json = r#"{
        "tag_name": "v2.0.0",
        "html_url": "file:///C:/Windows/System32/calc.exe",
        "body": "Güncelleme \uD83D\uDE80 hazır!",
        "assets": [
            { "browser_download_url": "javascript:alert(1)" },
            { "browser_download_url": "https://github.com/gokhantr/Stoll-Kalip-Editoru/releases/download/v2.0.0/Stoll_Kalip_Editoru.exe" }
        ]
    }"#;
    let info = stoll_kalip_editoru::updater::parse_github_release_json(json).unwrap();
    assert_eq!(info.html_url, stoll_kalip_editoru::updater::GITHUB_REPO_URL);
    assert!(info.download_url.starts_with("https://"));
    assert!(info.body_notes.contains("🚀"));
    assert!(!stoll_kalip_editoru::updater::is_safe_http_url("file:///C:/foo.exe"));
}

#[test]
fn test_function_window_stoll_1to1_invariants() {
    // 1. `[Abketteln]` NEVER serializes non-existent `AbkettelTyp` key, even if legacy field is Some(...)
    let mut doc = make_sample_rect_doc();
    doc.elements[0].left_lines[1].function = LineFunction::BindOff;
    doc.elements[0].left_lines[1].binding_off = Some(BindingOffProps {
        for_all_structures: 0,
        use_module_color: true,
        bind_off_type: Some(1),
        modules: vec![ModuleAssignment {
            module_art_id: 0,
            id: "{0A4C87EC-24EB-4C71-90AC-F3FB9793E0A4}".to_string(),
            ..Default::default()
        }],
        ..BindingOffProps::default()
    });
    let form_txt = stoll_kalip_editoru::io::serializer::serialize_form_text(&doc);
    assert!(
        !form_txt.contains("AbkettelTyp"),
        "Stoll .shp must never emit non-existent AbkettelTyp key"
    );

    // 2. `MinderPosition` (1, 4, 2) and `FairIsleStatus` (1=Altta, 2=Üstte) round-trip cleanly
    doc.elements[0].left_lines[1].narrowing = Some(NarrowingProps {
        for_all_structures: 0,
        modules: vec![ModuleAssignment {
            module_art_id: 0,
            id: "{0C0BE9E4-8338-40FC-BF91-5B50B311D21C}".to_string(),
            narrowing_position: 1,
            fair_isle_status: 2,
            ..Default::default()
        }],
        ..NarrowingProps::default()
    });
    doc.elements[0].left_lines[1].widening = Some(WideningProps {
        for_all_structures: 0,
        modules: vec![ModuleAssignment {
            module_art_id: 0,
            id: "{AAB4DE9D-30AF-4E62-8E19-301760376ADF}".to_string(),
            narrowing_position: 1,
            ..Default::default()
        }],
        ..WideningProps::default()
    });
    let bytes = save_to_bytes(&doc).unwrap();
    let rt = load_from_bytes(&bytes).unwrap();
    let rt_nar = &rt.elements[0].left_lines[1].narrowing.as_ref().unwrap().modules[0];
    assert_eq!(rt_nar.narrowing_position, 1);
    assert_eq!(rt_nar.fair_isle_status, 2);
    let rt_wid = &rt.elements[0].left_lines[1].widening.as_ref().unwrap().modules[0];
    assert_eq!(rt_wid.narrowing_position, 1);

    // 3. Stoll Catalog (guarded for CI when Stoll DB is not installed)
    let offline_cat = StollCatalog::load_from_root(None, ShapeCutType::Standard);
    assert_eq!(
        offline_cat.bind_off_type_for_guid("{A372A90F-50DD-11D4-BE63-00A0C9ECEF97}"),
        0
    );
    assert_eq!(
        offline_cat.bind_off_type_for_guid("{0A4C87EC-24EB-4C71-90AC-F3FB9793E0A4}"),
        1
    );
    let cat = StollCatalog::load_with_autodetect();
    if cat.stoll_data_root.is_some() {
        let mod_list = cat.modules_for_category_and_structure(ModuleCategory::BindOff, 0);
        let ra_list = cat.modules_for_category_and_structure(ModuleCategory::BindOffCa, 0);
        assert_eq!(mod_list.len(), 16);
        assert_eq!(ra_list.len(), 61);
        assert_eq!(mod_list[0].name, "Bind-off SJ-01");
        assert_eq!(cat.bind_off_type_for_guid(&mod_list[0].guid), 0);
        assert_eq!(cat.bind_off_type_for_guid(&ra_list[0].guid), 1);

        let fade0 = cat.modules_for_category_and_structure(ModuleCategory::FadeOut, 0);
        assert_eq!(fade0.len(), 39);
        assert!(fade0
            .iter()
            .all(|m| !m.name.eq_ignore_ascii_case("Yeni modül grubu")
                && !m.name.eq_ignore_ascii_case("Neue Modulgruppe")));
    }
}

#[test]
fn test_big_polish_formcurve_grouping_parity_and_ops() {
    // 1. Real Stoll .FormCurve & .shp reference files (CI-safe Path::exists() guard)
    let real_fc = r"C:\Users\gokha\Desktop\Yeni klasör (7)\vecformeditor-satireditoru-kayitdosyasi.FormCurve";
    if Path::new(real_fc).exists() {
        let fc = load_form_curve(real_fc).unwrap();
        assert_eq!(fc.function, 3);
        assert_eq!(fc.steps.len(), 7);
        assert_eq!(fc.steps[5].group_factor, 2);
        assert_eq!(fc.steps[5].group_tag_id, 1);
        assert_eq!(fc.steps[6].group_factor, 0);
        assert_eq!(fc.steps[6].group_tag_id, 1);
        assert!(fc.steps.iter().all(|s| s.narrowing_width == 6));
        assert_eq!(curve_steps_sum(&fc), (26, 40));

        // Round-trip .FormCurve bytes preserves grouping without flattening
        let fc_bytes = save_form_curve_to_bytes(&fc).unwrap();
        assert_eq!(u16::from_le_bytes([fc_bytes[26], fc_bytes[27]]), 3);
        assert_eq!(u32::from_le_bytes([fc_bytes[40], fc_bytes[41], fc_bytes[42], fc_bytes[43]]), 0);
        let fc_rt = load_form_curve_from_bytes(&fc_bytes).unwrap();
        assert_eq!(fc_rt.steps.len(), 7);
        assert_eq!(fc_rt.steps[5].group_factor, 2);
        assert_eq!(fc_rt.steps[6].group_factor, 0);
        assert_eq!(curve_steps_sum(&fc_rt), (26, 40));

        let tmp_fc = std::env::temp_dir().join("kalipeditor_big_polish_rt.FormCurve");
        save_form_curve(&tmp_fc, &fc).unwrap();
        #[cfg(target_os = "windows")]
        assert_windows_stg_open_storage_ok(&tmp_fc);
        let _ = std::fs::remove_file(&tmp_fc);
    }

    let real_shp = r"C:\Users\gokha\Desktop\Yeni klasör (7)\test-vecformeditor.shp";
    if Path::new(real_shp).exists() {
        assert_lossless_roundtrip_file(real_shp);
        let shp_doc = load_file(real_shp).unwrap();
        let geom = evaluate_document_geometry(&shp_doc);
        // Kante 4 (index 3) has grouped [KurvenLinie] rows 6..7 -> total expanded polyline must reach (dx=26, dy=40)
        let k4_seg = &geom.elements[0].left_segments[3];
        assert_eq!(k4_seg.delta_st, (26, 40));
        assert!(k4_seg.polyline_st.len() > 14);
    }

    // 2. Grouping normalization & expansion
    let mut g_steps = vec![
        stoll_kalip_editoru::model::CurveStep {
            step_width: 2,
            step_height: 4,
            group_tag_id: 1,
            group_factor: 3,
            factor: 1,
            ..Default::default()
        },
        stoll_kalip_editoru::model::CurveStep {
            step_width: 2,
            step_height: 5,
            group_tag_id: 1,
            group_factor: 3,
            factor: 1,
            ..Default::default()
        },
    ];
    normalize_curve_groups(&mut g_steps);
    assert_eq!(g_steps[0].group_factor, 3);
    assert_eq!(g_steps[1].group_factor, 0);
    assert_eq!(expand_curve_steps(&g_steps).len(), 6);
    assert_eq!(curve_steps_sum(&CurveData { function: 3, steps: g_steps, raw: Default::default() }), (12, 27));

    // 3. MindernBreite / ZunehmenBreite / AusblendenBreite defaults (Reglan NEVER defaults to (0, 1))
    let reglan_line = LineSegment {
        function: LineFunction::Narrowing,
        stitches: 14,
        rows: 30,
        ..Default::default()
    };
    assert_eq!(extract_curve_module_widths(&reglan_line), (6, 0, 0));
    assert_eq!(resolve_curve_module_widths(&reglan_line, 4, 2, 1), (4, 0, 1));

    let widen_line = LineSegment {
        function: LineFunction::Widening,
        stitches: -10,
        rows: 30,
        ..Default::default()
    };
    assert_eq!(extract_curve_module_widths(&widen_line), (0, 1, 0));

    // 4. [Kante] default fields alignment on new LineSegment
    let fresh_line = LineSegment::default();
    assert_eq!(fresh_line.default_used, 0);
    assert_eq!(fresh_line.start_ref_element, Some(1));
    assert_eq!(fresh_line.border_filling, Some(0));
    assert_eq!(fresh_line.fill_color, Some(255));
    assert_eq!(fresh_line.border_option_inside, Some(1));
    assert_eq!(fresh_line.border_option_color, Some(255));
    let mut fresh_doc = make_sample_rect_doc();
    let ser_txt = serialize_form_text(&fresh_doc);
    assert!(ser_txt.contains("StartbezugElement = 1"));
    assert!(ser_txt.contains("BorderFilling = 0"));
    assert!(ser_txt.contains("FillColor = 255"));
    assert!(ser_txt.contains("BorderOptionInside = 1"));
    assert!(ser_txt.contains("BorderOptionColor = 255"));

    // 5. auto_sync_closing_lines keeps user function and sum_x == 0
    fresh_doc.elements[0].left_lines[2].function = LineFunction::BindOff;
    fresh_doc.elements[0].left_lines[2].user_set_function = true;
    fresh_doc.elements[0].left_lines[1].stitches = 15;
    recalc_line_from_stitches_and_rows(&mut fresh_doc.elements[0].left_lines[1], &fresh_doc.header);
    assert!(auto_sync_closing_lines(&mut fresh_doc));
    assert_eq!(closing_line_index(&fresh_doc.elements[0], LineSide::Left), Some(2));
    assert_eq!(fresh_doc.elements[0].left_lines[2].stitches, 60);
    assert_eq!(fresh_doc.elements[0].left_lines[2].function, LineFunction::BindOff);
    let sx_total: i32 = fresh_doc.elements[0].left_lines.iter().map(|l| l.stitches).sum();
    assert_eq!(sx_total, 0);

    // 6. apply_standard_widths_to_all updates lines + [KurvenLinie] widths
    let mut std_doc = make_sample_rect_doc();
    let hdr = std_doc.header.clone();
    std_doc.elements[0].left_lines[1].function = LineFunction::Narrowing;
    std_doc.elements[0].left_lines[1].stitches = 14;
    std_doc.elements[0].left_lines[1].rows = 30;
    let j_steps = generate_curve_steps(&CurveGenParams {
        curve_form: CurveForm::JCurve,
        total_dx: 14,
        total_dy: 30,
        step_x: 2,
        ..Default::default()
    });
    apply_curve_to_line(&mut std_doc.elements[0].left_lines[1], &hdr, CurveForm::JCurve, j_steps);
    let updated = apply_standard_widths_to_all(&mut std_doc, 6, 2, 4);
    assert_eq!(updated, 1);
    let k1 = &std_doc.elements[0].left_lines[1];
    assert_eq!(k1.narrowing.as_ref().unwrap().modules[0].width, 6);
    assert!(k1.curve.as_ref().unwrap().steps.iter().all(|s| s.narrowing_width == 6 && s.widening_width == 0));

    // 7. Çift May, Tek Sistem (Right Even / Left Odd), and ByWidth vs ByHeight across all forms
    for (form, rev_j) in [
        (CurveForm::Line, false),
        (CurveForm::JCurve, false),
        (CurveForm::UserCurve, true),
        (CurveForm::SCurve, false),
    ] {
        {
            for drive in [CurveStepDrive::ByWidth, CurveStepDrive::ByHeight] {
                let even_steps = generate_curve_steps(&CurveGenParams {
                    curve_form: form,
                    total_dx: 16,
                    total_dy: 40,
                    step_x: 2,
                    step_y: 4,
                    narrowing_width: 6,
                    parity_mode: CourseParityMode::EvenCourses,
                    step_drive: drive,
                    reverse_j: rev_j,
                    ..Default::default()
                });
                assert_eq!(
                    curve_steps_sum(&CurveData {
                        function: form.to_id(),
                        steps: even_steps.clone(),
                        raw: Default::default()
                    }),
                    (16, 40)
                );
                assert!(
                    even_steps.iter().all(|s| s.step_height % 2 == 0),
                    "EvenCourses step_height must be even for {form:?} {drive:?}"
                );

                let left_odd = generate_curve_steps(&CurveGenParams {
                    curve_form: form,
                    total_dx: 16,
                    total_dy: 40,
                    step_x: 2,
                    step_y: 2,
                    narrowing_width: 6,
                    parity_mode: CourseParityMode::SingleSystemLeftOdd,
                    step_drive: drive,
                    reverse_j: rev_j,
                    ..Default::default()
                });
                assert_eq!(
                    curve_steps_sum(&CurveData {
                        function: form.to_id(),
                        steps: left_odd.clone(),
                        raw: Default::default()
                    }),
                    (16, 40)
                );
                // First shaping step on Left odd starts on an odd course; all shaping cumulative rows are odd
                let mut cum_y = 0i32;
                for (dx_s, dy_s) in expand_curve_steps(&left_odd) {
                    cum_y += dy_s;
                    if dx_s != 0 {
                        assert_eq!(cum_y % 2, 1, "Left Tek Sistem shaping must land on odd course, got {cum_y}");
                    }
                }

                let right_mir = mirror_curve_steps_single_system(&left_odd, true);
                assert_eq!(
                    curve_steps_sum(&CurveData {
                        function: form.to_id(),
                        steps: right_mir.clone(),
                        raw: Default::default()
                    }),
                    (-16, 40)
                );
                let mut r_cum = 0i32;
                for (dx_s, dy_s) in expand_curve_steps(&right_mir) {
                    r_cum += dy_s;
                    if dx_s != 0 {
                        assert_eq!(r_cum % 2, 0, "Right Tek Sistem shaping must land on even course, got {r_cum}");
                    }
                }
            }
        }
    }

    // Also verify UserCurve + reverse_j explicitly in both ByWidth and ByHeight
    let rj_w = generate_curve_steps(&CurveGenParams {
        curve_form: CurveForm::UserCurve,
        total_dx: 14,
        total_dy: 30,
        step_x: 2,
        narrowing_width: 6,
        parity_mode: CourseParityMode::EvenCourses,
        step_drive: CurveStepDrive::ByWidth,
        reverse_j: true,
        ..Default::default()
    });
    assert_eq!(curve_steps_sum(&CurveData { function: 5, steps: rj_w.clone(), raw: Default::default() }), (14, 30));
    assert!(rj_w.iter().all(|s| s.step_height % 2 == 0));

    let rj_h = generate_curve_steps(&CurveGenParams {
        curve_form: CurveForm::UserCurve,
        total_dx: 14,
        total_dy: 30,
        step_y: 4,
        narrowing_width: 6,
        parity_mode: CourseParityMode::SingleSystemRightEven,
        step_drive: CurveStepDrive::ByHeight,
        reverse_j: true,
        ..Default::default()
    });
    assert_eq!(curve_steps_sum(&CurveData { function: 5, steps: rj_h.clone(), raw: Default::default() }), (14, 30));
    assert!(rj_h.iter().all(|s| s.step_height % 2 == 0));

    // Verify sync_mirrored_right_lines preserves 1-course single-system offset when single_system_curve == true
    let mut ss_doc = make_sample_rect_doc();
    let ss_hdr = ss_doc.header.clone();
    let left_ss = generate_curve_steps(&CurveGenParams {
        curve_form: CurveForm::JCurve,
        total_dx: 14,
        total_dy: 30,
        step_x: 2,
        narrowing_width: 6,
        parity_mode: CourseParityMode::SingleSystemLeftOdd,
        ..Default::default()
    });
    ss_doc.elements[0].left_lines[1].function = LineFunction::Narrowing;
    ss_doc.elements[0].left_lines[1].single_system_curve = true;
    apply_curve_to_line(&mut ss_doc.elements[0].left_lines[1], &ss_hdr, CurveForm::JCurve, left_ss);
    sync_mirrored_right_lines(&mut ss_doc, 0);
    let r_curve = ss_doc.elements[0].right_lines[1].curve.as_ref().unwrap();
    assert_eq!(curve_steps_sum(r_curve), (-14, 30));
    let mut rc = 0i32;
    for (dx_s, dy_s) in expand_curve_steps(&r_curve.steps) {
        rc += dy_s;
        if dx_s != 0 {
            assert_eq!(rc % 2, 0);
        }
    }
}

#[test]
fn test_min_may_strict_step_x_and_cift_may_detection() {
    // 1. Feasible Min May: strictly preserves `step_x = 1` (NEVER merges into 2!) and guarantees `|dy| >= eff_min`
    for (form, rev_j) in [
        (CurveForm::Line, false),
        (CurveForm::JCurve, false),
        (CurveForm::SCurve, false),
        (CurveForm::UserCurve, true),
    ] {
        for parity in [
            CourseParityMode::Any,
            CourseParityMode::EvenCourses,
            CourseParityMode::SingleSystemRightEven,
            CourseParityMode::SingleSystemLeftOdd,
        ] {
            let params = CurveGenParams {
                curve_form: form,
                total_dx: 10,
                total_dy: 30,
                step_x: 1,
                narrowing_width: 6,
                parity_mode: parity,
                step_drive: CurveStepDrive::ByWidth,
                reverse_j: rev_j,
                min_step_height: 2,
                ..Default::default()
            };
            let feas = check_curve_feasibility(&params);
            assert!(feas.feasible, "Expected feasible for {form:?} {parity:?}: {feas:?}");
            assert!(feas.warning_tr.is_none());

            let steps = generate_curve_steps(&params);
            assert_eq!(
                curve_steps_sum(&CurveData {
                    function: form.to_id(),
                    steps: steps.clone(),
                    raw: Default::default(),
                }),
                (10, 30),
                "Closure failed for {form:?} {parity:?}"
            );
            let expanded = expand_curve_steps(&steps);
            let mut cum_y = 0i32;
            for &(dx_s, dy_s) in &expanded {
                cum_y += dy_s;
                if dx_s != 0 {
                    assert_eq!(
                        dx_s, 1,
                        "En Basamağı = 1 must NEVER be merged for {form:?} {parity:?}, got {dx_s}"
                    );
                    assert!(
                        dy_s.abs() >= feas.effective_min_height,
                        "step_height {dy_s} < eff_min {} for {form:?} {parity:?}",
                        feas.effective_min_height
                    );
                    if matches!(
                        parity,
                        CourseParityMode::EvenCourses | CourseParityMode::SingleSystemRightEven
                    ) {
                        assert_eq!(dy_s % 2, 0, "Expected even step_height for {form:?} {parity:?}");
                    } else if parity == CourseParityMode::SingleSystemLeftOdd {
                        assert_eq!(cum_y % 2, 1, "Expected odd cumulative y for Left Tek Sistem");
                    }
                }
            }
        }
    }

    // 2. Infeasible Min May: returns Turkish warning AND does NOT merge/corrupt `step_x = 1`
    let infeas_params = CurveGenParams {
        curve_form: CurveForm::JCurve,
        total_dx: 10,
        total_dy: 16,
        step_x: 1,
        parity_mode: CourseParityMode::EvenCourses,
        step_drive: CurveStepDrive::ByWidth,
        min_step_height: 2,
        ..Default::default()
    };
    let infeas = check_curve_feasibility(&infeas_params);
    assert!(!infeas.feasible);
    assert_eq!(infeas.required_min_dy, 20);
    assert_eq!(infeas.actual_dy, 16);
    let warn = infeas.warning_tr.expect("expected Turkish warning");
    assert!(warn.contains("en az 20 may boy gerekir"), "got: {warn}");

    let fallback_steps = generate_curve_steps(&infeas_params);
    assert_eq!(
        curve_steps_sum(&CurveData {
            function: CurveForm::JCurve.to_id(),
            steps: fallback_steps.clone(),
            raw: Default::default(),
        }),
        (10, 16)
    );
    assert!(
        fallback_steps.iter().all(|s| s.step_width == 1),
        "Infeasible Min May must not merge step_x = 1: {fallback_steps:?}"
    );

    // 3. `Çift May` auto-detection on reopen (zero non-Stoll `.shp` fields)
    let even_steps = generate_curve_steps(&CurveGenParams {
        curve_form: CurveForm::JCurve,
        total_dx: 14,
        total_dy: 30,
        step_x: 2,
        parity_mode: CourseParityMode::EvenCourses,
        ..Default::default()
    });
    assert!(detect_even_courses_from_steps(&even_steps, false));
    assert!(!detect_even_courses_from_steps(&even_steps, true));

    let mixed_steps = generate_curve_steps(&CurveGenParams {
        curve_form: CurveForm::JCurve,
        total_dx: 14,
        total_dy: 30,
        step_x: 2,
        parity_mode: CourseParityMode::Any,
        ..Default::default()
    });
    assert!(!detect_even_courses_from_steps(&mixed_steps, false));
}

#[test]
fn test_orj_vs_biz_closing_row_parity() {
    use stoll_kalip_editoru::math::ensure_all_closing_lines;

    // If reference orj-test.shp exists on disk, verify 100% lossless roundtrip
    let orj_path = r"C:\Users\gokha\Desktop\Yeni klasör (7)\orj-test.shp";
    if Path::new(orj_path).exists() {
        assert_lossless_roundtrip_file(orj_path);
    }

    // Build a brand-new 2-element shape (Primary + Neckline) matching orj-test.shp
    let mut doc = FormDocument::new_default_template();
    let hdr = doc.header.clone();

    // Element 1: Base (-90, 0), Vertical (0, 120), Widening (-10, 20), J-Curve (+30, 60)
    let r0 = append_line(&mut doc, 0, LineSide::Left).unwrap();
    doc.elements[0].left_lines[r0].stitches = -90;
    recalc_line_from_stitches_and_rows(&mut doc.elements[0].left_lines[r0], &hdr);

    let r1 = append_line(&mut doc, 0, LineSide::Left).unwrap();
    doc.elements[0].left_lines[r1].rows = 120;
    recalc_line_from_stitches_and_rows(&mut doc.elements[0].left_lines[r1], &hdr);

    let r2 = append_line(&mut doc, 0, LineSide::Left).unwrap();
    doc.elements[0].left_lines[r2].stitches = -10;
    doc.elements[0].left_lines[r2].rows = 20;
    doc.elements[0].left_lines[r2].function = LineFunction::Widening;
    recalc_line_from_stitches_and_rows(&mut doc.elements[0].left_lines[r2], &hdr);

    let r3 = append_line(&mut doc, 0, LineSide::Left).unwrap();
    let j1 = generate_curve_steps(&CurveGenParams {
        curve_form: CurveForm::JCurve,
        total_dx: 30,
        total_dy: 60,
        step_x: 1,
        narrowing_width: 6,
        ..Default::default()
    });
    apply_curve_to_line(&mut doc.elements[0].left_lines[r3], &hdr, CurveForm::JCurve, j1);
    doc.elements[0].left_lines[r3].function = LineFunction::Narrowing;

    // Appending a blank row (0, 0) must NOT be hijacked by closing_line_index!
    let neck_idx = add_element(&mut doc, ElementType::Neckline, None);
    let n0 = append_line(&mut doc, neck_idx, LineSide::Left).unwrap();
    doc.elements[neck_idx].left_lines[n0].stitches = -20;
    recalc_line_from_stitches_and_rows(&mut doc.elements[neck_idx].left_lines[n0], &hdr);

    let n1 = append_line(&mut doc, neck_idx, LineSide::Left).unwrap();
    doc.elements[neck_idx].left_lines[n1].stitches = -16;
    doc.elements[neck_idx].left_lines[n1].rows = 30;
    recalc_line_from_stitches_and_rows(&mut doc.elements[neck_idx].left_lines[n1], &hdr);

    let n2 = append_line(&mut doc, neck_idx, LineSide::Left).unwrap();
    // Newly appended blank row (rows=0, stitches=0) must NOT be treated as a closing row
    assert_eq!(closing_line_index(&doc.elements[neck_idx], LineSide::Left), None);
    assert!(!auto_sync_closing_lines(&mut doc));
    doc.elements[neck_idx].left_lines[n2].rows = 6;
    recalc_line_from_stitches_and_rows(&mut doc.elements[neck_idx].left_lines[n2], &hdr);

    // Apply directives & standard widths -> must NEVER set default_widening = 1 on Widening rows!
    apply_directives_to_lines(&mut doc, 0, LineSide::Left, &[r2], 1, 1, 2);
    apply_standard_widths_to_all(&mut doc, 6, 1, 2);
    assert_eq!(doc.elements[0].left_lines[r2].default_widening, 0);

    // Ensure closing lines on all elements (as done on save)
    assert!(ensure_all_closing_lines(&mut doc));

    for (ei, el) in doc.elements.iter().enumerate() {
        let c_idx = closing_line_index(el, LineSide::Left)
            .unwrap_or_else(|| panic!("Element {ei} missing closing line"));
        for (li, l) in el.left_lines.iter().enumerate() {
            assert_eq!(l.last_line, 0, "Element {ei} line {li} must have LastLine = 0");
            if li == c_idx {
                assert_eq!(l.default_widening, 1, "Closing row must have DefaultZunehmen = 1");
                assert_eq!(l.default_used, 0, "Closing row must have DefaultUsed = 0");
                assert!(l.comment.is_empty(), "Closing row must have no Kommentar");
                assert!(l.fade_out.is_none());
                assert!(l.narrowing.is_none());
                assert!(l.widening.is_none());
                assert!(l.binding_off.is_none());
                assert!(l.connection_points.is_none());
                assert!(l.child_order.is_empty());
            } else {
                assert_eq!(
                    l.default_widening, 0,
                    "Non-closing row Element {ei} line {li} must have DefaultZunehmen = 0"
                );
            }
        }
        let sum_x: i32 = el.left_lines.iter().map(|l| l.stitches).sum();
        assert_eq!(sum_x, 0, "Element {ei} must close to 0");
    }

    // Roundtrip through OLE2 .shp bytes and verify Form stream text has no stale LastLine = 1
    let bytes = save_to_bytes(&doc).unwrap();
    let rt = load_from_bytes(&bytes).unwrap();
    let form_txt = serialize_form_text(&rt);
    assert!(!form_txt.contains("LastLine = 1"), "Brand-new .shp must never emit LastLine = 1");
    assert!(form_txt.contains("DefaultZunehmen = 1"), "Closing rows must emit DefaultZunehmen = 1");
    assert!(!form_txt.contains("[ConnectionPoints]"), "Standard new .shp must not emit empty [ConnectionPoints]");
}

#[test]
fn test_editor_meta_sidecar_preserves_by_height_and_parity() {
    use stoll_kalip_editoru::model::{compute_curve_steps_hash, CurveEditorMeta};

    let mut doc = FormDocument::new_default_template();
    let hdr = doc.header.clone();
    let p0 = append_line(&mut doc, 0, LineSide::Left).unwrap();
    doc.elements[0].left_lines[p0].stitches = -100;
    recalc_line_from_stitches_and_rows(&mut doc.elements[0].left_lines[p0], &hdr);

    let p1 = append_line(&mut doc, 0, LineSide::Left).unwrap();
    doc.elements[0].left_lines[p1].stitches = 30;
    doc.elements[0].left_lines[p1].rows = 20;
    let steps = generate_curve_steps(&CurveGenParams {
        curve_form: CurveForm::Line,
        total_dx: 30,
        total_dy: 20,
        step_x: 1,
        step_y: 2,
        step_drive: CurveStepDrive::ByHeight,
        ..Default::default()
    });
    apply_curve_to_line(&mut doc.elements[0].left_lines[p1], &hdr, CurveForm::UserCurve, steps.clone());
    doc.elements[0].left_lines[p1].curve_meta = Some(CurveEditorMeta {
        form: CurveForm::Line,
        reverse_j: false,
        drive_by_height: true,
        step_x_mag: 1,
        step_y_mag: 2,
        even_courses: false,
        row_multiple: 3,
        single_system: false,
        min_step_height: 3,
        j_depth: 0,
        control_points: Vec::new(),
        steps_hash: compute_curve_steps_hash(&steps),
    });

    let bytes = save_to_bytes(&doc).unwrap();
    let mut rt = load_from_bytes(&bytes).unwrap();
    let meta = rt.elements[0].left_lines[p1]
        .curve_meta
        .as_ref()
        .expect("curve_meta restored");
    assert_eq!(meta.row_multiple, 3);
    assert_eq!(meta.min_step_height, 3);
    // Resizing the line after reopen must keep May Katı = 3
    rt.elements[0].left_lines[p1].rows = 36;
    let rt_hdr = rt.header.clone();
    recalc_line_from_stitches_and_rows(&mut rt.elements[0].left_lines[p1], &rt_hdr);
    let rt_steps = &rt.elements[0].left_lines[p1].curve.as_ref().unwrap().steps;
    assert_eq!(stoll_kalip_editoru::math::curve_steps_sum_slice(rt_steps).1, 36);
    assert!(rt_steps.iter().all(|s| s.step_height % 3 == 0));
    let meta = rt.elements[0].left_lines[p1]
        .curve_meta
        .as_ref()
        .expect("curve_meta must survive .shp OLE2 roundtrip");
    assert!(meta.drive_by_height, "Boy basamak mode must be preserved");
    assert_eq!(meta.step_y_mag, 2);
    assert_eq!(meta.form, CurveForm::Line);

    // Verify Form stream stays 100% pure Stoll format without any custom meta strings
    let form_txt = serialize_form_text(&rt);
    assert!(!form_txt.contains("StollKalipEditorMeta"));
    assert!(!form_txt.contains("drive_by_height"));
}

#[test]
fn test_mirrored_guid_parity_and_marker_centerline_validation() {
    use stoll_kalip_editoru::model::{PointEntry, PointOffset};

    let mut doc = make_sample_rect_doc();
    doc.elements[0].mirrored = true;
    sync_mirrored_right_lines(&mut doc, 0);

    // Insert a new line in the middle on Left and sync mirrored Right lines
    let ins_pos = insert_line_before(&mut doc, 0, LineSide::Left, 1).unwrap();
    doc.elements[0].left_lines[ins_pos].rows = 10;
    sync_mirrored_right_lines(&mut doc, 0);

    let el = &doc.elements[0];
    assert_eq!(el.left_lines.len(), el.right_lines.len());
    for (i, (l, r)) in el.left_lines.iter().zip(el.right_lines.iter()).enumerate() {
        assert_eq!(
            l.guid_id, r.guid_id,
            "Mirrored edge {} Left and Right must share the exact same GuidId",
            i + 1
        );
        assert_eq!(
            l.param_guid_id, r.param_guid_id,
            "Mirrored edge {} Left and Right must share the exact same ParamGuidId",
            i + 1
        );
        assert_ne!(l.tag_id, r.tag_id, "Left and Right TagIDs must stay distinct");
    }

    // Add a marker exceeding half-width on mirrored Left side and verify warning
    let half_w = -el.left_lines[0].stitches;
    doc.elements[0].left_lines[1].points.push(PointEntry {
        offsets: vec![PointOffset {
            x: half_w + 5,
            y: 1,
            ..Default::default()
        }],
        ..Default::default()
    });
    let report = validate_document(&doc);
    assert!(
        report
            .issues
            .iter()
            .any(|i| i.message.contains("orta ekseni geçiyor")),
        "Validator must warn when a mirrored marker crosses the center axis"
    );

    // Appending a row above an existing closing line yields non-monotonic TagIDs;
    // ensure_monotonic_line_tag_ids must normalize every side strictly increasing & unique.
    let mut doc2 = make_sample_rect_doc();
    let app_pos = append_line(&mut doc2, 0, LineSide::Left).unwrap();
    doc2.elements[0].left_lines[app_pos].rows = 10;
    sync_mirrored_right_lines(&mut doc2, 0);
    assert!(doc2.ensure_monotonic_line_tag_ids());
    assert!(!doc2.ensure_monotonic_line_tag_ids());
    let l_tags: Vec<i32> = doc2.elements[0].left_lines.iter().map(|l| l.tag_id).collect();
    let r_tags: Vec<i32> = doc2.elements[0].right_lines.iter().map(|l| l.tag_id).collect();
    assert!(l_tags.windows(2).all(|w| w[0] < w[1]));
    assert!(r_tags.windows(2).all(|w| w[0] < w[1]));

    // Header key order: when a parsed doc originally had Feinheit -> LastFreeLinienTagId -> LastPunkteTagId
    // without LastLinienTagId, appending a row must place LastLinienTagId BEFORE LastFreeLinienTagId / LastPunkteTagId.
    let hdr_txt = "[Form] = 0\r\nName = TestHdr\r\nTagId = {11111111-1111-1111-1111-111111111111}\r\nFeinheit = 14\r\nLastFreeLinienTagId = 0\r\nLastPunkteTagId = 1\r\n[Element] = 1\r\nArtTagId = 1\r\n[LinienLinks]\r\n[Kante] = 1\r\nTagID = 1\r\nNadelZahl = -50\r\nReihen = 0\r\nFunktion = 8\r\n[Kante] = 2\r\nTagID = 2\r\nNadelZahl = 50\r\nReihen = 0\r\n";
    let mut hdr_doc = stoll_kalip_editoru::io::parser::parse_form_text(hdr_txt, Default::default()).unwrap();
    let _ = append_line(&mut hdr_doc, 0, LineSide::Left).unwrap();
    let out_txt = serialize_form_text(&hdr_doc);
    let pos_ll = out_txt.find("LastLinienTagId =").expect("LastLinienTagId emitted");
    let pos_lfl = out_txt.find("LastFreeLinienTagId =").expect("LastFreeLinienTagId emitted");
    let pos_lp = out_txt.find("LastPunkteTagId =").expect("LastPunkteTagId emitted");
    assert!(pos_ll < pos_lfl && pos_lfl < pos_lp, "LastLinienTagId must precede LastFreeLinienTagId and LastPunkteTagId:\n{out_txt}");
}

#[test]
fn test_phase1_audit_data_safety_fixes() {
    use stoll_kalip_editoru::io::{load_file, prepare_and_save_doc};
    use stoll_kalip_editoru::math::{add_element, ensure_all_closing_lines};
    use stoll_kalip_editoru::model::ElementType;

    // 1. P0-3: ensure_all_closing_lines must NOT add closing rows to open elements
    // (Gore/Tiktak, Opening, Dart, Marking), while still closing BasicShape.
    let mut doc = make_sample_rect_doc();
    // Remove closing row from BasicShape so it is open
    doc.elements[0].left_lines.pop();
    doc.elements[0].right_lines.pop();

    for ty in [
        ElementType::Gore,
        ElementType::Opening,
        ElementType::Dart,
        ElementType::NecklineMarking,
    ] {
        let idx = add_element(&mut doc, ty, None);
        let el = &mut doc.elements[idx];
        el.left_lines.clear();
        let mut seg = LineSegment::default();
        seg.index = 1;
        seg.tag_id = 100 + idx as i32;
        seg.stitches = -10;
        seg.rows = 20;
        el.left_lines.push(seg);
    }

    ensure_all_closing_lines(&mut doc);

    // BasicShape (elem 0) should be closed now (sum_x == 0)
    let basic_sum_x: i32 = doc.elements[0].left_lines.iter().map(|l| l.stitches).sum();
    assert_eq!(basic_sum_x, 0, "BasicShape must be closed by ensure_all_closing_lines");

    // Open elements (indices 1..=4) must keep exactly 1 line (no artificial closing row)
    for idx in 1..=4 {
        assert_eq!(
            doc.elements[idx].left_lines.len(),
            1,
            "Open element {:?} must not get a closing row on save",
            doc.elements[idx].element_type()
        );
    }

    // 2. P0-2, P1-1, P1-16: prepare_and_save_doc clears write_protected BEFORE writing,
    // writes atomically (leaving no .tmp files), and rolls back on failure.
    let tmp_dir = std::env::temp_dir().join(format!(
        "stoll_phase1_test_{}",
        std::process::id()
    ));
    let _ = std::fs::create_dir_all(&tmp_dir);
    let out_path = tmp_dir.join("readonly_copy.shp");

    let mut ro_doc = make_sample_rect_doc();
    ro_doc.header.name = "OrigReadOnly".to_string();
    ro_doc.header.write_protected = true;
    ro_doc.dirty = true;
    let orig_tag_id = ro_doc.header.tag_id.clone();
    let orig_el_guid = ro_doc.elements[0].guid_id.clone();

    // Test rollback on invalid path (non-existent parent directory)
    let bad_path = tmp_dir.join("non_existent_subdir_xyz").join("fail.shp");
    assert!(prepare_and_save_doc(&mut ro_doc, &bad_path, true).is_err());
    assert_eq!(ro_doc.header.name, "OrigReadOnly", "Rollback must preserve header.name");
    assert_eq!(ro_doc.header.tag_id, orig_tag_id, "Rollback must preserve tag_id");
    assert_eq!(ro_doc.elements[0].guid_id, orig_el_guid, "Rollback must preserve element guid_id");
    assert!(ro_doc.header.write_protected, "Rollback must preserve write_protected");
    assert!(ro_doc.dirty, "Rollback must preserve dirty flag");

    // Test Save As of write_protected doc
    prepare_and_save_doc(&mut ro_doc, &out_path, true).expect("Save As must succeed");
    assert!(!ro_doc.header.write_protected);
    assert!(!ro_doc.dirty);
    assert_ne!(ro_doc.header.tag_id, orig_tag_id);
    assert_ne!(ro_doc.elements[0].guid_id, orig_el_guid);

    // Reload from disk and verify write_protected == false in the saved file!
    let reloaded = load_file(&out_path).expect("Reload saved file");
    assert!(
        !reloaded.header.write_protected,
        "Saved file on disk must have SchreibSchutz = 0"
    );
    assert_eq!(reloaded.header.name, "readonly_copy");

    // Verify no leftover .tmp files in tmp_dir
    let leftover_tmps: Vec<_> = std::fs::read_dir(&tmp_dir)
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().contains(".tmp."))
        .collect();
    assert!(leftover_tmps.is_empty(), "Atomic write must not leave temp files");

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn test_phase2_audit_math_and_format_fixes() {
    use stoll_kalip_editoru::io::parser::parse_form_text;
    use stoll_kalip_editoru::math::{
        add_element, apply_curve_to_line, apply_directives_to_lines, calculate_and_set_stufung,
        generate_curve_steps, parse_external_table_lines, recalc_document_for_density_change,
        swap_left_right, CourseParityMode, CurveGenParams, CurveStepDrive,
    };
    use stoll_kalip_editoru::model::{
        compute_curve_steps_hash, CurveEditorMeta, CurveForm, ElementType, ExternalLocalModule,
        InputFormat, LineFunction, YReferenceLine,
    };

    // 1. P1-12: calculate_and_set_stufung with both in_sx & in_sy non-zero must never produce negative RestY
    let mut seg = LineSegment::default();
    seg.stitches = 20;
    seg.rows = 30;
    calculate_and_set_stufung(&mut seg, 1, 4);
    assert!(seg.rest_y >= 0, "rest_y must be non-negative, got {}", seg.rest_y);
    assert!(seg.rest_x >= 0, "rest_x must be non-negative, got {}", seg.rest_x);
    assert_eq!(seg.step_x * seg.step_factor + seg.rest_x, 20);
    assert_eq!(seg.step_y * seg.step_factor + seg.rest_y, 30);

    // Horizontal line (rows = 0) with in_sy = 4 must keep step_y = 0, rest_y = 0
    let mut hseg = LineSegment::default();
    hseg.stitches = -20;
    hseg.rows = 0;
    calculate_and_set_stufung(&mut hseg, -1, 4);
    assert_eq!(hseg.step_y, 0);
    assert_eq!(hseg.rest_y, 0);
    assert_eq!(hseg.step_x * hseg.step_factor + hseg.rest_x, -20);

    // 2. P1-14: CurveForm::Step + min_step_height > 0 must still produce a Step curve
    let step_curve = generate_curve_steps(&CurveGenParams {
        curve_form: CurveForm::Step,
        total_dx: 10,
        total_dy: 30,
        step_x: 1,
        min_step_height: 2,
        ..Default::default()
    });
    assert!(!step_curve.is_empty());
    assert_eq!(step_curve[0].step_width, 0, "Step curve must start with vertical lead step");
    assert_eq!(
        step_curve.last().unwrap().step_height,
        0,
        "Step curve must end with horizontal tail step"
    );
    let sx: i32 = step_curve.iter().map(|s| s.step_width * s.factor).sum();
    let sy: i32 = step_curve.iter().map(|s| s.step_height * s.factor).sum();
    assert_eq!((sx, sy), (10, 30));

    // P1-14: ByHeight + SingleSystemRightEven + odd total_dy = 15 must keep every shaping step even
    let ss_right = generate_curve_steps(&CurveGenParams {
        curve_form: CurveForm::JCurve,
        total_dx: -12,
        total_dy: 15,
        step_x: -1,
        step_y: 2,
        step_drive: CurveStepDrive::ByHeight,
        parity_mode: CourseParityMode::SingleSystemRightEven,
        ..Default::default()
    });
    let r_sx: i32 = ss_right.iter().map(|s| s.step_width * s.factor).sum();
    let r_sy: i32 = ss_right.iter().map(|s| s.step_height * s.factor).sum();
    assert_eq!((r_sx, r_sy), (-12, 15));
    for s in &ss_right {
        if s.step_width != 0 {
            assert_eq!(
                s.step_height.abs() % 2,
                0,
                "SingleSystemRightEven shaping step must have even height, got {:?}",
                s
            );
        }
    }

    // P1-14: ByHeight + SingleSystemLeftOdd + even dy=20 + min_step_height=4 must fold short shaping step before trailing (0,1)
    let ss_left = generate_curve_steps(&CurveGenParams {
        curve_form: CurveForm::Line,
        total_dx: 10,
        total_dy: 20,
        step_x: 1,
        step_y: 6,
        min_step_height: 4,
        step_drive: CurveStepDrive::ByHeight,
        parity_mode: CourseParityMode::SingleSystemLeftOdd,
        ..Default::default()
    });
    let l_sx: i32 = ss_left.iter().map(|s| s.step_width * s.factor).sum();
    let l_sy: i32 = ss_left.iter().map(|s| s.step_height * s.factor).sum();
    assert_eq!((l_sx, l_sy), (10, 20));
    for s in &ss_left {
        if s.step_width != 0 {
            assert!(
                s.step_height.abs() >= 4,
                "Shaping step before trailing (0,1) violated min_step_height=4: {:?}",
                s
            );
        }
    }

    // 3. P1-15: recalc_document_for_density_change in Mm (.shv) mode keeps EndLine neckline aligned
    let mut shv_doc = make_sample_rect_doc();
    shv_doc.header.input_format = InputFormat::Mm;
    shv_doc.header.density_base_mm = 100.0;
    shv_doc.header.density_x = 100.0;
    shv_doc.header.density_y = 100.0;
    for l in &mut shv_doc.elements[0].left_lines {
        l.width_mm = l.stitches as f64;
        l.height_mm = l.rows as f64;
    }
    let neck_idx = add_element(&mut shv_doc, ElementType::Neckline, None);
    let _ = append_line(&mut shv_doc, neck_idx, LineSide::Left);
    shv_doc.elements[neck_idx].y_ref_line = YReferenceLine::EndLine;
    shv_doc.elements[neck_idx].offset_y_mm = 0.0;
    shv_doc.elements[neck_idx].offset_y_rows = 160.0; // BasicShape height = 180, Neckline height = 20
    shv_doc.elements[neck_idx].left_lines[0].rows = 20;
    shv_doc.elements[neck_idx].left_lines[0].height_mm = 20.0;
    shv_doc.elements[neck_idx].left_lines[0].stitches = -15;
    shv_doc.elements[neck_idx].left_lines[0].width_mm = -15.0;

    shv_doc.header.density_y = 137.0;
    recalc_document_for_density_change(&mut shv_doc);
    let basic_h: i32 = shv_doc.elements[0].left_lines.iter().map(|l| l.rows).sum();
    let neck_h: i32 = shv_doc.elements[neck_idx].left_lines.iter().map(|l| l.rows).sum();
    let neck_top = shv_doc.elements[neck_idx].offset_y_rows.round() as i32 + neck_h;
    assert_eq!(
        neck_top, basic_h,
        "EndLine neckline top ({neck_top}) must stay aligned with BasicShape top ({basic_h}) after density change"
    );

    // 4. P1-7: Orphan NameExterneLokaleModule + 1 added module must not duplicate Name line
    let orphan_ini = "[Form] = 0\r\nName = OrphanExt\r\nTagId = {11111111-1111-1111-1111-111111111111}\r\nAnzExterneLokaleModule = 0\r\nNameExterneLokaleModule = 0\r\n[Element] = 1\r\nArtTagId = 1\r\n[LinienLinks]\r\n[Kante] = 1\r\nTagID = 1\r\nNadelZahl = -50\r\nReihen = 0\r\n";
    let mut ext_doc = parse_form_text(orphan_ini, Default::default()).unwrap();
    ext_doc.header.external_local_modules.push(ExternalLocalModule {
        guid: "{AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE}".to_string(),
        name: "MyLocalMod".to_string(),
    });
    let out_ext = serialize_form_text(&ext_doc);
    assert_eq!(out_ext.matches("GuidExterneLokaleModule =").count(), 1);
    assert_eq!(out_ext.matches("NameExterneLokaleModule =").count(), 1);
    let reparsed = parse_form_text(&out_ext, Default::default()).unwrap();
    assert_eq!(reparsed.header.external_local_modules.len(), 1);
    assert_eq!(reparsed.header.external_local_modules[0].name, "MyLocalMod");

    // 5. P1-8: swap_left_right & apply_directives_to_lines preserve curve_meta
    let mut cdoc = make_sample_rect_doc();
    let hdr = cdoc.header.clone();
    let steps = generate_curve_steps(&CurveGenParams {
        curve_form: CurveForm::JCurve,
        total_dx: 12,
        total_dy: 40,
        step_x: 1,
        j_depth: 18,
        ..Default::default()
    });
    let hash = compute_curve_steps_hash(&steps);
    {
        let line = &mut cdoc.elements[0].left_lines[1];
        line.stitches = 12;
        line.rows = 40;
        line.function = LineFunction::Narrowing;
        apply_curve_to_line(line, &hdr, CurveForm::UserCurve, steps);
        line.curve_meta = Some(CurveEditorMeta {
            form: CurveForm::JCurve,
            reverse_j: false,
            drive_by_height: false,
            step_x_mag: 1,
            step_y_mag: 1,
            even_courses: false,
            row_multiple: 1,
            single_system: false,
            min_step_height: 0,
            j_depth: 18,
            control_points: Vec::new(),
            steps_hash: hash,
        });
    }
    apply_directives_to_lines(&mut cdoc, 0, LineSide::Left, &[1], 2, 1, 0);
    let m1 = cdoc.elements[0].left_lines[1].curve_meta.as_ref().expect("curve_meta preserved");
    assert_eq!(m1.j_depth, 18);
    assert_eq!(
        m1.steps_hash,
        compute_curve_steps_hash(&cdoc.elements[0].left_lines[1].curve.as_ref().unwrap().steps)
    );

    cdoc.elements[0].mirrored = false;
    swap_left_right(&mut cdoc, 0);
    let m2 = cdoc.elements[0].right_lines[1].curve_meta.as_ref().expect("curve_meta preserved after swap");
    assert_eq!(
        m2.steps_hash,
        compute_curve_steps_hash(&cdoc.elements[0].right_lines[1].curve.as_ref().unwrap().steps)
    );

    // 6. P2-7: 5-column CSV import preserves explicit step_y, step_x, step_factor
    let csv = "40;10;4;1;8;ReglanCSV\n";
    let parsed_csv = parse_external_table_lines(csv, &hdr, LineSide::Left);
    assert_eq!(parsed_csv.len(), 1);
    assert_eq!(parsed_csv[0].step_y, 4);
    assert_eq!(parsed_csv[0].step_x, 1);
    assert_eq!(parsed_csv[0].step_factor, 8);
    assert_eq!(parsed_csv[0].rest_x, 2);
    assert_eq!(parsed_csv[0].rest_y, 8);
}

#[test]
fn test_line_props_stoll_parity_connectid_and_sofort2() {
    use stoll_kalip_editoru::io::parser::parse_form_text;
    use stoll_kalip_editoru::model::{ConnectPoint, ConnectionPoints, NarrowingProps};

    // 1. ConnectPoint newly created in Tab 7 (raw_entries empty, direction == true) must still emit ConnectId
    let mut doc = make_sample_rect_doc();
    doc.elements[0].left_lines[1].connection_points = Some(ConnectionPoints {
        points: vec![
            ConnectPoint {
                connect_id: 16,
                connect_type: None,
                direction: true,
                raw: Default::default(),
            },
            ConnectPoint {
                connect_id: 8192,
                connect_type: None,
                direction: false,
                raw: Default::default(),
            },
        ],
        raw: Default::default(),
    });
    let txt = serialize_form_text(&doc);
    assert!(txt.contains("ConnectId = 16"), "ConnectId = 16 must be serialized:\n{txt}");
    assert!(txt.contains("ConnectId = 8192"), "ConnectId = 8192 must be serialized:\n{txt}");
    let reparsed = parse_form_text(&txt, Default::default()).unwrap();
    let cps = reparsed.elements[0].left_lines[1]
        .connection_points
        .as_ref()
        .expect("connection_points roundtrip");
    assert_eq!(cps.points.len(), 2);
    assert_eq!(cps.points[0].connect_id, 16);
    assert!(cps.points[0].direction);
    assert_eq!(cps.points[1].connect_id, 8192);
    assert!(!cps.points[1].direction);

    // 2. SofortAusfuehren = 2 (delayed mode) must round-trip without inventing VerzoegertAusfuehren
    let mut doc2 = make_sample_rect_doc();
    doc2.elements[0].left_lines[1].narrowing = Some(NarrowingProps {
        execute_delayed: true,
        execute_immediately: false,
        ..NarrowingProps::default()
    });
    let txt2 = serialize_form_text(&doc2);
    assert!(txt2.contains("SofortAusfuehren = 2"), "Delayed mode must emit SofortAusfuehren = 2:\n{txt2}");
    assert!(
        !txt2.contains("VerzoegertAusfuehren"),
        "Must not emit non-Stoll VerzoegertAusfuehren key:\n{txt2}"
    );
    let reparsed2 = parse_form_text(&txt2, Default::default()).unwrap();
    let nr = reparsed2.elements[0].left_lines[1]
        .narrowing
        .as_ref()
        .expect("narrowing roundtrip");
    assert!(nr.execute_delayed);
    assert!(!nr.execute_immediately);
}

#[test]
fn test_external_local_module_emitted_before_last_line_tag() {
    use stoll_kalip_editoru::io::parser::parse_form_text;
    use stoll_kalip_editoru::io::serializer::serialize_form_text;
    let input = concat!(
        "[Form] = 0\r\n",
        "Name = TestForm\r\n",
        "TagId = {00000000-0000-0000-0000-000000000001}\r\n",
        "Version = M1 SHX-Version 0.36\r\n",
        "SchnittArt = -1\r\n",
        "ErstellDatum = 1\r\n",
        "SchreibSchutz = 0\r\n",
        "Standard = 0\r\n",
        "EingabeFormat = Raster\r\n",
        "EingabeDisplayFormat = Raster\r\n",
        "HandstrickMethode = nein\r\n",
        "FormAnfangType = 1\r\n",
        "MaschenDichteAuf = 100.00\r\n",
        "Breite = 0.00\r\n",
        "Höhe = 0.00\r\n",
        "MaschenDichteX = 30.00\r\n",
        "MaschenDichteY = 30.00\r\n",
        "KawAlleNadeln = 0\r\n",
        "IsFromGks = 0\r\n",
        "GksXmlFileSchema = 0.00\r\n",
        "AnzExterneLokaleModule = 0\r\n",
        "LastLinienTagId = 20\r\n",
        "LastPunkteTagId = 0\r\n",
    );
    let mut doc = parse_form_text(input, Default::default()).unwrap();
    doc.header
        .external_local_modules
        .push(stoll_kalip_editoru::model::ExternalLocalModule {
            guid: "{C9FBBADE-E154-4635-83BF-ADBA592B3182}".to_string(),
            name: "#1".to_string(),
        });
    let out = serialize_form_text(&doc);
    let idx_cnt = out.find("AnzExterneLokaleModule = 1").unwrap();
    let idx_guid = out.find("GuidExterneLokaleModule = {C9FBBADE-E154-4635-83BF-ADBA592B3182}").unwrap();
    let idx_name = out.find("NameExterneLokaleModule = #1").unwrap();
    let idx_last = out.find("LastLinienTagId = 20").unwrap();
    assert!(
        idx_cnt < idx_guid && idx_guid < idx_name && idx_name < idx_last,
        "Guid/NameExterneLokaleModule must appear immediately after AnzExterneLokaleModule and before LastLinienTagId:\n{out}"
    );
}

#[test]
fn test_stoll_parity_input_format_and_display_unit() {
    use stoll_kalip_editoru::model::DisplayUnit;

    assert_eq!(InputFormat::from_ini("Maschen"), InputFormat::Stitches);
    assert_eq!(InputFormat::Stitches.to_ini(), "Raster");
    assert_eq!(InputFormat::Steps.to_ini(), "Raster");

    assert_eq!(DisplayUnit::from_ini("cm"), DisplayUnit::Cm);
    assert_eq!(DisplayUnit::Cm.to_ini(), "mm");
    assert_eq!(DisplayUnit::Mm.to_ini(), "mm");
    assert_eq!(DisplayUnit::Inch.to_ini(), "inch");

    let mut doc = make_sample_rect_doc();
    doc.header.input_format = InputFormat::Stitches;
    doc.header.display_unit = DisplayUnit::Cm;

    let out = serialize_form_text(&doc);
    assert!(
        out.contains("EingabeFormat = Raster\r\n"),
        "Stitches must serialize as EingabeFormat = Raster:\n{out}"
    );
    assert!(
        !out.contains("EingabeFormat = Maschen"),
        "Must never emit legacy Maschen token:\n{out}"
    );
    assert!(
        out.contains("EingabeDisplayFormat = mm\r\n"),
        "DisplayUnit::Cm must serialize as mm:\n{out}"
    );
    assert!(
        !out.contains("EingabeDisplayFormat = cm"),
        "Must never emit cm token:\n{out}"
    );
}

#[test]
fn test_hhe_legacy_key_parse_and_serialize() {
    use stoll_kalip_editoru::io::parser::parse_form_text;

    let input = concat!(
        "[Form] = 1\r\n",
        "Name = LegacyHhe\r\n",
        "TagId = {00000000-0000-0000-0000-000000000001}\r\n",
        "Version = 4.0\r\n",
        "SchnittArt = 2001\r\n",
        "ErstellDatum = 0\r\n",
        "SchreibSchutz = 0\r\n",
        "Standard = 0\r\n",
        "EingabeFormat = Raster\r\n",
        "EingabeDisplayFormat = mm\r\n",
        "HandstrickMethode = nein\r\n",
        "FormAnfangType = 1\r\n",
        "MaschenDichteAuf = 100.00\r\n",
        "Breite = 100.00\r\n",
        "Hhe = 123.45\r\n",
        "MaschenDichteX = 30.00\r\n",
        "MaschenDichteY = 30.00\r\n",
        "[Element] = 1\r\n",
        "ArtTagId = 1\r\n",
        "[LinienLinks]\r\n",
        "[Kante] = 1\r\n",
        "TagID = 1\r\n",
        "Breite = 50.00\r\n",
        "Hhe = 67.89\r\n",
        "NadelZahl = 15\r\n",
        "Reihen = 20\r\n",
        "Gruppe = 1\r\n",
        "Funktion = 0\r\n",
    );

    let mut doc = parse_form_text(input, Default::default()).unwrap();
    assert!((doc.header.height_mm - 123.45).abs() < 1e-2);
    assert!((doc.elements[0].left_lines[0].height_mm - 67.89).abs() < 1e-2);

    doc.header.height_mm = 200.0;
    doc.elements[0].left_lines[0].height_mm = 88.5;
    let out = serialize_form_text(&doc);
    assert!(out.contains("Hhe = 200.00\r\n"), "Header Hhe must update:\n{out}");
    assert!(out.contains("Hhe = 88.50\r\n"), "Kante Hhe must update:\n{out}");
}

#[test]
fn test_save_as_regenerates_kante_guids_preserving_mirrored_pair() {
    use stoll_kalip_editoru::io::prepare_and_save_doc;

    let mut doc = make_sample_rect_doc();
    doc.elements[0].mirrored = true;
    for (i, l) in doc.elements[0].left_lines.iter_mut().enumerate() {
        l.guid_id = format!("{{11111111-1111-1111-1111-11111111111{}}}", i + 1);
        l.param_guid_id = format!("{{22222222-2222-2222-2222-22222222222{}}}", i + 1);
    }
    sync_mirrored_right_lines(&mut doc, 0);

    // Add a non-mirrored element sharing distinct old GUIDs
    let mut el2 = doc.elements[0].clone();
    el2.index = 2;
    el2.mirrored = false;
    el2.guid_id = "{33333333-3333-3333-3333-333333333333}".to_string();
    doc.elements.push(el2);

    let old_form_tag = doc.header.tag_id.clone();
    let old_el0_guid = doc.elements[0].guid_id.clone();
    let old_left_guids: Vec<(String, String)> = doc.elements[0]
        .left_lines
        .iter()
        .map(|l| (l.guid_id.clone(), l.param_guid_id.clone()))
        .collect();
    let old_el1_right_guids: Vec<(String, String)> = doc.elements[1]
        .right_lines
        .iter()
        .map(|l| (l.guid_id.clone(), l.param_guid_id.clone()))
        .collect();

    let tmp_path = std::env::temp_dir().join("stoll_save_as_guid_parity_test.shp");
    prepare_and_save_doc(&mut doc, &tmp_path, true).unwrap();
    let _ = std::fs::remove_file(&tmp_path);

    assert_ne!(doc.header.tag_id, old_form_tag);
    assert_ne!(doc.elements[0].guid_id, old_el0_guid);

    // Mirrored element: every line got fresh GUIDs, and left/right pairs match
    for (i, (l, r)) in doc.elements[0]
        .left_lines
        .iter()
        .zip(doc.elements[0].right_lines.iter())
        .enumerate()
    {
        assert_ne!(l.guid_id, old_left_guids[i].0);
        assert_ne!(l.param_guid_id, old_left_guids[i].1);
        assert_eq!(l.guid_id, r.guid_id, "Mirrored pair must share GuidId");
        assert_eq!(
            l.param_guid_id, r.param_guid_id,
            "Mirrored pair must share ParamGuidId"
        );
    }

    // Non-mirrored element: left and right get independent fresh GUIDs
    for (i, (l, r)) in doc.elements[1]
        .left_lines
        .iter()
        .zip(doc.elements[1].right_lines.iter())
        .enumerate()
    {
        assert_ne!(r.guid_id, old_el1_right_guids[i].0);
        assert_ne!(r.param_guid_id, old_el1_right_guids[i].1);
        assert_ne!(l.guid_id, r.guid_id, "Non-mirrored sides must have distinct GuidId");
        assert_ne!(
            l.param_guid_id, r.param_guid_id,
            "Non-mirrored sides must have distinct ParamGuidId"
        );
    }
}

#[test]
fn test_element_and_kante_canonical_placement_and_curve_before_children() {
    use stoll_kalip_editoru::io::parser::parse_form_text;

    let input = concat!(
        "[Form] = 1\r\n",
        "Name = CanonicalTest\r\n",
        "TagId = {00000000-0000-0000-0000-000000000001}\r\n",
        "Version = 4.0\r\n",
        "SchnittArt = 2001\r\n",
        "ErstellDatum = 0\r\n",
        "SchreibSchutz = 0\r\n",
        "Standard = 0\r\n",
        "EingabeFormat = Raster\r\n",
        "EingabeDisplayFormat = mm\r\n",
        "HandstrickMethode = nein\r\n",
        "FormAnfangType = 1\r\n",
        "MaschenDichteAuf = 100.00\r\n",
        "Breite = 100.00\r\n",
        "Höhe = 100.00\r\n",
        "MaschenDichteX = 30.00\r\n",
        "MaschenDichteY = 30.00\r\n",
        "[Element] = 1\r\n",
        "ArtTagId = 1\r\n",
        "Versteckt = 0\r\n",
        "[LinienLinks]\r\n",
        "[Kante] = 1\r\n",
        "TagID = 1\r\n",
        "Breite = 50.00\r\n",
        "Höhe = 50.00\r\n",
        "NadelZahl = 15\r\n",
        "Reihen = 15\r\n",
        "Gruppe = 1\r\n",
        "Funktion = 0\r\n",
        "[Ausblenden]\r\n",
        "ModulFarbeVerwenden = 0\r\n",
    );

    let mut doc = parse_form_text(input, Default::default()).unwrap();
    let el = &mut doc.elements[0];
    el.name = "Front".to_string();
    el.guid_id = "{11111111-1111-1111-1111-111111111111}".to_string();
    el.element_tag_id = Some(42);
    el.z_order = Some(3);

    let k = &mut el.left_lines[0];
    k.comment = "Armhole".to_string();
    k.curve = Some(CurveData::default());

    let out = serialize_form_text(&doc);
    let idx_el_hdr = out.find("[Element] = 1\r\n").unwrap();
    let idx_el_name = out.find("Name = Front\r\n").unwrap();
    let idx_el_art = out.find("ArtTagId = 1\r\n").unwrap();
    assert!(
        idx_el_hdr < idx_el_name && idx_el_name < idx_el_art,
        "Newly added Element Name must appear immediately after [Element] = 1:\n{out}"
    );
    assert!(out.contains("GuidId = {11111111-1111-1111-1111-111111111111}\r\n"));
    assert!(out.contains("ElementTagId = 42\r\n"));
    assert!(out.contains("Z-Order = 3\r\n"));

    let idx_grp = out.find("Gruppe = 1\r\n").unwrap();
    let idx_cmt = out.find("Kommentar = Armhole\r\n").unwrap();
    let idx_fn = out.find("Funktion = 0\r\n").unwrap();
    assert!(
        idx_grp < idx_cmt && idx_cmt < idx_fn,
        "Newly added Kante Kommentar must appear between Gruppe and Funktion:\n{out}"
    );

    let idx_curve = out.find("[Kurve]\r\n").unwrap();
    let idx_fade = out.find("[Ausblenden]\r\n").unwrap();
    assert!(
        idx_curve < idx_fade,
        "Newly added [Kurve] must be emitted before [Ausblenden]:\n{out}"
    );
}

#[test]
fn test_ensure_monotonic_line_tag_ids_syncs_last_line_tag_id_when_already_monotonic() {
    let mut doc = make_sample_rect_doc();
    doc.header.last_line_tag_id = Some(1);
    assert!(!doc.ensure_monotonic_line_tag_ids());
    assert_eq!(doc.header.last_line_tag_id, Some(3));

    doc.header.last_line_tag_id = None;
    assert!(!doc.ensure_monotonic_line_tag_ids());
    assert_eq!(doc.header.last_line_tag_id, Some(3));

    doc.header.last_line_tag_id = Some(10);
    assert!(!doc.ensure_monotonic_line_tag_ids());
    assert_eq!(doc.header.last_line_tag_id, Some(10));
}

#[test]
fn test_from_scratch_pattern_matches_460_stoll_corpus_schema_1to1() {
    use stoll_kalip_editoru::io::{load_file, prepare_and_save_doc};
    use stoll_kalip_editoru::io::serializer::serialize_form_text;
    use stoll_kalip_editoru::math::{
        add_element, append_line, apply_curve_to_line, generate_curve_steps,
        recalc_line_from_stitches_and_rows_for_side, sync_all_mirrored_elements, CourseParityMode,
        CurveGenParams, CurveStepDrive,
    };
    use stoll_kalip_editoru::model::{
        BindingOffProps, CurveForm, ElementType, KanteChildSlot, LineFunction, LineSide,
        NarrowingProps, PointEntry, WideningProps,
    };

    let mut doc = FormDocument::new_default_template();

    // Element 1: Ana Kesim (BaseLine + Straight + Widening + Narrowing J-Curve + Auto Closing)
    let r0 = append_line(&mut doc, 0, LineSide::Left).unwrap();
    doc.elements[0].left_lines[r0].stitches = -90;
    doc.elements[0].left_lines[r0].rows = 0;
    recalc_line_from_stitches_and_rows_for_side(
        &mut doc.elements[0].left_lines[r0],
        &doc.header.clone(),
        LineSide::Left,
    );

    let r1 = append_line(&mut doc, 0, LineSide::Left).unwrap();
    doc.elements[0].left_lines[r1].stitches = -10;
    doc.elements[0].left_lines[r1].rows = 80;
    doc.elements[0].left_lines[r1].function = LineFunction::Widening;
    doc.elements[0].left_lines[r1].widening = Some(WideningProps::default()); // empty modules -> must emit [ModuleArt] = 0
    doc.elements[0].left_lines[r1].ensure_child_slot(KanteChildSlot::Widening);
    recalc_line_from_stitches_and_rows_for_side(
        &mut doc.elements[0].left_lines[r1],
        &doc.header.clone(),
        LineSide::Left,
    );

    let r2 = append_line(&mut doc, 0, LineSide::Left).unwrap();
    doc.elements[0].left_lines[r2].function = LineFunction::Narrowing;
    doc.elements[0].left_lines[r2].narrowing = Some(NarrowingProps::default()); // empty modules -> must emit [ModuleArt] = 0
    doc.elements[0].left_lines[r2].ensure_child_slot(KanteChildSlot::Narrowing);
    let j_steps = generate_curve_steps(&CurveGenParams {
        curve_form: CurveForm::JCurve,
        total_dx: 30,
        total_dy: 60,
        step_x: 1,
        step_y: 2,
        narrowing_width: 6,
        widening_width: 0,
        fade_out_width: 0,
        parity_mode: CourseParityMode::Any,
        step_drive: CurveStepDrive::ByWidth,
        reverse_j: false,
        min_step_height: 0,
        j_depth: 0,
        control_points: Vec::new(),
    });
    apply_curve_to_line(
        &mut doc.elements[0].left_lines[r2],
        &doc.header.clone(),
        CurveForm::JCurve,
        j_steps,
    );
    doc.elements[0].left_lines[r2].points.push(PointEntry {
        index: 0,
        punkt_tag_id: 7, // intentionally > header.last_point_tag_id (0) to verify sync on save
        ..Default::default()
    });
    doc.elements[0].left_lines[r2].ensure_child_slot(KanteChildSlot::Point(0));

    // Element 2: Yaka Kesimi (BindOff Row 1 + Narrowing Row 2 + Auto Closing)
    let neck = add_element(&mut doc, ElementType::Neckline, None);
    let n0 = append_line(&mut doc, neck, LineSide::Left).unwrap();
    doc.elements[neck].left_lines[n0].stitches = -20;
    doc.elements[neck].left_lines[n0].rows = 0;
    doc.elements[neck].left_lines[n0].function = LineFunction::BindOff;
    doc.elements[neck].left_lines[n0].binding_off = Some(BindingOffProps::default());
    doc.elements[neck].left_lines[n0].ensure_child_slot(KanteChildSlot::BindingOff);
    recalc_line_from_stitches_and_rows_for_side(
        &mut doc.elements[neck].left_lines[n0],
        &doc.header.clone(),
        LineSide::Left,
    );

    let n1 = append_line(&mut doc, neck, LineSide::Left).unwrap();
    doc.elements[neck].left_lines[n1].stitches = -16;
    doc.elements[neck].left_lines[n1].rows = 30;
    doc.elements[neck].left_lines[n1].function = LineFunction::Narrowing;
    recalc_line_from_stitches_and_rows_for_side(
        &mut doc.elements[neck].left_lines[n1],
        &doc.header.clone(),
        LineSide::Left,
    );
    stoll_kalip_editoru::math::set_element_distance_from_top(&mut doc, neck, 0.0, false).unwrap();

    sync_all_mirrored_elements(&mut doc);

    let tmp_path = std::env::temp_dir().join("stoll_460_corpus_1to1_schema_check.shp");
    let rep = prepare_and_save_doc(&mut doc, &tmp_path, true).unwrap();
    assert!(
        rep.errors().next().is_none(),
        "Saved pattern must have 0 validation errors: {:?}",
        rep.issues
    );

    let raw_cfb = std::fs::read(&tmp_path).unwrap();
    // OLE2 CFB v3: bytes 40..44 (num_dir_sectors) == 0
    assert_eq!(&raw_cfb[40..44], &[0, 0, 0, 0]);

    let reloaded = load_file(&tmp_path).unwrap();
    let _ = std::fs::remove_file(&tmp_path);

    // 1. Global monotonic TagIDs: Element 1 Left 1..4, Right 5..8; Element 2 Left 9..11, Right 12..14
    let mut prev_tag = 0;
    for el in &reloaded.elements {
        assert_eq!(el.left_lines.len(), el.right_lines.len());
        for (l, r) in el.left_lines.iter().zip(el.right_lines.iter()) {
            assert_eq!(l.guid_id, r.guid_id, "Mirrored pair must share GuidId");
        }
        for side_lines in [&el.left_lines, &el.right_lines] {
            for l in side_lines {
                assert!(
                    l.tag_id > prev_tag,
                    "TagIDs must be globally strictly increasing across file ({} <= {})",
                    l.tag_id,
                    prev_tag
                );
                prev_tag = l.tag_id;
            }
        }
    }
    assert_eq!(reloaded.header.last_line_tag_id, Some(prev_tag));
    assert!(
        reloaded.header.last_point_tag_id.unwrap_or(0) >= 7,
        "LastPunkteTagId must be >= max PunktTagId"
    );

    // 2. [Mindern], [Zunehmen], [Abketteln] never serialized without [ModuleArt]
    let txt = serialize_form_text(&reloaded);
    assert!(!txt.contains("EingabeFormat = Maschen"));
    assert!(!txt.contains("EingabeDisplayFormat = cm"));
    for sec in ["[Mindern]\r\n", "[Zunehmen]\r\n", "[Abketteln]\r\n"] {
        for (idx, _) in txt.match_indices(sec) {
            let after = &txt[idx + sec.len()..];
            let next_sec_pos = after.find('[').expect("must have following section");
            let next_sec = &after[next_sec_pos..];
            assert!(
                next_sec.starts_with("[ModuleArt] ="),
                "{sec} must contain at least one [ModuleArt] child, found: {}",
                &next_sec[..next_sec.len().min(40)]
            );
        }
    }
}

#[test]
fn test_for_all_structures_full_needle_curve_widths() {
    use stoll_kalip_editoru::math::{
        apply_curve_to_line, extract_curve_module_widths, generate_curve_steps,
        recalc_line_from_stitches_and_rows, resolve_curve_module_widths, CurveGenParams,
    };
    use stoll_kalip_editoru::model::{
        CurveForm, FadeOutProps, FormHeader, LineFunction, LineSegment, ModuleAssignment,
        NarrowingProps, WideningProps,
    };

    let hdr = FormHeader::default();
    // 1. Narrowing with FuerAlleStrickarten = 1 (Full needle = width 1) while Single jersey (0) = width 6
    let mut line = LineSegment {
        rows: 472,
        stitches: 52,
        function: LineFunction::Narrowing,
        narrowing: Some(NarrowingProps {
            for_all_structures: 1,
            modules: vec![
                ModuleAssignment { module_art_id: 0, width: 6, ..Default::default() },
                ModuleAssignment { module_art_id: 1, width: 1, ..Default::default() },
            ],
            ..Default::default()
        }),
        widening: Some(WideningProps {
            for_all_structures: 1,
            modules: vec![
                ModuleAssignment { module_art_id: 0, width: 4, ..Default::default() },
                ModuleAssignment { module_art_id: 1, width: 2, ..Default::default() },
            ],
            ..Default::default()
        }),
        fade_out: Some(FadeOutProps {
            for_all_structures: 1,
            modules: vec![
                ModuleAssignment { module_art_id: 0, width: 6, ..Default::default() },
                ModuleAssignment { module_art_id: 1, width: 1, ..Default::default() },
            ],
            ..Default::default()
        }),
        ..Default::default()
    };

    assert_eq!(extract_curve_module_widths(&line), (1, 0, 1));
    assert_eq!(resolve_curve_module_widths(&line, 6, 1, 0), (1, 0, 1));

    // Attach J-curve with width 1 and resize in main grid -> must stay 1, never revert to 6
    let steps = generate_curve_steps(&CurveGenParams {
        curve_form: CurveForm::JCurve,
        total_dx: 52,
        total_dy: 472,
        step_x: 1,
        narrowing_width: 1,
        fade_out_width: 1,
        ..Default::default()
    });
    apply_curve_to_line(&mut line, &hdr, CurveForm::JCurve, steps);
    line.rows = 480;
    recalc_line_from_stitches_and_rows(&mut line, &hdr);
    let csteps = &line.curve.as_ref().unwrap().steps;
    assert!(!csteps.is_empty());
    assert!(csteps.iter().all(|s| s.narrowing_width == 1), "narrowing_width reverted: {csteps:?}");
    assert!(csteps.iter().all(|s| s.fade_out_width == 1), "fade_out_width reverted: {csteps:?}");

    // 2. Widening with FuerAlleStrickarten = 1 (width 2 vs single jersey width 4)
    line.function = LineFunction::Widening;
    assert_eq!(extract_curve_module_widths(&line), (0, 2, 1));
}

#[test]
fn test_unmirrored_tiktak_closing_line_closes_independently_per_side() {
    use stoll_kalip_editoru::math::{add_element, auto_sync_closing_line_for_side};
    use stoll_kalip_editoru::model::{ElementType, FormDocument, LineSegment, LineSide};

    let mut doc = FormDocument::new_default_template();
    let idx = add_element(&mut doc, ElementType::Gore, None);
    let el = &mut doc.elements[idx];
    el.mirrored = false;
    el.offset_x_stitches = 119.0;
    el.left_lines = vec![
        LineSegment { index: 1, tag_id: 1, rows: 1, stitches: 0, ..Default::default() },
        LineSegment { index: 2, tag_id: 2, rows: 24, stitches: 41, ..Default::default() },
        LineSegment { index: 3, tag_id: 3, rows: 2, stitches: 0, ..Default::default() },
        LineSegment { index: 4, tag_id: 4, rows: 0, stitches: 0, default_widening: 1, ..Default::default() },
    ];
    el.right_lines = vec![
        LineSegment { index: 1, tag_id: 5, rows: 24, stitches: -41, ..Default::default() },
        LineSegment { index: 2, tag_id: 6, rows: 2, stitches: 0, ..Default::default() },
        LineSegment { index: 3, tag_id: 7, rows: 0, stitches: 0, default_widening: 1, ..Default::default() },
    ];

    auto_sync_closing_line_for_side(&mut doc, idx, LineSide::Left);
    auto_sync_closing_line_for_side(&mut doc, idx, LineSide::Right);

    assert_eq!(doc.elements[idx].left_lines[3].stitches, -41);
    assert_eq!(doc.elements[idx].right_lines[2].stitches, 41);
}

#[test]
fn test_curve_row_multiple_and_formula_matrix_exact_closure() {
    use stoll_kalip_editoru::math::{
        curve_steps_sum_slice, generate_curve_steps_with_row_multiple, CourseParityMode,
        CurveGenParams, CurveStepDrive,
    };
    use stoll_kalip_editoru::model::CurveForm;

    // Exact regression reported by user: 472 x 52 J-curve with May Katı = 3, Min May = 3
    let exact_params = CurveGenParams {
        curve_form: CurveForm::JCurve,
        total_dx: 52,
        total_dy: 472,
        step_x: 1,
        step_y: 8,
        narrowing_width: 1,
        widening_width: 1,
        fade_out_width: 0,
        parity_mode: CourseParityMode::Any,
        step_drive: CurveStepDrive::ByWidth,
        reverse_j: false,
        min_step_height: 3,
        j_depth: 0,
        control_points: Vec::new(),
    };
    let (steps, rem) = generate_curve_steps_with_row_multiple(&exact_params, 3);
    assert_eq!(rem, 1);
    assert_eq!(curve_steps_sum_slice(&steps), (52, 472));

    // Broad matrix across forms, row multiples, min heights, drives, and dimensions
    let dims = [
        (52, 472),
        (-52, 472),
        (20, 50),
        (34, 438),
        (48, 558),
        (28, 90),
        (17, 103),
        (7, 5),
        (15, 2),
        (40, 121),
    ];
    let forms = [
        (CurveForm::Line, false),
        (CurveForm::JCurve, false),
        (CurveForm::JCurve, true),
        (CurveForm::SCurve, false),
        (CurveForm::Step, false),
    ];
    for &(dx, dy) in &dims {
        for &(form, rev_j) in &forms {
            for &mult in &[1, 2, 3, 4, 5, 6, 7] {
                for &min_h in &[0, 2, 3] {
                    for &drive in &[CurveStepDrive::ByWidth, CurveStepDrive::ByHeight] {
                        let parity = if mult == 2 {
                            CourseParityMode::EvenCourses
                        } else {
                            CourseParityMode::Any
                        };
                        let params = CurveGenParams {
                            curve_form: form,
                            total_dx: dx,
                            total_dy: dy,
                            step_x: 1,
                            step_y: 6,
                            narrowing_width: 1,
                            widening_width: 1,
                            fade_out_width: 0,
                            parity_mode: parity,
                            step_drive: drive,
                            reverse_j: rev_j,
                            min_step_height: min_h,
                            j_depth: 0,
                            control_points: Vec::new(),
                        };
                        let (st, _) = generate_curve_steps_with_row_multiple(&params, mult);
                        let (sx, sy) = curve_steps_sum_slice(&st);
                        assert_eq!(
                            (sx, sy),
                            (dx, dy),
                            "Mismatch for dx={dx}, dy={dy}, form={form:?}, rev_j={rev_j}, mult={mult}, min_h={min_h}, drive={drive:?}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn test_kw_funktion_9_roundtrip_and_duplicate_subsection_dedup() {
    let mut text = String::new();
    text.push_str("[Form] = 0\r\n");
    text.push_str("Name = KWTest\r\n");
    text.push_str("Version = M1 SHX-Version 0.36\r\n");
    text.push_str("SchnittArt = 0\r\n");
    text.push_str("EingabeFormat = Raster\r\n");
    text.push_str("MaschenDichteX = 30.00\r\n");
    text.push_str("MaschenDichteY = 30.00\r\n");
    text.push_str("[Element] = 1\r\n");
    text.push_str("ArtTagId = 1\r\n");
    text.push_str("Gespiegelt = 0\r\n");
    text.push_str("[LinienLinks]\r\n");
    text.push_str("[Kante] = 1\r\n");
    text.push_str("TagID = 1\r\n");
    text.push_str("Breite = 0.00\r\n");
    text.push_str("Höhe = 66.67\r\n");
    text.push_str("NadelZahl = 0\r\n");
    text.push_str("Reihen = 32\r\n");
    text.push_str("Funktion = 9\r\n");
    text.push_str("[Ausblenden]\r\n");
    text.push_str("ModulFarbeVerwenden = nein\r\n");
    text.push_str("FuerAlleStrickarten = 0\r\n");
    text.push_str("OffsetX = 0\r\n");
    text.push_str("FillOffsetX = 0\r\n");
    text.push_str("FillOffsetY = 0\r\n");
    text.push_str("[Ausblenden]\r\n");
    text.push_str("ModulFarbeVerwenden = nein\r\n");
    text.push_str("FuerAlleStrickarten = 0\r\n");
    text.push_str("OffsetX = 0\r\n");
    text.push_str("FillOffsetX = 0\r\n");
    text.push_str("FillOffsetY = 0\r\n");
    text.push_str("[LinienRechts]\r\n");

    let doc = stoll_kalip_editoru::io::parser::parse_form_text(
        &text,
        stoll_kalip_editoru::model::OlePreservedStreams::default(),
    )
    .expect("parse KW Funktion=9");
    assert_eq!(
        doc.elements[0].left_lines[0].function,
        LineFunction::ConnectionPoint
    );
    let out = serialize_form_text(&doc);
    assert!(
        out.contains("Funktion = 9"),
        "Funktion = 9 must be preserved verbatim on save:\n{out}"
    );
    assert_eq!(
        out.matches("[Ausblenden]").count(),
        1,
        "Duplicate [Ausblenden] must not be emitted twice:\n{out}"
    );
}

#[test]
fn test_real_stoll_corpus_roundtrip_all_files() {
    let root = Path::new(r"D:\Stoll\M1plus\8.0.010");
    if !root.exists() {
        return;
    }

    fn walk(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
        if let Ok(entries) = std::fs::read_dir(dir) {
            for e in entries.flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, out);
                } else if p
                    .extension()
                    .and_then(|s| s.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("shp") || ext.eq_ignore_ascii_case("shv"))
                {
                    out.push(p);
                }
            }
        }
    }

    let mut files = Vec::new();
    walk(root, &mut files);
    files.sort();
    assert!(!files.is_empty(), "Expected Stoll .shp/.shv files under {:?}", root);

    let mut ok_count = 0usize;
    let mut fn9_count = 0usize;
    let mut errors = Vec::new();

    for path in &files {
        let bytes = match std::fs::read(path) {
            Ok(b) => b,
            Err(e) => {
                errors.push(format!("{}: read error: {e}", path.display()));
                continue;
            }
        };
        let doc = match load_from_bytes(&bytes) {
            Ok(d) => d,
            Err(e) => {
                errors.push(format!("{}: load error: {e}", path.display()));
                continue;
            }
        };
        let fn9_before: usize = doc
            .elements
            .iter()
            .flat_map(|el| el.left_lines.iter().chain(el.right_lines.iter()))
            .filter(|l| l.function == LineFunction::ConnectionPoint)
            .count();
        fn9_count += fn9_before;

        let saved = match save_to_bytes(&doc) {
            Ok(b) => b,
            Err(e) => {
                errors.push(format!("{}: save error: {e}", path.display()));
                continue;
            }
        };
        let reloaded = match load_from_bytes(&saved) {
            Ok(d) => d,
            Err(e) => {
                errors.push(format!("{}: reload error: {e}", path.display()));
                continue;
            }
        };
        let fn9_after: usize = reloaded
            .elements
            .iter()
            .flat_map(|el| el.left_lines.iter().chain(el.right_lines.iter()))
            .filter(|l| l.function == LineFunction::ConnectionPoint)
            .count();
        if fn9_before != fn9_after {
            errors.push(format!(
                "{}: Funktion=9 count changed {fn9_before} -> {fn9_after}",
                path.display()
            ));
        }
        ok_count += 1;
    }

    assert!(
        errors.is_empty(),
        "Stoll corpus roundtrip errors ({}/{} ok):\n{}",
        ok_count,
        files.len(),
        errors.join("\n")
    );
    assert!(ok_count >= 400, "Expected >=400 corpus files, got {ok_count}");
    assert!(fn9_count > 0, "Expected real K&W Funktion=9 lines in corpus");
}

#[test]
fn test_v117_to_v190_full_feature_verification() {
    use stoll_kalip_editoru::math::{
        apply_standard_preset_to_line, can_use_doubling_margins, compose_comment_with_np_names,
        duplicate_element, extract_np_names, sync_np_name_across_matching_lines,
        transliterate_turkish_to_ascii, visible_line_comment,
    };
    use stoll_kalip_editoru::model::{
        DoublingMultiple, DoublingRacking, DoublingSettings, FadeOutProps, ModuleAssignment,
        NarrowingProps,
    };

    // 1. Turkish transliteration + NP name sync across matching (NP index, value) lines + .shp roundtrip
    assert_eq!(
        transliterate_turkish_to_ascii("Reglan örgü çığışÜÖÇĞŞİ"),
        "Reglan orgu cigisUOCGSI"
    );
    let mut doc = FormDocument::new_default_template();
    let _ = append_line(&mut doc, 0, LineSide::Left);
    let _ = append_line(&mut doc, 0, LineSide::Left);
    let _ = append_line(&mut doc, 0, LineSide::Left);
    // Row 1 and Row 2 both use NP9 = 12.7 with old name "Kenar yan NPJ"
    for r in [1usize, 2usize] {
        let l = &mut doc.elements[0].left_lines[r];
        l.rows = 40;
        l.stitches = 0;
        l.ml_np_front_index = 9;
        l.ml_np_front = 1270;
        l.ml_width = 10;
        l.comment = compose_comment_with_np_names("CMS >6<", "Kenar yan NPJ", "");
    }
    sync_mirrored_right_lines(&mut doc, 0);
    // User renames NP9 on Row 1 to "reglan örgü ayarı" -> Row 2 and Right side must sync automatically!
    sync_np_name_across_matching_lines(&mut doc, 9, 1270, "reglan örgü ayarı");
    for r in [1usize, 2usize] {
        let (vis_l, f_l, _) = extract_np_names(&doc.elements[0].left_lines[r].comment);
        let (vis_r, f_r, _) = extract_np_names(&doc.elements[0].right_lines[r].comment);
        assert_eq!(vis_l, "CMS >6<");
        assert_eq!(vis_r, "CMS >6<");
        assert_eq!(f_l, "reglan orgu ayari");
        assert_eq!(f_r, "reglan orgu ayari");
        assert_eq!(visible_line_comment(&doc.elements[0].left_lines[r].comment), "CMS >6<");
    }
    // Roundtrip through full .shp serializer/parser
    let text = serialize_form_text(&doc);
    let reloaded = stoll_kalip_editoru::io::parser::parse_form_text(&text, Default::default()).unwrap();
    let (vis_rt, f_rt, _) = extract_np_names(&reloaded.elements[0].left_lines[2].comment);
    assert_eq!(vis_rt, "CMS >6<");
    assert_eq!(f_rt, "reglan orgu ayari");
    assert_eq!(reloaded.elements[0].left_lines[2].ml_np_front_index, 9);
    assert_eq!(reloaded.elements[0].left_lines[2].ml_np_front, 1270);
    assert_eq!(reloaded.elements[0].left_lines[2].ml_width, 10);

    // 2. apply_standard_preset_to_line preserves target visible comment while adopting NP names
    let mut dst = LineSegment::default();
    dst.comment = "Hedef satır notu".to_string();
    apply_standard_preset_to_line(&mut dst, &doc.elements[0].left_lines[1]);
    let (d_vis, d_f, _) = extract_np_names(&dst.comment);
    assert_eq!(d_vis, "Hedef satır notu");
    assert_eq!(d_f, "reglan orgu ayari");
    assert_eq!(dst.ml_np_front_index, 9);

    // 3. Soldan/Sağdan margins allowed even when [Ausblenden] already has default [ModuleArt]
    let mut dbl_line = LineSegment::default();
    dbl_line.function = LineFunction::Narrowing;
    let mut nr = NarrowingProps::default();
    nr.stitch_count = DoublingSettings {
        racking: DoublingRacking::Auto1,
        multiple: DoublingMultiple::Even,
        center_out: true,
        shift: 1,
    }
    .encode_to_stitch_count();
    let mut ma = ModuleAssignment::default();
    ma.fair_isle_status = 1;
    nr.modules.push(ma);
    dbl_line.narrowing = Some(nr);
    let mut fo = FadeOutProps::default();
    fo.modules.push(ModuleAssignment::default());
    fo.offset_x = DoublingSettings::pack_margins(11, 14);
    dbl_line.fade_out = Some(fo);
    assert!(can_use_doubling_margins(&dbl_line));
    assert_eq!(
        DoublingSettings::unpack_margins(dbl_line.fade_out.as_ref().unwrap().offset_x),
        (11, 14)
    );

    // 4. Duplicate element refuses BasicShape (0), allows Neckline
    assert!(duplicate_element(&mut doc, 0).is_none());
    let neck_idx = add_element(&mut doc, ElementType::Neckline, None);
    let dup_idx = duplicate_element(&mut doc, neck_idx);
    assert!(dup_idx.is_some());
}

#[test]
fn v2_audit_regression_explicit_fadeout_zero_vneck_validation_and_meta() {
    use stoll_kalip_editoru::math::{
        clear_doubling_margins_always, resolve_curve_module_widths, sync_curve_fade_out_width,
        validate_document,
    };
    use stoll_kalip_editoru::model::{
        compute_curve_steps_hash, CurveData, CurveEditorMeta, CurveStep, FadeOutProps,
        ModuleAssignment, PointEntry, PointOffset,
    };

    // 1. Explicit [Ausblenden] Breite = 0 (like Yeni2.shp rows 5 & 8) must NOT fall back to 1
    let mut curve_line = LineSegment {
        function: LineFunction::FadeOut,
        stitches: -10,
        rows: 20,
        fade_out: Some(FadeOutProps {
            no_auto_fade_out: false,
            for_all_structures: 0,
            modules: vec![
                ModuleAssignment {
                    module_art_id: 0,
                    width: 0,
                    ..ModuleAssignment::default()
                },
                ModuleAssignment {
                    module_art_id: 1,
                    width: 1,
                    ..ModuleAssignment::default()
                },
            ],
            ..FadeOutProps::default()
        }),
        curve: Some(CurveData {
            function: 3,
            steps: vec![CurveStep {
                index: 1,
                step_width: -2,
                step_height: 4,
                fade_out_width: 1,
                factor: 5,
                ..CurveStep::default()
            }],
            ..CurveData::default()
        }),
        ..Default::default()
    };
    assert_eq!(resolve_curve_module_widths(&curve_line, 6, 1, 1), (0, 0, 0));
    sync_curve_fade_out_width(&mut curve_line);
    assert_eq!(curve_line.curve.as_ref().unwrap().steps[0].fade_out_width, 0);

    // 2. clear_doubling_margins_always cleans offset_x even AFTER leaving NarrowingMulti
    let mut dbl = LineSegment {
        function: LineFunction::Narrowing,
        fade_out: Some(FadeOutProps {
            offset_x: 0x0503,
            modules: vec![ModuleAssignment::default()],
            ..FadeOutProps::default()
        }),
        ..Default::default()
    };
    clear_doubling_margins_always(&mut dbl);
    assert_eq!(dbl.fade_out.as_ref().unwrap().offset_x, 0);

    // 3. Mirrored V-neck (punkt_art_tag_id == 3) shares positive PunktTagId & keeps Right modules empty
    let mut doc = FormDocument::new_default_template();
    let _ = append_line(&mut doc, 0, LineSide::Left);
    let _ = append_line(&mut doc, 0, LineSide::Left);
    doc.elements[0].left_lines[1].rows = 30;
    doc.elements[0].left_lines[1].stitches = 10;
    doc.elements[0].left_lines[1].points.push(PointEntry {
        index: 0,
        punkt_tag_id: 0, // unallocated initially!
        punkt_art_tag_id: 3,
        offsets: vec![PointOffset {
            index: 0,
            x: 2,
            y: 0,
            raw: Default::default(),
        }],
        modules: vec![ModuleAssignment {
            module_art_id: 0,
            id: "{AAAAAAAA-AAAA-AAAA-AAAA-AAAAAAAAAAAA}".to_string(),
            ..ModuleAssignment::default()
        }],
        ..Default::default()
    });
    sync_mirrored_right_lines(&mut doc, 0);
    let lp_tid = doc.elements[0].left_lines[1].points[0].punkt_tag_id;
    let rp = &doc.elements[0].right_lines[1].points[0];
    assert!(lp_tid > 0);
    assert_eq!(rp.punkt_tag_id, lp_tid);
    assert!(rp.modules.is_empty());
    assert_eq!(rp.offsets[0].x, -2);

    // 4. Negative Boy is permitted in Stoll and emits a Warning (not a save-time Error)
    doc.elements[0].left_lines[1].rows = -10;
    doc.elements[0].left_lines[1].height_mm = -20.0;
    let rep_neg = validate_document(&doc);
    assert!(rep_neg.errors().all(|i| !i.message.contains("Negatif boy")));
    assert!(rep_neg.issues.iter().any(|i| i.severity == stoll_kalip_editoru::math::ValidationSeverity::Warning && i.message.contains("Negatif boy")));

    // 4b. apply_standard_preset_to_line preserves Reglan M doubling settings & margins when preset isn't doubling
    let mut dbl_line = LineSegment::default();
    dbl_line.function = LineFunction::NarrowingMulti;
    dbl_line.user_set_function = true;
    dbl_line.narrowing = Some(NarrowingProps {
        stitch_count: 34, // Auto1, Odd, spread=1, shift=0
        modules: vec![ModuleAssignment {
            module_art_id: 0,
            fair_isle_status: 1,
            width: 6,
            ..Default::default()
        }],
        ..Default::default()
    });
    dbl_line.fade_out = Some(FadeOutProps {
        offset_x: stoll_kalip_editoru::model::DoublingSettings::pack_margins(8, 10),
        ..Default::default()
    });
    let plain_preset = LineSegment {
        function: LineFunction::None,
        fade_out: Some(FadeOutProps {
            offset_x: 0,
            modules: vec![ModuleAssignment {
                module_art_id: 0,
                width: 4,
                ..Default::default()
            }],
            ..Default::default()
        }),
        ..Default::default()
    };
    apply_standard_preset_to_line(&mut dbl_line, &plain_preset);
    assert_eq!(dbl_line.function, LineFunction::NarrowingMulti);
    assert_eq!(dbl_line.narrowing.as_ref().unwrap().stitch_count, 34);
    assert_eq!(
        dbl_line.fade_out.as_ref().unwrap().offset_x,
        stoll_kalip_editoru::model::DoublingSettings::pack_margins(8, 10)
    );
    assert_eq!(dbl_line.fade_out.as_ref().unwrap().modules[0].width, 4);

    // 5. Empty secondary element skipped in serialized Form also skips/renumbers meta E{ser_ei}
    let empty_idx = add_element(&mut doc, ElementType::Neckline, None);
    doc.elements[empty_idx].left_lines.clear();
    doc.elements[empty_idx].right_lines.clear();
    doc.elements[empty_idx].left_points.clear();
    doc.elements[empty_idx].right_points.clear();
    let arm_idx = add_element(&mut doc, ElementType::Armhole, None);
    let _ = append_line(&mut doc, arm_idx, LineSide::Left);
    let steps = vec![CurveStep {
        index: 1,
        tag_id: 1,
        step_width: -1,
        step_height: 2,
        factor: 1,
        ..Default::default()
    }];
    let hash = compute_curve_steps_hash(&steps);
    doc.elements[arm_idx].left_lines[0].curve = Some(CurveData {
        function: 3,
        steps,
        ..Default::default()
    });
    doc.elements[arm_idx].left_lines[0].curve_meta = Some(CurveEditorMeta {
        form: CurveForm::UserCurve,
        reverse_j: false,
        drive_by_height: false,
        step_x_mag: 1,
        step_y_mag: 2,
        even_courses: false,
        row_multiple: 1,
        single_system: false,
        min_step_height: 1,
        j_depth: 50,
        control_points: Vec::new(),
        steps_hash: hash,
    });
    let ole_bytes = save_to_bytes(&doc).unwrap();
    let reloaded = load_from_bytes(&ole_bytes).unwrap();
    assert_eq!(reloaded.elements.len(), 2);
    assert!(reloaded.elements[1].left_lines[0].curve_meta.is_some());

    // Verify Yeni2.shp explicitly if present on developer desktop
    let yeni2_path = std::path::Path::new(r"C:\Users\gokha\Desktop\dabling\test\Yeni2.shp");
    if yeni2_path.is_file() {
        let yeni2 = load_file(yeni2_path).unwrap();
        for row_idx in [4usize, 7usize] {
            if let Some(l) = yeni2.elements[0].left_lines.get(row_idx) {
                assert_eq!(resolve_curve_module_widths(l, 6, 1, 1).2, 0);
            }
        }
    }
}
