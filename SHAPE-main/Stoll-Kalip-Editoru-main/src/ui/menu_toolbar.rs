use egui::{
    vec2, Color32, CornerRadius, Frame, Margin, Rect, Sense, Stroke, Ui,
};

use stoll_kalip_editoru::catalog::UiTheme;
use stoll_kalip_editoru::i18n::{is_en, tr_en, LangPreference};
use stoll_kalip_editoru::model::{FormDocument, InputFormat, LineSide, UndoStack};

use crate::ui::grid_table::flush_active_grid_edit;
use crate::ui::icons::{paint_icon, paint_studio_glyph, IconKind, StudioGlyph};
use crate::ui::theme::{
    apply_win32_theme, bold_font, card_bg, colors, regular_font, set_classic_theme, ui_radius,
    win32_numeric_text_edit,
};
use crate::ui::{AppAction, OpenDocSummary, SignMode, TableMode, UiState};

/// Render the top Menu Bar (`Dosya`, `Düzenle`, `Görünüm`, `Çizgiler-Giriş`, `Tablolar`, `Pencere`, `?`).
pub fn show_menu_bar(
    ui: &mut Ui,
    doc: &mut FormDocument,
    undo: &mut UndoStack,
    state: &mut UiState,
    open_docs: &[OpenDocSummary],
    compare_active: bool,
    actions: &mut Vec<AppAction>,
) {
    let editable = !compare_active;
    let can_undo = editable && undo.can_undo();
    let can_redo = editable && undo.can_redo();
    let elem = doc.elements.get(state.selected_elem);
    let mirrored = elem.map(|e| e.mirrored).unwrap_or(true);

    Frame::NONE
        .fill(colors::MENU_BG)
        .inner_margin(Margin {
            left: 2,
            right: 4,
            top: 2,
            bottom: 2,
        })
        .show(ui, |ui| {
            egui::menu::bar(ui, |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;

                // ── Dosya ───────────────────────────────────────────────────────
                ui.menu_button(tr_en("Dosya", "File"), |ui| {
                    ui.set_min_width(240.0);
                    if menu_item(ui, tr_en("Yeni", "New"), "Ctrl+N", true) {
                        actions.push(AppAction::NewFile);
                        ui.close_menu();
                    }
                    if menu_item(
                        ui,
                        tr_en("Aç  .shv Kalıbı [mm] ...", "Open .shv Shape [mm] ..."),
                        "Ctrl+O",
                        true,
                    ) {
                        actions.push(AppAction::OpenShv);
                        ui.close_menu();
                    }
                    if menu_item(
                        ui,
                        tr_en("Aç  .shp Kalıbı  [İlmek] ...", "Open .shp Shape [Stitches] ..."),
                        "",
                        true,
                    ) {
                        actions.push(AppAction::OpenShp);
                        ui.close_menu();
                    }
                    if menu_item(
                        ui,
                        tr_en(
                            "Kalıpları Karşılaştır (Hayalet) ...",
                            "Compare Shapes (Ghost) ...",
                        ),
                        "",
                        true,
                    ) {
                        actions.push(AppAction::OpenCompareDialog);
                        ui.close_menu();
                    }
                    ui.separator();

                    ui.add_enabled_ui(editable, |ui| {
                        ui.menu_button(tr_en("Veri al ...", "Import ..."), |ui| {
                            if ui.button(tr_en(".dxf-kesimi ...", ".dxf shape ...")).clicked() {
                                actions.push(AppAction::ImportDxf);
                                ui.close_menu();
                            }
                            if ui
                                .button(tr_en(
                                    "Harici tablo (.csv / .tsv) ...",
                                    "External table (.csv / .tsv) ...",
                                ))
                                .clicked()
                            {
                                actions.push(AppAction::ImportExternalTable);
                                ui.close_menu();
                            }
                            let _ = menu_item(ui, tr_en(".shpx-kesimi ...", ".shpx shape ..."), "", false);
                            let _ = menu_item(
                                ui,
                                tr_en(".GKS ölçülendirme kalıbı ...", ".GKS grading shape ..."),
                                "",
                                false,
                            );
                        });

                        ui.menu_button(tr_en("Veri aktar ...", "Export ..."), |ui| {
                            if ui
                                .button(tr_en(".shp/.shv M1-Formatında", ".shp/.shv M1 Format"))
                                .clicked()
                            {
                                actions.push(AppAction::SaveAs);
                                ui.close_menu();
                            }
                            if ui
                                .button(tr_en("Çizgi tablosu (.csv) ...", "Line table (.csv) ..."))
                                .clicked()
                            {
                                actions.push(AppAction::ExportCsvTable);
                                ui.close_menu();
                            }
                            let _ = menu_item(ui, tr_en(".shpx-kesimi ...", ".shpx shape ..."), "", false);
                            let _ = menu_item(ui, ".ssf ...", "", false);
                        });
                    });
                    ui.separator();

                    ui.menu_button(
                        tr_en("Aç  standart özellikler ...", "Open standard attributes ..."),
                        |ui| {
                            ui.menu_button("Stoll", |ui| {
                                for (label, kind) in [
                                    (tr_en("Standart", "Standard"), "defaultform.shp"),
                                    (tr_en("k&w beden", "k&w body"), "defaultformk&wbody.shp"),
                                    (tr_en("k&w kol", "k&w sleeve"), "defaultformk&wsleeve.shp"),
                                    (
                                        tr_en("k&w yaka kesimi", "k&w neckline"),
                                        "defaultformk&wneck.shp",
                                    ),
                                ] {
                                    if ui.button(label).clicked() {
                                        actions.push(AppAction::OpenPresetFile { kind });
                                        ui.close_menu();
                                    }
                                }
                            });
                            ui.menu_button(tr_en("Kendinin / Özel", "Own / Custom"), |ui| {
                                for (label, kind) in [
                                    (tr_en("Standart", "Standard"), "defaultform_user.shp"),
                                    (
                                        tr_en("k&w beden", "k&w body"),
                                        "defaultformk&wbody_user.shp",
                                    ),
                                    (
                                        tr_en("k&w kol", "k&w sleeve"),
                                        "defaultformk&wsleeve_user.shp",
                                    ),
                                    (
                                        tr_en("k&w yaka kesimi", "k&w neckline"),
                                        "defaultformk&wneck_user.shp",
                                    ),
                                ] {
                                    if ui.button(label).clicked() {
                                        actions.push(AppAction::OpenPresetFile { kind });
                                        ui.close_menu();
                                    }
                                }
                            });
                        },
                    );
                    ui.separator();

                    ui.add_enabled_ui(editable, |ui| {
                        ui.menu_button(
                            tr_en("çevrim ve giriş formatı ...", "Convert & input format ..."),
                            |ui| {
                                let fmt = doc.header.input_format;
                                if ui
                                    .add_enabled(
                                        fmt != InputFormat::Steps,
                                        egui::Button::new(tr_en(
                                            "İlmekler => Basamaklar",
                                            "Stitches => Steps",
                                        )),
                                    )
                                    .clicked()
                                {
                                    actions.push(AppAction::ConvertFormat(InputFormat::Steps));
                                    ui.close_menu();
                                }
                                if ui
                                    .add_enabled(
                                        fmt != InputFormat::Stitches,
                                        egui::Button::new(tr_en(
                                            "Basamaklar => İlmekler",
                                            "Steps => Stitches",
                                        )),
                                    )
                                    .clicked()
                                {
                                    actions.push(AppAction::ConvertFormat(InputFormat::Stitches));
                                    ui.close_menu();
                                }
                            },
                        );
                    });
                    ui.separator();

                    if menu_item(ui, tr_en("Kaydet", "Save"), "Ctrl+S", editable) {
                        actions.push(AppAction::Save);
                        ui.close_menu();
                    }
                    let any_dirty = open_docs.iter().any(|d| d.dirty);
                    if menu_item(
                        ui,
                        tr_en("Tümünü Kaydet", "Save All"),
                        "Ctrl+Shift+S",
                        any_dirty,
                    ) {
                        actions.push(AppAction::SaveAll);
                        ui.close_menu();
                    }
                    if menu_item(ui, tr_en("Adıyla kaydet...", "Save As..."), "F12", editable) {
                        actions.push(AppAction::SaveAs);
                        ui.close_menu();
                    }
                    if menu_item(
                        ui,
                        tr_en(
                            "Yeniden hesapla ve adıyla kayıt et...",
                            "Recalculate & Save As...",
                        ),
                        "",
                        editable,
                    ) {
                        actions.push(AppAction::RecalcSaveAs);
                        ui.close_menu();
                    }
                    ui.separator();

                    if menu_item(
                        ui,
                        tr_en("DXF-Çizim aracı...", "DXF Drawing tool..."),
                        "",
                        false,
                    ) {
                        ui.close_menu();
                    }
                    ui.separator();
                    if menu_item(
                        ui,
                        tr_en("Sayfa görünümü", "Print Preview"),
                        "",
                        editable,
                    ) {
                        actions.push(AppAction::ShowPrintPreview);
                        ui.close_menu();
                    }
                    if menu_item(ui, tr_en("Yazdır...", "Print..."), "", editable) {
                        actions.push(AppAction::PrintDocument);
                        ui.close_menu();
                    }
                    ui.separator();

                    if menu_item(
                        ui,
                        tr_en("Ayarları Dışa Aktar...", "Export Settings..."),
                        "",
                        true,
                    ) {
                        actions.push(AppAction::ExportSettingsBundle);
                        ui.close_menu();
                    }
                    if menu_item(
                        ui,
                        tr_en("Ayarları İçe Aktar...", "Import Settings..."),
                        "",
                        true,
                    ) {
                        actions.push(AppAction::ImportSettingsBundle);
                        ui.close_menu();
                    }
                    ui.separator();

                    if state.recent_files.is_empty() {
                        menu_item(ui, tr_en("Son dosya", "Recent file"), "", false);
                    } else {
                        let recent = state.recent_files.clone();
                        for (idx, path) in recent.iter().take(6).enumerate() {
                            let lbl = format!("{}  {}", idx + 1, path.display());
                            if ui.button(lbl).clicked() {
                                actions.push(AppAction::OpenPath(path.clone()));
                                ui.close_menu();
                            }
                        }
                    }
                    ui.separator();

                    if menu_item(ui, tr_en("Kapat", "Close"), "Ctrl+W", true) {
                        actions.push(AppAction::CloseActiveDoc);
                        ui.close_menu();
                    }
                    if menu_item(ui, tr_en("Bitir", "Exit"), "Alt+F4", true) {
                        actions.push(AppAction::Exit);
                        ui.close_menu();
                    }
                });

                // ── Düzenle ─────────────────────────────────────────────────────
                ui.menu_button(tr_en("Düzenle", "Edit"), |ui| {
                    ui.set_min_width(240.0);
                    let in_markers = state.table_mode.is_markers();
                    let has_copied = if in_markers {
                        !state.copied_markers.is_empty()
                    } else {
                        !state.copied_lines.is_empty()
                            || stoll_kalip_editoru::win_clipboard::clipboard_has_lines()
                    };
                    let has_sel = !state.selected_rows.is_empty();
                    let can_del = if in_markers {
                        has_sel
                    } else {
                        doc.elements
                            .get(state.selected_elem)
                            .map(|el| {
                                let side = state.table_mode.side();
                                state
                                    .selected_rows
                                    .iter()
                                    .any(|&r| r < el.lines(side).len() && !el.is_base_line_row(side, r))
                            })
                            .unwrap_or(false)
                    };

                    if menu_item(ui, tr_en("Geri Al", "Undo"), "Ctrl+Z", can_undo) {
                        actions.push(AppAction::Undo);
                        ui.close_menu();
                    }
                    if menu_item(ui, tr_en("İleri Al", "Redo"), "Ctrl+Y", can_redo) {
                        actions.push(AppAction::Redo);
                        ui.close_menu();
                    }
                    ui.separator();
                    if menu_item(ui, tr_en("Kopyala", "Copy"), "Ctrl+C", editable && has_sel) {
                        actions.push(if in_markers {
                            AppAction::CopySelectedMarkers
                        } else {
                            AppAction::CopySelectedLines
                        });
                        ui.close_menu();
                    }
                    if menu_item(
                        ui,
                        tr_en("Ekle+Yapıştır", "Insert+Paste"),
                        "Ctrl+Shift+V",
                        editable && has_copied,
                    ) {
                        actions.push(if in_markers {
                            AppAction::PasteInsertMarkers
                        } else {
                            AppAction::PasteInsertLines
                        });
                        ui.close_menu();
                    }
                    if menu_item(
                        ui,
                        tr_en("Üzerine Yapıştır", "Paste Overwrite"),
                        "Ctrl+V",
                        editable && has_copied,
                    ) {
                        actions.push(if in_markers {
                            AppAction::PasteReplaceMarkers
                        } else {
                            AppAction::PasteReplaceLines
                        });
                        ui.close_menu();
                    }
                    ui.separator();
                    if menu_item(
                        ui,
                        tr_en("Seçili Satırı Sil", "Delete Selected Row"),
                        "Delete",
                        editable && can_del,
                    ) {
                        actions.push(if in_markers {
                            AppAction::DeleteSelectedMarker
                        } else {
                            AppAction::DeleteSelectedLines
                        });
                        ui.close_menu();
                    }
                });

                // ── Görünüm ─────────────────────────────────────────────────────
                ui.menu_button(tr_en("Görünüm", "View"), |ui| {
                    ui.set_min_width(230.0);
                    if ui
                        .checkbox(
                            &mut state.always_on_top,
                            tr_en("Her zaman ön planda", "Always on top"),
                        )
                        .clicked()
                    {
                        actions.push(AppAction::ToggleAlwaysOnTop);
                        ui.close_menu();
                    }
                    if ui
                        .checkbox(
                            &mut state.show_graphics,
                            tr_en("Grafiği göster", "Show graphics"),
                        )
                        .clicked()
                    {
                        actions.push(AppAction::ToggleGraphics);
                        ui.close_menu();
                    }
                    let prev_hide_ro = state.hide_readonly_columns;
                    if ui
                        .checkbox(
                            &mut state.hide_readonly_columns,
                            tr_en(
                                "Düzenlenemeyen sütunları gizle",
                                "Hide read-only columns",
                            ),
                        )
                        .clicked()
                    {
                        if state.hide_readonly_columns != prev_hide_ro {
                            let new_hide_ro = state.hide_readonly_columns;
                            state.hide_readonly_columns = prev_hide_ro;
                            flush_active_grid_edit(doc, undo, state);
                            state.hide_readonly_columns = new_hide_ro;
                        }
                        ui.close_menu();
                    }
                    if ui
                        .checkbox(
                            &mut state.preset_name_as_comment,
                            tr_en(
                                "Yorum olarak standart nitelikler",
                                "Standard attributes as comment",
                            ),
                        )
                        .clicked()
                    {
                        ui.close_menu();
                    }
                    ui.separator();
                    let prev_detail = state.show_detail_columns;
                    ui.checkbox(
                        &mut state.show_detail_columns,
                        tr_en(
                            "Detay sütunları göster (14 sütun)",
                            "Show detail columns (14 columns)",
                        ),
                    );
                    if state.show_detail_columns != prev_detail {
                        let new_detail = state.show_detail_columns;
                        state.show_detail_columns = prev_detail;
                        flush_active_grid_edit(doc, undo, state);
                        state.show_detail_columns = new_detail;
                    }
                    ui.checkbox(
                        &mut state.show_dimensions,
                        tr_en("Kanvas ölçü etiketleri", "Canvas dimension labels"),
                    );
                    ui.separator();
                    if ui
                        .checkbox(
                            &mut state.show_status_bar,
                            tr_en("Statü çubuğu", "Status bar"),
                        )
                        .clicked()
                    {
                        ui.close_menu();
                    }
                    if ui
                        .checkbox(
                            &mut state.toolbars.standard,
                            tr_en("Araç çubuğu", "Toolbar"),
                        )
                        .clicked()
                    {
                        ui.close_menu();
                    }
                    ui.separator();
                    ui.menu_button(tr_en("Görünüm Teması", "Appearance Theme"), |ui| {
                        ui.set_min_width(190.0);
                        let mut next_theme = state.user_settings.ui_theme;
                        if ui
                            .radio_value(
                                &mut next_theme,
                                UiTheme::Modern,
                                tr_en("Modern Stüdyo", "Modern Studio"),
                            )
                            .clicked()
                        {
                            state.user_settings.ui_theme = UiTheme::Modern;
                            set_classic_theme(false);
                            apply_win32_theme(ui.ctx());
                            actions.push(AppAction::SaveUserSettings);
                            ui.close_menu();
                        }
                        if ui
                            .radio_value(
                                &mut next_theme,
                                UiTheme::StollClassic,
                                tr_en("Klasik Stoll M1plus", "Classic Stoll M1plus"),
                            )
                            .clicked()
                        {
                            state.user_settings.ui_theme = UiTheme::StollClassic;
                            set_classic_theme(true);
                            apply_win32_theme(ui.ctx());
                            actions.push(AppAction::SaveUserSettings);
                            ui.close_menu();
                        }
                    });
                    ui.menu_button(tr_en("Dil / Language", "Language / Dil"), |ui| {
                        ui.set_min_width(170.0);
                        let mut next_lang = state.user_settings.language;
                        if ui
                            .radio_value(
                                &mut next_lang,
                                LangPreference::Auto,
                                tr_en("Otomatik", "Auto"),
                            )
                            .clicked()
                        {
                            state.user_settings.language = LangPreference::Auto;
                            actions.push(AppAction::LanguageChanged);
                            ui.close_menu();
                        }
                        if ui
                            .radio_value(&mut next_lang, LangPreference::Tr, "Türkçe")
                            .clicked()
                        {
                            state.user_settings.language = LangPreference::Tr;
                            actions.push(AppAction::LanguageChanged);
                            ui.close_menu();
                        }
                        if ui
                            .radio_value(&mut next_lang, LangPreference::En, "English")
                            .clicked()
                        {
                            state.user_settings.language = LangPreference::En;
                            actions.push(AppAction::LanguageChanged);
                            ui.close_menu();
                        }
                    });
                    ui.menu_button(tr_en("Satır Özellikleri", "Row Properties"), |ui| {
                        ui.set_min_width(220.0);
                        ui.horizontal(|ui| {
                            ui.label(tr_en("Satır yüksekliği:", "Row height:"));
                            let cur_rh = state.user_settings.grid_row_height.unwrap_or(28.0);
                            if ui.small_button(" - ").clicked() {
                                let next = (cur_rh - 1.0).clamp(16.0, 48.0).round();
                                state.user_settings.grid_row_height = Some(next);
                                actions.push(AppAction::SaveUserSettings);
                            }
                            ui.label(format!("{:.0} px", cur_rh));
                            if ui.small_button(" + ").clicked() {
                                let next = (cur_rh + 1.0).clamp(16.0, 48.0).round();
                                state.user_settings.grid_row_height = Some(next);
                                actions.push(AppAction::SaveUserSettings);
                            }
                            if ui.small_button(tr_en("Otomatik", "Auto")).clicked() {
                                state.user_settings.grid_row_height = None;
                                actions.push(AppAction::SaveUserSettings);
                            }
                        });
                        if ui
                            .checkbox(
                                &mut state.user_settings.bold_grid_values,
                                tr_en("Tablo değerlerini koyu yaz", "Bold table values"),
                            )
                            .changed()
                        {
                            actions.push(AppAction::SaveUserSettings);
                        }
                    });
                });

                // ── Çizgiler-Giriş ──────────────────────────────────────────────
                ui.menu_button(tr_en("Çizgiler-Giriş", "Lines-Input"), |ui| {
                    ui.set_min_width(220.0);
                    if ui
                        .radio_value(
                            &mut state.sign_mode,
                            SignMode::Cartesian,
                            tr_en(
                                "+: Sağa doğru, -: Sola doğru",
                                "+: To the right, -: To the left",
                            ),
                        )
                        .clicked()
                    {
                        ui.close_menu();
                    }
                    if ui
                        .radio_value(
                            &mut state.sign_mode,
                            SignMode::Knitting,
                            tr_en("+: Arttır, -: Reglan", "+: Widening, -: Narrowing"),
                        )
                        .clicked()
                    {
                        ui.close_menu();
                    }
                    ui.separator();
                    ui.add_enabled_ui(editable, |ui| {
                        let mut tip_a = doc.header.hand_knitting_method;
                        if ui
                            .checkbox(
                                &mut tip_a,
                                tr_en(
                                    "Kalıb örnekleri için tip A",
                                    "Type A for shape samples",
                                ),
                            )
                            .changed()
                        {
                            undo.push(
                                tr_en(
                                    "Kalıb örnekleri için tip A",
                                    "Type A for shape samples",
                                ),
                                doc,
                            );
                            doc.header.hand_knitting_method = tip_a;
                            doc.dirty = true;
                            ui.close_menu();
                        }
                        ui.separator();
                        ui.menu_button(tr_en("Başlama", "Start"), |ui| {
                            let mut fst = doc.header.form_start_type;
                            if ui
                                .radio_value(
                                    &mut fst,
                                    1,
                                    tr_en("Önce arttır sonra ör", "Widen first, then knit"),
                                )
                                .changed()
                            {
                                undo.push(tr_en("Başlama tipi", "Start type"), doc);
                                doc.header.form_start_type = fst;
                                doc.dirty = true;
                                ui.close_menu();
                            }
                            if ui
                                .radio_value(
                                    &mut fst,
                                    2,
                                    tr_en("Önce ör sonra arttır", "Knit first, then widen"),
                                )
                                .changed()
                            {
                                undo.push(tr_en("Başlama tipi", "Start type"), doc);
                                doc.header.form_start_type = fst;
                                doc.dirty = true;
                                ui.close_menu();
                            }
                        });
                    });
                });

                // ── Tablolar ────────────────────────────────────────────────────
                let switch_table_mode = |doc: &mut FormDocument,
                                         undo: &mut UndoStack,
                                         state: &mut UiState,
                                         mode: TableMode,
                                         side: LineSide| {
                    flush_active_grid_edit(doc, undo, state);
                    state.table_mode = mode;
                    state.active_table_side = side;
                    let len = doc
                        .elements
                        .get(state.selected_elem)
                        .map(|el| {
                            if mode.is_markers() {
                                match side {
                                    LineSide::Left => el.left_points.len(),
                                    LineSide::Right => el.right_points.len(),
                                }
                            } else {
                                el.lines(side).len()
                            }
                        })
                        .unwrap_or(0);
                    if len > 0 {
                        state.select_single_row(0);
                    } else {
                        state.selected_rows.clear();
                        state.focused_cell = None;
                    }
                };
                ui.menu_button(tr_en("Tablolar", "Tables"), |ui| {
                    ui.set_min_width(200.0);
                    if menu_radio_item(
                        ui,
                        tr_en("Sol çizgiler", "Left lines"),
                        "F7",
                        state.table_mode == TableMode::LeftLines,
                        true,
                    ) {
                        switch_table_mode(doc, undo, state, TableMode::LeftLines, LineSide::Left);
                        ui.close_menu();
                    }
                    if menu_radio_item(
                        ui,
                        tr_en("Sağ çizgiler", "Right lines"),
                        "F8",
                        state.table_mode == TableMode::RightLines,
                        !mirrored,
                    ) {
                        switch_table_mode(doc, undo, state, TableMode::RightLines, LineSide::Right);
                        ui.close_menu();
                    }
                    if menu_radio_item(
                        ui,
                        tr_en("Sol işaretler", "Left markers"),
                        "F9",
                        state.table_mode == TableMode::LeftMarkers,
                        true,
                    ) {
                        switch_table_mode(doc, undo, state, TableMode::LeftMarkers, LineSide::Left);
                        ui.close_menu();
                    }
                    if menu_radio_item(
                        ui,
                        tr_en("Sağ işaretler", "Right markers"),
                        "F10",
                        state.table_mode == TableMode::RightMarkers,
                        !mirrored,
                    ) {
                        switch_table_mode(
                            doc,
                            undo,
                            state,
                            TableMode::RightMarkers,
                            LineSide::Right,
                        );
                        ui.close_menu();
                    }
                    ui.separator();
                    if menu_item(
                        ui,
                        tr_en(
                            "Tüm Kalıbı Değiştir (bütün elemanlar)",
                            "Swap Entire Shape (all elements)",
                        ),
                        "",
                        editable,
                    ) {
                        actions.push(AppAction::SwapLeftRightAll);
                        ui.close_menu();
                    }
                    if menu_item(
                        ui,
                        tr_en(
                            "Sadece Seçili Elemanı Değiştir",
                            "Swap Selected Element Only",
                        ),
                        "",
                        editable && !mirrored,
                    ) {
                        actions.push(AppAction::SwapLeftRight);
                        ui.close_menu();
                    }
                });

                // ── Pencere (Çoklu açık kalıp yönetimi) ────────────────────────
                let win_title = if open_docs.len() > 1 {
                    format!("{} ({})", tr_en("Pencere", "Window"), open_docs.len())
                } else {
                    tr_en("Pencere", "Window").to_string()
                };
                ui.menu_button(win_title, |ui| {
                    ui.set_min_width(270.0);
                    let multi = open_docs.len() > 1;
                    let any_dirty = open_docs.iter().any(|d| d.dirty);
                    if menu_item(ui, tr_en("Sonraki Kalıp", "Next Shape"), "Ctrl+Tab", multi) {
                        actions.push(AppAction::NextDoc);
                        ui.close_menu();
                    }
                    if menu_item(
                        ui,
                        tr_en("Önceki Kalıp", "Previous Shape"),
                        "Ctrl+Shift+Tab",
                        multi,
                    ) {
                        actions.push(AppAction::PrevDoc);
                        ui.close_menu();
                    }
                    ui.separator();
                    if menu_item(
                        ui,
                        tr_en("Tümünü Kaydet", "Save All"),
                        "Ctrl+Shift+S",
                        any_dirty,
                    ) {
                        actions.push(AppAction::SaveAll);
                        ui.close_menu();
                    }
                    if menu_item(
                        ui,
                        tr_en("Aktif Kalıbı Kapat", "Close Active Shape"),
                        "Ctrl+W",
                        true,
                    ) {
                        actions.push(AppAction::CloseActiveDoc);
                        ui.close_menu();
                    }
                    if !open_docs.is_empty() {
                        ui.separator();
                        for (idx, d) in open_docs.iter().enumerate() {
                            let star = if d.dirty { " *" } else { "" };
                            let lbl = format!("{}. {}{}", idx + 1, d.title, star);
                            if menu_radio_item(ui, &lbl, "", d.active, true) {
                                actions.push(AppAction::SwitchToDoc(idx));
                                ui.close_menu();
                            }
                        }
                    }
                });

                // ── ? ───────────────────────────────────────────────────────────
                ui.menu_button("?", |ui| {
                    ui.set_min_width(210.0);
                    if menu_item(ui, tr_en("Yardım konuları", "Help topics"), "F1", true) {
                        actions.push(AppAction::ShowHelp);
                        ui.close_menu();
                    }
                    if menu_item(
                        ui,
                        tr_en("Hakkında & Güncellemeler...", "About & Updates..."),
                        "",
                        true,
                    ) {
                        actions.push(AppAction::ShowAbout);
                        ui.close_menu();
                    }
                });
            });
        });

    // Thin divider below menu bar
    let rect = ui.available_rect_before_wrap();
    ui.painter().line_segment(
        [
            egui::pos2(rect.left(), rect.top()),
            egui::pos2(rect.right(), rect.top()),
        ],
        Stroke::new(1.0_f32, colors::BORDER_LIGHT),
    );
}

/// Render the streamlined Modern Light Studio single-row toolbar.
pub fn show_toolbar(
    ui: &mut Ui,
    doc: &mut FormDocument,
    undo: &mut UndoStack,
    state: &mut UiState,
    available_update_tag: Option<&str>,
    compare_active: bool,
    compare_density: Option<(f64, f64, f64)>,
    actions: &mut Vec<AppAction>,
) {
    if !state.toolbars.standard {
        return;
    }
    let can_undo = !compare_active && undo.can_undo();
    let can_redo = !compare_active && undo.can_redo();
    let elem = doc.elements.get(state.selected_elem);
    let mirrored = elem.map(|e| e.mirrored).unwrap_or(true);
    let in_markers = state.table_mode.is_markers();

    Frame::NONE
        .fill(card_bg())
        .inner_margin(Margin {
            left: 8,
            right: 8,
            top: 5,
            bottom: 5,
        })
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(4.0, 4.0);

                // ── Icon-Only File actions + Always-on-Top Pin ───────────────────
                if studio_icon_only_btn(
                    ui,
                    ChipIcon::Glyph(StudioGlyph::NewFile),
                    tr_en("Yeni Kalıp (Ctrl+N)", "New Shape (Ctrl+N)"),
                    false,
                    true,
                ) {
                    actions.push(AppAction::NewFile);
                }
                if studio_icon_only_btn(
                    ui,
                    ChipIcon::Glyph(StudioGlyph::OpenFile),
                    tr_en(
                        "Kalıp Aç (.shp / .shv) (Ctrl+O)",
                        "Open Shape (.shp / .shv) (Ctrl+O)",
                    ),
                    false,
                    true,
                ) {
                    actions.push(AppAction::OpenShp);
                }
                if studio_icon_only_btn(
                    ui,
                    ChipIcon::Glyph(StudioGlyph::SaveFile),
                    tr_en("Kalıbı Kaydet (Ctrl+S)", "Save Shape (Ctrl+S)"),
                    false,
                    !compare_active,
                ) {
                    actions.push(AppAction::Save);
                }
                if studio_icon_only_btn(
                    ui,
                    ChipIcon::Glyph(if state.always_on_top {
                        StudioGlyph::PinActive
                    } else {
                        StudioGlyph::Pin
                    }),
                    tr_en(
                        "Her Zaman Üstte (Pencereyi sabitle)",
                        "Always on Top (Pin window)",
                    ),
                    state.always_on_top,
                    true,
                ) {
                    state.always_on_top = !state.always_on_top;
                    actions.push(AppAction::ToggleAlwaysOnTop);
                }

                tb_sep(ui);

                // ── Undo / Redo ──────────────────────────────────────────────────
                if studio_icon_chip(
                    ui,
                    ChipIcon::Glyph(StudioGlyph::Undo),
                    tr_en("Geri Al", "Undo"),
                    tr_en("Geri Al (Ctrl+Z)", "Undo (Ctrl+Z)"),
                    false,
                    can_undo,
                ) {
                    actions.push(AppAction::Undo);
                }
                if studio_icon_chip(
                    ui,
                    ChipIcon::Glyph(StudioGlyph::Redo),
                    tr_en("İleri Al", "Redo"),
                    tr_en("İleri Al (Ctrl+Y)", "Redo (Ctrl+Y)"),
                    false,
                    can_redo,
                ) {
                    actions.push(AppAction::Redo);
                }

                tb_sep(ui);

                // ── 1 cm İlmek Yoğunluğu (mandatory direct toolbar input) ────────
                let (cur_dx, cur_dy, cur_base_mm) = if compare_active {
                    compare_density.unwrap_or((
                        doc.header.density_x,
                        doc.header.density_y,
                        doc.header.density_base_mm,
                    ))
                } else {
                    (
                        doc.header.density_x,
                        doc.header.density_y,
                        doc.header.density_base_mm,
                    )
                };
                let factor = (cur_base_mm / 10.0).max(0.1);
                let mut new_dx: Option<f64> = None;
                let mut new_dy: Option<f64> = None;

                ui.label(
                    egui::RichText::new(tr_en("1 cm Yoğunluk:", "1 cm Density:"))
                        .font(bold_font(11.0))
                        .color(colors::TEXT_SECONDARY),
                );

                toolbar_micro_icon(ui, IconKind::HorizontalArrow, 14.0);
                if let Some(txt) = win32_numeric_text_edit(
                    ui,
                    "tb_density_x_1cm",
                    format!("{:.2}", cur_dx / factor),
                    48.0,
                    true,
                ) {
                    if let Ok(v) = txt.trim().replace(',', ".").parse::<f64>() {
                        if v >= 0.0 && v.is_finite() {
                            let stored = if v <= 0.0 {
                                0.0
                            } else {
                                (v * factor).clamp(1.0, 500.0)
                            };
                            if (stored - cur_dx).abs() > 1e-6 {
                                new_dx = Some(stored);
                            }
                        }
                    }
                }

                toolbar_micro_icon(ui, IconKind::VerticalArrow, 14.0);
                if let Some(txt) = win32_numeric_text_edit(
                    ui,
                    "tb_density_y_1cm",
                    format!("{:.2}", cur_dy / factor),
                    48.0,
                    true,
                ) {
                    if let Ok(v) = txt.trim().replace(',', ".").parse::<f64>() {
                        if v >= 0.0 && v.is_finite() {
                            let stored = if v <= 0.0 {
                                0.0
                            } else {
                                (v * factor).clamp(1.0, 500.0)
                            };
                            if (stored - cur_dy).abs() > 1e-6 {
                                new_dy = Some(stored);
                            }
                        }
                    }
                }

                if new_dx.is_some() || new_dy.is_some() {
                    actions.push(AppAction::SetDensity {
                        density_x: new_dx,
                        density_y: new_dy,
                    });
                }

                tb_sep(ui);

                // ── Mode & View toggles ──────────────────────────────────────────
                if studio_icon_chip(
                    ui,
                    ChipIcon::Glyph(StudioGlyph::Mirror),
                    tr_en("Aynalama", "Mirroring"),
                    tr_en(
                        "Sağ tarafı otomatik aynala",
                        "Automatically mirror the right side",
                    ),
                    mirrored,
                    !compare_active,
                ) {
                    actions.push(AppAction::MirrorToggled(!mirrored));
                }

                if studio_icon_chip(
                    ui,
                    ChipIcon::Glyph(StudioGlyph::Columns),
                    tr_en("Detaylar", "Details"),
                    tr_en(
                        "Basamak, Faktör, Arta kalan ve Grup sütunlarını göster/gizle",
                        "Show/hide Step, Factor, Remainder and Group columns",
                    ),
                    state.show_detail_columns,
                    !compare_active,
                ) {
                    flush_active_grid_edit(doc, undo, state);
                    state.show_detail_columns = !state.show_detail_columns;
                }

                if studio_icon_chip(
                    ui,
                    ChipIcon::Bitmap(IconKind::LeftMarkers),
                    tr_en("İşaretler", "Markers"),
                    tr_en(
                        "Çizgiler / İşaretler görünümü arasında geçiş yap (F7/F9)",
                        "Switch between Lines / Markers view (F7/F9)",
                    ),
                    in_markers,
                    !compare_active,
                ) {
                    flush_active_grid_edit(doc, undo, state);
                    if in_markers {
                        state.table_mode = match state.active_table_side {
                            LineSide::Left => TableMode::LeftLines,
                            LineSide::Right if !mirrored => TableMode::RightLines,
                            LineSide::Right => TableMode::LeftLines,
                        };
                    } else {
                        state.table_mode = match state.active_table_side {
                            LineSide::Left => TableMode::LeftMarkers,
                            LineSide::Right if !mirrored => TableMode::RightMarkers,
                            LineSide::Right => TableMode::LeftMarkers,
                        };
                    }
                    let target_side = state.table_mode.side();
                    let len = doc
                        .elements
                        .get(state.selected_elem)
                        .map(|el| {
                            if state.table_mode.is_markers() {
                                match target_side {
                                    LineSide::Left => el.left_points.len(),
                                    LineSide::Right => el.right_points.len(),
                                }
                            } else {
                                el.lines(target_side).len()
                            }
                        })
                        .unwrap_or(0);
                    if len > 0 {
                        state.select_single_row(0);
                    } else {
                        state.selected_rows.clear();
                        state.focused_cell = None;
                    }
                }

                if studio_icon_chip(
                    ui,
                    ChipIcon::Glyph(StudioGlyph::Columns),
                    tr_en("Karşılaştır", "Compare"),
                    tr_en(
                        "Birden fazla kalıbı hayalet katmanlarla üst üste karşılaştır",
                        "Compare multiple shapes overlaid as ghost layers",
                    ),
                    compare_active,
                    true,
                ) {
                    actions.push(AppAction::ToggleCompareMode);
                }

                if studio_icon_chip(
                    ui,
                    ChipIcon::Glyph(StudioGlyph::Settings),
                    tr_en("Ayarlar", "Settings"),
                    tr_en(
                        "Genel kesim verileri, varsayılan yoğunluk ve şablon ayarları",
                        "General shape data, default density and template settings",
                    ),
                    state.settings_popover_open,
                    true,
                ) {
                    state.settings_popover_open = !state.settings_popover_open;
                    if !state.settings_popover_open {
                        state.highlight_doubling_addon = false;
                    }
                }

                if studio_icon_chip(
                    ui,
                    ChipIcon::Glyph(StudioGlyph::Info),
                    tr_en("Hakkında", "About"),
                    tr_en(
                        "Uygulama hakkında, sürüm ve güncellemeler",
                        "About application, version and updates",
                    ),
                    state.about_open,
                    true,
                ) {
                    actions.push(AppAction::ShowAbout);
                }

                // ── Hakkında Yanında: Hesap Makinesi + Saat/Tarih/Gün Formu
                let clock_state_id = egui::Id::new("clock_date_form_open_state");
                let mut clock_open = ui
                    .ctx()
                    .data(|d| d.get_temp::<bool>(clock_state_id).unwrap_or(false));

                // Hesap Makinesi ve Saat/Tarih: yan yana, aynı boyutta
                if studio_icon_chip(
                    ui,
                    ChipIcon::Glyph(StudioGlyph::Info),
                    tr_en("Hesap Makinesi", "Calculator"),
                    tr_en("Sistem hesap makinesini aç", "Open system calculator"),
                    false,
                    true,
                ) {
                    open_system_calculator();
                }

                // Saat formunun açılacağı konum (butonun hemen altı)
                let clock_pos = ui.cursor().left_top();

                if studio_icon_chip(
                    ui,
                    ChipIcon::Clock,
                    tr_en("Saat ve Tarih", "Clock & Date"),
                    tr_en(
                        "Büyük saat, tarih ve gün formunu aç/kapat",
                        "Toggle large clock, date and day form",
                    ),
                    clock_open,
                    true,
                ) {
                    clock_open = !clock_open;
                }

                if clock_open {
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_millis(500));

                    let now_secs = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_secs())
                        .unwrap_or(0);

                    let local_secs = now_secs + 3 * 3600;
                    let days_since_epoch = local_secs / 86400;
                    let secs_of_day = local_secs % 86400;

                    let hour = (secs_of_day / 3600) as u32;
                    let minute = ((secs_of_day % 3600) / 60) as u32;
                    let second = (secs_of_day % 60) as u32;

                    let (year, month, day, weekday_idx) =
                        civil_from_days(days_since_epoch as i64);

                    let day_name = match weekday_idx {
                        0 => tr_en("PAZAR", "SUNDAY"),
                        1 => tr_en("PAZARTESİ", "MONDAY"),
                        2 => tr_en("SALI", "TUESDAY"),
                        3 => tr_en("ÇARŞAMBA", "WEDNESDAY"),
                        4 => tr_en("PERŞEMBE", "THURSDAY"),
                        5 => tr_en("CUMA", "FRIDAY"),
                        _ => tr_en("CUMARTESİ", "SATURDAY"),
                    };

                    let mut win_open = clock_open;
                    egui::Window::new(tr_en("Saat, Tarih ve Gün", "Time, Date & Day"))
                        .id(egui::Id::new("hesap_makinesi_alti_saat_tarih_formu"))
                        .default_pos(egui::pos2(clock_pos.x, clock_pos.y + 30.0))
                        .collapsible(false)
                        .resizable(false)
                        .open(&mut win_open)
                        .show(ui.ctx(), |win_ui| {
                            win_ui.set_min_width(300.0);
                            win_ui.vertical_centered(|win_ui| {
                                win_ui.add_space(4.0);
                                win_ui.label(
                                    egui::RichText::new(day_name)
                                        .font(bold_font(22.0))
                                        .color(colors::WIN_BLUE),
                                );
                                win_ui.add_space(4.0);
                                win_ui.label(
                                    egui::RichText::new(format!(
                                        "{:02}:{:02}:{:02}",
                                        hour, minute, second
                                    ))
                                    .font(bold_font(34.0))
                                    .color(colors::TEXT_BLACK),
                                );
                                win_ui.add_space(4.0);
                                win_ui.label(
                                    egui::RichText::new(format!(
                                        "{:02}.{:02}.{:04}",
                                        day, month, year
                                    ))
                                    .font(bold_font(22.0))
                                    .color(colors::TEXT_SECONDARY),
                                );
                                win_ui.add_space(6.0);
                            });
                        });
                    clock_open = win_open;
                }

                ui.ctx().data_mut(|d| d.insert_temp(clock_state_id, clock_open));

                if let Some(tag) = available_update_tag {
                    if studio_flashing_update_alert(ui, tag) {
                        actions.push(AppAction::ShowAbout);
                    }
                }
            });
        });

    // Crisp 1px bottom border under toolbar strip
    let rect = ui.available_rect_before_wrap();
    ui.painter().line_segment(
        [
            egui::pos2(rect.left(), rect.top()),
            egui::pos2(rect.right(), rect.top()),
        ],
        Stroke::new(1.0_f32, colors::BORDER_MID),
    );
}

fn civil_from_days(days: i64) -> (i32, u32, u32, usize) {
    let weekday = ((days + 4).rem_euclid(7)) as usize; // 1970-01-01 = Perşembe (4) -> 0=Pazar..6=Cumartesi
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    (year as i32, m as u32, d as u32, weekday)
}

#[derive(Clone, Copy)]
enum ChipIcon {
    Bitmap(IconKind),
    Glyph(StudioGlyph),
    Clock,
}

fn toolbar_micro_icon(ui: &mut Ui, kind: IconKind, size: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
    paint_icon(ui.painter(), rect, kind, true);
}

fn studio_icon_only_btn(
    ui: &mut Ui,
    icon: ChipIcon,
    tooltip: &str,
    active: bool,
    enabled: bool,
) -> bool {
    let size = vec2(26.0, 24.0);
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(size, sense);

    let (fill, border) = if !enabled {
        (colors::INPUT_DISABLED_BG, colors::BORDER_LIGHT)
    } else if active {
        (colors::WIN_BLUE_FILL, colors::WIN_BLUE)
    } else if resp.hovered() {
        (colors::WIN_BLUE_HOVER, colors::WIN_BLUE)
    } else {
        (card_bg(), colors::BORDER_MID)
    };
    let glyph_col = if !enabled {
        colors::TEXT_DISABLED
    } else if active {
        colors::WIN_BLUE
    } else {
        colors::TEXT_BLACK
    };

    let painter = ui.painter();
    painter.rect_filled(rect, ui_radius(4), fill);
    painter.rect_stroke(
        rect,
        ui_radius(4),
        Stroke::new(if active { 1.5_f32 } else { 1.0_f32 }, border),
        egui::StrokeKind::Inside,
    );

    let ic_rect = Rect::from_center_size(rect.center(), vec2(16.0, 16.0));
    match icon {
        ChipIcon::Bitmap(ic) => paint_icon(painter, ic_rect, ic, enabled),
        ChipIcon::Glyph(gl) => paint_studio_glyph(painter, ic_rect, gl, glyph_col),
        ChipIcon::Clock => paint_clock_icon(painter, ic_rect, glyph_col),
    }

    let clicked = enabled && resp.clicked();
    if !tooltip.is_empty() {
        resp.on_hover_text(tooltip);
    }
    clicked
}

fn studio_icon_chip(
    ui: &mut Ui,
    icon: ChipIcon,
    label: &str,
    tooltip: &str,
    active: bool,
    enabled: bool,
) -> bool {
    let text_col = if !enabled {
        colors::TEXT_DISABLED
    } else if active {
        colors::WIN_BLUE
    } else {
        colors::TEXT_BLACK
    };
    let font = if active { bold_font(11.0) } else { regular_font(11.0) };
    let galley = ui.painter().layout_no_wrap(label.to_owned(), font, text_col);
    let w = (18.0 + galley.size().x + 14.0).max(32.0);
    let h = 24.0;

    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(vec2(w, h), sense);

    let (fill, border) = if !enabled {
        (colors::INPUT_DISABLED_BG, colors::BORDER_LIGHT)
    } else if active {
        (colors::WIN_BLUE_FILL, colors::WIN_BLUE)
    } else if resp.hovered() {
        (colors::WIN_BLUE_HOVER, colors::WIN_BLUE)
    } else {
        (card_bg(), colors::BORDER_MID)
    };

    let painter = ui.painter();
    painter.rect_filled(rect, ui_radius(4), fill);
    painter.rect_stroke(
        rect,
        ui_radius(4),
        Stroke::new(1.0_f32, border),
        egui::StrokeKind::Inside,
    );

    let text_x = match icon {
        ChipIcon::Bitmap(ic) => {
            let ic_rect = Rect::from_min_size(
                egui::pos2(rect.left() + 6.0, rect.center().y - 7.0),
                vec2(14.0, 14.0),
            );
            paint_icon(painter, ic_rect, ic, enabled);
            ic_rect.right() + 4.0
        }
        ChipIcon::Glyph(gl) => {
            let ic_rect = Rect::from_min_size(
                egui::pos2(rect.left() + 6.0, rect.center().y - 7.0),
                vec2(14.0, 14.0),
            );
            paint_studio_glyph(painter, ic_rect, gl, text_col);
            ic_rect.right() + 4.0
        }
        ChipIcon::Clock => {
            let ic_rect = Rect::from_min_size(
                egui::pos2(rect.left() + 6.0, rect.center().y - 7.0),
                vec2(14.0, 14.0),
            );
            paint_clock_icon(painter, ic_rect, text_col);
            ic_rect.right() + 4.0
        }
    };
    painter.galley(
        egui::pos2(text_x, rect.center().y - galley.size().y * 0.5),
        galley,
        text_col,
    );

    let clicked = enabled && resp.clicked();
    if !tooltip.is_empty() {
        resp.on_hover_text(tooltip);
    }
    clicked
}

/// Saat butonu için küçük kadran simgesi.
fn paint_clock_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let stroke = Stroke::new(1.3_f32, color);
    painter.circle_stroke(c, rect.width() * 0.45, stroke);
    painter.line_segment([c, egui::pos2(c.x, c.y - 4.0)], stroke);
    painter.line_segment([c, egui::pos2(c.x + 3.0, c.y)], stroke);
}

fn studio_flashing_update_alert(ui: &mut Ui, tag: &str) -> bool {
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_millis(250));
    let t = ui.input(|i| i.time);
    let pulse = ((t * std::f64::consts::TAU * 2.0).sin() * 0.5 + 0.5) as f32;

    let label = if is_en() {
        format!("New version available ({tag})")
    } else {
        format!("Yeni sürüm çıktı ({tag})")
    };
    let text_col = Color32::from_rgb(0x99, 0x1B, 0x1B);
    let galley = ui
        .painter()
        .layout_no_wrap(label, bold_font(11.0), text_col);
    let arrow_w = 13.0;
    let size = vec2(arrow_w + galley.size().x + 18.0, 24.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());

    let fill = if resp.hovered() {
        Color32::from_rgb(0xFE, 0xCA, 0xCA)
    } else {
        Color32::from_rgb(0xFE, 0xE2, 0xE2)
    };
    let border_alpha = if resp.hovered() {
        255
    } else {
        (90.0 + pulse * 165.0).round() as u8
    };
    let border = Color32::from_rgba_unmultiplied(0xDC, 0x26, 0x26, border_alpha);

    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(4), fill);
    painter.rect_stroke(
        rect,
        CornerRadius::same(4),
        Stroke::new(2.0_f32, border),
        egui::StrokeKind::Inside,
    );
    let arrow_rect = Rect::from_min_size(
        egui::pos2(rect.left() + 6.0, rect.center().y - 5.5),
        vec2(11.0, 11.0),
    );
    paint_studio_glyph(
        painter,
        arrow_rect,
        StudioGlyph::UpdateAlert,
        Color32::from_rgb(0xDC, 0x26, 0x26),
    );
    painter.galley(
        egui::pos2(
            arrow_rect.right() + 4.0,
            rect.center().y - galley.size().y * 0.5,
        ),
        galley,
        text_col,
    );
    let clicked = resp.clicked();
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp.on_hover_text(tr_en(
        "Yeni sürüm mevcut — güncelleme detayları ve indirme için tıklayın",
        "New version available — click for update details and download",
    ));
    clicked
}

fn tb_sep(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(6.0, 22.0), Sense::hover());
    let x = rect.center().x;
    ui.painter().line_segment(
        [egui::pos2(x, rect.top() + 3.0), egui::pos2(x, rect.bottom() - 3.0)],
        Stroke::new(1.0_f32, colors::BORDER_MID),
    );
}

fn menu_item(ui: &mut Ui, label: &str, shortcut: &str, enabled: bool) -> bool {
    let btn = egui::Button::new(label).shortcut_text(shortcut);
    ui.add_enabled(enabled, btn).clicked()
}

fn menu_radio_item(
    ui: &mut Ui,
    label: &str,
    shortcut: &str,
    selected: bool,
    enabled: bool,
) -> bool {
    let prefix = if selected { "● " } else { "   " };
    let text = format!("{prefix}{label}");
    let btn = egui::Button::new(egui::RichText::new(text).font(regular_font(11.5)))
        .shortcut_text(shortcut);
    ui.add_enabled(enabled, btn).clicked()
}

fn open_system_calculator() {
    #[cfg(target_os = "windows")]
    {
        let _ = std::process::Command::new("calc.exe").spawn();
    }

    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open")
            .arg("-a")
            .arg("Calculator")
            .spawn();
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        for cmd in [
            "gnome-calculator",
            "kcalc",
            "xfce4-calculator",
            "qalculate-gtk",
            "bc",
        ] {
            if std::process::Command::new(cmd).spawn().is_ok() {
                break;
            }
        }
    }
}

/// Draw a small mini shape preview thumbnail inside `rect` (used by Left Panel element strip & Top Panel).
pub fn paint_shape_thumbnail(
    painter: &egui::Painter,
    rect: Rect,
    polylines_mm: &[(&[stoll_kalip_editoru::math::Vec2], Color32, f32)],
    bounds: (f64, f64, f64, f64),
    draw_center_axis: bool,
    selected_border: Option<Color32>,
) {
    painter.rect_filled(rect, CornerRadius::ZERO, colors::CANVAS_BLUE);

    let (min_x, max_x, min_y, max_y) = bounds;
    let span_x = (max_x - min_x).abs().max(1.0);
    let span_y = (max_y - min_y).abs().max(1.0);
    let pad = 6.0;
    let inner = rect.shrink(pad);
    if inner.width() <= 2.0 || inner.height() <= 2.0 {
        return;
    }

    let scale = (inner.width() as f64 / span_x).min(inner.height() as f64 / span_y);
    let cx_world = 0.5 * (min_x + max_x);
    let cy_world = 0.5 * (min_y + max_y);
    let to_screen = |x: f64, y: f64| -> egui::Pos2 {
        let sx = inner.center().x + ((x - cx_world) * scale) as f32;
        let sy = inner.center().y - ((y - cy_world) * scale) as f32;
        egui::pos2(sx, sy)
    };

    if draw_center_axis {
        let x0 = to_screen(0.0, 0.0).x.clamp(rect.left() + 2.0, rect.right() - 2.0);
        let mut y = rect.top() + 3.0;
        let mut long = true;
        while y < rect.bottom() - 3.0 {
            let seg = if long { 6.0 } else { 2.0 };
            let y_end = (y + seg).min(rect.bottom() - 3.0);
            painter.line_segment(
                [egui::pos2(x0, y), egui::pos2(x0, y_end)],
                Stroke::new(1.0_f32, colors::AXIS_WHITE),
            );
            y = y_end + 3.0;
            long = !long;
        }
    }

    for &(pts, color, width) in polylines_mm {
        if pts.len() >= 2 {
            let screen_pts: Vec<egui::Pos2> = pts.iter().map(|p| to_screen(p.x, p.y)).collect();
            painter.add(egui::Shape::line(screen_pts, Stroke::new(width, color)));
        }
    }

    let border_col = selected_border.unwrap_or(colors::BORDER_3D_LO);
    let border_w: f32 = if selected_border.is_some() { 1.5 } else { 1.0 };
    painter.rect_stroke(
        rect,
        CornerRadius::ZERO,
        Stroke::new(border_w, border_col),
        egui::StrokeKind::Inside,
    );
}
