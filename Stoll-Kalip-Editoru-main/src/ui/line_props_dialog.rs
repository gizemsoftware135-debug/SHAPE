use std::collections::{HashMap, HashSet};

use egui::{
    pos2, vec2, Align2, Color32, ColorImage, CornerRadius, Frame, Margin, Rect, Sense, Stroke,
    StrokeKind, TextureHandle, TextureOptions, Ui,
};

use stoll_kalip_editoru::catalog::{
    knitting_structure_name_tr, load_stoll_module_from_db, KnittingModuleInfo, ModuleCategory,
    StollCatalog, KNITTING_STRUCTURES,
};
use stoll_kalip_editoru::i18n::{is_en, tr_en};
use stoll_kalip_editoru::math::{
    apply_standard_preset_to_line, auto_sync_closing_lines, refresh_line_point_tag_ids,
    sync_mirrored_right_lines,
};
use stoll_kalip_editoru::model::{
    ConnectPoint, FormDocument, KanteChildSlot, LineFunction, LineSegment, LineSide,
    ModuleAssignment, PointEntry, PointKind, PointOffset, ShapeCutType, UndoStack,
};

use crate::ui::icons::{paint_icon, IconKind};
use crate::ui::theme::{
    bold_font, colors, combo_wheel_step, cycle_combo_on_wheel, regular_font, win32_button,
    win32_checkbox, win32_combo_scope, win32_group_box_on, win32_numeric_text_edit, win32_radio,
};
use crate::ui::{
    centered_modal_pos, modal_shadow, show_modal_backdrop, LinePropsRequest, UiState,
};

const TAB_PANE_BG: Color32 = Color32::from_rgb(0xF9, 0xF9, 0xF9);

const ZERO_GUID: &str = "{00000000-0000-0000-0000-000000000000}";
/// In Stoll `.shp`/`.shv`, `FuerAlleStrickarten = 2147483647` (`INT_MAX`) means "per-structure" (checkbox unchecked),
/// while `0..12` is the index of the single structure applied to all knitting structures (checkbox checked).
const ALL_STRUCTURES_NONE: i64 = 2_147_483_647;

#[inline]
fn is_for_all_structures(val: i64) -> bool {
    (0..=12).contains(&val)
}

#[inline]
fn encode_for_all_structures(enabled: bool, struct_idx: usize) -> i64 {
    if enabled {
        (struct_idx.min(12)) as i64
    } else {
        ALL_STRUCTURES_NONE
    }
}

fn tab_label(idx: usize, multistage: bool) -> &'static str {
    if idx == 1 && multistage {
        return tr_en("Eksiltme M", "Narrowing M");
    }
    match idx {
        0 => tr_en("Genel", "General"),
        1 => tr_en("Reglan", "Narrowing"),
        2 => tr_en("Artırma", "Widening"),
        3 => tr_en("Remayözleme", "Bind-off"),
        4 => tr_en("Kenar düzeltme", "Fade-out"),
        5 => tr_en("Başlama", "Start"),
        6 => tr_en("Bitiş", "End"),
        7 => tr_en("Bağlantılar", "Connections"),
        _ => "",
    }
}

fn line_function_label(func: LineFunction) -> &'static str {
    match func {
        LineFunction::None => "",
        LineFunction::Narrowing => tr_en("Reglan", "Narrowing"),
        LineFunction::Widening => tr_en("Artırma", "Widening"),
        LineFunction::BindOff => tr_en("Remayözleme", "Bind-off"),
        LineFunction::FadeOut => tr_en("Kenar düzeltimi", "Fade-out"),
        LineFunction::Gore => tr_en("Tiktak", "Gore"),
        LineFunction::BaseLine => tr_en("Temel", "Base"),
        LineFunction::NarrowingMulti => tr_en("Reglan M", "Narrowing M"),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PreviewCategory {
    Narrowing,
    NarrowingMultistage,
    Widening,
    BindOff,
    BindOffCa,
    FadeOut,
    PointStart,
    PointStartVneck,
    PointEnd,
}

impl PreviewCategory {
    fn to_module_category(self) -> ModuleCategory {
        match self {
            Self::Narrowing => ModuleCategory::Narrowing,
            Self::NarrowingMultistage => ModuleCategory::NarrowingMultistage,
            Self::Widening => ModuleCategory::Widening,
            Self::BindOff => ModuleCategory::BindOff,
            Self::BindOffCa => ModuleCategory::BindOffCa,
            Self::FadeOut => ModuleCategory::FadeOut,
            Self::PointStart => ModuleCategory::Start,
            Self::PointStartVneck => ModuleCategory::StartVneck,
            Self::PointEnd => ModuleCategory::End,
        }
    }
}

/// Modal 8-tab Line Properties Dialog (`M3_LinePropSheet`, `DIALOG 4266`–`4273`,
/// Screenshots `222026.png`–`222125.png`).
pub struct LinePropsDialogState {
    active_req: Option<LinePropsRequest>,
    /// Snapshot of original `LineSegment` to track dirty state for `Uygula` enablement (`DLG-09`).
    original: LineSegment,
    /// Working clone of the target `LineSegment` so `İptal` discards all edits cleanly.
    working: LineSegment,
    /// Active tab `0..=7`.
    active_tab: usize,
    /// Selected knitting-structure row (`0..12`) for each of the 6 module-bearing tabs
    /// (`0=Reglan, 1=Artırma, 2=Remayözleme, 3=Kenar düzeltme, 4=Başlama, 5=Bitiş`).
    selected_struct: [usize; 6],
    /// Optional delayed-narrowing flag (`Reglanı gecikmeli uygula` — unchecked by default matching `222038.png`).
    reglan_delayed: bool,
    /// Multi-stage narrowing mode (`çok kademeli`, `15677`) — switches Tab 1 to `Eksiltme M`.
    reglan_multistage: bool,
    /// Show all narrowing models across all structures (`Tüm modelleri göster`, `15681`).
    show_all_models: bool,
    /// K&W sleeve checkbox (`15675`) that disables `Genişlik` when checked.
    kw_sleeve_no_width: bool,
    /// Selected `Remayözleme-tipi` index (`0 = Modül`, `1 = RA`).
    bind_off_type_idx: usize,
    /// Kademeli remayözleme sıra adımı (`1 = L1,L2,L3`, `2 = L2,L4,L6`, `3 = L3,L6,L9`).
    bind_off_step_rows: i32,
    /// Selected connection point row on Tab 7 (`Bağlantılar`).
    selected_conn_idx: Option<usize>,
    /// Contextual help popup toggle (`Yardım` button).
    help_popup_open: bool,
    /// Cached resolved Stoll DB modules (so `&StollCatalog` suffices without `&mut`).
    resolved_cache: HashMap<String, Option<KnittingModuleInfo>>,
    /// Cached GPU textures for decoded `M3_UTL_Bitmap` 128×128 thumbnails keyed by uppercase GUID.
    texture_cache: HashMap<String, Option<TextureHandle>>,
    /// Cached dropdown choices keyed by `(category, structure_id, norm_guid, ext_count)`.
    cached_cat_choices: Option<((PreviewCategory, i32, String, usize), Vec<(String, String)>)>,
    /// Secondary OS viewport state (used when opened on top of `Çizgi editörü`).
    vp_open_pos: Option<egui::Pos2>,
    vp_just_opened: bool,
    vp_owner_attached: bool,
    last_vp_always_on_top: Option<bool>,
    /// Transient per-frame Stoll M1plus OLE `M3Modules` drag-and-drop state.
    pending_m3_hover: Option<(String, Option<String>, egui::Pos2)>,
    pending_m3_drop: Option<(String, Option<String>, egui::Pos2)>,
    /// Local non-DB modules dropped via OLE D&D during this dialog session;
    /// committed to `doc.header.external_local_modules` only on `Uygula`/`Tamam`.
    pending_local_modules: Vec<(String, String)>,
    /// Modules dropped via OLE D&D during this session, isolated per `(ModuleCategory, structure_id)`
    /// so they appear at the bottom of the `Modül:` dropdown for other lines in the exact same group.
    session_dropped_modules: HashMap<(ModuleCategory, i32), Vec<(String, String)>>,
    /// Temporary unlock of Tab 3 (`Remayözleme`) granted by clicking `Remayözleme >>` on Tab 1
    /// (`formtable.dll` `[this + 0xe0]`), cleared as soon as user leaves Tab 3 or changes function/row.
    temp_bindoff_tab_unlocked: bool,
    /// Per-side target checkboxes (`(sol_cizgiler, sag_cizgiler)`) for `Başlama` (slot 0) and
    /// `Bitiş` (slot 1) when `Fonksiyon == Normal`. Defaults to `(true, false)` (Sol only).
    point_sides: [(bool, bool); 2],
    orig_point_sides: [(bool, bool); 2],
}

impl Default for LinePropsDialogState {
    fn default() -> Self {
        Self {
            active_req: None,
            original: LineSegment::default(),
            working: LineSegment::default(),
            active_tab: 0,
            selected_struct: [0; 6],
            reglan_delayed: false,
            reglan_multistage: false,
            show_all_models: false,
            kw_sleeve_no_width: false,
            bind_off_type_idx: 0,
            bind_off_step_rows: 2,
            selected_conn_idx: None,
            help_popup_open: false,
            resolved_cache: HashMap::new(),
            texture_cache: HashMap::new(),
            cached_cat_choices: None,
            vp_open_pos: None,
            vp_just_opened: false,
            vp_owner_attached: false,
            last_vp_always_on_top: None,
            pending_m3_hover: None,
            pending_m3_drop: None,
            pending_local_modules: Vec::new(),
            session_dropped_modules: HashMap::new(),
            temp_bindoff_tab_unlocked: false,
            point_sides: [(true, false), (true, false)],
            orig_point_sides: [(true, false), (true, false)],
        }
    }
}

impl LinePropsDialogState {
    /// Render the 8-tab modal dialog (`Sol çizgiler No.: N` / `Sağ çizgiler No.: N`)
    /// when `state.line_props_req` is `Some`.
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        doc: &mut FormDocument,
        undo: &mut UndoStack,
        state: &mut UiState,
        catalog: &StollCatalog,
    ) {
        let Some(req) = state.line_props_req else {
            self.active_req = None;
            self.help_popup_open = false;
            self.vp_owner_attached = false;
            self.last_vp_always_on_top = None;
            self.temp_bindoff_tab_unlocked = false;
            self.pending_local_modules.clear();
            return;
        };

        let is_kw = ShapeCutType::from_id(doc.header.cut_type) != ShapeCutType::Standard;
        let elem_art_id = doc
            .elements
            .get(req.elem_idx)
            .map(|e| e.art_tag_id)
            .unwrap_or(1);
        let is_base_line = doc
            .elements
            .get(req.elem_idx)
            .map(|e| e.is_base_line_row(req.side, req.line_idx))
            .unwrap_or(false);
        let is_closing = doc.elements.get(req.elem_idx).is_some_and(|e| {
            stoll_kalip_editoru::math::closing_line_index(e, req.side) == Some(req.line_idx)
        });

        // Initialize working clone whenever a new request opens.
        // If the dialog is already open and the user clicks another row's Function button,
        // keep the current tab when it is enabled on the new row; otherwise use `initial_tab`.
        let was_already_open = self.active_req.is_some();
        if self.active_req != Some(req) {
            if let Some(line) = doc
                .elements
                .get(req.elem_idx)
                .and_then(|e| e.lines(req.side).get(req.line_idx))
            {
                self.original = line.clone();
                self.working = line.clone();
                self.active_req = Some(req);
                self.temp_bindoff_tab_unlocked = false;
                self.pending_local_modules.clear();
                self.seed_session_dropped_from_doc(doc, catalog);
                // Initialize Sol/Sağ checkboxes for Başlama (0) & Bitiş (1) from existing points
                let mut init_sides = [(true, false), (true, false)];
                if let Some(el) = doc.elements.get(req.elem_idx) {
                    let l_pts = el.left_lines.get(req.line_idx).map(|l| l.points.as_slice()).unwrap_or(&[]);
                    let r_pts = el.right_lines.get(req.line_idx).map(|l| l.points.as_slice()).unwrap_or(&[]);
                    for slot in 0..2 {
                        let has_l = l_pts.iter().any(|p| p.index == slot as i32);
                        let has_r = r_pts.iter().any(|p| p.index == slot as i32);
                        if has_l || has_r {
                            init_sides[slot] = (has_l, has_r);
                        }
                    }
                }
                self.point_sides = init_sides;
                self.orig_point_sides = init_sides;
                let (cur_tab_enabled, _) =
                    self.tab_visual_state(self.active_tab, is_kw, is_base_line);
                if !(was_already_open && cur_tab_enabled) {
                    let req_tab = req.initial_tab.min(7);
                    self.active_tab = if self.tab_visual_state(req_tab, is_kw, is_base_line).0 {
                        req_tab
                    } else {
                        let fn_tab = crate::ui::line_function_default_tab(line.function.to_id());
                        if self.tab_visual_state(fn_tab, is_kw, is_base_line).0 {
                            fn_tab
                        } else {
                            0
                        }
                    };
                }
                self.selected_struct = [0; 6];
                self.reglan_delayed = line.narrowing.as_ref().is_some_and(|n| {
                    n.execute_delayed
                        || n.raw
                            .get_raw("VerzoegertAusfuehren")
                            .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "ja" | "true"))
                });
                self.reglan_multistage = line.function == LineFunction::NarrowingMulti
                    || line.narrowing.as_ref().is_some_and(|n| {
                        n.modules.iter().any(|m| {
                            m.fair_isle_status != 0 || catalog.is_narrowing_multistage_guid(&m.id)
                        })
                    });
                self.show_all_models = false;
                self.kw_sleeve_no_width = doc.header.cut_type == ShapeCutType::KwSleeves.to_id()
                    && line.narrowing.as_ref().is_some_and(|n| {
                        let fa = is_for_all_structures(n.for_all_structures);
                        let sid = if fa { n.for_all_structures as i32 } else { 0 };
                        let m = get_or_default_module(&n.modules, sid, fa);
                        m.width == 0 && !m.id.is_empty() && !m.id.eq_ignore_ascii_case(ZERO_GUID)
                    });

                let cur_bo_guid = line
                    .binding_off
                    .as_ref()
                    .map(|b| {
                        let fa = is_for_all_structures(b.for_all_structures);
                        let sid = if fa { b.for_all_structures as i32 } else { 0 };
                        get_or_default_module(&b.modules, sid, fa).id
                    })
                    .unwrap_or_default();
                let cur_bo_ext_name = doc
                    .header
                    .external_local_modules
                    .iter()
                    .find(|ext| normalize_guid(&ext.guid) == normalize_guid(&cur_bo_guid))
                    .map(|ext| ext.name.as_str());
                self.bind_off_type_idx =
                    catalog.bind_off_type_for_guid_with_name(&cur_bo_guid, cur_bo_ext_name);
                self.bind_off_step_rows = line
                    .binding_off
                    .as_ref()
                    .and_then(|b| b.raw.get_raw("KademeSira"))
                    .and_then(|v| v.trim().parse::<i32>().ok())
                    .map(|v| v.clamp(1, 3))
                    .unwrap_or(2);

                self.selected_conn_idx = self
                    .working
                    .connection_points
                    .as_ref()
                    .and_then(|cp| if cp.points.is_empty() { None } else { Some(0) });
                self.help_popup_open = false;
                self.vp_open_pos = ctx.input(|i| i.viewport().outer_rect).map(|main_r| {
                    let ppp = ctx.pixels_per_point().max(0.5);
                    let mut x = (main_r.center().x - 568.0 * 0.5).round();
                    let mut y = (main_r.center().y - 610.0 * 0.5).round();
                    let px_x = (x * ppp).round() as i32;
                    let px_y = (y * ppp).round() as i32;
                    let px_w = (568.0 * ppp).round() as i32;
                    let px_h = (610.0 * ppp).round() as i32;
                    if let Some((_hmon, work)) = stoll_kalip_editoru::catalog::monitor_work_area_for_rect(
                        (main_r.min.x * ppp).round() as i32,
                        (main_r.min.y * ppp).round() as i32,
                        (main_r.width() * ppp).round().max(1.0) as i32,
                        (main_r.height() * ppp).round().max(1.0) as i32,
                    ) {
                        let (cx, cy, _cw, _ch) =
                            stoll_kalip_editoru::catalog::clamp_rect_to_work_area(
                                px_x, px_y, px_w, px_h, work,
                            )
                            .unwrap_or_else(|| {
                                stoll_kalip_editoru::catalog::relocate_rect_into_work_area(
                                    px_w, px_h, work,
                                )
                            });
                        x = (cx as f32 / ppp).round();
                        y = (cy as f32 / ppp).round();
                    }
                    pos2(x, y)
                });
                self.vp_just_opened = true;
                self.vp_owner_attached = false;
                self.last_vp_always_on_top = None;
            } else {
                state.line_props_req = None;
                self.active_req = None;
                return;
            }
        }

        let side_lbl = match req.side {
            LineSide::Left => tr_en("Sol çizgiler", "Left lines"),
            LineSide::Right => tr_en("Sağ çizgiler", "Right lines"),
        };
        let title = format!("{side_lbl} No.: {}", req.line_idx + 1);

        // External local modules embedded in this document's `[Form]` header + session drops
        let mut doc_ext_modules: Vec<(String, String)> = doc
            .header
            .external_local_modules
            .iter()
            .filter_map(|ext| {
                let g = normalize_guid(&ext.guid);
                if !g.is_empty() && g != ZERO_GUID {
                    Some((g, ext.name.clone()))
                } else {
                    None
                }
            })
            .collect();
        for (guid, name) in &self.pending_local_modules {
            let g = normalize_guid(guid);
            if !g.is_empty()
                && g != ZERO_GUID
                && !doc_ext_modules.iter().any(|(eg, _)| eg == &g)
            {
                doc_ext_modules.push((g, name.clone()));
            }
        }

        let mut do_apply = false;
        let mut do_close = false;
        let mut open_window = true;

        if state.curve_editor_req.is_some() {
            // Render as a dedicated OS window owned by `Çizgi editörü` so it ALWAYS opens
            // in front of `Çizgi editörü` (never hidden underneath it!).
            let vp_id = egui::ViewportId::from_hash_of("line_props_os_viewport");
            let mut vp_builder = egui::ViewportBuilder::default()
                .with_title(&title)
                .with_inner_size([568.0, 598.0])
                .with_resizable(false)
                .with_minimize_button(false)
                .with_maximize_button(false);
            if let Some(pos) = self.vp_open_pos {
                vp_builder = vp_builder.with_position(pos);
            }
            ctx.show_viewport_immediate(vp_id, vp_builder, |vp_ctx, class| {
                if class == egui::ViewportClass::Embedded {
                    let def_pos = centered_modal_pos(vp_ctx, vec2(560.0, 480.0));
                    egui::Window::new(&title)
                        .id(egui::Id::new("line_props_modal"))
                        .title_bar(false)
                        .collapsible(false)
                        .movable(true)
                        .resizable(false)
                        .default_pos(def_pos)
                        .frame(
                            Frame::NONE
                                .fill(colors::CHROME_BG)
                                .stroke(Stroke::new(1.5_f32, colors::BORDER_DARK))
                                .shadow(modal_shadow())
                                .inner_margin(Margin::ZERO),
                        )
                        .show(vp_ctx, |ui| {
                            ui.set_min_width(552.0);
                            ui.set_max_width(566.0);
                            if paint_win32_dialog_titlebar(ui, &title, "lp_close_x") {
                                open_window = false;
                            }
                            self.show_dialog_body(
                                ui,
                                vp_ctx,
                                catalog,
                                &doc_ext_modules,
                                is_kw,
                                doc.header.cut_type == ShapeCutType::KwSleeves.to_id(),
                                elem_art_id,
                                is_base_line,
                                is_closing,
                                &mut do_apply,
                                &mut do_close,
                            );
                        });
                } else {
                    vp_ctx.layer_painter(egui::LayerId::background()).rect_filled(
                        vp_ctx.screen_rect(),
                        0.0,
                        colors::CHROME_BG,
                    );
                    crate::ui::ole_drop::ensure_registered_for_thread_windows(vp_ctx);
                    self.pending_m3_hover =
                        crate::ui::ole_drop::active_hover_module(vp_ctx, Some(&title));
                    self.pending_m3_drop =
                        crate::ui::ole_drop::take_dropped_module(vp_ctx, Some(&title));
                    if !self.vp_owner_attached {
                        self.vp_owner_attached =
                            attach_line_props_window_owner(&title, state.always_on_top);
                    }
                    let want_top = state.always_on_top;
                    if self.last_vp_always_on_top != Some(want_top) {
                        self.last_vp_always_on_top = Some(want_top);
                        vp_ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(if want_top {
                            egui::WindowLevel::AlwaysOnTop
                        } else {
                            egui::WindowLevel::Normal
                        }));
                        self.vp_owner_attached =
                            attach_line_props_window_owner(&title, want_top);
                    }
                    if self.vp_just_opened {
                        self.vp_just_opened = false;
                        vp_ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                    }
                    if vp_ctx.input(|i| i.viewport().close_requested()) {
                        do_close = true;
                    }
                    if !self.help_popup_open && !vp_ctx.wants_keyboard_input() {
                        vp_ctx.input_mut(|i| {
                            if i.consume_key(egui::Modifiers::NONE, egui::Key::Escape) {
                                do_close = true;
                            } else if i.consume_key(egui::Modifiers::NONE, egui::Key::Enter) {
                                do_apply = true;
                                do_close = true;
                            }
                        });
                    }
                    egui::CentralPanel::default()
                        .frame(Frame::NONE.fill(colors::CHROME_BG).inner_margin(Margin::ZERO))
                        .show(vp_ctx, |ui| {
                            self.show_dialog_body(
                                ui,
                                vp_ctx,
                                catalog,
                                &doc_ext_modules,
                                is_kw,
                                doc.header.cut_type == ShapeCutType::KwSleeves.to_id(),
                                elem_art_id,
                                is_base_line,
                                is_closing,
                                &mut do_apply,
                                &mut do_close,
                            );
                        });
                    self.show_help_popup(vp_ctx);
                }
            });
        } else {
            crate::ui::ole_drop::ensure_registered_for_thread_windows(ctx);
            self.pending_m3_hover =
                crate::ui::ole_drop::active_hover_module(ctx, Some("Kalıp Editörü"))
                    .or_else(|| crate::ui::ole_drop::active_hover_module(ctx, Some("Shape Editor")))
                    .or_else(|| {
                        crate::ui::ole_drop::active_hover_module(ctx, Some("Pattern Editor"))
                    });
            self.pending_m3_drop =
                crate::ui::ole_drop::take_dropped_module(ctx, Some("Kalıp Editörü"))
                    .or_else(|| crate::ui::ole_drop::take_dropped_module(ctx, Some("Shape Editor")))
                    .or_else(|| {
                        crate::ui::ole_drop::take_dropped_module(ctx, Some("Pattern Editor"))
                    });

            // Keyboard shortcuts (`DLG-09`): Esc = İptal, Enter (when not typing in a TextEdit) = Tamam
            if !self.help_popup_open && !ctx.wants_keyboard_input() {
                ctx.input_mut(|i| {
                    if i.consume_key(egui::Modifiers::NONE, egui::Key::Escape) {
                        do_close = true;
                    } else if i.consume_key(egui::Modifiers::NONE, egui::Key::Enter) {
                        do_apply = true;
                        do_close = true;
                    }
                });
            }

            // Keep table rows bright & clickable while LinePropsDialog is open so user can switch rows live!
            let def_pos = centered_modal_pos(ctx, vec2(560.0, 480.0));

            egui::Window::new(&title)
                .id(egui::Id::new("line_props_modal"))
                .title_bar(false)
                .collapsible(false)
                .movable(true)
                .resizable(false)
                .default_pos(def_pos)
                .frame(
                    Frame::NONE
                        .fill(colors::CHROME_BG)
                        .stroke(Stroke::new(1.5_f32, colors::BORDER_DARK))
                        .shadow(modal_shadow())
                        .inner_margin(Margin::ZERO),
                )
                .show(ctx, |ui| {
                    ui.set_min_width(552.0);
                    ui.set_max_width(566.0);

                    // Classic Win32 white `#FFFFFF` titlebar (`222026.png`–`222125.png`, `DLG-01`)
                    if paint_win32_dialog_titlebar(ui, &title, "lp_close_x") {
                        open_window = false;
                    }

                    self.show_dialog_body(
                        ui,
                        ctx,
                        catalog,
                        &doc_ext_modules,
                        is_kw,
                        doc.header.cut_type == ShapeCutType::KwSleeves.to_id(),
                        elem_art_id,
                        is_base_line,
                        is_closing,
                        &mut do_apply,
                        &mut do_close,
                    );
                });

            self.show_help_popup(ctx);
        }

        if !open_window {
            do_close = true;
        }

        self.pending_m3_hover = None;
        self.pending_m3_drop = None;

        if do_apply {
            let has_local_drops = !self.pending_local_modules.is_empty();
            let sides_changed = self.point_sides != self.orig_point_sides;
            if self.working != self.original || has_local_drops || sides_changed {
                undo.push(tr_en("Çizgi özellikleri", "Line properties"), doc);
                for (guid, name) in self.pending_local_modules.drain(..) {
                    let norm = normalize_guid(&guid);
                    if !norm.is_empty()
                        && norm != ZERO_GUID
                        && !doc
                            .header
                            .external_local_modules
                            .iter()
                            .any(|m| normalize_guid(&m.guid) == norm)
                    {
                        doc.header.external_local_modules.push(
                            stoll_kalip_editoru::model::ExternalLocalModule { guid, name },
                        );
                        doc.dirty = true;
                        self.cached_cat_choices = None;
                    }
                }
                // Ensure any newly created line-attached `[Punkt]` gets a unique `PunktTagId`
                for pt in &mut self.working.points {
                    if pt.punkt_tag_id <= 0 {
                        pt.punkt_tag_id = doc.next_point_tag_id();
                    }
                }
                let is_mirrored_el = doc
                    .elements
                    .get(req.elem_idx)
                    .map(|e| e.mirrored)
                    .unwrap_or(false);
                if let Some(el) = doc.elements.get_mut(req.elem_idx) {
                    if let Some(target) = el.lines_mut(req.side).get_mut(req.line_idx) {
                        // Kademe seçimini working kopyasına da yaz ki Uygula sonrasında
                        // özgün/çalışma karşılaştırması doğru kalsın.
                        if self.working.function == LineFunction::BindOff
                            && self.working.rows > 0
                            && self.working.stitches != 0
                        {
                            let bo = self.working.binding_off.get_or_insert_with(Default::default);
                            bo.raw.set_raw(
                                "KademeSira",
                                self.bind_off_step_rows.clamp(1, 3).to_string(),
                            );
                        }
                        *target = self.working.clone();
                        kademeli_remayozleme_hesapla(
                            target,
                            &doc.header,
                            self.bind_off_step_rows,
                        );
                        doc.dirty = true;
                    }
                    if req.side == LineSide::Left && el.mirrored {
                        sync_mirrored_right_lines(doc, req.elem_idx);
                    }
                }
                // Apply per-side `Sol çizgiler` / `Sağ çizgiler` selection for Normal Başlama/Bitiş points
                // on mirrored elements without breaking `el.mirrored`.
                if is_mirrored_el {
                    for slot in 0..2 {
                        let slot_i32 = slot as i32;
                        let template_pt = self
                            .working
                            .points
                            .iter()
                            .find(|p| p.index == slot_i32 && p.punkt_art_tag_id == 0)
                            .cloned();
                        if let Some(tpl) = template_pt {
                            let (want_l, want_r) = self.point_sides[slot];
                            let new_r_tid = doc.next_point_tag_id();
                            if let Some(el) = doc.elements.get_mut(req.elem_idx) {
                                if let Some(l_line) = el.left_lines.get_mut(req.line_idx) {
                                    if want_l {
                                        if let Some(ep) = l_line
                                            .points
                                            .iter_mut()
                                            .find(|p| p.index == slot_i32)
                                        {
                                            *ep = tpl.clone();
                                        } else {
                                            let idx_new = l_line.points.len();
                                            l_line.points.push(tpl.clone());
                                            l_line.ensure_child_slot(KanteChildSlot::Point(idx_new));
                                        }
                                    } else {
                                        l_line.points.retain(|p| p.index != slot_i32);
                                    }
                                }
                                if let Some(r_line) = el.right_lines.get_mut(req.line_idx) {
                                    if want_r {
                                        let mut r_pt = tpl.clone();
                                        r_pt.punkt_tag_id = new_r_tid;
                                        for off in &mut r_pt.offsets {
                                            off.x = -off.x;
                                        }
                                        if let Some(ep) = r_line
                                            .points
                                            .iter_mut()
                                            .find(|p| p.index == slot_i32)
                                        {
                                            r_pt.punkt_tag_id = ep.punkt_tag_id.max(1);
                                            *ep = r_pt;
                                        } else {
                                            let idx_new = r_line.points.len();
                                            r_line.points.push(r_pt);
                                            r_line.ensure_child_slot(KanteChildSlot::Point(idx_new));
                                        }
                                    } else {
                                        r_line.points.retain(|p| p.index != slot_i32);
                                    }
                                }
                                doc.dirty = true;
                            }
                        }
                    }
                }
                auto_sync_closing_lines(doc);
                self.original = self.working.clone();
                self.orig_point_sides = self.point_sides;
                state.set_status(
                    if is_en() {
                        format!("{side_lbl} No.: {} updated.", req.line_idx + 1)
                    } else {
                        format!("{side_lbl} No.: {} güncellendi.", req.line_idx + 1)
                    },
                    false,
                );
            }
        }

        if do_close {
            if state.curve_editor_req.is_some() {
                handoff_focus_from_line_props(&title);
            }
            state.line_props_req = None;
            self.active_req = None;
            self.help_popup_open = false;
            self.vp_owner_attached = false;
            self.last_vp_always_on_top = None;
            self.temp_bindoff_tab_unlocked = false;
            self.pending_local_modules.clear();
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn show_dialog_body(
        &mut self,
        ui: &mut Ui,
        ctx: &egui::Context,
        catalog: &StollCatalog,
        doc_ext_modules: &[(String, String)],
        is_kw: bool,
        is_kw_sleeve: bool,
        elem_art_id: i32,
        is_base_line: bool,
        is_closing: bool,
        do_apply: &mut bool,
        do_close: &mut bool,
    ) {
        Frame::NONE
            .fill(colors::CHROME_BG)
            .inner_margin(Margin::same(8))
            .show(ui, |ui| {
                // ── 1. Classic Win32 8-Tab Strip (`222026.png` – `222125.png`) ──
                self.show_tab_strip(ui, is_kw, is_base_line);

                // Ensure active_tab stays valid if state changed externally
                if !self.tab_visual_state(self.active_tab, is_kw, is_base_line).0 {
                    self.active_tab = 0;
                    self.temp_bindoff_tab_unlocked = false;
                }

                // ── 2. Active Tab Body inside classic raised white/light tab pane ─
                Frame::NONE
                    .fill(TAB_PANE_BG)
                    .stroke(Stroke::new(1.0_f32, colors::BORDER_MID))
                    .inner_margin(Margin {
                        left: 10,
                        right: 10,
                        top: 10,
                        bottom: 10,
                    })
                    .show(ui, |ui| {
                        ui.allocate_ui_with_layout(
                            vec2(524.0, 504.0),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                ui.set_min_size(vec2(524.0, 504.0));

                                match self.active_tab {
                                    0 => self.show_tab_genel(
                                        ui,
                                        is_kw,
                                        elem_art_id,
                                        is_base_line,
                                        is_closing,
                                    ),
                                    1 => self.show_tab_reglan(
                                        ui,
                                        ctx,
                                        catalog,
                                        doc_ext_modules,
                                        is_kw,
                                        is_kw_sleeve,
                                    ),
                                    2 => self.show_tab_artirma(ui, ctx, catalog, doc_ext_modules),
                                    3 => self.show_tab_remayozleme(ui, ctx, catalog, doc_ext_modules),
                                    4 => self.show_tab_kenar_duzeltme(ui, ctx, catalog, doc_ext_modules),
                                    5 => self.show_tab_point(
                                        ui,
                                        ctx,
                                        catalog,
                                        doc_ext_modules,
                                        0,
                                        PreviewCategory::PointStart,
                                        elem_art_id,
                                    ),
                                    6 => self.show_tab_point(
                                        ui,
                                        ctx,
                                        catalog,
                                        doc_ext_modules,
                                        1,
                                        PreviewCategory::PointEnd,
                                        elem_art_id,
                                    ),
                                    7 => self.show_tab_baglantilar(ui),
                                    _ => {}
                                }
                            },
                        );
                    });

                ui.add_space(8.0);

                // Compute dirty AFTER tab body so focus-loss numeric commits enable `Uygula` immediately!
                let orig_step = self
                    .original
                    .binding_off
                    .as_ref()
                    .and_then(|b| b.raw.get_raw("KademeSira"))
                    .and_then(|v| v.trim().parse::<i32>().ok())
                    .map(|v| v.clamp(1, 3))
                    .unwrap_or(2);
                let is_dirty = self.working != self.original
                    || !self.pending_local_modules.is_empty()
                    || self.point_sides != self.orig_point_sides
                    || (self.working.function == LineFunction::BindOff
                        && self.working.rows > 0
                        && self.bind_off_step_rows != orig_step);

                // ── 3. Footer Buttons: Tamam | İptal | Uygula | Yardım ──────────
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;

                    if win32_button(ui, tr_en("Yardım", "Help"), vec2(72.0, 23.0), true).clicked() {
                        self.help_popup_open = !self.help_popup_open;
                    }
                    ui.add_space(10.0);
                    if win32_button(ui, tr_en("Uygula", "Apply"), vec2(72.0, 23.0), is_dirty).clicked() {
                        *do_apply = true;
                    }
                    if win32_button(ui, tr_en("İptal", "Cancel"), vec2(72.0, 23.0), true).clicked() {
                        *do_close = true;
                    }
                    let ok_btn = egui::Button::new(tr_en("Tamam", "OK"))
                        .fill(Color32::from_rgb(0xE1, 0xE1, 0xE1))
                        .stroke(Stroke::new(1.5_f32, colors::WIN_BLUE))
                        .corner_radius(CornerRadius::ZERO);
                    if ui.add_sized(vec2(72.0, 23.0), ok_btn).clicked() {
                        *do_apply = true;
                        *do_close = true;
                    }
                });
            });
    }

    fn show_help_popup(&mut self, ctx: &egui::Context) {
        if !self.help_popup_open {
            return;
        }
        let mut h_open = self.help_popup_open;
        let help_pos = centered_modal_pos(ctx, vec2(360.0, 180.0));
        let active_tab_lbl = tab_label(self.active_tab, self.reglan_multistage);
        egui::Window::new(format!("{} — {}", tr_en("Yardım", "Help"), active_tab_lbl))
            .id(egui::Id::new("line_props_help_popup"))
            .open(&mut h_open)
            .collapsible(false)
            .movable(true)
            .resizable(false)
            .default_pos(pos2(help_pos.x + 30.0, help_pos.y + 30.0))
            .frame(
                Frame::NONE
                    .fill(colors::CARD_BG)
                    .stroke(Stroke::new(1.5_f32, colors::BORDER_DARK))
                    .shadow(modal_shadow())
                    .inner_margin(Margin::same(10)),
            )
            .show(ctx, |ui| {
                ui.set_min_width(340.0);
                ui.label(egui::RichText::new(active_tab_lbl).font(bold_font(12.0)));
                ui.add_space(4.0);
                ui.label(tab_help_text_tr(self.active_tab));
                ui.add_space(8.0);
                if ui.button(tr_en("Kapat", "Close")).clicked() {
                    self.help_popup_open = false;
                }
            });
        if !h_open {
            self.help_popup_open = false;
        }
    }

    /// Determine whether a tab is enabled/active for the current `working.function`,
    /// and whether it shows the Stoll active-function checkmark `✓` (`formtable.dll` `0x1007dba0`, `0x1007db30`, `0x1007f510`).
    fn tab_visual_state(&self, tab_idx: usize, is_kw: bool, is_base_line: bool) -> (bool, bool) {
        let f = self.working.function;
        match tab_idx {
            0 | 4 | 5 | 6 => (true, false),
            1 => {
                let active =
                    !is_base_line && matches!(f, LineFunction::Narrowing | LineFunction::NarrowingMulti);
                (active, active)
            }
            2 => {
                let active = !is_base_line && f == LineFunction::Widening;
                (active, active)
            }
            3 => {
                let active = !is_base_line && f == LineFunction::BindOff;
                let temp_ok = !is_base_line
                    && matches!(f, LineFunction::Narrowing | LineFunction::NarrowingMulti)
                    && self.temp_bindoff_tab_unlocked;
                (active || temp_ok, active)
            }
            7 => (is_kw, false),
            _ => (true, false),
        }
    }

    fn switch_to_tab(&mut self, idx: usize, is_kw: bool, is_base_line: bool) {
        if !self.tab_visual_state(idx, is_kw, is_base_line).0 {
            return;
        }
        if idx != 3 {
            self.temp_bindoff_tab_unlocked = false;
        }
        self.active_tab = idx;
    }

    fn show_function_selector(
        &mut self,
        ui: &mut Ui,
        id_salt: &str,
        width: f32,
        is_kw: bool,
        is_base_line: bool,
        is_closing: bool,
    ) {
        let cur_lbl = line_function_label(self.working.function);
        ui.add_enabled_ui(!is_base_line, |ui| {
            let mut funcs: Vec<(LineFunction, &str)> = vec![(LineFunction::None, " ")];
            if !is_closing {
                funcs.push((LineFunction::Narrowing, tr_en("Reglan", "Narrowing")));
                funcs.push((LineFunction::Widening, tr_en("Artırma", "Widening")));
            }
            funcs.push((LineFunction::BindOff, tr_en("Remayözleme", "Bind-off")));
            if !is_closing && is_kw {
                funcs.push((LineFunction::NarrowingMulti, tr_en("Reglan M", "Narrowing M")));
            }
            let prev_func = self.working.function;
            let combo_resp = win32_combo_scope(ui, |ui| {
                egui::ComboBox::from_id_salt(id_salt)
                    .width(width)
                    .selected_text(cur_lbl)
                    .show_ui(ui, |ui| {
                        for &(func, lbl) in &funcs {
                            ui.selectable_value(&mut self.working.function, func, lbl);
                        }
                    })
                    .response
            });
            let func_opts: Vec<LineFunction> = funcs.iter().map(|&(f, _)| f).collect();
            cycle_combo_on_wheel(ui, &combo_resp, &mut self.working.function, &func_opts);
            if self.working.function != prev_func {
                let func = self.working.function;
                self.working.user_set_function = true;
                self.temp_bindoff_tab_unlocked = false;
                match func {
                    LineFunction::Narrowing => {
                        self.reglan_multistage = false;
                        let nar = self.working.narrowing.get_or_insert_with(Default::default);
                        for m in &mut nar.modules {
                            if m.fair_isle_status == 1 || m.fair_isle_status == 2 {
                                m.fair_isle_status = 0;
                            }
                        }
                        self.working.ensure_child_slot(KanteChildSlot::Narrowing);
                    }
                    LineFunction::NarrowingMulti => {
                        self.reglan_multistage = true;
                        let nar = self.working.narrowing.get_or_insert_with(Default::default);
                        nar.for_all_structures = 0;
                        let m = get_or_insert_module(&mut nar.modules, 0, false);
                        if m.fair_isle_status != 1 && m.fair_isle_status != 2 {
                            m.fair_isle_status = 1;
                        }
                        if !self.working.is_curve() {
                            self.working.step_x = self.working.stitches;
                            self.working.step_y = self.working.rows;
                            self.working.step_factor = 1;
                            self.working.rest_x = 0;
                            self.working.rest_y = 0;
                        }
                        self.working.ensure_child_slot(KanteChildSlot::Narrowing);
                    }
                    LineFunction::Widening => {
                        self.reglan_multistage = false;
                        self.working.widening.get_or_insert_with(Default::default);
                        self.working.ensure_child_slot(KanteChildSlot::Widening);
                    }
                    LineFunction::BindOff => {
                        self.reglan_multistage = false;
                        self.working.binding_off.get_or_insert_with(Default::default);
                        self.working.ensure_child_slot(KanteChildSlot::BindingOff);
                    }
                    LineFunction::FadeOut => {
                        self.reglan_multistage = false;
                        self.working.fade_out.get_or_insert_with(Default::default);
                        self.working.ensure_child_slot(KanteChildSlot::FadeOut);
                    }
                    _ => {
                        self.reglan_multistage = false;
                    }
                }
                self.active_tab = match func {
                    LineFunction::Narrowing | LineFunction::NarrowingMulti => 1,
                    LineFunction::Widening => 2,
                    LineFunction::BindOff => 3,
                    LineFunction::FadeOut => 4,
                    _ => 0,
                };
            }
        });
    }

    fn show_tab_strip(&mut self, ui: &mut Ui, is_kw: bool, is_base_line: bool) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 1.0;
            for idx in 0..8 {
                let label = tab_label(idx, self.reglan_multistage);
                let is_selected = self.active_tab == idx;
                let (is_enabled_visual, has_check) =
                    self.tab_visual_state(idx, is_kw, is_base_line);

                let text_galley = ui.painter().layout_no_wrap(
                    label.to_owned(),
                    regular_font(11.0),
                    colors::TEXT_BLACK,
                );
                let check_w = if has_check { 14.0 } else { 0.0 };
                let tab_w = (text_galley.size().x + 14.0 + check_w).max(40.0);
                let tab_h = if is_selected { 23.0 } else { 21.0 };

                let sense = if is_enabled_visual {
                    Sense::click()
                } else {
                    Sense::hover()
                };
                let (rect, resp) = ui.allocate_exact_size(vec2(tab_w, tab_h), sense);
                let draw_rect = if is_selected {
                    rect
                } else {
                    Rect::from_min_max(pos2(rect.left(), rect.top() + 2.0), rect.right_bottom())
                };

                let bg = if is_selected {
                    Color32::from_rgb(0xF9, 0xF9, 0xF9)
                } else if resp.hovered() && is_enabled_visual {
                    colors::WIN_BLUE_HOVER
                } else {
                    Color32::from_rgb(0xEC, 0xEC, 0xEC)
                };

                let painter = ui.painter();
                painter.rect_filled(draw_rect, CornerRadius::ZERO, bg);
                // Top, left, right border
                let stroke = Stroke::new(1.0_f32, colors::BORDER_MID);
                painter.line_segment([draw_rect.left_bottom(), draw_rect.left_top()], stroke);
                painter.line_segment([draw_rect.left_top(), draw_rect.right_top()], stroke);
                painter.line_segment([draw_rect.right_top(), draw_rect.right_bottom()], stroke);
                if !is_selected {
                    painter.line_segment(
                        [draw_rect.left_bottom(), draw_rect.right_bottom()],
                        stroke,
                    );
                }

                // Checkmark icon for active function tab (`222038`, `222054`, `222102`)
                let mut text_x = draw_rect.left() + 7.0;
                if has_check {
                    let cy = draw_rect.center().y;
                    let cx = draw_rect.left() + 5.0;
                    let chk_stroke = Stroke::new(1.6_f32, colors::TEXT_BLACK);
                    painter.line_segment(
                        [pos2(cx, cy), pos2(cx + 2.8, cy + 3.0)],
                        chk_stroke,
                    );
                    painter.line_segment(
                        [pos2(cx + 2.8, cy + 3.0), pos2(cx + 7.5, cy - 3.5)],
                        chk_stroke,
                    );
                    text_x += 12.0;
                }

                let text_col = if is_selected {
                    Color32::from_rgb(0x00, 0x4E, 0xB8)
                } else if is_enabled_visual {
                    colors::TEXT_BLACK
                } else {
                    colors::TEXT_DISABLED
                };

                painter.text(
                    pos2(text_x, draw_rect.center().y),
                    Align2::LEFT_CENTER,
                    label,
                    regular_font(11.0),
                    text_col,
                );

                if resp.clicked() && is_enabled_visual {
                    self.switch_to_tab(idx, is_kw, is_base_line);
                }
            }
        });
    }

    // ── Tab 0: Genel (`DIALOG 4266`, Screenshot `222026.png`) ────────────────────
    fn show_tab_genel(
        &mut self,
        ui: &mut Ui,
        is_kw: bool,
        elem_art_id: i32,
        is_base_line: bool,
        is_closing: bool,
    ) {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(tr_en("Fonksiyon:", "Function:"));
            ui.add_space(34.0);
            self.show_function_selector(
                ui,
                "lp_genel_func",
                136.0,
                is_kw,
                is_base_line,
                is_closing,
            );
        });

        ui.add_space(16.0);
        ui.separator();
        ui.add_space(14.0);

        ui.horizontal_top(|ui| {
            // Left group: `kalıb kenarında ilmek uzunluğu` (`222026.png`)
            ui.vertical(|ui| {
                ui.set_max_width(248.0);
                win32_group_box_on(
                    ui,
                    tr_en("kalıb kenarında ilmek uzunluğu", "Stitch length at shape edge"),
                    TAB_PANE_BG,
                    |ui| {
                    egui::Grid::new("lp_genel_np_grid")
                        .num_columns(3)
                        .spacing(vec2(8.0, 6.0))
                        .show(ui, |ui| {
                            ui.label("");
                            ui.label(tr_en("Endeks", "Index"));
                            ui.label(tr_en("Değer", "Value"));
                            ui.end_row();

                            // NP ön (0 -> >0 auto-defaults to 12.0 = 1200 per Stoll 0x1006cce0)
                            ui.label(tr_en("NP ön:", "NP front:"));
                            let prev_front_idx = self.working.ml_np_front_index;
                            np_index_combo(ui, "lp_np_front_idx", &mut self.working.ml_np_front_index);
                            if prev_front_idx <= 0
                                && self.working.ml_np_front_index > 0
                                && self.working.ml_np_front == 0
                            {
                                self.working.ml_np_front = 1200;
                            }
                            np_tenths_edit(ui, "lp_np_front_val", &mut self.working.ml_np_front);
                            ui.end_row();

                            // NP arka (0 -> >0 auto-defaults to 12.0 = 1200 per Stoll 0x1006cd60)
                            ui.label(tr_en("NP arka:", "NP back:"));
                            let prev_back_idx = self.working.ml_np_back_index;
                            np_index_combo(ui, "lp_np_back_idx", &mut self.working.ml_np_back_index);
                            if prev_back_idx <= 0
                                && self.working.ml_np_back_index > 0
                                && self.working.ml_np_back == 0
                            {
                                self.working.ml_np_back = 1200;
                            }
                            np_tenths_edit(ui, "lp_np_back_val", &mut self.working.ml_np_back);
                            ui.end_row();

                            ui.label("");
                            ui.label("");
                            ui.label("");
                            ui.end_row();

                            // Genişlik
                            ui.label(tr_en("Genişlik:", "Width:"));
                            win32_int_edit(
                                ui,
                                "lp_genel_ml_width",
                                &mut self.working.ml_width,
                                50.0,
                                0..=999,
                            );
                            ui.label("");
                            ui.end_row();
                        });
                });
            });
        });

        ui.add_space(16.0);
        ui.separator();
        ui.add_space(12.0);

        ui.horizontal(|ui| {
            let mut dont_knit = self.working.change_attrib != 0;
            let can_dont_knit = is_kw && elem_art_id == 1;
            ui.add_enabled_ui(can_dont_knit, |ui| {
                if win32_checkbox(ui, &mut dont_knit, tr_en("Sakın Örme", "Do not knit")).changed() {
                    self.working.change_attrib = if dont_knit { 1 } else { 0 };
                }
            });
        });
    }

    // ── Tab 1: Reglan / Eksiltme M (`DIALOG 4267`, Screenshot `222038.png`) ──────
    fn show_tab_reglan(
        &mut self,
        ui: &mut Ui,
        ctx: &egui::Context,
        catalog: &StollCatalog,
        choices: &[(String, String)],
        _is_kw: bool,
        is_kw_sleeve: bool,
    ) {
        let mut props = self.working.narrowing.clone().unwrap_or_default();
        let before_props = props.clone();

        let mut is_multi = self.reglan_multistage;
        let prev_multi = is_multi;
        let for_all = if is_multi {
            false
        } else {
            is_for_all_structures(props.for_all_structures)
        };
        let struct_id = if is_multi {
            0
        } else if for_all {
            props.for_all_structures as i32
        } else {
            self.selected_struct[0] as i32
        };

        let mut width = get_or_default_module(&props.modules, struct_id, for_all).width;
        if width == 0 {
            if let Some(step_w) = self
                .working
                .curve
                .as_ref()
                .and_then(|c| c.steps.first())
                .map(|s| s.narrowing_width)
                .filter(|&w| w > 0)
            {
                width = step_w;
            }
        }
        let mut bo_limit =
            get_or_default_module(&props.modules, struct_id, for_all).bind_off_limit;
        let mut width_changed = false;
        let mut jump_to_bindoff = false;

        // Top row: left `Genişlik:` sits in a fixed-width slot so toggling `çok kademeli`
        // keeps `Basamaktan sonra Remayözleme:` and `Remayözleme >>` pixel-locked in place.
        let width_enabled = !(is_kw_sleeve && self.kw_sleeve_no_width);
        ui.horizontal(|ui| {
            ui.allocate_ui_with_layout(
                vec2(108.0, 22.0),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.set_min_size(vec2(108.0, 22.0));
                    if !is_multi {
                        ui.add_enabled_ui(width_enabled, |ui| {
                            ui.label(tr_en("Genişlik:", "Width:"));
                            ui.add_space(6.0);
                            if win32_int_edit(ui, "lp_reglan_width", &mut width, 40.0, 0..=999) {
                                let m = get_or_insert_module(&mut props.modules, struct_id, for_all);
                                m.width = width;
                                width_changed = true;
                            }
                        });
                    }
                },
            );
            ui.add_space(12.0);
            ui.add_enabled_ui(!is_multi, |ui| {
                ui.label(tr_en("Basamaktan sonra Remayözleme:", "Bind-off from step:"));
                if win32_int_edit(ui, "lp_reglan_bo_limit", &mut bo_limit, 40.0, 0..=999) {
                    let m = get_or_insert_module(&mut props.modules, struct_id, for_all);
                    m.bind_off_limit = bo_limit;
                    self.working.with_bind_off =
                        Some(if bo_limit > 0 && bo_limit < 999 { 1 } else { 0 });
                }
                ui.add_space(6.0);
                if win32_button(ui, tr_en("Remayözleme >>", "Bind-off >>"), vec2(96.0, 21.0), !is_multi).clicked() {
                    jump_to_bindoff = true;
                }
            });
        });

        // Sync narrowing width to curve steps if a curve exists (`DLG-04` / Kural 45)
        if width_changed {
            if let Some(ref mut curve) = self.working.curve {
                for st in &mut curve.steps {
                    st.narrowing_width = width;
                }
            }
        }

        ui.add_space(4.0);

        // GroupBox `Genel` (`222038.png`) with crisp vertical & horizontal dividers (`DLG-04`)
        let mut delayed_flag = self.reglan_delayed;
        let mut delayed_toggled = false;
        let genel_top_h = if is_kw_sleeve { 64.0 } else { 44.0 };
        let genel_bot_h = 24.0;
        win32_group_box_on(ui, tr_en("Genel", "General"), TAB_PANE_BG, |ui| {
            let group_top = ui.cursor().top();
            let avail_w = ui.available_width();
            let left_w = (avail_w * 0.56).max(250.0);
            let right_w = (avail_w - left_w - 14.0).max(160.0);
            let mut div_x = ui.cursor().left() + left_w + 5.0;
            let resp_h = ui.horizontal_top(|ui| {
                // Left column: fixed top & bottom section heights keep the horizontal
                // separator 100% flush with the right column in both normal and `çok kademeli` modes.
                ui.vertical(|ui| {
                    ui.set_width(left_w);
                    ui.allocate_ui_with_layout(
                        vec2(left_w, genel_top_h),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            ui.set_min_size(vec2(left_w, genel_top_h));
                            if !is_multi {
                                ui.add_enabled_ui(false, |ui| {
                                    if win32_checkbox(
                                        ui,
                                        &mut delayed_flag,
                                        tr_en("Reglanı gecikmeli uygula", "Execute narrowing delayed"),
                                    )
                                    .changed()
                                    {
                                        delayed_toggled = true;
                                        if delayed_flag {
                                            props.execute_immediately = false;
                                        }
                                    }
                                    if win32_checkbox(
                                        ui,
                                        &mut props.execute_immediately,
                                        tr_en("Reglanı hemen uygula", "Execute narrowing immediately"),
                                    )
                                    .changed()
                                    {
                                        if props.execute_immediately {
                                            if delayed_flag {
                                                delayed_toggled = true;
                                            }
                                            delayed_flag = false;
                                        }
                                    }
                                });
                                if is_kw_sleeve {
                                    if win32_checkbox(
                                        ui,
                                        &mut self.kw_sleeve_no_width,
                                        tr_en("Kol reglan genişliği yok", "No sleeve narrowing width"),
                                    )
                                    .changed()
                                        && self.kw_sleeve_no_width
                                    {
                                        width = 0;
                                        get_or_insert_module(&mut props.modules, struct_id, for_all)
                                            .width = 0;
                                        width_changed = true;
                                    }
                                }
                            }
                        },
                    );
                    ui.add_space(3.0);
                    ui.separator();
                    ui.add_space(3.0);
                    ui.allocate_ui_with_layout(
                        vec2(left_w, genel_bot_h),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.set_min_size(vec2(left_w, genel_bot_h));
                            if !is_multi {
                                ui.add_enabled_ui(false, |ui| {
                                    win32_int_edit(
                                        ui,
                                        "lp_reglan_stitch_cnt",
                                        &mut props.stitch_count,
                                        36.0,
                                        0..=99,
                                    );
                                    ui.label(
                                        egui::RichText::new(tr_en(
                                            "İlmek sayısına, omuz Remayözleme uygula",
                                            "Shoulder bind-off for stitch count",
                                        ))
                                        .font(regular_font(10.5)),
                                    );
                                });
                            }
                        },
                    );
                });

                div_x = ui.cursor().left() + 4.0;
                ui.add_space(10.0);

                // Right column
                ui.vertical(|ui| {
                    ui.set_width(right_w);
                    ui.allocate_ui_with_layout(
                        vec2(right_w, genel_top_h),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            ui.set_min_size(vec2(right_w, genel_top_h));
                            win32_checkbox(ui, &mut is_multi, tr_en("çok kademeli", "multistage"));
                        },
                    );
                    ui.add_space(3.0);
                    ui.separator();
                    ui.add_space(3.0);
                    ui.allocate_ui_with_layout(
                        vec2(right_w, genel_bot_h),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.set_min_size(vec2(right_w, genel_bot_h));
                            win32_checkbox(
                                ui,
                                &mut props.use_module_color,
                                tr_en("Modül rengi kullan", "Use module color"),
                            );
                        },
                    );
                });
            });
            // Crisp vertical divider matching `222038.png`
            let group_bot = resp_h.response.rect.bottom();
            ui.painter().line_segment(
                [pos2(div_x, group_top), pos2(div_x, group_bot)],
                Stroke::new(1.0_f32, Color32::from_rgb(0xDC, 0xDC, 0xDC)),
            );
        });
        self.reglan_delayed = delayed_flag;
        props.execute_delayed = delayed_flag;
        if delayed_toggled {
            props.raw.raw_entries.retain(|(k, _)| k != "VerzoegertAusfuehren");
        }
        self.reglan_multistage = is_multi;
        let multi_toggled = is_multi != prev_multi;
        if multi_toggled {
            if is_multi {
                self.working.function = LineFunction::NarrowingMulti;
                self.working.user_set_function = true;
                if !self.working.is_curve() {
                    self.working.step_x = self.working.stitches;
                    self.working.step_y = self.working.rows;
                    self.working.step_factor = 1;
                    self.working.rest_x = 0;
                    self.working.rest_y = 0;
                }
            } else if self.working.function == LineFunction::NarrowingMulti {
                self.working.function = LineFunction::Narrowing;
            }
        }

        ui.add_space(4.0);

        // GroupBox `Modül düzeni` (`222038.png`)
        let mut for_all_flag = if is_multi {
            false
        } else {
            is_for_all_structures(props.for_all_structures)
        };
        let mut cur_struct = if is_multi {
            0
        } else if for_all_flag {
            props.for_all_structures as usize
        } else {
            self.selected_struct[0]
        };
        let active_mod = get_or_default_module(&props.modules, cur_struct as i32, for_all_flag);
        let mut nar_pos = active_mod.narrowing_position;
        let mut fair_isle = active_mod.fair_isle_status;
        let mut cur_guid = active_mod.id;
        let mut nar_pos_changed = false;
        let mut fair_isle_changed = false;
        let mut guid_changed = false;

        if multi_toggled {
            if is_multi {
                if fair_isle != 1 && fair_isle != 2 {
                    fair_isle = 1;
                    fair_isle_changed = true;
                }
                if !catalog.is_narrowing_multistage_guid(&cur_guid) {
                    if let Some(first) = catalog
                        .modules_for_category_and_structure(ModuleCategory::NarrowingMultistage, 0)
                        .first()
                    {
                        cur_guid = first.guid.clone();
                        guid_changed = true;
                    }
                }
            } else {
                if fair_isle != 0 {
                    fair_isle = 0;
                    fair_isle_changed = true;
                }
                if catalog.is_narrowing_multistage_guid(&cur_guid) {
                    if let Some(first) = catalog
                        .modules_for_category_and_structure(ModuleCategory::Narrowing, cur_struct as i32)
                        .first()
                    {
                        cur_guid = first.guid.clone();
                        guid_changed = true;
                    }
                }
            }
        }

        let reglan_cat = if is_multi {
            PreviewCategory::NarrowingMultistage
        } else {
            PreviewCategory::Narrowing
        };
        win32_group_box_on(ui, tr_en("Modül düzeni", "Module arrangement"), TAB_PANE_BG, |ui| {
            if !is_multi {
                // Stoll `DIALOG 4267`: radios map (before, with, after) -> (1, 4, 2)
                let mut pos_mode = match nar_pos {
                    1 => 1,
                    2 => 2,
                    _ => 4,
                };
                let p_changed = win32_radio(
                    ui,
                    &mut pos_mode,
                    1,
                    tr_en("Reglanı mevcut aktarmadan önce uygula", "Narrow before existing transfer"),
                )
                .changed()
                    | win32_radio(
                        ui,
                        &mut pos_mode,
                        4,
                        tr_en("Reglanı mevcut aktarmayla beraber uygula", "Narrow with existing transfer"),
                    )
                    .changed()
                    | win32_radio(
                        ui,
                        &mut pos_mode,
                        2,
                        tr_en("Reglanı mevcut aktarmadan sonra uygula", "Narrow after existing transfer"),
                    )
                    .changed();
                if p_changed {
                    nar_pos = pos_mode;
                    nar_pos_changed = true;
                }
            } else {
                // `çok kademeli` (`DIALOG 4267` 15678 / 15679): Altta (1) / Üstte (2)
                // Stacked vertically above the `Modül:` column matching original Stoll.
                let mut fi_mode = if fair_isle == 2 { 2 } else { 1 };
                ui.horizontal(|ui| {
                    ui.add_space(258.0);
                    ui.vertical(|ui| {
                        let altta = win32_radio(ui, &mut fi_mode, 1, tr_en("Altta", "Below"));
                        let ustte = win32_radio(ui, &mut fi_mode, 2, tr_en("Üstte", "Above"));
                        if altta.changed()
                            || ustte.changed()
                            || (fair_isle == 0 && altta.clicked())
                        {
                            fair_isle = fi_mode;
                            fair_isle_changed = true;
                        }
                    });
                });
            }

            ui.add_space(6.0);

            self.show_all_models = false;
            guid_changed |= self.show_module_picker_body(
                ui,
                ctx,
                catalog,
                choices,
                "reglan",
                &mut for_all_flag,
                &mut cur_struct,
                &mut cur_guid,
                reglan_cat,
                None,
                None,
                is_multi,
                None,
                None,
            );
        });

        self.selected_struct[0] = cur_struct;
        props.for_all_structures = if is_multi {
            0
        } else {
            encode_for_all_structures(for_all_flag, cur_struct)
        };
        let final_id = if is_multi { 0 } else { cur_struct as i32 };
        let for_all_changed = props.for_all_structures != before_props.for_all_structures;
        if nar_pos_changed
            || fair_isle_changed
            || guid_changed
            || for_all_changed
            || multi_toggled
        {
            let m = get_or_insert_module(&mut props.modules, final_id, for_all_flag);
            if m.width == 0 && width > 0 {
                m.width = width;
            }
            if nar_pos_changed {
                m.narrowing_position = nar_pos;
            }
            if fair_isle_changed {
                m.fair_isle_status = fair_isle;
            }
            if guid_changed {
                m.id = cur_guid;
            }
        }

        if props != before_props {
            if props.for_all_structures != before_props.for_all_structures {
                let active_w = get_or_default_module(&props.modules, final_id, for_all_flag).width;
                if active_w > 0 {
                    if let Some(ref mut curve) = self.working.curve {
                        for st in &mut curve.steps {
                            st.narrowing_width = active_w;
                        }
                    }
                }
            }
            self.working.narrowing = Some(props);
            self.working.ensure_child_slot(KanteChildSlot::Narrowing);
        }

        if jump_to_bindoff {
            self.temp_bindoff_tab_unlocked = true;
            self.active_tab = 3;
        }
    }

    // ── Tab 2: Artırma (`DIALOG 4270`, Screenshot `222054.png`) ──────────────────
    fn show_tab_artirma(
        &mut self,
        ui: &mut Ui,
        ctx: &egui::Context,
        catalog: &StollCatalog,
        choices: &[(String, String)],
    ) {
        let mut props = self.working.widening.clone().unwrap_or_default();
        let before_props = props.clone();

        let mut for_all_flag = is_for_all_structures(props.for_all_structures);
        let mut cur_struct = if for_all_flag {
            props.for_all_structures as usize
        } else {
            self.selected_struct[1]
        };
        let active_id = cur_struct as i32;
        let mut width = get_or_default_module(&props.modules, active_id, for_all_flag).width;
        if width == 0 {
            if let Some(step_w) = self
                .working
                .curve
                .as_ref()
                .and_then(|c| c.steps.first())
                .map(|s| s.widening_width)
                .filter(|&w| w > 0)
            {
                width = step_w;
            }
        }
        let mut width_changed = false;

        ui.horizontal(|ui| {
            ui.label(tr_en("Genişlik:", "Width:"));
            ui.add_space(12.0);
            if win32_int_edit(ui, "lp_artirma_width", &mut width, 42.0, 0..=999) {
                get_or_insert_module(&mut props.modules, active_id, for_all_flag).width = width;
                width_changed = true;
            }
        });

        // Sync widening width to curve steps if present (`DLG-05`)
        if width_changed {
            if let Some(ref mut curve) = self.working.curve {
                for st in &mut curve.steps {
                    st.widening_width = width;
                }
            }
        }

        ui.add_space(4.0);

        win32_group_box_on(ui, tr_en("Genel", "General"), TAB_PANE_BG, |ui| {
            let top_y = ui.cursor().top();
            let avail_w = ui.available_width();
            let half_w = (avail_w * 0.50).max(200.0);
            let mut div_x = ui.cursor().left() + half_w;
            let resp_h = ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(half_w - 6.0);
                    ui.add_enabled_ui(false, |ui| {
                        win32_checkbox(
                            ui,
                            &mut props.execute_immediately,
                            tr_en("Artırmayı hemen uygula", "Execute widening immediately"),
                        );
                    });
                });
                div_x = ui.cursor().left() + 2.0;
                ui.add_space(10.0);
                ui.vertical(|ui| {
                    win32_checkbox(
                        ui,
                        &mut props.use_module_color,
                        tr_en("Modül rengi kullan", "Use module color"),
                    );
                });
            });
            ui.painter().line_segment(
                [pos2(div_x, top_y), pos2(div_x, resp_h.response.rect.bottom())],
                Stroke::new(1.0_f32, Color32::from_rgb(0xDC, 0xDC, 0xDC)),
            );
        });

        ui.add_space(4.0);

        let (mut nar_pos, mut cur_guid) = {
            let m = get_or_default_module(&props.modules, active_id, for_all_flag);
            (m.narrowing_position, m.id)
        };
        let mut nar_pos_changed = false;

        let mut guid_changed = false;
        win32_group_box_on(ui, tr_en("Modül düzeni", "Module arrangement"), TAB_PANE_BG, |ui| {
            // Stoll `DIALOG 4270`: radios map (before, with, after) -> (1, 4, 2)
            let mut pos_mode = match nar_pos {
                1 => 1,
                2 => 2,
                _ => 4,
            };
            let p_changed = win32_radio(
                ui,
                &mut pos_mode,
                1,
                tr_en("mevcut aktarmalardan önce artır", "Widen before existing transfer"),
            )
            .changed()
                | win32_radio(
                    ui,
                    &mut pos_mode,
                    4,
                    tr_en("mevcut aktarmalar ile artır", "Widen with existing transfer"),
                )
                .changed()
                | win32_radio(
                    ui,
                    &mut pos_mode,
                    2,
                    tr_en("mevcut aktarmalardan sonra artır", "Widen after existing transfer"),
                )
                .changed();
            if p_changed {
                nar_pos = pos_mode;
                nar_pos_changed = true;
            }

            ui.add_space(6.0);

            guid_changed = self.show_module_picker_body(
                ui,
                ctx,
                catalog,
                choices,
                "artirma",
                &mut for_all_flag,
                &mut cur_struct,
                &mut cur_guid,
                PreviewCategory::Widening,
                None,
                None,
                false,
                None,
                None,
            );
        });

        self.selected_struct[1] = cur_struct;
        props.for_all_structures = encode_for_all_structures(for_all_flag, cur_struct);
        let final_id = cur_struct as i32;
        if nar_pos_changed
            || guid_changed
            || props.for_all_structures != before_props.for_all_structures
        {
            let m = get_or_insert_module(&mut props.modules, final_id, for_all_flag);
            if m.width == 0 && width > 0 {
                m.width = width;
            }
            if nar_pos_changed {
                m.narrowing_position = nar_pos;
            }
            if guid_changed {
                m.id = cur_guid;
            }
        }

        if props != before_props {
            if props.for_all_structures != before_props.for_all_structures {
                let active_w = get_or_default_module(&props.modules, final_id, for_all_flag).width;
                if active_w > 0 {
                    if let Some(ref mut curve) = self.working.curve {
                        for st in &mut curve.steps {
                            st.widening_width = active_w;
                        }
                    }
                }
            }
            self.working.widening = Some(props);
            self.working.ensure_child_slot(KanteChildSlot::Widening);
        }
    }

    // ── Tab 3: Remayözleme (`DIALOG 4268`, Screenshot `222102.png`) ──────────────
    fn show_tab_remayozleme(
        &mut self,
        ui: &mut Ui,
        ctx: &egui::Context,
        catalog: &StollCatalog,
        choices: &[(String, String)],
    ) {
        let mut props = self.working.binding_off.clone().unwrap_or_default();
        let before_props = props.clone();

        win32_group_box_on(ui, tr_en("Genel", "General"), TAB_PANE_BG, |ui| {
            ui.horizontal(|ui| {
                win32_checkbox(
                    ui,
                    &mut props.use_module_color,
                    tr_en("Modül rengi kullan", "Use module color"),
                );
                ui.add_space(24.0);
                ui.label(tr_en("Kademe Sırası:", "Step Rows:"));
                for val in [1, 2, 3] {
                    win32_radio(ui, &mut self.bind_off_step_rows, val, &val.to_string());
                }
            });
        });

        ui.add_space(6.0);

        let mut for_all_flag = is_for_all_structures(props.for_all_structures);
        let mut cur_struct = if for_all_flag {
            props.for_all_structures as usize
        } else {
            self.selected_struct[2]
        };
        let active_id = cur_struct as i32;
        let mut cur_guid = get_or_default_module(&props.modules, active_id, for_all_flag).id;
        let mut bo_type = self.bind_off_type_idx.min(1);
        let bo_cat = if bo_type == 1 {
            PreviewCategory::BindOffCa
        } else {
            PreviewCategory::BindOff
        };

        let prev_struct = cur_struct;
        let prev_bo_type = bo_type;
        let mut guid_changed = false;
        win32_group_box_on(ui, tr_en("Modül düzeni", "Module arrangement"), TAB_PANE_BG, |ui| {
            guid_changed = self.show_module_picker_body(
                ui,
                ctx,
                catalog,
                choices,
                "remayoz",
                &mut for_all_flag,
                &mut cur_struct,
                &mut cur_guid,
                bo_cat,
                Some(&mut bo_type),
                None,
                false,
                None,
                None,
            );
        });

        // If the user switched structure (and didn't manually toggle Remayözleme-tipi),
        // re-infer Modül vs RA for the newly selected structure's assigned module (resetting to Modül if empty).
        if cur_struct != prev_struct && bo_type == prev_bo_type {
            let next_guid = get_or_default_module(&props.modules, cur_struct as i32, for_all_flag).id;
            if !next_guid.is_empty() && !next_guid.eq_ignore_ascii_case(ZERO_GUID) {
                let ext_name = choices
                    .iter()
                    .find(|(g, _)| g.eq_ignore_ascii_case(&next_guid))
                    .map(|(_, n)| n.as_str());
                bo_type = catalog.bind_off_type_for_guid_with_name(&next_guid, ext_name);
            } else {
                bo_type = 0;
            }
        }
        self.bind_off_type_idx = bo_type;
        self.selected_struct[2] = cur_struct;
        props.for_all_structures = encode_for_all_structures(for_all_flag, cur_struct);
        let final_id = cur_struct as i32;
        if guid_changed || props.for_all_structures != before_props.for_all_structures {
            let m = get_or_insert_module(&mut props.modules, final_id, for_all_flag);
            if guid_changed {
                m.id = cur_guid;
            }
        }

        if props != before_props {
            self.working.binding_off = Some(props);
            self.working.ensure_child_slot(KanteChildSlot::BindingOff);
        }
    }

    // ── Tab 4: Kenar düzeltme (`DIALOG 4269`, Screenshot `222110.png`) ───────────
    fn show_tab_kenar_duzeltme(
        &mut self,
        ui: &mut Ui,
        ctx: &egui::Context,
        catalog: &StollCatalog,
        choices: &[(String, String)],
    ) {
        let mut props = self.working.fade_out.clone().unwrap_or_default();
        let before_props = props.clone();

        let mut for_all_flag = is_for_all_structures(props.for_all_structures);
        let mut cur_struct = if for_all_flag {
            props.for_all_structures as usize
        } else {
            self.selected_struct[3]
        };
        let active_id = cur_struct as i32;
        let active_mod = get_or_default_module(&props.modules, active_id, for_all_flag);
        let mut width = active_mod.width;
        if width == 0 {
            if let Some(step_w) = self
                .working
                .curve
                .as_ref()
                .and_then(|c| c.steps.first())
                .map(|s| s.fade_out_width)
                .filter(|&w| w > 0)
            {
                width = step_w;
            }
        }
        let mut cur_guid = active_mod.id.clone();
        let mut width_changed = false;
        let has_valid_module = !cur_guid.is_empty() && !cur_guid.eq_ignore_ascii_case(ZERO_GUID);
        let fade_width_enabled = has_valid_module;

        ui.horizontal(|ui| {
            ui.add_enabled_ui(fade_width_enabled, |ui| {
                ui.label(tr_en("Kenar düzeltme eni:", "Fade-out width:"));
                ui.add_space(12.0);
                if win32_int_edit(ui, "lp_kenar_width", &mut width, 42.0, 0..=999) {
                    get_or_insert_module(&mut props.modules, active_id, for_all_flag).width = width;
                    width_changed = true;
                }
            });
        });

        // Propagate fade-out width to curve steps if present (`DLG-07`)
        if width_changed {
            if let Some(ref mut curve) = self.working.curve {
                for st in &mut curve.steps {
                    st.fade_out_width = width;
                }
            }
        }

        ui.add_space(4.0);

        win32_group_box_on(ui, tr_en("Genel", "General"), TAB_PANE_BG, |ui| {
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_min_width(275.0);
                    win32_checkbox(
                        ui,
                        &mut props.use_module_color,
                        tr_en("Modül rengi kullan", "Use module color"),
                    );
                    win32_checkbox(
                        ui,
                        &mut props.no_auto_fade_out,
                        tr_en(
                            "Jakarda otomatik kenar düzleme yok",
                            "No automatic fade-out in jacquard",
                        ),
                    );
                });
                ui.vertical(|ui| {
                    ui.set_max_width(130.0);
                    win32_group_box_on(ui, tr_en("Modül-Offset", "Module offset"), TAB_PANE_BG, |ui| {
                        ui.horizontal(|ui| {
                            let (ir, _) =
                                ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
                            paint_icon(ui.painter(), ir, IconKind::HorizontalArrow, true);
                            win32_int_edit(
                                ui,
                                "lp_kenar_off_x",
                                &mut props.offset_x,
                                46.0,
                                -99..=99,
                            );
                        });
                    });
                });
            });
        });

        ui.add_space(4.0);

        let mut guid_changed = false;
        win32_group_box_on(ui, tr_en("Modül düzeni", "Module arrangement"), TAB_PANE_BG, |ui| {
            guid_changed = self.show_module_picker_body(
                ui,
                ctx,
                catalog,
                choices,
                "kenar",
                &mut for_all_flag,
                &mut cur_struct,
                &mut cur_guid,
                PreviewCategory::FadeOut,
                None,
                None,
                false,
                None,
                None,
            );
        });

        self.selected_struct[3] = cur_struct;
        props.for_all_structures = encode_for_all_structures(for_all_flag, cur_struct);
        let final_id = cur_struct as i32;
        if guid_changed || props.for_all_structures != before_props.for_all_structures {
            let m = get_or_insert_module(&mut props.modules, final_id, for_all_flag);
            if guid_changed {
                m.id = cur_guid;
            }
        }

        if props != before_props {
            if props.for_all_structures != before_props.for_all_structures {
                let active_w = get_or_default_module(&props.modules, final_id, for_all_flag).width;
                if let Some(ref mut curve) = self.working.curve {
                    for st in &mut curve.steps {
                        st.fade_out_width = active_w;
                    }
                }
            }
            self.working.fade_out = Some(props);
            self.working.ensure_child_slot(KanteChildSlot::FadeOut);
        }
    }

    // ── Tab 5 (Başlama `222119.png`) & Tab 6 (Bitiş `222125.png`) ───────────────
    // Lazy materialization (`DLG-08`): never insert a new `[Punkt]` until a field is actually edited!
    fn show_tab_point(
        &mut self,
        ui: &mut Ui,
        ctx: &egui::Context,
        catalog: &StollCatalog,
        choices: &[(String, String)],
        point_slot: usize,
        category: PreviewCategory,
        elem_art_id: i32,
    ) {
        let slot_i32 = point_slot as i32;
        let existing_pos = self.working.points.iter().position(|p| p.index == slot_i32);
        let mut pt_copy = existing_pos
            .map(|i| self.working.points[i].clone())
            .unwrap_or_else(|| PointEntry {
                index: slot_i32,
                punkt_art_tag_id: PointKind::Normal.to_id(),
                for_all_structures: ALL_STRUCTURES_NONE,
                mark_ke_alignment: None,
                number_of_marks: None,
                ..PointEntry::default()
            });
        let before_copy = pt_copy.clone();

        let struct_slot = 4 + point_slot;
        let mut cur_struct = self.selected_struct[struct_slot];

        let mut delete_existing = false;
        win32_group_box_on(ui, tr_en("Genel", "General"), TAB_PANE_BG, |ui| {
            ui.horizontal(|ui| {
                win32_checkbox(
                    ui,
                    &mut pt_copy.use_module_color,
                    tr_en("Modül rengi kullan", "Use module color"),
                );
                if existing_pos.is_some() {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if win32_button(ui, tr_en("İşareti Sil", "Delete Marker"), vec2(94.0, 20.0), true).clicked() {
                            delete_existing = true;
                        }
                    });
                }
            });
        });
        if delete_existing {
            if let Some(pos) = existing_pos {
                self.working.points.remove(pos);
                self.working
                    .child_order
                    .retain(|slot| !matches!(slot, KanteChildSlot::Point(i) if *i == pos));
                for slot in &mut self.working.child_order {
                    if let KanteChildSlot::Point(i) = slot {
                        if *i > pos {
                            *i -= 1;
                        }
                    }
                }
            }
            return;
        }

        ui.add_space(4.0);

        // Original Stoll `Başlama` / `Bitiş` `Fonksiyon:` dropdown shows `Normal` (0) and
        // `yaka kesimi alt orta` (3). On Tab 6 (`Bitiş`), disable when element is `Yaka Kesimi` (2)
        // or `Kesim Yaka açıklığı` (7).
        let pt_func_enabled = !(point_slot == 1 && (elem_art_id == 2 || elem_art_id == 7));
        win32_group_box_on(ui, tr_en("Fonksiyon", "Function"), TAB_PANE_BG, |ui| {
            let cur_kind = PointKind::from_id(pt_copy.punkt_art_tag_id);
            let cur_label = match pt_copy.punkt_art_tag_id {
                0 => "Normal",
                3 => tr_en("yaka kesimi alt orta", "Neckline bottom center"),
                _ => cur_kind.label_tr(),
            };
            ui.horizontal(|ui| {
                ui.add_enabled_ui(pt_func_enabled, |ui| {
                    let kind_opts = [PointKind::Normal.to_id(), PointKind::Hole.to_id()];
                    let combo_resp = win32_combo_scope(ui, |ui| {
                        egui::ComboBox::from_id_salt(format!("lp_pt_func_{point_slot}"))
                            .width(210.0)
                            .selected_text(cur_label)
                            .show_ui(ui, |ui| {
                                ui.selectable_value(
                                    &mut pt_copy.punkt_art_tag_id,
                                    PointKind::Normal.to_id(),
                                    "Normal",
                                );
                                ui.selectable_value(
                                    &mut pt_copy.punkt_art_tag_id,
                                    PointKind::Hole.to_id(),
                                    tr_en("yaka kesimi alt orta", "Neckline bottom center"),
                                );
                            })
                            .response
                    });
                    cycle_combo_on_wheel(
                        ui,
                        &combo_resp,
                        &mut pt_copy.punkt_art_tag_id,
                        &kind_opts,
                    );
                });
                if pt_copy.punkt_art_tag_id == 3 {
                    ui.add_space(24.0);
                    let (badge_r, _) = ui.allocate_exact_size(vec2(56.0, 26.0), Sense::hover());
                    paint_vneck_graphic_badge(ui.painter(), badge_r);
                }
            });
        });

        ui.add_space(4.0);

        let mut for_all_flag = is_for_all_structures(pt_copy.for_all_structures);
        if for_all_flag {
            cur_struct = pt_copy.for_all_structures as usize;
        }
        let active_id = cur_struct as i32;
        let mut cur_guid = get_or_default_module(&pt_copy.modules, active_id, for_all_flag).id;
        let mut off_xy = pt_copy
            .offsets
            .first()
            .map(|o| (o.x, o.y))
            .unwrap_or((0, 0));

        let id_tag = if point_slot == 0 { "baslama" } else { "bitis" };
        let effective_category = if pt_copy.punkt_art_tag_id == 3
            || (point_slot == 0 && pt_copy.punkt_art_tag_id == PointKind::TopLeftNeck.to_id())
        {
            PreviewCategory::PointStartVneck
        } else {
            category
        };

        let mut guid_changed = false;
        let sides_enabled = pt_copy.punkt_art_tag_id == 0;
        let (mut side_l, mut side_r) = self.point_sides[point_slot];
        win32_group_box_on(ui, tr_en("Modül düzeni", "Module arrangement"), TAB_PANE_BG, |ui| {
            guid_changed = self.show_module_picker_body(
                ui,
                ctx,
                catalog,
                choices,
                id_tag,
                &mut for_all_flag,
                &mut cur_struct,
                &mut cur_guid,
                effective_category,
                None,
                Some(&mut off_xy),
                false,
                None,
                Some((&mut side_l, &mut side_r, sides_enabled)),
            );
        });
        self.point_sides[point_slot] = (side_l, side_r);

        self.selected_struct[struct_slot] = cur_struct;
        pt_copy.for_all_structures = encode_for_all_structures(for_all_flag, cur_struct);
        if !pt_copy.offsets.is_empty() || off_xy != (0, 0) {
            if pt_copy.offsets.is_empty() {
                pt_copy.offsets.push(PointOffset::default());
            }
            pt_copy.offsets[0].x = off_xy.0;
            pt_copy.offsets[0].y = off_xy.1;
        }

        let final_id = cur_struct as i32;
        if guid_changed || pt_copy.for_all_structures != before_copy.for_all_structures {
            let m = get_or_insert_module(&mut pt_copy.modules, final_id, for_all_flag);
            if guid_changed {
                m.id = cur_guid;
            }
        }

        // Only write back / materialize into `self.working.points` if user actually changed something!
        if pt_copy != before_copy {
            if pt_copy.offsets.is_empty() {
                pt_copy.offsets.push(PointOffset::default());
            }
            if let Some(pos) = existing_pos {
                self.working.points[pos] = pt_copy;
            } else {
                let new_idx = self.working.points.len();
                self.working.points.push(pt_copy);
                self.working.ensure_child_slot(KanteChildSlot::Point(new_idx));
            }
        }
    }

    // ── Tab 7: Bağlantılar (`DIALOG 4273` `15739` CCheckListBox, K&W only) ──────
    fn show_tab_baglantilar(&mut self, ui: &mut Ui) {
        let mut cp = self.working.connection_points.clone().unwrap_or_default();
        let before_cp = cp.clone();

        win32_group_box_on(
            ui,
            tr_en(
                "Bağlantı noktaları ([ConnectionPoints])",
                "Connection points ([ConnectionPoints])",
            ),
            TAB_PANE_BG,
            |ui| {
                ui.label(
                    egui::RichText::new(tr_en(
                        "K&W elemanları arası bağlantı noktası kimliklerini işaretleyin:",
                        "Select connection point IDs between K&W elements:",
                    ))
                    .font(regular_font(10.5))
                    .color(colors::TEXT_SECONDARY),
                );
                ui.add_space(6.0);

                // Collect standard Stoll bit IDs (1, 2, 4, ..., 8192) + any custom IDs present
                let mut candidate_ids: Vec<i32> = (0..14).map(|shift| 1i32 << shift).collect();
                for pt in &cp.points {
                    if !candidate_ids.contains(&pt.connect_id) {
                        candidate_ids.push(pt.connect_id);
                    }
                }

                Frame::NONE
                    .fill(colors::INPUT_BG)
                    .stroke(Stroke::new(1.0_f32, colors::BORDER_DARK))
                    .inner_margin(Margin::same(4))
                    .show(ui, |ui| {
                        egui::ScrollArea::vertical()
                            .id_salt("lp_conn_list_scroll")
                            .min_scrolled_height(260.0)
                            .max_height(260.0)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                for &cid in &candidate_ids {
                                    let pos = cp.points.iter().position(|p| p.connect_id == cid);
                                    let mut checked = pos.is_some();
                                    let lbl = format!("{} {cid}", tr_en("Bağlantı", "Connection"));
                                    ui.horizontal(|ui| {
                                        if win32_checkbox(ui, &mut checked, &lbl).changed() {
                                            if checked {
                                                cp.points.push(ConnectPoint {
                                                    connect_id: cid,
                                                    connect_type: None,
                                                    direction: true,
                                                    raw: Default::default(),
                                                });
                                            } else if let Some(idx) = pos {
                                                cp.points.remove(idx);
                                            }
                                        }
                                        if let Some(idx) = pos {
                                            if checked {
                                                if let Some(pt) = cp.points.get_mut(idx) {
                                                    ui.add_space(16.0);
                                                    win32_checkbox(
                                                        ui,
                                                        &mut pt.direction,
                                                        tr_en("İleri (ja)", "Forward (ja)"),
                                                    );
                                                }
                                            }
                                        }
                                    });
                                }
                            });
                    });
            },
        );

        if cp != before_cp {
            self.working.connection_points = Some(cp);
            self.working
                .ensure_child_slot(KanteChildSlot::ConnectionPoints);
        }
    }

    fn queue_pending_local_module(&mut self, guid: String, name: String) {
        let norm = normalize_guid(&guid);
        if norm.is_empty() || norm == ZERO_GUID {
            return;
        }
        if !self
            .pending_local_modules
            .iter()
            .any(|(g, _)| normalize_guid(g) == norm)
        {
            self.pending_local_modules.push((guid, name));
        }
    }

    fn seed_session_dropped_from_doc(&mut self, doc: &FormDocument, catalog: &StollCatalog) {
        let ext_names: HashMap<String, String> = doc
            .header
            .external_local_modules
            .iter()
            .filter_map(|ext| {
                let g = normalize_guid(&ext.guid);
                if !g.is_empty() && g != ZERO_GUID {
                    Some((g, ext.name.clone()))
                } else {
                    None
                }
            })
            .collect();

        let maybe_record =
            |this: &mut Self, cat: ModuleCategory, struct_id: i32, guid: &str| {
                let norm = normalize_guid(guid);
                if norm.is_empty() || norm == ZERO_GUID {
                    return;
                }
                let q_struct = if cat.is_flat_category() { -1 } else { struct_id };
                let in_std = catalog
                    .modules_for_category_and_structure(cat, q_struct)
                    .iter()
                    .any(|m| normalize_guid(&m.guid) == norm);
                if in_std {
                    return;
                }
                let disp = ext_names
                    .get(&norm)
                    .cloned()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| catalog.module_name(&norm));
                this.record_session_dropped_module(cat, struct_id, &norm, disp);
            };

        for el in &doc.elements {
            for line in el.left_lines.iter().chain(el.right_lines.iter()) {
                if let Some(n) = &line.narrowing {
                    for m in &n.modules {
                        let cat = if m.fair_isle_status != 0
                            || catalog.is_narrowing_multistage_guid(&m.id)
                        {
                            ModuleCategory::NarrowingMultistage
                        } else {
                            ModuleCategory::Narrowing
                        };
                        maybe_record(self, cat, m.module_art_id, &m.id);
                    }
                }
                if let Some(w) = &line.widening {
                    for m in &w.modules {
                        maybe_record(self, ModuleCategory::Widening, m.module_art_id, &m.id);
                    }
                }
                if let Some(b) = &line.binding_off {
                    for m in &b.modules {
                        let norm = normalize_guid(&m.id);
                        let ext_n = ext_names.get(&norm).map(|s| s.as_str());
                        let cat = if catalog.bind_off_type_for_guid_with_name(&m.id, ext_n) == 1 {
                            ModuleCategory::BindOffCa
                        } else {
                            ModuleCategory::BindOff
                        };
                        maybe_record(self, cat, m.module_art_id, &m.id);
                    }
                }
                if let Some(f) = &line.fade_out {
                    for m in &f.modules {
                        maybe_record(self, ModuleCategory::FadeOut, m.module_art_id, &m.id);
                    }
                }
                for p in &line.points {
                    let cat = if p.index == 0 {
                        if p.punkt_art_tag_id == PointKind::TopLeftNeck.to_id() {
                            ModuleCategory::StartVneck
                        } else {
                            ModuleCategory::Start
                        }
                    } else {
                        ModuleCategory::End
                    };
                    for m in &p.modules {
                        maybe_record(self, cat, m.module_art_id, &m.id);
                    }
                }
            }
        }
    }

    fn record_session_dropped_module(
        &mut self,
        category: ModuleCategory,
        struct_id: i32,
        guid: &str,
        display_name: String,
    ) {
        let norm = normalize_guid(guid);
        if norm.is_empty() || norm == ZERO_GUID {
            return;
        }
        let key_struct = if category.is_flat_category() { 0 } else { struct_id };
        let list = self
            .session_dropped_modules
            .entry((category, key_struct))
            .or_default();
        if let Some(existing) = list.iter_mut().find(|(g, _)| normalize_guid(g) == norm) {
            if !display_name.trim().is_empty() {
                existing.1 = display_name;
            }
        } else {
            let lbl = if display_name.trim().is_empty() {
                norm.clone()
            } else {
                display_name
            };
            list.push((norm, lbl));
        }
    }

    // ── Shared `Modül düzeni` 12-structure ListBox + Module Combo + 128x128 Preview ─
    #[allow(clippy::too_many_arguments)]
    fn show_module_picker_body(
        &mut self,
        ui: &mut Ui,
        ctx: &egui::Context,
        catalog: &StollCatalog,
        choices: &[(String, String)],
        id_tag: &str,
        for_all_flag: &mut bool,
        selected_struct: &mut usize,
        cur_guid: &mut String,
        category: PreviewCategory,
        mut bind_off_type: Option<&mut usize>,
        mut offset_xy: Option<&mut (i32, i32)>,
        multistage_mode: bool,
        mut show_all_models: Option<&mut bool>,
        mut point_side_flags: Option<(&mut bool, &mut bool, bool)>,
    ) -> bool {
        let mut guid_changed = false;
        let initial_active_category = match &bind_off_type {
            Some(bo_idx) if **bo_idx == 1 => PreviewCategory::BindOffCa,
            _ => category,
        };
        ui.horizontal_top(|ui| {
            // Left column: 12-item Knitting Structure ListBox (or single `'Tüm örgü türleri'` row in `çok kademeli`)
            ui.vertical(|ui| {
                ui.set_width(188.0);

                // Small knitting structure header icon centered above listbox (like `222038.png`)
                ui.horizontal(|ui| {
                    ui.add_space(76.0);
                    let (icon_r, _) = ui.allocate_exact_size(vec2(24.0, 14.0), Sense::hover());
                    paint_structure_badge_icon(ui.painter(), icon_r);
                });

                // Sunken ListBox frame
                let list_h = 192.0;
                Frame::NONE
                    .fill(if *for_all_flag && !multistage_mode {
                        Color32::BLACK
                    } else {
                        colors::INPUT_BG
                    })
                    .stroke(Stroke::new(1.0_f32, colors::BORDER_DARK))
                    .inner_margin(Margin::same(1))
                    .show(ui, |ui| {
                        ui.set_width(184.0);
                        ui.set_min_height(list_h);
                        let row_h = list_h / (KNITTING_STRUCTURES.len() as f32);
                        let drop_hi_stroke = Stroke::new(2.0_f32, Color32::from_rgb(0x16, 0xA3, 0x4A));
                        if multistage_mode {
                            let (row_rect, _) =
                                ui.allocate_exact_size(vec2(182.0, row_h), Sense::hover());
                            let painter = ui.painter();
                            painter.rect_filled(row_rect, CornerRadius::ZERO, colors::WIN_BLUE);
                            painter.text(
                                pos2(row_rect.left() + 4.0, row_rect.center().y),
                                Align2::LEFT_CENTER,
                                knitting_structure_name_tr(-1),
                                regular_font(10.5),
                                Color32::WHITE,
                            );
                            if self
                                .pending_m3_hover
                                .as_ref()
                                .is_some_and(|(_, _, pos)| row_rect.contains(*pos))
                            {
                                painter.rect_stroke(
                                    row_rect,
                                    CornerRadius::ZERO,
                                    drop_hi_stroke,
                                    egui::StrokeKind::Inside,
                                );
                            }
                            if self
                                .pending_m3_drop
                                .as_ref()
                                .is_some_and(|(_, _, pos)| row_rect.contains(*pos))
                            {
                                if let Some((guid, local_name, _)) = self.pending_m3_drop.take() {
                                    *cur_guid = guid.clone();
                                    guid_changed = true;
                                    self.cached_cat_choices = None;
                                    let disp_n = local_name
                                        .clone()
                                        .unwrap_or_else(|| catalog.module_name(&guid));
                                    self.record_session_dropped_module(
                                        initial_active_category.to_module_category(),
                                        0,
                                        &guid,
                                        disp_n,
                                    );
                                    if let Some(name) = local_name {
                                        self.queue_pending_local_module(guid, name);
                                    }
                                    ctx.request_repaint();
                                }
                            }
                        } else {
                            for (idx, ks) in KNITTING_STRUCTURES.iter().enumerate() {
                                let (row_rect, resp) =
                                    ui.allocate_exact_size(vec2(182.0, row_h), Sense::click());
                                let painter = ui.painter();

                                if *for_all_flag {
                                    if idx == *selected_struct {
                                        // Active structure row: white icon + green `✓` + blue selection bar (`222038.png`!)
                                        let icon_rect = Rect::from_min_size(
                                            row_rect.min,
                                            vec2(16.0, row_rect.height()),
                                        );
                                        let label_rect = Rect::from_min_max(
                                            pos2(row_rect.left() + 16.0, row_rect.top()),
                                            row_rect.max,
                                        );
                                        painter.rect_filled(
                                            icon_rect,
                                            CornerRadius::ZERO,
                                            Color32::WHITE,
                                        );
                                        painter.rect_filled(
                                            label_rect,
                                            CornerRadius::ZERO,
                                            colors::WIN_BLUE,
                                        );
                                        // Crisp green checkmark
                                        let c = icon_rect.center();
                                        let g_stroke =
                                            Stroke::new(1.8_f32, Color32::from_rgb(0x00, 0xA8, 0x00));
                                        painter.line_segment(
                                            [pos2(c.x - 4.0, c.y), pos2(c.x - 1.0, c.y + 3.5)],
                                            g_stroke,
                                        );
                                        painter.line_segment(
                                            [pos2(c.x - 1.0, c.y + 3.5), pos2(c.x + 4.5, c.y - 4.0)],
                                            g_stroke,
                                        );
                                        painter.text(
                                            pos2(label_rect.left() + 3.0, label_rect.center().y),
                                            Align2::LEFT_CENTER,
                                            knitting_structure_name_tr(ks.id),
                                            regular_font(10.5),
                                            Color32::WHITE,
                                        );
                                        if self
                                            .pending_m3_hover
                                            .as_ref()
                                            .is_some_and(|(_, _, pos)| row_rect.contains(*pos))
                                        {
                                            painter.rect_stroke(
                                                row_rect,
                                                CornerRadius::ZERO,
                                                drop_hi_stroke,
                                                egui::StrokeKind::Inside,
                                            );
                                        }
                                        if self
                                            .pending_m3_drop
                                            .as_ref()
                                            .is_some_and(|(_, _, pos)| row_rect.contains(*pos))
                                        {
                                            if let Some((guid, local_name, _)) =
                                                self.pending_m3_drop.take()
                                            {
                                                *cur_guid = guid.clone();
                                                guid_changed = true;
                                                self.cached_cat_choices = None;
                                                let disp_n = local_name
                                                    .clone()
                                                    .unwrap_or_else(|| catalog.module_name(&guid));
                                                self.record_session_dropped_module(
                                                    initial_active_category.to_module_category(),
                                                    idx as i32,
                                                    &guid,
                                                    disp_n,
                                                );
                                                if let Some(name) = local_name {
                                                    self.queue_pending_local_module(guid, name);
                                                }
                                                ctx.request_repaint();
                                            }
                                        }
                                    } else {
                                        // Rows 1..11: solid black background + crisp red `X` (`222038.png`, `222102.png`, `222110.png`)
                                        painter.rect_filled(
                                            row_rect,
                                            CornerRadius::ZERO,
                                            Color32::BLACK,
                                        );
                                        let cx = row_rect.left() + 8.0;
                                        let cy = row_rect.center().y;
                                        let r_stroke =
                                            Stroke::new(1.7_f32, Color32::from_rgb(0xFF, 0x18, 0x18));
                                        painter.line_segment(
                                            [pos2(cx - 4.0, cy - 4.0), pos2(cx + 4.0, cy + 4.0)],
                                            r_stroke,
                                        );
                                        painter.line_segment(
                                            [pos2(cx - 4.0, cy + 4.0), pos2(cx + 4.0, cy - 4.0)],
                                            r_stroke,
                                        );
                                    }
                                } else {
                                    // Individual per-structure mode (`222054.png`, `222119.png`, `222125.png`)
                                    let is_sel = *selected_struct == idx;
                                    let is_drop_hover = self
                                        .pending_m3_hover
                                        .as_ref()
                                        .is_some_and(|(_, _, pos)| row_rect.contains(*pos));
                                    let bg = if is_drop_hover {
                                        Color32::from_rgb(0xDC, 0xFC, 0xE7)
                                    } else if is_sel {
                                        colors::WIN_BLUE
                                    } else if resp.hovered() {
                                        colors::WIN_BLUE_HOVER
                                    } else {
                                        colors::INPUT_BG
                                    };
                                    let fg = if is_sel && !is_drop_hover {
                                        Color32::WHITE
                                    } else {
                                        colors::TEXT_BLACK
                                    };
                                    painter.rect_filled(row_rect, CornerRadius::ZERO, bg);
                                    painter.text(
                                        pos2(row_rect.left() + 4.0, row_rect.center().y),
                                        Align2::LEFT_CENTER,
                                        knitting_structure_name_tr(ks.id),
                                        regular_font(10.5),
                                        fg,
                                    );
                                    if is_drop_hover {
                                        painter.rect_stroke(
                                            row_rect,
                                            CornerRadius::ZERO,
                                            drop_hi_stroke,
                                            egui::StrokeKind::Inside,
                                        );
                                    }
                                    if resp.clicked() && *selected_struct != idx {
                                        *selected_struct = idx;
                                        ctx.request_repaint();
                                    }
                                    if self
                                        .pending_m3_drop
                                        .as_ref()
                                        .is_some_and(|(_, _, pos)| row_rect.contains(*pos))
                                    {
                                        if let Some((guid, local_name, _)) =
                                            self.pending_m3_drop.take()
                                        {
                                            *selected_struct = idx;
                                            *cur_guid = guid.clone();
                                            guid_changed = true;
                                            self.cached_cat_choices = None;
                                            let disp_n = local_name
                                                .clone()
                                                .unwrap_or_else(|| catalog.module_name(&guid));
                                            self.record_session_dropped_module(
                                                initial_active_category.to_module_category(),
                                                idx as i32,
                                                &guid,
                                                disp_n,
                                            );
                                            if let Some(name) = local_name {
                                                self.queue_pending_local_module(guid, name);
                                            }
                                            ctx.request_repaint();
                                        }
                                    }
                                }
                            }
                        }
                    });

                if !multistage_mode {
                    ui.add_space(5.0);
                    win32_checkbox(
                        ui,
                        for_all_flag,
                        tr_en(
                            "Tüm örgü türleri için geçerlidir",
                            "Valid for all knitting structures",
                        ),
                    );
                }
            });

            ui.add_space(14.0);

            // Right column: Optional `Remayözleme-tipi`, `Modül:` dropdown, 128x128 preview, optional `Ofset`
            ui.vertical(|ui| {
                ui.set_min_width(250.0);

                let mut active_category = initial_active_category;
                if let Some(ref mut bo_idx) = bind_off_type {
                    ui.label(tr_en("Remayözleme-tipi:", "Bind-off type:"));
                    let bo_types = [tr_en("Modül", "Module"), tr_en("RA", "CA")];
                    let prev_bo = **bo_idx;
                    let cur_bo = bo_types.get(prev_bo).copied().unwrap_or(bo_types[0]);
                    let combo_resp = win32_combo_scope(ui, |ui| {
                        egui::ComboBox::from_id_salt(format!("lp_bo_type_{id_tag}"))
                            .width(210.0)
                            .selected_text(cur_bo)
                            .show_ui(ui, |ui| {
                                for (i, &lbl) in bo_types.iter().enumerate() {
                                    ui.selectable_value(*bo_idx, i, lbl);
                                }
                            })
                            .response
                    });
                    cycle_combo_on_wheel(ui, &combo_resp, *bo_idx, &[0, 1]);
                    if **bo_idx != prev_bo {
                        active_category = if **bo_idx == 1 {
                            PreviewCategory::BindOffCa
                        } else {
                            PreviewCategory::BindOff
                        };
                        if let Some(first) = catalog
                            .modules_for_category_and_structure(
                                active_category.to_module_category(),
                                *selected_struct as i32,
                            )
                            .first()
                        {
                            *cur_guid = first.guid.clone();
                            guid_changed = true;
                        }
                    }
                    ui.add_space(8.0);
                    ui.label(tr_en("Modül:", "Module:"));
                } else {
                    if let Some(ref mut show_all) = show_all_models {
                        ui.horizontal(|ui| {
                            ui.label(tr_en("Modül:", "Module:"));
                            ui.add_space(18.0);
                            win32_checkbox(
                                ui,
                                show_all,
                                tr_en("Tüm modelleri göster", "Show all models"),
                            );
                        });
                    } else {
                        ui.label(tr_en("Modül:", "Module:"));
                    }
                }

                // Resolve display name of current GUID first (check local/external `choices`
                // before DB lookup so dropped/local modules show their name, never raw GUID!)
                let selected_label = choices
                    .iter()
                    .find(|(g, _)| g.eq_ignore_ascii_case(cur_guid))
                    .map(|(_, name)| name.clone())
                    .unwrap_or_else(|| self.resolve_display_name(catalog, cur_guid));
                let show_all_active = show_all_models.as_deref().copied().unwrap_or(false);
                let effective_struct_id: i32 = if multistage_mode || show_all_active {
                    -1
                } else {
                    *selected_struct as i32
                };

                // Cached category- & structure-specific Stoll DB module dropdown (`ENG-01` / `#48.3`)
                let cache_key = (
                    active_category,
                    effective_struct_id,
                    normalize_guid(cur_guid),
                    choices.len(),
                );
                let cat_choices = if let Some((ref k, ref list)) = self.cached_cat_choices {
                    if *k == cache_key {
                        list.clone()
                    } else {
                        let built = collect_category_module_choices(
                            catalog,
                            active_category.to_module_category(),
                            effective_struct_id,
                            choices,
                            cur_guid,
                            &self.resolved_cache,
                        );
                        self.cached_cat_choices = Some((cache_key, built.clone()));
                        built
                    }
                } else {
                    let built = collect_category_module_choices(
                        catalog,
                        active_category.to_module_category(),
                        effective_struct_id,
                        choices,
                        cur_guid,
                        &self.resolved_cache,
                    );
                    self.cached_cat_choices = Some((cache_key, built.clone()));
                    built
                };
                let combo_salt = format!(
                    "lp_mod_combo_{id_tag}_{}_{}_{}",
                    effective_struct_id,
                    if active_category == PreviewCategory::BindOffCa { 1 } else { 0 },
                    if show_all_active { 1 } else { 0 }
                );
                let scroll_flag_id = ui.make_persistent_id(format!("{combo_salt}_was_open"));
                let was_open_prev = ui.ctx().data(|d| d.get_temp::<bool>(scroll_flag_id).unwrap_or(false));
                let mut is_open_now = false;
                let drop_cat = active_category.to_module_category();
                let drop_struct_key = if drop_cat.is_flat_category() {
                    0
                } else {
                    effective_struct_id
                };
                let extra_dropped: Vec<(String, String)> = self
                    .session_dropped_modules
                    .get(&(drop_cat, drop_struct_key))
                    .map(|list| {
                        list.iter()
                            .filter(|(g, _)| {
                                !cat_choices.iter().any(|(cg, _)| cg.eq_ignore_ascii_case(g))
                            })
                            .cloned()
                            .collect()
                    })
                    .unwrap_or_default();
                let mut picked_dropped: Option<(String, String)> = None;
                let combo_resp = win32_combo_scope(ui, |ui| {
                    egui::ComboBox::from_id_salt(&combo_salt)
                        .width(236.0)
                        .height(260.0)
                        .truncate()
                        .selected_text(&selected_label)
                        .show_ui(ui, |ui| {
                            is_open_now = true;
                            let just_opened = !was_open_prev;
                            // `(Modül yok)` option
                            let none_sel =
                                cur_guid.is_empty() || cur_guid.eq_ignore_ascii_case(ZERO_GUID);
                            let none_resp = ui.selectable_label(none_sel, tr_en("(Modül yok)", "(No module)"));
                            if just_opened && none_sel {
                                none_resp.scroll_to_me(Some(egui::Align::Center));
                            }
                            if none_resp.clicked() {
                                *cur_guid = ZERO_GUID.to_string();
                                guid_changed = true;
                            }
                            for (guid, name) in &cat_choices {
                                let is_sel = cur_guid.eq_ignore_ascii_case(guid);
                                let item_resp = ui.selectable_label(is_sel, name);
                                if just_opened && is_sel {
                                    item_resp.scroll_to_me(Some(egui::Align::Center));
                                }
                                if item_resp.clicked() {
                                    *cur_guid = guid.clone();
                                    guid_changed = true;
                                }
                            }
                            if !extra_dropped.is_empty() {
                                ui.separator();
                                ui.label(
                                    egui::RichText::new(tr_en(
                                        "Sürüklenen Modüller",
                                        "Dropped Modules",
                                    ))
                                    .font(regular_font(9.5))
                                    .color(colors::TEXT_SECONDARY),
                                );
                                for (guid, name) in &extra_dropped {
                                    let is_sel = cur_guid.eq_ignore_ascii_case(guid);
                                    let item_resp = ui.selectable_label(is_sel, name);
                                    if just_opened && is_sel {
                                        item_resp.scroll_to_me(Some(egui::Align::Center));
                                    }
                                    if item_resp.clicked() {
                                        *cur_guid = guid.clone();
                                        guid_changed = true;
                                        picked_dropped = Some((guid.clone(), name.clone()));
                                    }
                                }
                            }
                        })
                        .response
                });
                if let Some((dg, dn)) = picked_dropped {
                    self.queue_pending_local_module(dg, dn);
                }
                ui.ctx().data_mut(|d| d.insert_temp(scroll_flag_id, is_open_now));
                // Accept M1plus `M3Modules` drag-and-drop directly onto the `Modül:` dropdown
                let combo_drop_rect = combo_resp.rect.expand(3.0);
                if self
                    .pending_m3_hover
                    .as_ref()
                    .is_some_and(|(_, _, pos)| combo_drop_rect.contains(*pos))
                {
                    ui.painter().rect_stroke(
                        combo_drop_rect,
                        CornerRadius::ZERO,
                        Stroke::new(2.0_f32, Color32::from_rgb(0x16, 0xA3, 0x4A)),
                        egui::StrokeKind::Outside,
                    );
                }
                if self
                    .pending_m3_drop
                    .as_ref()
                    .is_some_and(|(_, _, pos)| combo_drop_rect.contains(*pos))
                {
                    if let Some((guid, local_name, _)) = self.pending_m3_drop.take() {
                        *cur_guid = guid.clone();
                        guid_changed = true;
                        self.cached_cat_choices = None;
                        if let Some(ref mut bo_idx) = bind_off_type {
                            **bo_idx = catalog.bind_off_type_for_guid_with_name(
                                &guid,
                                local_name.as_deref(),
                            );
                        }
                        let disp_n = local_name
                            .clone()
                            .unwrap_or_else(|| catalog.module_name(&guid));
                        self.record_session_dropped_module(
                            active_category.to_module_category(),
                            effective_struct_id,
                            &guid,
                            disp_n,
                        );
                        if let Some(name) = local_name {
                            self.queue_pending_local_module(guid, name);
                        }
                        ctx.request_repaint();
                    }
                }
                let wheel_step = combo_wheel_step(ui, &combo_resp);
                if wheel_step != 0 {
                    let cur_pos = if cur_guid.is_empty() || cur_guid.eq_ignore_ascii_case(ZERO_GUID) {
                        0
                    } else {
                        cat_choices
                            .iter()
                            .position(|(g, _)| g.eq_ignore_ascii_case(cur_guid))
                            .map(|i| i + 1)
                            .unwrap_or(0)
                    };
                    let next_pos = if wheel_step > 0 {
                        (cur_pos + 1).min(cat_choices.len())
                    } else {
                        cur_pos.saturating_sub(1)
                    };
                    if next_pos != cur_pos {
                        *cur_guid = if next_pos == 0 {
                            ZERO_GUID.to_string()
                        } else {
                            cat_choices[next_pos - 1].0.clone()
                        };
                        guid_changed = true;
                    }
                }

                ui.add_space(8.0);

                // 128×128 Stitch Module Preview Canvas
                let preview_size = if offset_xy.is_some() { 112.0 } else { 128.0 };
                let tex = self.get_or_load_module_texture(ctx, catalog, cur_guid);
                let (prev_rect, _) =
                    ui.allocate_exact_size(vec2(preview_size, preview_size), Sense::hover());

                let painter = ui.painter();
                painter.rect_filled(prev_rect, CornerRadius::ZERO, Color32::WHITE);
                if let Some(handle) = tex {
                    painter.image(
                        handle.id(),
                        prev_rect.shrink(1.0),
                        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                        Color32::WHITE,
                    );
                } else if !cur_guid.is_empty() && !cur_guid.eq_ignore_ascii_case(ZERO_GUID) {
                    paint_schematic_module_preview(painter, prev_rect.shrink(1.0), category);
                }
                painter.rect_stroke(
                    prev_rect,
                    CornerRadius::ZERO,
                    Stroke::new(1.0_f32, colors::BORDER_MID),
                    StrokeKind::Inside,
                );
                if !cur_guid.is_empty() && !cur_guid.eq_ignore_ascii_case(ZERO_GUID) {
                    ui.add_space(2.0);
                    ui.label(
                        egui::RichText::new(&selected_label)
                            .font(regular_font(9.5))
                            .color(colors::TEXT_SECONDARY),
                    );
                }

                // Optional `Ofset` group on Başlama / Bitiş tabs (`222119.png`, `222125.png`)
                if let Some(ref mut oxy) = offset_xy {
                    ui.add_space(6.0);
                    win32_group_box_on(ui, tr_en("Ofset", "Offset"), TAB_PANE_BG, |ui| {
                        ui.horizontal(|ui| {
                            let (irx, _) =
                                ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
                            paint_icon(ui.painter(), irx, IconKind::HorizontalArrow, true);
                            win32_int_edit(
                                ui,
                                format!("lp_pt_off_x_{id_tag}"),
                                &mut oxy.0,
                                42.0,
                                -999..=999,
                            );
                            ui.add_space(16.0);
                            let (iry, _) =
                                ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
                            paint_icon(ui.painter(), iry, IconKind::VerticalArrow, true);
                            win32_int_edit(
                                ui,
                                format!("lp_pt_off_y_{id_tag}"),
                                &mut oxy.1,
                                42.0,
                                -999..=999,
                            );
                        });
                    });
                }
                if let Some((ref mut side_l, ref mut side_r, sides_enabled)) = point_side_flags {
                    ui.add_space(4.0);
                    ui.add_enabled_ui(sides_enabled, |ui| {
                        ui.horizontal(|ui| {
                            win32_checkbox(ui, *side_l, tr_en("Sol çizgiler", "Left lines"));
                            ui.add_space(12.0);
                            win32_checkbox(ui, *side_r, tr_en("Sağ çizgiler", "Right lines"));
                        });
                    });
                }
            });
        });
        guid_changed
    }

    fn resolve_display_name(&mut self, catalog: &StollCatalog, guid: &str) -> String {
        let norm = normalize_guid(guid);
        if norm.is_empty() || norm == ZERO_GUID {
            return String::new();
        }
        if let Some(info) = catalog.modules_by_guid.get(&norm) {
            return info.name.clone();
        }
        if !self.resolved_cache.contains_key(&norm) {
            let loaded = catalog
                .stoll_data_root
                .as_deref()
                .and_then(|root| load_stoll_module_from_db(root, &norm));
            self.resolved_cache.insert(norm.clone(), loaded);
        }
        if let Some(Some(info)) = self.resolved_cache.get(&norm) {
            return info.name.clone();
        }
        guid.to_string()
    }

    fn get_or_load_module_texture(
        &mut self,
        ctx: &egui::Context,
        catalog: &StollCatalog,
        guid: &str,
    ) -> Option<TextureHandle> {
        let norm = normalize_guid(guid);
        if norm.is_empty() || norm == ZERO_GUID {
            return None;
        }
        if let Some(cached) = self.texture_cache.get(&norm) {
            return cached.clone();
        }

        // First look in catalog's built-in/loaded map, then load directly from Stoll Module DB
        let preview_img = catalog
            .modules_by_guid
            .get(&norm)
            .and_then(|m| m.thumbnail.clone())
            .or_else(|| {
                if !self.resolved_cache.contains_key(&norm) {
                    let loaded = catalog
                        .stoll_data_root
                        .as_deref()
                        .and_then(|root| load_stoll_module_from_db(root, &norm));
                    self.resolved_cache.insert(norm.clone(), loaded);
                }
                self.resolved_cache
                    .get(&norm)
                    .and_then(|opt| opt.as_ref())
                    .and_then(|m| m.thumbnail.clone())
            });

        let handle = preview_img.map(|img| {
            // `decode_m3_utl_bitmap` normalizes ALL Stoll bitmap formats to canonical top-down RGBA (#48 Item 4).
            let w = img.width as usize;
            let h = img.height as usize;
            let color_img = ColorImage::from_rgba_unmultiplied([w, h], &img.rgba);
            ctx.load_texture(format!("mod_bmp_{norm}"), color_img, TextureOptions::NEAREST)
        });
        self.texture_cache.insert(norm, handle.clone());
        handle
    }
}

fn normalize_guid(guid: &str) -> String {
    let t = guid.trim().to_ascii_uppercase();
    if t.is_empty() {
        return String::new();
    }
    if t.starts_with('{') && t.ends_with('}') {
        t
    } else {
        format!("{{{t}}}")
    }
}

fn collect_category_module_choices(
    catalog: &StollCatalog,
    category: ModuleCategory,
    structure_id: i32,
    doc_ext_modules: &[(String, String)],
    current_guid: &str,
    resolved_cache: &HashMap<String, Option<KnittingModuleInfo>>,
) -> Vec<(String, String)> {
    let mut list: Vec<(String, String)> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    // 1. Strictly populate from Stoll DB modules for this exact category & knitting structure,
    // preserving Stoll's exact `M3_MOD_DirChildren` order (no alphabetical re-sort, no cross-structure mixing).
    for info in catalog.modules_for_category_and_structure(category, structure_id) {
        let g = normalize_guid(&info.guid);
        if !g.is_empty() && g != ZERO_GUID && seen.insert(g.clone()) {
            list.push((g, info.name.clone()));
        }
    }

    // 2. Ensure currently assigned GUID is visible if not already in this structure's list
    // (so existing custom/deleted `.shp` assignments display cleanly without polluting other structures).
    let cur_norm = normalize_guid(current_guid);
    if !cur_norm.is_empty() && cur_norm != ZERO_GUID && !seen.contains(&cur_norm) {
        let name = resolved_cache
            .get(&cur_norm)
            .and_then(|o| o.as_ref())
            .map(|m| m.name.clone())
            .or_else(|| {
                doc_ext_modules
                    .iter()
                    .find(|(g, _)| g.eq_ignore_ascii_case(&cur_norm))
                    .map(|(_, n)| n.clone())
            })
            .unwrap_or_else(|| catalog.module_name(&cur_norm));
        list.push((cur_norm, name));
    }

    list
}

fn get_or_default_module(
    list: &[ModuleAssignment],
    struct_id: i32,
    for_all: bool,
) -> ModuleAssignment {
    if for_all {
        list.iter()
            .find(|m| m.module_art_id == struct_id)
            .or_else(|| list.iter().find(|m| m.module_art_id == 0))
            .or_else(|| list.iter().find(|m| m.module_art_id == -1))
            .or_else(|| list.first())
            .cloned()
    } else {
        list.iter()
            .find(|m| m.module_art_id == struct_id)
            .or_else(|| list.iter().find(|m| m.module_art_id == -1))
            .cloned()
    }
    .unwrap_or(ModuleAssignment {
        module_art_id: struct_id,
        ..ModuleAssignment::default()
    })
}

fn get_or_insert_module(
    list: &mut Vec<ModuleAssignment>,
    struct_id: i32,
    for_all: bool,
) -> &mut ModuleAssignment {
    if let Some(pos) = list.iter().position(|m| m.module_art_id == struct_id) {
        return &mut list[pos];
    }
    let mut base = ModuleAssignment::default();
    if for_all {
        if let Some(fallback) = list
            .iter()
            .find(|m| m.module_art_id == 0)
            .or_else(|| list.iter().find(|m| m.module_art_id == -1))
            .or_else(|| list.first())
        {
            if !fallback.id.is_empty() {
                base.id = fallback.id.clone();
            }
            base.width = fallback.width;
            base.bind_off_limit = fallback.bind_off_limit;
            base.narrowing_position = fallback.narrowing_position;
        }
    }
    base.module_art_id = struct_id;
    base.raw.original_header = Some(format!("[ModuleArt] = {struct_id}"));
    list.push(base);
    list.last_mut().expect("just pushed")
}

fn win32_int_edit(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash,
    val: &mut i32,
    width: f32,
    range: std::ops::RangeInclusive<i32>,
) -> bool {
    if let Some(txt) = win32_numeric_text_edit(ui, id_salt, val.to_string(), width, true) {
        if let Ok(parsed) = txt.trim().parse::<i32>() {
            let clamped = parsed.clamp(*range.start(), *range.end());
            if clamped != *val {
                *val = clamped;
                return true;
            }
        }
    }
    false
}

fn np_index_combo(ui: &mut Ui, id_salt: &str, idx: &mut i32) {
    let label = if *idx <= 0 {
        "-".to_string()
    } else {
        format!("{}", *idx)
    };
    let combo_resp = win32_combo_scope(ui, |ui| {
        egui::ComboBox::from_id_salt(id_salt)
            .width(44.0)
            .selected_text(label)
            .show_ui(ui, |ui| {
                ui.selectable_value(idx, 0, "-");
                for n in 1..=250 {
                    ui.selectable_value(idx, n, format!("{n}"));
                }
            })
            .response
    });
    let idx_opts: Vec<i32> = (0..=20).collect();
    cycle_combo_on_wheel(ui, &combo_resp, idx, &idx_opts);
}

fn np_tenths_edit(ui: &mut Ui, id_salt: &str, val_x100: &mut i32) {
    let display = format!("{:.1}", (*val_x100 as f64) / 100.0);
    if let Some(txt) = win32_numeric_text_edit(ui, id_salt, display, 52.0, ui.is_enabled()) {
        if let Ok(parsed) = txt.trim().replace(',', ".").parse::<f64>() {
            *val_x100 = (parsed.clamp(0.0, 25.0) * 100.0).round() as i32;
        }
    }
}

fn paint_win32_dialog_titlebar(ui: &mut Ui, title: &str, close_id: &str) -> bool {
    let w = ui.available_width().max(240.0);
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
    let close_resp = ui.interact(close_rect, ui.id().with(close_id), Sense::click());
    let hov = close_resp.hovered();
    if hov {
        painter.rect_filled(
            close_rect,
            CornerRadius::ZERO,
            Color32::from_rgb(0xE8, 0x11, 0x23),
        );
    }
    let xc = close_rect.center();
    let x_st = Stroke::new(1.1_f32, if hov { Color32::WHITE } else { colors::TEXT_BLACK });
    painter.line_segment([pos2(xc.x - 4.5, xc.y - 4.5), pos2(xc.x + 4.5, xc.y + 4.5)], x_st);
    painter.line_segment([pos2(xc.x - 4.5, xc.y + 4.5), pos2(xc.x + 4.5, xc.y - 4.5)], x_st);

    painter.text(
        pos2(bar_rect.left() + 8.0, bar_rect.center().y),
        Align2::LEFT_CENTER,
        title,
        regular_font(11.5),
        colors::TEXT_BLACK,
    );
    close_resp.clicked()
}

/// Tiny Stoll knitting-structure puzzle badge icon centered above the 12-item ListBox.
fn paint_structure_badge_icon(painter: &egui::Painter, rect: Rect) {
    let c = rect.center();
    let box_r = Rect::from_center_size(pos2(c.x + 2.0, c.y), vec2(11.0, 9.0));
    painter.rect_filled(box_r, CornerRadius::ZERO, Color32::from_rgb(0xB8, 0xA8, 0x38));
    painter.rect_stroke(
        box_r,
        CornerRadius::ZERO,
        Stroke::new(1.0_f32, colors::BORDER_BLACK),
        StrokeKind::Inside,
    );
    // Small curved arrow on left
    painter.line_segment(
        [pos2(c.x - 9.0, c.y - 2.0), pos2(c.x - 4.0, c.y - 2.0)],
        Stroke::new(1.0_f32, colors::BORDER_BLACK),
    );
    painter.line_segment(
        [pos2(c.x - 9.0, c.y - 2.0), pos2(c.x - 6.0, c.y + 1.0)],
        Stroke::new(1.0_f32, colors::BORDER_BLACK),
    );
}

/// Crisp schematic stitch preview rendered when a Stoll `M3_UTL_Bitmap` thumbnail is not installed on disk.
fn paint_schematic_module_preview(
    painter: &egui::Painter,
    rect: Rect,
    category: PreviewCategory,
) {
    let bg = Color32::from_rgb(0xD8, 0xD8, 0xD8);
    painter.rect_filled(rect, CornerRadius::ZERO, bg);

    // Subtle stitch grid
    let cols = 8;
    let rows = 8;
    let cw = rect.width() / cols as f32;
    let rh = rect.height() / rows as f32;
    let grid_col = Color32::from_rgb(0xB4, 0xB4, 0xB4);
    for c in 1..cols {
        let x = rect.left() + c as f32 * cw;
        painter.line_segment([pos2(x, rect.top()), pos2(x, rect.bottom())], Stroke::new(1.0_f32, grid_col));
    }
    for r in 1..rows {
        let y = rect.top() + r as f32 * rh;
        painter.line_segment([pos2(rect.left(), y), pos2(rect.right(), y)], Stroke::new(1.0_f32, grid_col));
    }

    // Center divider (like Stoll left/right split preview in 222038/222054)
    let cx = rect.center().x;
    painter.line_segment(
        [pos2(cx, rect.top()), pos2(cx, rect.bottom())],
        Stroke::new(2.0_f32, Color32::from_rgb(0x60, 0x60, 0x60)),
    );

    match category {
        PreviewCategory::Narrowing | PreviewCategory::NarrowingMultistage => {
            // Red front transfer arrows + green rear transfer arrows + blue knit loops at bottom
            for i in 0..3 {
                let x = rect.left() + (i as f32 + 0.8) * cw;
                let y = rect.top() + 2.5 * rh;
                painter.line_segment(
                    [pos2(x, y), pos2(x + cw, y)],
                    Stroke::new(1.5_f32, Color32::from_rgb(0xC8, 0x10, 0x10)),
                );
                let y2 = rect.top() + 5.2 * rh;
                painter.line_segment(
                    [pos2(x, y2), pos2(x + cw * 0.7, y2 - rh * 0.6)],
                    Stroke::new(1.5_f32, Color32::from_rgb(0x10, 0x80, 0x10)),
                );
            }
            for c in 0..cols {
                let lx = rect.left() + (c as f32 + 0.5) * cw;
                let ly = rect.bottom() - 0.6 * rh;
                painter.circle_stroke(
                    pos2(lx, ly),
                    cw * 0.28,
                    Stroke::new(1.2_f32, Color32::from_rgb(0x30, 0x50, 0xC8)),
                );
            }
        }
        PreviewCategory::Widening => {
            // Yellow split/widen markers + blue stitch loops
            for r in 1..6 {
                let lx = rect.left() + (1.0 + (r % 2) as f32 * 0.5) * cw;
                let rx = rect.right() - (2.0 + (r % 2) as f32 * 0.5) * cw;
                let y = rect.top() + r as f32 * rh;
                painter.rect_filled(
                    Rect::from_min_size(pos2(lx, y), vec2(cw, rh)),
                    CornerRadius::ZERO,
                    Color32::from_rgb(0xF0, 0xE8, 0x30),
                );
                painter.rect_filled(
                    Rect::from_min_size(pos2(rx, y), vec2(cw, rh)),
                    CornerRadius::ZERO,
                    Color32::from_rgb(0xF0, 0xE8, 0x30),
                );
            }
        }
        PreviewCategory::BindOff | PreviewCategory::BindOffCa => {
            // Diagonal bind-off cascade ladder
            for k in 0..6 {
                let x = rect.left() + (k as f32 + 1.0) * cw;
                let y = rect.bottom() - (k as f32 + 1.5) * rh;
                painter.rect_filled(
                    Rect::from_min_size(pos2(x, y), vec2(cw, rh)),
                    CornerRadius::ZERO,
                    Color32::from_rgb(0x50, 0x90, 0xD8),
                );
            }
        }
        PreviewCategory::FadeOut => {
            // Single knitted stitch loop icon (`222110.png`)
            painter.rect_filled(rect, CornerRadius::ZERO, Color32::WHITE);
            let c = rect.center();
            let r = rect.width() * 0.28;
            painter.circle_stroke(
                pos2(c.x, c.y - r * 0.35),
                r,
                Stroke::new(4.5_f32, Color32::from_rgb(0xC8, 0xB8, 0x60)),
            );
            painter.line_segment(
                [pos2(c.x - r * 0.7, c.y + r * 0.4), pos2(c.x - r * 0.9, rect.bottom() - 8.0)],
                Stroke::new(4.5_f32, Color32::from_rgb(0xC8, 0xB8, 0x60)),
            );
            painter.line_segment(
                [pos2(c.x + r * 0.7, c.y + r * 0.4), pos2(c.x + r * 0.9, rect.bottom() - 8.0)],
                Stroke::new(4.5_f32, Color32::from_rgb(0xC8, 0xB8, 0x60)),
            );
        }
        PreviewCategory::PointStart
        | PreviewCategory::PointStartVneck
        | PreviewCategory::PointEnd => {
            let c = rect.center();
            let d = 18.0;
            painter.line_segment(
                [pos2(c.x - d, c.y), pos2(c.x + d, c.y)],
                Stroke::new(2.0_f32, colors::WIN_BLUE),
            );
            painter.line_segment(
                [pos2(c.x, c.y - d), pos2(c.x, c.y + d)],
                Stroke::new(2.0_f32, colors::WIN_BLUE),
            );
            painter.circle_stroke(c, 8.0, Stroke::new(1.5_f32, colors::STATUS_ERR_RED));
        }
    }
}

fn tab_help_text_tr(tab: usize) -> &'static str {
    match tab {
        0 => tr_en(
            "Genel sekmesi: Çizginin temel fonksiyonunu (Reglan, Artırma, Remayözleme, Temel vb.), kenar ilmek uzunluğunu (NP ön/arka, NPS) ve 'Sakın Örme' seçeneğini belirler.",
            "General tab: Sets the line's main function (Narrowing, Widening, Bind-off, Base, etc.), stitch length at the shape edge (NP front/back), and the 'Do not knit' option.",
        ),
        1 => tr_en(
            "Reglan sekmesi: Eksiltme genişliği, remayözleme basamak sınırı, aktarma sırası (önce/beraber/sonra) ve örgü türlerine göre reglan modülü atamasını yönetir.",
            "Narrowing tab: Configures narrowing width, bind-off step limit, transfer order (before/with/after), and narrowing module assignments per knitting structure.",
        ),
        2 => tr_en(
            "Artırma sekmesi: Artırma genişliği, hemen uygulama ve örgü türlerine göre artırma modülü atamasını yönetir.",
            "Widening tab: Configures widening width, immediate execution, and widening module assignments per knitting structure.",
        ),
        3 => tr_en(
            "Remayözleme sekmesi: Kapatma / kesme (bind-off) tipi ve modül atamalarını yapılandırır.",
            "Bind-off tab: Configures bind-off type (Module / CA) and module assignments per knitting structure.",
        ),
        4 => tr_en(
            "Kenar düzeltme sekmesi: Kenar düzeltme enini, jakar otomatik düzeltme seçeneğini, modül X ofsetini ve modül atamasını belirler.",
            "Fade-out tab: Sets fade-out width, automatic jacquard fade-out option, module X offset, and module assignments.",
        ),
        5 => tr_en(
            "Başlama sekmesi: Çizgi başlangıç noktasındaki işaret fonksiyonu, ofseti ve modülünü belirler.",
            "Start tab: Configures the marker function, offset, and module at the line start point.",
        ),
        6 => tr_en(
            "Bitiş sekmesi: Çizgi bitiş noktasındaki işaret fonksiyonu, ofseti ve modülünü belirler.",
            "End tab: Configures the marker function, offset, and module at the line end point.",
        ),
        7 => tr_en(
            "Bağlantılar sekmesi: Elemanlar arasındaki (ör. kol-beden) bağlantı noktalarını ekler, düzenler veya siler.",
            "Connections tab: Adds, edits, or removes connection points between K&W elements (e.g. sleeve-body).",
        ),
        _ => tr_en("Çizgi özellikleri penceresi.", "Line properties dialog."),
    }
}

/// Dedicated 1:1 original Stoll `Yaka kesim özellikleri Çizgi: 1, sol` modal dialog (`50563`, `DLG-11`).
/// Edits the neckline element's Line 0 `[Start]` (`PointEntry` with `index = 0`, `punkt_art_tag_id = 1`).
#[derive(Clone)]
pub struct NecklinePropsDialogState {
    initialized_elem: Option<usize>,
    side: LineSide,
    working_point: PointEntry,
    orig_point: PointEntry,
    selected_struct: usize,
    show_help: bool,
    resolved_cache: HashMap<String, Option<KnittingModuleInfo>>,
    texture_cache: HashMap<String, Option<TextureHandle>>,
    cached_cat_choices: Option<(i32, String, usize, Vec<(String, String)>)>,
}

impl Default for NecklinePropsDialogState {
    fn default() -> Self {
        Self {
            initialized_elem: None,
            side: LineSide::Left,
            working_point: PointEntry {
                index: 0,
                punkt_art_tag_id: 3, // Stoll `Yaka kesimi alt orta` (verified in real Stoll V-neck .shv)
                for_all_structures: ALL_STRUCTURES_NONE,
                ..PointEntry::default()
            },
            orig_point: PointEntry::default(),
            selected_struct: 0,
            show_help: false,
            resolved_cache: HashMap::new(),
            texture_cache: HashMap::new(),
            cached_cat_choices: None,
        }
    }
}

impl NecklinePropsDialogState {
    fn resolve_display_name(&mut self, catalog: &StollCatalog, guid: &str) -> String {
        let norm = normalize_guid(guid);
        if norm.is_empty() || norm == ZERO_GUID {
            return String::new();
        }
        if let Some(info) = catalog.modules_by_guid.get(&norm) {
            return info.name.clone();
        }
        if !self.resolved_cache.contains_key(&norm) {
            let loaded = catalog
                .stoll_data_root
                .as_deref()
                .and_then(|root| load_stoll_module_from_db(root, &norm));
            self.resolved_cache.insert(norm.clone(), loaded);
        }
        if let Some(Some(info)) = self.resolved_cache.get(&norm) {
            return info.name.clone();
        }
        guid.to_string()
    }

    fn get_or_load_module_texture(
        &mut self,
        ctx: &egui::Context,
        catalog: &StollCatalog,
        guid: &str,
    ) -> Option<TextureHandle> {
        let norm = normalize_guid(guid);
        if norm.is_empty() || norm == ZERO_GUID {
            return None;
        }
        if let Some(cached) = self.texture_cache.get(&norm) {
            return cached.clone();
        }
        let preview_img = catalog
            .modules_by_guid
            .get(&norm)
            .and_then(|m| m.thumbnail.clone())
            .or_else(|| {
                if !self.resolved_cache.contains_key(&norm) {
                    let loaded = catalog
                        .stoll_data_root
                        .as_deref()
                        .and_then(|root| load_stoll_module_from_db(root, &norm));
                    self.resolved_cache.insert(norm.clone(), loaded);
                }
                self.resolved_cache
                    .get(&norm)
                    .and_then(|opt| opt.as_ref())
                    .and_then(|m| m.thumbnail.clone())
            });
        let handle = preview_img.map(|img| {
            let w = img.width as usize;
            let h = img.height as usize;
            let color_img = ColorImage::from_rgba_unmultiplied([w, h], &img.rgba);
            ctx.load_texture(format!("neck_mod_bmp_{norm}"), color_img, TextureOptions::NEAREST)
        });
        self.texture_cache.insert(norm, handle.clone());
        handle
    }

    pub fn show(
        &mut self,
        ctx: &egui::Context,
        open: &mut bool,
        doc: &mut FormDocument,
        undo: &mut UndoStack,
        state: &mut UiState,
        catalog: &StollCatalog,
    ) {
        if !*open {
            self.initialized_elem = None;
            self.show_help = false;
            return;
        }
        let elem_idx = state.selected_elem;
        let Some(el) = doc.elements.get(elem_idx) else {
            *open = false;
            self.initialized_elem = None;
            return;
        };

        if self.initialized_elem != Some(elem_idx) {
            self.initialized_elem = Some(elem_idx);
            self.side = if el.mirrored {
                LineSide::Left
            } else {
                state.active_table_side
            };
            self.show_help = false;
            let existing = el
                .lines(self.side)
                .first()
                .and_then(|l| l.points.iter().find(|p| p.index == 0))
                .cloned();
            let pt = existing.unwrap_or_else(|| PointEntry {
                index: 0,
                punkt_art_tag_id: 3, // Stoll `Yaka kesimi alt orta`
                for_all_structures: ALL_STRUCTURES_NONE,
                ..PointEntry::default()
            });
            self.selected_struct = if is_for_all_structures(pt.for_all_structures) {
                (pt.for_all_structures as usize).min(12)
            } else {
                0
            };
            self.orig_point = pt.clone();
            self.working_point = pt;
            self.cached_cat_choices = None;
        }

        let side_tr = match self.side {
            LineSide::Left => tr_en("sol", "left"),
            LineSide::Right => tr_en("sağ", "right"),
        };
        let title = if is_en() {
            format!("Neckline properties Line: 1, {side_tr}")
        } else {
            format!("Yaka kesim özellikleri Çizgi: 1, {side_tr}")
        };
        let choices: Vec<(String, String)> = doc
            .header
            .external_local_modules
            .iter()
            .filter_map(|ext| {
                let g = normalize_guid(&ext.guid);
                if !g.is_empty() && g != ZERO_GUID {
                    Some((g, ext.name.clone()))
                } else {
                    None
                }
            })
            .collect();

        let mut close =
            !ctx.wants_keyboard_input() && ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let mut commit = false;

        show_modal_backdrop(ctx, "neckline_props_backdrop", false);
        let def_pos = centered_modal_pos(ctx, vec2(494.0, 504.0));

        egui::Window::new(&title)
            .id(egui::Id::new("neckline_props_modal"))
            .title_bar(false)
            .collapsible(false)
            .movable(true)
            .resizable(false)
            .default_pos(def_pos)
            .frame(
                Frame::NONE
                    .fill(colors::CHROME_BG)
                    .stroke(Stroke::new(1.5_f32, colors::BORDER_DARK))
                    .shadow(modal_shadow())
                    .inner_margin(Margin::ZERO),
            )
            .show(ctx, |ui| {
                ui.set_min_width(488.0);
                if paint_win32_dialog_titlebar(ui, &title, "neck_close_x") {
                    close = true;
                }

                Frame::NONE
                    .fill(colors::CHROME_BG)
                    .inner_margin(Margin::same(8))
                    .show(ui, |ui| {
                        // Single Win32 tab header: `Başlama`
                        let tab_h = 22.0_f32;
                        let tab_w = 62.0_f32;
                        let (tab_bar_r, _) =
                            ui.allocate_exact_size(vec2(ui.available_width(), tab_h), Sense::hover());
                        let tab_r = Rect::from_min_size(tab_bar_r.min, vec2(tab_w, tab_h));
                        let painter = ui.painter();
                        // Bottom baseline to the right of active tab
                        painter.line_segment(
                            [
                                pos2(tab_r.right(), tab_bar_r.bottom() - 0.5),
                                pos2(tab_bar_r.right(), tab_bar_r.bottom() - 0.5),
                            ],
                            Stroke::new(1.0_f32, colors::BORDER_MID),
                        );
                        painter.rect_filled(tab_r, CornerRadius::ZERO, TAB_PANE_BG);
                        painter.line_segment(
                            [tab_r.left_top(), tab_r.right_top()],
                            Stroke::new(1.0_f32, colors::BORDER_MID),
                        );
                        painter.line_segment(
                            [tab_r.left_top(), tab_r.left_bottom()],
                            Stroke::new(1.0_f32, colors::BORDER_MID),
                        );
                        painter.line_segment(
                            [tab_r.right_top(), tab_r.right_bottom()],
                            Stroke::new(1.0_f32, colors::BORDER_MID),
                        );
                        painter.text(
                            tab_r.center(),
                            Align2::CENTER_CENTER,
                            tr_en("Başlama", "Start"),
                            regular_font(11.0),
                            colors::WIN_BLUE,
                        );

                        // White Win32 tab body pane
                        Frame::NONE
                            .fill(TAB_PANE_BG)
                            .stroke(Stroke::new(1.0_f32, colors::BORDER_MID))
                            .inner_margin(Margin::same(10))
                            .show(ui, |ui| {
                                ui.set_min_width(450.0);

                                // 1. Genel
                                win32_group_box_on(ui, tr_en("Genel", "General"), TAB_PANE_BG, |ui| {
                                    win32_checkbox(
                                        ui,
                                        &mut self.working_point.use_module_color,
                                        tr_en("Modül rengi kullan", "Use module color"),
                                    );
                                });

                                ui.add_space(6.0);

                                // 2. Fonksiyon: disabled `Yaka kesimi alt orta` + V neckline badge
                                win32_group_box_on(ui, tr_en("Fonksiyon", "Function"), TAB_PANE_BG, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.add_enabled_ui(false, |ui| {
                                            win32_combo_scope(ui, |ui| {
                                                egui::ComboBox::from_id_salt("neck_func_combo")
                                                    .width(214.0)
                                                    .selected_text(tr_en(
                                                        "Yaka kesimi alt orta",
                                                        "Neckline bottom center",
                                                    ))
                                                    .show_ui(ui, |_| {});
                                            });
                                        });
                                        ui.add_space(28.0);
                                        let (badge_r, _) = ui.allocate_exact_size(
                                            vec2(64.0, 36.0),
                                            Sense::hover(),
                                        );
                                        paint_vneck_graphic_badge(ui.painter(), badge_r);
                                    });
                                });

                                ui.add_space(6.0);

                                // 3. Modül düzeni (12-structure listbox + StartVneck module combo + 128x128 preview + Ofset)
                                let mut for_all_flag =
                                    is_for_all_structures(self.working_point.for_all_structures);
                                if for_all_flag {
                                    self.selected_struct =
                                        (self.working_point.for_all_structures as usize).min(12);
                                }
                                let active_id = self.selected_struct as i32;
                                let mut cur_guid = get_or_default_module(
                                    &self.working_point.modules,
                                    active_id,
                                    for_all_flag,
                                )
                                .id;
                                let mut off_xy = self
                                    .working_point
                                    .offsets
                                    .first()
                                    .map(|o| (o.x, o.y))
                                    .unwrap_or((0, 0));
                                let mut guid_changed = false;

                                win32_group_box_on(ui, tr_en("Modül düzeni", "Module arrangement"), TAB_PANE_BG, |ui| {
                                    ui.horizontal_top(|ui| {
                                        // Left column: structure icon + 12-item listbox + checkbox
                                        ui.vertical(|ui| {
                                            ui.set_width(188.0);
                                            ui.horizontal(|ui| {
                                                ui.add_space(76.0);
                                                let (icon_r, _) = ui.allocate_exact_size(
                                                    vec2(24.0, 14.0),
                                                    Sense::hover(),
                                                );
                                                paint_structure_badge_icon(ui.painter(), icon_r);
                                            });

                                            let list_h = 192.0;
                                            Frame::NONE
                                                .fill(if for_all_flag {
                                                    Color32::BLACK
                                                } else {
                                                    colors::INPUT_BG
                                                })
                                                .stroke(Stroke::new(1.0_f32, colors::BORDER_DARK))
                                                .inner_margin(Margin::same(1))
                                                .show(ui, |ui| {
                                                    ui.set_width(184.0);
                                                    ui.set_min_height(list_h);
                                                    let row_h = list_h / (KNITTING_STRUCTURES.len() as f32);
                                                    for (idx, ks) in
                                                        KNITTING_STRUCTURES.iter().enumerate()
                                                    {
                                                        let (row_rect, resp) = ui
                                                            .allocate_exact_size(
                                                                vec2(182.0, row_h),
                                                                Sense::click(),
                                                            );
                                                        let painter = ui.painter();
                                                        if for_all_flag {
                                                            if idx == self.selected_struct {
                                                                let icon_rect = Rect::from_min_size(
                                                                    row_rect.min,
                                                                    vec2(16.0, row_rect.height()),
                                                                );
                                                                let label_rect = Rect::from_min_max(
                                                                    pos2(
                                                                        row_rect.left() + 16.0,
                                                                        row_rect.top(),
                                                                    ),
                                                                    row_rect.max,
                                                                );
                                                                painter.rect_filled(
                                                                    icon_rect,
                                                                    CornerRadius::ZERO,
                                                                    Color32::WHITE,
                                                                );
                                                                painter.rect_filled(
                                                                    label_rect,
                                                                    CornerRadius::ZERO,
                                                                    colors::WIN_BLUE,
                                                                );
                                                                let c = icon_rect.center();
                                                                let g_stroke = Stroke::new(
                                                                    1.8_f32,
                                                                    Color32::from_rgb(0x00, 0xA8, 0x00),
                                                                );
                                                                painter.line_segment(
                                                                    [
                                                                        pos2(c.x - 4.0, c.y),
                                                                        pos2(c.x - 1.0, c.y + 3.5),
                                                                    ],
                                                                    g_stroke,
                                                                );
                                                                painter.line_segment(
                                                                    [
                                                                        pos2(c.x - 1.0, c.y + 3.5),
                                                                        pos2(c.x + 4.5, c.y - 4.0),
                                                                    ],
                                                                    g_stroke,
                                                                );
                                                                painter.text(
                                                                    pos2(
                                                                        label_rect.left() + 3.0,
                                                                        label_rect.center().y,
                                                                    ),
                                                                    Align2::LEFT_CENTER,
                                                                    knitting_structure_name_tr(ks.id),
                                                                    regular_font(10.5),
                                                                    Color32::WHITE,
                                                                );
                                                            } else {
                                                                painter.rect_filled(
                                                                    row_rect,
                                                                    CornerRadius::ZERO,
                                                                    Color32::BLACK,
                                                                );
                                                                let cx = row_rect.left() + 8.0;
                                                                let cy = row_rect.center().y;
                                                                let r_stroke = Stroke::new(
                                                                    1.7_f32,
                                                                    Color32::from_rgb(0xFF, 0x18, 0x18),
                                                                );
                                                                painter.line_segment(
                                                                    [
                                                                        pos2(cx - 4.0, cy - 4.0),
                                                                        pos2(cx + 4.0, cy + 4.0),
                                                                    ],
                                                                    r_stroke,
                                                                );
                                                                painter.line_segment(
                                                                    [
                                                                        pos2(cx - 4.0, cy + 4.0),
                                                                        pos2(cx + 4.0, cy - 4.0),
                                                                    ],
                                                                    r_stroke,
                                                                );
                                                            }
                                                        } else {
                                                            let is_sel =
                                                                self.selected_struct == idx;
                                                            let bg = if is_sel {
                                                                colors::WIN_BLUE
                                                            } else if resp.hovered() {
                                                                colors::WIN_BLUE_HOVER
                                                            } else {
                                                                colors::INPUT_BG
                                                            };
                                                            let fg = if is_sel {
                                                                Color32::WHITE
                                                            } else {
                                                                colors::TEXT_BLACK
                                                            };
                                                            painter.rect_filled(
                                                                row_rect,
                                                                CornerRadius::ZERO,
                                                                bg,
                                                            );
                                                            painter.text(
                                                                pos2(
                                                                    row_rect.left() + 4.0,
                                                                    row_rect.center().y,
                                                                ),
                                                                Align2::LEFT_CENTER,
                                                                knitting_structure_name_tr(ks.id),
                                                                regular_font(10.5),
                                                                fg,
                                                            );
                                                            if resp.clicked()
                                                                && self.selected_struct != idx
                                                            {
                                                                self.selected_struct = idx;
                                                                ctx.request_repaint();
                                                            }
                                                        }
                                                    }
                                                });

                                            ui.add_space(5.0);
                                            win32_checkbox(
                                                ui,
                                                &mut for_all_flag,
                                                tr_en(
                                                    "Tüm örgü türleri için geçerlidir",
                                                    "Valid for all knitting structures",
                                                ),
                                            );
                                        });

                                        ui.add_space(14.0);

                                        // Right column: Modül combo (StartVneck) + 128x128 preview + Ofset
                                        ui.vertical(|ui| {
                                            ui.set_min_width(230.0);
                                            ui.label(tr_en("Modül:", "Module:"));

                                            let selected_label =
                                                self.resolve_display_name(catalog, &cur_guid);
                                            let eff_struct = self.selected_struct as i32;
                                            let norm_cur = normalize_guid(&cur_guid);
                                            let cat_choices = if let Some((
                                                s_id,
                                                ref g_key,
                                                ch_len,
                                                ref list,
                                            )) = self.cached_cat_choices
                                            {
                                                if s_id == eff_struct
                                                    && *g_key == norm_cur
                                                    && ch_len == choices.len()
                                                {
                                                    list.clone()
                                                } else {
                                                    let built = collect_category_module_choices(
                                                        catalog,
                                                        ModuleCategory::StartVneck,
                                                        eff_struct,
                                                        &choices,
                                                        &cur_guid,
                                                        &self.resolved_cache,
                                                    );
                                                    self.cached_cat_choices = Some((
                                                        eff_struct,
                                                        norm_cur,
                                                        choices.len(),
                                                        built.clone(),
                                                    ));
                                                    built
                                                }
                                            } else {
                                                let built = collect_category_module_choices(
                                                    catalog,
                                                    ModuleCategory::StartVneck,
                                                    eff_struct,
                                                    &choices,
                                                    &cur_guid,
                                                    &self.resolved_cache,
                                                );
                                                self.cached_cat_choices = Some((
                                                    eff_struct,
                                                    norm_cur,
                                                    choices.len(),
                                                    built.clone(),
                                                ));
                                                built
                                            };

                                            let combo_resp = win32_combo_scope(ui, |ui| {
                                                egui::ComboBox::from_id_salt(format!(
                                                    "neck_mod_combo_{eff_struct}"
                                                ))
                                                .width(214.0)
                                                .truncate()
                                                .selected_text(&selected_label)
                                                .show_ui(ui, |ui| {
                                                    if ui
                                                        .selectable_label(
                                                            cur_guid.is_empty()
                                                                || cur_guid
                                                                    .eq_ignore_ascii_case(ZERO_GUID),
                                                            tr_en("(Modül yok)", "(No module)"),
                                                        )
                                                        .clicked()
                                                    {
                                                        cur_guid = ZERO_GUID.to_string();
                                                        guid_changed = true;
                                                    }
                                                    for (guid, name) in &cat_choices {
                                                        let is_sel =
                                                            cur_guid.eq_ignore_ascii_case(guid);
                                                        if ui.selectable_label(is_sel, name).clicked()
                                                        {
                                                            cur_guid = guid.clone();
                                                            guid_changed = true;
                                                        }
                                                    }
                                                })
                                                .response
                                            });
                                            let wheel_step = combo_wheel_step(ui, &combo_resp);
                                            if wheel_step != 0 {
                                                let cur_pos = if cur_guid.is_empty()
                                                    || cur_guid.eq_ignore_ascii_case(ZERO_GUID)
                                                {
                                                    0
                                                } else {
                                                    cat_choices
                                                        .iter()
                                                        .position(|(g, _)| {
                                                            g.eq_ignore_ascii_case(&cur_guid)
                                                        })
                                                        .map(|i| i + 1)
                                                        .unwrap_or(0)
                                                };
                                                let next_pos = if wheel_step > 0 {
                                                    (cur_pos + 1).min(cat_choices.len())
                                                } else {
                                                    cur_pos.saturating_sub(1)
                                                };
                                                if next_pos != cur_pos {
                                                    cur_guid = if next_pos == 0 {
                                                        ZERO_GUID.to_string()
                                                    } else {
                                                        cat_choices[next_pos - 1].0.clone()
                                                    };
                                                    guid_changed = true;
                                                }
                                            }

                                            ui.add_space(8.0);

                                            // 128×128 bitmap preview
                                            let preview_size = 114.0;
                                            let tex = self.get_or_load_module_texture(
                                                ctx, catalog, &cur_guid,
                                            );
                                            let (prev_rect, _) = ui.allocate_exact_size(
                                                vec2(preview_size, preview_size),
                                                Sense::hover(),
                                            );
                                            let painter = ui.painter();
                                            painter.rect_filled(
                                                prev_rect,
                                                CornerRadius::ZERO,
                                                Color32::WHITE,
                                            );
                                            if let Some(handle) = tex {
                                                painter.image(
                                                    handle.id(),
                                                    prev_rect.shrink(1.0),
                                                    Rect::from_min_max(
                                                        pos2(0.0, 0.0),
                                                        pos2(1.0, 1.0),
                                                    ),
                                                    Color32::WHITE,
                                                );
                                            } else if !cur_guid.is_empty()
                                                && !cur_guid.eq_ignore_ascii_case(ZERO_GUID)
                                            {
                                                paint_schematic_module_preview(
                                                    painter,
                                                    prev_rect.shrink(1.0),
                                                    PreviewCategory::PointStartVneck,
                                                );
                                            }
                                            painter.rect_stroke(
                                                prev_rect,
                                                CornerRadius::ZERO,
                                                Stroke::new(1.0_f32, colors::BORDER_MID),
                                                StrokeKind::Inside,
                                            );

                                            // Ofset groupbox (`↔ 0` / `↕ 0`)
                                            ui.add_space(6.0);
                                            win32_group_box_on(ui, tr_en("Ofset", "Offset"), TAB_PANE_BG, |ui| {
                                                ui.horizontal(|ui| {
                                                    let (irx, _) = ui.allocate_exact_size(
                                                        vec2(14.0, 14.0),
                                                        Sense::hover(),
                                                    );
                                                    paint_icon(
                                                        ui.painter(),
                                                        irx,
                                                        IconKind::HorizontalArrow,
                                                        true,
                                                    );
                                                    win32_int_edit(
                                                        ui,
                                                        "neck_pt_off_x",
                                                        &mut off_xy.0,
                                                        42.0,
                                                        -999..=999,
                                                    );
                                                    ui.add_space(16.0);
                                                    let (iry, _) = ui.allocate_exact_size(
                                                        vec2(14.0, 14.0),
                                                        Sense::hover(),
                                                    );
                                                    paint_icon(
                                                        ui.painter(),
                                                        iry,
                                                        IconKind::VerticalArrow,
                                                        true,
                                                    );
                                                    win32_int_edit(
                                                        ui,
                                                        "neck_pt_off_y",
                                                        &mut off_xy.1,
                                                        42.0,
                                                        -999..=999,
                                                    );
                                                });
                                            });
                                        });
                                    });
                                });

                                self.working_point.for_all_structures =
                                    encode_for_all_structures(for_all_flag, self.selected_struct);
                                if !self.working_point.offsets.is_empty() || off_xy != (0, 0) {
                                    if self.working_point.offsets.is_empty() {
                                        self.working_point.offsets.push(PointOffset::default());
                                    }
                                    self.working_point.offsets[0].x = off_xy.0;
                                    self.working_point.offsets[0].y = off_xy.1;
                                }
                                let final_id = self.selected_struct as i32;
                                if guid_changed
                                    || (for_all_flag
                                        && !self
                                            .working_point
                                            .modules
                                            .iter()
                                            .any(|m| m.module_art_id == final_id))
                                {
                                    let m = get_or_insert_module(
                                        &mut self.working_point.modules,
                                        final_id,
                                        for_all_flag,
                                    );
                                    if guid_changed {
                                        m.id = cur_guid;
                                    }
                                }
                            });

                        if self.show_help {
                            ui.add_space(6.0);
                            Frame::NONE
                                .fill(Color32::from_rgb(0xFF, 0xFF, 0xE6))
                                .stroke(Stroke::new(1.0_f32, colors::BORDER_MID))
                                .inner_margin(Margin::symmetric(8, 5))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.label(
                                        egui::RichText::new(tr_en(
                                            "Yaka kesimi alt orta başlangıç noktası (Çizgi 1) için örgü türüne göre başlama modülü ve X/Y ofset değerlerini ayarlar.",
                                            "Configures the start module and X/Y offset per knitting structure for the neckline bottom center start point (Line 1).",
                                        ))
                                        .font(regular_font(10.5))
                                        .color(colors::TEXT_BLACK),
                                    );
                                });
                        }

                        ui.add_space(8.0);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            if win32_button(ui, tr_en("Yardım", "Help"), vec2(74.0, 23.0), true).clicked() {
                                self.show_help = !self.show_help;
                            }
                            if win32_button(ui, tr_en("İptal", "Cancel"), vec2(74.0, 23.0), true).clicked() {
                                close = true;
                            }
                            let ok_btn = egui::Button::new(tr_en("Tamam", "OK"))
                                .fill(Color32::from_rgb(0xE1, 0xE1, 0xE1))
                                .stroke(Stroke::new(1.5_f32, colors::WIN_BLUE))
                                .corner_radius(CornerRadius::ZERO);
                            if ui.add_sized(vec2(74.0, 23.0), ok_btn).clicked() {
                                commit = true;
                                close = true;
                            }
                        });
                    });
            });

        if commit {
            self.working_point.index = 0;
            self.working_point.punkt_art_tag_id = 3; // Stoll `Yaka kesimi alt orta`
            let has_line0 = doc
                .elements
                .get(elem_idx)
                .and_then(|el| el.lines(self.side).first())
                .is_some();
            if !has_line0 {
                state.set_status(
                    tr_en(
                        "Yaka kesiminde henüz başlangıç çizgisi yok.",
                        "Neckline has no start line yet.",
                    ),
                    true,
                );
            } else if self.working_point != self.orig_point {
                if self.working_point.offsets.is_empty() {
                    self.working_point.offsets.push(PointOffset::default());
                }
                undo.push(tr_en("Yaka kesim özellikleri", "Neckline properties"), doc);
                if self.working_point.punkt_tag_id <= 0 {
                    self.working_point.punkt_tag_id = doc.next_point_tag_id();
                }
                let mut mirrored = false;
                if let Some(el) = doc.elements.get_mut(elem_idx) {
                    mirrored = el.mirrored;
                    if let Some(line0) = el.lines_mut(self.side).first_mut() {
                        if let Some(pos) = line0.points.iter().position(|p| p.index == 0) {
                            line0.points[pos] = self.working_point.clone();
                        } else {
                            let new_idx = line0.points.len();
                            line0.points.push(self.working_point.clone());
                            line0.ensure_child_slot(KanteChildSlot::Point(new_idx));
                        }
                        doc.dirty = true;
                    }
                }
                if mirrored {
                    sync_mirrored_right_lines(doc, elem_idx);
                }
                state.set_status(
                    tr_en(
                        "Yaka kesim özellikleri güncellendi.",
                        "Neckline properties updated.",
                    ),
                    false,
                );
            }
        }

        if close {
            *open = false;
            self.initialized_elem = None;
            self.show_help = false;
        }
    }
}

/// Clean metallic oval + `V` neckline graphic badge matching original Stoll `Yaka kesim özellikleri`.
fn paint_vneck_graphic_badge(painter: &egui::Painter, rect: Rect) {
    let c = rect.center();
    let rx = rect.width() * 0.46;
    let ry = rect.height() * 0.44;
    // Soft gray backdrop rectangle
    painter.rect_filled(rect, CornerRadius::ZERO, Color32::from_rgb(0xD4, 0xD4, 0xD4));
    // Layered elliptical shading to suggest Stoll's 3D silver oval
    let steps = 28usize;
    for (scale_f, col) in [
        (1.0_f32, Color32::from_rgb(0x88, 0x88, 0x88)),
        (0.92_f32, Color32::from_rgb(0xBC, 0xBC, 0xBC)),
        (0.76_f32, Color32::from_rgb(0xE8, 0xE8, 0xE8)),
        (0.55_f32, Color32::from_rgb(0xFA, 0xFA, 0xFA)),
    ] {
        let mut pts = Vec::with_capacity(steps);
        for i in 0..steps {
            let ang = (i as f32 / steps as f32) * std::f32::consts::TAU;
            pts.push(pos2(
                c.x + ang.cos() * rx * scale_f,
                c.y + ang.sin() * ry * scale_f,
            ));
        }
        painter.add(egui::Shape::convex_polygon(pts, col, Stroke::NONE));
    }
    // Crisp dark gray `V` neckline notch with horizontal shoulder arms
    let v_stroke = Stroke::new(2.4_f32, Color32::from_rgb(0x52, 0x52, 0x52));
    let y_top = c.y - ry * 0.42;
    let y_bot = c.y + ry * 0.56;
    let arm_out = rx * 0.70;
    let arm_in = rx * 0.34;
    let pts = vec![
        pos2(c.x - arm_out, y_top),
        pos2(c.x - arm_in, y_top),
        pos2(c.x, y_bot),
        pos2(c.x + arm_in, y_top),
        pos2(c.x + arm_out, y_top),
    ];
    painter.add(egui::Shape::line(pts, v_stroke));
}

/// Dedicated `Referans çizgisi seçimi` modal dialog (`DIALOG 4274`, `DLG-12`):
/// "Özellikler hangi çizgiden alınsın?" — copies module/style attributes from another line in the active element.
#[derive(Debug, Clone, Default)]
pub struct RefLineSelectDialogState {
    selected_source_idx: usize,
    initialized: bool,
}

impl RefLineSelectDialogState {
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        open: &mut bool,
        doc: &mut FormDocument,
        undo: &mut UndoStack,
        state: &mut UiState,
    ) {
        if !*open {
            self.initialized = false;
            return;
        }
        let elem_idx = state.selected_elem;
        let side = state.table_mode.side();
        let Some(el) = doc.elements.get(elem_idx) else {
            *open = false;
            self.initialized = false;
            return;
        };
        let line_count = el.lines(side).len();
        if line_count == 0 {
            *open = false;
            self.initialized = false;
            return;
        }
        if !self.initialized {
            self.initialized = true;
            self.selected_source_idx = state.primary_row().unwrap_or(0).min(line_count - 1);
        } else if self.selected_source_idx >= line_count {
            self.selected_source_idx = line_count - 1;
        }

        let mut close =
            !ctx.wants_keyboard_input() && ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let mut commit = false;

        show_modal_backdrop(ctx, "ref_line_select_backdrop", false);
        let def_pos = centered_modal_pos(ctx, vec2(360.0, 290.0));

        let ref_dlg_title = tr_en("Referans çizgisi seçimi", "Select reference line");
        egui::Window::new(ref_dlg_title)
            .id(egui::Id::new("ref_line_select_modal"))
            .title_bar(false)
            .collapsible(false)
            .movable(true)
            .resizable(false)
            .default_pos(def_pos)
            .frame(
                Frame::NONE
                    .fill(colors::CHROME_BG)
                    .stroke(Stroke::new(1.5_f32, colors::BORDER_DARK))
                    .shadow(modal_shadow())
                    .inner_margin(Margin::ZERO),
            )
            .show(ctx, |ui| {
                ui.set_min_width(340.0);
                if paint_win32_dialog_titlebar(ui, ref_dlg_title, "ref_line_close_x") {
                    close = true;
                }
                Frame::NONE
                    .fill(colors::CHROME_BG)
                    .inner_margin(Margin::same(10))
                    .show(ui, |ui| {
                        ui.label(tr_en(
                            "Özellikler hangi çizgiden alınsın?",
                            "Copy properties from which line?",
                        ));
                        ui.add_space(6.0);

                        Frame::NONE
                            .fill(colors::INPUT_BG)
                            .stroke(Stroke::new(1.0_f32, colors::BORDER_DARK))
                            .inner_margin(Margin::same(2))
                            .show(ui, |ui| {
                                egui::ScrollArea::vertical()
                                    .id_salt("ref_line_list_scroll")
                                    .max_height(180.0)
                                    .auto_shrink([false, false])
                                    .show(ui, |ui| {
                                        for (i, line) in el.lines(side).iter().enumerate() {
                                            let is_sel = self.selected_source_idx == i;
                                            let fn_lbl = line_function_label(line.function);
                                            let row_txt = if is_en() {
                                                format!(
                                                    "No. {:>2}  |  H: {:>4}, W: {:>4}  |  {:<12}  {}",
                                                    i + 1,
                                                    line.rows,
                                                    line.stitches,
                                                    if fn_lbl.is_empty() { "-" } else { fn_lbl },
                                                    line.comment,
                                                )
                                            } else {
                                                format!(
                                                    "No. {:>2}  |  Boy: {:>4}, En: {:>4}  |  {:<12}  {}",
                                                    i + 1,
                                                    line.rows,
                                                    line.stitches,
                                                    if fn_lbl.is_empty() { "-" } else { fn_lbl },
                                                    line.comment,
                                                )
                                            };
                                            let resp = ui.selectable_label(is_sel, row_txt);
                                            if resp.clicked() {
                                                self.selected_source_idx = i;
                                            }
                                            if resp.double_clicked() {
                                                self.selected_source_idx = i;
                                                commit = true;
                                                close = true;
                                            }
                                        }
                                    });
                            });

                        ui.add_space(8.0);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if win32_button(ui, tr_en("İptal et", "Cancel"), vec2(74.0, 23.0), true).clicked() {
                                close = true;
                            }
                            let ok_btn = egui::Button::new(tr_en("Tamam", "OK"))
                                .fill(Color32::from_rgb(0xE1, 0xE1, 0xE1))
                                .stroke(Stroke::new(1.5_f32, colors::WIN_BLUE))
                                .corner_radius(CornerRadius::ZERO);
                            if ui.add_sized(vec2(74.0, 23.0), ok_btn).clicked() {
                                commit = true;
                                close = true;
                            }
                        });
                    });
            });

        if commit {
            let source_opt = doc
                .elements
                .get(elem_idx)
                .and_then(|e| e.lines(side).get(self.selected_source_idx))
                .cloned();
            if let Some(src_line) = source_opt {
                let target_rows = if state.selected_rows.is_empty() {
                    state.primary_row().into_iter().collect::<Vec<_>>()
                } else {
                    state.selected_rows.clone()
                };
                let effective_targets: Vec<usize> = doc
                    .elements
                    .get(elem_idx)
                    .map(|el| {
                        let closing_idx = stoll_kalip_editoru::math::closing_line_index(el, side);
                        let max_len = el.lines(side).len();
                        target_rows
                            .into_iter()
                            .filter(|&r| {
                                r != self.selected_source_idx
                                    && r < max_len
                                    && !el.is_base_line_row(side, r)
                                    && closing_idx != Some(r)
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                if !effective_targets.is_empty() {
                    undo.push(
                        tr_en(
                            "Referans çizgi özelliklerini al",
                            "Copy reference line properties",
                        ),
                        doc,
                    );
                    if let Some(el) = doc.elements.get_mut(elem_idx) {
                        let lines = el.lines_mut(side);
                        for &r in &effective_targets {
                            if let Some(dst) = lines.get_mut(r) {
                                apply_standard_preset_to_line(dst, &src_line);
                                if state.preset_name_as_comment && !src_line.comment.is_empty() {
                                    dst.comment = src_line.comment.clone();
                                }
                            }
                        }
                        doc.dirty = true;
                    }
                    if !src_line.points.is_empty() {
                        for r in &effective_targets {
                            refresh_line_point_tag_ids(doc, elem_idx, side, *r);
                        }
                    }
                    if side == LineSide::Left
                        && doc.elements.get(elem_idx).is_some_and(|e| e.mirrored)
                    {
                        sync_mirrored_right_lines(doc, elem_idx);
                    }
                    state.set_status(
                        if is_en() {
                            format!(
                                "Properties from line {} applied to selected rows.",
                                self.selected_source_idx + 1
                            )
                        } else {
                            format!(
                                "Çizgi {} özellikleri seçili satırlara aktarıldı.",
                                self.selected_source_idx + 1
                            )
                        },
                        false,
                    );
                }
            }
        }

        if close {
            *open = false;
            self.initialized = false;
        }
    }
}

/// Attach `Çizgi editörü` (or main `Kalıp Editörü`) as the Win32 owner (`GWLP_HWNDPARENT`)
/// of the `LinePropsDialog` OS window so it ALWAYS stays above `Çizgi editörü`.
#[cfg(windows)]
fn attach_line_props_window_owner(props_title: &str, always_on_top: bool) -> bool {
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

    struct Found<'a> {
        props_title: &'a str,
        props_hwnd: Hwnd,
        curve_hwnd: Hwnd,
        main_hwnd: Hwnd,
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
            let found = &mut *(lparam as *mut Found<'_>);
            if title == found.props_title {
                found.props_hwnd = hwnd;
            } else if title.starts_with("Çizgi editörü") || title.starts_with("Line editor") {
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
        props_title,
        props_hwnd: 0,
        curve_hwnd: 0,
        main_hwnd: 0,
    };
    unsafe {
        let tid = GetCurrentThreadId();
        EnumThreadWindows(tid, enum_proc, (&mut found as *mut Found<'_>) as isize);
        let owner = if found.curve_hwnd != 0 {
            found.curve_hwnd
        } else {
            found.main_hwnd
        };
        if found.props_hwnd != 0 && owner != 0 && found.props_hwnd != owner {
            SetWindowLongPtrW(found.props_hwnd, GWLP_HWNDPARENT, owner);
            let insert_after = if always_on_top { HWND_TOPMOST } else { HWND_TOP };
            SetWindowPos(
                found.props_hwnd,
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
fn attach_line_props_window_owner(_props_title: &str, _always_on_top: bool) -> bool {
    true
}

/// Detach Win32 owner and explicitly activate `Çizgi editörü` (or `Kalıp Editörü`) right
/// before `LinePropsDialog` is destroyed so Windows never drops our app behind Explorer.
#[cfg(windows)]
fn handoff_focus_from_line_props(props_title: &str) {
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

    struct Found<'a> {
        props_title: &'a str,
        props_hwnd: Hwnd,
        curve_hwnd: Hwnd,
        main_hwnd: Hwnd,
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
            let found = &mut *(lparam as *mut Found<'_>);
            if title == found.props_title {
                found.props_hwnd = hwnd;
            } else if title.starts_with("Çizgi editörü") || title.starts_with("Line editor") {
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
        props_title,
        props_hwnd: 0,
        curve_hwnd: 0,
        main_hwnd: 0,
    };
    unsafe {
        let tid = GetCurrentThreadId();
        EnumThreadWindows(tid, enum_proc, (&mut found as *mut Found<'_>) as isize);
        if found.props_hwnd != 0 {
            SetWindowLongPtrW(found.props_hwnd, GWLP_HWNDPARENT, 0);
        }
        let target = if found.curve_hwnd != 0 {
            found.curve_hwnd
        } else {
            found.main_hwnd
        };
        if target != 0 {
            BringWindowToTop(target);
            SetForegroundWindow(target);
        }
    }
}

#[cfg(not(windows))]
fn handoff_focus_from_line_props(_props_title: &str) {}

/// Çoklu remayözlemeyi (`rows == 0`) bozmadan, yalnızca kademeli remayözlemede (`rows > 0`)
/// seçilen `1 / 2 / 3` adımına göre basamak üretir.
fn kademeli_remayozleme_hesapla(
    target: &mut LineSegment,
    header: &stoll_kalip_editoru::model::FormHeader,
    secilen_adim: i32,
) {
    // Çoklu remayözlemede Boy yoktur (rows == 0). Ona asla dokunma!
    if target.function != LineFunction::BindOff || target.rows <= 0 || target.stitches == 0 {
        return;
    }

    let adim_y = secilen_adim.clamp(1, 3);
    let bo = target.binding_off.get_or_insert_with(Default::default);
    bo.raw.set_raw("KademeSira", adim_y.to_string());

    let adim_sayisi = (target.rows / adim_y).max(1);
    let adim_en = (target.stitches.abs() / adim_sayisi).max(1) * target.stitches.signum();

    let (steps, _) = stoll_kalip_editoru::math::curves::generate_curve_steps_with_row_multiple(
        &stoll_kalip_editoru::math::curves::CurveGenParams {
            curve_form: stoll_kalip_editoru::model::CurveForm::Line,
            total_dx: target.stitches,
            total_dy: target.rows,
            step_x: adim_en,
            step_y: adim_y,
            parity_mode: if adim_y == 2 {
                stoll_kalip_editoru::math::curves::CourseParityMode::EvenCourses
            } else {
                stoll_kalip_editoru::math::curves::CourseParityMode::Any
            },
            step_drive: stoll_kalip_editoru::math::curves::CurveStepDrive::ByHeight,
            ..Default::default()
        },
        adim_y,
    );

    stoll_kalip_editoru::math::curves::apply_curve_to_line(
        target,
        header,
        stoll_kalip_editoru::model::CurveForm::Line,
        steps,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use stoll_kalip_editoru::model::{
        BindingOffProps, FadeOutProps, NarrowingProps, WideningProps,
    };

    fn make_props_test_doc(cut_type: ShapeCutType) -> FormDocument {
        let mut doc = FormDocument::new_default_template();
        doc.header.cut_type = cut_type.to_id();
        doc.elements[0].left_lines = vec![
            LineSegment {
                index: 1,
                tag_id: 1,
                stitches: -80,
                rows: 0,
                function: LineFunction::BaseLine,
                ..Default::default()
            },
            LineSegment {
                index: 2,
                tag_id: 2,
                stitches: -10,
                rows: 30,
                function: LineFunction::Narrowing,
                ..Default::default()
            },
            LineSegment {
                index: 3,
                tag_id: 3,
                stitches: 10,
                rows: 30,
                function: LineFunction::Widening,
                ..Default::default()
            },
            LineSegment {
                index: 4,
                tag_id: 4,
                stitches: 80,
                rows: 0,
                default_widening: 1,
                function: LineFunction::None,
                ..Default::default()
            },
        ];
        doc
    }

    #[test]
    fn stoll_tab_gating_matches_line_function_and_temp_bindoff_unlock() {
        let mut dlg = LinePropsDialogState::default();

        // 1. None / FadeOut / BaseLine: only 0, 4, 5, 6 (+ 7 if K&W) enabled; 1, 2, 3 disabled
        dlg.working.function = LineFunction::None;
        for t in [0, 4, 5, 6] {
            assert_eq!(dlg.tab_visual_state(t, false, false), (true, false));
        }
        for t in [1, 2, 3] {
            assert_eq!(dlg.tab_visual_state(t, false, false), (false, false));
        }
        assert_eq!(dlg.tab_visual_state(7, false, false), (false, false));
        assert_eq!(dlg.tab_visual_state(7, true, false), (true, false));

        // 2. Narrowing: ONLY Tab 1 enabled (+✓), Tabs 2 & 3 disabled, clicking disabled tabs does NOT mutate function
        dlg.working.function = LineFunction::Narrowing;
        dlg.active_tab = 1;
        assert_eq!(dlg.tab_visual_state(1, true, false), (true, true));
        assert_eq!(dlg.tab_visual_state(2, true, false), (false, false));
        assert_eq!(dlg.tab_visual_state(3, true, false), (false, false));
        dlg.switch_to_tab(2, true, false);
        assert_eq!(dlg.active_tab, 1);
        assert_eq!(dlg.working.function, LineFunction::Narrowing);

        // 3. `Remayözleme >>` temporarily unlocks Tab 3 without mutating function, and re-locks on leaving Tab 3
        dlg.temp_bindoff_tab_unlocked = true;
        dlg.switch_to_tab(3, true, false);
        assert_eq!(dlg.active_tab, 3);
        assert_eq!(dlg.tab_visual_state(3, true, false), (true, false));
        assert_eq!(dlg.working.function, LineFunction::Narrowing);
        dlg.switch_to_tab(1, true, false);
        assert_eq!(dlg.active_tab, 1);
        assert!(!dlg.temp_bindoff_tab_unlocked);
        assert_eq!(dlg.tab_visual_state(3, true, false), (false, false));

        // 4. Widening & BindOff mutually exclusive
        dlg.working.function = LineFunction::Widening;
        assert_eq!(dlg.tab_visual_state(1, true, false), (false, false));
        assert_eq!(dlg.tab_visual_state(2, true, false), (true, true));
        assert_eq!(dlg.tab_visual_state(3, true, false), (false, false));

        dlg.working.function = LineFunction::BindOff;
        assert_eq!(dlg.tab_visual_state(1, true, false), (false, false));
        assert_eq!(dlg.tab_visual_state(2, true, false), (false, false));
        assert_eq!(dlg.tab_visual_state(3, true, false), (true, true));

        // 5. BaseLine: Tabs 1..=3 disabled even if function were set
        assert_eq!(dlg.tab_visual_state(3, true, true), (false, false));
    }

    #[test]
    fn row_switch_and_viewing_tabs_do_not_silently_mutate_working_line() {
        let ctx = egui::Context::default();
        crate::ui::theme::configure_fonts(&ctx);
        crate::ui::theme::apply_win32_theme(&ctx);
        let catalog = StollCatalog::default();

        let mut doc = make_props_test_doc(ShapeCutType::KwBodyFront);
        doc.elements[0].left_lines[1] = LineSegment {
            index: 2,
            tag_id: 2,
            stitches: -10,
            rows: 30,
            function: LineFunction::NarrowingMulti,
            narrowing: Some(NarrowingProps {
                for_all_structures: 0,
                modules: Vec::new(),
                ..Default::default()
            }),
            widening: Some(WideningProps {
                for_all_structures: 0,
                modules: Vec::new(),
                ..Default::default()
            }),
            binding_off: Some(BindingOffProps {
                for_all_structures: 0,
                modules: Vec::new(),
                ..Default::default()
            }),
            fade_out: Some(FadeOutProps {
                for_all_structures: 0,
                modules: Vec::new(),
                ..Default::default()
            }),
            points: vec![PointEntry {
                index: 0,
                for_all_structures: 0,
                modules: Vec::new(),
                ..Default::default()
            }],
            ..Default::default()
        };

        let mut undo = UndoStack::default();
        let mut state = UiState::default();
        let mut dlg = LinePropsDialogState::default();
        let raw_input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1280.0, 860.0))),
            ..Default::default()
        };

        // Open on NarrowingMulti row, visit Tabs 1, 4, 5, 6, 0 without editing
        state.line_props_req = Some(LinePropsRequest {
            elem_idx: 0,
            side: LineSide::Left,
            line_idx: 1,
            initial_tab: 1,
        });
        for tab in [1usize, 4, 5, 6, 0] {
            if tab != 1 {
                dlg.switch_to_tab(tab, true, false);
            }
            let _ = ctx.run(raw_input.clone(), |ctx| {
                dlg.show(ctx, &mut doc, &mut undo, &mut state, &catalog);
            });
            assert_eq!(
                dlg.working, dlg.original,
                "merely viewing tab {tab} must not silently mutate working line"
            );
        }
        dlg.temp_bindoff_tab_unlocked = true;
        dlg.switch_to_tab(3, true, false);
        let _ = ctx.run(raw_input.clone(), |ctx| {
            dlg.show(ctx, &mut doc, &mut undo, &mut state, &catalog);
        });
        assert_eq!(
            dlg.working, dlg.original,
            "merely viewing tab 3 (Remayözleme) must not silently mutate working line"
        );

        // Switch live to Widening row (idx 2) from Tab 1 -> must NOT leave Tab 1 active
        dlg.switch_to_tab(1, true, false);
        state.line_props_req = Some(LinePropsRequest {
            elem_idx: 0,
            side: LineSide::Left,
            line_idx: 2,
            initial_tab: 2,
        });
        let _ = ctx.run(raw_input, |ctx| {
            dlg.show(ctx, &mut doc, &mut undo, &mut state, &catalog);
        });
        assert_eq!(dlg.active_tab, 2);
        assert_eq!(dlg.working, dlg.original);
    }

    #[test]
    fn ole_local_module_drop_is_buffered_until_apply() {
        let doc = make_props_test_doc(ShapeCutType::KwBodyFront);
        let mut dlg = LinePropsDialogState::default();
        dlg.queue_pending_local_module("{11111111-2222-3333-4444-555555555555}".into(), "LocalA".into());
        assert!(doc.header.external_local_modules.is_empty());

        // Simulating Cancel clears pending buffer without touching doc
        dlg.pending_local_modules.clear();
        assert!(doc.header.external_local_modules.is_empty());
    }
}
