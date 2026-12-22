use egui::{vec2, Align, Color32, CornerRadius, Margin, Rect, Sense, Stroke, StrokeKind, Ui};

use stoll_kalip_editoru::i18n::tr_en;
use stoll_kalip_editoru::math::{
    element_distance_from_top, mm_to_stitches, recalc_all_auto_line_functions, round2,
    set_element_distance_from_bottom, set_element_distance_from_top, stitches_to_mm,
    sync_mirrored_right_lines, DocumentGeometry,
};
use stoll_kalip_editoru::model::{
    ElementType, FormDocument, InputFormat, LineSide, UndoStack, YReferenceLine,
};

use crate::ui::menu_toolbar::paint_shape_thumbnail;
use crate::ui::theme::{
    bold_font, colors, cycle_combo_on_wheel, regular_font, studio_card_frame, win32_button,
    win32_checkbox, win32_combo_scope, win32_input_frame, win32_numeric_text_edit, win32_radio,
};
use crate::ui::{
    element_art_label_tr, AppAction, TableMode, UiState, SECONDARY_ELEMENT_TYPES,
};

#[derive(Clone, Copy)]
enum SignAction {
    Minus,
    Plus,
}

fn element_short_tag_tr(art_tag_id: i32) -> &'static str {
    match art_tag_id {
        1 => tr_en("Ana", "Basic"),
        2 => tr_en("Yaka", "Neck"),
        3 => tr_en("Kol", "Slv"),
        4 => tr_en("Delik", "Hole"),
        5 => tr_en("Tik", "Gore"),
        6 => tr_en("Açık", "Open"),
        7 => tr_en("Yaka-İ", "Neck-M"),
        8 => tr_en("Del-İ", "Hole-M"),
        9 => tr_en("Açık-İ", "Open-M"),
        10 => tr_en("Pens", "Dart"),
        _ => tr_en("Ana", "Basic"),
    }
}

fn numeric_edit_with_sign_menu<IdSalt: std::hash::Hash + Copy>(
    ui: &mut Ui,
    id_salt: IdSalt,
    value_text: String,
    width: f32,
    enabled: bool,
) -> (Option<String>, Option<SignAction>) {
    let edited = win32_numeric_text_edit(ui, id_salt, value_text, width, enabled);
    let mut sign_action = None;
    let rect = ui.min_rect();
    let ctx_id = ui.id().with(("sign_ctx_menu", id_salt));
    let resp = ui.interact(rect, ctx_id, Sense::click());
    resp.context_menu(|ui| {
        if ui
            .button(tr_en("- (Eksi yap)", "- (Set negative)"))
            .clicked()
        {
            sign_action = Some(SignAction::Minus);
            ui.close_menu();
        }
        if ui
            .button(tr_en("+ (Artı yap)", "+ (Set positive)"))
            .clicked()
        {
            sign_action = Some(SignAction::Plus);
            ui.close_menu();
        }
    });
    (edited, sign_action)
}

/// Clean Light Studio `Elemanlar` card placed directly beneath the Left `CadCanvas`.
/// Houses a crisp header bar (`Elemanlar (i/n)` | actions | `Aynalama`), a scrollable
/// `48×54` element thumbnail strip on the left, and a structured 2-row form grid on the right.
pub fn show_elements_strip(
    ui: &mut Ui,
    doc: &mut FormDocument,
    geom: &DocumentGeometry,
    undo: &mut UndoStack,
    state: &mut UiState,
    actions: &mut Vec<AppAction>,
) {
    let elem_idx = state.selected_elem.min(doc.elements.len().saturating_sub(1));
    let elem_count = doc.elements.len();
    let is_secondary = elem_idx > 0;
    let is_neckline = doc
        .elements
        .get(elem_idx)
        .map(|e| matches!(e.art_tag_id, 2 | 7))
        .unwrap_or(false);
    let cur_mirrored = doc.elements.get(elem_idx).map(|e| e.mirrored).unwrap_or(true);

    studio_card_frame()
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 6.0;

            // ── Header Bar: `Elemanlar (1/3)` | Actions | `Aynalama` | `Yarım şekil mesafesi` ──
            let mut pending_header_dist_halves: Option<i32> = None;
            ui.horizontal(|ui| {
                ui.set_height(24.0);
                ui.spacing_mut().item_spacing = vec2(5.0, 0.0);
                ui.label(
                    egui::RichText::new(format!(
                        "{} ({}/{})",
                        tr_en("Elemanlar", "Elements"),
                        elem_idx + 1,
                        elem_count
                    ))
                    .font(bold_font(11.5))
                    .color(colors::TEXT_BLACK),
                );
                if elem_count > 1 {
                    let all_active = state.all_elements_selected;
                    let (btn_rect, btn_resp) =
                        ui.allocate_exact_size(vec2(24.0, 20.0), Sense::click());
                    let bg = if all_active {
                        colors::WIN_BLUE_FILL
                    } else if btn_resp.hovered() {
                        colors::WIN_BLUE_HOVER
                    } else {
                        colors::CARD_BG
                    };
                    let stroke_col = if all_active || btn_resp.hovered() {
                        colors::WIN_BLUE
                    } else {
                        colors::BORDER_MID
                    };
                    ui.painter().rect(
                        btn_rect,
                        CornerRadius::same(3),
                        bg,
                        Stroke::new(1.0_f32, stroke_col),
                        StrokeKind::Inside,
                    );
                    // Crisp minimal eye icon (represents "Show all elements")
                    let c = btn_rect.center();
                    let icon_col = if all_active {
                        colors::WIN_BLUE
                    } else {
                        colors::TEXT_BLACK
                    };
                    let eye_pts_top = [
                        egui::pos2(c.x - 6.5, c.y),
                        egui::pos2(c.x - 3.0, c.y - 3.8),
                        egui::pos2(c.x + 3.0, c.y - 3.8),
                        egui::pos2(c.x + 6.5, c.y),
                    ];
                    let eye_pts_bot = [
                        egui::pos2(c.x - 6.5, c.y),
                        egui::pos2(c.x - 3.0, c.y + 3.8),
                        egui::pos2(c.x + 3.0, c.y + 3.8),
                        egui::pos2(c.x + 6.5, c.y),
                    ];
                    ui.painter()
                        .add(egui::Shape::line(eye_pts_top.to_vec(), Stroke::new(1.3_f32, icon_col)));
                    ui.painter()
                        .add(egui::Shape::line(eye_pts_bot.to_vec(), Stroke::new(1.3_f32, icon_col)));
                    ui.painter().circle_filled(c, 2.0, icon_col);
                    if btn_resp
                        .on_hover_text(tr_en(
                            "Tüm elemanları çizimde göster / yalnız seçiliyi göster",
                            "Toggle showing all elements or selected only",
                        ))
                        .clicked()
                    {
                        state.all_elements_selected = !state.all_elements_selected;
                    }
                }
                if win32_button(ui, tr_en("+ Ekle", "+ Add"), vec2(52.0, 20.0), true).clicked() {
                    actions.push(AppAction::AddElement);
                }
                if win32_button(ui, tr_en("Sil", "Del"), vec2(36.0, 20.0), is_secondary).clicked() {
                    actions.push(AppAction::DeleteElement);
                }
                if is_neckline
                    && win32_button(ui, tr_en("Yaka Öz.", "Neck Prp"), vec2(60.0, 20.0), true)
                        .clicked()
                {
                    actions.push(AppAction::OpenNecklineProps);
                }
                if doc.elements.iter().any(|e| !e.mirrored)
                    && win32_button(ui, tr_en("Tümünü Sol↔Sağ", "Swap All L↔R"), vec2(92.0, 20.0), true)
                        .on_hover_text(tr_en(
                            "Aynalaması kapalı tüm elemanların sol ve sağ kenarını toplu değiştirir",
                            "Swaps left/right of all non-mirrored elements at once",
                        ))
                        .clicked()
                {
                    actions.push(AppAction::SwapLeftRightAll);
                }
                let mut m = cur_mirrored;
                if win32_checkbox(ui, &mut m, tr_en("Aynalama", "Mirroring")).changed() {
                    actions.push(AppAction::MirrorToggled(m));
                }
                if !is_secondary {
                    if let Some(el) = doc.elements.get(elem_idx) {
                        let mut dh = el.distance_halves;
                        let dh_opts = [0, 1, 2, 4, 6, 8, 10, 12, 16, 20];
                        let popup_id = ui.make_persistent_id(("studio_yarim_sekil_popup", elem_idx));
                        let mem_id = ui.make_persistent_id(("studio_yarim_sekil_buf", elem_idx));
                        let mut buf: String = ui
                            .ctx()
                            .data_mut(|d| d.get_temp::<String>(mem_id))
                            .unwrap_or_else(|| dh.to_string());
                        let frame_resp = win32_input_frame(true).show(ui, |ui| {
                            ui.spacing_mut().item_spacing.x = 0.0;
                            ui.horizontal(|ui| {
                                let te_id = ui.id().with(("studio_yarim_sekil_te", elem_idx));
                                let had_focus = ui.ctx().memory(|m| m.has_focus(te_id));
                                let enter_before =
                                    had_focus && ui.input(|i| i.key_pressed(egui::Key::Enter));
                                let te_out = egui::TextEdit::singleline(&mut buf)
                                    .id(te_id)
                                    .font(regular_font(10.5))
                                    .horizontal_align(Align::RIGHT)
                                    .frame(false)
                                    .desired_width(28.0)
                                    .show(ui);
                                let te_resp = te_out.response.on_hover_text(tr_en(
                                    "Yarım şekil mesafesi",
                                    "Distance between halves",
                                ));
                                if te_resp.gained_focus() {
                                    let mut st = te_out.state;
                                    let len = buf.chars().count();
                                    st.cursor.set_char_range(Some(
                                        egui::text::CCursorRange::two(
                                            egui::text::CCursor::new(0),
                                            egui::text::CCursor::new(len),
                                        ),
                                    ));
                                    st.store(ui.ctx(), te_resp.id);
                                }
                                let esc = te_resp.has_focus()
                                    && ui.input(|i| i.key_pressed(egui::Key::Escape));
                                if esc {
                                    ui.ctx().data_mut(|d| d.remove::<String>(mem_id));
                                    te_resp.surrender_focus();
                                } else if enter_before || te_resp.lost_focus() {
                                    if let Ok(v) = buf.trim().parse::<i32>() {
                                        dh = v.clamp(0, 99);
                                    }
                                    ui.ctx().data_mut(|d| d.remove::<String>(mem_id));
                                    if enter_before {
                                        te_resp.surrender_focus();
                                    }
                                } else if te_resp.has_focus() {
                                    ui.ctx().data_mut(|d| d.insert_temp(mem_id, buf));
                                } else {
                                    ui.ctx().data_mut(|d| d.remove::<String>(mem_id));
                                }

                                let arrow_btn = ui
                                    .add(
                                        egui::Button::new(
                                            egui::RichText::new("▾")
                                                .font(regular_font(9.5))
                                                .color(colors::TEXT_BLACK),
                                        )
                                        .fill(Color32::from_rgb(0xF1, 0xF5, 0xF9))
                                        .stroke(Stroke::new(0.5_f32, colors::BORDER_MID))
                                        .corner_radius(CornerRadius::ZERO)
                                        .min_size(vec2(16.0, 16.0)),
                                    )
                                    .on_hover_text(tr_en(
                                        "Yarım şekil mesafesi",
                                        "Distance between halves",
                                    ));
                                if arrow_btn.clicked() {
                                    ui.memory_mut(|m| m.toggle_popup(popup_id));
                                }
                            });
                        });
                        let resp_hover = frame_resp.response.on_hover_text(tr_en(
                            "Yarım şekil mesafesi",
                            "Distance between halves",
                        ));
                        cycle_combo_on_wheel(ui, &resp_hover, &mut dh, &dh_opts);
                        egui::popup_below_widget(
                            ui,
                            popup_id,
                            &resp_hover,
                            egui::PopupCloseBehavior::CloseOnClick,
                            |ui| {
                                ui.set_min_width(52.0);
                                for &v in &dh_opts {
                                    if ui.selectable_label(dh == v, v.to_string()).clicked() {
                                        dh = v;
                                        ui.ctx().data_mut(|d| d.remove::<String>(mem_id));
                                    }
                                }
                            },
                        );
                        if dh != el.distance_halves {
                            pending_header_dist_halves = Some(dh);
                        }
                    }
                }
            });
            if let Some(dh) = pending_header_dist_halves {
                undo.push(
                    tr_en("Yarım şekillerin mesafesi", "Distance between halves"),
                    doc,
                );
                if let Some(el) = doc.elements.get_mut(elem_idx) {
                    el.distance_halves = dh;
                    doc.dirty = true;
                }
            }

            // Thin header divider
            let div_rect = ui.available_rect_before_wrap();
            ui.painter().line_segment(
                [
                    egui::pos2(div_rect.left(), div_rect.top()),
                    egui::pos2(div_rect.right(), div_rect.top()),
                ],
                Stroke::new(1.0_f32, colors::BORDER_LIGHT),
            );
            ui.add_space(2.0);

            // ── Responsive Split: 3×2 Thumbnail Grid | Form Grid (stacks cleanly on narrow splitter) ──
            let panel_w = ui.available_width();
            let strip_max_w = (6.0_f32 * 48.0 + 5.0 * 5.0 + 4.0).min(panel_w);
            let show_thumbs = |ui: &mut Ui, doc: &mut FormDocument, undo: &mut UndoStack, state: &mut UiState| {
                egui::ScrollArea::horizontal()
                    .id_salt("elem_thumbs_scroll_studio")
                    .max_width(strip_max_w)
                    .max_height(68.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        let total = doc.elements.len();
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 5.0;
                            for i in 0..total {
                                        let is_active = state.selected_elem == i;
                                        let is_visible = state.all_elements_selected || is_active;
                                                                              let (rect, resp) = ui
                                            .allocate_exact_size(vec2(48.0, 52.0), Sense::click_and_drag());
                                        if resp.drag_started() || resp.dragged() {
                                            egui::DragAndDrop::set_payload(
                                                ui.ctx(),
                                                crate::app::ElementDragPayload(i),
                                            );
                                            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                                        }
                                        if resp.dragged() {
                                            if let Some(pointer_pos) = ui.ctx().pointer_latest_pos() {
                                                let preview_rect = Rect::from_center_size(
                                                    pointer_pos + vec2(14.0, 14.0),
                                                    vec2(56.0, 22.0),
                                                );
                                                let layer = egui::LayerId::new(
                                                    egui::Order::Tooltip,
                                                    ui.id().with("elem_drag_ghost"),
                                                );
                                                let p = ui.ctx().layer_painter(layer);
                                                p.rect_filled(preview_rect, CornerRadius::same(4), colors::WIN_BLUE);
                                                p.text(
                                                    preview_rect.center(),
                                                    egui::Align2::CENTER_CENTER,
                                                    format!(
                                                        "{}·{}",
                                                        i + 1,
                                                        element_short_tag_tr(doc.elements[i].art_tag_id)
                                                    ),
                                                    bold_font(10.0),
                                                    Color32::WHITE,
                                                );
                                            }
                                        }


                                        let thumb_rect = Rect::from_min_max(
                                            rect.min,
                                            egui::pos2(rect.right(), rect.bottom() - 15.0),
                                        );
                                        let badge_rect = Rect::from_min_max(
                                            egui::pos2(rect.left(), rect.bottom() - 15.0),
                                            rect.max,
                                        );

                                        if let Some(eg) = geom.elements.get(i) {
                                            let mut lines: Vec<(&[stoll_kalip_editoru::math::Vec2], Color32, f32)> =
                                                Vec::new();
                                            if !eg.left_polyline.is_empty() {
                                                lines.push((
                                                    &eg.left_polyline,
                                                    colors::CONTOUR_GREEN,
                                                    1.0,
                                                ));
                                            }
                                            if !eg.right_polyline.is_empty() {
                                                lines.push((
                                                    &eg.right_polyline,
                                                    colors::CONTOUR_GREEN,
                                                    1.0,
                                                ));
                                            }
                                            let b = if eg.bounds.0.is_finite() {
                                                eg.bounds
                                            } else {
                                                (-100.0, 100.0, 0.0, 200.0)
                                            };
                                            paint_shape_thumbnail(
                                                ui.painter(),
                                                thumb_rect,
                                                &lines,
                                                b,
                                                true,
                                                None,
                                            );
                                        } else {
                                            paint_shape_thumbnail(
                                                ui.painter(),
                                                thumb_rect,
                                                &[],
                                                (-100.0, 100.0, 0.0, 200.0),
                                                true,
                                                None,
                                            );
                                        }

                                        let badge_bg = if is_active {
                                            colors::WIN_BLUE_FILL
                                        } else if is_visible {
                                            Color32::from_rgb(0xEE, 0xF5, 0xFF)
                                        } else {
                                            colors::INPUT_DISABLED_BG
                                        };
                                        let badge_fg = if is_active {
                                            colors::WIN_BLUE
                                        } else if is_visible {
                                            Color32::from_rgb(0x1E, 0x40, 0xAF)
                                        } else {
                                            colors::TEXT_BLACK
                                        };
                                        ui.painter().rect_filled(badge_rect, CornerRadius::ZERO, badge_bg);
                                        ui.painter().text(
                                            badge_rect.center(),
                                            egui::Align2::CENTER_CENTER,
                                            format!("{}·{}", i + 1, element_short_tag_tr(doc.elements[i].art_tag_id)),
                                            if is_active { bold_font(9.5) } else { regular_font(9.5) },
                                            badge_fg,
                                        );

                                        let (border_col, border_w) = if is_active {
                                            (colors::WIN_BLUE, 2.0_f32)
                                        } else if resp.hovered() {
                                            (colors::WIN_BLUE, 1.3_f32)
                                        } else if is_visible {
                                            (Color32::from_rgb(0x93, 0xC5, 0xFD), 1.2_f32)
                                        } else {
                                            (colors::BORDER_DARK, 1.0_f32)
                                        };
                                        ui.painter().rect_stroke(
                                            rect,
                                            CornerRadius::same(4),
                                            Stroke::new(border_w, border_col),
                                            StrokeKind::Inside,
                                        );

                                        if resp.clicked() {
                                            if state.selected_elem == i && elem_count > 1 {
                                                // Toggle between single selected element and all elements visible
                                                state.all_elements_selected = !state.all_elements_selected;
                                            } else {
                                                if state.selected_elem != i {
                                                    crate::ui::grid_table::flush_active_grid_edit(doc, undo, state);
                                                    let old_idx = state.selected_elem;
                                                    ui.ctx().data_mut(|d| {
                                                        d.remove::<String>(ui.make_persistent_id(("studio_elem_name", old_idx)));
                                                    });
                                                }
                                                state.selected_elem = i;
                                                state.all_elements_selected = false;
                                                state.editing_cell = None;
                                                if doc.elements[i].mirrored {
                                                    state.active_table_side = LineSide::Left;
                                                    state.right_panel_collapsed = true;
                                                    if matches!(
                                                        state.table_mode,
                                                        TableMode::RightLines | TableMode::RightMarkers
                                                    ) {
                                                        state.table_mode = TableMode::LeftLines;
                                                    }
                                                } else {
                                                    state.right_panel_collapsed = false;
                                                }
                                                let active_len = if state.table_mode.is_markers() {
                                                    match state.table_mode.side() {
                                                        LineSide::Left => doc.elements[i].left_points.len(),
                                                        LineSide::Right => doc.elements[i].right_points.len(),
                                                    }
                                                } else {
                                                    doc.elements[i].lines(state.table_mode.side()).len()
                                                };
                                                if active_len > 0 {
                                                    state.select_single_row(0);
                                                    state.focused_cell = Some((0, 2));
                                                } else {
                                                    state.selected_rows.clear();
                                                    state.focused_cell = None;
                                                }
                                            }
                                        }
                            }
                        });
                    });
            };

            let show_form = |ui: &mut Ui, doc: &mut FormDocument, undo: &mut UndoStack, state: &mut UiState| {
                // Right: Structured 2-Row Form Grid
                let is_mm_mode = doc.header.input_format == InputFormat::Mm;
                let hdr = doc.header.clone();
                let (dist_from_top_rows, dist_from_top_mm) =
                    element_distance_from_top(doc, elem_idx);
                let mut pending_offset_x: Option<f64> = None;
                let mut pending_offset_x_base: Option<f64> = None;
                let mut pending_offset_x_sign: Option<SignAction> = None;
                let mut pending_offset_x_base_sign: Option<SignAction> = None;
                let mut pending_y_bottom: Option<f64> = None;
                let mut pending_y_top: Option<f64> = None;
                let mut pending_art_tag: Option<i32> = None;
                let mut pending_y_ref: Option<YReferenceLine> = None;
                let mut pending_name: Option<String> = None;

                if let Some(el) = doc.elements.get(elem_idx) {
                    ui.vertical(|ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = 8.0;

                        // ── Row A: Tür (fixed) | Ad (fixed) ──
                        let tur_w = 104.0;
                        let name_w = 88.0;

                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
                            ui.label(
                                egui::RichText::new(tr_en("Tür:", "Type:"))
                                    .font(regular_font(10.5))
                                    .color(colors::TEXT_SECONDARY),
                            );
                            if !is_secondary {
                                ui.add_enabled_ui(false, |ui| {
                                    win32_combo_scope(ui, |ui| {
                                        egui::ComboBox::from_id_salt("studio_elem_tur_primary")
                                            .width(tur_w)
                                            .selected_text(tr_en("Ana Kesim", "Basic shape"))
                                            .show_ui(ui, |_| {});
                                    });
                                });
                            } else {
                                let cur_lbl = element_art_label_tr(el.art_tag_id);
                                let mut art_id = el.art_tag_id;
                                let other_has_neck_group = doc
                                    .elements
                                    .iter()
                                    .enumerate()
                                    .any(|(i, e)| i != elem_idx && matches!(e.art_tag_id, 2 | 7));
                                let allowed_types: Vec<(i32, &'static str)> =
                                    SECONDARY_ELEMENT_TYPES
                                        .iter()
                                        .copied()
                                        .filter(|&(id, _)| {
                                            !(matches!(id, 2 | 7) && other_has_neck_group)
                                        })
                                        .collect();
                                let combo_resp = win32_combo_scope(ui, |ui| {
                                    egui::ComboBox::from_id_salt("studio_elem_tur_secondary")
                                        .width(tur_w)
                                        .selected_text(cur_lbl)
                                        .show_ui(ui, |ui| {
                                            for &(id, _) in &allowed_types {
                                                ui.selectable_value(
                                                    &mut art_id,
                                                    id,
                                                    element_art_label_tr(id),
                                                );
                                            }
                                        })
                                        .response
                                });
                                let art_ids: Vec<i32> =
                                    allowed_types.iter().map(|&(id, _)| id).collect();
                                cycle_combo_on_wheel(ui, &combo_resp, &mut art_id, &art_ids);
                                if art_id != el.art_tag_id {
                                    pending_art_tag = Some(art_id);
                                }
                            }

                            ui.label(
                                egui::RichText::new(tr_en("Ad:", "Name:"))
                                    .font(regular_font(10.5))
                                    .color(colors::TEXT_SECONDARY),
                            );
                            let name_mem_id = ui.make_persistent_id(("studio_elem_name", elem_idx));
                            let mut name_buf: String = ui
                                .ctx()
                                .data_mut(|d| d.get_temp::<String>(name_mem_id))
                                .unwrap_or_else(|| el.name.clone());
                            let mut name_resp_opt: Option<egui::Response> = None;
                            win32_input_frame(true).show(ui, |ui| {
                                let resp = ui.add(
                                    egui::TextEdit::singleline(&mut name_buf)
                                        .font(regular_font(10.5))
                                        .frame(false)
                                        .desired_width(name_w),
                                );
                                name_resp_opt = Some(resp);
                            });
                            if let Some(resp) = name_resp_opt {
                                let enter =
                                    resp.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                                let esc = resp.has_focus()
                                    && ui.input(|i| i.key_pressed(egui::Key::Escape));
                                if esc {
                                    ui.ctx().data_mut(|d| d.remove::<String>(name_mem_id));
                                    resp.surrender_focus();
                                } else if enter || resp.lost_focus() {
                                    if name_buf != el.name {
                                        pending_name = Some(name_buf);
                                    }
                                    ui.ctx().data_mut(|d| d.remove::<String>(name_mem_id));
                                    if enter {
                                        resp.surrender_focus();
                                    }
                                } else if resp.has_focus() {
                                    ui.ctx().data_mut(|d| d.insert_temp(name_mem_id, name_buf));
                                } else {
                                    ui.ctx().data_mut(|d| d.remove::<String>(name_mem_id));
                                }
                            }
                        });

                        // ── Row B: X & Y Position Grid ───────────────────────────────────
                        let disp_x = if is_mm_mode {
                            format!("{:.1}", el.offset_x_mm)
                        } else {
                            format!("{:.0}", el.offset_x_stitches)
                        };
                        let disp_x_base = if is_mm_mode {
                            format!("{:.1}", el.offset_x_mm_base)
                        } else {
                            format!("{:.0}", el.offset_x_stitches_base)
                        };
                        let x_unit = if is_mm_mode {
                            "mm"
                        } else {
                            tr_en("iğne", "sts")
                        };
                        let y_unit = if is_mm_mode {
                            "mm"
                        } else {
                            tr_en("may", "rows")
                        };

                        if is_secondary {
                            let stack_xy = ui.available_width() < 250.0;
                            let mut render_x_col = |ui: &mut Ui| {
                                ui.spacing_mut().item_spacing.y = 4.0;
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 4.0;
                                    ui.label(
                                        egui::RichText::new(tr_en("x mesafesi", "x distance"))
                                            .font(bold_font(10.0))
                                            .color(colors::TEXT_BLACK),
                                    );
                                    unit_badge(ui, x_unit);
                                });
                                egui::Grid::new(("studio_x_pos_grid", elem_idx))
                                    .num_columns(2)
                                    .min_col_width(66.0)
                                    .spacing([4.0, 4.0])
                                    .show(ui, |ui| {
                                        ui.label(
                                            egui::RichText::new(tr_en(
                                                "Orta eksen:",
                                                "Center axis:",
                                            ))
                                            .font(regular_font(9.8))
                                            .color(colors::TEXT_SECONDARY),
                                        );
                                        let (edited, sign) = numeric_edit_with_sign_menu(
                                            ui,
                                            ("studio_off_x", elem_idx),
                                            disp_x.clone(),
                                            40.0,
                                            true,
                                        );
                                        if let Some(s) = sign {
                                            pending_offset_x_sign = Some(s);
                                        }
                                        if let Some(txt) = edited {
                                            if let Ok(v) =
                                                txt.trim().replace(',', ".").parse::<f64>()
                                            {
                                                if v.is_finite() {
                                                    pending_offset_x = Some(v);
                                                }
                                            }
                                        }
                                        ui.end_row();

                                        ui.label(
                                            egui::RichText::new(tr_en(
                                                "Ana kesimin\norta ekseni:",
                                                "Center axis of\nbasic shape:",
                                            ))
                                            .font(regular_font(9.5))
                                            .color(colors::TEXT_SECONDARY),
                                        );
                                        let (edited_base, sign_base) = numeric_edit_with_sign_menu(
                                            ui,
                                            ("studio_off_x_base", elem_idx),
                                            disp_x_base.clone(),
                                            40.0,
                                            true,
                                        );
                                        if let Some(s) = sign_base {
                                            pending_offset_x_base_sign = Some(s);
                                        }
                                        if let Some(txt) = edited_base {
                                            if let Ok(v) =
                                                txt.trim().replace(',', ".").parse::<f64>()
                                            {
                                                if v.is_finite() {
                                                    pending_offset_x_base = Some(v);
                                                }
                                            }
                                        }
                                        ui.end_row();
                                    });
                            };
                            let mut render_y_col = |ui: &mut Ui| {
                                ui.spacing_mut().item_spacing.y = 4.0;
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 4.0;
                                    ui.label(
                                        egui::RichText::new(tr_en("y mesafesi", "y distance"))
                                            .font(bold_font(10.0))
                                            .color(colors::TEXT_BLACK),
                                    );
                                    unit_badge(ui, y_unit);
                                });
                                let is_base = el.y_ref_line == YReferenceLine::BaseLine;
                                let mut y_ref = el.y_ref_line;
                                egui::Grid::new(("studio_y_pos_grid", elem_idx))
                                    .num_columns(2)
                                    .spacing([4.0, 4.0])
                                    .show(ui, |ui| {
                                        if win32_radio(
                                            ui,
                                            &mut y_ref,
                                            YReferenceLine::BaseLine,
                                            tr_en("Zemin çizgi", "Base line"),
                                        )
                                        .changed()
                                        {
                                            pending_y_ref = Some(y_ref);
                                        }
                                        let disp_yb = if is_mm_mode {
                                            format!("{:.1}", el.offset_y_mm)
                                        } else {
                                            format!("{:.0}", el.offset_y_rows)
                                        };
                                        if let Some(txt) = win32_numeric_text_edit(
                                            ui,
                                            ("studio_off_y_base", elem_idx),
                                            disp_yb,
                                            40.0,
                                            is_base,
                                        ) {
                                            if let Ok(v) =
                                                txt.trim().replace(',', ".").parse::<f64>()
                                            {
                                                if v.is_finite() {
                                                    pending_y_bottom = Some(v);
                                                }
                                            }
                                        }
                                        ui.end_row();

                                        if win32_radio(
                                            ui,
                                            &mut y_ref,
                                            YReferenceLine::EndLine,
                                            tr_en("Bitiş çizgisi", "End line"),
                                        )
                                        .changed()
                                        {
                                            pending_y_ref = Some(y_ref);
                                        }
                                        let top_disp = if is_mm_mode {
                                            format!("{:.1}", dist_from_top_mm)
                                        } else {
                                            format!("{:.0}", dist_from_top_rows)
                                        };
                                        if let Some(txt) = win32_numeric_text_edit(
                                            ui,
                                            ("studio_off_y_end", elem_idx),
                                            top_disp,
                                            40.0,
                                            !is_base,
                                        ) {
                                            if let Ok(v) =
                                                txt.trim().replace(',', ".").parse::<f64>()
                                            {
                                                if v.is_finite() {
                                                    pending_y_top = Some(v);
                                                }
                                            }
                                        }
                                        ui.end_row();
                                    });
                            };
                            egui::Frame::NONE
                                .fill(colors::INPUT_DISABLED_BG)
                                .corner_radius(CornerRadius::same(4))
                                .stroke(Stroke::new(1.0_f32, colors::BORDER_LIGHT))
                                .inner_margin(Margin::symmetric(6, 5))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    if stack_xy {
                                        render_x_col(ui);
                                        ui.separator();
                                        render_y_col(ui);
                                    } else {
                                        ui.columns(2, |cols| {
                                            render_x_col(&mut cols[0]);
                                            render_y_col(&mut cols[1]);
                                        });
                                    }
                                });
                        } else {
                            // Primary Element Row B: clean aligned `x mesafesi` bar
                            egui::Frame::NONE
                                .fill(colors::INPUT_DISABLED_BG)
                                .corner_radius(CornerRadius::same(4))
                                .stroke(Stroke::new(1.0_f32, colors::BORDER_LIGHT))
                                .inner_margin(Margin::symmetric(6, 5))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.vertical(|ui| {
                                        ui.spacing_mut().item_spacing.y = 4.0;
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 4.0;
                                            ui.label(
                                                egui::RichText::new(tr_en(
                                                    "x mesafesi",
                                                    "x distance",
                                                ))
                                                .font(bold_font(10.0))
                                                .color(colors::TEXT_BLACK),
                                            );
                                            unit_badge(ui, x_unit);
                                        });
                                        egui::Grid::new(("studio_x_pos_primary_grid", elem_idx))
                                            .num_columns(2)
                                            .min_col_width(66.0)
                                            .spacing([4.0, 4.0])
                                            .show(ui, |ui| {
                                                ui.label(
                                                    egui::RichText::new(tr_en(
                                                        "Orta eksen:",
                                                        "Center axis:",
                                                    ))
                                                    .font(regular_font(9.8))
                                                    .color(colors::TEXT_SECONDARY),
                                                );
                                                let (edited, sign) = numeric_edit_with_sign_menu(
                                                    ui,
                                                    ("studio_off_x", elem_idx),
                                                    disp_x,
                                                    40.0,
                                                    true,
                                                );
                                                if let Some(s) = sign {
                                                    pending_offset_x_sign = Some(s);
                                                }
                                                if let Some(txt) = edited {
                                                    if let Ok(v) =
                                                        txt.trim().replace(',', ".").parse::<f64>()
                                                    {
                                                        if v.is_finite() {
                                                            pending_offset_x = Some(v);
                                                        }
                                                    }
                                                }
                                                ui.end_row();
                                            });
                                    });
                                });
                        }
                    });
                }

                if let Some(art_id) = pending_art_tag {
                    undo.push(tr_en("Eleman türü", "Element type"), doc);
                    let default_basic_sw = doc
                        .basic_element()
                        .map(|e| e.start_width)
                        .filter(|&w| w > 0.0)
                        .unwrap_or(500.0);
                    let mut sync_mirror = false;
                    if let Some(el) = doc.elements.get_mut(elem_idx) {
                        el.art_tag_id = art_id;
                        let new_t = el.element_type();
                        if new_t == ElementType::Gore && el.start_width <= 0.0 {
                            el.start_width = default_basic_sw;
                        } else if matches!(
                            new_t,
                            ElementType::Neckline
                                | ElementType::Armhole
                                | ElementType::Opening
                                | ElementType::Hole
                        ) {
                            el.start_width = 0.0;
                        }
                        recalc_all_auto_line_functions(el);
                        sync_mirror = el.mirrored;
                        doc.dirty = true;
                    }
                    if sync_mirror {
                        sync_mirrored_right_lines(doc, elem_idx);
                    }
                }
                if let Some(new_name) = pending_name {
                    undo.push(tr_en("Eleman adı", "Element name"), doc);
                    if let Some(el) = doc.elements.get_mut(elem_idx) {
                        el.name = new_name;
                        doc.dirty = true;
                    }
                }
                if let Some(y_ref) = pending_y_ref {
                    undo.push(tr_en("Referans çizgisi", "Reference line"), doc);
                    if let Some(el) = doc.elements.get_mut(elem_idx) {
                        el.y_ref_line = y_ref;
                        doc.dirty = true;
                    }
                }

                if let Some(sign) = pending_offset_x_sign {
                    undo.push(tr_en("Orta eksen", "Center axis"), doc);
                    if let Some(el) = doc.elements.get_mut(elem_idx) {
                        let apply_sign = |val: f64| match sign {
                            SignAction::Minus => -val.abs(),
                            SignAction::Plus => val.abs(),
                        };
                        if is_mm_mode {
                            let v = apply_sign(el.offset_x_mm);
                            el.offset_x_mm = round2(v);
                            el.offset_x_stitches = mm_to_stitches(v, &hdr) as f64;
                        } else {
                            let st = apply_sign(el.offset_x_stitches.round());
                            el.offset_x_stitches = st;
                            el.offset_x_mm = round2(stitches_to_mm(st as i32, &hdr));
                        }
                        doc.dirty = true;
                    }
                }
                if let Some(sign) = pending_offset_x_base_sign {
                    undo.push(
                        tr_en("Ana kesimin orta ekseni", "Center axis of basic shape"),
                        doc,
                    );
                    if let Some(el) = doc.elements.get_mut(elem_idx) {
                        let apply_sign = |val: f64| match sign {
                            SignAction::Minus => -val.abs(),
                            SignAction::Plus => val.abs(),
                        };
                        if is_mm_mode {
                            let v = apply_sign(el.offset_x_mm_base);
                            el.offset_x_mm_base = round2(v);
                            el.offset_x_stitches_base = mm_to_stitches(v, &hdr) as f64;
                        } else {
                            let st = apply_sign(el.offset_x_stitches_base.round());
                            el.offset_x_stitches_base = st;
                            el.offset_x_mm_base = round2(stitches_to_mm(st as i32, &hdr));
                        }
                        doc.dirty = true;
                    }
                }
                if let Some(v) = pending_offset_x {
                    undo.push(tr_en("Orta eksen", "Center axis"), doc);
                    if let Some(el) = doc.elements.get_mut(elem_idx) {
                        if is_mm_mode {
                            el.offset_x_mm = round2(v);
                            el.offset_x_stitches = mm_to_stitches(v, &hdr) as f64;
                        } else {
                            let st = v.round();
                            el.offset_x_stitches = st;
                            el.offset_x_mm = round2(stitches_to_mm(st as i32, &hdr));
                        }
                        doc.dirty = true;
                    }
                }
                if let Some(v) = pending_offset_x_base {
                    undo.push(
                        tr_en("Ana kesimin orta ekseni", "Center axis of basic shape"),
                        doc,
                    );
                    if let Some(el) = doc.elements.get_mut(elem_idx) {
                        if is_mm_mode {
                            el.offset_x_mm_base = round2(v);
                            el.offset_x_stitches_base = mm_to_stitches(v, &hdr) as f64;
                        } else {
                            let st = v.round();
                            el.offset_x_stitches_base = st;
                            el.offset_x_mm_base = round2(stitches_to_mm(st as i32, &hdr));
                        }
                        doc.dirty = true;
                    }
                }
                if let Some(v) = pending_y_bottom {
                    let snap = doc.clone();
                    match set_element_distance_from_bottom(doc, elem_idx, v, is_mm_mode) {
                        Ok(()) => undo.push(tr_en("y mesafesi", "y distance"), &snap),
                        Err(e) => state.set_status(e, true),
                    }
                }
                if let Some(v) = pending_y_top {
                    let snap = doc.clone();
                    match set_element_distance_from_top(doc, elem_idx, v, is_mm_mode) {
                        Ok(()) => undo.push(tr_en("y mesafesi", "y distance"), &snap),
                        Err(e) => state.set_status(e, true),
                    }
                }
            };

            egui::ScrollArea::vertical()
                .id_salt("elemanlar_body_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 6.0;
                        show_thumbs(ui, doc, undo, state);
                        show_form(ui, doc, undo, state);
                    });
                });
        });
}

fn unit_badge(ui: &mut Ui, unit: &str) {
    let galley = ui
        .painter()
        .layout_no_wrap(unit.to_owned(), regular_font(9.5), colors::TEXT_SECONDARY);
    let (rect, _) = ui.allocate_exact_size(vec2(galley.size().x + 10.0, 16.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::same(3), colors::CARD_BG);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(3),
        Stroke::new(1.0_f32, colors::BORDER_LIGHT),
        StrokeKind::Inside,
    );
    ui.painter().galley(
        egui::pos2(
            rect.center().x - galley.size().x * 0.5,
            rect.center().y - galley.size().y * 0.5,
        ),
        galley,
        colors::TEXT_SECONDARY,
    );
}
