#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod single_instance;
mod ui;

use std::path::PathBuf;

use stoll_kalip_editoru::catalog::{
    enable_per_monitor_dpi_awareness, monitor_scale_factor_for_rect,
    validate_saved_window_placement, UserSettings,
};

use crate::app::KalipEditorApp;

fn install_crash_log_hook() {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let dir = UserSettings::appdata_dir();
        let _ = std::fs::create_dir_all(&dir);
        let log_path = dir.join("crash.log");
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let bt = std::backtrace::Backtrace::force_capture();
        let entry = format!(
            "=== CRASH v{} (unix={ts}) ===\n{info}\nBacktrace:\n{bt}\n\n",
            env!("CARGO_PKG_VERSION")
        );
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path)
        {
            use std::io::Write;
            let _ = f.write_all(entry.as_bytes());
        }
        default_hook(info);
    }));
}

fn main() -> eframe::Result<()> {
    install_crash_log_hook();
    if let Some(code) = stoll_kalip_editoru::m1_integration::try_handle_cli_action() {
        std::process::exit(code);
    }
    if let Some(code) = stoll_kalip_editoru::doubling_addon::try_handle_cli_action() {
        std::process::exit(code);
    }
    let initial_paths: Vec<PathBuf> =
        stoll_kalip_editoru::m1_integration::extract_gui_initial_paths_and_cleanup();
    let _instance_guard = match single_instance::try_acquire_or_forward(&initial_paths) {
        Some(g) => g,
        None => return Ok(()),
    };
    let is_capture = std::env::var_os("KALIPEDITOR_CAPTURE_DIR").is_some();

    let saved_placement = if !is_capture {
        enable_per_monitor_dpi_awareness();
        let settings = UserSettings::load();
        validate_saved_window_placement(&settings)
    } else {
        None
    };

    let icon_data = build_app_icon();

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Yeni - Stoll Kalıp Editörü")
        .with_min_inner_size([760.0, 500.0])
        .with_drag_and_drop(true)
        .with_icon(icon_data);

    if let Some(p) = saved_placement {
        let scale = monitor_scale_factor_for_rect(p.x, p.y, p.w, p.h).max(0.5);
        viewport = viewport
            .with_position([p.x as f32 / scale, p.y as f32 / scale])
            .with_inner_size([p.w as f32 / scale, p.h as f32 / scale]);
    } else {
        viewport = viewport.with_inner_size([1360.0, 860.0]);
    }

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        "Stoll Kalıp Editörü",
        options,
        Box::new(move |cc| Ok(Box::new(KalipEditorApp::new(cc, initial_paths, saved_placement)))),
    )
}

/// Load the window icon directly from `assets/app.ico` (supports 32-bit BMP/DIB ICO entries).
fn build_app_icon() -> egui::IconData {
    const ICO: &[u8] = include_bytes!("../assets/app.ico");
    let count = u16::from_le_bytes([ICO[4], ICO[5]]) as usize;

    // En yüksek çözünürlüklü 32-bit ikonu seç
    let mut best_offset = 0usize;
    let mut best_size = 0usize;
    let mut best_dim = 0u32;

    for i in 0..count {
        let entry = 6 + i * 16;
        let w = if ICO[entry] == 0 { 256 } else { ICO[entry] as u32 };
        let h = if ICO[entry + 1] == 0 { 256 } else { ICO[entry + 1] as u32 };
        let bpp = u16::from_le_bytes([ICO[entry + 6], ICO[entry + 7]]);
        let size = u32::from_le_bytes([
            ICO[entry + 8],
            ICO[entry + 9],
            ICO[entry + 10],
            ICO[entry + 11],
        ]) as usize;
        let offset = u32::from_le_bytes([
            ICO[entry + 12],
            ICO[entry + 13],
            ICO[entry + 14],
            ICO[entry + 15],
        ]) as usize;

        // PNG imzası varsa atla (harici kütüphanesiz sadece BMP/DIB okunur)
        if ICO.get(offset..offset + 4) == Some(b"\x89PNG") {
            continue;
        }

        if (bpp == 32 || best_size == 0) && w >= best_dim {
            best_dim = w.max(h);
            best_offset = offset;
            best_size = size;
        }
    }

    let dib = &ICO[best_offset..best_offset + best_size];
    let header_size = u32::from_le_bytes([dib[0], dib[1], dib[2], dib[3]]) as usize;
    let width = i32::from_le_bytes([dib[4], dib[5], dib[6], dib[7]]).unsigned_abs();
    let height = (i32::from_le_bytes([dib[8], dib[9], dib[10], dib[11]]).unsigned_abs()) / 2;

    let pixels = &dib[header_size..];
    let mut rgba = vec![0u8; (width * height * 4) as usize];

    // ICO içindeki BMP verisi alttan üste (bottom-up) ve BGRA sırasındadır
    for y in 0..height {
        let src_row = ((height - 1 - y) * width * 4) as usize;
        let dst_row = (y * width * 4) as usize;
        for x in 0..width {
            let s = src_row + (x * 4) as usize;
            let d = dst_row + (x * 4) as usize;
            rgba[d] = pixels[s + 2];     // R
            rgba[d + 1] = pixels[s + 1]; // G
            rgba[d + 2] = pixels[s];     // B
            rgba[d + 3] = pixels[s + 3]; // A
        }
    }

    egui::IconData {
        rgba,
        width,
        height,
    }
}

