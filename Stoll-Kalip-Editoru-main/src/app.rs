use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use egui::{vec2, Color32, CornerRadius, Frame, Margin, Key, Modifiers, Stroke};

use stoll_kalip_editoru::catalog::{
    export_settings_bundle_with_template_path, import_settings_bundle,
    monitor_work_area_for_rect, relocate_rect_into_work_area,
    StollCatalog, UserSettings, WindowPlacementPx,
};
use stoll_kalip_editoru::i18n::{is_en, tr_en};
use stoll_kalip_editoru::io::{import_dxf_file, load_file, prepare_and_save_doc};
use stoll_kalip_editoru::math::{
    add_element, append_line, apply_directives_to_lines, apply_standard_preset_to_line,
    auto_sync_closing_lines,
    convert_input_format, copy_line, copy_markers, delete_element, delete_line, duplicate_element,
    element_auto_detects_shaping, element_has_base_line,
    ensure_closing_line_for_side, evaluate_document_geometry, import_external_table_lines,
    insert_cloned_element, insert_line_before, paste_insert_line, paste_insert_markers, paste_line,
    paste_replace_markers, recalc_document_for_density_change,
    recalc_line_from_stitches_and_rows_for_side, refresh_line_point_tag_ids, renumber_points,
    swap_left_right, swap_left_right_all, sync_all_mirrored_elements, sync_mirrored_right_lines,
    DocumentGeometry,
};
use stoll_kalip_editoru::model::{
    ElementType, ExternalLocalModule, FormDocument, FormHeader, InputFormat, KanteChildSlot,
    LineFunction, LineSegment, LineSide, PointEntry, PointOffset, ShapeCutType, ShapeElement,
    UndoStack,
};
use stoll_kalip_editoru::m1_integration::{
    discover_m1_installations_fast, install_our_editor_to_m1, is_running_inside_m1_bin,
    M1EditorStatus, M1Installation,
};
use stoll_kalip_editoru::updater::{
    compute_daily_telemetry_token, format_release_notes_summary, open_url_in_browser,
    send_daily_telemetry_ping, spawn_self_update, spawn_update_check, ReleaseInfo,
    SelfUpdateState, UpdateStatus, CURRENT_VERSION, GITHUB_REPO_URL,
};

/// Sol panelden Sol/Sağ çizgiler tablosuna sürüklenen elemanın indeksi.
/// left_panel.rs içinde: ui.dnd_drag_source(id, crate::app::ElementDragPayload(idx), |ui| {...})
#[derive(Clone, Copy, Debug)]
pub struct ElementDragPayload(pub usize);

use crate::ui::icons::load_app_icon_64;

use crate::ui::cad_canvas::CadCanvasState;
use crate::ui::compare_view::{show_compare_view, CompareState, CompareViewAction};
use crate::ui::curve_editor_dialog::CurveEditorDialogState;
use crate::ui::format_convert_dialog::FormatConvertDialogState;
use crate::ui::graphics_window::GraphicsWindowState;
use crate::ui::grid_table::{flush_active_grid_edit, show_grid_area};
use crate::ui::left_panel::show_elements_strip;
use crate::ui::line_props_dialog::{
    LinePropsDialogState, NecklinePropsDialogState, RefLineSelectDialogState,
};
use crate::ui::menu_toolbar::{show_menu_bar, show_toolbar};
use crate::ui::point_multiply_dialog::PointMultiplyDialogState;
use crate::ui::theme::{
    apply_win32_theme, bold_font, card_bg, chrome_bg, colors, configure_fonts, regular_font,
    ui_radius, win32_button, win32_checkbox,
};
use crate::ui::top_panel::{
    show_blocking_warning_modal, show_settings_popover, show_summary_strip,
};
use crate::ui::{
    show_modal_backdrop, show_studio_modal_window, AppAction, CurveEditorRequest,
    FormatConvertRequest, LinePropsRequest, OpenDocSummary, PendingDirtyAction,
    PointMultiplyRequest, SignMode, TableMode, UiState,
};

/// Automated OpenGL screenshot capture sequence gated by `KALIPEDITOR_CAPTURE_DIR` env var.
/// Zero overhead when unset.
struct CaptureSequence {
    out_dir: PathBuf,
    step: usize,
    wait_frames: u8,
    requested: bool,
    temp_elem2_added: bool,
}

impl CaptureSequence {
    fn from_env() -> Option<Self> {
        let dir = std::env::var_os("KALIPEDITOR_CAPTURE_DIR")?;
        let out_dir = PathBuf::from(dir);
        let _ = std::fs::create_dir_all(&out_dir);
        Some(Self {
            out_dir,
            step: 0,
            wait_frames: 4,
            requested: false,
            temp_elem2_added: false,
        })
    }
}

static NEXT_DOC_SLOT_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn alloc_doc_slot_id() -> u64 {
    NEXT_DOC_SLOT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// Isolated per-document state slot so multiple open patterns NEVER leak
/// edits, undo history, or selections into each other.
struct OpenDocSlot {
    slot_id: u64,
    doc: FormDocument,
    undo: UndoStack,
    selected_elem: usize,
    all_elements_selected: bool,
    selected_rows: Vec<usize>,
    focused_cell: Option<(usize, usize)>,
    table_mode: TableMode,
    active_table_side: LineSide,
    right_panel_collapsed: bool,
    directive_narrowing: i32,
    directive_widening: i32,
    directive_height: i32,
}

impl OpenDocSlot {
    fn placeholder() -> Self {
        Self {
            slot_id: alloc_doc_slot_id(),
            doc: FormDocument::new_default_template(),
            undo: UndoStack::new(200),
            selected_elem: 0,
            all_elements_selected: true,
            selected_rows: Vec::new(),
            focused_cell: None,
            table_mode: TableMode::LeftLines,
            active_table_side: LineSide::Left,
            right_panel_collapsed: true,
            directive_narrowing: 1,
            directive_widening: 1,
            directive_height: 1,
        }
    }

    fn from_doc(doc: FormDocument) -> Self {
        let mirrored = doc.elements.first().map(|e| e.mirrored).unwrap_or(true);
        let has_rows = doc
            .elements
            .first()
            .is_some_and(|e| !e.left_lines.is_empty());
        Self {
            slot_id: alloc_doc_slot_id(),
            doc,
            undo: UndoStack::new(200),
            selected_elem: 0,
            all_elements_selected: true,
            selected_rows: if has_rows { vec![0] } else { Vec::new() },
            focused_cell: if has_rows { Some((0, 2)) } else { None },
            table_mode: TableMode::LeftLines,
            active_table_side: LineSide::Left,
            right_panel_collapsed: mirrored,
            directive_narrowing: 1,
            directive_widening: 1,
            directive_height: 1,
        }
    }
}

fn doc_display_title(doc: &FormDocument) -> String {
    if let Some(ref p) = doc.file_path {
        if let Some(name) = p.file_name().and_then(|s| s.to_str()) {
            if !name.trim().is_empty() {
                return name.to_string();
            }
        }
    }
    if !doc.header.name.trim().is_empty() {
        doc.header.name.clone()
    } else {
        tr_en("Yeni", "New").to_string()
    }
}

/// Natural case-insensitive filename comparison (`ON-8` < `ON-10`, `ON-38` < `ON-46` < `ON-54`).
fn natural_name_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let mut ia = a.chars().peekable();
    let mut ib = b.chars().peekable();
    loop {
        match (ia.peek(), ib.peek()) {
            (None, None) => return std::cmp::Ordering::Equal,
            (None, Some(_)) => return std::cmp::Ordering::Less,
            (Some(_), None) => return std::cmp::Ordering::Greater,
            (Some(&ca), Some(&cb)) if ca.is_ascii_digit() && cb.is_ascii_digit() => {
                let mut na = String::new();
                while let Some(&c) = ia.peek() {
                    if c.is_ascii_digit() {
                        na.push(c);
                        ia.next();
                    } else {
                        break;
                    }
                }
                let mut nb = String::new();
                while let Some(&c) = ib.peek() {
                    if c.is_ascii_digit() {
                        nb.push(c);
                        ib.next();
                    } else {
                        break;
                    }
                }
                let va = na.trim_start_matches('0');
                let vb = nb.trim_start_matches('0');
                let ord = va
                    .len()
                    .cmp(&vb.len())
                    .then_with(|| va.cmp(vb))
                    .then_with(|| na.len().cmp(&nb.len()));
                if ord != std::cmp::Ordering::Equal {
                    return ord;
                }
            }
            (Some(_), Some(_)) => {
                let ca = ia.next().unwrap().to_lowercase().next().unwrap_or('\0');
                let cb = ib.next().unwrap().to_lowercase().next().unwrap_or('\0');
                let ord = ca.cmp(&cb);
                if ord != std::cmp::Ordering::Equal {
                    return ord;
                }
            }
        }
    }
}

/// Main eframe application state for `Stoll Kalıp Editörü` (.shp / .shv).
pub struct KalipEditorApp {
    pub doc: FormDocument,
    pub undo: UndoStack,
    open_docs: Vec<OpenDocSlot>,
    active_doc_idx: usize,
    pub catalog: StollCatalog,
    pub state: UiState,
    pub cad_canvas: CadCanvasState,
    pub compare: CompareState,
    pub graphics_win: GraphicsWindowState,
    pub line_props_dlg: LinePropsDialogState,
    pub neckline_props_dlg: NecklinePropsDialogState,
    pub ref_line_select_dlg: RefLineSelectDialogState,
    pub curve_editor_dlg: CurveEditorDialogState,
    pub point_multiply_dlg: PointMultiplyDialogState,
    pub format_convert_dlg: FormatConvertDialogState,
    pub update_status: Arc<Mutex<UpdateStatus>>,
    pub self_update_state: Arc<Mutex<SelfUpdateState>>,
    update_prompt_shown_for_tag: Option<String>,
    update_prompt_open: bool,
    update_unsaved_warn: bool,
    pending_update_after_m1_close: Option<ReleaseInfo>,
    telemetry_done_day: Arc<Mutex<Option<String>>>,
    m1_prompt_targets: Vec<M1Installation>,
    cached_geom: Option<(FormHeader, Vec<ShapeElement>, Arc<DocumentGeometry>)>,
    /// "Orijinal Kopyalar" penceresinde seçili kopyanın ön izleme belgesi (asıl belgeden bağımsız).
    orijinal_onizleme: Option<(PathBuf, FormDocument, Arc<DocumentGeometry>)>,
    /// Ön izleme, editörle aynı çizim kodunu (CadCanvasState) kullanır; kendi durumu vardır.
    orijinal_canvas: CadCanvasState,
    orijinal_state: UiState,
    capture: Option<CaptureSequence>,
    last_title: String,
    allow_close: bool,
    pending_startup_placement: Option<WindowPlacementPx>,
    startup_settle_frames: u8,
    last_normal_window_rect: Option<(i32, i32, i32, i32)>,
    window_save_deadline: Option<Instant>,
    pending_file_dialog_action: Option<AppAction>,
    pending_after_focus_flush: Option<AppAction>,
    last_ipc_poll: Instant,
    /// Açılış ekranının ilk çizildiği an.
    splash_start: Option<Instant>,
    splash_done: bool,
}

impl KalipEditorApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        initial_paths: Vec<PathBuf>,
        startup_placement: Option<WindowPlacementPx>,
    ) -> Self {
        configure_fonts(&cc.egui_ctx);
        let mut settings = UserSettings::load();
        stoll_kalip_editoru::doubling_addon::warm_m1_and_addon_cache_async(
            settings.custom_stoll_defaultform_path.clone(),
            settings.cached_m1_bin_dir.clone(),
        );
        stoll_kalip_editoru::i18n::set_language_preference(settings.language);
        crate::ui::theme::set_classic_theme(
            settings.ui_theme == stoll_kalip_editoru::catalog::UiTheme::StollClassic,
        );
        apply_win32_theme(&cc.egui_ctx);
        let _keep_theme_fn: fn(&egui::Context, egui::Id, &str, &mut bool, Option<egui::Vec2>, bool, bool, fn(&mut egui::Ui)) =
            crate::ui::theme::win32_window;
        let _ = (
            _keep_theme_fn,
            colors::CLOSING_ROW_TEXT,
            colors::ACCENT_AMBER_BG,
            colors::ACCENT_AMBER_TEXT,
        );

        let mut catalog = StollCatalog::load_with_cached_root(
            settings.custom_stoll_defaultform_path.as_deref(),
            settings.cached_stoll_data_root.as_deref(),
        );
        let mut settings_dirty = false;
        if settings.custom_stoll_defaultform_path.is_none()
            && catalog.stoll_data_root.is_some()
            && settings.cached_stoll_data_root != catalog.stoll_data_root
        {
            settings.cached_stoll_data_root = catalog.stoll_data_root.clone();
            settings_dirty = true;
        }
        if settings.custom_stoll_defaultform_path != catalog.custom_stoll_defaultform_path {
            catalog.custom_stoll_defaultform_path = settings.custom_stoll_defaultform_path.clone();
            catalog.reload_for_cut_type(ShapeCutType::Standard);
        }

        let mut state = UiState::default();
        state.recent_files = load_mru_files();
        state.show_dimensions = settings.show_dimensions;
        state.show_detail_columns = settings.show_detail_columns;
        state.sign_mode = if settings.sign_mode_knitting {
            SignMode::Knitting
        } else {
            SignMode::Cartesian
        };
        state.always_on_top = settings.always_on_top;
        state.preset_is_user = settings.default_template_is_user;
        state.selected_preset_idx = settings.default_template_index;
        state.user_settings = settings.clone();
        if settings.always_on_top {
            cc.egui_ctx
                .send_viewport_cmd(egui::ViewportCommand::WindowLevel(egui::WindowLevel::AlwaysOnTop));
        }

        let make_blank_doc = |s: &UserSettings| -> FormDocument {
            let mut d = FormDocument::new_default_template();
            d.header.density_x = s.density_x_per_100mm();
            d.header.density_y = s.density_y_per_100mm();
            d
        };

        let mut compare = CompareState::default();
        let initial_path = initial_paths.first().cloned();
        if initial_paths.len() >= 2 {
            let mut loaded_count = 0usize;
            for p in &initial_paths {
                if let Ok(true) = compare.add_path(p.clone()) {
                    loaded_count += 1;
                }
            }
            if loaded_count >= 1 {
                compare.active = true;
                state.set_status(
                    if is_en() {
                        format!("Compare mode: {loaded_count} shapes loaded.")
                    } else {
                        format!("Karşılaştırma modu: {loaded_count} kalıp yüklendi.")
                    },
                    false,
                );
            }
        }

        let doc = if let Some(path) = initial_path {
            match load_file(&path) {
                Ok(mut loaded) => {
                    apply_default_density_if_unset(&mut loaded, &settings);
                    push_mru_file(&mut state.recent_files, path.clone());
                    let cut_type = ShapeCutType::from_id(loaded.header.cut_type);
                    if cut_type != catalog.active_cut_type {
                        catalog.reload_for_cut_type(cut_type);
                    }
                    state.set_status(
                        format!("{}: {}", tr_en("Yüklendi", "Loaded"), path.display()),
                        false,
                    );
                    loaded
                }
                Err(e) => {
                    state.set_status(
                        format!("{}: {e}", tr_en("Dosya açılamadı", "Could not open file")),
                        true,
                    );
                    make_blank_doc(&settings)
                }
            }
        } else {
            make_blank_doc(&settings)
        };
        state.directive_narrowing = 1;
        state.directive_widening = 1;
        state.directive_height = 1;
        state.right_panel_collapsed = doc.elements.first().map(|e| e.mirrored).unwrap_or(true);

        let max_p = catalog.presets(state.preset_is_user).len();
        if max_p == 0 {
            state.preset_is_user = false;
            state.selected_preset_idx = state
                .selected_preset_idx
                .min(catalog.presets(false).len().saturating_sub(1));
        } else if state.selected_preset_idx >= max_p {
            state.selected_preset_idx = max_p - 1;
        }

        let update_status = Arc::new(Mutex::new(UpdateStatus::Idle));
        let ctx_upd = cc.egui_ctx.clone();
        spawn_update_check(Arc::clone(&update_status), move || {
            ctx_upd.request_repaint();
        });

        let telemetry_done_day = Arc::new(Mutex::new(None));
        let capture = CaptureSequence::from_env();
        let today_str = chrono::Local::now().format("%Y-%m-%d").to_string();
        if capture.is_none()
            && state.user_settings.telemetry_opt_out_version.as_deref() != Some(CURRENT_VERSION)
        {
            if state.user_settings.telemetry_client_id.is_none() {
                state.user_settings.telemetry_client_id = Some(uuid::Uuid::new_v4().to_string());
                let _ = state.user_settings.save();
            }
            if state.user_settings.last_telemetry_date.as_deref() != Some(today_str.as_str()) {
                if let Some(ref cid) = state.user_settings.telemetry_client_id {
                    let token = compute_daily_telemetry_token(cid, &today_str);
                    let slot = Arc::clone(&telemetry_done_day);
                    let day_clone = today_str.clone();
                    std::thread::spawn(move || {
                        if send_daily_telemetry_ping(&token, CURRENT_VERSION).is_ok() {
                            if let Ok(mut guard) = slot.lock() {
                                *guard = Some(day_clone);
                            }
                        }
                    });
                }
            }
        }

        let mut m1_prompt_targets = Vec::new();
        if capture.is_none()
            && !is_running_inside_m1_bin()
            && state.user_settings.m1_prompt_skip_version.as_deref() != Some(CURRENT_VERSION)
        {
            let discovered_m1: Vec<M1Installation> = discover_m1_installations_fast(
                state.user_settings.custom_stoll_defaultform_path.as_deref(),
                state.user_settings.cached_m1_bin_dir.as_deref(),
            );
            if let Some(first) = discovered_m1.first() {
                stoll_kalip_editoru::doubling_addon::set_cached_m1_bin_dir_hint(Some(
                    first.bin_dir.clone(),
                ));
                if state.user_settings.cached_m1_bin_dir.as_ref() != Some(&first.bin_dir) {
                    state.user_settings.cached_m1_bin_dir = Some(first.bin_dir.clone());
                    settings_dirty = true;
                }
            }
            let pending_list: Vec<M1Installation> = discovered_m1
                .into_iter()
                .filter(|i| i.status != M1EditorStatus::OurEditorCurrent)
                .collect();
            if !pending_list.is_empty() {
                m1_prompt_targets = pending_list;
                state.m1_prompt_open = true;
            }
        }
        if settings_dirty {
            let _ = state.user_settings.save();
        }

        let last_normal_window_rect = startup_placement
            .map(|p| (p.x, p.y, p.w, p.h))
            .or_else(|| {
                Some((
                    settings.window_x?,
                    settings.window_y?,
                    settings.window_w?,
                    settings.window_h?,
                ))
            });

        let mut open_docs = vec![OpenDocSlot::placeholder()];
        if compare.layers.len() >= 2 {
            for layer in compare.layers.iter().skip(1) {
                open_docs.push(OpenDocSlot::from_doc(layer.doc.clone()));
            }
        }

        Self {
            doc,
            undo: UndoStack::default(),
            open_docs,
            active_doc_idx: 0,
            catalog,
            state,
            cad_canvas: CadCanvasState::default(),
            compare,
            graphics_win: GraphicsWindowState::default(),
            line_props_dlg: LinePropsDialogState::default(),
            neckline_props_dlg: NecklinePropsDialogState::default(),
            ref_line_select_dlg: RefLineSelectDialogState::default(),
            curve_editor_dlg: CurveEditorDialogState::default(),
            point_multiply_dlg: PointMultiplyDialogState::default(),
            format_convert_dlg: FormatConvertDialogState::default(),
            update_status,
            self_update_state: Arc::new(Mutex::new(SelfUpdateState::Idle)),
            update_prompt_shown_for_tag: None,
            update_prompt_open: false,
            update_unsaved_warn: false,
            pending_update_after_m1_close: None,
            telemetry_done_day,
            m1_prompt_targets,
            cached_geom: None,
            orijinal_onizleme: None,
            orijinal_canvas: CadCanvasState::default(),
            orijinal_state: UiState::default(),
            capture,
            last_title: String::new(),
            allow_close: false,
            pending_startup_placement: startup_placement,
            startup_settle_frames: 0,
            last_normal_window_rect,
            window_save_deadline: None,
            pending_file_dialog_action: None,
            pending_after_focus_flush: None,
            last_ipc_poll: Instant::now(),
            splash_start: None,
            splash_done: false,
        }
    }

    fn eval_cached_geometry(&mut self) -> Arc<DocumentGeometry> {
        let hit = self
            .cached_geom
            .as_ref()
            .is_some_and(|(ch, ce, _)| *ch == self.doc.header && *ce == self.doc.elements);
        if !hit {
            let eval = Arc::new(evaluate_document_geometry(&self.doc));
            self.cached_geom = Some((self.doc.header.clone(), self.doc.elements.clone(), eval));
        }
        Arc::clone(&self.cached_geom.as_ref().expect("cached_geom populated").2)
    }

    fn compute_window_title(&self) -> String {
        let file_part = match &self.doc.file_path {
            Some(p) => p
                .file_name()
                .and_then(|n| n.to_str())
                .map(str::to_string)
                .unwrap_or_else(|| p.display().to_string()),
            None => tr_en("Yeni Kalıp", "New Shape").to_string(),
        };
        let dirty_mark = if self.doc.dirty { "*" } else { "" };
        format!(
            "{file_part}{dirty_mark} — {} {CURRENT_VERSION}",
            tr_en("Stoll Kalıp Editörü", "Stoll Shape Editor")
        )
    }

    fn sync_window_title(&mut self, ctx: &egui::Context) {
        let title = self.compute_window_title();
        if title != self.last_title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.last_title = title;
        }
    }

    fn push_undo(&mut self, label: &str) {
        self.undo.push(label, &self.doc);
    }

    fn reset_element_scoped_modals(&mut self) {
        self.state.editing_cell = None;
        self.state.line_props_req = None;
        self.state.curve_editor_req = None;
        self.state.point_multiply_req = None;
        self.state.neckline_props_open = false;
        self.state.ref_line_select_open = false;
        self.state.pending_mirror_confirm = false;
        self.state.comment_dropdown_open = None;
        self.state.pending_preset_takeover = None;
    }

    fn reset_document_ui_state(&mut self) {
        self.reset_element_scoped_modals();
        self.state.format_convert_req = None;
        self.state.print_preview_open = false;
        self.state.external_import_open = false;
        self.state.settings_popover_open = false;
        self.state.selected_elem = 0;
        self.state.all_elements_selected = true;
        self.state.table_mode = TableMode::LeftLines;
        self.state.active_table_side = LineSide::Left;
        self.state.right_panel_collapsed = self
            .doc
            .elements
            .first()
            .map(|e| e.mirrored)
            .unwrap_or(true);
        self.state.directive_narrowing = 1;
        self.state.directive_widening = 1;
        self.state.directive_height = 1;
        self.clamp_selection_after_doc_change();
        if let Some(el) = self.doc.elements.first() {
            if !el.left_lines.is_empty() {
                self.state.select_single_row(0);
                self.state.focused_cell = Some((0, 2));
            }
        }
    }

    fn open_doc_summaries(&self) -> Vec<OpenDocSummary> {
        (0..self.open_docs.len())
            .map(|i| {
                if i == self.active_doc_idx {
                    OpenDocSummary {
                        title: doc_display_title(&self.doc),
                        dirty: self.doc.dirty,
                        active: true,
                    }
                } else {
                    let d = &self.open_docs[i].doc;
                    OpenDocSummary {
                        title: doc_display_title(d),
                        dirty: d.dirty,
                        active: false,
                    }
                }
            })
            .collect()
    }

    fn dirty_doc_indices(&self) -> Vec<usize> {
        (0..self.open_docs.len())
            .filter(|&i| {
                if i == self.active_doc_idx {
                    self.doc.dirty
                } else {
                    self.open_docs[i].doc.dirty
                }
            })
            .collect()
    }

    fn find_open_doc_by_path(&self, path: &std::path::Path) -> Option<usize> {
        let p_str = path.to_string_lossy();
        for i in 0..self.open_docs.len() {
            let fp = if i == self.active_doc_idx {
                self.doc.file_path.as_deref()
            } else {
                self.open_docs[i].doc.file_path.as_deref()
            };
            if fp.is_some_and(|p| p.to_string_lossy().eq_ignore_ascii_case(&p_str)) {
                return Some(i);
            }
        }
        None
    }

    fn is_active_doc_blank_clean(&self) -> bool {
        self.doc.file_path.is_none()
            && !self.doc.dirty
            && !self.undo.can_undo()
            && self.doc.elements.len() <= 1
            && self
                .doc
                .elements
                .first()
                .map(|e| e.left_lines.is_empty())
                .unwrap_or(true)
    }

    /// Park the currently active document into its `open_docs` slot and activate `target_idx`.
    /// Flushes inline edits and closes document-scoped modals so edits NEVER cross documents.
    fn switch_to_doc(&mut self, target_idx: usize) {
        if target_idx >= self.open_docs.len() {
            return;
        }
        if self.compare.active {
            self.compare.active = false;
        }
        if target_idx == self.active_doc_idx {
            return;
        }

        flush_active_grid_edit(&mut self.doc, &mut self.undo, &mut self.state);
        self.reset_element_scoped_modals();
        self.state.format_convert_req = None;
        self.state.print_preview_open = false;
        self.state.external_import_open = false;
        self.state.editing_cell = None;
        self.state.row_select_anchor = None;
        self.cad_canvas.clear_drag();
        self.cad_canvas.reset_view();

        // Save current active doc into its slot
        let cur = self.active_doc_idx;
        if let Some(slot) = self.open_docs.get_mut(cur) {
            std::mem::swap(&mut self.doc, &mut slot.doc);
            std::mem::swap(&mut self.undo, &mut slot.undo);
            slot.selected_elem = self.state.selected_elem;
            slot.all_elements_selected = self.state.all_elements_selected;
            slot.selected_rows = std::mem::take(&mut self.state.selected_rows);
            slot.focused_cell = self.state.focused_cell.take();
            slot.table_mode = self.state.table_mode;
            slot.active_table_side = self.state.active_table_side;
            slot.right_panel_collapsed = self.state.right_panel_collapsed;
            slot.directive_narrowing = self.state.directive_narrowing;
            slot.directive_widening = self.state.directive_widening;
            slot.directive_height = self.state.directive_height;
        }

        // Load target doc out of its slot
        if let Some(slot) = self.open_docs.get_mut(target_idx) {
            std::mem::swap(&mut self.doc, &mut slot.doc);
            std::mem::swap(&mut self.undo, &mut slot.undo);
            self.state.selected_elem = slot.selected_elem;
            self.state.all_elements_selected = slot.all_elements_selected;
            self.state.selected_rows = std::mem::take(&mut slot.selected_rows);
            self.state.focused_cell = slot.focused_cell.take();
            self.state.table_mode = slot.table_mode;
            self.state.active_table_side = slot.active_table_side;
            self.state.right_panel_collapsed = slot.right_panel_collapsed;
            self.state.directive_narrowing = slot.directive_narrowing;
            self.state.directive_widening = slot.directive_widening;
            self.state.directive_height = slot.directive_height;
        }

        self.active_doc_idx = target_idx;
        self.cached_geom = None;
        let cut_type = ShapeCutType::from_id(self.doc.header.cut_type);
        if cut_type != self.catalog.active_cut_type {
            self.catalog.reload_for_cut_type(cut_type);
            let presets = if self.state.preset_is_user {
                &self.catalog.user_presets
            } else {
                &self.catalog.stoll_presets
            };
            if presets.is_empty() {
                self.state.selected_preset_idx = 0;
            } else {
                self.state.selected_preset_idx =
                    self.state.selected_preset_idx.min(presets.len() - 1);
            }
        }
        self.clamp_selection_after_doc_change();
        self.state.set_status(
            format!(
                "{} ({}/{}): {}",
                tr_en("Aktif kalıp", "Active shape"),
                target_idx + 1,
                self.open_docs.len(),
                doc_display_title(&self.doc)
            ),
            false,
        );
    }

    /// Park current active document and create a fresh active slot at the end of `open_docs`.
    fn push_and_activate_new_slot(&mut self, new_doc: FormDocument) {
        flush_active_grid_edit(&mut self.doc, &mut self.undo, &mut self.state);
        self.reset_element_scoped_modals();
        self.state.format_convert_req = None;
        self.state.editing_cell = None;
        self.cad_canvas.clear_drag();

        let cur = self.active_doc_idx;
        if let Some(slot) = self.open_docs.get_mut(cur) {
            std::mem::swap(&mut self.doc, &mut slot.doc);
            std::mem::swap(&mut self.undo, &mut slot.undo);
            slot.selected_elem = self.state.selected_elem;
            slot.all_elements_selected = self.state.all_elements_selected;
            slot.selected_rows = std::mem::take(&mut self.state.selected_rows);
            slot.focused_cell = self.state.focused_cell.take();
            slot.table_mode = self.state.table_mode;
            slot.active_table_side = self.state.active_table_side;
            slot.right_panel_collapsed = self.state.right_panel_collapsed;
        }

        self.open_docs.push(OpenDocSlot::placeholder());
        self.active_doc_idx = self.open_docs.len() - 1;
        self.doc = new_doc;
        self.undo.clear();
        self.cached_geom = None;
        let cut_type = ShapeCutType::from_id(self.doc.header.cut_type);
        if cut_type != self.catalog.active_cut_type {
            self.catalog.reload_for_cut_type(cut_type);
        }
        self.reset_document_ui_state();
    }

    /// Register a loaded document in `open_docs` in the background (used when Compare Mode
    /// adds files so they also appear cleanly in the `Pencere` menu).
    /// Sort `open_docs` naturally by display filename while keeping `active_doc_idx`
    /// pointing to the exact same active document (zero data loss or cross-doc swap).
    fn sort_open_docs_by_name(&mut self) {
        if self.open_docs.len() <= 1 {
            return;
        }
        let active_idx = self.active_doc_idx;
        let active_title = doc_display_title(&self.doc);
        let mut tagged: Vec<(bool, String, OpenDocSlot)> = self
            .open_docs
            .drain(..)
            .enumerate()
            .map(|(i, slot)| {
                let is_active = i == active_idx;
                let title = if is_active {
                    active_title.clone()
                } else {
                    doc_display_title(&slot.doc)
                };
                (is_active, title, slot)
            })
            .collect();
        tagged.sort_by(|a, b| natural_name_cmp(&a.1, &b.1));
        for (new_i, (is_active, _, slot)) in tagged.into_iter().enumerate() {
            if is_active {
                self.active_doc_idx = new_i;
            }
            self.open_docs.push(slot);
        }
    }

    fn register_background_doc(&mut self, doc: FormDocument) {
        if let Some(ref p) = doc.file_path {
            if self.find_open_doc_by_path(p).is_some() {
                return;
            }
        }
        if self.open_docs.len() == 1 && self.is_active_doc_blank_clean() {
            self.doc = doc;
            self.undo.clear();
            self.cached_geom = None;
            let cut_type = ShapeCutType::from_id(self.doc.header.cut_type);
            if cut_type != self.catalog.active_cut_type {
                self.catalog.reload_for_cut_type(cut_type);
            }
            self.reset_document_ui_state();
        } else {
            self.open_docs.push(OpenDocSlot::from_doc(doc));
            self.sort_open_docs_by_name();
        }
    }

    /// Push all live in-memory open documents into matching Compare Mode layers
    /// (preserving Compare Mode's temporary density override without touching the real docs).
    fn sync_compare_layers_from_open_docs(&mut self) {
        if self.compare.layers.is_empty() {
            return;
        }
        if let Some(ref p) = self.doc.file_path {
            self.compare.sync_from_open_doc(p, &self.doc);
        }
        for (i, slot) in self.open_docs.iter().enumerate() {
            if i == self.active_doc_idx {
                continue;
            }
            if let Some(ref p) = slot.doc.file_path {
                self.compare.sync_from_open_doc(p, &slot.doc);
            }
        }
    }

    /// Sağ paneldeki butonla çağrılır: açık olan kalıbın diskteki halini
    /// "Orijinal Kopyalar" listesine ekler. Soru sormaz, eski kopyaları silmez.
    fn orijinale_ekle(&mut self) {
        let (mesaj, hata) = match self.doc.file_path.as_deref() {
            None => (tr_en("Önce kalıbı açın veya kaydedin.", "Open or save the pattern first."), true),
            Some(p) => {
                if backup_original_file(p).is_some() {
                    (tr_en("Orijinal Kopyalar listesine eklendi.", "Added to Original Copies."), false)
                } else {
                    (tr_en("Kopya eklenemedi.", "Could not add the copy."), true)
                }
            }
        };
        self.state.set_status(mesaj.to_string(), hata);
    }

    /// Exit Compare Mode and activate the currently selected Base pattern in the editor.
    fn exit_compare_to_base_doc(&mut self) {
        self.compare.active = false;
        if let Some(base_path) = self.compare.base_layer_path().map(|p| p.to_path_buf()) {
            if let Some(idx) = self.find_open_doc_by_path(&base_path) {
                self.switch_to_doc(idx);
            } else if base_path.is_file() {
                self.open_file_from_path(base_path);
            }
        }
    }

    /// Save ALL dirty open documents. Returns `true` if every dirty document was saved.
    fn do_save_all(&mut self) -> bool {
        flush_active_grid_edit(&mut self.doc, &mut self.undo, &mut self.state);
        let dirty_indices = self.dirty_doc_indices();
        self.do_save_indices(&dirty_indices)
    }

    /// Save only the specified open document indices (if dirty).
    /// Ensures both active and background documents go through the same closing-line,
    /// monotonic TagID, validation, and rollback-safe save pipeline.
    fn do_save_indices(&mut self, indices: &[usize]) -> bool {
        flush_active_grid_edit(&mut self.doc, &mut self.undo, &mut self.state);
        let dirty_indices: Vec<usize> = indices
            .iter()
            .copied()
            .filter(|&idx| {
                idx < self.open_docs.len()
                    && if idx == self.active_doc_idx {
                        self.doc.dirty
                    } else {
                        self.open_docs[idx].doc.dirty
                    }
            })
            .collect();
        if dirty_indices.is_empty() {
            self.state.set_status(
                tr_en("Kaydedilecek değişiklik yok.", "No changes to save."),
                false,
            );
            return true;
        }
        let mut saved = 0usize;
        let mut fatal_errors: Vec<String> = Vec::new();
        for idx in dirty_indices {
            if idx == self.active_doc_idx {
                if !self.do_save(false) {
                    return false;
                }
                saved += 1;
            } else {
                let direct_path = {
                    let d = &self.open_docs[idx].doc;
                    if !d.header.write_protected {
                        d.file_path.clone()
                    } else {
                        None
                    }
                };
                if let Some(path) = direct_path {
                    if let Some(div_err) =
                        stoll_kalip_editoru::doubling_addon::validate_document_doubling_divisibility(
                            &self.open_docs[idx].doc,
                        )
                    {
                        self.state.blocking_warning_modal = Some((
                            tr_en("Doubling Sayısı Uyumsuz", "Invalid Doubling Count").to_string(),
                            div_err.clone(),
                        ));
                        self.state.set_status(div_err, true);
                        return false;
                    }
                    match prepare_and_save_doc(&mut self.open_docs[idx].doc, &path, false) {
                        Ok(report) => {
                            let errs = report.errors().count();
                            if errs > 0 {
                                let name = self.open_docs[idx]
                                    .doc
                                    .file_path
                                    .as_ref()
                                    .and_then(|p| p.file_name())
                                    .map(|n| n.to_string_lossy().into_owned())
                                    .unwrap_or_else(|| self.open_docs[idx].doc.header.name.clone());
                                fatal_errors.push(format!("{name} ({errs})"));
                            }
                            push_mru_file(&mut self.state.recent_files, path);
                            saved += 1;
                        }
                        Err(e) => {
                            self.state.set_status(
                                format!(
                                    "{} ({}): {e}",
                                    tr_en("Kaydetme hatası", "Save error"),
                                    path.display()
                                ),
                                true,
                            );
                            return false;
                        }
                    }
                } else {
                    self.switch_to_doc(idx);
                    if !self.do_save(true) {
                        return false;
                    }
                    saved += 1;
                }
            }
        }
        if !fatal_errors.is_empty() {
            self.state.set_status(
                if is_en() {
                    format!(
                        "{saved} shapes saved — M1plus errors in: {}",
                        fatal_errors.join(", ")
                    )
                } else {
                    format!(
                        "{saved} kalıp kaydedildi — M1plus hatası: {}",
                        fatal_errors.join(", ")
                    )
                },
                true,
            );
        } else {
            self.state.set_status(
                if is_en() {
                    format!("{saved} shapes saved.")
                } else {
                    format!("{saved} kalıp kaydedildi.")
                },
                false,
            );
        }
        true
    }

    /// Close the active document slot (after dirty confirmation if needed).
    fn close_active_doc_confirmed(&mut self) {
        if self.open_docs.len() <= 1 {
            let mut blank = FormDocument::new_default_template();
            blank.header.density_x = self.state.user_settings.density_x_per_100mm();
            blank.header.density_y = self.state.user_settings.density_y_per_100mm();
            self.doc = blank;
            self.undo.clear();
            self.cached_geom = None;
            self.cad_canvas.clear_drag();
            self.reset_document_ui_state();
            self.state
                .set_status(tr_en("Kalıp kapatıldı.", "Shape closed."), false);
            return;
        }
        let closing = self.active_doc_idx;
        self.reset_element_scoped_modals();
        self.state.format_convert_req = None;
        self.state.editing_cell = None;
        self.cad_canvas.clear_drag();
        self.open_docs.remove(closing);
        let next_idx = closing.min(self.open_docs.len() - 1);
        if let Some(slot) = self.open_docs.get_mut(next_idx) {
            self.doc = std::mem::replace(&mut slot.doc, FormDocument::new_default_template());
            self.undo = std::mem::replace(&mut slot.undo, UndoStack::new(200));
            self.state.selected_elem = slot.selected_elem;
            self.state.all_elements_selected = slot.all_elements_selected;
            self.state.selected_rows = std::mem::take(&mut slot.selected_rows);
            self.state.focused_cell = slot.focused_cell.take();
            self.state.table_mode = slot.table_mode;
            self.state.active_table_side = slot.active_table_side;
            self.state.right_panel_collapsed = slot.right_panel_collapsed;
        }
        self.active_doc_idx = next_idx;
        self.cached_geom = None;
        let cut_type = ShapeCutType::from_id(self.doc.header.cut_type);
        if cut_type != self.catalog.active_cut_type {
            self.catalog.reload_for_cut_type(cut_type);
        }
        self.clamp_selection_after_doc_change();
        self.state.set_status(
            format!(
                "{} ({}/{}): {}",
                tr_en("Kalıp kapatıldı — Aktif", "Shape closed — Active"),
                next_idx + 1,
                self.open_docs.len(),
                doc_display_title(&self.doc)
            ),
            false,
        );
    }

    /// Begin application exit, prompting per dirty document (with `Tümünü Kaydet` when 2+ are dirty).
    fn initiate_exit(&mut self, ctx: &egui::Context) {
        flush_active_grid_edit(&mut self.doc, &mut self.undo, &mut self.state);
        let dirty = self.dirty_doc_indices();
        if dirty.is_empty() {
            self.allow_close = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        } else if dirty.len() == 1 {
            if dirty[0] != self.active_doc_idx {
                self.switch_to_doc(dirty[0]);
            }
            self.state.pending_dirty_action = Some(PendingDirtyAction::Exit);
        } else {
            let total_dirty = dirty.len();
            let first = dirty[0];
            let remaining: Vec<u64> = dirty[1..]
                .iter()
                .filter_map(|&idx| self.open_docs.get(idx).map(|s| s.slot_id))
                .collect();
            if first != self.active_doc_idx {
                self.switch_to_doc(first);
            }
            self.state.pending_dirty_action = Some(PendingDirtyAction::ExitQueue {
                remaining,
                total_dirty,
                step: 1,
            });
        }
    }

    fn open_file_from_path(&mut self, path: PathBuf) {
        if let Some(existing_idx) = self.find_open_doc_by_path(&path) {
            self.switch_to_doc(existing_idx);
            return;
        }
        match load_file(&path) {
            Ok(mut loaded) => {
                apply_default_density_if_unset(&mut loaded, &self.state.user_settings);
                if self.is_active_doc_blank_clean() {
                    self.catalog
                        .reload_for_cut_type(ShapeCutType::from_id(loaded.header.cut_type));
                    self.doc = loaded;
                    self.undo.clear();
                    self.cached_geom = None;
                    self.cad_canvas.clear_drag();
                    self.reset_document_ui_state();
                } else {
                    self.push_and_activate_new_slot(loaded);
                    self.sort_open_docs_by_name();
                }
                push_mru_file(&mut self.state.recent_files, path.clone());
                self.state.set_status(
                    format!("{}: {}", tr_en("Açıldı", "Opened"), path.display()),
                    false,
                );
            }
            Err(e) => {
                self.state.set_status(
                    format!("{}: {e}", tr_en("Dosya açma hatası", "File open error")),
                    true,
                );
            }
        }
    }

    fn open_preset_path(&mut self, path: PathBuf, is_user: bool) {
        self.open_file_from_path(path);
        if !is_user {
            self.doc.file_path = None;
            self.doc.header.write_protected = false;
        }
    }

    /// "Orijinal Kopyalar" listesinden seçilen kopyayı düzenleyicide açar.
    /// Kopya adsız yeni bir belge olarak açılır (yedek dosya asla ezilmez) ve
    /// Geri Al / İleri Al açılış anından itibaren çalışır.
    fn orijinal_kopyayi_ac(&mut self, p: PathBuf) {
        flush_active_grid_edit(&mut self.doc, &mut self.undo, &mut self.state);
        // Karşılaştırma modunda Geri Al/İleri Al devre dışı olduğundan önce düzenleyiciye dön.
        self.compare.active = false;
        self.state.editing_cell = None;
        self.cad_canvas.clear_drag();
        // Kopya dosya adı `AD__YYYY-MM-DD_HH-MM-SS.shp`; kalıp kendi özgün adıyla gelir.
        let orijinal_ad = p
            .file_stem()
            .and_then(|x| x.to_str())
            .map(|x| x.rsplit_once("__").map(|(a, _)| a).unwrap_or(x).to_string())
            .filter(|x| !x.trim().is_empty());
        self.open_preset_path(p, false);
              if let Some(ad) = orijinal_ad {
            self.doc.header.name = ad;
            self.sort_open_docs_by_name();
        }
        self.cached_geom = None;
        self.cad_canvas.reset_view();
        self.clamp_selection_after_doc_change();
        self.orijinal_onizleme = None;

    }

    /// Seçilen kopyayı yalnızca ön izleme için okur (düzenleyiciye dokunmaz).
    fn orijinal_onizleme_yukle(&mut self, p: PathBuf) {
        match load_file(&p) {
            Ok(mut d) => {
                // Başlıkta tarih damgalı yedek yolu değil, kalıbın özgün adı görünsün.
                d.file_path = None;
                d.header.name = orijinal_gorunen_ad(&p);
                let g = Arc::new(evaluate_document_geometry(&d));
                self.orijinal_canvas.reset_view();
                self.orijinal_canvas.clear_drag();
                self.orijinal_onizleme = Some((p, d, g));
            }
            Err(e) => {
                self.orijinal_onizleme = None;
                self.state.set_status(
                    format!("{}: {e}", tr_en("Ön izleme hatası", "Preview error")),
                    true,
                );
            }
        }
    }

    /// Ön izleme belgesini editördeki kalıp çizimiyle (aynı ölçek ve oran) çizer.
    /// Her karede belgenin kopyası çizildiği için ön izlemede yapılan hiçbir şey asıl
    /// belgeye ya da editör durumuna işlemez.
    fn orijinal_onizleme_goster(&mut self, ctx: &egui::Context) {
        let liste_acik = ctx.data(|d| {
            d.get_temp::<bool>(egui::Id::new("orijinal_liste_acik"))
                .unwrap_or(false)
        });
        if !liste_acik {
            self.orijinal_onizleme = None;
            return;
        }
        let mut acik = true;
        if let Some((_, doc, geom)) = self.orijinal_onizleme.as_ref() {
            let baslik = format!(
                "{}: {}",
                tr_en("Kesim", "Shape"),
                doc_display_title(doc)
            );
            let mut gecici_doc = doc.clone();
            let mut gecici_undo = UndoStack::new(1);
            let canvas = &mut self.orijinal_canvas;
            let gecici_state = &mut self.orijinal_state;
            egui::Window::new(baslik)
                .id(egui::Id::new("orijinal_onizleme_penceresi"))
                .open(&mut acik)
                .default_size(vec2(560.0, 620.0))
                .min_size(vec2(320.0, 300.0))
                .resizable(true)
                .collapsible(false)
                .show(ctx, |ui| {
                    let _ = canvas.show(ui, &mut gecici_doc, &**geom, &mut gecici_undo, gecici_state);
                });
        }
        if !acik {
            self.orijinal_onizleme = None;
        }
    }

    fn do_save(&mut self, force_save_as: bool) -> bool {
        flush_active_grid_edit(&mut self.doc, &mut self.undo, &mut self.state);
        if let Some(div_err) =
            stoll_kalip_editoru::doubling_addon::validate_document_doubling_divisibility(&self.doc)
        {
            self.state.blocking_warning_modal = Some((
                tr_en("Doubling Sayısı Uyumsuz", "Doubling Count Mismatch").to_string(),
                div_err.clone(),
            ));
            self.state.set_status(div_err, true);
            return false;
        }
        let save_as =
            force_save_as || self.doc.header.write_protected || self.doc.file_path.is_none();
        if !force_save_as && self.doc.header.write_protected {
            self.state.set_status(
                tr_en(
                    "Salt okunur kalıp — farklı adla kaydedin.",
                    "Read-only shape — save with a new name.",
                ),
                false,
            );
        }

        let target_path = if !save_as {
            self.doc.file_path.clone()
        } else {
            None
        };

        let path = match target_path {
            Some(p) => p,
            None => {
                let is_mm = self.doc.header.input_format == InputFormat::Mm;
                let default_ext = if is_mm { "shv" } else { "shp" };
                let base_name = self
                    .doc
                    .file_path
                    .as_deref()
                    .and_then(|p| p.file_stem())
                    .and_then(|s| s.to_str())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| {
                        if self.doc.header.name.is_empty() {
                            tr_en("Yeni", "New")
                        } else {
                            &self.doc.header.name
                        }
                    });
                let default_name = format!("{base_name}.{default_ext}");
                let _topmost_guard =
                    stoll_kalip_editoru::catalog::suspend_topmost_for_native_dialog();
                let mut dialog = rfd::FileDialog::new()
                    .set_file_name(&default_name)
                    .add_filter(
                        tr_en("Stoll İlmek Kalıbı (*.shp)", "Stoll Stitch Shape (*.shp)"),
                        &["shp"],
                    )
                    .add_filter(
                        tr_en("Stoll mm Kalıbı (*.shv)", "Stoll mm Shape (*.shv)"),
                        &["shv"],
                    );
                if let Some(dir) = self
                    .doc
                    .file_path
                    .as_deref()
                    .and_then(|p| p.parent())
                    .filter(|d| d.exists())
                    .or_else(|| {
                        self.state
                            .recent_files
                            .first()
                            .and_then(|p| p.parent())
                            .filter(|d| d.exists())
                    })
                {
                    dialog = dialog.set_directory(dir);
                }
                match dialog.save_file() {
                    Some(p) => p,
                    None => return false,
                }
            }
        };

        match prepare_and_save_doc(&mut self.doc, &path, save_as) {
            Ok(report) => {
                self.undo.mark_saved();
                push_mru_file(&mut self.state.recent_files, path.clone());
                if report.has_errors() {
                    let first_err = report
                        .errors()
                        .next()
                        .map(|i| i.message.as_str())
                        .unwrap_or("");
                    self.state.set_status(
                        format!(
                            "{}: {} — {}",
                            tr_en("Kaydedildi (uyarı var)", "Saved (with warnings)"),
                            path.display(),
                            first_err
                        ),
                        true,
                    );
                } else {
                    self.state.set_status(
                        format!("{}: {}", tr_en("Kaydedildi", "Saved"), path.display()),
                        false,
                    );
                }
                true
            }
            Err(e) => {
                self.state.set_status(
                    format!("{}: {e}", tr_en("Kaydetme hatası", "Save error")),
                    true,
                );
                false
            }
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context, actions: &mut Vec<AppAction>) {
        if self.state.any_modal_open() || self.pending_update_after_m1_close.is_some() {
            if !ctx.wants_keyboard_input() && ctx.input(|i| i.key_pressed(Key::F1)) {
                actions.push(AppAction::ShowHelp);
            }
            return;
        }
        let typing = ctx.wants_keyboard_input();
        let pristine_grid_edit = self.state.editing_cell.is_some() && self.state.editing_pristine;
        let allow_row_shortcuts = !typing || pristine_grid_edit;
        let mut switch_table_mode: Option<TableMode> = None;
        let mut clear_pristine_edit = false;
        let mut paste_fill_requested = false;

        ctx.input(|i| {
            let ctrl = i.modifiers.ctrl;
            let alt = i.modifiers.alt;
            let copy_ev = i.events.iter().any(|e| matches!(e, egui::Event::Copy));
            let paste_text = i.events.iter().find_map(|e| match e {
                egui::Event::Paste(s) => Some(s.as_str()),
                _ => None,
            });

            if ctrl && i.key_pressed(Key::W) {
                actions.push(AppAction::CloseActiveDoc);
            } else if ctrl && i.modifiers.shift && i.key_pressed(Key::S) {
                actions.push(AppAction::SaveAll);
            } else if ctrl && i.key_pressed(Key::N) {
                actions.push(AppAction::NewFile);
            } else if ctrl && i.key_pressed(Key::O) {
                actions.push(AppAction::OpenShv);
            } else if ctrl && i.key_pressed(Key::S) {
                actions.push(AppAction::Save);
            } else if i.key_pressed(Key::F12) {
                actions.push(AppAction::SaveAs);
            } else if alt && i.key_pressed(Key::F4) {
                actions.push(AppAction::Exit);
            } else if ctrl && i.modifiers.shift && i.key_pressed(Key::Z) && allow_row_shortcuts {
                clear_pristine_edit = true;
                actions.push(AppAction::Redo);
            } else if ctrl && i.key_pressed(Key::Z) && allow_row_shortcuts {
                clear_pristine_edit = true;
                actions.push(AppAction::Undo);
            } else if ctrl && i.key_pressed(Key::Y) && allow_row_shortcuts {
                clear_pristine_edit = true;
                actions.push(AppAction::Redo);
            } else if i.key_pressed(Key::F7) {
                switch_table_mode = Some(TableMode::LeftLines);
            } else if i.key_pressed(Key::F8) {
                if !self.current_elem_mirrored() {
                    switch_table_mode = Some(TableMode::RightLines);
                }
            } else if i.key_pressed(Key::F9) {
                switch_table_mode = Some(TableMode::LeftMarkers);
            } else if i.key_pressed(Key::F10) {
                if !self.current_elem_mirrored() {
                    switch_table_mode = Some(TableMode::RightMarkers);
                }
            } else if i.key_pressed(Key::F1) {
                actions.push(AppAction::ShowHelp);
            } else if allow_row_shortcuts && (copy_ev || (ctrl && i.key_pressed(Key::C))) {
                clear_pristine_edit = true;
                if self.state.table_mode.is_lines() {
                    actions.push(AppAction::CopySelectedLines);
                } else {
                    actions.push(AppAction::CopySelectedMarkers);
                }
            } else if allow_row_shortcuts
                && self.state.table_mode.is_lines()
                && ctrl
                && alt
                && i.key_pressed(Key::V)
            {
                clear_pristine_edit = true;
                paste_fill_requested = true;
            } else if allow_row_shortcuts
                && ((paste_text.is_some() && i.modifiers.shift)
                    || (ctrl && i.modifiers.shift && i.key_pressed(Key::V)))
            {
                clear_pristine_edit = true;
                if self.state.table_mode.is_lines() {
                    actions.push(AppAction::PasteInsertLines);
                } else {
                    actions.push(AppAction::PasteInsertMarkers);
                }
            } else if allow_row_shortcuts
                && (paste_text.is_some() || (ctrl && i.key_pressed(Key::V)))
            {
                let has_internal_clip = if self.state.table_mode.is_lines() {
                    !self.state.copied_lines.is_empty()
                        || stoll_kalip_editoru::win_clipboard::clipboard_has_lines()
                } else {
                    !self.state.copied_markers.is_empty()
                };
                let is_internal_paste = !typing
                    || (has_internal_clip
                        && (paste_text.is_none()
                            || self.state.last_copied_clipboard_text.as_deref() == paste_text));
                if is_internal_paste && has_internal_clip {
                    clear_pristine_edit = true;
                    if self.state.table_mode.is_lines() {
                        actions.push(AppAction::PasteReplaceLines);
                    } else {
                        actions.push(AppAction::PasteReplaceMarkers);
                    }
                }
            } else if !typing && i.modifiers == Modifiers::NONE {
                if i.key_pressed(Key::Escape) {
                    self.state.selected_rows.clear();
                    self.state.row_select_anchor = None;
                    self.state.focused_cell = None;
                } else if i.key_pressed(Key::Insert) {
                    if self.state.table_mode.is_lines() {
                        actions.push(AppAction::InsertLineBefore);
                    } else {
                        actions.push(AppAction::InsertMarkerBefore);
                    }
                } else if i.key_pressed(Key::Delete) {
                    if self.state.table_mode.is_lines() {
                        actions.push(AppAction::DeleteSelectedLines);
                    } else {
                        actions.push(AppAction::DeleteSelectedMarker);
                    }
                }
            }
        });

        if clear_pristine_edit && pristine_grid_edit {
            self.state.editing_cell = None;
            if let Some(fid) = ctx.memory(|m| m.focused()) {
                ctx.memory_mut(|m| m.surrender_focus(fid));
            }
        }

        if paste_fill_requested {
            ctx.data_mut(|d| d.insert_temp(egui::Id::new("paste_fill_lines_req"), true));
        }
        if let Some(tm) = switch_table_mode {
            flush_active_grid_edit(&mut self.doc, &mut self.undo, &mut self.state);
            self.state.table_mode = tm;
            self.state.active_table_side = tm.side();
            self.state.editing_cell = None;
            self.state.select_single_row(0);
        }
    }

    fn current_elem_mirrored(&self) -> bool {
        self.doc
            .elements
            .get(self.state.selected_elem)
            .map(|e| e.mirrored)
            .unwrap_or(true)
    }

    fn sync_current_if_mirrored(&mut self) {
        if self.current_elem_mirrored() {
            sync_mirrored_right_lines(&mut self.doc, self.state.selected_elem);
        }
    }

    fn execute_actions(&mut self, ctx: &egui::Context, actions: Vec<AppAction>) {
        let mut immediate = Vec::with_capacity(actions.len());
        for action in actions {
            let needs_focus_flush = matches!(
                action,
                AppAction::Save
                    | AppAction::SaveAs
                    | AppAction::SaveAll
                    | AppAction::Exit
                    | AppAction::CloseActiveDoc
                    | AppAction::SwitchToDoc(_)
                    | AppAction::ImportDxf
                    | AppAction::OpenPresetFile { .. }
            );
            if needs_focus_flush && self.pending_after_focus_flush.is_none() {
                crate::ui::grid_table::flush_active_grid_edit(
                    &mut self.doc,
                    &mut self.undo,
                    &mut self.state,
                );
                if let Some(fid) = ctx.memory(|m| m.focused()) {
                    ctx.memory_mut(|m| m.surrender_focus(fid));
                    self.pending_after_focus_flush = Some(action);
                    ctx.request_repaint();
                    continue;
                }
            }
            let needs_native_dialog = matches!(
                action,
                AppAction::SaveAs
                    | AppAction::OpenShv
                    | AppAction::OpenShp
                    | AppAction::OpenShpx
                    | AppAction::ImportDxf
                    | AppAction::OpenCompareDialog
                    | AppAction::ExportCsvTable
                    | AppAction::ExportSettingsBundle
                    | AppAction::ImportSettingsBundle
            ) || (matches!(action, AppAction::Save)
                && (self.doc.file_path.is_none() || self.doc.header.write_protected))
                || (matches!(action, AppAction::SaveAll)
                    && self.open_docs.iter().enumerate().any(|(i, s)| {
                        let d = if i == self.active_doc_idx {
                            &self.doc
                        } else {
                            &s.doc
                        };
                        d.dirty && (d.file_path.is_none() || d.header.write_protected)
                    }));
            if needs_native_dialog && self.pending_file_dialog_action.is_none() {
                self.pending_file_dialog_action = Some(action);
                ctx.request_repaint();
            } else {
                immediate.push(action);
            }
        }
        if !immediate.is_empty() {
            self.execute_actions_now(ctx, immediate);
        }
    }

    /// Sürüklenen elemanın (src_elem) çizgilerini aktif tabloya (Sol/Sağ) yazar.
    fn drop_element_lines(&mut self, src_elem: usize, hedef: Option<(LineSide, usize)>) {
        let dst_elem = self.state.selected_elem;
        if src_elem == dst_elem || src_elem >= self.doc.elements.len() {
            return;
        }
        let side = hedef
            .map(|(sd, _)| sd)
            .unwrap_or_else(|| self.state.table_mode.side());
        let (mut src_lines, _src_side) = (
            self.doc.elements[src_elem].lines(side).to_vec(),
            side,
        );
        if src_lines.is_empty() && self.doc.elements[src_elem].mirrored {
            // Yalnızca eleman kendisi aynalıysa (sağ = sol aynası) karşı yön aynalanır.
            // Aynalı değilse hiçbir şey çevrilmez; olduğu gibi bırakılır.
            let other = if side == LineSide::Left { LineSide::Right } else { LineSide::Left };
            let ol = self.doc.elements[src_elem].lines(other).to_vec();
            if !ol.is_empty() {
                src_lines = ol.iter().map(|l| mirror_line_for_paste(l, false)).collect();
            }
        }
        if src_lines.is_empty() {
            self.state.set_status(
                tr_en("Bu elemanda bu yönde çizgi yok.", "This element has no lines on this side."),
                true,
            );
            return;
        }
        // Araya ekleme: seçili satırın bulunduğu yere eklenir (seçili satır yoksa tablonun sonuna).
        // Çizgilerin tüm ayarları (işlev, daraltma/genişletme, eğri vb.) birebir taşınır.
        self.state.editing_cell = None;
        let cur_len = self
            .doc
            .elements
            .get(dst_elem)
            .map(|e| e.lines(side).len())
            .unwrap_or(0);
        let hedef = match hedef {
            Some((_, r)) => r.min(cur_len),
            None => self
                .state
                .selected_rows
                .iter()
                .copied()
                .min()
                .or_else(|| self.state.primary_row())
                .unwrap_or(cur_len)
                .min(cur_len),
        };
        let preserve_temel = dst_elem == 0
            && self
                .doc
                .elements
                .get(dst_elem)
                .and_then(|e| e.lines(side).first())
                .map(|l| l.function == LineFunction::BaseLine)
                .unwrap_or(false);
        let row = if preserve_temel { hedef.max(1) } else { hedef };
        self.push_undo("Eleman çizgilerini bırak (ekle)");
        let mut inserted = 0usize;
        for (i, line) in src_lines.iter().enumerate() {
            if paste_insert_line(&mut self.doc, dst_elem, side, row + i, line).is_some() {
                inserted += 1;
            }
        }
        self.sync_current_if_mirrored();
        auto_sync_closing_lines(&mut self.doc);
        if inserted > 0 {
            self.state.selected_rows = (row..row + inserted).collect();
            self.state.row_select_anchor = Some(row);
            self.state.focused_cell = Some((row, 2));
            self.state.set_status(
                if is_en() {
                    format!("{inserted} line(s) dropped and inserted.")
                } else {
                    format!("{inserted} çizgi bırakıldı ve araya eklendi.")
                },
                false,
            );
        }
    }

    fn paste_fill_lines(&mut self) {
            // Kopyalanan TÜM satırları yapıştırır: hedefte yeterli satır yoksa
            // eksik satırları kendisi ekler (sol/sağ çizgiler, işaretler hariç).
            if !self.state.copied_lines.is_empty() {
                self.state.editing_cell = None;
                let side = self.state.table_mode.side();
                let min_sel = self
                    .state
                    .selected_rows
                    .iter()
                    .copied()
                    .min()
                    .or_else(|| self.state.primary_row())
                    .unwrap_or(0);
                let src = self.state.copied_lines.clone();
                let base_protected = self
                    .doc
                    .elements
                    .get(self.state.selected_elem)
                    .map(|el| {
                        el.is_base_line_row(side, min_sel)
                            && src
                                .first()
                                .map(|l| l.function != LineFunction::BaseLine)
                                .unwrap_or(true)
                    })
                    .unwrap_or(false);
                let start_r = if base_protected { min_sel.max(1) } else { min_sel };
                self.push_undo("Satır ekleyerek yapıştır");
                let mut pasted = 0usize;
                for (i, line) in src.iter().enumerate() {
                    let target = start_r + i;
                    let cur_len = self
                        .doc
                        .elements
                        .get(self.state.selected_elem)
                        .map(|e| e.lines(side).len())
                        .unwrap_or(0);
                    if target < cur_len {
                        // Satır var: üzerine yaz
                        if paste_line(&mut self.doc, self.state.selected_elem, side, target, line) {
                            pasted += 1;
                        }
                    } else {
                        // Satır yok: sona yeni satır ekleyip yapıştır
                        if paste_insert_line(
                            &mut self.doc,
                            self.state.selected_elem,
                            side,
                            cur_len,
                            line,
                        )
                        .is_some()
                        {
                            pasted += 1;
                        }
                    }
                }
                self.sync_current_if_mirrored();
                auto_sync_closing_lines(&mut self.doc);
                if pasted > 0 {
                    self.state.selected_rows = (start_r..start_r + pasted).collect();
                    self.state.row_select_anchor = Some(start_r);
                    self.state.focused_cell = Some((start_r, 2));
                    self.state.set_status(
                        if is_en() {
                            format!("{pasted} line(s) pasted (rows added as needed).")
                        } else {
                            format!("{pasted} çizgi yapıştırıldı (eksik satırlar eklendi).")
                        },
                        false,
                    );
                }
            }
        
    }

    fn execute_actions_now(&mut self, ctx: &egui::Context, actions: Vec<AppAction>) {
        for action in actions {
            match action {
                AppAction::NewFile => {
                    self.do_new_file();
                }
                AppAction::OpenShv => {
                    self.prompt_open_dialog(
                        tr_en("Stoll mm Kalıbı (*.shv)", "Stoll mm Shape (*.shv)"),
                        &["shv", "shp"],
                    );
                }
                AppAction::OpenShp => {
                    self.prompt_open_dialog(
                        tr_en("Stoll İlmek Kalıbı (*.shp)", "Stoll Stitch Shape (*.shp)"),
                        &["shp", "shv"],
                    );
                }
                AppAction::OpenShpx => {
                    self.prompt_open_dialog(
                        tr_en("Stoll Kalıp (*.shp, *.shv)", "Stoll Shape (*.shp, *.shv)"),
                        &["shp", "shv"],
                    );
                }
                AppAction::ImportDxf => {
                    flush_active_grid_edit(&mut self.doc, &mut self.undo, &mut self.state);
                    if self.doc.dirty {
                        self.state.pending_dirty_action = Some(PendingDirtyAction::ImportDxf);
                    } else {
                        self.prompt_import_dxf();
                    }
                }
                AppAction::OpenPath(path) => {
                    self.open_file_from_path(path);
                }
                AppAction::OpenCompareDialog => {
                    let _topmost_guard = stoll_kalip_editoru::catalog::suspend_topmost_for_native_dialog();
                    let mut dlg = rfd::FileDialog::new()
                        .set_title(tr_en(
                            "Karşılaştırılacak Kalıpları Seçin (.shp / .shv)",
                            "Select Shapes to Compare (.shp / .shv)",
                        ))
                        .add_filter(
                            tr_en("Stoll Kalıp (*.shp, *.shv)", "Stoll Shape (*.shp, *.shv)"),
                            &["shp", "shv"],
                        );
                    if let Some(dir) = self.doc.file_path.as_ref().and_then(|p| p.parent()) {
                        dlg = dlg.set_directory(dir);
                    }
                    if let Some(paths) = dlg.pick_files() {
                        if !paths.is_empty() {
                            if self.compare.layers.is_empty()
                                && paths.len() == 1
                                && self.doc.elements.first().is_some_and(|e| !e.left_lines.is_empty())
                            {
                                let cur_path = self
                                    .doc
                                    .file_path
                                    .clone()
                                    .unwrap_or_else(|| PathBuf::from(&self.doc.header.name));
                                self.compare.add_loaded_doc(cur_path, self.doc.clone());
                            }
                            let mut added = 0usize;
                            let mut last_err: Option<String> = None;
                            for p in paths {
                                match self.compare.add_path(p.clone()) {
                                    Ok(true) => {
                                        added += 1;
                                        if let Ok(loaded) = load_file(&p) {
                                            self.register_background_doc(loaded);
                                        }
                                    }
                                    Ok(false) => {}
                                    Err(e) => last_err = Some(e),
                                }
                            }
                            self.sync_compare_layers_from_open_docs();
                            self.compare.active = true;
                            if let Some(e) = last_err {
                                self.state.set_status(
                                    format!(
                                        "{}: {e}",
                                        tr_en("Bazı dosyalar açılamadı", "Some files could not be opened")
                                    ),
                                    true,
                                );
                            } else if added > 0 {
                                self.state.set_status(
                                    if is_en() {
                                        format!(
                                            "Compare mode: {added} shapes added (total {}).",
                                            self.compare.layers.len()
                                        )
                                    } else {
                                        format!(
                                            "Karşılaştırma modu: {added} kalıp eklendi (toplam {}).",
                                            self.compare.layers.len()
                                        )
                                    },
                                    false,
                                );
                            }
                        }
                    }
                }
                AppAction::ToggleCompareMode => {
                    if self.compare.active {
                        self.exit_compare_to_base_doc();
                    } else {
                        if self.compare.layers.is_empty() {
                            // Seed Compare Mode with all currently open non-empty patterns
                            for i in 0..self.open_docs.len() {
                                let d = if i == self.active_doc_idx {
                                    &self.doc
                                } else {
                                    &self.open_docs[i].doc
                                };
                                if d.elements.first().is_some_and(|e| !e.left_lines.is_empty()) {
                                    let p = d
                                        .file_path
                                        .clone()
                                        .unwrap_or_else(|| PathBuf::from(doc_display_title(d)));
                                    self.compare.add_loaded_doc(p, d.clone());
                                }
                            }
                            if let Some(ref cur_p) = self.doc.file_path {
                                let cur_s = cur_p.to_string_lossy();
                                if let Some(b_idx) = self
                                    .compare
                                    .layers
                                    .iter()
                                    .position(|l| l.path.to_string_lossy().eq_ignore_ascii_case(&cur_s))
                                {
                                    self.compare.set_base(b_idx);
                                }
                            }
                        }
                        self.sync_compare_layers_from_open_docs();
                        self.compare.active = true;
                        self.compare.need_autofit = true;
                    }
                }
                AppAction::OpenComparePaths(paths) => {
                    if !self.compare.active && self.compare.layers.is_empty() && paths.len() == 1 {
                        self.open_file_from_path(paths.into_iter().next().unwrap());
                    } else {
                        let mut added = 0usize;
                        let mut last_err: Option<String> = None;
                        for p in paths {
                            match self.compare.add_path(p.clone()) {
                                Ok(true) => {
                                    added += 1;
                                    if let Ok(loaded) = load_file(&p) {
                                        self.register_background_doc(loaded);
                                    }
                                }
                                Ok(false) => {}
                                Err(e) => last_err = Some(e),
                            }
                        }
                        self.sync_compare_layers_from_open_docs();
                        self.compare.active = true;
                        if let Some(e) = last_err {
                            self.state.set_status(
                                format!(
                                    "{}: {e}",
                                    tr_en("Bazı dosyalar açılamadı", "Some files could not be opened")
                                ),
                                true,
                            );
                        } else if added > 0 {
                            self.state.set_status(
                                if is_en() {
                                    format!(
                                        "Compare mode: {added} shapes added (total {}).",
                                        self.compare.layers.len()
                                    )
                                } else {
                                    format!(
                                        "Karşılaştırma modu: {added} kalıp eklendi (toplam {}).",
                                        self.compare.layers.len()
                                    )
                                },
                                false,
                            );
                        }
                    }
                }
                AppAction::OpenPresetFile { kind } => {
                    flush_active_grid_edit(&mut self.doc, &mut self.undo, &mut self.state);
                    if let Some(ref root) = self.catalog.stoll_data_root {
                        let p = root.join("ConfigData").join(kind);
                        if p.exists() {
                            let is_user = kind.contains("_user");
                            if self.doc.dirty {
                                self.state.pending_dirty_action =
                                    Some(PendingDirtyAction::OpenPresetPath { path: p, is_user });
                            } else {
                                self.open_preset_path(p, is_user);
                            }
                        } else {
                            self.state.set_status(
                                format!(
                                    "{}: {}",
                                    tr_en("Standart dosya bulunamadı", "Standard file not found"),
                                    p.display()
                                ),
                                true,
                            );
                        }
                    } else {
                        self.state.set_status(
                            format!(
                                "{} ({kind}).",
                                tr_en(
                                    "Stoll ConfigData dizini bulunamadı",
                                    "Stoll ConfigData folder not found"
                                )
                            ),
                            true,
                        );
                    }
                }
                AppAction::Save => {
                    self.do_save(false);
                }
                AppAction::SaveAs => {
                    self.do_save(true);
                }
                AppAction::SaveAll => {
                    self.do_save_all();
                }
                AppAction::SwitchToDoc(idx) => {
                    self.switch_to_doc(idx);
                }
                AppAction::NextDoc => {
                    if self.open_docs.len() > 1 {
                        let next = (self.active_doc_idx + 1) % self.open_docs.len();
                        self.switch_to_doc(next);
                    }
                }
                AppAction::PrevDoc => {
                    if self.open_docs.len() > 1 {
                        let prev = (self.active_doc_idx + self.open_docs.len() - 1)
                            % self.open_docs.len();
                        self.switch_to_doc(prev);
                    }
                }
                AppAction::CloseActiveDoc => {
                    flush_active_grid_edit(&mut self.doc, &mut self.undo, &mut self.state);
                    if self.doc.dirty {
                        self.state.pending_dirty_action = Some(PendingDirtyAction::CloseActiveDoc);
                    } else {
                        self.close_active_doc_confirmed();
                    }
                }
                AppAction::RecalcSaveAs => {
                    let target = if self.doc.header.input_format == InputFormat::Mm {
                        InputFormat::Steps
                    } else {
                        InputFormat::Mm
                    };
                    self.state.format_convert_req = Some(FormatConvertRequest {
                        target_format: target,
                        save_as_after: true,
                    });
                }
                AppAction::ConvertFormat(target) => {
                    self.state.editing_cell = None;
                    self.push_undo(tr_en("Format çevrimi", "Format conversion"));
                    convert_input_format(&mut self.doc, target);
                    self.state.set_status(
                        format!(
                            "{}: {}",
                            tr_en("Giriş formatı değiştirildi", "Input format changed"),
                            target.label_tr()
                        ),
                        false,
                    );
                }
                AppAction::Exit => {
                    self.initiate_exit(ctx);
                }
                AppAction::Undo => {
                    self.state.editing_cell = None;
                    self.cad_canvas.clear_drag();
                    if self.undo.undo(&mut self.doc) {
                        self.clamp_selection_after_doc_change();
                        self.state.set_status(tr_en("Geri alındı", "Undone"), false);
                    }
                }
                AppAction::Redo => {
                    self.state.editing_cell = None;
                    self.cad_canvas.clear_drag();
                    if self.undo.redo(&mut self.doc) {
                        self.clamp_selection_after_doc_change();
                        self.state.set_status(tr_en("İleri alındı", "Redone"), false);
                    }
                }
                AppAction::ToggleAlwaysOnTop => {
                    let level = if self.state.always_on_top {
                        egui::WindowLevel::AlwaysOnTop
                    } else {
                        egui::WindowLevel::Normal
                    };
                    ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(level));
                    self.state.user_settings.always_on_top = self.state.always_on_top;
                    if self.capture.is_none() {
                        let _ = self.state.user_settings.save();
                    }
                }
                AppAction::ToggleGraphics => {}
                AppAction::SwapLeftRight => {
                    if !self.current_elem_mirrored() {
                        self.state.editing_cell = None;
                        self.push_undo(tr_en("Sol-Sağ değiştir", "Swap Left-Right"));
                        if swap_left_right(&mut self.doc, self.state.selected_elem) {
                            self.state.set_status(
                                tr_en(
                                    "Sol ve sağ taraflar değiştirildi.",
                                    "Left and right sides swapped.",
                                ),
                                false,
                            );
                        }
                    }
                }
                AppAction::SwapLeftRightAll => {
                    self.state.editing_cell = None;
                    let snapshot = self.doc.clone();
                    if swap_left_right_all(&mut self.doc) {
                        self.undo.push(
                            tr_en(
                                "Tüm kalıbı sol-sağ değiştir",
                                "Swap entire shape left-right",
                            ),
                            &snapshot,
                        );
                        auto_sync_closing_lines(&mut self.doc);
                        self.state.set_status(
                            tr_en(
                                "Tüm kalıbın sol ve sağ tarafları değiştirildi.",
                                "Left and right sides swapped for entire shape.",
                            ),
                            false,
                        );
                    }
                }
                AppAction::AddElement => {
                    self.reset_element_scoped_modals();
                    self.push_undo(tr_en("Yeni eleman", "New element"));
                    let has_neckline_group = self.doc.elements.iter().any(|e| {
                        matches!(
                            e.element_type(),
                            ElementType::Neckline | ElementType::NecklineMarking
                        )
                    });
                    let new_type = if has_neckline_group {
                        ElementType::Hole
                    } else {
                        ElementType::Neckline
                    };
                    let idx = add_element(&mut self.doc, new_type, None);
                    self.state.selected_elem = idx;
                    self.state.table_mode = TableMode::LeftLines;
                    self.state.active_table_side = LineSide::Left;
                    self.state.selected_rows.clear();
                    self.state.focused_cell = None;
                    let lbl = if new_type == ElementType::Neckline {
                        tr_en("Yaka Kesimi", "Neckline")
                    } else {
                        tr_en("Delik", "Hole")
                    };
                    self.state.set_status(
                        format!(
                            "{} ({lbl}).",
                            tr_en("Yeni eleman eklendi", "New element added")
                        ),
                        false,
                    );
                }
                AppAction::DuplicateElement => {
                    if self.state.selected_elem > 0 {
                        let is_neck = self
                            .doc
                            .elements
                            .get(self.state.selected_elem)
                            .is_some_and(|e| matches!(e.art_tag_id, 2 | 7));
                        if is_neck {
                            self.state.set_status(
                                tr_en(
                                    "Bir kalıpta en fazla bir Yaka elemanı bulunabilir.",
                                    "A pattern can contain at most one Neckline element.",
                                ),
                                true,
                            );
                        } else {
                            self.reset_element_scoped_modals();
                            let snapshot = self.doc.clone();
                            if let Some(new_idx) =
                                duplicate_element(&mut self.doc, self.state.selected_elem)
                            {
                                self.undo.push(tr_en("Elemanı çoğalt", "Duplicate element"), &snapshot);
                                self.state.selected_elem = new_idx;
                                self.state.table_mode = TableMode::LeftLines;
                                self.state.active_table_side = LineSide::Left;
                                if let Some(el) = self.doc.elements.get(new_idx) {
                                    if !el.left_lines.is_empty() {
                                        self.state.select_single_row(0);
                                        self.state.focused_cell = Some((0, 2));
                                    } else {
                                        self.state.selected_rows.clear();
                                        self.state.focused_cell = None;
                                    }
                                }
                                self.state.set_status(
                                    tr_en("Eleman çoğaltıldı.", "Element duplicated."),
                                    false,
                                );
                            }
                        }
                    }
                }
                AppAction::CopyElement => {
                    if self.state.selected_elem > 0 {
                        if let Some(el) = self.doc.elements.get(self.state.selected_elem).cloned() {
                            if el.element_type() != ElementType::BasicShape {
                                let ext = self.doc.header.external_local_modules.clone();
                                let _ = stoll_kalip_editoru::win_clipboard::write_element_to_clipboard(
                                    &el, &ext,
                                );
                                self.state.copied_element = Some(el);
                                self.state.copied_element_ext_modules = ext;
                                self.state.set_status(
                                    tr_en("Eleman panoya kopyalandı.", "Element copied to clipboard."),
                                    false,
                                );
                            }
                        }
                    }
                }
                AppAction::PasteElement => {
                    let payload = stoll_kalip_editoru::win_clipboard::read_element_from_clipboard()
                        .or_else(|| {
                            self.state.copied_element.clone().map(|el| {
                                (el, self.state.copied_element_ext_modules.clone())
                            })
                        });
                    if let Some((el, ext_mods)) = payload {
                        let dup_neck = matches!(el.art_tag_id, 2 | 7)
                            && self.doc.elements.iter().any(|e| matches!(e.art_tag_id, 2 | 7));
                        if dup_neck {
                            self.state.set_status(
                                tr_en(
                                    "Bu kalıpta zaten bir Yaka elemanı var.",
                                    "This pattern already has a Neckline element.",
                                ),
                                true,
                            );
                        } else if el.element_type() != ElementType::BasicShape {
                            self.reset_element_scoped_modals();
                            let snapshot = self.doc.clone();
                            if let Some(new_idx) = insert_cloned_element(&mut self.doc, el) {
                                self.merge_external_local_modules(&ext_mods);
                                self.undo.push(
                                    tr_en("Eleman yapıştır", "Paste element"),
                                    &snapshot,
                                );
                                self.state.selected_elem = new_idx;
                                self.state.table_mode = TableMode::LeftLines;
                                self.state.active_table_side = LineSide::Left;
                                if let Some(nel) = self.doc.elements.get(new_idx) {
                                    if !nel.left_lines.is_empty() {
                                        self.state.select_single_row(0);
                                        self.state.focused_cell = Some((0, 2));
                                    } else {
                                        self.state.selected_rows.clear();
                                        self.state.focused_cell = None;
                                    }
                                }
                                self.state.set_status(
                                    tr_en("Eleman yapıştırıldı.", "Element pasted."),
                                    false,
                                );
                            }
                        }
                    }
                }
                AppAction::DeleteElement => {
                    if self.state.selected_elem > 0 {
                        self.reset_element_scoped_modals();
                        self.push_undo(tr_en("Elemanı sil", "Delete element"));
                        if delete_element(&mut self.doc, self.state.selected_elem).is_some() {
                            self.state.selected_elem =
                                self.state.selected_elem.saturating_sub(1);
                            self.state.active_table_side = LineSide::Left;
                            self.state.table_mode = TableMode::LeftLines;
                            self.state.selected_rows.clear();
                            self.state.focused_cell = None;
                            self.clamp_selection_after_doc_change();
                            if let Some(el) = self.doc.elements.get(self.state.selected_elem) {
                                if !el.left_lines.is_empty() {
                                    self.state.select_single_row(0);
                                    self.state.focused_cell = Some((0, 2));
                                }
                            }
                            self.state
                                .set_status(tr_en("Eleman silindi.", "Element deleted."), false);
                        }
                    }
                }
                AppAction::SelectAllElements => {
                    self.state.all_elements_selected = !self.state.all_elements_selected;
                }
                AppAction::OpenNecklineProps => {
                    self.state.neckline_props_open = true;
                }
                AppAction::OpenRefLineSelect { line_idx } => {
                    self.state.select_single_row(line_idx);
                    self.state.ref_line_select_open = true;
                }
                AppAction::DeleteSelectedLines => {
                    self.state.editing_cell = None;
                    let side = self.state.table_mode.side();
                    let mut rows = self.state.selected_rows.clone();
                    rows.sort_unstable();
                    rows.dedup();
                    if let Some(el) = self.doc.elements.get(self.state.selected_elem) {
                        rows.retain(|&r| r < el.lines(side).len() && !el.is_base_line_row(side, r));
                    } else {
                        rows.clear();
                    }
                    if !rows.is_empty() {
                        self.push_undo("Çizgi sil");
                        for r in rows.into_iter().rev() {
                            delete_line(&mut self.doc, self.state.selected_elem, side, r);
                        }
                        self.sync_current_if_mirrored();
                        auto_sync_closing_lines(&mut self.doc);
                        let new_len = self
                            .doc
                            .elements
                            .get(self.state.selected_elem)
                            .map(|e| e.lines(side).len())
                            .unwrap_or(0);
                        if new_len > 0 {
                            let next_r = self
                                .state
                                .primary_row()
                                .unwrap_or(0)
                                .min(new_len.saturating_sub(1));
                            self.state.select_single_row(next_r);
                            self.state.focused_cell = Some((next_r, 2));
                        } else {
                            self.state.selected_rows.clear();
                            self.state.focused_cell = None;
                        }
                    }
                }
                AppAction::ToggleGroupSelectedLines => {
                    self.state.editing_cell = None;
                    let side = self.state.table_mode.side();
                    let rows = self.state.selected_rows.clone();
                    if !rows.is_empty() {
                        self.push_undo("Çizgi grupla");
                        if let Some(el) = self.doc.elements.get_mut(self.state.selected_elem) {
                            let lines = el.lines_mut(side);
                            let any_grouped = rows
                                .iter()
                                .filter_map(|&r| lines.get(r))
                                .any(|l| l.group > 0);
                            let new_grp = if any_grouped {
                                0
                            } else {
                                lines.iter().map(|l| l.group).max().unwrap_or(0) + 1
                            };
                            for r in rows {
                                if let Some(l) = lines.get_mut(r) {
                                    l.group = new_grp;
                                }
                            }
                            self.doc.dirty = true;
                        }
                        self.sync_current_if_mirrored();
                    }
                }
                AppAction::AppendLine => {
                    self.state.editing_cell = None;
                    let side = self.state.table_mode.side();
                    let was_empty = self
                        .doc
                        .elements
                        .get(self.state.selected_elem)
                        .map(|e| e.lines(side).is_empty())
                        .unwrap_or(false);
                    let elem_type = self
                        .doc
                        .elements
                        .get(self.state.selected_elem)
                        .map(|e| e.element_type())
                        .unwrap_or(ElementType::BasicShape);
                    let has_base = element_has_base_line(elem_type);
                    let auto_shaping = element_auto_detects_shaping(elem_type);
                    self.push_undo("Çizgi ekle");
                    if let Some(pos) = append_line(&mut self.doc, self.state.selected_elem, side) {
                        if was_empty && pos == 0 {
                            let hdr = self.doc.header.clone();
                            let is_base_fn = self.doc.elements[self.state.selected_elem]
                                .lines(side)
                                .get(pos)
                                .map(|l| l.function == LineFunction::BaseLine)
                                .unwrap_or(false);
                            if is_base_fn {
                                if let Some(line) = self.doc.elements[self.state.selected_elem]
                                    .lines_mut(side)
                                    .get_mut(pos)
                                {
                                    line.rows = 0;
                                    line.stitches = if side == LineSide::Left { -80 } else { 80 };
                                    recalc_line_from_stitches_and_rows_for_side(line, &hdr, side);
                                }
                            } else if !has_base && auto_shaping {
                                self.maybe_apply_default_template_to_line(side, pos);
                            }
                        } else if pos > 0 && auto_shaping {
                            self.maybe_apply_default_template_to_line(side, pos);
                        }
                        self.sync_current_if_mirrored();
                        auto_sync_closing_lines(&mut self.doc);
                        self.state.select_single_row(pos);
                        self.state.focused_cell = Some((pos, if was_empty && has_base { 3 } else { 2 }));
                    }
                }
                AppAction::InsertLineBefore => {
                    self.state.editing_cell = None;
                    let side = self.state.table_mode.side();
                    let elem_type = self
                        .doc
                        .elements
                        .get(self.state.selected_elem)
                        .map(|e| e.element_type())
                        .unwrap_or(ElementType::BasicShape);
                    let has_base = element_has_base_line(elem_type);
                    let auto_shaping = element_auto_detects_shaping(elem_type);
                    let was_empty = self
                        .doc
                        .elements
                        .get(self.state.selected_elem)
                        .map(|e| e.lines(side).is_empty())
                        .unwrap_or(false);
                    let row = if has_base {
                        self.state.primary_row().unwrap_or(1).max(1)
                    } else {
                        self.state.primary_row().unwrap_or(0)
                    };
                    self.push_undo("Çizgi araya ekle");
                    if let Some(pos) =
                        insert_line_before(&mut self.doc, self.state.selected_elem, side, row)
                    {
                        if was_empty && pos == 0 {
                            let hdr = self.doc.header.clone();
                            let is_base_fn = self.doc.elements[self.state.selected_elem]
                                .lines(side)
                                .get(pos)
                                .map(|l| l.function == LineFunction::BaseLine)
                                .unwrap_or(false);
                            if is_base_fn {
                                if let Some(line) = self.doc.elements[self.state.selected_elem]
                                    .lines_mut(side)
                                    .get_mut(pos)
                                {
                                    line.rows = 0;
                                    line.stitches = if side == LineSide::Left { -80 } else { 80 };
                                    recalc_line_from_stitches_and_rows_for_side(line, &hdr, side);
                                }
                            } else if !has_base && auto_shaping {
                                self.maybe_apply_default_template_to_line(side, pos);
                            }
                        } else if (pos > 0 || !has_base) && auto_shaping {
                            self.maybe_apply_default_template_to_line(side, pos);
                        }
                        self.sync_current_if_mirrored();
                        auto_sync_closing_lines(&mut self.doc);
                        self.state.select_single_row(pos);
                        self.state.focused_cell = Some((pos, if was_empty && has_base { 3 } else { 2 }));
                    }
                }
                AppAction::QuickStartTemel => {
                    self.state.editing_cell = None;
                    let side = self.state.table_mode.side();
                    let has_base = self
                        .doc
                        .elements
                        .get(self.state.selected_elem)
                        .map(|e| element_has_base_line(e.element_type()))
                        .unwrap_or(false);
                    self.push_undo(if has_base { "Temel çizgi ekle" } else { "Çizgi ekle" });
                    if let Some(pos) = append_line(&mut self.doc, self.state.selected_elem, side) {
                        let hdr = self.doc.header.clone();
                        if let Some(line) = self.doc.elements[self.state.selected_elem]
                            .lines_mut(side)
                            .get_mut(pos)
                        {
                            line.function = if has_base {
                                LineFunction::BaseLine
                            } else {
                                LineFunction::None
                            };
                            line.rows = 0;
                            line.stitches = if has_base {
                                if side == LineSide::Left { -100 } else { 100 }
                            } else {
                                0
                            };
                            recalc_line_from_stitches_and_rows_for_side(line, &hdr, side);
                        }
                        if !has_base {
                            self.maybe_apply_default_template_to_line(side, pos);
                        }
                        self.sync_current_if_mirrored();
                        auto_sync_closing_lines(&mut self.doc);
                        self.state.select_single_row(pos);
                        self.state.focused_cell = Some((pos, 3));
                        self.state.set_status(
                            if has_base {
                                tr_en("Temel çizgi eklendi.", "Base line added.")
                            } else {
                                tr_en("Başlangıç çizgisi eklendi.", "Start line added.")
                            },
                            false,
                        );
                    }
                }
                AppAction::CopySelectedLines => {
                    let side = self.state.table_mode.side();
                    let mut copied = Vec::new();
                    let mut rows = self.state.selected_rows.clone();
                    rows.sort_unstable();
                    for r in rows {
                        if let Some(l) = copy_line(&self.doc, self.state.selected_elem, side, r) {
                            copied.push(l);
                        }
                    }
                    if !copied.is_empty() {
                        let n = copied.len();
                        let is_mm = self.doc.header.input_format == InputFormat::Mm;
                        let elem_type = self
                            .doc
                            .elements
                            .get(self.state.selected_elem)
                            .map(|e| e.element_type())
                            .unwrap_or(stoll_kalip_editoru::model::ElementType::BasicShape);
                        let x_sign = crate::ui::grid_table::knitting_x_sign(
                            self.state.sign_mode,
                            side,
                            elem_type,
                        );
                        let clip_text: String = copied
                            .iter()
                            .map(|l| {
                                if is_mm {
                                    format!("{:.2}\t{:.2}", l.height_mm, l.width_mm * x_sign as f64)
                                } else {
                                    format!("{}\t{}", l.rows, l.stitches * x_sign)
                                }
                            })
                            .collect::<Vec<_>>()
                            .join("\n");
                        if !stoll_kalip_editoru::win_clipboard::write_lines_to_clipboard(
                            &clip_text,
                            side,
                            &copied,
                            &self.doc.header.external_local_modules,
                        ) {
                            ctx.copy_text(clip_text.clone());
                        }
                        self.state.last_copied_clipboard_text = Some(clip_text);
                        self.state.copied_lines = copied;
                        self.state.copied_lines_side = side;
                        self.state.set_status(
                            if is_en() {
                                format!("{n} line(s) copied.")
                            } else {
                                format!("{n} çizgi kopyalandı.")
                            },
                            false,
                        );
                    }
                }
                AppAction::PasteReplaceLines => {
                    if let Some((_src_side, src, ext_mods)) = self.resolve_paste_lines() {
                        self.state.editing_cell = None;
                        let side = self.state.table_mode.side();
                        let min_sel = self
                            .state
                            .selected_rows
                            .iter()
                            .copied()
                            .min()
                            .or_else(|| self.state.primary_row())
                            .unwrap_or(0);
                        let base_protected = self
                            .doc
                            .elements
                            .get(self.state.selected_elem)
                            .map(|el| {
                                el.is_base_line_row(side, min_sel)
                                    && src
                                        .first()
                                        .map(|l| l.function != LineFunction::BaseLine)
                                        .unwrap_or(true)
                            })
                            .unwrap_or(false);
                        let start_r = if base_protected { min_sel.max(1) } else { min_sel };
                        let closing_idx = self
                            .doc
                            .elements
                            .get(self.state.selected_elem)
                            .and_then(|el| {
                                stoll_kalip_editoru::math::closing_line_index(el, side)
                            });
                        let snapshot = self.doc.clone();
                        let mut pasted = 0usize;
                        for (i, line) in src.iter().enumerate() {
                            if closing_idx == Some(start_r + i) {
                                continue;
                            }
                            if paste_line(
                                &mut self.doc,
                                self.state.selected_elem,
                                side,
                                start_r + i,
                                line,
                            ) {
                                pasted += 1;
                            }
                        }
                        if pasted > 0 {
                            self.merge_external_local_modules(&ext_mods);
                            self.undo.push("Çizgi üzerine yapıştır", &snapshot);
                            self.sync_current_if_mirrored();
                            auto_sync_closing_lines(&mut self.doc);
                            self.state.selected_rows = (start_r..start_r + pasted).collect();
                            self.state.row_select_anchor = Some(start_r);
                            self.state.focused_cell = Some((start_r, 2));
                            self.state.set_status(
                                if is_en() {
                                    format!("{pasted} line(s) pasted over.")
                                } else {
                                    format!("{pasted} çizgi üzerine yapıştırıldı.")
                                },
                                false,
                            );
                        }
                    }
                }
                AppAction::PasteInsertLines => {
                    if let Some((_src_side, src, ext_mods)) = self.resolve_paste_lines() {
                        self.state.editing_cell = None;
                        let side = self.state.table_mode.side();
                        let min_sel = self
                            .state
                            .selected_rows
                            .iter()
                            .copied()
                            .min()
                            .or_else(|| self.state.primary_row())
                            .unwrap_or(1);
                        let preserve_temel = self.state.selected_elem == 0
                            && self
                                .doc
                                .elements
                                .get(self.state.selected_elem)
                                .and_then(|e| e.lines(side).first())
                                .map(|l| l.function == LineFunction::BaseLine)
                                .unwrap_or(false);
                        let row = if preserve_temel { min_sel.max(1) } else { min_sel };
                        self.push_undo("Çizgi ekle ve yapıştır");
                        self.merge_external_local_modules(&ext_mods);
                        let mut inserted = 0usize;
                        for (i, line) in src.iter().enumerate() {
                            if paste_insert_line(
                                &mut self.doc,
                                self.state.selected_elem,
                                side,
                                row + i,
                                line,
                            )
                            .is_some()
                            {
                                inserted += 1;
                            }
                        }
                        self.sync_current_if_mirrored();
                        auto_sync_closing_lines(&mut self.doc);
                        if inserted > 0 {
                            self.state.selected_rows = (row..row + inserted).collect();
                            self.state.row_select_anchor = Some(row);
                            self.state.focused_cell = Some((row, 2));
                            self.state.set_status(
                                if is_en() {
                                    format!("{inserted} line(s) inserted (pasted).")
                                } else {
                                    format!("{inserted} çizgi araya eklendi (yapıştırıldı).")
                                },
                                false,
                            );
                        }
                    }
                }
                AppAction::PasteInsertLinesSymmetric => {
                    if let Some((src_side, src, ext_mods)) = self.resolve_paste_lines() {
                        self.state.editing_cell = None;
                        let side = self.state.table_mode.side();
                        let min_sel = self
                            .state
                            .selected_rows
                            .iter()
                            .copied()
                            .min()
                            .or_else(|| self.state.primary_row())
                            .unwrap_or(1);
                        let preserve_temel = self.state.selected_elem == 0
                            && self
                                .doc
                                .elements
                                .get(self.state.selected_elem)
                                .and_then(|e| e.lines(side).first())
                                .map(|l| l.function == LineFunction::BaseLine)
                                .unwrap_or(false);
                        let row = if preserve_temel { min_sel.max(1) } else { min_sel };
                        let same_side = src_side == side;
                        self.push_undo("Simetrik ekle+yapıştır");
                        self.merge_external_local_modules(&ext_mods);
                        let mut inserted = 0usize;
                        for (i, line) in src.iter().enumerate() {
                            let sym = mirror_line_for_paste(line, same_side);
                            if paste_insert_line(
                                &mut self.doc,
                                self.state.selected_elem,
                                side,
                                row + i,
                                &sym,
                            )
                            .is_some()
                            {
                                inserted += 1;
                            }
                        }
                        self.sync_current_if_mirrored();
                        auto_sync_closing_lines(&mut self.doc);
                        if inserted > 0 {
                            self.state.selected_rows = (row..row + inserted).collect();
                            self.state.row_select_anchor = Some(row);
                            self.state.focused_cell = Some((row, 2));
                            self.state.set_status(
                                if is_en() {
                                    format!("{inserted} line(s) inserted symmetrically.")
                                } else {
                                    format!("{inserted} çizgi simetrik eklendi (yapıştırıldı).")
                                },
                                false,
                            );
                        }
                    }
                }
                AppAction::PasteReplaceLinesSymmetric => {
                    if let Some((src_side, src, ext_mods)) = self.resolve_paste_lines() {
                        self.state.editing_cell = None;
                        let side = self.state.table_mode.side();
                        let min_sel = self
                            .state
                            .selected_rows
                            .iter()
                            .copied()
                            .min()
                            .or_else(|| self.state.primary_row())
                            .unwrap_or(0);
                        let same_side = src_side == side;
                        let base_protected = self
                            .doc
                            .elements
                            .get(self.state.selected_elem)
                            .map(|el| {
                                el.is_base_line_row(side, min_sel)
                                    && src
                                        .first()
                                        .map(|l| l.function != LineFunction::BaseLine)
                                        .unwrap_or(true)
                            })
                            .unwrap_or(false);
                        let start_r = if base_protected { min_sel.max(1) } else { min_sel };
                        let closing_idx = self
                            .doc
                            .elements
                            .get(self.state.selected_elem)
                            .and_then(|el| {
                                stoll_kalip_editoru::math::closing_line_index(el, side)
                            });
                        let snapshot = self.doc.clone();
                        let mut pasted = 0usize;
                        for (i, line) in src.iter().enumerate() {
                            if closing_idx == Some(start_r + i) {
                                continue;
                            }
                            let sym = mirror_line_for_paste(line, same_side);
                            if paste_line(
                                &mut self.doc,
                                self.state.selected_elem,
                                side,
                                start_r + i,
                                &sym,
                            ) {
                                pasted += 1;
                            }
                        }
                        if pasted > 0 {
                            self.merge_external_local_modules(&ext_mods);
                            self.undo.push("Simetrik üzerine yapıştır", &snapshot);
                            self.sync_current_if_mirrored();
                            auto_sync_closing_lines(&mut self.doc);
                            self.state.selected_rows = (start_r..start_r + pasted).collect();
                            self.state.row_select_anchor = Some(start_r);
                            self.state.focused_cell = Some((start_r, 2));
                            self.state.set_status(
                                if is_en() {
                                    format!("{pasted} line(s) pasted over symmetrically.")
                                } else {
                                    format!("{pasted} çizgi simetrik üzerine yapıştırıldı.")
                                },
                                false,
                            );
                        }
                    }
                }
                AppAction::PasteFadeOutOnly => {
                    if let Some((_src_side, src, ext_mods)) = self.resolve_paste_lines() {
                        if !src.iter().any(|l| l.fade_out.is_some()) {
                            self.state.set_status(
                                tr_en(
                                    "Kopyalanan satırda kenar örgü tanımı yok.",
                                    "Copied line has no edge structure.",
                                ),
                                true,
                            );
                        } else {
                            self.state.editing_cell = None;
                            let side = self.state.table_mode.side();
                            let mut target_rows = self.state.selected_rows.clone();
                            target_rows.sort_unstable();
                            target_rows.dedup();
                            if target_rows.is_empty() {
                                if let Some(pr) = self.state.primary_row() {
                                    target_rows.push(pr);
                                }
                            }
                            let snapshot = self.doc.clone();
                            let mut applied = 0usize;
                            let one_to_one = src.len() == target_rows.len();
                            if let Some(el) = self.doc.elements.get_mut(self.state.selected_elem) {
                                let closing_idx =
                                    stoll_kalip_editoru::math::closing_line_index(el, side);
                                for (idx, &r) in target_rows.iter().enumerate() {
                                    if el.is_base_line_row(side, r) || closing_idx == Some(r) {
                                        continue;
                                    }
                                    let src_line_ref = if one_to_one {
                                        Some(&src[idx])
                                    } else {
                                        src.iter().find(|l| l.fade_out.is_some())
                                    };
                                    let Some(mut fo) = src_line_ref.and_then(|l| l.fade_out.clone()) else {
                                        continue;
                                    };
                                    let src_is_dbl = src_line_ref
                                        .is_some_and(stoll_kalip_editoru::math::is_doubling_line);
                                    if src_is_dbl && fo.offset_x > 0 {
                                        fo.offset_x = 0;
                                    }
                                    if let Some(line) = el.lines_mut(side).get_mut(r) {
                                        let preserved_dbl_ox = if stoll_kalip_editoru::math::can_use_doubling_margins(line) {
                                            line.fade_out
                                                .as_ref()
                                                .map(|f| f.offset_x)
                                                .filter(|&ox| ox > 0)
                                        } else {
                                            None
                                        };
                                        if let Some(ox) = preserved_dbl_ox {
                                            fo.offset_x = ox;
                                        } else if fo.offset_x > 0
                                            && (src_is_dbl
                                                || stoll_kalip_editoru::math::is_doubling_line(line))
                                        {
                                            // Never leak stale positive offset_x into a doubling target
                                            // that has no margins of its own, nor from a doubling source.
                                            fo.offset_x = 0;
                                        }
                                        line.fade_out = Some(fo);
                                        line.ensure_child_slot(KanteChildSlot::FadeOut);
                                        stoll_kalip_editoru::math::sync_curve_fade_out_width(line);
                                        applied += 1;
                                    }
                                }
                            }
                            if applied > 0 {
                                self.merge_external_local_modules(&ext_mods);
                                self.undo.push(
                                    tr_en(
                                        "Sadece kenar örgüyü yapıştır",
                                        "Paste edge structure only",
                                    ),
                                    &snapshot,
                                );
                                self.sync_current_if_mirrored();
                                self.doc.dirty = true;
                                self.state.set_status(
                                    if is_en() {
                                        format!("Edge structure pasted to {applied} line(s).")
                                    } else {
                                        format!("{applied} satıra kenar örgü yapıştırıldı.")
                                    },
                                    false,
                                );
                            }
                        }
                    }
                }
                AppAction::ImportExternalTable => {
                    self.state.external_import_open = true;
                }
                AppAction::DeleteSelectedMarker => {
                    let side = self.state.table_mode.side();
                    let mut rows = self.state.selected_rows.clone();
                    rows.sort_unstable();
                    rows.dedup();
                    if !rows.is_empty() {
                        self.push_undo("İşaret sil");
                        if let Some(el) = self.doc.elements.get_mut(self.state.selected_elem) {
                            let pts = match side {
                                LineSide::Left => &mut el.left_points,
                                LineSide::Right => &mut el.right_points,
                            };
                            for r in rows.into_iter().rev() {
                                if r < pts.len() {
                                    pts.remove(r);
                                }
                            }
                            renumber_points(pts);
                            let new_len = pts.len();
                            if new_len > 0 {
                                let next = self.state.primary_row().unwrap_or(0).min(new_len - 1);
                                self.state.select_single_row(next);
                                self.state.focused_cell = Some((next, 1));
                            } else {
                                self.state.selected_rows.clear();
                                self.state.focused_cell = None;
                            }
                            self.doc.dirty = true;
                        }
                        self.sync_current_if_mirrored();
                    }
                }
                AppAction::ToggleGroupSelectedMarkers => {
                    let side = self.state.table_mode.side();
                    let rows = self.state.selected_rows.clone();
                    if !rows.is_empty() {
                        self.push_undo("İşaret grupla");
                        if let Some(el) = self.doc.elements.get_mut(self.state.selected_elem) {
                            let pts = match side {
                                LineSide::Left => &mut el.left_points,
                                LineSide::Right => &mut el.right_points,
                            };
                            let any_grouped = rows
                                .iter()
                                .filter_map(|&r| pts.get(r))
                                .any(|p| p.gruppe_tag_id > 0);
                            let new_grp = if any_grouped {
                                0
                            } else {
                                pts.iter().map(|p| p.gruppe_tag_id).max().unwrap_or(0) + 1
                            };
                            for r in rows {
                                if let Some(p) = pts.get_mut(r) {
                                    p.gruppe_tag_id = new_grp;
                                }
                            }
                            self.doc.dirty = true;
                        }
                        self.sync_current_if_mirrored();
                    }
                }
                AppAction::AppendMarker | AppAction::InsertMarkerBefore => {
                    let side = self.state.table_mode.side();
                    if self.state.selected_elem < self.doc.elements.len() {
                        self.push_undo("İşaret ekle");
                        let pt_tag_id = self.doc.next_point_tag_id();
                        let el = &mut self.doc.elements[self.state.selected_elem];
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
                        let new_pt = PointEntry {
                            index: (pts.len() + 1) as i32,
                            punkt_tag_id: pt_tag_id,
                            punkt_art_tag_id: 0,
                            ..PointEntry::default()
                        };
                        let pos = if matches!(action, AppAction::InsertMarkerBefore) {
                            self.state.primary_row().unwrap_or(0).min(pts.len())
                        } else {
                            pts.len()
                        };
                        pts.insert(pos, new_pt);
                        renumber_points(pts);
                        self.state.select_single_row(pos);
                        self.state.focused_cell = Some((pos, 1));
                        self.doc.dirty = true;
                        self.sync_current_if_mirrored();
                    }
                }
                AppAction::OpenMultiplyMarkers => {
                    self.state.point_multiply_req = Some(PointMultiplyRequest {
                        elem_idx: self.state.selected_elem,
                        side: self.state.table_mode.side(),
                        marker_idx: self.state.primary_row().unwrap_or(0),
                    });
                }
                AppAction::CopySelectedMarkers => {
                    let side = self.state.table_mode.side();
                    let copied = copy_markers(
                        &self.doc,
                        self.state.selected_elem,
                        side,
                        &self.state.selected_rows,
                    );
                    if !copied.is_empty() {
                        let n = copied.len();
                        let clip_text: String = copied
                            .iter()
                            .map(|p| format!("M:{}:{}", p.index, p.punkt_art_tag_id))
                            .collect::<Vec<_>>()
                            .join("\n");
                        ctx.copy_text(clip_text.clone());
                        self.state.last_copied_clipboard_text = Some(clip_text);
                        self.state.copied_markers = copied;
                        self.state.set_status(
                            if is_en() {
                                format!("{n} marker(s) copied.")
                            } else {
                                format!("{n} işaret kopyalandı.")
                            },
                            false,
                        );
                    }
                }
                AppAction::PasteReplaceMarkers => {
                    if !self.state.copied_markers.is_empty() {
                        self.state.editing_cell = None;
                        let side = self.state.table_mode.side();
                        let start_r = self
                            .state
                            .selected_rows
                            .iter()
                            .copied()
                            .min()
                            .or_else(|| self.state.primary_row())
                            .unwrap_or(0);
                        let src = self.state.copied_markers.clone();
                        self.push_undo("İşaret yapıştır");
                        let n = paste_replace_markers(
                            &mut self.doc,
                            self.state.selected_elem,
                            side,
                            start_r,
                            &src,
                        );
                        if n > 0 {
                            self.sync_current_if_mirrored();
                            self.state.selected_rows = (start_r..start_r + n).collect();
                            self.state.row_select_anchor = Some(start_r);
                            self.state.focused_cell = Some((start_r, 1));
                        }
                        self.state.set_status(
                            if is_en() {
                                format!("{n} marker(s) pasted over.")
                            } else {
                                format!("{n} işaret üzerine yapıştırıldı.")
                            },
                            false,
                        );
                    }
                }
                AppAction::PasteInsertMarkers => {
                    if !self.state.copied_markers.is_empty() {
                        self.state.editing_cell = None;
                        let side = self.state.table_mode.side();
                        let row = self
                            .state
                            .selected_rows
                            .iter()
                            .copied()
                            .min()
                            .or_else(|| self.state.primary_row())
                            .unwrap_or(0);
                        let src = self.state.copied_markers.clone();
                        self.push_undo("İşaret ekle ve yapıştır");
                        let n = paste_insert_markers(
                            &mut self.doc,
                            self.state.selected_elem,
                            side,
                            row,
                            &src,
                        );
                        if n > 0 {
                            self.sync_current_if_mirrored();
                            self.state.selected_rows = (row..row + n).collect();
                            self.state.row_select_anchor = Some(row);
                            self.state.focused_cell = Some((row, 1));
                        }
                        self.state.set_status(
                            if is_en() {
                                format!("{n} marker(s) inserted.")
                            } else {
                                format!("{n} işaret araya eklendi.")
                            },
                            false,
                        );
                    }
                }
                AppAction::OpenLineProps {
                    line_idx,
                    initial_tab,
                } => {
                    self.state.line_props_req = Some(LinePropsRequest {
                        elem_idx: self.state.selected_elem,
                        side: self.state.table_mode.side(),
                        line_idx,
                        initial_tab,
                    });
                }
                AppAction::OpenCurveEditor { line_idx } => {
                    self.state.curve_editor_req = Some(CurveEditorRequest {
                        elem_idx: self.state.selected_elem,
                        side: self.state.table_mode.side(),
                        line_idx,
                    });
                }
                AppAction::AddClosingLine => {
                    self.state.editing_cell = None;
                    let side = self.state.table_mode.side();
                    let snap = self.doc.clone();
                    if ensure_closing_line_for_side(&mut self.doc, self.state.selected_elem, side) {
                        self.undo.push("Bitiş çizgisi", &snap);
                        self.sync_current_if_mirrored();
                        if let Some(el) = self.doc.elements.get(self.state.selected_elem) {
                            let last = el.lines(side).len().saturating_sub(1);
                            self.state.select_single_row(last);
                            self.state.focused_cell = Some((last, 3));
                        }
                        self.state.set_status(
                            tr_en(
                                "Bitiş (kapanış) çizgisi güncellendi.",
                                "End (closing) line updated.",
                            ),
                            false,
                        );
                    } else {
                        self.state.set_status(
                            tr_en(
                                "Kalıp zaten kapalı veya boy henüz 0.",
                                "Shape is already closed or height is still 0.",
                            ),
                            false,
                        );
                    }
                }
                AppAction::ApplyDirectivesLive => {
                    self.state.editing_cell = None;
                    let side = self.state.table_mode.side();
                    let snap = self.doc.clone();
                    let modified = apply_directives_to_lines(
                        &mut self.doc,
                        self.state.selected_elem,
                        side,
                        &self.state.selected_rows,
                        self.state.directive_narrowing,
                        self.state.directive_widening,
                        self.state.directive_height,
                    );
                    if modified > 0 {
                        self.undo.push(tr_en("Yönergeler", "Directives"), &snap);
                        auto_sync_closing_lines(&mut self.doc);
                        self.state.set_status(
                            if is_en() {
                                format!(
                                    "Directives applied ({} rows — Narrowing: {}, Widening: {}, Height: {}).",
                                    modified,
                                    self.state.directive_narrowing,
                                    self.state.directive_widening,
                                    self.state.directive_height
                                )
                            } else {
                                format!(
                                    "Yönergeler uygulandı ({} satır — Reglan: {}, Artırma: {}, Boy: {}).",
                                    modified,
                                    self.state.directive_narrowing,
                                    self.state.directive_widening,
                                    self.state.directive_height
                                )
                            },
                            false,
                        );
                    }
                }
                AppAction::ApplyStandardPreset => {
                    let presets = self.catalog.presets(self.state.preset_is_user);
                    if let Some(preset) = presets.get(self.state.selected_preset_idx).cloned() {
                        let side = self.state.table_mode.side();
                        let copy_comment = self.state.preset_name_as_comment;
                        let target_rows: Vec<usize> = self
                            .doc
                            .elements
                            .get(self.state.selected_elem)
                            .map(|el| {
                                let closing_idx =
                                    stoll_kalip_editoru::math::closing_line_index(el, side);
                                self.state
                                    .selected_rows
                                    .iter()
                                    .copied()
                                    .filter(|&r| {
                                        r < el.lines(side).len()
                                            && !el.is_base_line_row(side, r)
                                            && closing_idx != Some(r)
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        if target_rows.is_empty() {
                            self.state.set_status(
                                tr_en(
                                    "Şablon uygulamak için temel/bitiş dışında en az bir satır seçin.",
                                    "Select at least one row (other than base/end) to apply a template.",
                                ),
                                true,
                            );
                        } else {
                            self.push_undo(tr_en(
                                "Standart özellikler devir al",
                                "Apply standard attributes",
                            ));
                            let elem_idx = self.state.selected_elem;
                            if let Some(el) = self.doc.elements.get_mut(elem_idx) {
                                let lines = el.lines_mut(side);
                                for &r in &target_rows {
                                    if let Some(target) = lines.get_mut(r) {
                                        apply_standard_preset_to_line(target, &preset.template_line);
                                        if copy_comment && !preset.template_line.comment.is_empty() {
                                            target.comment = preset.template_line.comment.clone();
                                        }
                                    }
                                }
                                self.doc.dirty = true;
                            }
                            if !preset.template_line.points.is_empty() {
                                for r in target_rows {
                                    refresh_line_point_tag_ids(&mut self.doc, elem_idx, side, r);
                                }
                            }
                            self.sync_current_if_mirrored();
                            auto_sync_closing_lines(&mut self.doc);
                            self.state.set_status(
                                format!(
                                    "{}: {}",
                                    tr_en("Standart özellik uygulandı", "Standard attributes applied"),
                                    preset.display_name
                                ),
                                false,
                            );
                        }
                    }
                }
                AppAction::MirrorToggled(new_val) => {
                    self.state.editing_cell = None;
                    if new_val {
                        let has_right = self
                            .doc
                            .elements
                            .get(self.state.selected_elem)
                            .map(|el| !el.right_lines.is_empty())
                            .unwrap_or(false);
                        if has_right {
                            self.state.pending_mirror_confirm = true;
                        } else {
                            self.apply_mirror_toggle(true);
                        }
                    } else {
                        self.apply_mirror_toggle(false);
                    }
                }
                AppAction::DensityChanged => {
                    self.state.editing_cell = None;
                    self.push_undo("İlmek yoğunluğu");
                    recalc_document_for_density_change(&mut self.doc);
                    sync_all_mirrored_elements(&mut self.doc);
                    auto_sync_closing_lines(&mut self.doc);
                }
                AppAction::SetDensity {
                    density_x,
                    density_y,
                } => {
                    if self.compare.active {
                        self.compare.apply_density(density_x, density_y);
                        self.state.set_status(
                            tr_en(
                                "1 cm yoğunluk tüm karşılaştırma kalıplarına uygulandı.",
                                "1 cm density applied to all compared shapes.",
                            ),
                            false,
                        );
                    } else {
                        self.state.editing_cell = None;
                        self.push_undo(tr_en("İlmek yoğunluğu", "Stitch density"));
                        if let Some(dx) = density_x {
                            self.doc.header.density_x = dx;
                        }
                        if let Some(dy) = density_y {
                            self.doc.header.density_y = dy;
                        }
                        recalc_document_for_density_change(&mut self.doc);
                        sync_all_mirrored_elements(&mut self.doc);
                        auto_sync_closing_lines(&mut self.doc);
                        self.state.set_status(
                            tr_en("İlmek yoğunluğu güncellendi.", "Stitch density updated."),
                            false,
                        );
                    }
                }
                AppAction::CutTypeChanged => {
                    self.catalog
                        .reload_for_cut_type(ShapeCutType::from_id(self.doc.header.cut_type));
                    let max_p = self.catalog.presets(self.state.preset_is_user).len();
                    if max_p == 0 {
                        self.state.preset_is_user = false;
                    }
                    let cur_len = self.catalog.presets(self.state.preset_is_user).len();
                    self.state.selected_preset_idx =
                        self.state.selected_preset_idx.min(cur_len.saturating_sub(1));
                }
                AppAction::ShowPrintPreview => {
                    self.state.print_preview_open = true;
                }
                AppAction::PrintDocument => {
                    self.export_and_open_printable_html();
                }
                AppAction::ExportCsvTable => {
                    self.export_lines_csv();
                }
                AppAction::ShowHelp => {
                    self.state.help_open = true;
                }
                AppAction::ShowAbout => {
                    self.state.about_open = true;
                }
                AppAction::CheckForUpdates => {
                    let ctx_upd = ctx.clone();
                    spawn_update_check(Arc::clone(&self.update_status), move || {
                        ctx_upd.request_repaint();
                    });
                }
                AppAction::SetCurrentDensityAsDefault => {
                    let factor = (self.doc.header.density_base_mm / 10.0).max(0.1);
                    let dx_cm = self.doc.header.density_x / factor;
                    let dy_cm = self.doc.header.density_y / factor;
                    if !dx_cm.is_finite() || !dy_cm.is_finite() || dx_cm <= 0.0 || dy_cm <= 0.0 {
                        self.state.set_status(
                            tr_en(
                                "Önce geçerli bir 1 cm yoğunluk değeri girin.",
                                "Please enter a valid 1 cm density first.",
                            ),
                            true,
                        );
                    } else {
                        self.state.user_settings.default_density_x_per_cm = dx_cm.clamp(0.0, 50.0);
                        self.state.user_settings.default_density_y_per_cm = dy_cm.clamp(0.0, 50.0);
                        match self.state.user_settings.save() {
                            Ok(()) => self.state.set_status(
                                format!(
                                    "{} ({:.2} x {:.2}).",
                                    tr_en(
                                        "Varsayılan 1 cm yoğunluk kaydedildi",
                                        "Default 1 cm density saved"
                                    ),
                                    self.state.user_settings.default_density_x_per_cm,
                                    self.state.user_settings.default_density_y_per_cm
                                ),
                                false,
                            ),
                            Err(e) => self.state.set_status(e, true),
                        }
                    }
                }
                AppAction::LanguageChanged => {
                    stoll_kalip_editoru::i18n::set_language_preference(
                        self.state.user_settings.language,
                    );
                    if let Err(e) = self.state.user_settings.save() {
                        self.state.set_status(e, true);
                    }
                    self.catalog = StollCatalog::load_with_cached_root(
                        self.state.user_settings.custom_stoll_defaultform_path.as_deref(),
                        self.state.user_settings.cached_stoll_data_root.as_deref(),
                    );
                    self.catalog
                        .reload_for_cut_type(ShapeCutType::from_id(self.doc.header.cut_type));
                    self.last_title.clear();
                }
                AppAction::SaveUserSettings => {
                    self.state.user_settings.show_dimensions = self.state.show_dimensions;
                    self.state.user_settings.show_detail_columns = self.state.show_detail_columns;
                    self.state.user_settings.sign_mode_knitting =
                        self.state.sign_mode == SignMode::Knitting;
                    self.state.user_settings.default_template_is_user = self.state.preset_is_user;
                    self.state.user_settings.default_template_index = self.state.selected_preset_idx;
                    if let Err(e) = self.state.user_settings.save() {
                        self.state.set_status(e, true);
                    }
                }
                AppAction::SaveSelectedLineAsUserPreset => {
                    let side = self.state.table_mode.side();
                    let row_opt = self.state.primary_row();
                    let line_opt = row_opt.and_then(|r| {
                        self.doc
                            .elements
                            .get(self.state.selected_elem)
                            .and_then(|e| e.lines(side).get(r))
                            .cloned()
                    });
                    if let Some(line) = line_opt {
                        match self
                            .catalog
                            .save_line_as_user_preset(&self.state.preset_save_name, &line)
                        {
                            Ok(new_idx) => {
                                self.state.preset_is_user = true;
                                self.state.selected_preset_idx = new_idx;
                                self.state.user_settings.default_template_is_user = true;
                                self.state.user_settings.default_template_index = new_idx;
                                self.state.preset_save_name.clear();
                                let _ = self.state.user_settings.save();
                                let saved_to = self.catalog.active_user_template_shp_path();
                                self.state.set_status(
                                    format!(
                                        "{}: {}",
                                        tr_en("Özel şablon kaydedildi", "Custom template saved"),
                                        saved_to.display()
                                    ),
                                    false,
                                );
                            }
                            Err(e) => self.state.set_status(e, true),
                        }
                    } else {
                        self.state.set_status(
                            tr_en(
                                "Önce şablon olarak kaydedilecek bir satır seçin.",
                                "Select a row to save as a template first.",
                            ),
                            true,
                        );
                    }
                }
                AppAction::DeleteSelectedUserPreset => {
                    if self.state.preset_is_user {
                        let idx = self.state.selected_preset_idx;
                        match self.catalog.delete_user_preset(idx) {
                            Ok(()) => {
                                if self.catalog.user_presets.is_empty() {
                                    self.state.preset_is_user = false;
                                    self.state.selected_preset_idx = 0;
                                } else {
                                    self.state.selected_preset_idx =
                                        idx.min(self.catalog.user_presets.len() - 1);
                                }
                                self.state.user_settings.default_template_is_user =
                                    self.state.preset_is_user;
                                self.state.user_settings.default_template_index =
                                    self.state.selected_preset_idx;
                                let _ = self.state.user_settings.save();
                                self.state.set_status(
                                    tr_en("Özel şablon silindi.", "Custom template deleted."),
                                    false,
                                );
                            }
                            Err(e) => self.state.set_status(e, true),
                        }
                    }
                }
                AppAction::ExportSettingsBundle => {
                    let _topmost_guard =
                        stoll_kalip_editoru::catalog::suspend_topmost_for_native_dialog();
                    if let Some(path) = rfd::FileDialog::new()
                        .set_file_name("kalipeditor_ayarlar.kalipcfg")
                        .add_filter(
                            tr_en(
                                "Kalıp Editörü Ayarları (*.kalipcfg)",
                                "Shape Editor Settings (*.kalipcfg)",
                            ),
                            &["kalipcfg"],
                        )
                        .save_file()
                    {
                        let tpl_path = self.catalog.active_user_template_shp_path();
                        match export_settings_bundle_with_template_path(
                            &self.state.user_settings,
                            &tpl_path,
                            &path,
                        ) {
                            Ok(()) => self.state.set_status(
                                format!(
                                    "{}: {}",
                                    tr_en("Ayarlar dışa aktarıldı", "Settings exported"),
                                    path.display()
                                ),
                                false,
                            ),
                            Err(e) => self.state.set_status(e, true),
                        }
                    }
                }
                AppAction::ImportSettingsBundle => {
                    let _topmost_guard =
                        stoll_kalip_editoru::catalog::suspend_topmost_for_native_dialog();
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter(
                            tr_en(
                                "Kalıp Editörü Ayarları (*.kalipcfg)",
                                "Shape Editor Settings (*.kalipcfg)",
                            ),
                            &["kalipcfg"],
                        )
                        .pick_file()
                    {
                        let import_res = import_settings_bundle(&path);
                        match import_res {
                            Ok((loaded, tpl_imported)) => {
                                self.state.show_dimensions = loaded.show_dimensions;
                                self.state.show_detail_columns = loaded.show_detail_columns;
                                self.state.sign_mode = if loaded.sign_mode_knitting {
                                    SignMode::Knitting
                                } else {
                                    SignMode::Cartesian
                                };
                                self.state.preset_is_user = loaded.default_template_is_user;
                                self.state.selected_preset_idx = loaded.default_template_index;
                                self.state.user_settings = loaded.clone();
                                stoll_kalip_editoru::i18n::set_language_preference(loaded.language);
                                crate::ui::theme::set_classic_theme(
                                    loaded.ui_theme == stoll_kalip_editoru::catalog::UiTheme::StollClassic,
                                );
                                crate::ui::theme::apply_win32_theme(ctx);
                                self.last_title.clear();
                                self.catalog.custom_stoll_defaultform_path =
                                    loaded.custom_stoll_defaultform_path;
                                self.catalog.reload_for_cut_type(ShapeCutType::from_id(
                                    self.doc.header.cut_type,
                                ));
                                let max_p = self.catalog.presets(self.state.preset_is_user).len();
                                if max_p == 0 {
                                    self.state.preset_is_user = false;
                                    self.state.selected_preset_idx = self
                                        .state
                                        .selected_preset_idx
                                        .min(self.catalog.presets(false).len().saturating_sub(1));
                                } else if self.state.selected_preset_idx >= max_p {
                                    self.state.selected_preset_idx = max_p - 1;
                                }
                                let msg = if tpl_imported {
                                    format!(
                                        "{}: {}",
                                        tr_en(
                                            "Ayarlar ve özel şablonlar içe aktarıldı",
                                            "Settings and custom templates imported"
                                        ),
                                        path.display()
                                    )
                                } else {
                                    format!(
                                        "{}: {}",
                                        tr_en("Ayarlar içe aktarıldı", "Settings imported"),
                                        path.display()
                                    )
                                };
                                self.state.set_status(msg, false);
                            }
                            Err(e) => self.state.set_status(e, true),
                        }
                    }
                }
            }
        }
    }

    fn maybe_apply_default_template_to_line(&mut self, side: LineSide, pos: usize) {
        if !self.state.user_settings.auto_apply_default_template {
            return;
        }
        let presets = self.catalog.presets(self.state.preset_is_user);
        let Some(preset) = presets.get(self.state.selected_preset_idx).cloned() else {
            return;
        };
        let copy_comment = self.state.preset_name_as_comment;
        let elem_idx = self.state.selected_elem;
        let mut applied = false;
        if let Some(el) = self.doc.elements.get_mut(elem_idx) {
            if !element_auto_detects_shaping(el.element_type()) {
                return;
            }
            if let Some(target) = el.lines_mut(side).get_mut(pos) {
                let is_closing = target.rows == 0 && target.default_widening == 1;
                if target.function != LineFunction::BaseLine && !is_closing {
                    apply_standard_preset_to_line(target, &preset.template_line);
                    if copy_comment && !preset.template_line.comment.is_empty() {
                        target.comment = preset.template_line.comment.clone();
                    }
                    applied = true;
                }
            }
        }
        if applied && !preset.template_line.points.is_empty() {
            refresh_line_point_tag_ids(&mut self.doc, elem_idx, side, pos);
        }
    }

    fn apply_mirror_toggle(&mut self, new_val: bool) {
        self.push_undo("Aynalama");
        let idx = self.state.selected_elem;
        if !new_val {
            // Initialize right side from mirrored left before turning mirroring off (`MAIN-13`)
            let need_init = self
                .doc
                .elements
                .get(idx)
                .map(|el| el.right_lines.is_empty() && !el.left_lines.is_empty())
                .unwrap_or(false);
            if need_init {
                if let Some(el) = self.doc.elements.get_mut(idx) {
                    el.mirrored = true;
                }
                sync_mirrored_right_lines(&mut self.doc, idx);
            }
            if let Some(el) = self.doc.elements.get_mut(idx) {
                el.mirrored = false;
            }
            self.state.right_panel_collapsed = false;
        } else {
            if let Some(el) = self.doc.elements.get_mut(idx) {
                el.mirrored = true;
            }
            sync_mirrored_right_lines(&mut self.doc, idx);
            self.state.active_table_side = LineSide::Left;
            self.state.right_panel_collapsed = true;
            if self.state.table_mode == TableMode::RightLines {
                self.state.table_mode = TableMode::LeftLines;
            } else if self.state.table_mode == TableMode::RightMarkers {
                self.state.table_mode = TableMode::LeftMarkers;
            }
        }
        self.doc.dirty = true;
    }

    fn clamp_selection_after_doc_change(&mut self) {
        if self.doc.elements.is_empty() {
            self.state.selected_elem = 0;
            self.state.selected_rows.clear();
            self.state.focused_cell = None;
            return;
        }
        if self.state.selected_elem >= self.doc.elements.len() {
            self.state.selected_elem = self.doc.elements.len() - 1;
        }
        let el = &self.doc.elements[self.state.selected_elem];
        if el.mirrored && self.state.active_table_side == LineSide::Right {
            self.state.active_table_side = LineSide::Left;
            self.state.table_mode = if self.state.table_mode.is_markers() {
                TableMode::LeftMarkers
            } else {
                TableMode::LeftLines
            };
        }
        let side = self.state.table_mode.side();
        let len = if self.state.table_mode.is_markers() {
            match side {
                LineSide::Left => el.left_points.len(),
                LineSide::Right => el.right_points.len(),
            }
        } else {
            el.lines(side).len()
        };
        self.state.selected_rows.retain(|&r| r < len);
        if self.state.selected_rows.is_empty() && len > 0 {
            self.state.select_single_row(0);
        }
        if let Some((r, c)) = self.state.focused_cell {
            if len == 0 {
                self.state.focused_cell = None;
            } else if r >= len {
                self.state.focused_cell = Some((len - 1, c));
            }
        }
    }

    fn do_new_file(&mut self) {
        let mut new_doc = FormDocument::new_default_template();
        new_doc.header.density_x = self.state.user_settings.density_x_per_100mm();
        new_doc.header.density_y = self.state.user_settings.density_y_per_100mm();
        if self.is_active_doc_blank_clean() {
            self.doc = new_doc;
            self.catalog
                .reload_for_cut_type(ShapeCutType::from_id(self.doc.header.cut_type));
            self.undo.clear();
            self.cached_geom = None;
            self.cad_canvas.clear_drag();
            self.reset_document_ui_state();
        } else {
            self.push_and_activate_new_slot(new_doc);
        }
        self.state.selected_rows.clear();
        self.state.focused_cell = None;
        self.state.set_status(
            tr_en("Yeni kalıp oluşturuldu.", "New shape created."),
            false,
        );
    }

    fn prompt_import_dxf(&mut self) {
        let _topmost_guard = stoll_kalip_editoru::catalog::suspend_topmost_for_native_dialog();
        if let Some(p) = rfd::FileDialog::new()
            .add_filter(
                tr_en("DXF 2D Kontur (*.dxf)", "DXF 2D Contour (*.dxf)"),
                &["dxf"],
            )
            .pick_file()
        {
            match import_dxf_file(&p) {
                Ok(loaded) => {
                    if self.is_active_doc_blank_clean() {
                        self.catalog
                            .reload_for_cut_type(ShapeCutType::from_id(loaded.header.cut_type));
                        self.doc = loaded;
                        self.undo.clear();
                        self.cached_geom = None;
                        self.cad_canvas.clear_drag();
                        self.reset_document_ui_state();
                    } else {
                        self.push_and_activate_new_slot(loaded);
                        self.sort_open_docs_by_name();
                    }
                    self.state.set_status(
                        format!("{}: {}", tr_en("DXF içe aktarıldı", "DXF imported"), p.display()),
                        false,
                    );
                }
                Err(e) => {
                    self.state
                        .set_status(format!("{}: {e}", tr_en("DXF hatası", "DXF error")), true);
                }
            }
        }
    }

    fn prompt_open_dialog(&mut self, filter_label: &str, exts: &[&str]) {
        let _topmost_guard = stoll_kalip_editoru::catalog::suspend_topmost_for_native_dialog();
        let mut dlg = rfd::FileDialog::new()
            .add_filter(filter_label, exts)
            .add_filter(
                tr_en(
                    "Tüm Stoll Kalıpları (*.shp, *.shv)",
                    "All Stoll Shapes (*.shp, *.shv)",
                ),
                &["shp", "shv"],
            );
        if let Some(dir) = self.doc.file_path.as_ref().and_then(|p| p.parent()) {
            dlg = dlg.set_directory(dir);
        }
        if let Some(paths) = dlg.pick_files() {
            let count = paths.len();
            for path in paths {
                self.open_file_from_path(path);
            }
            if count > 1 {
                self.state.set_status(
                    if is_en() {
                        format!("{count} shapes opened (switch via Window menu or Ctrl+Tab).")
                    } else {
                        format!("{count} kalıp açıldı (Pencere menüsünde veya Ctrl+Tab ile geçin).")
                    },
                    false,
                );
            }
        }
    }

    fn export_lines_csv(&mut self) {
        let base_name = if self.doc.header.name.is_empty() {
            tr_en("Yeni", "New")
        } else {
            &self.doc.header.name
        };
        let _topmost_guard = stoll_kalip_editoru::catalog::suspend_topmost_for_native_dialog();
        let mut csv_dlg = rfd::FileDialog::new()
            .set_file_name(&format!("{base_name}.csv"))
            .add_filter(tr_en("CSV Tablo (*.csv)", "CSV Table (*.csv)"), &["csv"]);
        if let Some(dir) = self
            .doc
            .file_path
            .as_deref()
            .and_then(|p| p.parent())
            .filter(|d| d.exists())
        {
            csv_dlg = csv_dlg.set_directory(dir);
        }
        let Some(path) = csv_dlg.save_file() else {
            return;
        };
        let mut out = String::from(tr_en(
            "No;Boy;En;BoyBasamak;EnBasamak;Faktor;BoyArtaKalan;EnArtaKalan;Fonksiyon;Grup;Yorum\n",
            "No;Height;Width;HeightStep;WidthStep;Factor;HeightRem;WidthRem;Function;Group;Comment\n",
        ));
        if let Some(el) = self.doc.elements.get(self.state.selected_elem) {
            for l in el.lines(self.state.table_mode.side()) {
                out.push_str(&format!(
                    "{};{};{};{};{};{};{};{};{};{};{}\n",
                    l.index,
                    l.rows,
                    l.stitches,
                    l.step_y,
                    l.step_x,
                    l.step_factor,
                    l.rest_y,
                    l.rest_x,
                    crate::ui::line_function_grid_label_tr(l.function.to_id()),
                    l.group,
                    l.comment
                        .replace(';', ",")
                        .replace(['\r', '\n'], " ")
                ));
            }
        }
        match std::fs::write(&path, out) {
            Ok(()) => self.state.set_status(
                format!("{}: {}", tr_en("CSV dışa aktarıldı", "CSV exported"), path.display()),
                false,
            ),
            Err(e) => self
                .state
                .set_status(format!("{}: {e}", tr_en("CSV hatası", "CSV error")), true),
        }
    }

    fn export_and_open_printable_html(&mut self) {
        let raw_name = if self.doc.header.name.is_empty() {
            tr_en("Yeni", "New")
        } else {
            &self.doc.header.name
        };
        let name = html_escape(raw_name);
        let app_title = tr_en("Stoll Kalıp Editörü", "Stoll Shape Editor");
        let dens_lbl = tr_en("İlmek Yoğunluğu", "Stitch Density");
        let th_row = tr_en(
            "<tr><th>No.</th><th>Boy</th><th>En</th><th>Boy Bas.</th><th>En Bas.</th><th>Faktör</th><th>Fonksiyon</th><th>Yorum</th></tr>",
            "<tr><th>No.</th><th>Height</th><th>Width</th><th>Height St.</th><th>Width St.</th><th>Factor</th><th>Function</th><th>Comment</th></tr>",
        );
        let mut html = format!(
            "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>{name} - {app_title}</title>\
             <style>body{{font-family:Segoe UI,sans-serif;font-size:12px;margin:20px;}}\
             table{{border-collapse:collapse;width:100%;margin-top:12px;}}\
             th,td{{border:1px solid #444;padding:4px 6px;text-align:right;}}\
             th{{background:#e8e8e8;text-align:center;}}</style></head><body>\
             <h2>{name}</h2><p>{dens_lbl} ({:.0} mm): &harr; {:.2} | &varr; {:.2}</p>\
             <table>{th_row}",
            self.doc.header.density_base_mm,
            self.doc.header.density_x,
            self.doc.header.density_y
        );
        if let Some(el) = self.doc.elements.get(self.state.selected_elem) {
            for l in el.lines(self.state.table_mode.side()) {
                html.push_str(&format!(
                    "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td style=\"text-align:center\">{}</td><td style=\"text-align:left\">{}</td></tr>",
                    l.index,
                    l.rows,
                    l.stitches,
                    l.step_y,
                    l.step_x,
                    l.step_factor,
                    html_escape(crate::ui::line_function_grid_label_tr(l.function.to_id())),
                    html_escape(&l.comment)
                ));
            }
        }
        html.push_str("</table><script>window.print();</script></body></html>");
        let tmp_path = std::env::temp_dir().join("kalipeditor_print.html");
        match std::fs::write(&tmp_path, html) {
            Ok(()) => {
                stoll_kalip_editoru::updater::open_local_file(&tmp_path);
                self.state.set_status(
                    format!(
                        "{}: {}",
                        tr_en("Yazdırma raporu açıldı", "Print report opened"),
                        tmp_path.display()
                    ),
                    false,
                );
            }
            Err(e) => self.state.set_status(
                format!(
                    "{}: {e}",
                    tr_en("Yazdırma raporu oluşturulamadı", "Could not create print report")
                ),
                true,
            ),
        }
    }

    /// Delegate floating Graphics window and all modal dialogs to `ui-dialogs` modules.
    fn show_dialogs_and_floating_windows(
        &mut self,
        ctx: &egui::Context,
        geom: &DocumentGeometry,
    ) {
        // 1. Floating `Kesim:` Graphics Window
        self.graphics_win.show(ctx, &self.doc, geom, &mut self.state);

        // 2. Curve / Line Editor Modal (drawn BEFORE LinePropsDialog so both stay open simultaneously with LineProps on top)
        self.curve_editor_dlg
            .show(ctx, &mut self.doc, &mut self.undo, &mut self.state);

        // 3. 8-Tab Line Properties Modal
        self.line_props_dlg
            .show(ctx, &mut self.doc, &mut self.undo, &mut self.state, &self.catalog);

        // 3b. Neckline Element Properties Modal (`Yaka kesim özellikleri`, `50563`)
        let mut neck_open = self.state.neckline_props_open;
        if neck_open {
            self.neckline_props_dlg.show(
                ctx,
                &mut neck_open,
                &mut self.doc,
                &mut self.undo,
                &mut self.state,
                &self.catalog,
            );
            self.state.neckline_props_open = neck_open;
        }

        // 3c. Reference Line Select Modal (`Özellikleri başka çizgiden al...`, `DIALOG 4274`)
        let mut ref_open = self.state.ref_line_select_open;
        if ref_open {
            self.ref_line_select_dlg.show(
                ctx,
                &mut ref_open,
                &mut self.doc,
                &mut self.undo,
                &mut self.state,
                &self.catalog,
            );
            self.state.ref_line_select_open = ref_open;
        }

        // 4. Marker Multiply Modal
        self.point_multiply_dlg
            .show(ctx, &mut self.doc, &mut self.undo, &mut self.state);

        // 5. Format Conversion / Recalculate Save As Modal
        self.format_convert_dlg
            .show(ctx, &mut self.doc, &mut self.undo, &mut self.state);

        // 6. Dirty save confirmation ("Kesim kaydedilsin mi?" — single & multi-doc exit queue)
        if let Some(pending) = self.state.pending_dirty_action.clone() {
            let mut open = true;
            // 0 = Cancel, 1 = Save this, 2 = Don't save this, 3 = Save ALL (multi-doc ExitQueue)
            let mut choice: Option<u8> = None;
            let is_multi_exit = matches!(pending, PendingDirtyAction::ExitQueue { .. });
            let cur_title = doc_display_title(&self.doc);
            let prompt_msg = match &pending {
                PendingDirtyAction::ExitQueue {
                    total_dirty, step, ..
                } => format!(
                    "{cur_title} ({step}/{total_dirty})\n{}",
                    tr_en("Değişiklikler kaydedilsin mi?", "Save changes?")
                ),
                PendingDirtyAction::CloseActiveDoc | PendingDirtyAction::Exit => {
                    format!(
                        "{cur_title} — {}",
                        tr_en("Değişiklikler kaydedilsin mi?", "Save changes?")
                    )
                }
                _ => tr_en(
                    "Kesim değiştirildi. Değişiklikler kaydedilsin mi?",
                    "Shape was modified. Save changes?",
                )
                .to_string(),
            };
            let modal_w = if is_multi_exit { 430.0 } else { 370.0 };
            let modal_h = if is_multi_exit { 134.0 } else { 124.0 };

            show_modal_backdrop(ctx, "dirty_confirm_backdrop", true);
            show_studio_modal_window(
                ctx,
                egui::Id::new("dirty_confirm_modal"),
                tr_en(
                    "Stoll Kalıp Editörü — Kaydedilsin mi?",
                    "Stoll Shape Editor — Save Changes?",
                ),
                &mut open,
                vec2(modal_w, modal_h),
                false,
                true,
                true,
                |ui| {
                    ui.add_space(6.0);
                    ui.vertical_centered(|ui| {
                        ui.label(egui::RichText::new(&prompt_msg).font(bold_font(12.0)));
                    });
                    ui.add_space(14.0);
                    if is_multi_exit {
                        let row_w = 110.0 + 74.0 + 86.0 + 70.0 + 3.0 * 6.0;
                        let pad = ((ui.available_width() - row_w) * 0.5).max(0.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            ui.add_space(pad);
                            let all_resp = win32_button(
                                ui,
                                tr_en("Tümünü Kaydet", "Save All"),
                                vec2(110.0, 24.0),
                                true,
                            );
                            let yes_resp = win32_button(
                                ui,
                                tr_en("Kaydet", "Save"),
                                vec2(74.0, 24.0),
                                true,
                            );
                            let no_resp = win32_button(
                                ui,
                                tr_en("Kaydetme", "Don't Save"),
                                vec2(86.0, 24.0),
                                true,
                            );
                            let cancel_resp = win32_button(
                                ui,
                                tr_en("İptal", "Cancel"),
                                vec2(70.0, 24.0),
                                true,
                            );
                            if all_resp.clicked() {
                                choice = Some(3);
                            } else if yes_resp.clicked() {
                                choice = Some(1);
                            } else if no_resp.clicked() {
                                choice = Some(2);
                            } else if cancel_resp.clicked() {
                                choice = Some(0);
                            }
                        });
                    } else {
                        let row_w = 78.0 + 86.0 + 78.0 + 2.0 * 8.0;
                        let pad = ((ui.available_width() - row_w) * 0.5).max(0.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            ui.add_space(pad);
                            let yes_resp = win32_button(
                                ui,
                                tr_en("Kaydet", "Save"),
                                vec2(78.0, 24.0),
                                true,
                            );
                            let no_resp = win32_button(
                                ui,
                                tr_en("Kaydetme", "Don't Save"),
                                vec2(86.0, 24.0),
                                true,
                            );
                            let cancel_resp = win32_button(
                                ui,
                                tr_en("İptal", "Cancel"),
                                vec2(78.0, 24.0),
                                true,
                            );
                            if !yes_resp.has_focus()
                                && !no_resp.has_focus()
                                && !cancel_resp.has_focus()
                            {
                                yes_resp.request_focus();
                            }
                            if yes_resp.clicked()
                                || (!no_resp.has_focus()
                                    && !cancel_resp.has_focus()
                                    && ui.input(|i| {
                                        i.key_pressed(Key::Enter) || i.key_pressed(Key::Space)
                                    }))
                            {
                                choice = Some(1);
                            } else if no_resp.clicked() {
                                choice = Some(2);
                            } else if cancel_resp.clicked() {
                                choice = Some(0);
                            }
                        });
                    }
                },
            );
            if !open {
                choice = Some(0);
            }
            if let Some(c) = choice {
                match pending {
                    PendingDirtyAction::ExitQueue {
                        mut remaining,
                        total_dirty,
                        step,
                    } => {
                        match c {
                            3 => {
                                // Save ONLY the current doc + remaining queued dirty docs (never previously skipped docs)
                                let mut to_save = vec![self.active_doc_idx];
                                for &sid in &remaining {
                                    if let Some(idx) =
                                        self.open_docs.iter().position(|s| s.slot_id == sid)
                                    {
                                        if !to_save.contains(&idx) {
                                            to_save.push(idx);
                                        }
                                    }
                                }
                                if self.do_save_indices(&to_save) {
                                    self.state.pending_dirty_action = None;
                                    self.allow_close = true;
                                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                                }
                            }
                            1 | 2 => {
                                let ok = if c == 1 { self.do_save(false) } else { true };
                                if ok {
                                    // Find next still-dirty doc in remaining queue by stable slot_id
                                    let next_dirty = remaining.iter().position(|&sid| {
                                        self.open_docs
                                            .iter()
                                            .position(|s| s.slot_id == sid)
                                            .is_some_and(|idx| {
                                                if idx == self.active_doc_idx {
                                                    self.doc.dirty
                                                } else {
                                                    self.open_docs[idx].doc.dirty
                                                }
                                            })
                                    });
                                    if let Some(pos) = next_dirty {
                                        let next_sid = remaining.remove(pos);
                                        if let Some(next_idx) = self
                                            .open_docs
                                            .iter()
                                            .position(|s| s.slot_id == next_sid)
                                        {
                                            self.switch_to_doc(next_idx);
                                            self.state.pending_dirty_action =
                                                Some(PendingDirtyAction::ExitQueue {
                                                    remaining,
                                                    total_dirty,
                                                    step: step + 1,
                                                });
                                        } else {
                                            self.state.pending_dirty_action = None;
                                            self.allow_close = true;
                                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                                        }
                                    } else {
                                        self.state.pending_dirty_action = None;
                                        self.allow_close = true;
                                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                                    }
                                }
                            }
                            _ => {
                                self.state.pending_dirty_action = None;
                            }
                        }
                    }
                    other => {
                        let proceed = match c {
                            1 => self.do_save(false),
                            2 => true,
                            _ => false,
                        };
                        if c != 1 || proceed {
                            self.state.pending_dirty_action = None;
                        }
                        if proceed {
                            match other {
                                PendingDirtyAction::NewFile => self.do_new_file(),
                                PendingDirtyAction::OpenShv => {
                                    self.prompt_open_dialog(
                                        tr_en("Stoll mm Kalıbı (*.shv)", "Stoll mm Shape (*.shv)"),
                                        &["shv", "shp"],
                                    );
                                }
                                PendingDirtyAction::OpenShp => {
                                    self.prompt_open_dialog(
                                        tr_en(
                                            "Stoll İlmek Kalıbı (*.shp)",
                                            "Stoll Stitch Shape (*.shp)",
                                        ),
                                        &["shp", "shv"],
                                    );
                                }
                                PendingDirtyAction::OpenShpx => {
                                    self.prompt_open_dialog(
                                        tr_en(
                                            "Stoll Kalıp (*.shp, *.shv)",
                                            "Stoll Shape (*.shp, *.shv)",
                                        ),
                                        &["shp", "shv"],
                                    );
                                }
                                PendingDirtyAction::ImportDxf => self.prompt_import_dxf(),
                                PendingDirtyAction::OpenPath(p) => self.open_file_from_path(p),
                                PendingDirtyAction::OpenPresetPath { path, is_user } => {
                                    self.open_preset_path(path, is_user);
                                }
                                PendingDirtyAction::CloseActiveDoc => {
                                    self.close_active_doc_confirmed();
                                }
                                PendingDirtyAction::Exit => {
                                    self.allow_close = true;
                                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                                }
                                PendingDirtyAction::ExitQueue { .. } => {}
                            }
                        }
                    }
                }
            }
        }

        // 7. Mirror confirmation dialog (`Aynalama` ON overwrites right side, `13624`)
        if self.state.pending_mirror_confirm {
            let mut open = true;
            let mut confirm: Option<bool> = None;
            show_modal_backdrop(ctx, "mirror_confirm_backdrop", true);
            show_studio_modal_window(
                ctx,
                egui::Id::new("mirror_confirm_modal"),
                tr_en(
                    "Stoll Kalıp Editörü — Aynalama",
                    "Stoll Shape Editor — Mirroring",
                ),
                &mut open,
                vec2(360.0, 124.0),
                false,
                true,
                true,
                |ui| {
                    ui.add_space(6.0);
                    ui.vertical_centered(|ui| {
                        ui.label(
                            egui::RichText::new(tr_en(
                                "Sağ taraf sol tarafın aynası ile değiştirilsin mi?",
                                "Replace the right side with a mirror of the left side?",
                            ))
                            .font(bold_font(11.5)),
                        );
                    });
                    ui.add_space(14.0);
                    let row_w = 2.0 * 74.0 + 8.0;
                    let pad = ((ui.available_width() - row_w) * 0.5).max(0.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        ui.add_space(pad);
                        let yes_resp =
                            win32_button(ui, tr_en("Evet", "Yes"), vec2(74.0, 24.0), true);
                        let no_resp =
                            win32_button(ui, tr_en("Hayır", "No"), vec2(74.0, 24.0), true);
                        if !yes_resp.has_focus() && !no_resp.has_focus() {
                            yes_resp.request_focus();
                        }
                        if yes_resp.clicked()
                            || (!no_resp.has_focus()
                                && ui.input(|i| {
                                    i.key_pressed(Key::Enter) || i.key_pressed(Key::Space)
                                }))
                        {
                            confirm = Some(true);
                        } else if no_resp.clicked() {
                            confirm = Some(false);
                        }
                    });
                },
            );
            if !open {
                confirm = Some(false);
            }
            if let Some(yes) = confirm {
                self.state.pending_mirror_confirm = false;
                if yes {
                    self.apply_mirror_toggle(true);
                }
            }
        }

        // 8. External Table Import modal (`Harici tablodan ekle`)
        if self.state.external_import_open {
            let mut open = self.state.external_import_open;
            let mut do_import = false;
            show_modal_backdrop(ctx, "external_import_backdrop", false);
            show_studio_modal_window(
                ctx,
                egui::Id::new("external_import_modal"),
                tr_en(
                    "Harici tablodan ekle (CSV / TSV)",
                    "Import from external table (CSV / TSV)",
                ),
                &mut open,
                vec2(430.0, 250.0),
                true,
                false,
                false,
                |ui| {
                    ui.label(tr_en(
                        "Her satır: Boy;En [;BoyBas;EnBas;Faktör;Yorum]",
                        "Each row: Height;Width [;HeightStep;WidthStep;Factor;Comment]",
                    ));
                    ui.add_space(4.0);
                    egui::ScrollArea::vertical().max_height(155.0).show(ui, |ui| {
                        ui.add_sized(
                            vec2(400.0, 145.0),
                            egui::TextEdit::multiline(&mut self.state.external_import_text)
                                .font(egui::FontId::monospace(11.0)),
                        );
                    });
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if win32_button(
                            ui,
                            tr_en("Dosyadan Yükle...", "Load from File..."),
                            vec2(118.0, 22.0),
                            true,
                        )
                        .clicked()
                        {
                            let _topmost_guard = stoll_kalip_editoru::catalog::suspend_topmost_for_native_dialog();
                            if let Some(p) = rfd::FileDialog::new()
                                .add_filter(
                                    tr_en(
                                        "Tablo (*.csv, *.tsv, *.txt)",
                                        "Table (*.csv, *.tsv, *.txt)",
                                    ),
                                    &["csv", "tsv", "txt"],
                                )
                                .pick_file()
                            {
                                if let Ok(txt) = std::fs::read_to_string(&p) {
                                    self.state.external_import_text = txt;
                                }
                            }
                        }
                        if win32_button(
                            ui,
                            tr_en("Çizgileri Ekle", "Add Lines"),
                            vec2(96.0, 22.0),
                            true,
                        )
                        .clicked()
                        {
                            do_import = true;
                        }
                        if win32_button(
                            ui,
                            tr_en("İptal", "Cancel"),
                            vec2(68.0, 22.0),
                            true,
                        )
                        .clicked()
                        {
                            self.state.external_import_open = false;
                        }
                    });
                },
            );
            if do_import {
                let text = self.state.external_import_text.clone();
                let side = self.state.table_mode.side();
                let snapshot = self.doc.clone();
                let added = import_external_table_lines(
                    &mut self.doc,
                    self.state.selected_elem,
                    side,
                    &text,
                    false,
                );
                if added > 0 {
                    self.undo
                        .push(tr_en("Harici tablo içe aktar", "Import external table"), &snapshot);
                    auto_sync_closing_lines(&mut self.doc);
                    self.clamp_selection_after_doc_change();
                    self.state.set_status(
                        if is_en() {
                            format!("{added} line(s) added from external table.")
                        } else {
                            format!("{added} çizgi harici tablodan eklendi.")
                        },
                        false,
                    );
                } else {
                    self.state.set_status(
                        tr_en(
                            "Geçerli sayısal satır bulunamadı (Boy;En).",
                            "No valid numeric rows found (Height;Width).",
                        ),
                        true,
                    );
                }
                self.state.external_import_open = false;
            }
            if !open {
                self.state.external_import_open = false;
            }
        }

        // 9. Print Preview modal (`Sayfa görünümü`)
        if self.state.print_preview_open {
            let mut open = self.state.print_preview_open;
            let mut do_print = false;
            show_modal_backdrop(ctx, "print_preview_backdrop", false);
            show_studio_modal_window(
                ctx,
                egui::Id::new("print_preview_modal"),
                tr_en("Sayfa görünümü", "Print Preview"),
                &mut open,
                vec2(550.0, 370.0),
                true,
                false,
                false,
                |ui| {
                    let name = if self.doc.header.name.is_empty() {
                        tr_en("Yeni", "New")
                    } else {
                        &self.doc.header.name
                    };
                    ui.label(
                        egui::RichText::new(format!("{}: {name}", tr_en("Kalıp", "Shape")))
                            .font(bold_font(12.5)),
                    );
                    let summary_line = if is_en() {
                        format!(
                            "Stitch Density ({:.0} mm): Width {:.2}  |  Height {:.2}   •   Elements: {}",
                            self.doc.header.density_base_mm,
                            self.doc.header.density_x,
                            self.doc.header.density_y,
                            self.doc.elements.len()
                        )
                    } else {
                        format!(
                            "İlmek Yoğunluğu ({:.0} mm): En {:.2}  |  Boy {:.2}   •   Eleman sayısı: {}",
                            self.doc.header.density_base_mm,
                            self.doc.header.density_x,
                            self.doc.header.density_y,
                            self.doc.elements.len()
                        )
                    };
                    ui.label(summary_line);
                    ui.separator();
                    if let Some(el) = self.doc.elements.get(self.state.selected_elem) {
                        egui::ScrollArea::vertical().max_height(240.0).show(ui, |ui| {
                            egui::Grid::new("print_preview_table")
                                .striped(true)
                                .min_col_width(48.0)
                                .show(ui, |ui| {
                                    for h in [
                                        "No.",
                                        tr_en("Boy", "Height"),
                                        tr_en("En", "Width"),
                                        tr_en("Bas.Y", "Step Y"),
                                        tr_en("Bas.X", "Step X"),
                                        tr_en("Faktör", "Factor"),
                                        tr_en("Fonksiyon", "Function"),
                                        tr_en("Yorum", "Comment"),
                                    ] {
                                        ui.label(egui::RichText::new(h).font(bold_font(10.5)));
                                    }
                                    ui.end_row();
                                    for l in el.lines(self.state.table_mode.side()) {
                                        ui.label(l.index.to_string());
                                        ui.label(l.rows.to_string());
                                        ui.label(l.stitches.to_string());
                                        ui.label(l.step_y.to_string());
                                        ui.label(l.step_x.to_string());
                                        ui.label(l.step_factor.to_string());
                                        ui.label(crate::ui::line_function_grid_label_tr(
                                            l.function.to_id(),
                                        ));
                                        ui.label(&l.comment);
                                        ui.end_row();
                                    }
                                });
                        });
                    }
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if win32_button(ui, tr_en("Yazdır...", "Print..."), vec2(84.0, 22.0), true)
                            .clicked()
                        {
                            do_print = true;
                        }
                        if win32_button(ui, tr_en("Kapat", "Close"), vec2(68.0, 22.0), true)
                            .clicked()
                        {
                            self.state.print_preview_open = false;
                        }
                    });
                },
            );
            if do_print {
                self.export_and_open_printable_html();
            }
            if !open {
                self.state.print_preview_open = false;
            }
        }

        // 10. About & Updates dialog (`Hakkında & Güncellemeler`)
        if self.state.about_open {
            let mut open = self.state.about_open;
            let mut trigger_check = false;
            let status_snapshot = self
                .update_status
                .lock()
                .map(|g| g.clone())
                .unwrap_or_else(|p| p.into_inner().clone());
            let icon_tex = load_app_icon_64(ctx);
            let modal_size = if matches!(status_snapshot, UpdateStatus::UpdateAvailable(_)) {
                vec2(520.0, 410.0)
            } else {
                vec2(490.0, 320.0)
            };

            show_modal_backdrop(ctx, "about_modal_backdrop", false);
            show_studio_modal_window(
                ctx,
                egui::Id::new("about_modal"),
                tr_en(
                    "Stoll Kalıp Editörü — Hakkında & Güncellemeler",
                    "Stoll Shape Editor — About & Updates",
                ),
                &mut open,
                modal_size,
                false,
                true,
                false,
                |ui| {
                    // Header with custom 64x64 icon + title + version
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::Image::new((icon_tex.id(), vec2(64.0, 64.0)))
                                .corner_radius(CornerRadius::same(10)),
                        );
                        ui.add_space(10.0);
                        ui.vertical(|ui| {
                            ui.add_space(4.0);
                            ui.label(
                                egui::RichText::new(format!(
                                    "{} - {CURRENT_VERSION}",
                                    tr_en("Stoll Kalıp Editörü", "Stoll Shape Editor")
                                ))
                                .font(bold_font(15.0))
                                .color(colors::TEXT_BLACK),
                            );
                            ui.label(
                                egui::RichText::new(tr_en(
                                    "Stoll .shp / .shv Kalıp Editörü • Açık Kaynak (MIT)",
                                    "Stoll .shp / .shv Shape Editor • Open Source (MIT)",
                                ))
                                .font(regular_font(11.5))
                                .color(colors::TEXT_SECONDARY),
                            );
                            ui.label(
                                egui::RichText::new(tr_en(
                                    "Geliştirici: DESENCİİSA",
                                    "Developer: DESENCİİSA",
                                ))
                                .font(regular_font(11.0))
                                .color(colors::TEXT_SECONDARY),
                            );
                        });
                    });

                    ui.add_space(10.0);

                    // Description card
                    Frame::NONE
                        .fill(Color32::from_rgb(0xF0, 0xF9, 0xFF))
                        .corner_radius(CornerRadius::same(6))
                        .stroke(Stroke::new(1.0_f32, Color32::from_rgb(0xBA, 0xE6, 0xFD)))
                        .inner_margin(Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(tr_en(
                                        "Bu yazılım DESENCİİSA tarafından geliştirilmiş olup, sektörün ücretsiz ve sınırsız kullanımına sunulmuştur. Aşağıdaki butonlardan yaşadığınız hataları, eksiklikleri veya gelişmesini istediğiniz özellikleri bildirebilir, yazılımı beğendiyseniz GitHub sayfasından yıldız vererek puanlayabilirsiniz.",
                                        "This software was developed by DESENCİİSA and is provided free and unrestricted for industry use. You can report bugs, missing features, or suggestions using the buttons below, and if you like the software, please star it on GitHub.",
                                    ))
                                    .font(regular_font(11.0))
                                    .color(Color32::from_rgb(0x0C, 0x4A, 0x6E)),
                                )
                                .wrap(),
                            );
                        });

                    ui.add_space(8.0);

                    // Live GitHub Update Status card
                    Frame::NONE
                        .fill(card_bg())
                        .corner_radius(ui_radius(6))
                        .stroke(Stroke::new(1.0_f32, colors::BORDER_MID))
                        .inner_margin(Margin::symmetric(12, 10))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            let (title_text, desc_text, status_col) = match &status_snapshot {
                                UpdateStatus::Idle | UpdateStatus::Checking => (
                                    tr_en("Güncelleme Denetleniyor...", "Checking for Updates...")
                                        .to_string(),
                                    tr_en(
                                        "GitHub üzerinden en güncel sürüm kontrol ediliyor...",
                                        "Checking GitHub for the latest release...",
                                    )
                                    .to_string(),
                                    colors::TEXT_SECONDARY,
                                ),
                                UpdateStatus::UpToDate => (
                                    tr_en("Sürümünüz Güncel", "Up to Date").to_string(),
                                    if is_en() {
                                        format!("Great! You are running the latest version ({CURRENT_VERSION}).")
                                    } else {
                                        format!(
                                            "Harika! En güncel sürümü kullanıyorsunuz ({CURRENT_VERSION})."
                                        )
                                    },
                                    colors::STATUS_OK_GREEN,
                                ),
                                UpdateStatus::UpdateAvailable(info) => (
                                    if is_en() {
                                        format!("New Version Available: {}!", info.tag_name)
                                    } else {
                                        format!("Yeni Sürüm Mevcut: {}!", info.tag_name)
                                    },
                                    tr_en(
                                        "Yeni bir güncelleme bulundu. İndir butonuna tıklayarak en son sürüme geçebilirsiniz.",
                                        "A new update is available. Click Download to upgrade to the latest version.",
                                    )
                                    .to_string(),
                                    Color32::from_rgb(0x02, 0x84, 0xC7),
                                ),
                                UpdateStatus::Unavailable(err) => (
                                    tr_en("Güncelleme Durumu", "Update Status").to_string(),
                                    if is_en() {
                                        format!("Current version: {CURRENT_VERSION}. ({err})")
                                    } else {
                                        format!("Mevcut sürümünüz: {CURRENT_VERSION}. ({err})")
                                    },
                                    colors::TEXT_SECONDARY,
                                ),
                            };

                                let su_snapshot = self
                                    .self_update_state
                                    .lock()
                                    .map(|g| g.clone())
                                    .unwrap_or_default();
                                let mut trigger_self_update: Option<ReleaseInfo> = None;

                                ui.horizontal(|ui| {
                                    ui.vertical(|ui| {
                                        ui.set_max_width(245.0);
                                        ui.label(
                                            egui::RichText::new(title_text)
                                                .font(bold_font(12.0))
                                                .color(status_col),
                                        );
                                        ui.label(
                                            egui::RichText::new(desc_text)
                                                .font(regular_font(11.0))
                                                .color(colors::TEXT_BLACK),
                                        );
                                    });
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if let UpdateStatus::UpdateAvailable(info) = &status_snapshot {
                                                if win32_button(
                                                    ui,
                                                    tr_en("Tarayıcıdan", "Browser"),
                                                    vec2(82.0, 24.0),
                                                    !su_snapshot.is_busy(),
                                                )
                                                .clicked()
                                                {
                                                    open_url_in_browser(&info.download_url);
                                                }
                                            }
                                            let can_check =
                                                !matches!(status_snapshot, UpdateStatus::Checking)
                                                    && !su_snapshot.is_busy();
                                            if win32_button(
                                                ui,
                                                tr_en("Denetle", "Check"),
                                                vec2(72.0, 24.0),
                                                can_check,
                                            )
                                            .clicked()
                                            {
                                                trigger_check = true;
                                            }
                                        },
                                    );
                                });

                                if let UpdateStatus::UpdateAvailable(info) = &status_snapshot {
                                    ui.add_space(6.0);
                                    ui.horizontal(|ui| {
                                        let btn_lbl = if su_snapshot.is_busy() {
                                            tr_en("Güncelleniyor...", "Updating...")
                                        } else {
                                            tr_en("Şimdi İndir ve Güncelle", "Download & Update Now")
                                        };
                                        let upd_btn = egui::Button::new(
                                            egui::RichText::new(btn_lbl)
                                                .font(bold_font(11.0))
                                                .color(if su_snapshot.is_busy() {
                                                    colors::TEXT_SECONDARY
                                                } else {
                                                    colors::TEXT_BLACK
                                                }),
                                        )
                                        .fill(Color32::from_rgb(0xE1, 0xE1, 0xE1))
                                        .stroke(Stroke::new(1.5_f32, colors::WIN_BLUE))
                                        .corner_radius(CornerRadius::ZERO)
                                        .min_size(vec2(172.0, 24.0));
                                        if ui.add_enabled(!su_snapshot.is_busy(), upd_btn).clicked()
                                        {
                                            trigger_self_update = Some(info.clone());
                                        }
                                    });
                                    show_self_update_status_ui(
                                        ui,
                                        &su_snapshot,
                                        self.update_unsaved_warn,
                                    );
                                    if let Some(rel) = trigger_self_update {
                                        self.start_self_update(ctx, rel);
                                    }
                                }

                            if let UpdateStatus::UpdateAvailable(info) = &status_snapshot {
                                let summary =
                                    format_release_notes_summary(&info.body_notes, 10, 650);
                                if !summary.is_empty() {
                                    ui.add_space(6.0);
                                    Frame::NONE
                                        .fill(chrome_bg())
                                        .corner_radius(ui_radius(4))
                                        .stroke(Stroke::new(1.0_f32, colors::BORDER_LIGHT))
                                        .inner_margin(Margin::symmetric(8, 6))
                                        .show(ui, |ui| {
                                            ui.set_width(ui.available_width());
                                            ui.label(
                                                egui::RichText::new(tr_en(
                                                    "Sürüm Notları:",
                                                    "Release Notes:",
                                                ))
                                                .font(bold_font(10.5))
                                                .color(colors::TEXT_SECONDARY),
                                            );
                                            egui::ScrollArea::vertical()
                                                .max_height(76.0)
                                                .show(ui, |ui| {
                                                    ui.label(
                                                        egui::RichText::new(summary)
                                                            .font(regular_font(10.5))
                                                            .color(colors::TEXT_BLACK),
                                                    );
                                                });
                                        });
                                }

                                ui.add_space(6.0);
                                let is_ignored = self
                                    .state
                                    .user_settings
                                    .ignored_update_version
                                    .as_deref()
                                    == Some(info.tag_name.as_str());
                                ui.horizontal(|ui| {
                                    if !is_ignored {
                                        if win32_button(
                                            ui,
                                            tr_en("Bu sürümü gizle", "Hide this version"),
                                            vec2(138.0, 22.0),
                                            true,
                                        )
                                        .clicked()
                                        {
                                            self.state.user_settings.ignored_update_version =
                                                Some(info.tag_name.clone());
                                            if self.capture.is_none() {
                                                let _ = self.state.user_settings.save();
                                            }
                                        }
                                    } else {
                                        ui.label(
                                            egui::RichText::new(tr_en(
                                                "Araç çubuğu rozeti bu sürüm için gizlendi.",
                                                "Toolbar badge is hidden for this version.",
                                            ))
                                            .font(regular_font(10.5))
                                            .color(colors::TEXT_SECONDARY),
                                        );
                                        if win32_button(
                                            ui,
                                            tr_en("Rozeti Göster", "Show Badge"),
                                            vec2(96.0, 22.0),
                                            true,
                                        )
                                        .clicked()
                                        {
                                            self.state.user_settings.ignored_update_version = None;
                                            if self.capture.is_none() {
                                                let _ = self.state.user_settings.save();
                                            }
                                        }
                                    }
                                });
                            }
                        });

                    ui.add_space(6.0);

                    // Per-version anonymous telemetry opt-in/out checkbox
                    let mut telemetry_on =
                        self.state.user_settings.telemetry_opt_out_version.as_deref()
                            != Some(CURRENT_VERSION);
                    let prev_telemetry_on = telemetry_on;
                    win32_checkbox(
                        ui,
                        &mut telemetry_on,
                        tr_en(
                            "Anonim kullanım istatistiği gönder (günde 1 kez: sürüm, ülke/şehir; kişisel veri içermez)",
                            "Send anonymous usage statistics (once daily: version, country/city; no personal data)",
                        ),
                    );
                    if telemetry_on != prev_telemetry_on {
                        self.state.user_settings.telemetry_opt_out_version = if telemetry_on {
                            None
                        } else {
                            Some(CURRENT_VERSION.to_string())
                        };
                        if self.capture.is_none() {
                            let _ = self.state.user_settings.save();
                        }
                    }

                    ui.add_space(10.0);

                    // Bottom bar: GitHub / Hata Bildir buttons + Tamam
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        if win32_button(ui, "GitHub", vec2(74.0, 24.0), true)
                            .on_hover_text(tr_en(
                                "Açılan GitHub sayfasında sağ üstteki Star (★) butonuna tıklayarak destek olabilirsiniz",
                                "Support the project by clicking the Star (★) button at the top right of the GitHub page",
                            ))
                            .clicked()
                        {
                            open_url_in_browser(GITHUB_REPO_URL);
                        }
                        if win32_button(
                            ui,
                            tr_en("Hata / Öneri Bildir", "Report Bug / Idea"),
                            vec2(126.0, 24.0),
                            true,
                        )
                        .on_hover_text(tr_en(
                            "GitHub Issues sayfasında hata veya öneri paylaşın",
                            "Report a bug or share a suggestion on GitHub Issues",
                        ))
                        .clicked()
                        {
                            open_url_in_browser(&format!("{GITHUB_REPO_URL}/issues"));
                        }

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if win32_button(ui, tr_en("Tamam", "OK"), vec2(78.0, 24.0), true)
                                .clicked()
                            {
                                self.state.about_open = false;
                            }
                        });
                    });
                },
            );
            if trigger_check {
                self.execute_actions(ctx, vec![AppAction::CheckForUpdates]);
            }
            if !open {
                self.state.about_open = false;
            }
        }

        // 10b. Comment-column preset takeover confirmation (`Möchten Sie die Standard-Attribute zuweisen?`)
        if let Some(req) = self.state.pending_preset_takeover.clone() {
            if let Some(preset) = self
                .catalog
                .presets(req.preset_is_user)
                .get(req.preset_idx)
                .cloned()
            {
                let mut open = true;
                // 0 = Cancel, 1 = Yes (apply properties + comment), 2 = Comment only
                let mut choice: Option<u8> = None;
                let preset_name = if !preset.template_line.comment.trim().is_empty() {
                    preset.template_line.comment.trim().to_string()
                } else {
                    preset.display_name.clone()
                };
                show_modal_backdrop(ctx, "preset_takeover_backdrop", true);
                show_studio_modal_window(
                    ctx,
                    egui::Id::new("preset_takeover_modal"),
                    tr_en(
                        "Stoll Kalıp Editörü — Standart Özellikler",
                        "Stoll Shape Editor — Standard Attributes",
                    ),
                    &mut open,
                    vec2(430.0, 136.0),
                    false,
                    true,
                    true,
                    |ui| {
                        ui.add_space(6.0);
                        ui.vertical_centered(|ui| {
                            let q_txt = if is_en() {
                                format!(
                                    "Apply standard attributes \"{}\" to Row {}?",
                                    preset.display_name,
                                    req.row_idx + 1
                                )
                            } else {
                                format!(
                                    "\"{}\" standart özellikleri Satır {} üzerine devralınsın mı?",
                                    preset.display_name,
                                    req.row_idx + 1
                                )
                            };
                            ui.label(egui::RichText::new(q_txt).font(bold_font(11.5)));
                        });
                        ui.add_space(14.0);
                        let row_w = 78.0 + 148.0 + 74.0 + 2.0 * 8.0;
                        let pad = ((ui.available_width() - row_w) * 0.5).max(0.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            ui.add_space(pad);
                            let yes_btn = egui::Button::new(tr_en("Evet", "Yes"))
                                .fill(Color32::from_rgb(0xE1, 0xE1, 0xE1))
                                .stroke(Stroke::new(1.5_f32, colors::WIN_BLUE))
                                .corner_radius(CornerRadius::ZERO);
                            let yes_r = ui.add_sized(vec2(78.0, 24.0), yes_btn);
                            let only_r = win32_button(
                                ui,
                                tr_en("Hayır (Yalnızca Yorum)", "No (Comment Only)"),
                                vec2(148.0, 24.0),
                                true,
                            );
                            let cancel_r = win32_button(
                                ui,
                                tr_en("İptal", "Cancel"),
                                vec2(74.0, 24.0),
                                true,
                            );
                            if !yes_r.has_focus() && !only_r.has_focus() && !cancel_r.has_focus() {
                                yes_r.request_focus();
                            }
                            if yes_r.clicked()
                                || (!only_r.has_focus()
                                    && !cancel_r.has_focus()
                                    && ui.input(|i| {
                                        i.key_pressed(Key::Enter) || i.key_pressed(Key::Space)
                                    }))
                            {
                                choice = Some(1);
                            } else if only_r.clicked() {
                                choice = Some(2);
                            } else if cancel_r.clicked()
                                || ui.input(|i| i.key_pressed(Key::Escape))
                            {
                                choice = Some(0);
                            }
                        });
                    },
                );
                if !open {
                    choice = Some(0);
                }
                if let Some(c) = choice {
                    self.state.pending_preset_takeover = None;
                    match c {
                        1 => {
                            self.push_undo("Standart özellikler devir al");
                            let mut copied_points = false;
                            if let Some(el) = self.doc.elements.get_mut(req.elem_idx) {
                                if let Some(target) = el.lines_mut(req.side).get_mut(req.row_idx) {
                                    apply_standard_preset_to_line(target, &preset.template_line);
                                    target.comment =
                                        stoll_kalip_editoru::math::set_visible_line_comment(
                                            &target.comment,
                                            &preset_name,
                                        );
                                    copied_points = !preset.template_line.points.is_empty();
                                }
                            }
                            if copied_points {
                                refresh_line_point_tag_ids(
                                    &mut self.doc,
                                    req.elem_idx,
                                    req.side,
                                    req.row_idx,
                                );
                            }
                            if self
                                .doc
                                .elements
                                .get(req.elem_idx)
                                .is_some_and(|e| e.mirrored)
                                && req.side == LineSide::Left
                            {
                                sync_mirrored_right_lines(&mut self.doc, req.elem_idx);
                            }
                            auto_sync_closing_lines(&mut self.doc);
                            self.doc.dirty = true;
                            self.state.set_status(
                                if is_en() {
                                    format!(
                                        "Attributes '{}' applied to Row {}.",
                                        preset.display_name,
                                        req.row_idx + 1
                                    )
                                } else {
                                    format!(
                                        "Satır {} için '{}' özellikleri devralındı.",
                                        req.row_idx + 1,
                                        preset.display_name
                                    )
                                },
                                false,
                            );
                        }
                        2 => {
                            self.push_undo(tr_en("Yorum değiştir", "Edit comment"));
                            if let Some(el) = self.doc.elements.get_mut(req.elem_idx) {
                                if let Some(target) = el.lines_mut(req.side).get_mut(req.row_idx) {
                                    target.comment =
                                        stoll_kalip_editoru::math::set_visible_line_comment(
                                            &target.comment,
                                            &preset_name,
                                        );
                                }
                                if el.mirrored && req.side == LineSide::Left {
                                    sync_mirrored_right_lines(&mut self.doc, req.elem_idx);
                                }
                            }
                            self.doc.dirty = true;
                            self.state.set_status(
                                if is_en() {
                                    format!("Row {} comment updated.", req.row_idx + 1)
                                } else {
                                    format!("Satır {} yorumu güncellendi.", req.row_idx + 1)
                                },
                                false,
                            );
                        }
                        _ => {}
                    }
                }
            } else {
                self.state.pending_preset_takeover = None;
            }
        }

        // 11. Tabbed F1 Help & Shortcuts Dialog (`Yardım konuları`)
        if self.state.help_open {
            let mut open = self.state.help_open;
            let tabs = [
                tr_en("Genel & Çoklu Kalıp", "General & Multi-Shape"),
                tr_en("Tablo & Yönergeler", "Table & Directives"),
                tr_en("Çizgi Editörü & Modüller", "Line Editor & Modules"),
                tr_en("Karşılaştırma", "Compare"),
                tr_en("Kısayollar", "Shortcuts"),
            ];
            if self.state.help_active_tab >= tabs.len() {
                self.state.help_active_tab = 0;
            }
            show_modal_backdrop(ctx, "help_modal_backdrop", false);
            show_studio_modal_window(
                ctx,
                egui::Id::new("help_modal"),
                tr_en(
                    "Stoll Kalıp Editörü — Yardım ve Kullanım Kılavuzu (F1)",
                    "Stoll Shape Editor — Help & User Guide (F1)",
                ),
                &mut open,
                vec2(660.0, 470.0),
                false,
                false,
                false,
                |ui| {
                    // Tab bar
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        for (ti, title) in tabs.iter().enumerate() {
                            let active = self.state.help_active_tab == ti;
                            if ui
                                .selectable_label(
                                    active,
                                    egui::RichText::new(*title).font(if active {
                                        bold_font(11.0)
                                    } else {
                                        regular_font(11.0)
                                    }),
                                )
                                .clicked()
                            {
                                self.state.help_active_tab = ti;
                            }
                        }
                    });
                    ui.separator();

                    let help_section = |ui: &mut egui::Ui, heading: &str, items: &[&str]| {
                        ui.label(
                            egui::RichText::new(heading)
                                .font(bold_font(11.5))
                                .color(colors::WIN_BLUE),
                        );
                        ui.add_space(2.0);
                        for item in items {
                            ui.label(
                                egui::RichText::new(format!("• {item}"))
                                    .font(regular_font(10.8))
                                    .color(colors::TEXT_BLACK),
                            );
                        }
                        ui.add_space(8.0);
                    };

                    egui::ScrollArea::vertical()
                        .max_height(360.0)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 3.0;
                            match self.state.help_active_tab {
                                0 => {
                                    help_section(
                                        ui,
                                        tr_en(
                                            "Dosya Formatları & Uyumluluk",
                                            "File Formats & Compatibility",
                                        ),
                                        if is_en() {
                                            &[
                                                "Opens and saves original Stoll M1plus .shp (Stitches/Rows) and .shv (mm) shapes losslessly (OLE2/CFB).",
                                                "Supports DXF contour import, external table (.csv/.tsv) import, and CSV / printable HTML export.",
                                                "In Settings -> M1plus Integration, you can assign this editor as the default shape editor in M1plus (original editor is backed up).",
                                            ]
                                        } else {
                                            &[
                                                "Orijinal Stoll M1plus .shp (İlmek/May) ve .shv (mm) kalıplarını kayıpsız (OLE2/CFB) açar ve kaydeder.",
                                                "DXF kontur içe aktarma, harici tablo (.csv/.tsv) alma ve CSV / yazdırılabilir HTML dışa aktarma destekler.",
                                                "Ayarlar -> M1plus Entegrasyonu ile kurulu M1plus sürümünde varsayılan kalıp editörü olarak atanabilir (orijinal editör yedeklenir).",
                                            ]
                                        },
                                    );
                                    help_section(
                                        ui,
                                        tr_en(
                                            "Çoklu Kalıp & Pencere Menüsü",
                                            "Multi-Shape & Window Menu",
                                        ),
                                        if is_en() {
                                            &[
                                                "Select multiple shapes in File -> Open, or select multiple files in Windows Explorer and open them in a single editor.",
                                                "All open shapes are listed in the Window menu; each shape keeps its own isolated Undo/Redo history and selection.",
                                                "Use Ctrl+Tab / Ctrl+Shift+Tab to switch open shapes quickly; Ctrl+Shift+S saves all modified shapes at once.",
                                                "When exiting with multiple unsaved shapes, each is prompted in turn or you can click 'Save All' in one click.",
                                            ]
                                        } else {
                                            &[
                                                "Dosya -> Aç penceresinde birden fazla kalıp seçebilir veya Windows Gezgini'nde çoklu dosya seçip sağ tık -> Aç ile tek editörde açabilirsiniz.",
                                                "Açık tüm kalıplar üstteki Pencere menüsünde numaralı listelenir; her kalıp kendi Geri Al/İleri Al geçmişini ve seçimini izole tutar.",
                                                "Ctrl+Tab / Ctrl+Shift+Tab ile açık kalıplar arasında hızla geçiş yapılır; Ctrl+Shift+S tüm değiştirilmiş kalıpları tek seferde kaydeder.",
                                                "Kaydedilmemiş birden fazla kalıp varken çıkıldığında her biri sırayla sorulur veya 'Tümünü Kaydet' ile tek tıkla kaydedilir.",
                                            ]
                                        },
                                    );
                                    help_section(
                                        ui,
                                        tr_en(
                                            "Şablonlar (Stoll & Kendinin / Özel)",
                                            "Templates (Stoll & Own / Custom)",
                                        ),
                                        if is_en() {
                                            &[
                                                "When M1plus is installed, stays in sync with ConfigData\\defaultform.shp and defaultform_user.shp (all versions auto-detected).",
                                                "From Settings, you can save the selected row directly as your own custom template or delete it.",
                                            ]
                                        } else {
                                            &[
                                                "M1plus kuruluysa aktif sürümün ConfigData\\defaultform.shp ve defaultform_user.shp dosyalarıyla birebir senkron çalışır (tüm sürümler otomatik tanınır).",
                                                "Ayarlar'dan seçili satırı doğrudan kendi özel şablonunuz olarak kaydedebilir veya silebilirsiniz.",
                                            ]
                                        },
                                    );
                                }
                                1 => {
                                    help_section(
                                        ui,
                                        tr_en(
                                            "Tablo Düzenleme & Birimler",
                                            "Table Editing & Units",
                                        ),
                                        if is_en() {
                                            &[
                                                "Changing '1 cm Density' (Width × Height) on the top toolbar immediately updates cm views and proportional conversions.",
                                                "Toggle between 'Sts / Rows' and 'cm' directly in the table header.",
                                                "Choose '+: To the right / -: To the left' or '+: Widening / -: Narrowing' sign convention from Lines-Input menu (saved persistently).",
                                                "Enabling 'Details' displays Height Step, Width Step, Factor, Height/Width Remainder and Group columns matching Stoll calculation.",
                                            ]
                                        } else {
                                            &[
                                                "Üst araç çubuğundaki '1 cm Yoğunluk' (En × Boy) değiştiğinde cm görünümleri ve orantılı dönüşümler anında güncellenir.",
                                                "Tablo başlığından 'İğne / May' veya 'cm' görünümü arasında anında geçiş yapılabilir.",
                                                "Çizgiler-Giriş menüsünden 'Sağa + / Sola -' veya 'Arttır + / Reglan -' işaret kuralı seçilebilir (kalıcı olarak hatırlanır).",
                                                "'Detaylar' açıldığında Boy Basamak, En Basamak, Faktör, Boy/En Arta kalan ve Grup sütunları orijinal Stoll hesabıyla salt-okunur görüntülenir.",
                                            ]
                                        },
                                    );
                                    help_section(
                                        ui,
                                        tr_en(
                                            "Yorum Sütunu Asansörü & Standart Özellik Devralma",
                                            "Comment Column Dropdown & Standard Attributes",
                                        ),
                                        if is_en() {
                                            &[
                                                "Click the left side of the Comment cell to enter free-form comment text.",
                                                "Click the '▾' dropdown on the right to open the active template list (Stoll or Own/Custom) with the matching template checked.",
                                                "Selecting a template prompts 'Apply standard attributes?': Yes applies all knitting modules + comment, No changes only the comment.",
                                            ]
                                        } else {
                                            &[
                                                "Yorum hücresinin sol kısmına tıklayarak serbest yorum metni yazabilirsiniz.",
                                                "Sağdaki '▾' asansörüne tıklandığında aktif şablon (Stoll veya Kendinin/Özel) listesi açılır ve satıra uyan şablon işaretli görünür.",
                                                "Listeden şablon seçildiğinde 'Standart özellikler devralınsın mı?' onayı çıkar: Evet tüm örgü modüllerini + yorumu uygular, Hayır yalnızca yorumu değiştirir.",
                                            ]
                                        },
                                    );
                                    help_section(
                                        ui,
                                        tr_en(
                                            "Yönergeler (Reglan, Artırma, Boy) & Elemanlar",
                                            "Directives (Narrowing, Widening, Height) & Elements",
                                        ),
                                        if is_en() {
                                            &[
                                                "Changing Narrowing, Widening or Height dropdowns in the top summary strip immediately applies to selected row(s) stepping (undoable via Ctrl+Z).",
                                                "Use the Elements strip at bottom-left to add Basic shape, Neckline, Hole, Gore, Dart and Marking elements; the eye icon shows all elements together.",
                                                "When Mirroring is enabled, every change to Left lines is automatically mirrored to Right lines.",
                                            ]
                                        } else {
                                            &[
                                                "Üst özet şeridindeki Reglan, Artırma ve Boy asansörleri değiştirildiğinde seçili satır(lar)ın basamaklamasına anında uygulanır (Ctrl+Z ile geri alınabilir).",
                                                "Sol alttaki Elemanlar şeridinden Ana Kesim, Yaka Kesimi, Kol Oyuntusu, Tiktak, Pens ve İşaretleme elemanları eklenebilir; göz ikonu tüm elemanları birlikte gösterir.",
                                                "Aynalama açıkken Sol çizgilerde yapılan her değişiklik Sağ çizgilere otomatik yansıtılır.",
                                            ]
                                        },
                                    );
                                }
                                2 => {
                                    help_section(
                                        ui,
                                        tr_en(
                                            "Çizgi Editörü (Kavis & Eğri Tasarımı)",
                                            "Line Editor (Curve & Step Design)",
                                        ),
                                        if is_en() {
                                            &[
                                                "Click the Curve column in the table to open the floating Line Editor window (stays on top of the Shape Editor).",
                                                "Line, Step, J-curve, Reverse J and S-curve generate closed step tables automatically; supports 'Even rows', 'Single system', 'Min rows' and 'Curve depth'.",
                                                "Right-click the live graph on the right to add/drag control points for custom curves, and load/save .FormCurve files.",
                                            ]
                                        } else {
                                            &[
                                                "Tablodaki Kavis sütununa tıklayarak bağımsız Çizgi Editörü penceresini açabilirsiniz (her zaman Kalıp Editörü üzerinde durur).",
                                                "Düz çizgi, Basamak, J-eğrisi, Ters J ve S-eğrisi otomatik kapalı adım tabloları üretir; 'Çift May', 'Tek Sistem', 'Min May' ve 'Kavis derinliği' desteklenir.",
                                                "Sağdaki canlı grafikte sağ tıkla kontrol noktası ekleyip sürükleyerek özel kavis çizebilir, .FormCurve dosyası yükleyip kaydedebilirsiniz.",
                                            ]
                                        },
                                    );
                                    help_section(
                                        ui,
                                        tr_en(
                                            "Çizgi Özellikleri & M1plus'tan Modül Sürükle-Bırak",
                                            "Line Properties & Drag-and-Drop from M1plus",
                                        ),
                                        if is_en() {
                                            &[
                                                "Click a Function cell or the properties button in Line Editor to open the 8-tab window (General, Narrowing, Widening, Bind-off, Fade-out, Start, End, Connections).",
                                                "Drag any module from Stoll M1plus Module Explorer and drop it onto structure rows in 'Module arrangement' or the 'Module:' dropdown across all 6 module tabs.",
                                                "Pattern-local modules outside the Stoll database are also recognized automatically by name and saved into the .shp file.",
                                            ]
                                        } else {
                                            &[
                                                "Fonksiyon hücresine veya Çizgi Editörü içindeki özellik butonuna tıklayarak 8 sekmeli (Genel, Reglan, Artırma, Remayözleme, Kenar düzeltme, Başlama, Bitiş, Bağlantılar) pencereyi açabilirsiniz.",
                                                "Stoll M1plus Modül Gezgini'nden herhangi bir modülü sürükleyip 6 modül sekmesinin tamamında soldaki 'Modül düzeni' örgü türü satırlarına veya sağdaki 'Modül:' asansörüne bırakabilirsiniz.",
                                                "Stoll veritabanı dışındaki desen içi yerel modüller de adıyla otomatik tanınır ve .shp dosyasına kaydedilir.",
                                            ]
                                        },
                                    );
                                }
                                3 => {
                                    help_section(
                                        ui,
                                        tr_en(
                                            "Kalıp Karşılaştırma (Hayalet Modu)",
                                            "Shape Comparison (Ghost Mode)",
                                        ),
                                        if is_en() {
                                            &[
                                                "Click 'Compare' on the toolbar to overlay all open shapes or multiple .shp/.shv files on top of each other.",
                                                "Click any shape card (or Base radio) on the right list to set it as Base: Base is drawn solid, others automatically become dashed ghosts.",
                                                "Alignment (Bottom Center / Top Center), Delta Mode (vs. Base / vs. Previous Size grading jump) and Element filter (All or Neckline only, etc.) update live.",
                                                "Temporarily adjust density in Compare mode without modifying the real shapes, and click 'Back to Editor' to edit the selected Base shape directly.",
                                            ]
                                        } else {
                                            &[
                                                "Araç çubuğundaki 'Karşılaştır' butonuyla açık tüm kalıpları veya birden fazla .shp/.shv dosyasını üst üste bindirerek inceleyebilirsiniz.",
                                                "Sağdaki listede herhangi bir kalıp kartına (veya Baz radyosuna) tıklayarak o kalıbı Baz yapabilirsiniz: Baz net düz çizgi, diğerleri otomatik hayalet (kesikli) olur.",
                                                "Hizalama (Alt Orta / Üst Orta), Fark Modu (Baz'a Göre / Önceki Bedene Göre serileme sıçraması) ve Eleman filtresi (Tümü veya sadece Yaka Kesimi vb.) anlık çalışır.",
                                                "Karşılaştırmada üst yoğunluğu geçici olarak değiştirip gerçek kalıplara zarar vermeden test edebilir, 'Editöre Dön' ile seçili Baz kalıbı doğrudan düzenlemeye geçebilirsiniz.",
                                            ]
                                        },
                                    );
                                }
                                _ => {
                                    // Tab 4: Kısayollar (Clean 2-column table)
                                    let groups: &[(&str, &[(&str, &str)])] = if is_en() {
                                        &[
                                            (
                                                "File & Multi-Shape",
                                                &[
                                                    ("Ctrl + N", "Create new blank shape"),
                                                    ("Ctrl + O", "Open shape(s) (multi-select supported)"),
                                                    ("Ctrl + S", "Save active shape"),
                                                    ("Ctrl + Shift + S", "Save all modified open shapes"),
                                                    ("F12", "Save As"),
                                                    ("Ctrl + Tab", "Switch to next open shape"),
                                                    ("Ctrl + Shift + Tab", "Switch to previous open shape"),
                                                    ("Ctrl + W", "Close active shape"),
                                                    ("Alt + F4", "Exit application"),
                                                ],
                                            ),
                                            (
                                                "Table & Editing",
                                                &[
                                                    ("Ctrl + Z / Ctrl + Y", "Undo / Redo (isolated per shape)"),
                                                    ("Insert", "Insert new row/marker before selected"),
                                                    ("Delete", "Delete selected row(s)"),
                                                    ("Ctrl + C", "Copy selected row(s)"),
                                                    ("Ctrl + V", "Paste overwrite copied rows"),
                                                    ("Ctrl + Shift + V", "Insert + paste copied rows"),
                                                    ("Esc", "Clear selection / cancel active edit"),
                                                ],
                                            ),
                                            (
                                                "View & Mouse",
                                                &[
                                                    ("F1", "Open this Help & Shortcuts window"),
                                                    ("F7 / F8", "Switch to Left / Right lines table"),
                                                    ("F9 / F10", "Switch to Left / Right markers table"),
                                                    ("Mouse Wheel", "Zoom in / out on 2D canvas; cycle dropdowns"),
                                                    ("Shift + Click / Ctrl + Click", "Range or multi-row selection in table"),
                                                    ("File Drag & Drop", "Single file: open | Multiple files: open in Compare mode"),
                                                ],
                                            ),
                                        ]
                                    } else {
                                        &[
                                            (
                                                "Dosya & Çoklu Kalıp",
                                                &[
                                                    ("Ctrl + N", "Yeni boş kalıp aç"),
                                                    ("Ctrl + O", "Kalıp aç (çoklu seçim destekli)"),
                                                    ("Ctrl + S", "Aktif kalıbı kaydet"),
                                                    ("Ctrl + Shift + S", "Açık tüm değiştirilmiş kalıpları kaydet"),
                                                    ("F12", "Farklı adla kaydet"),
                                                    ("Ctrl + Tab", "Sonraki açık kalıba geç"),
                                                    ("Ctrl + Shift + Tab", "Önceki açık kalıba geç"),
                                                    ("Ctrl + W", "Aktif kalıbı kapat"),
                                                    ("Alt + F4", "Uygulamadan çık"),
                                                ],
                                            ),
                                            (
                                                "Tablo & Düzenleme",
                                                &[
                                                    ("Ctrl + Z / Ctrl + Y", "Geri al / İleri al (kalıp bazlı izole)"),
                                                    ("Insert", "Seçili satırın önüne yeni satır/işaret ekle"),
                                                    ("Delete", "Seçili satır(lar)ı sil"),
                                                    ("Ctrl + C", "Seçili satır(lar)ı kopyala"),
                                                    ("Ctrl + V", "Kopyalanan satırları üzerine yapıştır"),
                                                    ("Ctrl + Shift + V", "Kopyalanan satırları araya ekle + yapıştır"),
                                                    ("Esc", "Seçimi kaldır / aktif düzenlemeyi iptal et"),
                                                ],
                                            ),
                                            (
                                                "Görünüm & Fare",
                                                &[
                                                    ("F1", "Bu Yardım ve Kısayollar penceresini aç"),
                                                    ("F7 / F8", "Sol / Sağ çizgiler tablosuna geç"),
                                                    ("F9 / F10", "Sol / Sağ işaretler tablosuna geç"),
                                                    ("Fare Tekerleği", "2D tuvalde yakınlaştır / uzaklaştır; açılır listelerde hızlı gezin"),
                                                    ("Shift + Tık / Ctrl + Tık", "Tabloda aralık veya çoklu satır seçimi"),
                                                    ("Dosya Sürükle-Bırak", "Tek dosya: aç | Çoklu dosya: Karşılaştırma modunda aç"),
                                                ],
                                            ),
                                        ]
                                    };
                                    for (g_idx, (g_title, rows)) in groups.iter().enumerate() {
                                        ui.label(
                                            egui::RichText::new(*g_title)
                                                .font(bold_font(11.5))
                                                .color(colors::WIN_BLUE),
                                        );
                                        ui.add_space(2.0);
                                        egui::Grid::new(("help_sc_grid", g_idx))
                                            .num_columns(2)
                                            .spacing([14.0, 3.0])
                                            .striped(true)
                                            .show(ui, |ui| {
                                                for (k, desc) in *rows {
                                                    ui.label(
                                                        egui::RichText::new(*k)
                                                            .font(bold_font(10.5))
                                                            .color(colors::TEXT_BLACK),
                                                    );
                                                    ui.label(
                                                        egui::RichText::new(*desc)
                                                            .font(regular_font(10.5))
                                                            .color(colors::TEXT_BLACK),
                                                    );
                                                    ui.end_row();
                                                }
                                            });
                                        ui.add_space(8.0);
                                    }
                                }
                            }
                        });

                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(format!(
                                "{} v{CURRENT_VERSION}",
                                tr_en("Stoll Kalıp Editörü", "Stoll Shape Editor")
                            ))
                            .font(regular_font(10.0))
                            .color(colors::TEXT_SECONDARY),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if win32_button(ui, tr_en("Kapat", "Close"), vec2(78.0, 24.0), true)
                                .clicked()
                            {
                                self.state.help_open = false;
                            }
                        });
                    });
                },
            );
            if !open {
                self.state.help_open = false;
            }
        }
        // 12. Modern Studio Settings Popover (`Kalıp Ayarları`)
        let mut settings_actions: Vec<AppAction> = Vec::new();
        show_settings_popover(
            ctx,
            &mut self.doc,
            &self.catalog,
            &mut self.undo,
            &mut self.state,
            &mut settings_actions,
        );
        if !settings_actions.is_empty() {
            self.execute_actions(ctx, settings_actions);
        }
        show_blocking_warning_modal(ctx, &mut self.state);

        // 12b. Startup Update Available prompt (asks on every launch unless hidden in Settings)
        let su_now = self
            .self_update_state
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();
        if matches!(su_now, SelfUpdateState::Restarting) {
            self.allow_close = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        let avail_release: Option<ReleaseInfo> = self
            .update_status
            .lock()
            .ok()
            .and_then(|g| match &*g {
                UpdateStatus::UpdateAvailable(info) => Some(info.clone()),
                _ => None,
            });
        if let Some(ref rel) = avail_release {
            let is_hidden = self
                .state
                .user_settings
                .ignored_update_version
                .as_deref()
                == Some(rel.tag_name.as_str());
            if self.capture.is_none()
                && !is_hidden
                && self.update_prompt_shown_for_tag.as_deref() != Some(rel.tag_name.as_str())
            {
                self.update_prompt_shown_for_tag = Some(rel.tag_name.clone());
                self.update_prompt_open = true;
            }
        }
        if self.update_prompt_open {
            if let Some(rel) = avail_release {
                let mut open = self.update_prompt_open;
                let busy = su_now.is_busy();
                if !busy
                    && !ctx.wants_keyboard_input()
                    && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape))
                {
                    open = false;
                }
                show_modal_backdrop(ctx, "update_prompt_backdrop", false);
                let mut trigger_update = false;
                egui::Window::new(tr_en("Yeni Güncelleme Mevcut", "New Update Available"))
                    .id(egui::Id::new("startup_update_prompt_modal"))
                    .open(&mut open)
                    .collapsible(false)
                    .resizable(false)
                    .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                    .fixed_size(vec2(480.0, 292.0))
                    .frame(
                        Frame::window(&ctx.style())
                            .fill(chrome_bg())
                            .stroke(Stroke::new(1.0_f32, colors::BORDER_DARK))
                            .inner_margin(Margin::same(14)),
                    )
                    .show(ctx, |ui| {
                        let rel_hdr = if is_en() {
                            format!("Stoll Shape Editor {} has been released!", rel.tag_name)
                        } else {
                            format!("Stoll Kalıp Editörü {} sürümü yayınlandı!", rel.tag_name)
                        };
                        ui.label(
                            egui::RichText::new(rel_hdr)
                                .font(bold_font(12.5))
                                .color(Color32::from_rgb(0x02, 0x84, 0xC7)),
                        );
                        ui.add_space(4.0);
                        let rel_sub = if is_en() {
                            format!("Current version: {CURRENT_VERSION}. You can download and update automatically (original Stoll files are never touched).")
                        } else {
                            format!("Mevcut sürümünüz: {CURRENT_VERSION}. İndirip otomatik güncelleyebilirsiniz (orijinal Stoll dosyalarına dokunulmaz).")
                        };
                        ui.label(
                            egui::RichText::new(rel_sub)
                                .font(regular_font(10.5))
                                .color(colors::TEXT_BLACK),
                        );

                        let summary = format_release_notes_summary(&rel.body_notes, 25, 2500);
                        if !summary.is_empty() {
                            ui.add_space(6.0);
                            Frame::NONE
                                .fill(colors::CARD_BG)
                                .corner_radius(ui_radius(4))
                                .stroke(Stroke::new(1.0_f32, colors::BORDER_LIGHT))
                                .inner_margin(Margin::symmetric(8, 6))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    egui::ScrollArea::vertical()
                                        .max_height(132.0)
                                        .show(ui, |ui| {
                                            ui.label(
                                                egui::RichText::new(summary)
                                                    .font(regular_font(10.5))
                                                    .color(colors::TEXT_BLACK),
                                            );
                                        });
                                });
                        }

                        show_self_update_status_ui(ui, &su_now, self.update_unsaved_warn);

                        ui.add_space(10.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            let show_browser_btn = matches!(su_now, SelfUpdateState::Error(_));
                            let total_btn_w = if show_browser_btn {
                                180.0 + 8.0 + 96.0 + 8.0 + 118.0
                            } else {
                                180.0 + 8.0 + 96.0
                            };
                            let left_pad = ((ui.available_width() - total_btn_w) * 0.5).max(0.0);
                            if left_pad > 0.0 {
                                ui.add_space(left_pad);
                            }
                            let btn_lbl = if busy {
                                tr_en("Güncelleniyor...", "Updating...")
                            } else {
                                tr_en("Şimdi İndir ve Güncelle", "Download & Update Now")
                            };
                            let upd_btn = egui::Button::new(
                                egui::RichText::new(btn_lbl)
                                    .font(bold_font(11.0))
                                    .color(if busy {
                                        colors::TEXT_SECONDARY
                                    } else {
                                        colors::TEXT_BLACK
                                    }),
                            )
                            .fill(Color32::from_rgb(0xE1, 0xE1, 0xE1))
                            .stroke(Stroke::new(1.5_f32, colors::WIN_BLUE))
                            .corner_radius(CornerRadius::ZERO)
                            .min_size(vec2(180.0, 26.0));
                            if ui.add_enabled(!busy, upd_btn).clicked() {
                                trigger_update = true;
                            }
                            if win32_button(
                                ui,
                                tr_en("Daha Sonra", "Later"),
                                vec2(96.0, 26.0),
                                !busy,
                            )
                            .clicked()
                            {
                                self.update_prompt_open = false;
                            }
                            if show_browser_btn {
                                if win32_button(
                                    ui,
                                    tr_en("Tarayıcıdan İndir", "Download in Browser"),
                                    vec2(126.0, 26.0),
                                    true,
                                )
                                .clicked()
                                {
                                    open_url_in_browser(&rel.download_url);
                                }
                            }
                        });
                    });
                if trigger_update {
                    self.start_self_update(ctx, rel);
                }
                if !open && !busy {
                    self.update_prompt_open = false;
                }
            } else {
                self.update_prompt_open = false;
            }
        }

        // 13. Startup M1plus Default Editor prompt (no daily mute on X / Şimdi Değil)
        if !self.update_prompt_open
            && self.state.m1_prompt_open
            && !self.m1_prompt_targets.is_empty()
        {
            let mut open = self.state.m1_prompt_open;
            if !ctx.wants_keyboard_input()
                && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape))
            {
                open = false;
            }
            show_modal_backdrop(ctx, "m1_prompt_backdrop", false);
            let vers: String = self
                .m1_prompt_targets
                .iter()
                .map(|i| i.version_label.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            egui::Window::new(tr_en(
                "M1plus Varsayılan Kalıp Editörü",
                "M1plus Default Shape Editor",
            ))
            .id(egui::Id::new("m1_integration_prompt_modal"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .fixed_size(vec2(450.0, 178.0))
            .frame(
                Frame::window(&ctx.style())
                    .fill(chrome_bg())
                    .stroke(Stroke::new(1.0_f32, colors::BORDER_DARK))
                    .inner_margin(Margin::same(14)),
            )
            .show(ctx, |ui| {
                let only_updates = self
                    .m1_prompt_targets
                    .iter()
                    .all(|i| i.status == M1EditorStatus::OurEditorDifferentVersion);
                let heading = if only_updates {
                    if is_en() {
                        format!("The editor copy inside M1plus ({vers}) is an older version.")
                    } else {
                        format!("M1plus ({vers}) içindeki editör kopyası eski sürüm.")
                    }
                } else if is_en() {
                    format!("Stoll M1plus ({vers}) detected on your computer.")
                } else {
                    format!("Bilgisayarınızda Stoll M1plus ({vers}) tespit edildi.")
                };
                let body = if only_updates {
                    if is_en() {
                        format!("Update the copy inside M1plus to the new version ({CURRENT_VERSION})?\nYour original vecformeditor_orj.exe backup will be preserved.")
                    } else {
                        format!("M1plus içindeki kopya yeni sürüme ({CURRENT_VERSION}) güncellensin mi?\nOrijinal vecformeditor_orj.exe yedeğiniz korunacaktır.")
                    }
                } else {
                    tr_en(
                        "M1plus içinde K tuşuna basıldığında Stoll Kalıp Editörü'nün açılmasını ister misiniz?\nOrijinal vecformeditor.exe dosyası vecformeditor_orj.exe olarak yedeklenir; istediğiniz zaman Ayarlar'dan eski editöre geri dönebilirsiniz.",
                        "Would you like Stoll Shape Editor to open when pressing K inside M1plus?\nThe original vecformeditor.exe is backed up as vecformeditor_orj.exe; you can restore the original editor anytime from Settings.",
                    )
                    .to_string()
                };
                let ok_lbl = if only_updates {
                    tr_en("Evet, Güncelle", "Yes, Update")
                } else {
                    tr_en("Evet, Varsayılan Yap", "Yes, Set Default")
                };

                ui.label(
                    egui::RichText::new(heading)
                        .font(bold_font(12.5))
                        .color(colors::TEXT_BLACK),
                );
                ui.add_space(6.0);
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(body)
                            .font(regular_font(11.0))
                            .color(colors::TEXT_BLACK),
                    )
                    .wrap(),
                );
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let total_btn_w = if only_updates {
                        146.0 + 8.0 + 96.0
                    } else {
                        146.0 + 8.0 + 96.0 + 8.0 + 118.0
                    };
                    let left_pad = ((ui.available_width() - total_btn_w) * 0.5).max(0.0);
                    if left_pad > 0.0 {
                        ui.add_space(left_pad);
                    }
                    if win32_button(ui, ok_lbl, vec2(146.0, 26.0), true).clicked() {
                        if stoll_kalip_editoru::m1_integration::is_m1plus_running() {
                            self.state.blocking_warning_modal = Some((
                                tr_en("Stoll M1plus Açık", "Stoll M1plus Running").to_string(),
                                tr_en(
                                    "M1plus içindeki editör ve M1plus Eklentisi'nin sorunsuz güncellenebilmesi için lütfen önce Stoll M1plus'ı kaydedip kapatın, ardından tekrar deneyin.",
                                    "To update the M1plus editor and M1plus Add-on cleanly, please save and close Stoll M1plus first, then try again.",
                                )
                                .to_string(),
                            ));
                        } else if stoll_kalip_editoru::m1_integration::is_old_stoll_editor_running()
                        {
                            self.state.blocking_warning_modal = Some((
                                tr_en(
                                    "Eski Stoll Kalıp Editörü Açık",
                                    "Old Stoll Shape Editor Running",
                                )
                                .to_string(),
                                tr_en(
                                    "M1plus içindeki kalıp editörünü güncelleyebilmek için lütfen önce açık olan eski Stoll kalıp editörünü kapatın, ardından tekrar deneyin.",
                                    "Please close the open legacy Stoll shape editor before updating the M1plus editor, then try again.",
                                )
                                .to_string(),
                            ));
                        } else {
                            let mut last_err: Option<String> = None;
                            let mut ok_count = 0usize;
                            for inst in &self.m1_prompt_targets {
                                match install_our_editor_to_m1(&inst.bin_dir) {
                                    Ok(_) => ok_count += 1,
                                    Err(e) => last_err = Some(e),
                                }
                            }
                            if let Some(err) = last_err {
                                self.state.set_status(err, true);
                            } else if ok_count > 0 {
                                self.state.set_status(
                                    if is_en() {
                                        format!("Default shape editor set for M1plus ({vers}).")
                                    } else {
                                        format!(
                                            "M1plus ({vers}) için varsayılan kalıp editörü ayarlandı."
                                        )
                                    },
                                    false,
                                );
                            }
                            stoll_kalip_editoru::doubling_addon::invalidate_m1_and_addon_cache();
                            self.state.m1_prompt_open = false;
                        }
                    }
                    if win32_button(
                        ui,
                        tr_en("Şimdi Değil", "Not Now"),
                        vec2(96.0, 26.0),
                        true,
                    )
                    .clicked()
                    {
                        self.state.m1_prompt_open = false;
                    }
                    if !only_updates
                        && win32_button(
                            ui,
                            tr_en("Bir Daha Sorma", "Don't Ask Again"),
                            vec2(118.0, 26.0),
                            true,
                        )
                        .clicked()
                    {
                        self.state.user_settings.m1_prompt_skip_version =
                            Some(CURRENT_VERSION.to_string());
                        let _ = self.state.user_settings.save();
                        self.state.m1_prompt_open = false;
                    }
                });
            });
            if !open {
                self.state.m1_prompt_open = false;
            }
        }

        if let Some(pending_info) = self.pending_update_after_m1_close.clone() {
            let mut retry_update = false;
            let mut cancel_update = false;
            let mut open = true;
            show_modal_backdrop(ctx, "pending_update_m1_backdrop", false);
            egui::Window::new(tr_en("Stoll M1plus Açık", "Stoll M1plus Running"))
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .fixed_size(vec2(430.0, 148.0))
                .frame(
                    egui::Frame::window(&ctx.style())
                        .fill(colors::CARD_BG)
                        .stroke(Stroke::new(1.0_f32, colors::BORDER_DARK)),
                )
                .show(ctx, |ui| {
                    ui.add_space(6.0);
                    ui.label(
                        egui::RichText::new(tr_en(
                            "Güncelleme ile birlikte M1plus Eklentisi'nin de güncellenmesi için lütfen önce Stoll M1plus'ı (ve eski Stoll kalıp editörünü) kaydedip kapatın, ardından tekrar deneyin.",
                            "To update the M1plus Add-on along with the editor, please save and close Stoll M1plus (and the old Stoll shape editor) first, then try again.",
                        ))
                        .font(regular_font(11.0))
                        .color(colors::TEXT_BLACK),
                    );
                    ui.add_space(14.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        let total_w = 190.0 + 8.0 + 96.0;
                        let pad = ((ui.available_width() - total_w) * 0.5).max(0.0);
                        if pad > 0.0 {
                            ui.add_space(pad);
                        }
                        if win32_button(
                            ui,
                            tr_en("M1plus Kapatıldı, Güncelle", "M1plus Closed, Update"),
                            vec2(190.0, 26.0),
                            true,
                        )
                        .clicked()
                        {
                            retry_update = true;
                        }
                        if win32_button(
                            ui,
                            tr_en("İptal", "Cancel"),
                            vec2(96.0, 26.0),
                            true,
                        )
                        .clicked()
                        {
                            cancel_update = true;
                        }
                    });
                });
            if retry_update {
                if stoll_kalip_editoru::m1_integration::is_m1plus_running()
                    || stoll_kalip_editoru::m1_integration::is_old_stoll_editor_running()
                {
                    self.state.set_status(
                        tr_en(
                            "Stoll M1plus veya eski Stoll kalıp editörü hâlâ açık. Lütfen kapatıp tekrar deneyin.",
                            "Stoll M1plus or the old Stoll shape editor is still running. Please close it and try again.",
                        ),
                        true,
                    );
                } else {
                    self.start_self_update(ctx, pending_info);
                }
            } else if cancel_update || !open {
                self.pending_update_after_m1_close = None;
            }
        }
    }
}

fn show_self_update_status_ui(
    ui: &mut egui::Ui,
    su: &SelfUpdateState,
    unsaved_warn: bool,
) {
    if unsaved_warn {
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new(tr_en(
                "Kaydedilmemiş kalıp değişikliğiniz var. Önce kaydedin (Ctrl+S), sonra güncelleyin.",
                "You have unsaved shape changes. Save first (Ctrl+S), then update.",
            ))
            .font(bold_font(10.5))
            .color(colors::STATUS_ERR_RED),
        );
    }
    match su {
        SelfUpdateState::Idle => {}
        SelfUpdateState::Downloading { downloaded, total } => {
            ui.add_space(6.0);
            let mb = *downloaded as f64 / (1024.0 * 1024.0);
            let (frac, text) = if let Some(tot) = total.filter(|&t| t > 0) {
                let f = (*downloaded as f32 / tot as f32).clamp(0.0, 1.0);
                let tot_mb = tot as f64 / (1024.0 * 1024.0);
                (
                    f,
                    if is_en() {
                        format!("Downloading: {mb:.1} / {tot_mb:.1} MB ({:.0}%)", f * 100.0)
                    } else {
                        format!("İndiriliyor: {mb:.1} / {tot_mb:.1} MB (%{:.0})", f * 100.0)
                    },
                )
            } else if is_en() {
                (0.0, format!("Downloading: {mb:.1} MB..."))
            } else {
                (0.0, format!("İndiriliyor: {mb:.1} MB..."))
            };
            ui.add(egui::ProgressBar::new(frac).text(text).desired_height(16.0));
        }
        SelfUpdateState::Extracting => {
            ui.add_space(6.0);
            ui.add(
                egui::ProgressBar::new(0.92)
                    .text(tr_en(
                        "ZIP paketi açılıyor ve doğrulanıyor...",
                        "Extracting and verifying ZIP package...",
                    ))
                    .desired_height(16.0),
            );
        }
        SelfUpdateState::Installing => {
            ui.add_space(6.0);
            ui.add(
                egui::ProgressBar::new(0.98)
                    .text(tr_en(
                        "Güncelleniyor ve yeniden başlatılıyor...",
                        "Updating and restarting...",
                    ))
                    .desired_height(16.0),
            );
        }
        SelfUpdateState::Restarting => {
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new(tr_en(
                    "Yeni sürüm başlatılıyor...",
                    "Launching new version...",
                ))
                .font(bold_font(10.5))
                .color(colors::STATUS_OK_GREEN),
            );
        }
        SelfUpdateState::Error(err) => {
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new(format!(
                    "{}: {err}",
                    tr_en("Güncelleme hatası", "Update error")
                ))
                .font(regular_font(10.5))
                .color(colors::STATUS_ERR_RED),
            );
        }
    }
}

impl KalipEditorApp {
    fn start_self_update(&mut self, ctx: &egui::Context, info: ReleaseInfo) {
        flush_active_grid_edit(&mut self.doc, &mut self.undo, &mut self.state);
        let any_dirty = self.doc.dirty
            || self
                .open_docs
                .iter()
                .enumerate()
                .any(|(i, slot)| i != self.active_doc_idx && slot.doc.dirty);
        if any_dirty {
            self.update_unsaved_warn = true;
            self.state.set_status(
                tr_en(
                    "Güncellemeden önce kaydedilmemiş kalıplarınızı kaydedin (Ctrl+S).",
                    "Save your unsaved shapes before updating (Ctrl+S).",
                ),
                true,
            );
            return;
        }
        self.update_unsaved_warn = false;
        let custom_df = self
            .state
            .user_settings
            .custom_stoll_defaultform_path
            .clone();
        if stoll_kalip_editoru::m1_integration::is_m1plus_running()
            || stoll_kalip_editoru::m1_integration::is_old_stoll_editor_running()
        {
            self.pending_update_after_m1_close = Some(info);
            return;
        }
        self.pending_update_after_m1_close = None;
        let reopen_file = self.doc.file_path.clone();
        let ctx_clone = ctx.clone();
        spawn_self_update(
            info,
            reopen_file,
            custom_df,
            Arc::clone(&self.self_update_state),
            move || {
                ctx_clone.request_repaint();
            },
        );
    }
}

impl KalipEditorApp {
    fn apply_startup_window_placement(&mut self, ctx: &egui::Context) -> bool {
        let Some(p) = self.pending_startup_placement else {
            return false;
        };
        let ppp = ctx.pixels_per_point().max(0.5);
        let outer_rect = ctx.input(|i| i.viewport().outer_rect);
        let pos_matches = outer_rect
            .map(|r| {
                let cur_x = (r.min.x * ppp).round() as i32;
                let cur_y = (r.min.y * ppp).round() as i32;
                (cur_x - p.x).abs() <= 4 && (cur_y - p.y).abs() <= 4
            })
            .unwrap_or(false);

        if !pos_matches && self.startup_settle_frames < 3 {
            ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(
                p.x as f32 / ppp,
                p.y as f32 / ppp,
            )));
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(
                p.w as f32 / ppp,
                p.h as f32 / ppp,
            )));
            self.startup_settle_frames += 1;
            ctx.request_repaint();
            return true;
        }

        if p.maximized {
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
        }
        self.pending_startup_placement = None;
        true
    }

    fn track_window_geometry(&mut self, ctx: &egui::Context) {
        let (outer_rect, inner_rect, maximized, minimized) = ctx.input(|i| {
            let vp = i.viewport();
            (vp.outer_rect, vp.inner_rect, vp.maximized, vp.minimized)
        });
        if minimized == Some(true) {
            return;
        }

        let is_max = maximized.unwrap_or(false);
        let ppp = ctx.pixels_per_point().max(0.5);

        if !is_max {
            if let (Some(out_r), Some(in_r)) = (outer_rect, inner_rect) {
                let x = (out_r.min.x * ppp).round() as i32;
                let y = (out_r.min.y * ppp).round() as i32;
                let w = (in_r.width() * ppp).round() as i32;
                let h = (in_r.height() * ppp).round() as i32;
                if w >= 400 && h >= 300 && (-20000..=20000).contains(&x) && (-20000..=20000).contains(&y) {
                    self.last_normal_window_rect = Some((x, y, w, h));
                }
            }
        } else if let Some(out_r) = outer_rect {
            // If maximized window moved to a different monitor (e.g. Win+Shift+Arrow),
            // relocate the saved normal restore rect onto that same monitor so next startup
            // restores and maximizes on that monitor.
            let cx = (out_r.center().x * ppp).round() as i32;
            let cy = (out_r.center().y * ppp).round() as i32;
            if let Some((cur_hmon, cur_work)) = monitor_work_area_for_rect(cx - 8, cy - 8, 16, 16) {
                let normal_same_mon = self
                    .last_normal_window_rect
                    .and_then(|(nx, ny, nw, nh)| monitor_work_area_for_rect(nx, ny, nw, nh))
                    .is_some_and(|(h, _)| h == cur_hmon);
                if !normal_same_mon {
                    let (nw, nh) = self
                        .last_normal_window_rect
                        .map(|(_, _, w, h)| (w, h))
                        .unwrap_or((1360, 860));
                    self.last_normal_window_rect =
                        Some(relocate_rect_into_work_area(nw, nh, cur_work));
                }
            }
        }

        let desired_x = self.last_normal_window_rect.map(|r| r.0);
        let desired_y = self.last_normal_window_rect.map(|r| r.1);
        let desired_w = self.last_normal_window_rect.map(|r| r.2);
        let desired_h = self.last_normal_window_rect.map(|r| r.3);

        let changed = self.state.user_settings.window_x != desired_x
            || self.state.user_settings.window_y != desired_y
            || self.state.user_settings.window_w != desired_w
            || self.state.user_settings.window_h != desired_h
            || self.state.user_settings.window_maximized != is_max;

        if changed {
            self.state.user_settings.window_x = desired_x;
            self.state.user_settings.window_y = desired_y;
            self.state.user_settings.window_w = desired_w;
            self.state.user_settings.window_h = desired_h;
            self.state.user_settings.window_maximized = is_max;
            self.window_save_deadline = Some(Instant::now() + Duration::from_millis(500));
        }

        if self
            .window_save_deadline
            .is_some_and(|deadline| Instant::now() >= deadline)
        {
            self.window_save_deadline = None;
            let _ = self.state.user_settings.save();
        }
    }

    fn persist_window_settings_now(&mut self) {
        if self.capture.is_some() {
            return;
        }
        self.window_save_deadline = None;
        let _ = self.state.user_settings.save();
    }
}

/// Sağdaki görsel yan menü: analog saat, dijital saat, tarih ve büyük butonlar.
fn show_side_menu(
    ctx: &egui::Context,
    compare_active: bool,
    state: &mut crate::ui::UiState,
    actions: &mut Vec<AppAction>,
    density_base_mm: f64,
) {
    let open_id = egui::Id::new("yan_menu_acik");
    let mut open = ctx.data(|d| d.get_temp::<bool>(open_id).unwrap_or(true));
    let frame = Frame::NONE
        .fill(Color32::from_rgb(0x17, 0x22, 0x3A))
        .inner_margin(Margin::same(8));

    if !open {
        egui::SidePanel::right("yan_menu_kapali")
            .exact_width(34.0)
            .resizable(false)
            .frame(frame)
            .show(ctx, |ui| {
                ui.vertical_centered_justified(|ui| {
                    if ui
                        .button("<<")
                        .on_hover_text(tr_en("Yan menüyü aç", "Open side menu"))
                        .clicked()
                    {
                        open = true;
                    }
                });
            });
    } else {
        egui::SidePanel::right("yan_menu_panel")
            .exact_width(178.0)
            .resizable(false)
            .frame(frame)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 3.0;
                    ui.visuals_mut().widgets.noninteractive.bg_stroke =
                        Stroke::new(1.0_f32, Color32::from_rgb(0x34, 0x44, 0x66));
                    if ui
                        .button(">>")
                        .on_hover_text(tr_en("Yan menüyü kapat", "Close side menu"))
                        .clicked()
                    {
                        open = false;
                    }

                    side_clock(ui);
                    ui.separator();

                    let blue = Color32::from_rgb(0x38, 0x8B, 0xFD);
                    let green = Color32::from_rgb(0x22, 0xB5, 0x73);
                    let orange = Color32::from_rgb(0xF0, 0x8C, 0x2E);
                    let gray = Color32::from_rgb(0x7F, 0x8E, 0xAB);
                    let teal = Color32::from_rgb(0x14, 0x9C, 0x90);
                    let edit = !compare_active;

                    if side_button(ui, tr_en("Hesap Makinesi", "Calculator"), orange, true) {
                        open_calculator();
                    }
                    if side_button(ui, tr_en("Yeni Kalıp", "New Shape"), blue, true) {
                        actions.push(AppAction::NewFile);
                    }
                    if side_button(ui, tr_en("Kalıp Aç (.shp)", "Open Shape (.shp)"), blue, true) {
                        actions.push(AppAction::OpenShp);
                    }
                    if side_button(ui, tr_en("Kaydet", "Save"), green, edit) {
                        actions.push(AppAction::Save);
                    }
                    if side_button(ui, tr_en("Farklı Kaydet", "Save As"), green, edit) {
                        actions.push(AppAction::SaveAs);
                    }
                    if side_button(ui, tr_en("Geri Al", "Undo"), gray, edit) {
                        actions.push(AppAction::Undo);
                    }
                    if side_button(ui, tr_en("İleri Al", "Redo"), gray, edit) {
                        actions.push(AppAction::Redo);
                    }
                    if side_button(ui, tr_en("Sol-Sağ İlmek (Tümü)", "Swap L-R (All)"), orange, edit) {
                        actions.push(AppAction::SwapLeftRightAll);
                    }
                    if side_button(
                        ui,
                        tr_en("Tüm Elemanları Göster", "Show All Elements"),
                        orange,
                        edit,
                    ) {
                        actions.push(AppAction::SelectAllElements);
                    }
                    if side_button(ui, tr_en("Kapat", "Close"), gray, true) {
                        actions.push(AppAction::Exit);
                    }

                    ui.separator();
                    // Üst menüdeki "Dil / Language" seçiminin aynısı.
                    ui.scope(|ui| {
                        ui.spacing_mut().interact_size.y = 24.0;
                        let widgets = &mut ui.visuals_mut().widgets;
                        for w in [&mut widgets.inactive, &mut widgets.hovered, &mut widgets.open] {
                            w.weak_bg_fill = teal;
                        }
                        ui.vertical_centered_justified(|ui| {
                            let title =
                                egui::RichText::new(tr_en("Dil / Language", "Language / Dil"))
                                    .font(bold_font(11.5))
                                    .color(Color32::WHITE);
                            ui.menu_button(title, |ui| {
                                ui.set_min_width(170.0);
                                for (value, name) in [
                                    (stoll_kalip_editoru::i18n::LangPreference::Auto, tr_en("Otomatik", "Auto")),
                                    (stoll_kalip_editoru::i18n::LangPreference::Tr, "Türkçe"),
                                    (stoll_kalip_editoru::i18n::LangPreference::En, "English"),
                                ] {
                                    let mut next_lang = state.user_settings.language;
                                    if ui.radio_value(&mut next_lang, value, name).clicked() {
                                        state.user_settings.language = value;
                                        actions.push(AppAction::LanguageChanged);
                                        ui.close_menu();
                                    }
                                }
                            });
                        });
                    });

                    ui.separator();
                    // Varsayılan Yap: yeşil, Kaldır (Orijinal): kırmızı.
                    side_m1_default_editor(
                        ui,
                        state,
                        Color32::from_rgb(0x16, 0x8A, 0x45),
                        Color32::from_rgb(0xC6, 0x28, 0x28),
                    );

                    // En alttaki "Ölçü" butonu: ilmek/may hesap formunu açar.
                    if side_button(ui, tr_en("Ölçü", "Measure"), blue, true) {
                        ui.ctx()
                            .data_mut(|d| d.insert_temp(egui::Id::new("olcu_formu_acik"), true));
                    }

                    // İki ayrı pencere (EXE kopyası) arasında eleman taşıma.
                    if side_button(ui, tr_en("Elemanı Seç Kopyala", "Send Element"), teal, true) {
                        ui.ctx()
                            .data_mut(|d| d.insert_temp(egui::Id::new("eleman_gonder_istek"), true));
                    }
                    if side_button(ui, tr_en("Kopyalanan Elemanı Al", "Receive Element"), gray, true) {
                        ui.ctx()
                            .data_mut(|d| d.insert_temp(egui::Id::new("eleman_al_istek"), true));
                    }

                    // Açık kalıbı istendiği zaman orijinal kopyalara ekler.
                    let yesil = Color32::from_rgb(0x16, 0x8A, 0x45);
                    if side_button(ui, tr_en("Orijinale Ekle", "Add to Originals"), yesil, true) {
                        ui.ctx()
                            .data_mut(|d| d.insert_temp(egui::Id::new("orijinale_ekle_istek"), true));
                    }

                    // Kayıtlı orijinal kopyaların listesi (yeni pencere).
                    if side_button(ui, tr_en("Orijinal Kopyalar", "Original Copies"), gray, true) {
                        ui.ctx().data_mut(|d| {
                            d.remove::<Vec<PathBuf>>(egui::Id::new("orijinal_liste_veri"));
                            d.insert_temp(egui::Id::new("orijinal_liste_acik"), true);
                        });
                    }

                    // Kopyalanan tüm çizgileri yapıştırır; eksik satırları kendisi ekler.
                    let purple = Color32::from_rgb(0x7C, 0x3A, 0xED);
                    let can_fill = edit
                        && state.table_mode.is_lines()
                        && !state.copied_lines.is_empty();
                    if side_button(
                        ui,
                        tr_en("Satır Ekleyerek Yapıştır", "Paste (Add Rows)"),
                        purple,
                        can_fill,
                    ) {
                        ui.ctx().data_mut(|d| {
                            d.insert_temp(egui::Id::new("paste_fill_lines_req"), true)
                        });
                    }

                    ui.separator();
                    kayan_yazi(ui);
                });
            });
    }

    ctx.data_mut(|d| d.insert_temp(open_id, open));
    show_olcu_window(ctx, actions, density_base_mm);
}

/// Ölçü formundaki parça alanları: (Etiket, true = EN PANEL / false = BOY PANEL).
const OLCU_PARCALAR: [(&str, &str, bool); 9] = [
    ("BEDEN ENİ :", "BODY WIDTH :", true),
    ("REGLAN ALTI BOY :", "UNDER RAGLAN LENGTH :", false),
    ("KOL EVİ :", "ARMHOLE :", false),
    ("ENSE ENİ :", "BACK NECK WIDTH :", true),
    ("YAKA BOYU :", "NECK DEPTH :", false),
    ("KOL AĞZI ENİ :", "CUFF WIDTH :", true),
    ("PAZI :", "BICEPS :", true),
    ("ARTIRMA BOYU :", "INCREASE LENGTH :", false),
    ("ARTIRMA ENİ :", "INCREASE WIDTH :", true),
];

/// Değerler:
/// [0..6]  -> EN CM, EN MAY, BOY CM, BOY MAY, EN GİR CM, BOY GİR CM
/// [6..15] -> 9 parça ölçüsünün CM girişleri
type OlcuValues = [String; 15];

/// Değerlerin kalıcı olarak saklandığı dosya (Windows: %APPDATA%\StollKalipEditoru\olcu.txt).
fn olcu_file_path() -> Option<PathBuf> {
    let base = std::env::var_os("APPDATA").or_else(|| std::env::var_os("HOME"))?;
    Some(PathBuf::from(base).join("StollKalipEditoru").join("olcu.txt"))
}

/// Dosya satırı: 14GG;en_cm;en_may;boy_cm;boy_may;en_gir_cm;boy_gir_cm;parca1;...;parca9
fn load_olcu_values() -> std::io::Result<OlcuValues> {
    let mut values = OlcuValues::default();
    let Some(path) = olcu_file_path() else {
        return Ok(values);
    };
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(values),
        Err(err) => return Err(err),
    };
    for line in text.lines() {
        let mut parts = line.split(';');
        let gauge = parts.next().unwrap_or("");
        if gauge == "14GG" || gauge == "14G" {
            for value in values.iter_mut() {
                *value = parts.next().unwrap_or("").to_string();
            }
            break;
        }
    }
    Ok(values)
}

fn save_olcu_values(values: &OlcuValues) -> std::io::Result<()> {
    let path = olcu_file_path().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::NotFound, "APPDATA")
    })?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let clean = values.clone().map(|s| s.replace(';', ""));
    let text = format!("14GG;{}\n", clean.join(";"));
    let temp = path.with_extension("tmp");
    std::fs::write(&temp, text)?;
    std::fs::rename(temp, path)
}

/// 14GG EN / BOY tablosu + altındaki 9 parça ölçüsü hesaplama alanı.
fn olcu_14gg_panel(ui: &mut egui::Ui, values: &mut OlcuValues) -> bool {
    let parse = |text: &str| {
        text.trim()
            .replace(',', ".")
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite() && *v > 0.0)
    };
    let format = |value: Option<f64>| match value {
        Some(v) => format!("{v:.2}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_string(),
        None => String::new(),
    };
    let format_2 = |value: Option<f64>| match value {
        Some(v) => format!("{v:.2}"),
        None => String::new(),
    };
    let text = |s: &str| egui::RichText::new(s).font(bold_font(12.0));
    let mut changed = false;

    let en_name_bg = Color32::from_rgb(0xFF, 0xFF, 0x00);
    let en_cm_bg = Color32::from_rgb(0xFF, 0x80, 0x00);
    let en_may_bg = Color32::from_rgb(0xFF, 0xC0, 0xC0);

    let boy_name_bg = Color32::from_rgb(0xC0, 0xFF, 0xFF);
    let boy_cm_bg = Color32::from_rgb(0xC0, 0xC0, 0xFF);
    let boy_may_bg = Color32::from_rgb(0x80, 0x40, 0x40);

    ui.group(|ui| {
        ui.vertical(|ui| {
            ui.label(egui::RichText::new(tr_en("KALIP", "SHAPE")).font(bold_font(18.0)));
            egui::Grid::new("olcu_tablosu_14gg")
                .spacing(vec2(6.0, 6.0))
                .show(ui, |ui| {
                    ui.label("");
                    ui.label(text("CM"));
                    ui.label(text(tr_en("MAY", "ST")));
                    ui.label(text(tr_en("MAY/2", "ST/2")));
                    ui.label(text("1 CM"));
                    ui.label(text(tr_en("GİR CM", "IN CM")));
                    ui.label(text(tr_en("SONUÇ", "RESULT")));
                    ui.end_row();

                    let rows = [
                        (
                            tr_en("EN PANEL :", "WIDTH :"),
                            en_name_bg,
                            en_cm_bg,
                            en_may_bg,
                            Color32::BLACK,
                        ),
                        (
                            tr_en("BOY PANEL :", "LENGTH :"),
                            boy_name_bg,
                            boy_cm_bg,
                            boy_may_bg,
                            Color32::WHITE,
                        ),
                    ];

                    for (row, (name, name_bg, cm_bg, may_bg, may_color)) in
                        rows.into_iter().enumerate()
                    {
                        ui.label(text(name).color(Color32::BLACK).background_color(name_bg));
                        let cm_index = row * 2;
                        let may_index = row * 2 + 1;

                        for (index, bg, color) in [
                            (cm_index, cm_bg, Color32::BLACK),
                            (may_index, may_bg, may_color),
                        ] {
                            changed |= ui
                                .add(
                                    egui::TextEdit::singleline(&mut values[index])
                                        .id(egui::Id::new(("olcu_giris_14gg", row, index)))
                                        .desired_width(50.0)
                                        .font(bold_font(14.0))
                                        .text_color(color)
                                        .background_color(bg),
                                )
                                .changed();
                        }

                        let cm = parse(&values[cm_index]);
                        let may = parse(&values[may_index]);
                        let half = format(may.map(|m| m / 2.0));
                        let per_cm = format_2(may.zip(cm).map(|(m, c)| m / c));
                        for (col_idx, mut result) in [half, per_cm].into_iter().enumerate() {
                            ui.add(
                                egui::TextEdit::singleline(&mut result)
                                    .id(egui::Id::new(("olcu_hesap_14gg", row, col_idx)))
                                    .desired_width(50.0)
                                    .font(bold_font(14.0))
                                    .text_color(Color32::BLACK)
                                    .background_color(Color32::WHITE),
                            );
                        }

                        let gir_index = 4 + row;
                        changed |= ui
                            .add(
                                egui::TextEdit::singleline(&mut values[gir_index])
                                    .id(egui::Id::new(("olcu_gir_14gg", row, gir_index)))
                                    .desired_width(50.0)
                                    .font(bold_font(14.0))
                                    .text_color(Color32::BLACK)
                                    .background_color(cm_bg),
                            )
                            .changed();
                        let needed = parse(&values[gir_index])
                            .zip(may.zip(cm))
                            .map(|(g, (m, c))| (g * m / c).round());
                        let mut needed_str = format(needed);
                        ui.add(
                            egui::TextEdit::singleline(&mut needed_str)
                                .id(egui::Id::new(("olcu_sonuc_14gg", row)))
                                .desired_width(50.0)
                                .font(bold_font(14.0))
                                .text_color(may_color)
                                .background_color(may_bg),
                        );
                        ui.end_row();
                    }
                });

            ui.add_space(10.0);
            ui.separator();
            ui.add_space(6.0);

            // EN PANEL ve BOY PANEL 1 CM oranları
            let en_ratio = parse(&values[1]).zip(parse(&values[0])).map(|(m, c)| m / c);
            let boy_ratio = parse(&values[3]).zip(parse(&values[2])).map(|(m, c)| m / c);

            egui::Grid::new("olcu_parca_hesap_14gg")
                .spacing(vec2(8.0, 6.0))
                .show(ui, |ui| {
                    ui.label(text(tr_en("PARÇA ÖLÇÜSÜ", "PART MEASURE")));
                    ui.label(text(tr_en("GİR CM", "IN CM")));
                    ui.label(text(tr_en("SONUÇ (MAY)", "RESULT (ST)")));
                    ui.end_row();

                    for (i, (label_tr, label_en, is_en_panel)) in
                        OLCU_PARCALAR.iter().enumerate()
                    {
                        let (name_bg, cm_bg, may_bg, may_color, ratio) = if *is_en_panel {
                            (en_name_bg, en_cm_bg, en_may_bg, Color32::BLACK, en_ratio)
                        } else {
                            (boy_name_bg, boy_cm_bg, boy_may_bg, Color32::WHITE, boy_ratio)
                        };

                        ui.label(
                            text(tr_en(label_tr, label_en))
                                .color(Color32::BLACK)
                                .background_color(name_bg),
                        );

                        let val_idx = 6 + i;
                        changed |= ui
                            .add(
                                egui::TextEdit::singleline(&mut values[val_idx])
                                    .id(egui::Id::new(("olcu_parca_cm", i)))
                                    .desired_width(60.0)
                                    .font(bold_font(14.0))
                                    .text_color(Color32::BLACK)
                                    .background_color(cm_bg),
                            )
                            .changed();
let total_may = parse(&values[val_idx])
.zip(ratio)
.map(|(cm_val, r)| (cm_val * r).round());
let mut may_str = format(total_may);
ui.add(
egui::TextEdit::singleline(&mut may_str)
.id(egui::Id::new(("olcu_parca_may", i)))
.desired_width(60.0)
.font(bold_font(14.0))
.text_color(may_color)
.background_color(may_bg),
);
ui.end_row();
}
});
});
});
changed
}
/// EN PANEL ve BOY PANEL'deki 1 CM may sayısı (MAY / CM), 2 ondalığa yuvarlanmış: (en, boy).
fn olcu_1cm_yogunluk(values: &OlcuValues) -> (Option<f64>, Option<f64>) {
    let parse = |text: &str| {
        text.trim()
            .replace(',', ".")
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite() && *v > 0.0)
    };
    let per_cm = |cm: &str, may: &str| {
        parse(may)
            .zip(parse(cm))
            .map(|(m, c)| ((m / c) * 100.0).round() / 100.0)
    };
    (per_cm(&values[0], &values[1]), per_cm(&values[2], &values[3]))
}

/// Hap biçimli, gölgeli ve ok simgeli "1 CM Yoğunluğa Yazdır" butonu.
fn yogunluk_butonu(ui: &mut egui::Ui, enabled: bool) -> egui::Response {
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(vec2(270.0, 42.0), sense);
    let body = rect.shrink2(vec2(2.0, 3.0));
    let pressed = enabled && resp.is_pointer_button_down_on();
    let fill = if !enabled {
        Color32::from_rgb(0xA8, 0xB3, 0xC2)
    } else if resp.hovered() {
        Color32::from_rgb(0x14, 0x9C, 0x90)
    } else {
        Color32::from_rgb(0x0F, 0x76, 0x6E)
    };
    let round = CornerRadius::same(18);
    let painter = ui.painter();
    if !pressed {
        painter.rect_filled(
            body.translate(vec2(0.0, 3.0)),
            round,
            Color32::from_black_alpha(45),
        );
    }
    let body = if pressed {
        body.translate(vec2(0.0, 2.0))
    } else {
        body
    };
    painter.rect_filled(body, round, fill);
    painter.rect_stroke(
        body,
        round,
        Stroke::new(1.5_f32, Color32::from_rgb(0xF2, 0xC1, 0x4E)),
        egui::StrokeKind::Inside,
    );
    // Soldaki yuvarlak içinde ok simgesi
    let c = egui::pos2(body.left() + 19.0, body.center().y);
    painter.circle_filled(c, 12.0, Color32::WHITE);
    let ok = Stroke::new(2.5_f32, fill);
    painter.line_segment([c - vec2(6.0, 0.0), c + vec2(6.0, 0.0)], ok);
    painter.line_segment([c + vec2(1.0, -5.0), c + vec2(6.0, 0.0)], ok);
    painter.line_segment([c + vec2(1.0, 5.0), c + vec2(6.0, 0.0)], ok);
    painter.text(
        body.center() + vec2(14.0, 0.0),
        egui::Align2::CENTER_CENTER,
        tr_en("1 CM Yoğunluğa Yazdır", "Write to 1 CM Density"),
        bold_font(14.0),
        Color32::WHITE,
    );
    resp
}

/// Yan menünün altında sağdan sola yavaşça kayan "GİZEM YAZILIM" yazısı.
fn kayan_yazi(ui: &mut egui::Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), egui::Sense::hover());
    let painter = ui.painter_at(rect);
    let galley = painter.layout_no_wrap(
        "GİZEM YAZILIM".to_owned(),
        bold_font(13.0),
        Color32::from_rgb(0xF2, 0xC1, 0x4E),
    );
    // Saniyede 30 piksel; sol kenara değince sağa, sağ kenara değince sola döner.
    let bos = f64::from((rect.width() - galley.size().x).max(1.0));
    let t = ui.input(|i| i.time) * 30.0 % (2.0 * bos);
    let x = rect.left() + (if t < bos { t } else { 2.0 * bos - t }) as f32;
    let y = rect.center().y - galley.size().y * 0.5;
    painter.galley(egui::pos2(x, y), galley, Color32::WHITE);
    ui.ctx().request_repaint_after(Duration::from_millis(33));
}

/// "Ölçü" formu: KALIP EN/BOY oranları ve parça ölçüleri otomatik hesaplanır.
fn show_olcu_window(ctx: &egui::Context, actions: &mut Vec<AppAction>, density_base_mm: f64) {
    let open_id = egui::Id::new("olcu_formu_acik");
    let mut open = ctx.data(|d| d.get_temp::<bool>(open_id).unwrap_or(false));
    if !open {
        return;
    }

    let values_id = egui::Id::new("olcu_formu_degerler");
    let error_id = egui::Id::new("olcu_formu_hata");
    let mut error = ctx.data(|d| d.get_temp::<String>(error_id).unwrap_or_default());
    let mut values = match ctx.data(|d| d.get_temp::<OlcuValues>(values_id)) {
        Some(values) => values,
        None => match load_olcu_values() {
            Ok(values) => values,
            Err(err) => {
                error = format!("{}: {err}", tr_en("Kayıt okunamadı", "Could not load"));
                OlcuValues::default()
            }
        },
    };

let mut changed = false;
let mut write_density: Option<(Option<f64>, Option<f64>)> = None;
egui::Window::new(
    egui::RichText::new(tr_en("  Ölçü (KALIP)  ", "  Measure (SHAPE)  "))
        .font(bold_font(12.5))
        .color(Color32::WHITE)
        .background_color(Color32::from_rgb(0x1E, 0x40, 0xAF)),
)
.id(egui::Id::new("olcu_formu"))
.open(&mut open)
.collapsible(false)
.resizable(false)
.pivot(egui::Align2::CENTER_CENTER)
.default_pos(ctx.screen_rect().center())
.frame(
    Frame::new()
        .fill(Color32::from_rgb(0xEA, 0xF2, 0xFB))
        .stroke(Stroke::new(1.5_f32, Color32::from_rgb(0x1E, 0x40, 0xAF)))
        .corner_radius(CornerRadius::same(8))
        .shadow(crate::ui::modal_shadow())
        .inner_margin(Margin::same(12)),
)

.show(ctx, |ui| {

ui.label(
egui::RichText::new(tr_en(
"Üstte KALIP CM ve MAY yazın; alttaki kutulara CM girin, yan kutuda toplam MAY otomatik çıkar.",
"Enter SHAPE CM & ST at top; enter CM in the boxes below to get total stitches automatically.",
))
.font(bold_font(13.5)),
);
if !error.is_empty() {
ui.colored_label(Color32::RED, &error);
}
ui.separator();
changed |= olcu_14gg_panel(ui, &mut values);

ui.add_space(8.0);
ui.separator();
let (en_1cm, boy_1cm) = olcu_1cm_yogunluk(&values);
let fmt2 = |v: Option<f64>| v.map(|x| format!("{x:.2}")).unwrap_or_else(|| "-".to_string());
ui.label(
egui::RichText::new(format!(
"{}: {}   |   {}: {}",
tr_en("EN", "WIDTH"),
fmt2(en_1cm),
tr_en("BOY", "HEIGHT"),
fmt2(boy_1cm),
))
.font(bold_font(14.0)),
);
let can_write = en_1cm.is_some() || boy_1cm.is_some();
if ui
.vertical_centered(|ui| yogunluk_butonu(ui, can_write))
.inner
.on_hover_text(tr_en(
"EN ve BOY PANEL'deki 1 CM may sayısını ana ekrandaki 1 cm yoğunluk En / Boy alanlarına yazar (ör. 3.00).",
"Writes the 1 CM stitch counts to the main screen 1 cm density Width / Height fields (e.g. 3.00).",
))
.clicked()
{
write_density = Some((en_1cm, boy_1cm));
}
});
if let Some((en_1cm, boy_1cm)) = write_density {
let factor = (density_base_mm / 10.0).max(0.1);
// 2 ondalığa yuvarla: 3.0 değil 3.00 olarak yazılsın.
let to_header = |v: f64| ((v * factor) * 100.0).round() / 100.0;
actions.push(AppAction::SetDensity {
density_x: en_1cm.map(to_header),
density_y: boy_1cm.map(to_header),
});
}
if changed {
error = match save_olcu_values(&values) {
Ok(()) => String::new(),
Err(err) => format!("{}: {err}", tr_en("Kaydedilemedi", "Could not save")),
};
}
ctx.data_mut(|d| {
d.insert_temp(open_id, open);
d.insert_temp(values_id, values);
d.insert_temp(error_id, error);
});
}


/// Yan menüdeki tek buton: M1plus varsayılan editör penceresini açar.
fn side_m1_default_editor(
    ui: &mut egui::Ui,
    state: &mut crate::ui::UiState,
    install_fill: Color32,
    restore_fill: Color32,
) {
    let open_id = egui::Id::new("side_m1_window_open");
    let cache_id = egui::Id::new("side_m1_installs_cache");
    let ctx = ui.ctx().clone();
    let mut open = ctx.data(|d| d.get_temp::<bool>(open_id).unwrap_or(false));



    if side_button(
        ui,
        tr_en("M1plus Editörü", "M1plus Editor"),
        install_fill,
        true,
    ) {
        open = true;
        // Pencere her açılışta kurulumları yeniden tarasın.
        ctx.data_mut(|d| d.remove::<Vec<M1Installation>>(cache_id));
    }

    if open {
        egui::Window::new(tr_en(
            "M1plus Varsayılan Editörü (K tuşu)",
            "M1plus Default Editor (K key)",
        ))
        .id(egui::Id::new("side_m1_window"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .show(&ctx, |ui| {
            ui.set_width(360.0);
            egui::ScrollArea::vertical().max_height(400.0).show(ui, |ui| {
                m1_install_list(ui, state, cache_id, install_fill, restore_fill);
            });
        });
    }

    ctx.data_mut(|d| d.insert_temp(open_id, open));
}

/// Penceredeki liste: her M1plus kurulumu için "Varsayılan Yap" ve "Kaldır".
fn m1_install_list(
    ui: &mut egui::Ui,
    state: &mut crate::ui::UiState,
    cache_id: egui::Id,
    install_fill: Color32,
    restore_fill: Color32,
) {
    let cached = ui
        .ctx()
        .data_mut(|d| d.get_temp::<Vec<M1Installation>>(cache_id));
    let installs = cached.unwrap_or_else(|| {
        let found = stoll_kalip_editoru::m1_integration::discover_m1_installations(
            state.user_settings.custom_stoll_defaultform_path.as_deref(),
        );
        ui.ctx()
            .data_mut(|d| d.insert_temp(cache_id, found.clone()));
        found
    });

    if installs.is_empty() {
        ui.vertical_centered(|ui| {
            ui.label(tr_en("M1plus kurulumu bulunamadı.", "No M1plus installation found."));
        });
        return;
    }

    for inst in &installs {
        ui.vertical_centered(|ui| {
            ui.label(
                egui::RichText::new(format!(
                    "M1plus {}: {}",
                    inst.version_label,
                    inst.status_label_tr()
                ))
                .font(bold_font(12.0)),
            );
        });

        let install_label = match inst.status {
            M1EditorStatus::OurEditorCurrent => tr_en("Varsayılan (Aktif)", "Default (Active)"),
            M1EditorStatus::OurEditorDifferentVersion => tr_en("Kopyayı Güncelle", "Update Copy"),
            M1EditorStatus::OriginalStoll => tr_en("Varsayılan Yap", "Set as Default"),
        };
        let can_install = inst.status != M1EditorStatus::OurEditorCurrent;
        let can_restore = inst.backup_exe.is_file();
        let mut result = None;
        ui.columns(2, |cols| {
            if m1_butonu(&mut cols[0], install_label, install_fill, can_install) {
                result = Some(install_our_editor_to_m1(&inst.bin_dir));
            }
            if m1_butonu(
                &mut cols[1],
                tr_en("Kaldır (Orijinal)", "Remove (Original)"),
                restore_fill,
                can_restore,
            ) {
                result = Some(stoll_kalip_editoru::m1_integration::restore_original_m1_editor(&inst.bin_dir));
            }
        });
        if let Some(result) = result {
            match result {
                Ok(msg) => state.set_status(msg, false),
                Err(err) => state.set_status(err, true),
            }
            ui.ctx()
                .data_mut(|d| d.remove::<Vec<M1Installation>>(cache_id));
        }
        ui.separator();
    }
}

/// M1plus penceresi için tamamı renkli (dolu) buton.
fn m1_butonu(ui: &mut egui::Ui, label: &str, fill: Color32, enabled: bool) -> bool {
    let button = egui::Button::new(
        egui::RichText::new(label)
            .font(bold_font(12.5))
            .color(Color32::WHITE),
    )
    .fill(fill)
    .corner_radius(ui_radius(8))
    .min_size(vec2(ui.available_width(), 30.0));
    ui.vertical_centered_justified(|ui| ui.add_enabled(enabled, button).clicked())
        .inner
}

/// Yan menü butonu: koyu zemin, solda renk şeridi; üzerine gelince renklenir.
fn side_button(ui: &mut egui::Ui, label: &str, accent: Color32, enabled: bool) -> bool {
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), sense);
    let bg = if enabled && resp.hovered() {
        accent
    } else {
        Color32::from_rgb(0x24, 0x32, 0x52)
    };
    let (text_col, bar_col) = if enabled {
        (Color32::WHITE, accent)
    } else {
        let dim = Color32::from_rgb(0x6B, 0x78, 0x95);
        (dim, dim)
    };
    let painter = ui.painter();
    painter.rect_filled(rect, ui_radius(6), bg);
    let bar = egui::Rect::from_min_size(
        rect.min + vec2(4.0, 5.0),
        vec2(3.0, rect.height() - 10.0),
    );
    painter.rect_filled(bar, ui_radius(2), bar_col);
    painter.text(
        egui::pos2(rect.left() + 13.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        bold_font(11.5),
        text_col,
    );
    resp.clicked()
}

/// Analog kadran, dijital saat ve tarih (Türkiye saati, UTC+3).
fn side_clock(ui: &mut egui::Ui) {
    ui.ctx().request_repaint_after(Duration::from_millis(500));

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
        + 3 * 3600;
    let (hour, minute, second) = (now % 86400 / 3600, now % 3600 / 60, now % 60);

    // Gün sayısından takvim tarihi
    let days = (now / 86400) as i64;
    let z = days + 719468;
    let era = z / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);

    let day_name = match (days + 4) % 7 {
        0 => tr_en("PAZAR", "SUNDAY"),
        1 => tr_en("PAZARTESİ", "MONDAY"),
        2 => tr_en("SALI", "TUESDAY"),
        3 => tr_en("ÇARŞAMBA", "WEDNESDAY"),
        4 => tr_en("PERŞEMBE", "THURSDAY"),
        5 => tr_en("CUMA", "FRIDAY"),
        _ => tr_en("CUMARTESİ", "SATURDAY"),
    };

    ui.vertical_centered(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(112.0, 112.0), egui::Sense::hover());
        let painter = ui.painter();
        let c = rect.center();
        let at = |turn: f32, len: f32| {
            let a = turn * std::f32::consts::TAU;
            egui::pos2(c.x + a.sin() * len, c.y - a.cos() * len)
        };

        painter.circle_filled(c, 55.0, Color32::from_rgb(0xF2, 0xC1, 0x4E));
        painter.circle_filled(c, 52.0, Color32::from_rgb(0x22, 0x30, 0x4F));
        for n in 1..=12 {
            painter.text(
                at(n as f32 / 12.0, 42.0),
                egui::Align2::CENTER_CENTER,
                n.to_string(),
                bold_font(9.0),
                Color32::WHITE,
            );
        }

        let s_turn = second as f32 / 60.0;
        let m_turn = (minute as f32 + s_turn) / 60.0;
        let h_turn = ((hour % 12) as f32 + m_turn) / 12.0;
        painter.line_segment([c, at(h_turn, 24.0)], Stroke::new(3.5_f32, Color32::WHITE));
        painter.line_segment([c, at(m_turn, 34.0)], Stroke::new(2.0_f32, Color32::WHITE));
        painter.line_segment([c, at(s_turn, 45.0)], Stroke::new(1.0_f32, Color32::from_rgb(0xF2, 0xC1, 0x4E)));
        painter.circle_filled(c, 3.0, Color32::from_rgb(0xF2, 0xC1, 0x4E));

        ui.label(
            egui::RichText::new(format!("{hour:02}:{minute:02}:{second:02}"))
                .font(bold_font(20.0))
                .color(Color32::WHITE),
        );
        ui.label(
            egui::RichText::new(day_name)
                .font(bold_font(11.5))
                .color(Color32::from_rgb(0xF2, 0xC1, 0x4E)),
        );
        ui.label(
            egui::RichText::new(format!("{day:02}.{month:02}.{year}"))
                .font(bold_font(11.5))
                .color(Color32::from_rgb(0xA9, 0xB6, 0xD0)),
        );
    });
}

fn open_calculator() {
    #[cfg(target_os = "windows")]
    let program = "calc.exe";
    #[cfg(not(target_os = "windows"))]
    let program = "gnome-calculator";
    let _ = std::process::Command::new(program).spawn();
}

impl KalipEditorApp {
    /// Açılışta pencerenin ortasında 2 saniye büyük "STOLL" yazısı gösterir.
    fn show_splash(&mut self, ctx: &egui::Context) {
        // Otomatik ekran görüntüsü modunda açılış ekranı gösterilmez.
        if self.splash_done || self.capture.is_some() {
            return;
        }
        let sure = Duration::from_secs(2);
        let gecen = self.splash_start.get_or_insert_with(Instant::now).elapsed();
        if gecen >= sure {
            self.splash_done = true;
            ctx.request_repaint();
            return;
        }

        let ekran = ctx.screen_rect();
        egui::Area::new(egui::Id::new("stoll_splash"))
            .order(egui::Order::Tooltip)
            .fixed_pos(ekran.min)
            .show(ctx, |ui| {
                // Süre dolana kadar alttaki butonlara tıklanmasını engeller.
                ui.allocate_response(ekran.size(), egui::Sense::click_and_drag());
                let boyut = (ekran.width() * 0.22).min(ekran.height() * 0.5).clamp(48.0, 320.0);
                ui.painter().rect_filled(ekran, CornerRadius::ZERO, Color32::from_rgb(65, 105, 225)); // Royal Blue
                ui.painter().text(
                    ekran.center(),
                    egui::Align2::CENTER_BOTTOM,
                    "STOLL",
                    bold_font(boyut),
                    Color32::WHITE,
                );
                let yazi = ui.painter().text(
                    ekran.center(),
                    egui::Align2::CENTER_TOP,
                    "SHAPE",
                    bold_font(boyut * 0.5),
                    Color32::WHITE,
                );

                // SHAPE yazısının yanına kalıp (kazak bedeni) ikonu.
                let b = yazi.height() * 0.75;
                let sol_ust = egui::pos2(yazi.right() + b * 0.3, yazi.center().y - b * 0.5);
                let noktalar: Vec<egui::Pos2> = [
                    (0.00, 1.00), // etek sol
                    (0.00, 0.45), // kol evi sol
                    (0.15, 0.30),
                    (0.15, 0.08), // omuz sol
                    (0.35, 0.00), // yaka
                    (0.42, 0.14),
                    (0.58, 0.14),
                    (0.65, 0.00),
                    (0.85, 0.08), // omuz sağ
                    (0.85, 0.30),
                    (1.00, 0.45), // kol evi sağ
                    (1.00, 1.00), // etek sağ
                ]
                .iter()
                .map(|&(x, y)| sol_ust + vec2(x * b, y * b))
                .collect();
                let cizgi = Stroke::new((b * 0.05).max(2.0), Color32::WHITE);
                for &nokta in &noktalar {
                    ui.painter().circle_filled(nokta, cizgi.width * 0.9, Color32::WHITE);
                }
                ui.painter().add(egui::Shape::closed_line(noktalar, cizgi));

                // Kenarlara beyaz kontur (çerçeve).
                let cerceve = ekran.shrink(16.0);
                ui.painter().add(egui::Shape::closed_line(
                    vec![
                        cerceve.left_top(),
                        cerceve.right_top(),
                        cerceve.right_bottom(),
                        cerceve.left_bottom(),
                    ],
                    Stroke::new(6.0_f32, Color32::WHITE),
                ));

                // Sağ alt köşeye firma adı.
                ui.painter().text(
                    cerceve.right_bottom() - vec2(20.0, 16.0),
                    egui::Align2::RIGHT_BOTTOM,
                    "GİZEM YAZILIM",
                    bold_font((boyut * 0.12).max(16.0)),
                    Color32::WHITE,
                );
            });

        // Kullanıcı hiçbir şeye dokunmasa da süre sonunda ekran yenilensin.
        ctx.request_repaint_after(sure - gecen);
    }
}

impl eframe::App for KalipEditorApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        let bg = chrome_bg();
        [
            bg.r() as f32 / 255.0,
            bg.g() as f32 / 255.0,
            bg.b() as f32 / 255.0,
            1.0,
        ]
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.persist_window_settings_now();
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if let Some(deferred) = self.pending_file_dialog_action.take() {
            self.execute_actions_now(ctx, vec![deferred]);
        }
        self.sync_window_title(ctx);

        if let Ok(mut guard) = self.telemetry_done_day.try_lock() {
            if let Some(day) = guard.take() {
                self.state.user_settings.last_telemetry_date = Some(day);
                if self.capture.is_none() {
                    let _ = self.state.user_settings.save();
                }
            }
        }

        if self.capture.is_none() && !self.apply_startup_window_placement(ctx) {
            self.track_window_geometry(ctx);
        }

        // Run any deferred Save/Close/Exit action now that focused TextEdit widgets have flushed on `lost_focus()`.
        if let Some(deferred) = self.pending_after_focus_flush.take() {
            self.execute_actions_now(ctx, vec![deferred]);
        }

        // Intercept OS window close when document has unsaved edits (flush active grid & focused inputs first!)
        let close_requested = ctx.input(|i| i.viewport().close_requested());
        if close_requested && !self.allow_close {
            crate::ui::grid_table::flush_active_grid_edit(
                &mut self.doc,
                &mut self.undo,
                &mut self.state,
            );
            if let Some(fid) = ctx.memory(|m| m.focused()) {
                ctx.memory_mut(|m| m.surrender_focus(fid));
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.pending_after_focus_flush = Some(AppAction::Exit);
                ctx.request_repaint();
            } else if !self.dirty_doc_indices().is_empty() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.initiate_exit(ctx);
            } else {
                self.persist_window_settings_now();
            }
        } else if close_requested {
            self.persist_window_settings_now();
        }

        // Register Win32 OLE IDropTarget for M1plus `M3Modules` + `CF_HDROP` file drops
        crate::ui::ole_drop::ensure_registered_for_thread_windows(ctx);

        // Handle drag-and-drop `.shp` / `.shv` files (single -> open; multiple or in compare mode -> compare!)
        let mut dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        for p in crate::ui::ole_drop::take_dropped_files() {
            if !dropped.contains(&p) {
                dropped.push(p);
            }
        }
        let mut actions: Vec<AppAction> = Vec::new();

        // Poll files forwarded by secondary Windows Explorer launches (single-instance IPC)
        // Pause while a dirty/exit confirmation modal is active so ExitQueue cannot be disrupted.
        if self.capture.is_none() && self.state.pending_dirty_action.is_none() {
            if self.last_ipc_poll.elapsed() >= Duration::from_millis(180) {
                self.last_ipc_poll = Instant::now();
                let forwarded = crate::single_instance::poll_forwarded_paths();
                for p in forwarded {
                    actions.push(AppAction::OpenPath(p));
                }
            }
            ctx.request_repaint_after(Duration::from_millis(300));
        }

        // Consume Ctrl+Tab / Ctrl+Shift+Tab BEFORE any egui widget sees Key::Tab
        // so switching open patterns NEVER moves focus across menus or inputs!
        if !self.state.any_modal_open() && self.pending_update_after_m1_close.is_none() {
            let mut switched_tab = 0i8;
            ctx.input_mut(|i| {
                if i.consume_key(Modifiers::CTRL | Modifiers::SHIFT, Key::Tab) {
                    switched_tab = -1;
                } else if i.consume_key(Modifiers::CTRL, Key::Tab) {
                    switched_tab = 1;
                }
            });
            if switched_tab != 0 {
                // Cancel egui's internal `focus_direction` (set in `begin_pass` on Key::Tab)
                // so Ctrl+Tab NEVER cycles focus across menus or inputs!
                ctx.memory_mut(|m| {
                    if let Some(prev) = m.focused() {
                        m.surrender_focus(prev);
                    }
                    let sink = egui::Id::new("__ctrl_tab_focus_sink");
                    m.interested_in_focus(sink, egui::LayerId::background());
                    m.surrender_focus(sink);
                });
            }
            if switched_tab > 0 {
                actions.push(AppAction::NextDoc);
            } else if switched_tab < 0 {
                actions.push(AppAction::PrevDoc);
            }
        }

        if dropped.len() >= 2 || (self.compare.active && !dropped.is_empty()) {
            actions.push(AppAction::OpenComparePaths(dropped));
        } else if let Some(p) = dropped.into_iter().next() {
            actions.push(AppAction::OpenPath(p));
        }

        let ekle_id = egui::Id::new("orijinale_ekle_istek");
        if ctx.data_mut(|d| d.remove_temp::<bool>(ekle_id)).is_some() {
            self.orijinale_ekle();
        }

        // Global shortcuts (in Compare mode allow Ctrl+Shift+S; Ctrl+Tab is already consumed above)
        if !self.compare.active {
            self.handle_shortcuts(ctx, &mut actions);
        } else {
            ctx.input(|i| {
                if i.modifiers.ctrl && i.modifiers.shift && i.key_pressed(Key::S) {
                    actions.push(AppAction::SaveAll);
                }
            });
        }

        // Evaluate 2D geometry (cached when doc.header & doc.elements are unchanged)
        let geom = self.eval_cached_geometry();
        let open_doc_summaries = self.open_doc_summaries();

        // ── Top Chrome: Menu Bar + Streamlined Studio Toolbar ──────────────────
        egui::TopBottomPanel::top("menu_and_toolbar_panel")
            .frame(Frame::NONE.fill(card_bg()))
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                show_menu_bar(
                    ui,
                    &mut self.doc,
                    &mut self.undo,
                    &mut self.state,
                    &open_doc_summaries,
                    self.compare.active,
                    &mut actions,
                );
                let available_update_tag = self
                    .update_status
                    .lock()
                    .ok()
                    .and_then(|g| match &*g {
                        UpdateStatus::UpdateAvailable(info)
                            if self.state.user_settings.ignored_update_version.as_deref()
                                != Some(info.tag_name.as_str()) =>
                        {
                            Some(info.tag_name.clone())
                        }
                        _ => None,
                    });
                show_toolbar(
                    ui,
                    &mut self.doc,
                    &mut self.undo,
                    &mut self.state,
                    available_update_tag.as_deref(),
                    self.compare.active,
                    self.compare.active_density(),
                    &mut actions,
                );
            });

        // ── Bottom Status Bar (`Görünüm -> Statü çubuğu`) ────────────────────────
        if self.state.show_status_bar {
            egui::TopBottomPanel::bottom("status_bar_panel")
                .exact_height(22.0)
                .frame(
                    Frame::NONE
                        .fill(card_bg())
                        .stroke(Stroke::new(1.0_f32, colors::BORDER_MID))
                        .inner_margin(Margin::symmetric(10, 3)),
                )
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        let (msg, col) = match &self.state.status_message {
                            Some((m, true)) => (m.as_str(), colors::STATUS_ERR_RED),
                            Some((m, false)) => (m.as_str(), colors::TEXT_BLACK),
                            None => (tr_en("Hazır", "Ready"), colors::TEXT_SECONDARY),
                        };
                        ui.label(egui::RichText::new(msg).font(regular_font(10.5)).color(col));

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if self.compare.active {
                                if let Some((lbl, el_cnt, w_st, w_cm, h_r, h_cm)) =
                                    self.compare.base_status_summary()
                                {
                                    let cmp_txt = if is_en() {
                                        format!(
                                            "Base: {lbl} ({el_cnt} elem)  |  Width: {w_st} sts ({w_cm:.1} cm)  |  Height: {h_r} rows ({h_cm:.1} cm)"
                                        )
                                    } else {
                                        format!(
                                            "Baz: {lbl} ({el_cnt} eleman)  |  En: {w_st} iğne ({w_cm:.1} cm)  |  Boy: {h_r} may ({h_cm:.1} cm)"
                                        )
                                    };
                                    ui.label(
                                        egui::RichText::new(cmp_txt)
                                            .font(regular_font(10.5))
                                            .color(colors::TEXT_SECONDARY),
                                    );
                                }
                            } else if let Some(eg) = geom.elements.get(self.state.selected_elem) {
                                let sts_u = tr_en("iğne", "sts");
                                let rows_u = tr_en("may", "rows");
                                let w_str = if self.doc.header.density_x > 0.0 {
                                    format!(
                                        "{} {sts_u} ({:.1} cm)",
                                        eg.max_width_stitches,
                                        eg.max_width_mm / 10.0
                                    )
                                } else {
                                    format!("{} {sts_u}", eg.max_width_stitches)
                                };
                                let h_str = if self.doc.header.density_y > 0.0 {
                                    format!(
                                        "{} {rows_u} ({:.1} cm)",
                                        eg.total_height_rows,
                                        eg.total_height_mm / 10.0
                                    )
                                } else {
                                    format!("{} {rows_u}", eg.total_height_rows)
                                };
                                let st_txt = if is_en() {
                                    format!(
                                        "Element {}/{}  |  Width: {}  |  Height: {}",
                                        self.state.selected_elem + 1,
                                        self.doc.elements.len(),
                                        w_str,
                                        h_str,
                                    )
                                } else {
                                    format!(
                                        "Eleman {}/{}  |  En: {}  |  Boy: {}",
                                        self.state.selected_elem + 1,
                                        self.doc.elements.len(),
                                        w_str,
                                        h_str,
                                    )
                                };
                                ui.label(
                                    egui::RichText::new(st_txt)
                                        .font(regular_font(10.5))
                                        .color(colors::TEXT_SECONDARY),
                                );
                            }
                        });
                    });
                });
        }

        // ── Sağ Yan Menü: görsel saat + büyük butonlar ─────────────────────────
        show_side_menu(
            ctx,
            self.compare.active,
            &mut self.state,
            &mut actions,
            self.doc.header.density_base_mm,
        );

        // Yan menüdeki "Elemanı Gönder / Al" istekleri
        let gonder_id = egui::Id::new("eleman_gonder_istek");
        let al_id = egui::Id::new("eleman_al_istek");
        let (gonder_ist, al_ist) = ctx.data_mut(|d| {
            let g = d.get_temp::<bool>(gonder_id).unwrap_or(false);
            let a = d.get_temp::<bool>(al_id).unwrap_or(false);
            d.remove::<bool>(gonder_id);
            d.remove::<bool>(al_id);
            (g, a)
        });
        if gonder_ist {
            self.eleman_gonder();
        }
        if al_ist {
            self.eleman_al();
        }

                 let onizlenen = self
            .orijinal_onizleme
            .as_ref()
            .map(|(p, _, _)| p.clone());
        match show_orijinal_listesi(ctx, onizlenen.as_deref()) {
            OrijinalIslem::Ac(p) => {
                // Kopya adsız bir belge olarak açılır; yedek dosya asla üzerine yazılmaz.
                self.orijinal_kopyayi_ac(p);
            }
            OrijinalIslem::Onizle(p) => self.orijinal_onizleme_yukle(p),
            OrijinalIslem::OnizlemeKapat => self.orijinal_onizleme = None,
            OrijinalIslem::Yok => {}
        }
        self.orijinal_onizleme_goster(ctx);

        if self.compare.active {
            let cmp_actions = show_compare_view(ctx, &mut self.compare);
            for ca in cmp_actions {
                match ca {
                    CompareViewAction::AddFilesDialog => {
                        actions.push(AppAction::OpenCompareDialog);
                    }
                    CompareViewAction::ExitCompare => {
                        self.exit_compare_to_base_doc();
                    }
                }
            }
        } else {
        // ── Left Pane (resizable splitter): Live Interactive CAD Canvas + Elemanlar ──
        ctx.style_mut(|s| {
            s.interaction.resize_grab_radius_side = 6.0;
            s.interaction.tooltip_delay = 0.05;
        });
        let screen_w = ctx.screen_rect().width();
        let max_left_w = (screen_w - 340.0).max(260.0);
        let default_left_w = self
            .state
            .user_settings
            .splitter_width
            .unwrap_or_else(|| (screen_w * 0.25).clamp(280.0, 360.0))
            .clamp(220.0, max_left_w);
        let left_panel_resp = egui::SidePanel::left("studio_left_canvas_panel")
            .default_width(default_left_w)
            .min_width(220.0)
            .max_width(max_left_w)
            .resizable(true)
            .show_separator_line(true)
            .frame(
                Frame::NONE
                    .fill(chrome_bg())
                    .inner_margin(Margin::same(8)),
            )
            .show(ctx, |ui| {
                let avail_h = ui.available_height();
                let splitter_h = 8.0_f32;
                let max_elem_h = (avail_h - 160.0 - splitter_h).max(110.0);
                let elem_strip_h = self
                    .state
                    .user_settings
                    .elements_panel_height
                    .unwrap_or(195.0)
                    .clamp(110.0, max_elem_h);
                let canvas_h = (avail_h - elem_strip_h - splitter_h).max(160.0);

                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), canvas_h),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        let mutated = self.cad_canvas.show(
                            ui,
                            &mut self.doc,
                            &geom,
                            &mut self.undo,
                            &mut self.state,
                        );
                        if mutated {
                            sync_mirrored_right_lines(&mut self.doc, self.state.selected_elem);
                            auto_sync_closing_lines(&mut self.doc);
                            self.state.editing_cell = None;
                            self.doc.dirty = true;
                        }
                    },
                );

                let (split_r, split_resp) = ui.allocate_exact_size(
                    vec2(ui.available_width(), splitter_h),
                    egui::Sense::click_and_drag(),
                );
                if split_resp.hovered() || split_resp.dragged() {
                    ctx.set_cursor_icon(egui::CursorIcon::ResizeVertical);
                }
                let grip_col = if split_resp.hovered() || split_resp.dragged() {
                    colors::WIN_BLUE
                } else {
                    colors::BORDER_MID
                };
                let cy = split_r.center().y;
                let cx = split_r.center().x;
                ui.painter().line_segment(
                    [egui::pos2(split_r.left(), cy), egui::pos2(split_r.right(), cy)],
                    Stroke::new(1.0_f32, colors::BORDER_LIGHT),
                );
                for dx in [-10.0_f32, 0.0, 10.0] {
                    ui.painter().circle_filled(egui::pos2(cx + dx, cy), 1.5, grip_col);
                }
                if split_resp.dragged() {
                    let dy = split_resp.drag_delta().y;
                    if dy.abs() > 0.1 {
                        let next_h = (elem_strip_h - dy).clamp(110.0, max_elem_h);
                        self.state.user_settings.elements_panel_height = Some(next_h);
                        self.window_save_deadline = Some(Instant::now() + Duration::from_millis(500));
                    }
                }

                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), elem_strip_h),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_max_width(ui.available_width());
                        ui.set_clip_rect(ui.max_rect().intersect(ui.clip_rect()));
                        show_elements_strip(
                            ui,
                            &mut self.doc,
                            &geom,
                            &mut self.undo,
                            &mut self.state,
                            &mut actions,
                        );
                    },
                );
            });
        // Persist user-dragged splitter width (debounced) & draw subtle splitter grip dots
        let splitter_rect = left_panel_resp.response.rect;
        let actual_left_w = splitter_rect.width();
        if self.capture.is_none() && actual_left_w.is_finite() && actual_left_w >= 220.0 {
            let prev = self.state.user_settings.splitter_width;
            if prev.is_none_or(|p| (p - actual_left_w).abs() > 1.0) {
                self.state.user_settings.splitter_width = Some(actual_left_w);
                self.window_save_deadline = Some(Instant::now() + Duration::from_millis(500));
            }
        }
        {
            let grip_painter = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Background,
                egui::Id::new("studio_splitter_grip"),
            ));
            let gx = splitter_rect.right();
            let gy = splitter_rect.center().y;
            for dy in [-6.0_f32, 0.0, 6.0] {
                grip_painter.circle_filled(
                    egui::pos2(gx, gy + dy),
                    1.5,
                    colors::TEXT_DISABLED,
                );
            }
        }

        // ── Right Pane: Summary Strip + Standart Özellikler + Stacked Dual Tables ──
        egui::CentralPanel::default()
            .frame(
                Frame::NONE
                    .fill(chrome_bg())
                    .inner_margin(Margin {
                        left: 4,
                        right: 8,
                        top: 8,
                        bottom: 8,
                    }),
            )
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                show_summary_strip(ui, &self.doc, &geom, &mut self.state, &mut actions);
                show_grid_area(
                    ui,
                    &mut self.doc,
                    &mut self.undo,
                    &mut self.state,
                    &self.catalog,
                    &mut actions,
                );
            });
        }

        // Tabloya bırakılan eleman (grid_table.rs bırakılan tablo + satırı bildirir)
        if let Some((src, is_left, row)) = ctx.data_mut(|d| {
            d.remove_temp::<(usize, bool, usize)>(egui::Id::new("elem_drop_req"))
        }) {
            let sd = if is_left { LineSide::Left } else { LineSide::Right };
            self.state.active_table_side = sd;
            self.drop_element_lines(src, Some((sd, row)));
        }

        // Satır ekleyerek yapıştır isteği (buton / Ctrl+Alt+V)
        let fill_req = ctx
            .data_mut(|d| d.remove_temp::<bool>(egui::Id::new("paste_fill_lines_req")))
            .unwrap_or(false);
        if fill_req {
            self.paste_fill_lines();
        }

        // Execute emitted actions
        if !actions.is_empty() {
            self.execute_actions(ctx, actions);
        }

        // Auto-persist view preferences if changed from toolbar, menu, or CAD HUD (never in capture mode)
        let cur_sign_knitting = self.state.sign_mode == SignMode::Knitting;
        if self.capture.is_none()
            && (self.state.show_dimensions != self.state.user_settings.show_dimensions
                || self.state.show_detail_columns != self.state.user_settings.show_detail_columns
                || cur_sign_knitting != self.state.user_settings.sign_mode_knitting)
        {
            self.state.user_settings.show_dimensions = self.state.show_dimensions;
            self.state.user_settings.show_detail_columns = self.state.show_detail_columns;
            self.state.user_settings.sign_mode_knitting = cur_sign_knitting;
            let _ = self.state.user_settings.save();
        }

        // Show floating Graphics window & modal dialogs
        self.show_dialogs_and_floating_windows(ctx, &geom);

        // Automated screenshot capture hook (only active when KALIPEDITOR_CAPTURE_DIR is set)
        if self.capture.is_some() {
            self.step_capture_sequence(ctx);
        }

        // En son çizilir ki her şeyin üstünde görünsün.
        self.show_splash(ctx);
    }
}

impl KalipEditorApp {
    fn step_capture_sequence(&mut self, ctx: &egui::Context) {
        const BLANK_FILES: &[&str] = &["00_blank.bmp"];
        const STUDIO_FILES: &[&str] = &[
            "01_studio_main.bmp",
            "02_element2.bmp",
            "02b_studio_detail_cols.bmp",
            "03_settings_popover.bmp",
            "04_props_reglan.bmp",
            "05_curve_editor_curved.bmp",
            "05b_curve_editor_straight.bmp",
            "06_markers.bmp",
            "08_about_modal.bmp",
        ];

        let is_blank = self
            .doc
            .elements
            .first()
            .map(|e| e.left_lines.is_empty())
            .unwrap_or(true);
        let capture_files = if is_blank && self.doc.file_path.is_none() {
            BLANK_FILES
        } else {
            STUDIO_FILES
        };

        let screenshot_img = ctx.input(|i| {
            i.events.iter().find_map(|ev| match ev {
                egui::Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            })
        });

        let Some(mut cap) = self.capture.take() else {
            return;
        };

        if let Some(img) = screenshot_img {
            if cap.requested && cap.step < capture_files.len() {
                let path = cap.out_dir.join(capture_files[cap.step]);
                let _ = write_bmp_rgb24(&path, &img);
                cap.step += 1;
                cap.requested = false;
                cap.wait_frames = 4;
                self.configure_capture_step(cap.step, &mut cap.temp_elem2_added);
            }
        }

        if cap.step >= capture_files.len() {
            self.allow_close = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }

        if !cap.requested {
            if cap.wait_frames > 0 {
                cap.wait_frames -= 1;
                ctx.request_repaint();
            } else {
                cap.requested = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(
                    egui::UserData::default(),
                ));
                ctx.request_repaint();
            }
        } else {
            ctx.request_repaint();
        }

        self.capture = Some(cap);
    }

    fn configure_capture_step(&mut self, step: usize, temp_elem2_added: &mut bool) {
        if *temp_elem2_added && step != 1 {
            if self.doc.elements.len() > 1 {
                let last_idx = self.doc.elements.len() - 1;
                delete_element(&mut self.doc, last_idx);
            }
            *temp_elem2_added = false;
        }

        let line_count = self
            .doc
            .elements
            .first()
            .map(|e| e.left_lines.len())
            .unwrap_or(1);
        let row = |one_based: usize| one_based.saturating_sub(1).min(line_count.saturating_sub(1));

        self.state.show_graphics = false;
        self.state.settings_popover_open = false;
        self.state.about_open = false;
        self.state.show_detail_columns = false;
        self.state.line_props_req = None;
        self.state.curve_editor_req = None;
        self.state.point_multiply_req = None;
        self.state.format_convert_req = None;

        match step {
            0 => {
                self.state.selected_elem = 0;
                self.state.active_table_side = LineSide::Left;
                self.state.table_mode = TableMode::LeftLines;
                self.state.select_single_row(0);
            }
            1 => {
                if self.doc.elements.len() <= 1 {
                    add_element(&mut self.doc, ElementType::Neckline, None);
                    *temp_elem2_added = true;
                }
                self.state.selected_elem = 1;
                self.state.active_table_side = LineSide::Left;
                self.state.table_mode = TableMode::LeftLines;
                self.state.selected_rows.clear();
            }
            2 => {
                self.state.selected_elem = 0;
                self.state.show_detail_columns = true;
                self.state.select_single_row(row(3));
            }
            3 => {
                self.state.selected_elem = 0;
                self.state.settings_popover_open = true;
                self.state.select_single_row(row(3));
            }
            4 => {
                self.state.selected_elem = 0;
                let r = row(6);
                self.state.select_single_row(r);
                self.state.line_props_req = Some(LinePropsRequest {
                    elem_idx: 0,
                    side: LineSide::Left,
                    line_idx: r,
                    initial_tab: 1,
                });
            }
            5 => {
                self.state.selected_elem = 0;
                let r = row(6);
                self.state.select_single_row(r);
                self.state.curve_editor_req = Some(CurveEditorRequest {
                    elem_idx: 0,
                    side: LineSide::Left,
                    line_idx: r,
                });
            }
            6 => {
                self.state.selected_elem = 0;
                let r = row(3);
                self.state.select_single_row(r);
                self.state.curve_editor_req = Some(CurveEditorRequest {
                    elem_idx: 0,
                    side: LineSide::Left,
                    line_idx: r,
                });
            }
            7 => {
                self.state.selected_elem = 0;
                self.state.active_table_side = LineSide::Left;
                self.state.table_mode = TableMode::LeftMarkers;
                if let Some(el) = self.doc.elements.get_mut(0) {
                    if el.left_points.is_empty() {
                        el.has_left_points_section = true;
                        el.left_points.push(PointEntry {
                            index: 1,
                            punkt_art_tag_id: 0,
                            offsets: vec![PointOffset {
                                index: 0,
                                x: -40,
                                y: 120,
                                ..Default::default()
                            }],
                            ..Default::default()
                        });
                    }
                }
                self.state.select_single_row(0);
                self.state.focused_cell = Some((0, 1));
            }
            8 => {
                self.state.selected_elem = 0;
                self.state.about_open = true;
            }
            _ => {}
        }
    }
}

fn html_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

fn mru_file_path() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("kalipeditor").join("mru.txt"))
}

fn load_mru_files() -> Vec<PathBuf> {
    let Some(p) = mru_file_path() else {
        return Vec::new();
    };
    let Ok(txt) = std::fs::read_to_string(p) else {
        return Vec::new();
    };
    txt.lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .take(8)
        .collect()
}

fn push_mru_file(list: &mut Vec<PathBuf>, path: PathBuf) {
    list.retain(|p| p != &path);
    list.insert(0, path);
    list.truncate(8);
    if let Some(mru_p) = mru_file_path() {
        if let Some(parent) = mru_p.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let body: String = list
            .iter()
            .map(|p| p.to_string_lossy())
            .collect::<Vec<_>>()
            .join("\n");
        let _ = std::fs::write(mru_p, body);
    }
}

/// Write an `egui::ColorImage` as a standard uncompressed 24-bit Windows `.bmp` (zero external deps).
fn write_bmp_rgb24(path: &std::path::Path, image: &egui::ColorImage) -> std::io::Result<()> {
    let w = image.width();
    let h = image.height();
    let row_stride = (w * 3 + 3) & !3;
    let pixel_bytes = row_stride * h;
    let file_size = 54 + pixel_bytes;

    let mut out = Vec::with_capacity(file_size);
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&(file_size as u32).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&54u32.to_le_bytes());
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(w as i32).to_le_bytes());
    out.extend_from_slice(&(h as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&24u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&(pixel_bytes as u32).to_le_bytes());
    out.extend_from_slice(&2835i32.to_le_bytes());
    out.extend_from_slice(&2835i32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());

    let pad = row_stride - w * 3;
    for y in (0..h).rev() {
        let row_start = y * w;
        for x in 0..w {
            let c = image.pixels[row_start + x];
            out.push(c.b());
            out.push(c.g());
            out.push(c.r());
        }
        for _ in 0..pad {
            out.push(0);
        }
    }
    std::fs::write(path, out)
}

fn apply_default_density_if_unset(doc: &mut FormDocument, settings: &UserSettings) {
    let factor = (doc.header.density_base_mm / 10.0).max(0.1);
    if doc.header.density_x <= 0.0 && settings.default_density_x_per_cm > 0.0 {
        doc.header.density_x = (settings.default_density_x_per_cm * factor).clamp(1.0, 500.0);
    }
    if doc.header.density_y <= 0.0 && settings.default_density_y_per_cm > 0.0 {
        doc.header.density_y = (settings.default_density_y_per_cm * factor).clamp(1.0, 500.0);
    }
}

impl KalipEditorApp {
    fn resolve_paste_lines(
        &self,
    ) -> Option<(LineSide, Vec<LineSegment>, Vec<ExternalLocalModule>)> {
        if let Some(from_clip) = stoll_kalip_editoru::win_clipboard::read_lines_from_clipboard() {
            return Some(from_clip);
        }
        if !self.state.copied_lines.is_empty() {
            return Some((
                self.state.copied_lines_side,
                self.state.copied_lines.clone(),
                Vec::new(),
            ));
        }
        None
    }

    fn merge_external_local_modules(&mut self, mods: &[ExternalLocalModule]) {
        const ZERO_GUID: &str = "00000000-0000-0000-0000-000000000000";
        for ext in mods {
            let norm = ext.guid.trim().trim_matches(|c| c == '{' || c == '}').to_ascii_lowercase();
            if norm.is_empty() || norm == ZERO_GUID {
                continue;
            }
            let exists = self.doc.header.external_local_modules.iter().any(|m| {
                m.guid.trim().trim_matches(|c| c == '{' || c == '}').to_ascii_lowercase() == norm
            });
            if !exists {
                self.doc.header.external_local_modules.push(ext.clone());
                self.doc.dirty = true;
            }
        }
    }
}

fn mirror_line_for_paste(
    line: &stoll_kalip_editoru::model::LineSegment,
    same_side: bool,
) -> stoll_kalip_editoru::model::LineSegment {
    let mut sym = line.clone();
    sym.width_mm = -sym.width_mm;
    sym.stitches = -sym.stitches;
    sym.step_x = -sym.step_x;
    sym.rest_x = -sym.rest_x;
    if same_side {
        match sym.function {
            LineFunction::Narrowing | LineFunction::NarrowingMulti => {
                let was_multi = sym.function == LineFunction::NarrowingMulti;
                sym.function = LineFunction::Widening;
                let mut w = stoll_kalip_editoru::model::WideningProps::default();
                if let Some(ref n) = sym.narrowing {
                    w.for_all_structures = n.for_all_structures;
                    w.execute_immediately = n.execute_immediately;
                    w.use_module_color = n.use_module_color;
                    w.modules = n.modules.clone();
                    if was_multi {
                        for m in &mut w.modules {
                            if m.fair_isle_status == 1 || m.fair_isle_status == 2 {
                                m.fair_isle_status = 0;
                            }
                        }
                    }
                }
                sym.widening = Some(w);
                sym.narrowing = None;
                sym.child_order
                    .retain(|s| !matches!(s, stoll_kalip_editoru::model::KanteChildSlot::Narrowing));
                sym.ensure_child_slot(stoll_kalip_editoru::model::KanteChildSlot::Widening);
                if was_multi {
                    stoll_kalip_editoru::math::clear_doubling_margins_always(&mut sym);
                }
            }
            LineFunction::Widening => {
                sym.function = LineFunction::Narrowing;
                let mut n = stoll_kalip_editoru::model::NarrowingProps::default();
                if let Some(ref w) = sym.widening {
                    n.for_all_structures = w.for_all_structures;
                    n.execute_immediately = w.execute_immediately;
                    n.use_module_color = w.use_module_color;
                    n.modules = w.modules.clone();
                }
                sym.narrowing = Some(n);
                sym.widening = None;
                sym.child_order
                    .retain(|s| !matches!(s, stoll_kalip_editoru::model::KanteChildSlot::Widening));
                sym.ensure_child_slot(stoll_kalip_editoru::model::KanteChildSlot::Narrowing);
            }
            _ => {}
        }
    }
    if let Some(ref mut c) = sym.curve {
        for s in &mut c.steps {
            s.step_width = -s.step_width;
            if same_side {
                if sym.function == LineFunction::Widening && s.widening_width == 0 && s.narrowing_width > 0 {
                    s.widening_width = s.narrowing_width;
                    s.narrowing_width = 0;
                } else if sym.function == LineFunction::Narrowing && s.narrowing_width == 0 && s.widening_width > 0 {
                    s.narrowing_width = s.widening_width;
                    s.widening_width = 0;
                }
            }
        }
    }
    sym
}


/// Orijinal kopyaların saklandığı klasör (Windows: %APPDATA%\\StollKalipEditoru\\orijinaller).
fn orijinal_kopya_dir() -> Option<PathBuf> {
    let base = std::env::var_os("APPDATA")?;
    Some(PathBuf::from(base).join("StollKalipEditoru").join("orijinaller"))
}

/// `YYYY-MM-DD_HH-MM-SS` (UTC) damgası.
fn zaman_damgasi() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!(
        "{y:04}-{m:02}-{d:02}_{:02}-{:02}-{:02}",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

/// Açılan kalıp dosyasının birebir kopyasını `orijinaller` klasörüne ad__tarih.uzantı olarak kaydeder.
/// Aynı içerikli kopya zaten varsa tekrar kaydetmez. Asıl dosyaya dokunmaz. Kopyanın yolunu döndürür.
fn backup_original_file(src: &std::path::Path) -> Option<PathBuf> {
    if !src.is_file() {
        return None;
    }
    let Some(dir) = orijinal_kopya_dir() else {
        return None;
    };
    // "orijinaller" klasöründeki bir kopya açıldıysa onun kopyası alınmaz
    // (aksi halde kopyalar kendilerini tekrar tekrar listeye ekler).
    if src.starts_with(&dir) {
        return None;
    }
    if let (Ok(cs), Ok(cd)) = (src.canonicalize(), dir.canonicalize()) {
        if cs.starts_with(&cd) {
            return None;
        }
    }
    let Some(stem) = src.file_stem().and_then(|s| s.to_str()) else {
        return None;
    };
    let ext = src.extension().and_then(|s| s.to_str()).unwrap_or("shp");
    let Ok(bytes) = std::fs::read(src) else {
        return None;
    };
    let _ = std::fs::create_dir_all(&dir);
    let prefix = format!("{stem}__");
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            if n.starts_with(&prefix) {
                if let Ok(b) = std::fs::read(e.path()) {
                    if b == bytes {
                        return Some(e.path());
                    }
                }
            }
        }
    }
    let out = dir.join(format!("{prefix}{}.{ext}", zaman_damgasi()));
    std::fs::write(&out, bytes).ok()?;
    Some(out)
}

fn list_originals() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = Vec::new();
    if let Some(dir) = orijinal_kopya_dir() {
        if let Ok(rd) = std::fs::read_dir(dir) {
            for e in rd.flatten() {
                let p = e.path();
                let ok = p
                    .extension()
                    .and_then(|s| s.to_str())
                    .map(|x| x.eq_ignore_ascii_case("shp") || x.eq_ignore_ascii_case("shv"))
                    .unwrap_or(false);
                if ok {
                    v.push(p);
                }
            }
        }
    }
    v.sort_by(|a, b| natural_name_cmp(&b.to_string_lossy(), &a.to_string_lossy()));
    v
}

/// `AD__2026-12-18_10-30-00.shp` -> `AD.shp` (kalıbın kaydedildiği özgün ad).
fn orijinal_gorunen_ad(p: &std::path::Path) -> String {
    let stem = p.file_stem().and_then(|x| x.to_str()).unwrap_or("");
    let ad = stem.rsplit_once("__").map(|(a, _)| a).unwrap_or(stem);
    match p.extension().and_then(|x| x.to_str()) {
        Some(e) => format!("{ad}.{e}"),
        None => ad.to_string(),
    }
}

/// "Orijinal Kopyalar" penceresinden dönen işlem.
enum OrijinalIslem {
    Yok,
    Ac(PathBuf),
    Onizle(PathBuf),
    OnizlemeKapat,
}

/// "Orijinal Kopyalar" penceresi: her kopya için Ön İzle / Aç / Sil; üstte Yukarı / Aşağı ile hızlı ön izleme.
fn show_orijinal_listesi(ctx: &egui::Context, onizlenen: Option<&std::path::Path>) -> OrijinalIslem {
    let open_id = egui::Id::new("orijinal_liste_acik");
    let data_id = egui::Id::new("orijinal_liste_veri");
    let mut open = ctx.data(|d| d.get_temp::<bool>(open_id).unwrap_or(false));
    if !open {
        return OrijinalIslem::Yok;
    }
    let mut list = match ctx.data(|d| d.get_temp::<Vec<PathBuf>>(data_id)) {
        Some(l) => l,
        None => list_originals(),
    };
    let mut sonuc = OrijinalIslem::Yok;
    let mut refresh = false;
    let del_id = egui::Id::new("orijinal_sil_onay");
    let mut pending_del: Option<PathBuf> = ctx.data(|d| d.get_temp::<PathBuf>(del_id));
    let mut do_delete: Option<PathBuf> = None;

    let mut yukari = false;
    let mut asagi = false;
    if !ctx.wants_keyboard_input() {
        ctx.input(|i| {
            if i.key_pressed(Key::ArrowUp) {
                yukari = true;
            } else if i.key_pressed(Key::ArrowDown) {
                asagi = true;
            }
        });
    }

    egui::Window::new(tr_en("Orijinal Kopyalar", "Original Copies"))
        .id(egui::Id::new("orijinal_liste_pencere"))
        .open(&mut open)
        .default_width(520.0)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                if ui.button(tr_en("Yenile", "Refresh")).clicked() {
                    refresh = true;
                }
                if ui.button(tr_en("Klasörü Aç", "Open Folder")).clicked() {
                    if let Some(d) = orijinal_kopya_dir() {
                        let _ = std::fs::create_dir_all(&d);
                        let _ = std::process::Command::new("explorer").arg(d).spawn();
                    }
                }
                ui.separator();
                let liste_dolu = !list.is_empty();
                if ui
                    .add_enabled(liste_dolu, egui::Button::new(tr_en("▲ Yukarı", "▲ Up")))
                    .clicked()
                {
                    yukari = true;
                }
                if ui
                    .add_enabled(liste_dolu, egui::Button::new(tr_en("▼ Aşağı", "▼ Down")))
                    .clicked()
                {
                    asagi = true;
                }
            });
            ui.separator();
            if list.is_empty() {
                ui.label(tr_en(
                    "Henüz kayıtlı orijinal kopya yok. Sağ paneldeki \"Orijinale Ekle\" butonunu kullanın.",
                    "No saved copies yet. Use the \"Add to Originals\" button on the right panel.",
                ));
            }
            egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                for p in &list {
                    ui.horizontal(|ui| {
                        if ui.button(tr_en("Aç", "Open")).clicked() {
                            sonuc = OrijinalIslem::Ac(p.clone());
                        }
                        let secili = onizlenen == Some(p.as_path());
                        if ui
                            .selectable_label(secili, tr_en("Ön İzle", "Preview"))
                            .clicked()
                        {
                            // Seçili kopyada tekrar basılırsa ön izleme kapanır.
                            sonuc = if secili {
                                OrijinalIslem::OnizlemeKapat
                            } else {
                                OrijinalIslem::Onizle(p.clone())
                            };
                        }
                        // Listede kalıbın kaydedildiği özgün ad görünür (tarih damgası değil).
                        let name = orijinal_gorunen_ad(p);
                        let tarih = p
                            .file_stem()
                            .and_then(|x| x.to_str())
                            .and_then(|x| x.rsplit_once("__").map(|(_, t)| t.to_string()))
                            .unwrap_or_default();
                        let lbl_resp = ui
                            .selectable_label(secili, name)
                            .on_hover_text(tarih);
                        if secili && (yukari || asagi) {
                            lbl_resp.scroll_to_me(Some(egui::Align::Center));
                        }
                        if lbl_resp.clicked() {
                            sonuc = if secili {
                                OrijinalIslem::OnizlemeKapat
                            } else {
                                OrijinalIslem::Onizle(p.clone())
                            };
                        }
                        if pending_del.as_ref() == Some(p) {
                            ui.colored_label(
                                Color32::from_rgb(0xB9, 0x1C, 0x1C),
                                tr_en("Silinsin mi?", "Delete?"),
                            );
                            if ui.button(tr_en("Evet", "Yes")).clicked() {
                                do_delete = Some(p.clone());
                            }
                            if ui.button(tr_en("Hayır", "No")).clicked() {
                                pending_del = None;
                            }
                        } else if ui.button(tr_en("Sil", "Delete")).clicked() {
                            pending_del = Some(p.clone());
                        }
                    });
                }
            });
        });

    if !list.is_empty() && (yukari || asagi) {
        let cur_idx = onizlenen.and_then(|sel| list.iter().position(|p| p.as_path() == sel));
        let next_idx = match (cur_idx, yukari) {
            (Some(i), true) => {
                if i == 0 {
                    list.len() - 1
                } else {
                    i - 1
                }
            }
            (Some(i), false) => (i + 1) % list.len(),
            (None, true) => list.len() - 1,
            (None, false) => 0,
        };
        sonuc = OrijinalIslem::Onizle(list[next_idx].clone());
    }

    if let Some(p) = do_delete {
        // Yalnızca "orijinaller" klasöründeki yedek silinir; asıl kalıp dosyasına dokunulmaz.
        let _ = std::fs::remove_file(&p);
        pending_del = None;
        refresh = true;
    }
    if refresh {
        list = list_originals();
    }
    // Kopya düzenleyicide açılınca liste kapanır; ön izleme de kapanır.
    if matches!(sonuc, OrijinalIslem::Ac(_)) {
        open = false;
    }
    ctx.data_mut(|d| {
        match pending_del {
            Some(p) => d.insert_temp(del_id, p),
            None => {
                d.remove::<PathBuf>(del_id);
            }
        }
        d.insert_temp(open_id, open);
        d.insert_temp(data_id, list);
    });
    sonuc
}

/// İki pencere arasında eleman taşımak için ortak dosyalar
/// (Windows: %APPDATA%\StollKalipEditoru\eleman_tasi.shp + eleman_tasi.txt).
fn eleman_tasi_dosyalari() -> Option<(PathBuf, PathBuf)> {
    let base = std::env::var_os("APPDATA").or_else(|| std::env::var_os("HOME"))?;
    let dir = PathBuf::from(base).join("StollKalipEditoru");
    Some((dir.join("eleman_tasi.shp"), dir.join("eleman_tasi.txt")))
}

impl KalipEditorApp {
      /// Seçili elemanı (1. eleman dahil) ortak dosyaya yazar; diğer penceredeki "Elemanı Al" bunu okur.
    fn eleman_gonder(&mut self) {
        let idx = self.state.selected_elem;
        if idx >= self.doc.elements.len() {
            self.state.set_status(
                tr_en(
                    "Önce gönderilecek bir eleman seçin.",
                    "Select an element to send first.",
                ),
                true,
            );
            return;
        }
        let Some((shp, txt)) = eleman_tasi_dosyalari() else {
            self.state.set_status("APPDATA", true);
            return;
        };
        if let Some(dir) = shp.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let mut tmp = self.doc.clone();
        tmp.file_path = None;
        tmp.header.write_protected = false;
        match prepare_and_save_doc(&mut tmp, &shp, true) {
            Ok(_) => match std::fs::write(&txt, idx.to_string()) {
                Ok(()) => self.state.set_status(
                    if is_en() {
                        format!(
                            "Element {} sent. Press 'Receive Element' in the other window.",
                            idx + 1
                        )
                    } else {
                        format!(
                            "{}. eleman gönderildi. Diğer pencerede 'Elemanı Al'a basın.",
                            idx + 1
                        )
                    },
                    false,
                ),
                Err(e) => self.state.set_status(e.to_string(), true),
            },
            Err(e) => self.state.set_status(
                format!("{}: {e}", tr_en("Gönderilemedi", "Could not send")),
                true,
            ),
        }
    }


    /// Diğer pencerenin gönderdiği elemanı, bu pencerede seçili olan elemanın yerine yazar.
    fn eleman_al(&mut self) {
        let Some((shp, txt)) = eleman_tasi_dosyalari() else {
            self.state.set_status("APPDATA", true);
            return;
        };
        let Some(src_idx) = std::fs::read_to_string(&txt)
            .ok()
            .and_then(|t| t.trim().parse::<usize>().ok())
        else {
            self.state.set_status(
                tr_en(
                    "Gönderilmiş bir eleman yok. Diğer pencerede 'Elemanı Gönder'e basın.",
                    "No element has been sent. Press 'Send Element' in the other window.",
                ),
                true,
            );
            return;
        };
        let loaded = match load_file(&shp) {
            Ok(d) => d,
            Err(e) => {
                self.state.set_status(
                    format!("{}: {e}", tr_en("Okunamadı", "Could not read")),
                    true,
                );
                return;
            }
        };
        let Some(src_el) = loaded.elements.get(src_idx).cloned() else {
            self.state.set_status(
                tr_en("Gönderilen eleman bulunamadı.", "Sent element not found."),
                true,
            );
            return;
        };

        let dst_idx = self.state.selected_elem;
        if dst_idx >= self.doc.elements.len() {
            self.state.set_status(
                tr_en(
                    "Önce üzerine yazılacak hedef elemanı seçin.",
                    "Select a target element to replace first.",
                ),
                true,
            );
            return;
        }

        self.reset_element_scoped_modals();
        self.push_undo(tr_en("Eleman al", "Receive element"));

        if dst_idx == 0 {
            let dst_el = &mut self.doc.elements[0];
            dst_el.mirrored = src_el.mirrored;
            dst_el.left_lines = src_el.left_lines;
            dst_el.right_lines = src_el.right_lines;
            dst_el.left_points = src_el.left_points;
            dst_el.right_points = src_el.right_points;
            dst_el.has_left_points_section = src_el.has_left_points_section;
            dst_el.has_right_points_section = src_el.has_right_points_section;
            if let Some(first) = dst_el.left_lines.first_mut() {
                first.function = LineFunction::BaseLine;
            }
            if let Some(first) = dst_el.right_lines.first_mut() {
                first.function = LineFunction::BaseLine;
            }
        } else {
            self.doc.elements[dst_idx] = src_el;
        }

        sync_all_mirrored_elements(&mut self.doc);
        auto_sync_closing_lines(&mut self.doc);
        self.doc.dirty = true;
        self.state.selected_elem = dst_idx;
        self.state.table_mode = TableMode::LeftLines;
        self.state.active_table_side = LineSide::Left;
        self.state.selected_rows.clear();
        self.state.focused_cell = None;
        self.clamp_selection_after_doc_change();
        self.state.set_status(
            if is_en() {
                format!("Element {} replaced with received element.", dst_idx + 1)
            } else {
                format!("Gönderilen eleman {}. elemanın yerine alındı.", dst_idx + 1)
            },
            false,
        );
    }
}
