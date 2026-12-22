pub mod bitmap;
pub mod parser;
pub mod serializer;

use std::fs::File;
use std::io::{Cursor, Read, Write};
use std::path::Path;

use thiserror::Error;

use crate::io::bitmap::render_muster_bitmap;
use crate::io::parser::{decode_form_utf16le, parse_form_text};
use crate::io::serializer::{encode_form_utf16le, serialize_form_text};
use crate::model::{FormDocument, OlePreservedStreams};

pub const STREAM_FORM: &str = "/Form";
pub const STREAM_MUSTER_BITMAP: &str = "/MusterBitmap";
pub const STREAM_SUMMARY_INFO: &str = "/\x05SummaryInformation";
pub const STREAM_EDITOR_META: &str = "/StollKalipEditorMeta";

#[derive(Debug, Error)]
pub enum IoError {
    #[error("Dosya I/O hatası: {0}")]
    Io(#[from] std::io::Error),
    #[error("OLE2/CFB format hatası: {0}")]
    Ole(String),
    #[error("Form stream eksik veya geçersiz: {0}")]
    Parse(String),
}

/// Load a Stoll `.shp` or `.shv` OLE2 Compound File from disk.
pub fn load_file(path: impl AsRef<Path>) -> Result<FormDocument, IoError> {
    let path = path.as_ref();
    let bytes = std::fs::read(path)?;
    let mut doc = load_from_bytes(&bytes)?;
    doc.file_path = Some(path.to_path_buf());
    doc.dirty = false;
    Ok(doc)
}

/// Load a Stoll `.shp` or `.shv` OLE2 Compound File from an in-memory byte slice.
pub fn load_from_bytes(bytes: &[u8]) -> Result<FormDocument, IoError> {
    let cursor = Cursor::new(bytes);
    let mut comp = cfb::CompoundFile::open(cursor).map_err(|e| IoError::Ole(e.to_string()))?;

    let mut form_bytes: Option<Vec<u8>> = None;
    let mut editor_meta_bytes: Option<Vec<u8>> = None;
    let mut ole = OlePreservedStreams::default();

    let stream_paths: Vec<String> = comp
        .walk()
        .filter(|e| e.is_stream())
        .map(|e| e.path().to_string_lossy().to_string())
        .collect();

    for sp in stream_paths {
        let mut s = comp
            .open_stream(&sp)
            .map_err(|e| IoError::Ole(format!("{sp}: {e}")))?;
        let mut data = Vec::new();
        s.read_to_end(&mut data)?;

        let norm = sp.replace('\\', "/");
        if norm == "/Form" || norm == "Form" {
            form_bytes = Some(data);
        } else if norm == "/MusterBitmap" || norm == "MusterBitmap" {
            ole.muster_bitmap = Some(data);
        } else if norm == "/\x05SummaryInformation" || norm == "\x05SummaryInformation" {
            ole.summary_info = Some(data);
        } else if norm == STREAM_EDITOR_META || norm == "StollKalipEditorMeta" {
            editor_meta_bytes = Some(data);
        } else {
            ole.extra_streams.push((norm, data));
        }
    }

    let raw_form = form_bytes.ok_or_else(|| IoError::Parse("OLE2 dosyasında 'Form' akışı bulunamadı".into()))?;
    let (text, had_bom, trailing_newline) =
        decode_form_utf16le(&raw_form).map_err(IoError::Parse)?;
    ole.form_had_bom = had_bom;
    ole.form_trailing_newline = trailing_newline;

    let mut doc = parse_form_text(&text, ole).map_err(IoError::Parse)?;
    if let Some(meta_raw) = editor_meta_bytes {
        apply_editor_meta_bytes(&mut doc, &meta_raw);
    }
    Ok(doc)
}

/// Save options controlling `MusterBitmap` regeneration vs verbatim preservation.
#[derive(Debug, Clone, Copy)]
pub struct SaveOptions {
    /// If true, regenerate `MusterBitmap` from current shape geometry; if false, preserve original bytes if present.
    pub regenerate_bitmap: bool,
    pub bitmap_max_dim: u32,
}

impl Default for SaveOptions {
    fn default() -> Self {
        Self {
            regenerate_bitmap: true,
            bitmap_max_dim: 202,
        }
    }
}

/// Save a `FormDocument` to a `.shp` or `.shv` OLE2 Compound File on disk.
pub fn save_file(doc: &FormDocument, path: impl AsRef<Path>) -> Result<(), IoError> {
    save_file_with_options(doc, path, SaveOptions::default())
}

/// Prepare a `FormDocument` for saving (update header name, regenerate GUIDs on Save As,
/// clear `write_protected` before writing, close open closed-contour elements, enforce
/// monotonic line `TagID`s, and validate), write atomically to `path`, and commit the
/// updated state back into `doc` ONLY if writing succeeds.
pub fn prepare_and_save_doc(
    doc: &mut FormDocument,
    path: impl AsRef<Path>,
    save_as: bool,
) -> Result<crate::math::ValidationReport, IoError> {
    let path_ref = path.as_ref();
    let mut to_save = doc.clone();

    if let Some(stem) = path_ref.file_stem().and_then(|s| s.to_str()) {
        if !stem.is_empty() {
            to_save.header.name = stem.to_string();
        }
    }
    if save_as {
        // Farklı Kaydet: M1plus deseninde kaynak kalıpla TagId/GuidId çakışmasını önlemek için yeni kimlik üret.
        let new_guid = || format!("{{{}}}", uuid::Uuid::new_v4().to_string().to_uppercase());
        to_save.header.tag_id = new_guid();
        for el in &mut to_save.elements {
            el.guid_id = new_guid();
            for (idx, line) in el.left_lines.iter_mut().enumerate() {
                line.guid_id = new_guid();
                if !line.param_guid_id.is_empty() {
                    line.param_guid_id = new_guid();
                }
                if el.mirrored {
                    if let Some(rline) = el.right_lines.get_mut(idx) {
                        rline.guid_id = line.guid_id.clone();
                        rline.param_guid_id = line.param_guid_id.clone();
                    }
                }
            }
            for (idx, line) in el.right_lines.iter_mut().enumerate() {
                if !el.mirrored || idx >= el.left_lines.len() {
                    line.guid_id = new_guid();
                    if !line.param_guid_id.is_empty() {
                        line.param_guid_id = new_guid();
                    }
                }
            }
        }
    }

    // Clear write_protected BEFORE writing so a Save As copy of a read-only pattern is writable on disk.
    to_save.header.write_protected = false;
    // Auto-close any open closed-contour elements before saving
    crate::math::ensure_all_closing_lines(&mut to_save);
    // Ensure TagIDs are strictly monotonic across the entire document (matching 460/460 real Stoll files)
    to_save.ensure_monotonic_line_tag_ids();
    // Ensure LastPunkteTagId >= max(PunktTagId) across all standalone & line-attached points (297/297 Stoll files)
    let max_pt_tag = to_save
        .elements
        .iter()
        .flat_map(|e| {
            e.left_points
                .iter()
                .chain(e.right_points.iter())
                .chain(
                    e.left_lines
                        .iter()
                        .chain(e.right_lines.iter())
                        .flat_map(|l| l.points.iter()),
                )
        })
        .map(|p| p.punkt_tag_id)
        .max()
        .unwrap_or(0);
    if max_pt_tag > 0 || to_save.header.last_point_tag_id.is_some() {
        let cur_pt = to_save.header.last_point_tag_id.unwrap_or(0);
        to_save.header.last_point_tag_id = Some(cur_pt.max(max_pt_tag));
    }

    let report = crate::math::validate_document(&to_save);
    save_file(&to_save, path_ref)?;

    to_save.file_path = Some(path_ref.to_path_buf());
    to_save.dirty = false;
    *doc = to_save;
    Ok(report)
}

/// Atomically write `bytes` to `path` by writing to a sibling temporary file,
/// flushing to disk (`sync_all`), and replacing the target via Win32 `MoveFileExW`
/// (`MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH`). If any step fails, the
/// temporary file is cleaned up and the existing target file remains intact.
fn write_bytes_atomically(path: &Path, bytes: &[u8]) -> Result<(), IoError> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let fname = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("stoll_form");
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp_path = parent.join(format!(".{fname}.tmp.{pid}.{nanos}"));

    let write_res = (|| -> std::io::Result<()> {
        let mut f = File::create(&tmp_path)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        Ok(())
    })();
    if let Err(e) = write_res {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(IoError::Io(e));
    }

    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        const MOVEFILE_REPLACE_EXISTING: u32 = 0x1;
        const MOVEFILE_WRITE_THROUGH: u32 = 0x8;
        extern "system" {
            fn MoveFileExW(
                lp_existing_file_name: *const u16,
                lp_new_file_name: *const u16,
                dw_flags: u32,
            ) -> i32;
        }
        let src: Vec<u16> = tmp_path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let dst: Vec<u16> = path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let mut last_err: Option<std::io::Error> = None;
        for attempt in 0..5u64 {
            let ok = unsafe {
                MoveFileExW(
                    src.as_ptr(),
                    dst.as_ptr(),
                    MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
                )
            };
            if ok != 0 {
                return Ok(());
            }
            let err = std::io::Error::last_os_error();
            let raw = err.raw_os_error().unwrap_or(0);
            // Retry transient sharing/lock/AV errors (ERROR_ACCESS_DENIED=5, ERROR_SHARING_VIOLATION=32, ERROR_LOCK_VIOLATION=33)
            let transient = matches!(raw, 5 | 32 | 33);
            last_err = Some(err);
            if !transient || attempt == 4 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(40 + attempt * 15));
        }
        let _ = std::fs::remove_file(&tmp_path);
        Err(IoError::Io(last_err.unwrap_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::Other, "MoveFileExW failed")
        })))
    }

    #[cfg(not(windows))]
    {
        let mut last_err: Option<std::io::Error> = None;
        for attempt in 0..5u64 {
            match std::fs::rename(&tmp_path, path) {
                Ok(()) => return Ok(()),
                Err(e) => {
                    last_err = Some(e);
                    if attempt == 4 {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(40 + attempt * 15));
                }
            }
        }
        let _ = std::fs::remove_file(&tmp_path);
        Err(IoError::Io(last_err.unwrap_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::Other, "rename failed")
        })))
    }
}

/// Save a `FormDocument` to disk with custom `SaveOptions`.
pub fn save_file_with_options(
    doc: &FormDocument,
    path: impl AsRef<Path>,
    options: SaveOptions,
) -> Result<(), IoError> {
    let path_ref = path.as_ref();
    let bytes = if doc.header.name.trim().is_empty() {
        let mut named = doc.clone();
        if let Some(stem) = path_ref.file_stem().and_then(|s| s.to_str()) {
            if !stem.is_empty() {
                named.header.name = stem.to_string();
            }
        }
        save_to_bytes_with_options(&named, options)?
    } else {
        save_to_bytes_with_options(doc, options)?
    };
    write_bytes_atomically(path_ref, &bytes)
}

/// Serialize a `FormDocument` to an in-memory OLE2 Compound File byte vector.
pub fn save_to_bytes(doc: &FormDocument) -> Result<Vec<u8>, IoError> {
    save_to_bytes_with_options(doc, SaveOptions::default())
}

/// Serialize a `FormDocument` to an in-memory OLE2 byte vector with custom `SaveOptions`.
pub fn save_to_bytes_with_options(
    doc: &FormDocument,
    options: SaveOptions,
) -> Result<Vec<u8>, IoError> {
    let cursor = Cursor::new(Vec::new());
    let mut comp =
        cfb::CompoundFile::create_with_version(cfb::Version::V3, cursor)
            .map_err(|e| IoError::Ole(e.to_string()))?;

    // 1. Write `MusterBitmap` first so it sits at Root Entry's child in the CFB
    //    directory BST (`Form` on its left, `\x05SummaryInformation` on its right),
    //    matching Stoll's balanced directory tree topology.
    let bitmap_bytes = if options.regenerate_bitmap || doc.ole.muster_bitmap.is_none() {
        render_muster_bitmap(doc, options.bitmap_max_dim)
    } else {
        doc.ole.muster_bitmap.clone().unwrap_or_else(|| vec![0u8; 8])
    };
    {
        let mut s = comp
            .create_stream(STREAM_MUSTER_BITMAP)
            .map_err(|e| IoError::Ole(e.to_string()))?;
        s.write_all(&bitmap_bytes)?;
    }

    // 2. Write `Form` stream (UTF-16LE, exact BOM/CRLF preservation).
    // If UI density is unset (0.0), write Stoll's safe factory default (30.0 / 100mm) into `/Form`
    // so M1plus never divides by zero, while `/StollKalipEditorMeta` records `density_unset=1`.
    let form_text = if !doc.header.density_x.is_finite()
        || doc.header.density_x <= 0.0
        || !doc.header.density_y.is_finite()
        || doc.header.density_y <= 0.0
    {
        let mut safe_doc = doc.clone();
        if !safe_doc.header.density_x.is_finite() || safe_doc.header.density_x <= 0.0 {
            safe_doc.header.density_x = 30.0;
        }
        if !safe_doc.header.density_y.is_finite() || safe_doc.header.density_y <= 0.0 {
            safe_doc.header.density_y = 30.0;
        }
        serialize_form_text(&safe_doc)
    } else {
        serialize_form_text(doc)
    };
    let form_bytes = encode_form_utf16le(&form_text, doc.ole.form_had_bom);
    {
        let mut s = comp
            .create_stream(STREAM_FORM)
            .map_err(|e| IoError::Ole(e.to_string()))?;
        s.write_all(&form_bytes)?;
    }

    // 3. Preserve `\x05SummaryInformation` stream if present
    if let Some(ref summary) = doc.ole.summary_info {
        let mut s = comp
            .create_stream(STREAM_SUMMARY_INFO)
            .map_err(|e| IoError::Ole(e.to_string()))?;
        s.write_all(summary)?;
    }

    // 4. Preserve any additional unknown streams verbatim (creating parent storages if nested)
    for (sp, data) in &doc.ole.extra_streams {
        let path_obj = std::path::Path::new(sp);
        if let Some(parent) = path_obj.parent() {
            let p_str = parent.to_string_lossy();
            if !p_str.is_empty() && p_str != "/" && p_str != "\\" {
                let _ = comp.create_storage_all(parent);
            }
        }
        let mut s = comp
            .create_stream(sp)
            .map_err(|e| IoError::Ole(e.to_string()))?;
        s.write_all(data)?;
    }

    // 5. Write `/StollKalipEditorMeta` sidecar stream if any line has curve metadata
    if let Some(meta_bytes) = serialize_editor_meta_bytes(doc) {
        let mut s = comp
            .create_stream(STREAM_EDITOR_META)
            .map_err(|e| IoError::Ole(e.to_string()))?;
        s.write_all(&meta_bytes)?;
    }

    comp.flush().map_err(|e| IoError::Ole(e.to_string()))?;
    let mut bytes = comp.into_inner().into_inner();

    // MS-CFB Section 2.2: "If Major Version is 3, the Number of Directory Sectors MUST be zero."
    // `cfb` 0.7 hardcodes `num_dir_sectors = 1` in `create_with_version`, which causes Windows
    // `StgOpenStorage` / MFC (`vecformeditor.exe`) to reject the file with `STG_E_DOCFILECORRUPT`
    // (`0x80030109` / "Belge dosyası bozuk.").
    if bytes.len() >= 512 && u16::from_le_bytes([bytes[26], bytes[27]]) == 3 {
        bytes[40..44].copy_from_slice(&0u32.to_le_bytes());
    }

    Ok(bytes)
}

/// Serialize a standalone `[Kurve]` + `[KurvenLinie]` curve into an OLE2 CFB v3 `.FormCurve` byte vector
/// containing a single UTF-16LE (no BOM) + CRLF `Form` stream matching Stoll M1plus 1:1.
pub fn save_form_curve_to_bytes(curve: &crate::model::CurveData) -> Result<Vec<u8>, IoError> {
    let cursor = Cursor::new(Vec::new());
    let mut comp = cfb::CompoundFile::create_with_version(cfb::Version::V3, cursor)
        .map_err(|e| IoError::Ole(e.to_string()))?;

    let text = crate::io::serializer::serialize_curve_text(curve);
    let form_bytes = encode_form_utf16le(&text, false);
    {
        let mut s = comp
            .create_stream(STREAM_FORM)
            .map_err(|e| IoError::Ole(e.to_string()))?;
        s.write_all(&form_bytes)?;
    }

    comp.flush().map_err(|e| IoError::Ole(e.to_string()))?;
    let mut bytes = comp.into_inner().into_inner();
    if bytes.len() >= 512 && u16::from_le_bytes([bytes[26], bytes[27]]) == 3 {
        bytes[40..44].copy_from_slice(&0u32.to_le_bytes());
    }
    Ok(bytes)
}

/// Save a standalone curve (`[Kurve]` + `[KurvenLinie]` blocks) to a Stoll `.FormCurve` OLE2 CFB v3 file.
pub fn save_form_curve(path: impl AsRef<Path>, curve: &crate::model::CurveData) -> Result<(), IoError> {
    let bytes = save_form_curve_to_bytes(curve)?;
    write_bytes_atomically(path.as_ref(), &bytes)
}

/// Load a standalone Stoll `.FormCurve` OLE2 CFB v3 file from disk into `CurveData`.
pub fn load_form_curve(path: impl AsRef<Path>) -> Result<crate::model::CurveData, IoError> {
    let bytes = std::fs::read(path.as_ref())?;
    load_form_curve_from_bytes(&bytes)
}

/// Load a standalone Stoll `.FormCurve` OLE2 CFB v3 file from an in-memory byte slice into `CurveData`.
pub fn load_form_curve_from_bytes(bytes: &[u8]) -> Result<crate::model::CurveData, IoError> {
    let cursor = Cursor::new(bytes);
    let mut comp = cfb::CompoundFile::open(cursor).map_err(|e| IoError::Ole(e.to_string()))?;

    let mut form_bytes: Option<Vec<u8>> = None;
    let stream_paths: Vec<String> = comp
        .walk()
        .filter(|e| e.is_stream())
        .map(|e| e.path().to_string_lossy().to_string())
        .collect();
    for sp in stream_paths {
        let norm = sp.replace('\\', "/");
        if norm == "/Form" || norm == "Form" {
            let mut s = comp
                .open_stream(&sp)
                .map_err(|e| IoError::Ole(format!("{sp}: {e}")))?;
            let mut data = Vec::new();
            s.read_to_end(&mut data)?;
            form_bytes = Some(data);
            break;
        }
    }

    let raw_form = form_bytes
        .ok_or_else(|| IoError::Parse("FormCurve dosyasında 'Form' akışı bulunamadı.".into()))?;
    let (text, _had_bom, _trailing_nl) =
        decode_form_utf16le(&raw_form).map_err(IoError::Parse)?;

    // Wrap into a minimal synthetic Form stream and reuse the lossless parser
    let wrapped = format!(
        "[Form] = 0\r\nName = CurveImport\r\n[Element] = 1\r\n[LinienLinks]\r\n[Kante] = 1\r\n{text}\r\n"
    );
    let doc = parse_form_text(&wrapped, OlePreservedStreams::default()).map_err(IoError::Parse)?;
    let curve = doc
        .elements
        .into_iter()
        .next()
        .and_then(|e| e.left_lines.into_iter().next())
        .and_then(|l| l.curve)
        .ok_or_else(|| {
            IoError::Parse("FormCurve dosyasında [Kurve] / [KurvenLinie] bölümü bulunamadı.".into())
        })?;
    if curve.steps.is_empty() {
        return Err(IoError::Parse("FormCurve dosyası hiç basamak içermiyor.".into()));
    }
    Ok(curve)
}

/// Import a lightweight ASCII `.dxf` (`LWPOLYLINE` / `LINE` entities) into a `FormDocument` in `InputFormat::Mm`.
pub fn import_dxf_file(path: impl AsRef<Path>) -> Result<FormDocument, IoError> {
    let path = path.as_ref();
    let text = std::fs::read_to_string(path)?;
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("DXF_Kalip");
    let mut doc = parse_dxf_contour(&text, stem)?;
    doc.file_path = None;
    doc.dirty = true;
    Ok(doc)
}

/// Parse ASCII DXF `LWPOLYLINE` / `LINE` contour vertices into a `FormDocument` (`InputFormat::Mm`).
pub fn parse_dxf_contour(text: &str, name: &str) -> Result<FormDocument, IoError> {
    let lines: Vec<&str> = text.lines().map(|l| l.trim()).collect();
    let mut pairs: Vec<(i32, &str)> = Vec::with_capacity(lines.len() / 2);
    let mut i = 0usize;
    while i + 1 < lines.len() {
        if let Ok(code) = lines[i].parse::<i32>() {
            pairs.push((code, lines[i + 1]));
            i += 2;
        } else {
            i += 1;
        }
    }

    let mut vertices: Vec<(f64, f64)> = Vec::new();
    let mut idx = 0usize;
    while idx < pairs.len() {
        if pairs[idx].0 == 0 && pairs[idx].1.eq_ignore_ascii_case("LWPOLYLINE") {
            let mut poly: Vec<(f64, f64)> = Vec::new();
            let mut cur_x: Option<f64> = None;
            let mut closed_poly = false;
            idx += 1;
            while idx < pairs.len() && pairs[idx].0 != 0 {
                match pairs[idx].0 {
                    70 => {
                        if let Ok(flags) = pairs[idx].1.parse::<i32>() {
                            closed_poly = (flags & 1) != 0;
                        }
                    }
                    10 => {
                        cur_x = pairs[idx]
                            .1
                            .parse::<f64>()
                            .ok()
                            .filter(|v| v.is_finite());
                    }
                    20 => {
                        if let (Some(x), Ok(y)) = (cur_x.take(), pairs[idx].1.parse::<f64>()) {
                            if y.is_finite() {
                                poly.push((x, y));
                            }
                        }
                    }
                    _ => {}
                }
                idx += 1;
            }
            if closed_poly && poly.len() >= 3 {
                let first = poly[0];
                let last = *poly.last().unwrap();
                if (first.0 - last.0).abs() > 1e-4 || (first.1 - last.1).abs() > 1e-4 {
                    poly.push(first);
                }
            }
            if poly.len() > vertices.len() {
                vertices = poly;
            }
            continue;
        }
        idx += 1;
    }

    // Fallback: collect and chain matching LINE entities if no LWPOLYLINE was found
    if vertices.len() < 2 {
        let mut segs: Vec<((f64, f64), (f64, f64))> = Vec::new();
        idx = 0;
        while idx < pairs.len() {
            if pairs[idx].0 == 0 && pairs[idx].1.eq_ignore_ascii_case("LINE") {
                let (mut x0, mut y0, mut x1, mut y1) = (None, None, None, None);
                idx += 1;
                while idx < pairs.len() && pairs[idx].0 != 0 {
                    match pairs[idx].0 {
                        10 => x0 = pairs[idx].1.parse::<f64>().ok().filter(|v| v.is_finite()),
                        20 => y0 = pairs[idx].1.parse::<f64>().ok().filter(|v| v.is_finite()),
                        11 => x1 = pairs[idx].1.parse::<f64>().ok().filter(|v| v.is_finite()),
                        21 => y1 = pairs[idx].1.parse::<f64>().ok().filter(|v| v.is_finite()),
                        _ => {}
                    }
                    idx += 1;
                }
                if let (Some(ax), Some(ay), Some(bx), Some(by)) = (x0, y0, x1, y1) {
                    if (bx - ax).abs() >= 1e-4 || (by - ay).abs() >= 1e-4 {
                        segs.push(((ax, ay), (bx, by)));
                    }
                }
                continue;
            }
            idx += 1;
        }
        if !segs.is_empty() {
            let mut used = vec![false; segs.len()];
            let start_i = segs
                .iter()
                .position(|&(a, _)| a.0.abs() < 1e-2 && a.1.abs() < 1e-2)
                .unwrap_or(0);
            used[start_i] = true;
            let (a0, mut cur_end) = segs[start_i];
            let mut line_pts = vec![a0, cur_end];
            loop {
                let mut found = None;
                for (si, &(sa, sb)) in segs.iter().enumerate() {
                    if used[si] {
                        continue;
                    }
                    if (sa.0 - cur_end.0).abs() < 1e-2 && (sa.1 - cur_end.1).abs() < 1e-2 {
                        found = Some((si, sb));
                        break;
                    }
                    if (sb.0 - cur_end.0).abs() < 1e-2 && (sb.1 - cur_end.1).abs() < 1e-2 {
                        found = Some((si, sa));
                        break;
                    }
                }
                match found {
                    Some((si, next_pt)) => {
                        used[si] = true;
                        cur_end = next_pt;
                        line_pts.push(next_pt);
                    }
                    None => break,
                }
            }
            vertices = line_pts;
        }
    }

    if vertices.len() < 2 {
        return Err(IoError::Parse(
            "DXF dosyasında geçerli LWPOLYLINE veya LINE konturu bulunamadı.".into(),
        ));
    }

    let mut doc = FormDocument::new_default_template();
    doc.header.name = name.to_string();
    doc.header.input_format = crate::model::InputFormat::Mm;
    doc.header.display_unit = crate::model::DisplayUnit::Mm;

    let hdr = doc.header.clone();
    let mut kantes = Vec::new();
    for w in vertices.windows(2) {
        let dx = w[1].0 - w[0].0;
        let dy = w[1].1 - w[0].1;
        if dx.abs() < 1e-4 && dy.abs() < 1e-4 {
            continue;
        }
        let is_first_seg = kantes.is_empty();
        let tag_id = doc.next_line_tag_id();
        let mut seg = crate::model::LineSegment {
            index: (kantes.len() + 1) as i32,
            tag_id,
            width_mm: crate::math::units::round2(dx),
            height_mm: crate::math::units::round2(dy),
            ..Default::default()
        };
        crate::math::units::recalc_line_from_mm(&mut seg, &hdr);
        crate::math::units::auto_detect_line_function(&mut seg, is_first_seg, true);
        kantes.push(seg);
    }

    if kantes.is_empty() {
        return Err(IoError::Parse(
            "DXF konturundan sıfır olmayan çizgi segmenti üretilemedi.".into(),
        ));
    }
    if let Some(last) = kantes.last_mut() {
        if last.rows == 0 && last.function != crate::model::LineFunction::BaseLine {
            last.last_line = 0;
            last.default_widening = 1;
        }
    }

    // Check whether the imported DXF contour is a full closed polygon vs a half-shape.
    // A closed polygon (first == last vertex) must NOT be mirrored onto itself, and any
    // descending side segments (`dy < 0`) must be converted into ascending `right_lines`
    // starting from the bottom hem so Stoll never receives negative `Reihen`.
    let is_closed_polygon = vertices.len() >= 4
        && (vertices.first().unwrap().0 - vertices.last().unwrap().0).abs() < 1e-3
        && (vertices.first().unwrap().1 - vertices.last().unwrap().1).abs() < 1e-3;

    if is_closed_polygon {
        let mut pts = vertices[..vertices.len() - 1].to_vec();
        let min_y = pts.iter().map(|p| p.1).fold(f64::INFINITY, f64::min);
        let max_y = pts.iter().map(|p| p.1).fold(f64::NEG_INFINITY, f64::max);
        let bot_eps = 1e-3;
        let top_eps = 1e-3;
        let has_height = (max_y - min_y) > 1e-3;
        let has_neg_dy = kantes.iter().any(|s| s.rows < 0 || s.height_mm < -1e-4);
        if has_height && has_neg_dy {
            let mut area2 = 0.0;
            for i in 0..pts.len() {
                let a = pts[i];
                let b = pts[(i + 1) % pts.len()];
                area2 += a.0 * b.1 - b.0 * a.1;
            }
            if area2 < 0.0 {
                pts.reverse();
            }
            let start_idx = pts
                .iter()
                .enumerate()
                .filter(|(_, p)| (p.1 - min_y).abs() <= bot_eps)
                .min_by(|a, b| a.1 .0.partial_cmp(&b.1 .0).unwrap_or(std::cmp::Ordering::Equal))
                .map(|(i, _)| i)
                .unwrap_or(0);
            pts.rotate_left(start_idx);
            let center_x = {
                let min_x = pts.iter().map(|p| p.0).fold(f64::INFINITY, f64::min);
                let max_x = pts.iter().map(|p| p.0).fold(f64::NEG_INFINITY, f64::max);
                (min_x + max_x) * 0.5
            };
            let top_idx = pts
                .iter()
                .enumerate()
                .position(|(_, p)| (p.1 - max_y).abs() <= top_eps)
                .unwrap_or(pts.len() / 2);
            let mut right_chain: Vec<(f64, f64)> = pts[..=top_idx].to_vec();
            let mut left_chain: Vec<(f64, f64)> = pts[top_idx..].to_vec();
            left_chain.push(pts[0]);
            left_chain.reverse();

            // Strip leading bottom-hem vertices on right_chain up to the bottom-right corner
            // so `right_lines[0]` (`BaseLine`) starts at `+half_hem_right` instead of `-half_hem_left`.
            if let Some(br_idx) = right_chain
                .iter()
                .enumerate()
                .take_while(|(_, p)| (p.1 - min_y).abs() <= bot_eps)
                .map(|(i, _)| i)
                .last()
            {
                if br_idx > 0 {
                    right_chain.drain(..br_idx);
                }
            }
            // Strip trailing horizontal top-edge vertices past top-left / top-right on BOTH chains
            // so closing lines close cleanly to `center_x` without overshooting across the centerline.
            while left_chain.len() >= 2
                && (left_chain[left_chain.len() - 1].1 - max_y).abs() <= top_eps
                && (left_chain[left_chain.len() - 2].1 - max_y).abs() <= top_eps
            {
                left_chain.pop();
            }
            while right_chain.len() >= 2
                && (right_chain[right_chain.len() - 1].1 - max_y).abs() <= top_eps
                && (right_chain[right_chain.len() - 2].1 - max_y).abs() <= top_eps
            {
                right_chain.pop();
            }
            // Stop each chain at its first local maximum if a neckline dip reverses downward
            if let Some(peak_l) = left_chain.windows(2).position(|w| w[1].1 < w[0].1 - top_eps) {
                left_chain.truncate(peak_l + 1);
            }
            if let Some(peak_r) = right_chain.windows(2).position(|w| w[1].1 < w[0].1 - top_eps) {
                right_chain.truncate(peak_r + 1);
            }

            let build_side = |chain: &[(f64, f64)],
                              is_left: bool,
                              doc_ref: &mut FormDocument|
             -> Vec<crate::model::LineSegment> {
                let mut side_k = Vec::new();
                if let Some(first) = chain.first() {
                    let base_dx = first.0 - center_x;
                    let mut base = crate::model::LineSegment {
                        index: 1,
                        tag_id: doc_ref.next_line_tag_id(),
                        width_mm: crate::math::units::round2(base_dx),
                        height_mm: 0.0,
                        function: crate::model::LineFunction::BaseLine,
                        ..Default::default()
                    };
                    crate::math::units::recalc_line_from_mm(&mut base, &hdr);
                    side_k.push(base);
                }
                for w in chain.windows(2) {
                    let dx = w[1].0 - w[0].0;
                    let dy = (w[1].1 - w[0].1).max(0.0);
                    if dx.abs() < 1e-4 && dy.abs() < 1e-4 {
                        continue;
                    }
                    let mut seg = crate::model::LineSegment {
                        index: (side_k.len() + 1) as i32,
                        tag_id: doc_ref.next_line_tag_id(),
                        width_mm: crate::math::units::round2(dx),
                        height_mm: crate::math::units::round2(dy),
                        ..Default::default()
                    };
                    crate::math::units::recalc_line_from_mm(&mut seg, &hdr);
                    crate::math::units::auto_detect_line_function(&mut seg, false, is_left);
                    side_k.push(seg);
                }
                side_k
            };

            let r_lines = build_side(&right_chain, false, &mut doc);
            let l_lines = build_side(&left_chain, true, &mut doc);
            if l_lines.len() >= 2 && r_lines.len() >= 2 {
                let el2 = &mut doc.elements[0];
                el2.left_lines = l_lines;
                el2.right_lines = r_lines;
                el2.mirrored = false;
                el2.has_left_lines_section = true;
                el2.has_right_lines_section = true;
                crate::math::ensure_all_closing_lines(&mut doc);
                crate::math::auto_sync_closing_lines(&mut doc);
                doc.elements[0].renumber_lines(crate::model::LineSide::Left);
                doc.elements[0].renumber_lines(crate::model::LineSide::Right);
                doc.dirty = true;
                return Ok(doc);
            }
        }
        let el = &mut doc.elements[0];
        el.left_lines = kantes;
        el.right_lines.clear();
        el.mirrored = false;
        el.has_right_lines_section = false;
        el.renumber_lines(crate::model::LineSide::Left);
    } else {
        let el = &mut doc.elements[0];
        el.left_lines = kantes;
        el.right_lines.clear();
        el.mirrored = true;
        el.renumber_lines(crate::model::LineSide::Left);
        crate::math::operations::sync_mirrored_right_lines(&mut doc, 0);
    }
    doc.dirty = true;
    Ok(doc)
}

/// Serialize per-line Curve Editor metadata into a compact UTF-8 text block for `/StollKalipEditorMeta`.
pub(crate) fn serialize_editor_meta_bytes(doc: &FormDocument) -> Option<Vec<u8>> {
    use crate::model::compute_curve_steps_hash;

    let mut lines = Vec::new();
    if !doc.header.density_x.is_finite() || doc.header.density_x <= 0.0 {
        lines.push("density_x_unset=1".to_string());
    }
    if !doc.header.density_y.is_finite() || doc.header.density_y <= 0.0 {
        lines.push("density_y_unset=1".to_string());
    }
    let mut ser_ei = 0usize;
    for (ei, el) in doc.elements.iter().enumerate() {
        if serializer::is_empty_secondary_element(ei, el) {
            continue;
        }
        for (side_ch, side_lines) in [('L', &el.left_lines), ('R', &el.right_lines)] {
            for (li, line) in side_lines.iter().enumerate() {
                let Some(ref curve) = line.curve else {
                    continue;
                };
                if curve.steps.is_empty() {
                    continue;
                }
                if let Some(ref m) = line.curve_meta {
                    let hash = compute_curve_steps_hash(&curve.steps);
                    let ctrl_str = m
                        .control_points
                        .iter()
                        .map(|&(u, v)| format!("{u:.5}:{v:.5}"))
                        .collect::<Vec<_>>()
                        .join(";");
                    let eff_rm = m.row_multiple.max(if m.even_courses { 2 } else { 1 });
                    lines.push(format!(
                        "E{ser_ei}:{side_ch}:{li}={},{},{},{},{},{},{},{},{hash},{},{},{}",
                        m.form.to_id(),
                        u8::from(m.reverse_j),
                        u8::from(m.drive_by_height),
                        m.step_x_mag,
                        m.step_y_mag,
                        u8::from(m.even_courses || eff_rm == 2),
                        u8::from(m.single_system || line.single_system_curve),
                        m.min_step_height,
                        m.j_depth,
                        ctrl_str,
                        eff_rm,
                    ));
                }
            }
        }
        ser_ei += 1;
    }
    if lines.is_empty() {
        None
    } else {
        let mut out = String::from("v=1\n");
        for l in lines {
            out.push_str(&l);
            out.push('\n');
        }
        Some(out.into_bytes())
    }
}

/// Parse `/StollKalipEditorMeta` and attach `curve_meta` to matching lines whose step hash still matches.
pub(crate) fn apply_editor_meta_bytes(doc: &mut FormDocument, raw: &[u8]) {
    use crate::model::{compute_curve_steps_hash, CurveEditorMeta, CurveForm};

    let Ok(text) = std::str::from_utf8(raw) else {
        return;
    };
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line == "v=1" {
            continue;
        }
        if line == "density_unset=1" {
            doc.header.density_x = 0.0;
            doc.header.density_y = 0.0;
            continue;
        }
        if line == "density_x_unset=1" {
            doc.header.density_x = 0.0;
            continue;
        }
        if line == "density_y_unset=1" {
            doc.header.density_y = 0.0;
            continue;
        }
        let Some((lhs, rhs)) = line.split_once('=') else {
            continue;
        };
        let mut parts_l = lhs.split(':');
        let (Some(e_str), Some(side_str), Some(li_str)) =
            (parts_l.next(), parts_l.next(), parts_l.next())
        else {
            continue;
        };
        let Ok(ei) = e_str.trim_start_matches('E').parse::<usize>() else {
            continue;
        };
        let Ok(li) = li_str.parse::<usize>() else {
            continue;
        };
        let vals: Vec<&str> = rhs.split(',').collect();
        if vals.len() < 9 {
            continue;
        }
        let (
            Ok(form_id),
            Ok(rev_j),
            Ok(by_h),
            Ok(sx),
            Ok(sy),
            Ok(ev),
            Ok(ss),
            Ok(min_h),
            Ok(hash),
        ) = (
            vals[0].parse::<i32>(),
            vals[1].parse::<u8>(),
            vals[2].parse::<u8>(),
            vals[3].parse::<i32>(),
            vals[4].parse::<i32>(),
            vals[5].parse::<u8>(),
            vals[6].parse::<u8>(),
            vals[7].parse::<i32>(),
            vals[8].parse::<u64>(),
        )
        else {
            continue;
        };

        let Some(el) = doc.elements.get_mut(ei) else {
            continue;
        };
        let target_lines = match side_str {
            "L" => &mut el.left_lines,
            "R" => &mut el.right_lines,
            _ => continue,
        };
        let Some(seg) = target_lines.get_mut(li) else {
            continue;
        };
        let Some(ref curve) = seg.curve else {
            continue;
        };
        if compute_curve_steps_hash(&curve.steps) != hash {
            continue;
        }
        let j_depth = vals
            .get(9)
            .and_then(|s| s.parse::<i32>().ok())
            .unwrap_or(0)
            .clamp(-1, 2);
        let control_points: Vec<(f64, f64)> = vals
            .get(10)
            .map(|s| {
                s.split(';')
                    .filter_map(|pair| {
                        let (us, vs) = pair.split_once(':')?;
                        let u = us.parse::<f64>().ok().filter(|v| v.is_finite())?.clamp(0.01, 0.99);
                        let v = vs.parse::<f64>().ok().filter(|v| v.is_finite())?.clamp(0.0, 1.0);
                        Some((u, v))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let row_multiple = vals
            .get(11)
            .and_then(|s| s.parse::<i32>().ok())
            .map(|v| v.clamp(1, 99))
            .unwrap_or(if ev != 0 { 2 } else { 1 });
        let single_sys = ss != 0;
        seg.single_system_curve = single_sys;
        seg.curve_meta = Some(CurveEditorMeta {
            form: CurveForm::from_id(form_id),
            reverse_j: rev_j != 0,
            drive_by_height: by_h != 0,
            step_x_mag: sx.clamp(1, 99),
            step_y_mag: sy.clamp(1, 99),
            even_courses: ev != 0 || row_multiple == 2,
            row_multiple,
            single_system: single_sys,
            min_step_height: min_h.clamp(0, 99),
            j_depth,
            control_points,
            steps_hash: hash,
        });
    }
}
