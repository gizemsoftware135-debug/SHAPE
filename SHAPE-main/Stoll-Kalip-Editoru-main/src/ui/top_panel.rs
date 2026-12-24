use egui::{vec2, Align, Color32, CornerRadius, Frame, Layout, Margin, Sense, Stroke, Ui};

use stoll_kalip_editoru::catalog::StollCatalog;
use stoll_kalip_editoru::i18n::{is_en, tr_en};
use stoll_kalip_editoru::math::{rows_to_mm, stitches_to_mm, DocumentGeometry};
use stoll_kalip_editoru::model::{DisplayUnit, FormDocument, LineSide, UndoStack};

use crate::ui::icons::{paint_icon, IconKind};
use crate::ui::theme::{
    bold_font, colors, cycle_combo_on_wheel, regular_font, studio_card_frame, win32_button,
    win32_checkbox, win32_combo_scope, win32_group_box_on, win32_input_frame,
    win32_numeric_text_edit, win32_radio,
};
use crate::ui::{
    shape_cut_type_label_tr, show_modal_backdrop, show_studio_modal_window, AppAction, UiState,
    SHAPE_CUT_TYPES,
};

/// Compact `Boy (May)` (LEFT) and `En (İğne)` (RIGHT) summary strip at the top of the Right Pane.
/// Displays single-row start/end/delta or clean `Seçili satırlar (N)` totals when multiple rows are selected.
pub fn show_summary_strip(
    ui: &mut Ui,
    doc: &FormDocument,
    geom: &DocumentGeometry,
    state: &mut UiState,
    actions: &mut Vec<AppAction>,
) {
    let mirrored = doc
        .elements
        .get(state.selected_elem)
        .map(|e| e.mirrored)
        .unwrap_or(true);
    let side = if mirrored {
        LineSide::Left
    } else {
        state.active_table_side
    };
    let x_sign = doc
        .elements
        .get(state.selected_elem)
        .map(|el| crate::ui::grid_table::knitting_x_sign_for_element(state.sign_mode, side, el))
        .unwrap_or_else(|| {
            crate::ui::grid_table::knitting_x_sign(
                state.sign_mode,
                side,
                stoll_kalip_editoru::model::ElementType::BasicShape,
            )
        });

    enum SummaryData {
        Empty,
        Single {
            no_lbl: String,
            sy_s: String,
            ey_s: String,
            dy_s: String,
            sy_cm: String,
            ey_cm: String,
            dy_cm: String,
            sx_s: String,
            ex_s: String,
            dx_s: String,
            sx_cm: String,
            ex_cm: String,
            dx_cm: String,
        },
        Multi {
            count: usize,
            dy_s: String,
            dy_cm: String,
            dx_s: String,
            dx_cm: String,
        },
    }

    let data = if state.table_mode.is_markers() {
        doc.elements
            .get(state.selected_elem)
            .and_then(|el| {
                let pts = match side {
                    LineSide::Left => &el.left_points,
                    LineSide::Right => &el.right_points,
                };
                if pts.is_empty() {
                    return None;
                }
                let mut rows = state.selected_rows.clone();
                if rows.is_empty() {
                    if let Some((r, _)) = state.focused_cell {
                        rows.push(r);
                    }
                }
                rows.retain(|&r| r < pts.len());
                rows.sort_unstable();
                rows.dedup();
                if rows.is_empty() {
                    return None;
                }
                if rows.len() > 1 {
                    let mut sum_x = 0i32;
                    let mut sum_y = 0i32;
                    for &r in &rows {
                        if let Some(o) = pts[r].offsets.first() {
                            sum_x += o.x;
                            sum_y += o.y;
                        }
                    }
                    let dy_cm = rows_to_mm(sum_y, &doc.header) / 10.0;
                    let dx_cm = stitches_to_mm(sum_x, &doc.header) / 10.0;
                    Some(SummaryData::Multi {
                        count: rows.len(),
                        dy_s: sum_y.to_string(),
                        dy_cm: format!("{dy_cm:.1}"),
                        dx_s: sum_x.to_string(),
                        dx_cm: format!("{dx_cm:.1}"),
                    })
                } else {
                    let r = rows[0];
                    let (x0, y0) = pts[r].offsets.first().map(|o| (o.x, o.y)).unwrap_or((0, 0));
                    let sx = stitches_to_mm(x0, &doc.header) / 10.0;
                    let sy = rows_to_mm(y0, &doc.header) / 10.0;
                    Some(SummaryData::Single {
                        no_lbl: format!("#{}", r + 1),
                        sy_s: "0".to_string(),
                        ey_s: y0.to_string(),
                        dy_s: y0.to_string(),
                        sy_cm: "0.0".to_string(),
                        ey_cm: format!("{sy:.1}"),
                        dy_cm: format!("{sy:.1}"),
                        sx_s: "0".to_string(),
                        ex_s: x0.to_string(),
                        dx_s: x0.to_string(),
                        sx_cm: "0.0".to_string(),
                        ex_cm: format!("{sx:.1}"),
                        dx_cm: format!("{sx:.1}"),
                    })
                }
            })
            .unwrap_or(SummaryData::Empty)
    } else {
        geom.elements
            .get(state.selected_elem)
            .and_then(|eg| {
                let segs = match side {
                    LineSide::Left => &eg.left_segments,
                    LineSide::Right => {
                        if !eg.right_segments.is_empty() || !mirrored {
                            &eg.right_segments
                        } else {
                            &eg.left_segments
                        }
                    }
                };
                if segs.is_empty() {
                    return None;
                }
                let mut rows = state.selected_rows.clone();
                if rows.is_empty() {
                    if let Some((r, _)) = state.focused_cell {
                        rows.push(r);
                    }
                }
                rows.retain(|&r| r < segs.len());
                rows.sort_unstable();
                rows.dedup();
                if rows.is_empty() {
                    return None;
                }
                if rows.len() > 1 {
                    let mut sum_dx = 0i32;
                    let mut sum_dy = 0i32;
                    let mut sum_dx_mm = 0.0_f64;
                    let mut sum_dy_mm = 0.0_f64;
                    for &r in &rows {
                        let s = &segs[r];
                        sum_dx += s.delta_st.0;
                        sum_dy += s.delta_st.1;
                        sum_dx_mm += s.end_mm.x - s.start_mm.x;
                        sum_dy_mm += s.end_mm.y - s.start_mm.y;
                    }
                    Some(SummaryData::Multi {
                        count: rows.len(),
                        dy_s: sum_dy.to_string(),
                        dy_cm: format!("{:.1}", sum_dy_mm / 10.0),
                        dx_s: (sum_dx * x_sign).to_string(),
                        dx_cm: format!("{:.1}", (sum_dx_mm * (x_sign as f64)) / 10.0),
                    })
                } else {
                    let r = rows[0];
                    let seg = &segs[r];
                    let sx = seg.start_mm.x / 10.0;
                    let ex = seg.end_mm.x / 10.0;
                    let sy = seg.start_mm.y / 10.0;
                    let ey = seg.end_mm.y / 10.0;
                    let dx_st_disp = seg.delta_st.0 * x_sign;
                    let dx_cm_disp = (ex - sx) * (x_sign as f64);
                    Some(SummaryData::Single {
                        no_lbl: format!("#{}", r + 1),
                        sy_s: seg.start_st.1.to_string(),
                        ey_s: seg.end_st.1.to_string(),
                        dy_s: seg.delta_st.1.to_string(),
                        sy_cm: format!("{sy:.1}"),
                        ey_cm: format!("{ey:.1}"),
                        dy_cm: format!("{:.1}", ey - sy),
                        sx_s: seg.start_st.0.to_string(),
                        ex_s: seg.end_st.0.to_string(),
                        dx_s: dx_st_disp.to_string(),
                        sx_cm: format!("{sx:.1}"),
                        ex_cm: format!("{ex:.1}"),
                        dx_cm: format!("{dx_cm_disp:.1}"),
                    })
                }
            })
            .unwrap_or(SummaryData::Empty)
    };

    let avail_w = ui.available_width();
    let scale = (1.0 + ((avail_w - 560.0) / 560.0).max(0.0) * 0.24).clamp(1.0, 1.24);
    let side_lbl = match side {
        LineSide::Left => tr_en("Sol", "Left"),
        LineSide::Right => tr_en("Sağ", "Right"),
    };
    let rows_u = tr_en("may", "rows");
    let sts_u = tr_en("iğne", "sts");

    studio_card_frame()
        .inner_margin(Margin::symmetric(
            (10.0 * scale).round() as i8,
            (5.0 * scale).round() as i8,
        ))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let inner_w = ui.available_width();
            let show_cm = doc.header.density_x > 0.0 && doc.header.density_y > 0.0;
            let fmt_signed = |s: &str| -> String {
                let t = s.trim();
                if t.starts_with('-') || t.starts_with('+') || t == "0" || t == "0.0" {
                    t.to_string()
                } else {
                    format!("+{t}")
                }
            };
            let single_row = inner_w >= 760.0;
            let show_left_metrics = |ui: &mut Ui| {
                ui.spacing_mut().item_spacing = vec2(10.0 * scale, 4.0);

                match &data {
                    SummaryData::Empty => {
                        ui.label(
                            egui::RichText::new(format!("{side_lbl} —"))
                                .font(bold_font(11.5 * scale))
                                .color(colors::TEXT_SECONDARY),
                        );
                        summary_divider(ui, scale);
                        summary_metric_group(
                            ui,
                            IconKind::VerticalArrow,
                            tr_en("Boy:", "Height:"),
                            &format!("0 → 0 {rows_u}"),
                            &format!("(0 {rows_u})"),
                            if show_cm { "0.0 → 0.0 cm (0.0 cm)" } else { "" },
                            scale,
                        );
                        summary_divider(ui, scale);
                        summary_metric_group(
                            ui,
                            IconKind::HorizontalArrow,
                            tr_en("En:", "Width:"),
                            &format!("0 → 0 {sts_u}"),
                            &format!("(0 {sts_u})"),
                            if show_cm { "0.0 → 0.0 cm (0.0 cm)" } else { "" },
                            scale,
                        );
                    }
                    SummaryData::Single {
                        no_lbl,
                        sy_s,
                        ey_s,
                        dy_s,
                        sy_cm,
                        ey_cm,
                        dy_cm,
                        sx_s,
                        ex_s,
                        dx_s,
                        sx_cm,
                        ex_cm,
                        dx_cm,
                    } => {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 1.0 * scale;
                            ui.label(
                                egui::RichText::new(format!("{side_lbl} {no_lbl}"))
                                    .font(bold_font(11.5 * scale))
                                    .color(colors::WIN_BLUE),
                            );
                            ui.label(
                                egui::RichText::new(tr_en("Seçili satır", "Selected row"))
                                    .font(regular_font(9.5 * scale))
                                    .color(colors::TEXT_SECONDARY),
                            );
                        });
                        summary_divider(ui, scale);
                        let boy_cm_sub = if show_cm {
                            format!("{sy_cm} → {ey_cm} cm ({} cm)", fmt_signed(dy_cm))
                        } else {
                            String::new()
                        };
                        let en_cm_sub = if show_cm {
                            format!("{sx_cm} → {ex_cm} cm ({} cm)", fmt_signed(dx_cm))
                        } else {
                            String::new()
                        };
                        // Boy (May & cm) on the LEFT
                        summary_metric_group(
                            ui,
                            IconKind::VerticalArrow,
                            tr_en("Boy:", "Height:"),
                            &format!("{sy_s} → {ey_s} {rows_u}"),
                            &format!("({} {rows_u})", fmt_signed(dy_s)),
                            &boy_cm_sub,
                            scale,
                        );
                        summary_divider(ui, scale);
                        // En (İğne & cm) on the RIGHT
                        summary_metric_group(
                            ui,
                            IconKind::HorizontalArrow,
                            tr_en("En:", "Width:"),
                            &format!("{sx_s} → {ex_s} {sts_u}"),
                            &format!("({} {sts_u})", fmt_signed(dx_s)),
                            &en_cm_sub,
                            scale,
                        );
                    }
                    SummaryData::Multi {
                        count,
                        dy_s,
                        dy_cm,
                        dx_s,
                        dx_cm,
                    } => {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 1.0 * scale;
                            let multi_hdr = if is_en() {
                                format!("Selected rows ({count})")
                            } else {
                                format!("Seçili satırlar ({count})")
                            };
                            ui.label(
                                egui::RichText::new(multi_hdr)
                                    .font(bold_font(11.5 * scale))
                                    .color(colors::WIN_BLUE),
                            );
                            let total_sub = if is_en() {
                                format!("{side_lbl} total")
                            } else {
                                format!("{side_lbl} toplam")
                            };
                            ui.label(
                                egui::RichText::new(total_sub)
                                    .font(regular_font(9.5 * scale))
                                    .color(colors::TEXT_SECONDARY),
                            );
                        });
                        summary_divider(ui, scale);
                        let boy_multi_cm = if show_cm {
                            format!("{} cm", fmt_signed(dy_cm))
                        } else {
                            String::new()
                        };
                        let en_multi_cm = if show_cm {
                            format!("{} cm", fmt_signed(dx_cm))
                        } else {
                            String::new()
                        };
                        // Boy (May & cm) on the LEFT
                        summary_metric_group(
                            ui,
                            IconKind::VerticalArrow,
                            tr_en("Boy:", "Height:"),
                            tr_en("Toplam:", "Total:"),
                            &format!("{} {rows_u}", fmt_signed(dy_s)),
                            &boy_multi_cm,
                            scale,
                        );
                        summary_divider(ui, scale);
                        // En (İğne & cm) on the RIGHT
                        summary_metric_group(
                            ui,
                            IconKind::HorizontalArrow,
                            tr_en("En:", "Width:"),
                            tr_en("Toplam:", "Total:"),
                            &format!("{} {sts_u}", fmt_signed(dx_s)),
                            &en_multi_cm,
                            scale,
                        );
                    }
                }
            };

            let mut show_directives = |ui: &mut Ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let step_vals: Vec<i32> = (1..=20).collect();
                    let prev_vals = (
                        state.directive_narrowing,
                        state.directive_widening,
                        state.directive_height,
                    );

                    let boy_resp = win32_combo_scope(ui, |ui| {
                        egui::ComboBox::from_id_salt("summary_dir_height")
                            .width(38.0)
                            .selected_text(state.directive_height.to_string())
                            .show_ui(ui, |ui| {
                                for &v in &step_vals {
                                    ui.selectable_value(&mut state.directive_height, v, v.to_string());
                                }
                            })
                            .response
                    });
                    cycle_combo_on_wheel(ui, &boy_resp, &mut state.directive_height, &step_vals);
                    ui.label(
                        egui::RichText::new(tr_en("Boy:", "Height:"))
                            .font(regular_font(10.5 * scale))
                            .color(colors::TEXT_SECONDARY),
                    )
                    .on_hover_text(tr_en(
                        "Boy basamak katı (1=her sıra, 2=çift may vb.)",
                        "Height step multiple (1=every row, 2=even rows, etc.)",
                    ));

                    let wid_resp = win32_combo_scope(ui, |ui| {
                        egui::ComboBox::from_id_salt("summary_dir_widen")
                            .width(38.0)
                            .selected_text(state.directive_widening.to_string())
                            .show_ui(ui, |ui| {
                                for &v in &step_vals {
                                    ui.selectable_value(&mut state.directive_widening, v, v.to_string());
                                }
                            })
                            .response
                    });
                    cycle_combo_on_wheel(ui, &wid_resp, &mut state.directive_widening, &step_vals);
                    ui.label(
                        egui::RichText::new(tr_en("Artırma:", "Widening:"))
                            .font(regular_font(10.5 * scale))
                            .color(colors::TEXT_SECONDARY),
                    )
                    .on_hover_text(tr_en(
                        "Artırma satırlarında ilmek basamak adımı",
                        "Stitch step increment on widening rows",
                    ));

                    let nar_resp = win32_combo_scope(ui, |ui| {
                        egui::ComboBox::from_id_salt("summary_dir_narrow")
                            .width(38.0)
                            .selected_text(state.directive_narrowing.to_string())
                            .show_ui(ui, |ui| {
                                for &v in &step_vals {
                                    ui.selectable_value(&mut state.directive_narrowing, v, v.to_string());
                                }
                            })
                            .response
                    });
                    cycle_combo_on_wheel(ui, &nar_resp, &mut state.directive_narrowing, &step_vals);
                    ui.label(
                        egui::RichText::new(tr_en("Reglan:", "Narrowing:"))
                            .font(regular_font(10.5 * scale))
                            .color(colors::TEXT_SECONDARY),
                    )
                    .on_hover_text(tr_en(
                        "Reglan satırlarında ilmek basamak adımı",
                        "Stitch step increment on narrowing rows",
                    ));

                    if (
                        state.directive_narrowing,
                        state.directive_widening,
                        state.directive_height,
                    ) != prev_vals
                    {
                        actions.push(AppAction::ApplyDirectivesLive);
                    }

                    if single_row {
                        summary_divider(ui, scale);
                    }
                });
            };

            if single_row {
                ui.horizontal(|ui| {
                    let right_w = (if is_en() { 295.0 } else { 255.0 }) * scale;
                    let left_w = (inner_w - right_w - 8.0).max(160.0);
                    ui.allocate_ui_with_layout(
                        vec2(left_w, 34.0 * scale),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.set_clip_rect(ui.max_rect().intersect(ui.clip_rect()));
                            show_left_metrics(ui);
                        },
                    );
                    show_directives(ui);
                });
            } else {
                ui.horizontal_wrapped(|ui| {
                    show_left_metrics(ui);
                });
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.set_width(ui.available_width());
                    show_directives(ui);
                });
            }
        });
}

fn summary_metric_group(
    ui: &mut Ui,
    icon: IconKind,
    title: &str,
    range_st: &str,
    delta_st: &str,
    cm_line: &str,
    scale: f32,
) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 1.0 * scale;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0 * scale;
            inline_micro_icon(ui, icon, (13.0 * scale).round());
            ui.label(
                egui::RichText::new(title)
                    .font(bold_font(10.5 * scale))
                    .color(colors::TEXT_SECONDARY),
            );
            ui.label(
                egui::RichText::new(range_st)
                    .font(regular_font(11.0 * scale))
                    .color(colors::TEXT_BLACK),
            );
            ui.label(
                egui::RichText::new(delta_st)
                    .font(bold_font(10.5 * scale))
                    .color(colors::WIN_BLUE),
            );
        });
        ui.label(
            egui::RichText::new(cm_line)
                .font(regular_font(10.0 * scale))
                .color(colors::TEXT_SECONDARY),
        );
    });
}

fn summary_divider(ui: &mut Ui, scale: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(2.0, (28.0 * scale).round()), Sense::hover());
    ui.painter().line_segment(
        [
            egui::pos2(rect.center().x, rect.top() + 2.0),
            egui::pos2(rect.center().x, rect.bottom() - 2.0),
        ],
        Stroke::new(1.0_f32, colors::BORDER_LIGHT),
    );
}

/// Dedicated blocking warning modal (used when M1plus or old Stoll Shape Editor is open,
/// or when saving/applying a 2'li / 3'lü doubling line with an indivisible stitch count).
pub fn show_blocking_warning_modal(ctx: &egui::Context, state: &mut UiState) {
    let Some((title, body)) = state.blocking_warning_modal.clone() else {
        return;
    };
    let mut open = true;
    let mut close_clicked = false;
    show_modal_backdrop(ctx, "blocking_warning_modal_backdrop", false);
    show_studio_modal_window(
        ctx,
        egui::Id::new("blocking_warning_modal_win"),
        &title,
        &mut open,
        vec2(420.0, 145.0),
        true,
        false,
        false,
        |ui| {
            ui.spacing_mut().item_spacing.y = 10.0;
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new("⚠")
                        .font(bold_font(22.0))
                        .color(Color32::from_rgb(0xDC, 0x26, 0x26)),
                );
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(&body)
                            .font(regular_font(11.0))
                            .color(colors::TEXT_BLACK),
                    )
                    .wrap(),
                );
            });
            ui.add_space(4.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if win32_button(ui, tr_en("Tamam", "OK"), vec2(84.0, 24.0), true).clicked() {
                    close_clicked = true;
                }
            });
        },
    );
    if !open || close_clicked {
        state.blocking_warning_modal = None;
    }
}

/// Floating/modal `⚙ Kalıp Ayarları` window organized into 4 clean tabs:
/// 0: Genel | 1: Tablo & Şablon | 2: M1plus & Eklentiler | 3: Yedekleme.
pub fn show_settings_popover(
    ctx: &egui::Context,
    doc: &mut FormDocument,
    catalog: &StollCatalog,
    undo: &mut UndoStack,
    state: &mut UiState,
    actions: &mut Vec<AppAction>,
) {
    if !state.settings_popover_open {
        return;
    }
    if state.highlight_doubling_addon {
        state.settings_active_tab = 2;
    }

    let mut open = state.settings_popover_open;
    show_modal_backdrop(ctx, "settings_popover_backdrop", false);
    show_studio_modal_window(
        ctx,
        egui::Id::new("studio_settings_popover"),
        tr_en("Kalıp Ayarları", "Shape Settings"),
        &mut open,
        vec2(612.0, 488.0),
        true,
        true,
        false,
        |ui| {
            ui.spacing_mut().item_spacing.y = 7.0;

            // ── Top Tab Strip (4 clean tabs) ──
            let tabs = [
                tr_en("Genel", "General"),
                tr_en("Tablo & Şablon", "Table & Template"),
                tr_en("M1plus & Eklentiler", "M1plus & Add-ons"),
                tr_en("Yedekleme", "Backup"),
            ];
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for (idx, label) in tabs.iter().enumerate() {
                    let active = state.settings_active_tab == idx;
                    let fill = if active {
                        colors::WIN_BLUE
                    } else {
                        colors::CHROME_BG
                    };
                    let text_col = if active {
                        Color32::WHITE
                    } else {
                        colors::TEXT_BLACK
                    };
                    let btn = egui::Button::new(
                        egui::RichText::new(*label)
                            .font(if active {
                                bold_font(10.5)
                            } else {
                                regular_font(10.5)
                            })
                            .color(text_col),
                    )
                    .fill(fill)
                    .stroke(Stroke::new(
                        1.0_f32,
                        if active {
                            colors::WIN_BLUE
                        } else {
                            colors::BORDER_LIGHT
                        },
                    ))
                    .corner_radius(CornerRadius::same(4))
                    .min_size(vec2(105.0, 24.0));
                    if ui.add(btn).clicked() {
                        state.settings_active_tab = idx;
                        if idx != 2 {
                            state.highlight_doubling_addon = false;
                            state.scroll_to_doubling_addon = false;
                        }
                    }
                }
            });
            ui.separator();

            egui::ScrollArea::vertical()
                .id_salt("settings_popover_scroll")
                .auto_shrink([false, false])
                .min_scrolled_height(378.0)
                .max_height(378.0)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 8.0;

                    match state.settings_active_tab {
                        // ── TAB 0: Genel (Genel kesim verileri + Görünüm & Dil) ──
                        0 => {
                            ui.columns(2, |cols| {
                                cols[0].vertical(|ui| {
                                    ui.spacing_mut().item_spacing.y = 6.0;
                                    win32_group_box_on(
                                        ui,
                                        tr_en("Genel kesim verileri:", "General shape data:"),
                                        colors::CHROME_BG,
                                        |ui| {
                                            ui.spacing_mut().item_spacing.y = 4.0;

                                            ui.label(
                                                egui::RichText::new(tr_en("Tür:", "Type:"))
                                                    .font(regular_font(11.0)),
                                            );
                                            let cut_label =
                                                shape_cut_type_label_tr(doc.header.cut_type);
                                            let mut next_cut = doc.header.cut_type;
                                            let combo_resp = win32_combo_scope(ui, |ui| {
                                                egui::ComboBox::from_id_salt("settings_genel_tur")
                                                    .width(220.0)
                                                    .selected_text(cut_label)
                                                    .show_ui(ui, |ui| {
                                                        for &(id, _) in SHAPE_CUT_TYPES {
                                                            ui.selectable_value(
                                                                &mut next_cut,
                                                                id,
                                                                shape_cut_type_label_tr(id),
                                                            );
                                                        }
                                                    })
                                                    .response
                                            });
                                            let cut_ids: Vec<i32> =
                                                SHAPE_CUT_TYPES.iter().map(|&(id, _)| id).collect();
                                            cycle_combo_on_wheel(
                                                ui,
                                                &combo_resp,
                                                &mut next_cut,
                                                &cut_ids,
                                            );
                                            if next_cut != doc.header.cut_type {
                                                undo.push(tr_en("Kesim türü", "Shape type"), doc);
                                                doc.header.cut_type = next_cut;
                                                doc.dirty = true;
                                                actions.push(AppAction::CutTypeChanged);
                                            }

                                            ui.label(
                                                egui::RichText::new(tr_en(
                                                    "Yapılış tarihi:",
                                                    "Creation date:",
                                                ))
                                                .font(regular_font(11.0)),
                                            );
                                            let date_str =
                                                format_unix_timestamp(doc.header.created_timestamp);
                                            win32_input_frame(false).show(ui, |ui| {
                                                ui.set_min_width(214.0);
                                                ui.label(
                                                    egui::RichText::new(date_str)
                                                        .font(regular_font(10.5)),
                                                );
                                            });

                                            ui.label(
                                                egui::RichText::new(tr_en("Yorum:", "Comment:"))
                                                    .font(regular_font(11.0)),
                                            );
                                            let cmt_mem_id =
                                                ui.make_persistent_id("settings_doc_comment");
                                            let mut cmt_buf: String = ui
                                                .ctx()
                                                .data_mut(|d| d.get_temp::<String>(cmt_mem_id))
                                                .unwrap_or_else(|| doc.header.comment.clone());
                                            let mut cmt_resp_opt: Option<egui::Response> = None;
                                            win32_input_frame(true).show(ui, |ui| {
                                                let resp = ui.add(
                                                    egui::TextEdit::singleline(&mut cmt_buf)
                                                        .font(regular_font(11.0))
                                                        .frame(false)
                                                        .desired_width(212.0),
                                                );
                                                cmt_resp_opt = Some(resp);
                                            });
                                            if let Some(resp) = cmt_resp_opt {
                                                let enter = (resp.has_focus() || resp.lost_focus())
                                                    && ui.input(|i| i.key_pressed(egui::Key::Enter));
                                                let esc = (resp.has_focus() || resp.lost_focus())
                                                    && ui.input(|i| i.key_pressed(egui::Key::Escape));
                                                if esc {
                                                    ui.ctx().data_mut(|d| {
                                                        d.remove::<String>(cmt_mem_id)
                                                    });
                                                    resp.surrender_focus();
                                                } else if enter || resp.lost_focus() {
                                                    if cmt_buf != doc.header.comment {
                                                        undo.push(
                                                            tr_en("Kalıp yorumu", "Shape comment"),
                                                            doc,
                                                        );
                                                        doc.header.comment = cmt_buf;
                                                        doc.dirty = true;
                                                    }
                                                    ui.ctx().data_mut(|d| {
                                                        d.remove::<String>(cmt_mem_id)
                                                    });
                                                    if enter {
                                                        resp.surrender_focus();
                                                    }
                                                } else if resp.has_focus() {
                                                    ui.ctx().data_mut(|d| {
                                                        d.insert_temp(cmt_mem_id, cmt_buf)
                                                    });
                                                } else {
                                                    ui.ctx().data_mut(|d| {
                                                        d.remove::<String>(cmt_mem_id)
                                                    });
                                                }
                                            }

                                            ui.horizontal(|ui| {
                                                ui.spacing_mut().item_spacing.x = 12.0;
                                                ui.vertical(|ui| {
                                                    ui.spacing_mut().item_spacing.y = 4.0;
                                                    ui.label(
                                                        egui::RichText::new(tr_en(
                                                            "Giriş formatı:",
                                                            "Input format:",
                                                        ))
                                                        .font(regular_font(10.5)),
                                                    );
                                                    ui.add_enabled_ui(false, |ui| {
                                                        win32_combo_scope(ui, |ui| {
                                                            let in_lbl =
                                                                doc.header.input_format.label_tr();
                                                            egui::ComboBox::from_id_salt(
                                                                "settings_giris_formati",
                                                            )
                                                            .width(104.0)
                                                            .selected_text(in_lbl)
                                                            .show_ui(ui, |_| {});
                                                        });
                                                    });
                                                });
                                                ui.vertical(|ui| {
                                                    ui.spacing_mut().item_spacing.y = 4.0;
                                                    ui.label(
                                                        egui::RichText::new(tr_en(
                                                            "Görüntü (.shv):",
                                                            "Display (.shv):",
                                                        ))
                                                        .font(regular_font(10.5)),
                                                    )
                                                    .on_hover_text(tr_en(
                                                        "Yalnızca vektörel .shv kalıplarında ekrandaki uzunluk gösterim birimini belirler.",
                                                        "Sets the on-screen length display unit for vector .shv shapes only.",
                                                    ));
                                                    let mut next_unit = doc.header.display_unit;
                                                    let combo_resp = win32_combo_scope(ui, |ui| {
                                                        egui::ComboBox::from_id_salt(
                                                            "settings_goruntu_formati",
                                                        )
                                                        .width(102.0)
                                                        .selected_text(
                                                            doc.header.display_unit.label_tr(),
                                                        )
                                                        .show_ui(ui, |ui| {
                                                            ui.selectable_value(
                                                                &mut next_unit,
                                                                DisplayUnit::Mm,
                                                                "mm",
                                                            );
                                                            ui.selectable_value(
                                                                &mut next_unit,
                                                                DisplayUnit::Cm,
                                                                "cm",
                                                            );
                                                            ui.selectable_value(
                                                                &mut next_unit,
                                                                DisplayUnit::Inch,
                                                                tr_en("inç", "inch"),
                                                            );
                                                        })
                                                        .response
                                                    });
                                                    let unit_opts = [
                                                        DisplayUnit::Mm,
                                                        DisplayUnit::Cm,
                                                        DisplayUnit::Inch,
                                                    ];
                                                    cycle_combo_on_wheel(
                                                        ui,
                                                        &combo_resp,
                                                        &mut next_unit,
                                                        &unit_opts,
                                                    );
                                                    if next_unit != doc.header.display_unit {
                                                        undo.push(
                                                            tr_en(
                                                                "Görüntü formatı",
                                                                "Display format",
                                                            ),
                                                            doc,
                                                        );
                                                        doc.header.display_unit = next_unit;
                                                        doc.dirty = true;
                                                    }
                                                });
                                            });

                                            let kw_enabled = doc.header.cut_type >= 0;
                                            ui.add_enabled_ui(kw_enabled, |ui| {
                                                let mut kaw = doc.header.kaw_all_needles;
                                                if win32_checkbox(
                                                    ui,
                                                    &mut kaw,
                                                    tr_en("k&w tüm iğneler", "k&w all needles"),
                                                )
                                                .changed()
                                                {
                                                    undo.push(
                                                        tr_en(
                                                            "k&w tüm iğneler",
                                                            "k&w all needles",
                                                        ),
                                                        doc,
                                                    );
                                                    doc.header.kaw_all_needles = kaw;
                                                    doc.dirty = true;
                                                }
                                            });
                                        },
                                    );
                                });

                                cols[1].vertical(|ui| {
                                    ui.spacing_mut().item_spacing.y = 6.0;
                                    win32_group_box_on(
                                        ui,
                                        tr_en("Görünüm & Dil:", "Appearance & Language:"),
                                        colors::CHROME_BG,
                                        |ui| {
                                            ui.spacing_mut().item_spacing.y = 5.0;
                                            ui.label(
                                                egui::RichText::new(tr_en(
                                                    "Görünüm Teması:",
                                                    "Appearance Theme:",
                                                ))
                                                .font(bold_font(10.5)),
                                            );
                                            let mut theme = state.user_settings.ui_theme;
                                            let mut theme_changed = false;
                                            if win32_radio(
                                                ui,
                                                &mut theme,
                                                stoll_kalip_editoru::catalog::UiTheme::Modern,
                                                tr_en("Modern Stüdyo", "Modern Studio"),
                                            )
                                            .changed()
                                            {
                                                theme_changed = true;
                                            }
                                            if win32_radio(
                                                ui,
                                                &mut theme,
                                                stoll_kalip_editoru::catalog::UiTheme::StollClassic,
                                                tr_en("Klasik Stoll M1plus", "Classic Stoll M1plus"),
                                            )
                                            .changed()
                                            {
                                                theme_changed = true;
                                            }
                                            if theme_changed {
                                                state.user_settings.ui_theme = theme;
                                                crate::ui::theme::set_classic_theme(
                                                    theme
                                                        == stoll_kalip_editoru::catalog::UiTheme::StollClassic,
                                                );
                                                crate::ui::theme::apply_win32_theme(ctx);
                                                actions.push(AppAction::SaveUserSettings);
                                            }

                                            ui.add_space(6.0);
                                            ui.label(
                                                egui::RichText::new(
                                                    stoll_kalip_editoru::i18n::tr_en(
                                                        "Dil / Language:",
                                                        "Language / Dil:",
                                                    ),
                                                )
                                                .font(bold_font(10.5)),
                                            );
                                            let mut lang = state.user_settings.language;
                                            let mut lang_changed = false;
                                            ui.horizontal_wrapped(|ui| {
                                                ui.spacing_mut().item_spacing.x = 6.0;
                                                if win32_radio(
                                                    ui,
                                                    &mut lang,
                                                    stoll_kalip_editoru::i18n::LangPreference::Auto,
                                                    stoll_kalip_editoru::i18n::tr_en(
                                                        "Otomatik", "Auto",
                                                    ),
                                                )
                                                .changed()
                                                {
                                                    lang_changed = true;
                                                }
                                                if win32_radio(
                                                    ui,
                                                    &mut lang,
                                                    stoll_kalip_editoru::i18n::LangPreference::Tr,
                                                    "Türkçe",
                                                )
                                                .changed()
                                                {
                                                    lang_changed = true;
                                                }
                                                if win32_radio(
                                                    ui,
                                                    &mut lang,
                                                    stoll_kalip_editoru::i18n::LangPreference::En,
                                                    "English",
                                                )
                                                .changed()
                                                {
                                                    lang_changed = true;
                                                }
                                            });
                                            if lang_changed {
                                                state.user_settings.language = lang;
                                                actions.push(AppAction::LanguageChanged);
                                            }
                                        },
                                    );
                                });
                            });
                        }

                        // ── TAB 1: Tablo & Şablon ──
                        1 => {
                            win32_group_box_on(
                                ui,
                                tr_en("Kanvas & Görünüm:", "Canvas & View:"),
                                colors::CHROME_BG,
                                |ui| {
                                    ui.spacing_mut().item_spacing.y = 5.0;
                                    if win32_checkbox(
                                        ui,
                                        &mut state.show_dimensions,
                                        tr_en("Kanvas ölçü etiketleri", "Canvas dimension labels"),
                                    )
                                    .changed()
                                    {
                                        state.user_settings.show_dimensions = state.show_dimensions;
                                        actions.push(AppAction::SaveUserSettings);
                                    }
                                    if win32_checkbox(
                                        ui,
                                        &mut state.user_settings.default_even_courses,
                                        tr_en("Varsayılan Çift May", "Default Even Rows"),
                                    )
                                    .changed()
                                    {
                                        actions.push(AppAction::SaveUserSettings);
                                    }
                                    if win32_checkbox(
                                        ui,
                                        &mut state.show_graphics,
                                        tr_en("Klasik Grafik penceresi", "Classic Graphics Window"),
                                    )
                                    .changed()
                                    {
                                        actions.push(AppAction::ToggleGraphics);
                                    }
                                },
                            );

                            win32_group_box_on(
                                ui,
                                tr_en(
                                    r"Varsayılan Yoğunluk & Şablon (%APPDATA%\kalipeditor):",
                                    r"Default Density & Template (%APPDATA%\kalipeditor):",
                                ),
                                colors::CHROME_BG,
                                |ui| {
                                    ui.spacing_mut().item_spacing.y = 7.0;
                                    ui.horizontal_wrapped(|ui| {
                                        ui.spacing_mut().item_spacing.x = 6.0;
                                        ui.spacing_mut().item_spacing.y = 5.0;
                                        ui.label(
                                            egui::RichText::new(tr_en(
                                                "Varsayılan 1 cm Yoğunluk:",
                                                "Default 1 cm Density:",
                                            ))
                                            .font(regular_font(10.5)),
                                        );
                                        inline_micro_icon(ui, IconKind::HorizontalArrow, 13.0);
                                        if let Some(txt) = win32_numeric_text_edit(
                                            ui,
                                            "settings_def_dx_1cm",
                                            format!(
                                                "{:.2}",
                                                state.user_settings.default_density_x_per_cm
                                            ),
                                            52.0,
                                            true,
                                        ) {
                                            if let Ok(v) =
                                                txt.trim().replace(',', ".").parse::<f64>()
                                            {
                                                if v.is_finite() && v >= 0.0 {
                                                    let clamped = v.clamp(0.0, 50.0);
                                                    if (clamped
                                                        - state
                                                            .user_settings
                                                            .default_density_x_per_cm)
                                                        .abs()
                                                        > 1e-6
                                                    {
                                                        state
                                                            .user_settings
                                                            .default_density_x_per_cm = clamped;
                                                        actions.push(AppAction::SaveUserSettings);
                                                    }
                                                }
                                            }
                                        }
                                        inline_micro_icon(ui, IconKind::VerticalArrow, 13.0);
                                        if let Some(txt) = win32_numeric_text_edit(
                                            ui,
                                            "settings_def_dy_1cm",
                                            format!(
                                                "{:.2}",
                                                state.user_settings.default_density_y_per_cm
                                            ),
                                            52.0,
                                            true,
                                        ) {
                                            if let Ok(v) =
                                                txt.trim().replace(',', ".").parse::<f64>()
                                            {
                                                if v.is_finite() && v >= 0.0 {
                                                    let clamped = v.clamp(0.0, 50.0);
                                                    if (clamped
                                                        - state
                                                            .user_settings
                                                            .default_density_y_per_cm)
                                                        .abs()
                                                        > 1e-6
                                                    {
                                                        state
                                                            .user_settings
                                                            .default_density_y_per_cm = clamped;
                                                        actions.push(AppAction::SaveUserSettings);
                                                    }
                                                }
                                            }
                                        }
                                        if win32_button(
                                            ui,
                                            tr_en("Varsayılan olarak kaydet", "Save as Default"),
                                            vec2(168.0, 21.0),
                                            true,
                                        )
                                        .clicked()
                                        {
                                            actions.push(AppAction::SetCurrentDensityAsDefault);
                                        }
                                    });

                                    if win32_checkbox(
                                        ui,
                                        &mut state.user_settings.auto_apply_default_template,
                                        tr_en(
                                            "Yeni satırlara varsayılan şablonu otomatik uygula",
                                            "Auto-apply default template to new rows",
                                        ),
                                    )
                                    .changed()
                                    {
                                        actions.push(AppAction::SaveUserSettings);
                                    }

                                    ui.horizontal_wrapped(|ui| {
                                        ui.spacing_mut().item_spacing.x = 6.0;
                                        ui.spacing_mut().item_spacing.y = 5.0;
                                        ui.label(
                                            egui::RichText::new(tr_en(
                                                "Aktif şablon:",
                                                "Active template:",
                                            ))
                                            .font(regular_font(10.5)),
                                        );
                                        if win32_radio(
                                            ui,
                                            &mut state.preset_is_user,
                                            false,
                                            "Stoll",
                                        )
                                        .changed()
                                        {
                                            state.selected_preset_idx = 0;
                                            state.user_settings.default_template_is_user = false;
                                            state.user_settings.default_template_index = 0;
                                            actions.push(AppAction::SaveUserSettings);
                                        }
                                        if win32_radio(
                                            ui,
                                            &mut state.preset_is_user,
                                            true,
                                            tr_en("Kendinin / Özel", "Own / Custom"),
                                        )
                                        .changed()
                                        {
                                            state.selected_preset_idx = 0;
                                            state.user_settings.default_template_is_user = true;
                                            state.user_settings.default_template_index = 0;
                                            actions.push(AppAction::SaveUserSettings);
                                        }

                                        let presets = catalog.presets(state.preset_is_user);
                                        if !presets.is_empty()
                                            && state.selected_preset_idx >= presets.len()
                                        {
                                            state.selected_preset_idx = 0;
                                        }
                                        let active_lbl = presets
                                            .get(state.selected_preset_idx)
                                            .map(|p| p.display_name.as_str())
                                            .unwrap_or(tr_en(
                                                "(Özel tanım yok)",
                                                "(No custom templates)",
                                            ));
                                        let prev_i = state.selected_preset_idx;
                                        let combo_resp = win32_combo_scope(ui, |ui| {
                                            egui::ComboBox::from_id_salt(
                                                "settings_active_default_tpl",
                                            )
                                            .width(210.0)
                                            .selected_text(active_lbl)
                                            .show_ui(ui, |ui| {
                                                for (i, p) in presets.iter().enumerate() {
                                                    ui.selectable_value(
                                                        &mut state.selected_preset_idx,
                                                        i,
                                                        &p.display_name,
                                                    );
                                                }
                                            })
                                            .response
                                        });
                                        let preset_indices: Vec<usize> =
                                            (0..presets.len()).collect();
                                        cycle_combo_on_wheel(
                                            ui,
                                            &combo_resp,
                                            &mut state.selected_preset_idx,
                                            &preset_indices,
                                        );
                                        if state.selected_preset_idx != prev_i {
                                            state.user_settings.default_template_index =
                                                state.selected_preset_idx;
                                            actions.push(AppAction::SaveUserSettings);
                                        }
                                    });

                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 6.0;
                                        let presets = catalog.presets(state.preset_is_user);
                                        let can_apply =
                                            !state.selected_rows.is_empty() && !presets.is_empty();
                                        if win32_button(
                                            ui,
                                            tr_en(
                                                "Seçili satıra şablon uygula",
                                                "Apply template to selected row",
                                            ),
                                            vec2(182.0, 22.0),
                                            can_apply,
                                        )
                                        .clicked()
                                        {
                                            actions.push(AppAction::ApplyStandardPreset);
                                        }
                                    });

                                    ui.horizontal_wrapped(|ui| {
                                        ui.spacing_mut().item_spacing.x = 6.0;
                                        ui.spacing_mut().item_spacing.y = 5.0;
                                        ui.label(
                                            egui::RichText::new(tr_en(
                                                "Şablon adı:",
                                                "Template name:",
                                            ))
                                            .font(regular_font(10.5)),
                                        );
                                        win32_input_frame(true).show(ui, |ui| {
                                            ui.add(
                                                egui::TextEdit::singleline(
                                                    &mut state.preset_save_name,
                                                )
                                                .font(regular_font(10.5))
                                                .frame(false)
                                                .hint_text(tr_en(
                                                    "Örn: 1x1 Reglanım",
                                                    "e.g. My 1x1 Narrowing",
                                                ))
                                                .desired_width(136.0),
                                            );
                                        });
                                        let can_save = !state.selected_rows.is_empty();
                                        if win32_button(
                                            ui,
                                            tr_en(
                                                "Seçili satırı şablon kaydet",
                                                "Save row as template",
                                            ),
                                            vec2(160.0, 21.0),
                                            can_save,
                                        )
                                        .clicked()
                                        {
                                            actions.push(AppAction::SaveSelectedLineAsUserPreset);
                                        }
                                        let can_del = state.preset_is_user
                                            && !catalog.user_presets.is_empty();
                                        if win32_button(
                                            ui,
                                            tr_en("Özel şablonu sil", "Delete template"),
                                            vec2(114.0, 21.0),
                                            can_del,
                                        )
                                        .clicked()
                                        {
                                            actions.push(AppAction::DeleteSelectedUserPreset);
                                        }
                                    });
                                },
                            );

                            win32_group_box_on(
                                ui,
                                tr_en(
                                    "Varsayılan Dabling Ayarları (Yeni Reglan M satırları):",
                                    "Default Doubling Settings (New Narrowing M lines):",
                                ),
                                colors::CHROME_BG,
                                |ui| {
                                    ui.spacing_mut().item_spacing.y = 6.0;
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 8.0;
                                        ui.label(
                                            egui::RichText::new(tr_en(
                                                "Rapor en katı:",
                                                "Repeat multiple:",
                                            ))
                                            .font(regular_font(10.5)),
                                        );
                                        let mult_opts: &[(u8, &str)] = &[
                                            (0, tr_en("Otomatik", "Auto")),
                                            (1, tr_en("Tek katı", "Odd")),
                                            (2, tr_en("Çift katı", "Even")),
                                            (3, tr_en("3'ün katı", "Multiple of 3")),
                                        ];
                                        let cur_lbl = mult_opts
                                            .iter()
                                            .find(|(v, _)| *v == state.user_settings.default_doubling_multiple)
                                            .map(|(_, l)| *l)
                                            .unwrap_or(tr_en("Otomatik", "Auto"));
                                        let prev_m = state.user_settings.default_doubling_multiple;
                                        let m_resp = win32_combo_scope(ui, |ui| {
                                            egui::ComboBox::from_id_salt("settings_def_dbl_mult")
                                                .width(126.0)
                                                .selected_text(cur_lbl)
                                                .show_ui(ui, |ui| {
                                                    for &(v, lbl) in mult_opts {
                                                        ui.selectable_value(
                                                            &mut state.user_settings.default_doubling_multiple,
                                                            v,
                                                            lbl,
                                                        );
                                                    }
                                                })
                                                .response
                                        });
                                        cycle_combo_on_wheel(
                                            ui,
                                            &m_resp,
                                            &mut state.user_settings.default_doubling_multiple,
                                            &[0u8, 1, 2, 3],
                                        );
                                        if state.user_settings.default_doubling_multiple != prev_m {
                                            actions.push(AppAction::SaveUserSettings);
                                        }
                                    });
                                    if win32_checkbox(
                                        ui,
                                        &mut state.user_settings.default_doubling_spread,
                                        tr_en("Eşit şekilde yay", "Spread evenly"),
                                    )
                                    .changed()
                                    {
                                        actions.push(AppAction::SaveUserSettings);
                                    }
                                    if win32_checkbox(
                                        ui,
                                        &mut state.user_settings.default_doubling_seq,
                                        tr_en(
                                            "Sıralı dabling: Önce sağ taraf, sonra sol",
                                            "Sequential doubling: Right side first, then left",
                                        ),
                                    )
                                    .changed()
                                    {
                                        actions.push(AppAction::SaveUserSettings);
                                    }
                                },
                            );
                        }

                        // ── TAB 2: M1plus & Eklentiler ──
                        2 => {
                            win32_group_box_on(
                                ui,
                                tr_en(
                                    "M1plus Varsayılan Editörü (K tuşu)",
                                    "M1plus Default Editor (K key)",
                                ),
                                colors::CHROME_BG,
                                |ui| {
                                    use stoll_kalip_editoru::doubling_addon::{
                                        cached_m1_installations, invalidate_m1_and_addon_cache,
                                        refresh_m1_and_addon_cache,
                                    };
                                    use stoll_kalip_editoru::m1_integration::{
                                        install_our_editor_to_m1, is_m1plus_running,
                                        is_old_stoll_editor_running, restore_original_m1_editor,
                                        M1EditorStatus,
                                    };
                                    let installs = cached_m1_installations(
                                        state
                                            .user_settings
                                            .custom_stoll_defaultform_path
                                            .as_deref(),
                                    );
                                    if installs.is_empty() {
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                egui::RichText::new(tr_en(
                                                    "Bilgisayarda Stoll M1plus kurulumu tespit edilmedi.",
                                                    "No Stoll M1plus installation detected on this PC.",
                                                ))
                                                .font(regular_font(10.5))
                                                .color(colors::TEXT_SECONDARY),
                                            );
                                            if win32_button(
                                                ui,
                                                tr_en("Yenile", "Refresh"),
                                                vec2(60.0, 21.0),
                                                true,
                                            )
                                            .clicked()
                                            {
                                                let new_bin = refresh_m1_and_addon_cache(
                                                    state
                                                        .user_settings
                                                        .custom_stoll_defaultform_path
                                                        .as_deref(),
                                                );
                                                if state.user_settings.cached_m1_bin_dir != new_bin
                                                {
                                                    state.user_settings.cached_m1_bin_dir = new_bin;
                                                    let _ = state.user_settings.save();
                                                }
                                            }
                                        });
                                    } else {
                                        for inst in &installs {
                                            let st_col = match inst.status {
                                                M1EditorStatus::OurEditorCurrent => {
                                                    colors::STATUS_OK_GREEN
                                                }
                                                M1EditorStatus::OurEditorDifferentVersion => {
                                                    Color32::from_rgb(0xB4, 0x53, 0x09)
                                                }
                                                M1EditorStatus::OriginalStoll => {
                                                    colors::TEXT_SECONDARY
                                                }
                                            };
                                            ui.horizontal_wrapped(|ui| {
                                                ui.spacing_mut().item_spacing.x = 6.0;
                                                ui.spacing_mut().item_spacing.y = 4.0;
                                                ui.label(
                                                    egui::RichText::new(format!(
                                                        "M1plus {}:",
                                                        inst.version_label
                                                    ))
                                                    .font(bold_font(10.5)),
                                                );
                                                ui.label(
                                                    egui::RichText::new(inst.status_label_tr())
                                                        .font(regular_font(10.5))
                                                        .color(st_col),
                                                );
                                            });
                                            ui.horizontal_wrapped(|ui| {
                                                ui.spacing_mut().item_spacing.x = 6.0;
                                                ui.spacing_mut().item_spacing.y = 4.0;
                                                let btn_lbl = match inst.status {
                                                    M1EditorStatus::OurEditorCurrent => tr_en(
                                                        "Varsayılan (Aktif)",
                                                        "Default (Active)",
                                                    ),
                                                    M1EditorStatus::OurEditorDifferentVersion => {
                                                        tr_en("Kopyayı Güncelle", "Update Copy")
                                                    }
                                                    M1EditorStatus::OriginalStoll => {
                                                        tr_en("Varsayılan Yap", "Set as Default")
                                                    }
                                                };
                                                let can_install = inst.status
                                                    != M1EditorStatus::OurEditorCurrent;
                                                if win32_button(
                                                    ui,
                                                    btn_lbl,
                                                    vec2(124.0, 21.0),
                                                    can_install,
                                                )
                                                .clicked()
                                                {
                                                    if is_old_stoll_editor_running()
                                                        || is_m1plus_running()
                                                    {
                                                        let (t_tr, t_en, b_tr, b_en) = if is_m1plus_running() {
                                                            (
                                                                "Stoll M1plus Açık",
                                                                "Stoll M1plus Running",
                                                                "Stoll M1plus şu an açık. Varsayılan editörü ve eklentiyi değiştirmek için lütfen önce Stoll M1plus'ı (ve eski kalıp editörünü) kapatıp tekrar deneyin.",
                                                                "Stoll M1plus is currently open. Please close Stoll M1plus (and the old shape editor) first and try again.",
                                                            )
                                                        } else {
                                                            (
                                                                "Stoll Kalıp Editörü Açık",
                                                                "Stoll Shape Editor Running",
                                                                "Eski Stoll Kalıp Editörü şu an açık. Varsayılan editörü değiştirmek için lütfen önce açık olan kalıp editörünü kapatıp tekrar deneyin.",
                                                                "The old Stoll Shape Editor is currently open. Please close it first and try again.",
                                                            )
                                                        };
                                                        state.blocking_warning_modal = Some((
                                                            tr_en(t_tr, t_en).to_string(),
                                                            tr_en(b_tr, b_en).to_string(),
                                                        ));
                                                    } else {
                                                        match install_our_editor_to_m1(
                                                            &inst.bin_dir,
                                                        ) {
                                                            Ok(msg) => {
                                                                state.set_status(msg, false)
                                                            }
                                                            Err(err) => {
                                                                state.set_status(err, true)
                                                            }
                                                        }
                                                        invalidate_m1_and_addon_cache();
                                                    }
                                                }
                                                let can_restore = inst.backup_exe.is_file();
                                                if win32_button(
                                                    ui,
                                                    tr_en(
                                                        "Orijinal Stoll Editörüne Dön",
                                                        "Restore Original Stoll Editor",
                                                    ),
                                                    vec2(174.0, 21.0),
                                                    can_restore,
                                                )
                                                .clicked()
                                                {
                                                    if is_old_stoll_editor_running()
                                                        || is_m1plus_running()
                                                    {
                                                        let (t_tr, t_en, b_tr, b_en) = if is_m1plus_running() {
                                                            (
                                                                "Stoll M1plus Açık",
                                                                "Stoll M1plus Running",
                                                                "Stoll M1plus şu an açık. Orijinal editöre ve eklenti durumuna dönmek için lütfen önce Stoll M1plus'ı kapatıp tekrar deneyin.",
                                                                "Stoll M1plus is currently open. Please close Stoll M1plus first to restore original editor and add-on state.",
                                                            )
                                                        } else {
                                                            (
                                                                "Stoll Kalıp Editörü Açık",
                                                                "Stoll Shape Editor Running",
                                                                "Açık bir Stoll Kalıp Editörü penceresi tespit edildi. Orijinale dönmek için lütfen önce kapatıp tekrar deneyin.",
                                                                "An open Stoll Shape Editor window was detected. Please close it first and try again.",
                                                            )
                                                        };
                                                        state.blocking_warning_modal = Some((
                                                            tr_en(t_tr, t_en).to_string(),
                                                            tr_en(b_tr, b_en).to_string(),
                                                        ));
                                                    } else {
                                                        match restore_original_m1_editor(
                                                            &inst.bin_dir,
                                                        ) {
                                                            Ok(msg) => {
                                                                state.set_status(msg, false)
                                                            }
                                                            Err(err) => {
                                                                state.set_status(err, true)
                                                            }
                                                        }
                                                        invalidate_m1_and_addon_cache();
                                                    }
                                                }
                                                if win32_button(
                                                    ui,
                                                    tr_en("Klasör", "Folder"),
                                                    vec2(54.0, 21.0),
                                                    true,
                                                )
                                                .clicked()
                                                {
                                                    stoll_kalip_editoru::updater::open_local_file(
                                                        &inst.bin_dir,
                                                    );
                                                }
                                            });
                                        }
                                    }
                                },
                            );

                            ui.add_space(4.0);
                            let highlight_dbl = state.highlight_doubling_addon;
                            let hl_frame = if highlight_dbl {
                                Frame::NONE
                                    .fill(Color32::from_rgb(0xFE, 0xF2, 0xF2))
                                    .stroke(Stroke::new(
                                        2.0_f32,
                                        Color32::from_rgb(0xDC, 0x26, 0x26),
                                    ))
                                    .corner_radius(CornerRadius::same(4))
                                    .inner_margin(Margin::same(4))
                            } else {
                                Frame::NONE
                            };
                            let dbl_resp = hl_frame.show(ui, |ui| {
                                win32_group_box_on(
                                    ui,
                                    tr_en("M1plus Eklentisi", "M1plus Add-on"),
                                    if highlight_dbl {
                                        Color32::from_rgb(0xFE, 0xF2, 0xF2)
                                    } else {
                                        colors::CHROME_BG
                                    },
                                    |ui| {
                                        use stoll_kalip_editoru::doubling_addon::{
                                            cached_doubling_addon_installs,
                                            install_doubling_addon, invalidate_m1_and_addon_cache,
                                            refresh_m1_and_addon_cache, restore_doubling_addon,
                                            DoublingAddonStatus,
                                        };
                                        use stoll_kalip_editoru::m1_integration::is_m1plus_running;
                                        if highlight_dbl {
                                            ui.add(
                                                egui::Label::new(
                                                    egui::RichText::new(tr_en(
                                                        "Önce M1plus Eklentisi'ni etkinleştirin!",
                                                        "Please enable the M1plus Add-on first!",
                                                    ))
                                                    .font(bold_font(10.5))
                                                    .color(Color32::from_rgb(0xDC, 0x26, 0x26)),
                                                )
                                                .wrap(),
                                            );
                                            ui.add_space(2.0);
                                        }
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(tr_en(
                                                    "Reglan M (Doubling) için 1'li / 2'li / 3'lü jakar kırma, rapor en katı, kaydırma, kenar boşluğu, eşit yayma ve İlmek Uzunluğu (NP) özel isim desteği sağlar.",
                                                    "Enables 1/2/3 jacquard racking, repeat multiple, shift, edge margins, even spreading for Narrowing M (Doubling), and custom Stitch Length (NP) names.",
                                                ))
                                                .font(regular_font(10.0))
                                                .color(colors::TEXT_SECONDARY),
                                            )
                                            .wrap(),
                                        );
                                        ui.add_space(3.0);
                                        let dbl_installs = cached_doubling_addon_installs(
                                            state
                                                .user_settings
                                                .custom_stoll_defaultform_path
                                                .as_deref(),
                                        );
                                        if dbl_installs
                                            .iter()
                                            .any(|i| i.status == DoublingAddonStatus::Active)
                                        {
                                            state.highlight_doubling_addon = false;
                                            state.scroll_to_doubling_addon = false;
                                        }
                                        if dbl_installs.is_empty() {
                                            ui.horizontal(|ui| {
                                                ui.label(
                                                    egui::RichText::new(tr_en(
                                                        "Uygun M1plus kurulumu tespit edilmedi.",
                                                        "No compatible M1plus installation detected.",
                                                    ))
                                                    .font(regular_font(10.5))
                                                    .color(colors::TEXT_SECONDARY),
                                                );
                                                if win32_button(
                                                    ui,
                                                    tr_en("Yenile", "Refresh"),
                                                    vec2(60.0, 21.0),
                                                    true,
                                                )
                                                .clicked()
                                                {
                                                    let new_bin = refresh_m1_and_addon_cache(
                                                        state
                                                            .user_settings
                                                            .custom_stoll_defaultform_path
                                                            .as_deref(),
                                                    );
                                                    if state.user_settings.cached_m1_bin_dir
                                                        != new_bin
                                                    {
                                                        state.user_settings.cached_m1_bin_dir =
                                                            new_bin;
                                                        let _ = state.user_settings.save();
                                                    }
                                                }
                                            });
                                        } else {
                                            for inst in &dbl_installs {
                                                let st_col = match inst.status {
                                                    DoublingAddonStatus::Active => {
                                                        colors::STATUS_OK_GREEN
                                                    }
                                                    DoublingAddonStatus::NotInstalled => {
                                                        Color32::from_rgb(0xB4, 0x53, 0x09)
                                                    }
                                                    DoublingAddonStatus::UnsupportedVersion => {
                                                        colors::TEXT_SECONDARY
                                                    }
                                                };
                                                ui.horizontal_wrapped(|ui| {
                                                    ui.spacing_mut().item_spacing.x = 6.0;
                                                    ui.spacing_mut().item_spacing.y = 3.0;
                                                    ui.label(
                                                        egui::RichText::new(format!(
                                                            "M1plus {}:",
                                                            inst.version_label
                                                        ))
                                                        .font(bold_font(10.5)),
                                                    );
                                                    ui.label(
                                                        egui::RichText::new(
                                                            inst.status.status_label(),
                                                        )
                                                        .font(regular_font(10.5))
                                                        .color(st_col),
                                                    );
                                                    if inst.status
                                                        == DoublingAddonStatus::UnsupportedVersion
                                                    {
                                                        if let Some(ref diag) = inst.diag_reason {
                                                            ui.add(
                                                                egui::Label::new(
                                                                    egui::RichText::new(format!(
                                                                        "({diag})"
                                                                    ))
                                                                    .font(regular_font(9.5))
                                                                    .color(colors::TEXT_SECONDARY),
                                                                )
                                                                .wrap(),
                                                            )
                                                            .on_hover_text(diag);
                                                        }
                                                    }
                                                });
                                                ui.horizontal_wrapped(|ui| {
                                                    ui.spacing_mut().item_spacing.x = 6.0;
                                                    ui.spacing_mut().item_spacing.y = 4.0;
                                                    let can_enable = inst.status
                                                        == DoublingAddonStatus::NotInstalled;
                                                    if win32_button(
                                                        ui,
                                                        tr_en("Etkinleştir", "Enable"),
                                                        vec2(96.0, 21.0),
                                                        can_enable,
                                                    )
                                                    .clicked()
                                                    {
                                                        if is_m1plus_running() {
                                                            state.blocking_warning_modal = Some((
                                                                tr_en(
                                                                    "Stoll M1plus Açık",
                                                                    "Stoll M1plus Running",
                                                                )
                                                                .to_string(),
                                                                tr_en(
                                                                    "Stoll M1plus şu an açık. M1plus Eklentisi'ni etkinleştirmek için lütfen önce M1plus'ı kapatıp tekrar deneyin.",
                                                                    "Stoll M1plus is currently running. Please close M1plus first and try enabling the M1plus Add-on again.",
                                                                )
                                                                .to_string(),
                                                            ));
                                                        } else {
                                                            match install_doubling_addon(
                                                                &inst.bin_dir,
                                                            ) {
                                                                Ok(msg) => {
                                                                    state.highlight_doubling_addon =
                                                                        false;
                                                                    state.scroll_to_doubling_addon =
                                                                        false;
                                                                    state.set_status(msg, false);
                                                                }
                                                                Err(err) => {
                                                                    state.blocking_warning_modal =
                                                                        Some((
                                                                            tr_en(
                                                                                "M1plus Eklentisi",
                                                                                "M1plus Add-on",
                                                                            )
                                                                            .to_string(),
                                                                            err.clone(),
                                                                        ));
                                                                    state.set_status(err, true);
                                                                }
                                                            }
                                                            invalidate_m1_and_addon_cache();
                                                        }
                                                    }
                                                    let can_restore = inst.backup_dll.is_file();
                                                    if win32_button(
                                                        ui,
                                                        tr_en("Orijinale Dön", "Restore Original"),
                                                        vec2(116.0, 21.0),
                                                        can_restore,
                                                    )
                                                    .clicked()
                                                    {
                                                        if is_m1plus_running() {
                                                            state.blocking_warning_modal = Some((
                                                                tr_en(
                                                                    "Stoll M1plus Açık",
                                                                    "Stoll M1plus Running",
                                                                )
                                                                .to_string(),
                                                                tr_en(
                                                                    "Stoll M1plus şu an açık. Orijinal duruma dönmek için lütfen önce M1plus'ı kapatıp tekrar deneyin.",
                                                                    "Stoll M1plus is currently running. Please close M1plus first and try restoring again.",
                                                                )
                                                                .to_string(),
                                                            ));
                                                        } else {
                                                            match restore_doubling_addon(
                                                                &inst.bin_dir,
                                                            ) {
                                                                Ok(msg) => {
                                                                    state.set_status(msg, false)
                                                                }
                                                                Err(err) => {
                                                                    state.blocking_warning_modal =
                                                                        Some((
                                                                            tr_en(
                                                                                "M1plus Eklentisi",
                                                                                "M1plus Add-on",
                                                                            )
                                                                            .to_string(),
                                                                            err.clone(),
                                                                        ));
                                                                    state.set_status(err, true);
                                                                }
                                                            }
                                                            invalidate_m1_and_addon_cache();
                                                        }
                                                    }
                                                });
                                            }
                                        }
                                    },
                                );
                            });
                            if state.scroll_to_doubling_addon {
                                state.scroll_to_doubling_addon = false;
                                dbl_resp.response.scroll_to_me(Some(Align::Center));
                            }
                            ui.add_space(6.0);
                        }

                        // ── TAB 3: Yedekleme ──
                        _ => {
                            win32_group_box_on(
                                ui,
                                tr_en(
                                    "Ayar & Özel Şablon Yedekleme (.kalipcfg)",
                                    "Settings & Custom Template Backup (.kalipcfg)",
                                ),
                                colors::CHROME_BG,
                                |ui| {
                                    ui.spacing_mut().item_spacing.y = 6.0;
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(tr_en(
                                                "Tüm ayarlarınızı ve özel şablonlarınızı tek bir .kalipcfg dosyası olarak yedekleyebilir veya başka bir bilgisayara aktarabilirsiniz.",
                                                "Export all your settings and custom templates into a single .kalipcfg file or import them on another PC.",
                                            ))
                                            .font(regular_font(10.5))
                                            .color(colors::TEXT_SECONDARY),
                                        )
                                        .wrap(),
                                    );
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 8.0;
                                        if win32_button(
                                            ui,
                                            tr_en("Ayarları Dışa Aktar...", "Export Settings..."),
                                            vec2(148.0, 24.0),
                                            true,
                                        )
                                        .clicked()
                                        {
                                            actions.push(AppAction::ExportSettingsBundle);
                                        }
                                        if win32_button(
                                            ui,
                                            tr_en("Ayarları İçe Aktar...", "Import Settings..."),
                                            vec2(148.0, 24.0),
                                            true,
                                        )
                                        .clicked()
                                        {
                                            actions.push(AppAction::ImportSettingsBundle);
                                        }
                                    });
                                },
                            );
                        }
                    }
                });

            ui.add_space(4.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if win32_button(ui, tr_en("Kapat", "Close"), vec2(80.0, 24.0), true).clicked() {
                    state.settings_popover_open = false;
                    state.highlight_doubling_addon = false;
                    state.scroll_to_doubling_addon = false;
                }
            });
        },
    );

    if !open {
        state.settings_popover_open = false;
        state.highlight_doubling_addon = false;
        state.scroll_to_doubling_addon = false;
    }
    let _ = Frame::NONE;
    let _ = Color32::WHITE;
    let _ = CornerRadius::ZERO;
    let _ = DisplayUnit::Mm;
}

fn inline_micro_icon(ui: &mut Ui, kind: IconKind, size: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
    paint_icon(ui.painter(), rect, kind, true);
}

fn format_unix_timestamp(ts: i64) -> String {
    use chrono::{DateTime, Local, Utc};
    DateTime::<Utc>::from_timestamp(ts, 0)
        .map(|dt| {
            let local: DateTime<Local> = dt.into();
            local.format("%Y-%m-%d %H:%M").to_string()
        })
        .unwrap_or_else(|| "1970-01-01 00:00".to_string())
}
