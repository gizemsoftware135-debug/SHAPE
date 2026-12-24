//! Cross-window Windows clipboard support for Stoll Kalıp Editörü.
//!
//! Uses custom registered Win32 clipboard formats (`StollKalipEditoru_Lines_v1` and
//! `StollKalipEditoru_Element_v1`) serialized with the native `serialize_form_text` /
//! `parse_form_text` engine so lines and secondary elements can be copied and pasted
//! seamlessly across separate running windows of the editor, while simultaneously
//! placing plain tab-separated text (`CF_UNICODETEXT`) on the clipboard for Excel/Notepad.

use crate::io::parser::parse_form_text;
use crate::io::serializer::serialize_form_text;
use crate::model::{
    ElementType, ExternalLocalModule, FormDocument, LineSegment, LineSide, OlePreservedStreams,
    ShapeElement,
};

const LINES_PREFIX_L: &str = "SIDE=L\n";
const LINES_PREFIX_R: &str = "SIDE=R\n";
const META_TRAILER_SEP: &str = "\n---STOLL_KALIP_EDITOR_META---\n";

/// Encode selected lines (plus source side and document external local modules) into a
/// portable UTF-8 payload string suitable for cross-window clipboard transfer.
pub fn encode_lines_clipboard_payload(
    side: LineSide,
    lines: &[LineSegment],
    ext_modules: &[ExternalLocalModule],
) -> String {
    let mut doc = FormDocument::new_default_template();
    doc.header.external_local_modules = ext_modules.to_vec();
    let mut el = ShapeElement::default();
    el.index = 1;
    el.art_tag_id = ElementType::BasicShape.to_id();
    el.mirrored = false;
    match side {
        LineSide::Left => {
            el.left_lines = lines.to_vec();
            el.has_left_lines_section = true;
            el.right_lines.clear();
            el.has_right_lines_section = false;
        }
        LineSide::Right => {
            el.right_lines = lines.to_vec();
            el.has_right_lines_section = true;
            el.left_lines.clear();
            el.has_left_lines_section = false;
        }
    }
    doc.elements = vec![el];
    let prefix = match side {
        LineSide::Left => LINES_PREFIX_L,
        LineSide::Right => LINES_PREFIX_R,
    };
    let mut out = String::with_capacity(prefix.len() + 512);
    out.push_str(prefix);
    out.push_str(&serialize_form_text(&doc));
    if let Some(meta_bytes) = crate::io::serialize_editor_meta_bytes(&doc) {
        if let Ok(meta_str) = String::from_utf8(meta_bytes) {
            out.push_str(META_TRAILER_SEP);
            out.push_str(&meta_str);
        }
    }
    out
}

/// Decode a lines clipboard payload produced by [`encode_lines_clipboard_payload`].
pub fn decode_lines_clipboard_payload(
    payload: &str,
) -> Option<(LineSide, Vec<LineSegment>, Vec<ExternalLocalModule>)> {
    let (side, rest) = if let Some(rest) = payload.strip_prefix(LINES_PREFIX_L) {
        (LineSide::Left, rest)
    } else if let Some(rest) = payload.strip_prefix(LINES_PREFIX_R) {
        (LineSide::Right, rest)
    } else {
        return None;
    };
    let (body, meta_opt) = match rest.split_once(META_TRAILER_SEP) {
        Some((b, m)) => (b, Some(m)),
        None => (rest, None),
    };
    let mut doc = parse_form_text(body, OlePreservedStreams::default()).ok()?;
    if let Some(meta) = meta_opt {
        crate::io::apply_editor_meta_bytes(&mut doc, meta.as_bytes());
    }
    let el = doc.elements.first()?;
    let lines = match side {
        LineSide::Left => el.left_lines.clone(),
        LineSide::Right => el.right_lines.clone(),
    };
    if lines.is_empty() {
        return None;
    }
    Some((side, lines, doc.header.external_local_modules))
}

/// Encode a secondary [`ShapeElement`] (refuses `BasicShape`) into a portable UTF-8 payload.
pub fn encode_element_clipboard_payload(
    el: &ShapeElement,
    ext_modules: &[ExternalLocalModule],
) -> Option<String> {
    if el.element_type() == ElementType::BasicShape {
        return None;
    }
    let mut doc = FormDocument::new_default_template();
    doc.header.external_local_modules = ext_modules.to_vec();
    let mut cloned = el.clone();
    cloned.index = 2;
    doc.elements = vec![cloned];
    let mut out = serialize_form_text(&doc);
    if let Some(meta_bytes) = crate::io::serialize_editor_meta_bytes(&doc) {
        if let Ok(meta_str) = String::from_utf8(meta_bytes) {
            out.push_str(META_TRAILER_SEP);
            out.push_str(&meta_str);
        }
    }
    Some(out)
}

/// Decode a secondary [`ShapeElement`] clipboard payload (refuses `BasicShape`).
pub fn decode_element_clipboard_payload(
    payload: &str,
) -> Option<(ShapeElement, Vec<ExternalLocalModule>)> {
    let (body, meta_opt) = match payload.split_once(META_TRAILER_SEP) {
        Some((b, m)) => (b, Some(m)),
        None => (payload, None),
    };
    let mut doc = parse_form_text(body, OlePreservedStreams::default()).ok()?;
    if let Some(meta) = meta_opt {
        crate::io::apply_editor_meta_bytes(&mut doc, meta.as_bytes());
    }
    let el = doc.elements.into_iter().next()?;
    if el.element_type() == ElementType::BasicShape {
        return None;
    }
    Some((el, doc.header.external_local_modules))
}

#[cfg(windows)]
mod imp {
    use std::ffi::c_void;
    use std::ptr;

    const CF_UNICODETEXT: u32 = 13;
    const GMEM_MOVEABLE: u32 = 0x0002;

    const LINES_FORMAT_NAME: &str = "StollKalipEditoru_Lines_v1\0";
    const ELEMENT_FORMAT_NAME: &str = "StollKalipEditoru_Element_v1\0";

    #[link(name = "user32")]
    extern "system" {
        fn OpenClipboard(h_wnd_new_owner: *mut c_void) -> i32;
        fn CloseClipboard() -> i32;
        fn EmptyClipboard() -> i32;
        fn RegisterClipboardFormatW(lpsz_format: *const u16) -> u32;
        fn SetClipboardData(u_format: u32, h_mem: *mut c_void) -> *mut c_void;
        fn GetClipboardData(u_format: u32) -> *mut c_void;
        fn IsClipboardFormatAvailable(format: u32) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GlobalAlloc(u_flags: u32, dw_bytes: usize) -> *mut c_void;
        fn GlobalLock(h_mem: *mut c_void) -> *mut c_void;
        fn GlobalUnlock(h_mem: *mut c_void) -> i32;
        fn GlobalSize(h_mem: *mut c_void) -> usize;
        fn GlobalFree(h_mem: *mut c_void) -> *mut c_void;
    }

    fn register_format(name_nul: &str) -> u32 {
        let wide: Vec<u16> = name_nul.encode_utf16().collect();
        unsafe { RegisterClipboardFormatW(wide.as_ptr()) }
    }

    fn alloc_copy_bytes(bytes: &[u8]) -> *mut c_void {
        if bytes.is_empty() {
            return ptr::null_mut();
        }
        unsafe {
            let h = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
            if h.is_null() {
                return ptr::null_mut();
            }
            let p = GlobalLock(h) as *mut u8;
            if p.is_null() {
                GlobalFree(h);
                return ptr::null_mut();
            }
            ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
            GlobalUnlock(h);
            h
        }
    }

    fn alloc_copy_utf16_nul(text: &str) -> *mut c_void {
        let mut wide: Vec<u16> = text.encode_utf16().collect();
        wide.push(0);
        let bytes = unsafe {
            std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2)
        };
        alloc_copy_bytes(bytes)
    }

    fn open_clipboard_retry() -> bool {
        for attempt in 0..5 {
            if unsafe { OpenClipboard(ptr::null_mut()) } != 0 {
                return true;
            }
            if attempt < 4 {
                std::thread::sleep(std::time::Duration::from_millis(12));
            }
        }
        false
    }

    fn read_utf8_format(fmt: u32) -> Option<String> {
        if fmt == 0 {
            return None;
        }
        if unsafe { IsClipboardFormatAvailable(fmt) } == 0 {
            return None;
        }
        if !open_clipboard_retry() {
            return None;
        }
        let result = unsafe {
            let h = GetClipboardData(fmt);
            if h.is_null() {
                None
            } else {
                let sz = GlobalSize(h);
                let p = GlobalLock(h) as *const u8;
                if p.is_null() || sz == 0 {
                    if !p.is_null() {
                        GlobalUnlock(h);
                    }
                    None
                } else {
                    let slice = std::slice::from_raw_parts(p, sz);
                    let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
                    let s = std::str::from_utf8(&slice[..end]).ok().map(|v| v.to_string());
                    GlobalUnlock(h);
                    s
                }
            }
        };
        unsafe { CloseClipboard() };
        result
    }

    pub fn write_lines(plain_text: &str, payload: &str) -> bool {
        let fmt = register_format(LINES_FORMAT_NAME);
        if fmt == 0 {
            return false;
        }
        if !open_clipboard_retry() {
            return false;
        }
        let mut ok = false;
        unsafe {
            if EmptyClipboard() != 0 {
                let h_txt = alloc_copy_utf16_nul(plain_text);
                if !h_txt.is_null() {
                    if SetClipboardData(CF_UNICODETEXT, h_txt).is_null() {
                        GlobalFree(h_txt);
                    }
                }
                let mut payload_bytes = payload.as_bytes().to_vec();
                payload_bytes.push(0);
                let h_custom = alloc_copy_bytes(&payload_bytes);
                if !h_custom.is_null() {
                    if !SetClipboardData(fmt, h_custom).is_null() {
                        ok = true;
                    } else {
                        GlobalFree(h_custom);
                    }
                }
            }
            CloseClipboard();
        }
        ok
    }

    pub fn read_lines_payload() -> Option<String> {
        let fmt = register_format(LINES_FORMAT_NAME);
        read_utf8_format(fmt)
    }

    pub fn has_lines() -> bool {
        let fmt = register_format(LINES_FORMAT_NAME);
        fmt != 0 && unsafe { IsClipboardFormatAvailable(fmt) } != 0
    }

    pub fn write_element(payload: &str) -> bool {
        let fmt = register_format(ELEMENT_FORMAT_NAME);
        if fmt == 0 {
            return false;
        }
        if !open_clipboard_retry() {
            return false;
        }
        let mut ok = false;
        unsafe {
            if EmptyClipboard() != 0 {
                let mut payload_bytes = payload.as_bytes().to_vec();
                payload_bytes.push(0);
                let h_custom = alloc_copy_bytes(&payload_bytes);
                if !h_custom.is_null() {
                    if !SetClipboardData(fmt, h_custom).is_null() {
                        ok = true;
                    } else {
                        GlobalFree(h_custom);
                    }
                }
            }
            CloseClipboard();
        }
        ok
    }

    pub fn read_element_payload() -> Option<String> {
        let fmt = register_format(ELEMENT_FORMAT_NAME);
        read_utf8_format(fmt)
    }

    pub fn has_element() -> bool {
        let fmt = register_format(ELEMENT_FORMAT_NAME);
        fmt != 0 && unsafe { IsClipboardFormatAvailable(fmt) } != 0
    }
}

#[cfg(not(windows))]
mod imp {
    pub fn write_lines(_plain_text: &str, _payload: &str) -> bool {
        false
    }
    pub fn read_lines_payload() -> Option<String> {
        None
    }
    pub fn has_lines() -> bool {
        false
    }
    pub fn write_element(_payload: &str) -> bool {
        false
    }
    pub fn read_element_payload() -> Option<String> {
        None
    }
    pub fn has_element() -> bool {
        false
    }
}

/// Write selected lines to the Windows clipboard as BOTH `CF_UNICODETEXT` and
/// `StollKalipEditoru_Lines_v1`.
pub fn write_lines_to_clipboard(
    plain_text: &str,
    side: LineSide,
    lines: &[LineSegment],
    ext_modules: &[ExternalLocalModule],
) -> bool {
    if lines.is_empty() {
        return false;
    }
    let payload = encode_lines_clipboard_payload(side, lines, ext_modules);
    imp::write_lines(plain_text, &payload)
}

/// Read lines from the Windows clipboard (`StollKalipEditoru_Lines_v1`), if present.
pub fn read_lines_from_clipboard() -> Option<(LineSide, Vec<LineSegment>, Vec<ExternalLocalModule>)>
{
    let payload = imp::read_lines_payload()?;
    decode_lines_clipboard_payload(&payload)
}

/// Quick check whether the Windows clipboard currently holds `StollKalipEditoru_Lines_v1`.
pub fn clipboard_has_lines() -> bool {
    imp::has_lines()
}

/// Write a secondary shape element (`!BasicShape`) to the Windows clipboard.
pub fn write_element_to_clipboard(
    el: &ShapeElement,
    ext_modules: &[ExternalLocalModule],
) -> bool {
    let Some(payload) = encode_element_clipboard_payload(el, ext_modules) else {
        return false;
    };
    imp::write_element(&payload)
}

/// Read a secondary shape element from the Windows clipboard, if present.
pub fn read_element_from_clipboard() -> Option<(ShapeElement, Vec<ExternalLocalModule>)> {
    let payload = imp::read_element_payload()?;
    decode_element_clipboard_payload(&payload)
}

/// Quick check whether the Windows clipboard currently holds `StollKalipEditoru_Element_v1`.
pub fn clipboard_has_element() -> bool {
    imp::has_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{
        CurveData, CurveStep, FadeOutProps, KanteChildSlot, LineFunction, ModuleAssignment,
        PointEntry,
    };

    #[test]
    fn lines_clipboard_payload_roundtrip_preserves_fade_out_curve_points_and_ext_modules() {
        let ext = vec![ExternalLocalModule {
            guid: "{11111111-2222-3333-4444-555555555555}".to_string(),
            name: "Kenar_Test_Mod".to_string(),
        }];
        let mut line = LineSegment {
            index: 1,
            tag_id: 7,
            rows: 20,
            stitches: 10,
            function: LineFunction::Narrowing,
            fade_out: Some(FadeOutProps {
                for_all_structures: 0,
                modules: vec![ModuleAssignment {
                    module_art_id: 0,
                    id: "{11111111-2222-3333-4444-555555555555}".to_string(),
                    width: 4,
                    ..Default::default()
                }],
                ..Default::default()
            }),
            curve: Some(CurveData {
                function: 1,
                steps: vec![CurveStep {
                    index: 1,
                    tag_id: 1,
                    group_factor: 1,
                    step_width: 2,
                    step_height: 4,
                    factor: 5,
                    fade_out_width: 4,
                    ..Default::default()
                }],
                ..Default::default()
            }),
            points: vec![PointEntry {
                index: 0,
                punkt_tag_id: 10,
                punkt_art_tag_id: 0,
                ..Default::default()
            }],
            ..Default::default()
        };
        line.child_order = vec![
            KanteChildSlot::Curve,
            KanteChildSlot::FadeOut,
            KanteChildSlot::Point(0),
        ];

        let encoded = encode_lines_clipboard_payload(LineSide::Right, &[line], &ext);
        let (side, decoded_lines, decoded_ext) = decode_lines_clipboard_payload(&encoded).unwrap();
        assert_eq!(side, LineSide::Right);
        assert_eq!(decoded_lines.len(), 1);
        let dl = &decoded_lines[0];
        assert_eq!(dl.rows, 20);
        assert_eq!(dl.stitches, 10);
        assert_eq!(dl.function, LineFunction::Narrowing);
        assert_eq!(
            dl.fade_out
                .as_ref()
                .and_then(|f| f.modules.first())
                .map(|m| (m.id.as_str(), m.width)),
            Some(("{11111111-2222-3333-4444-555555555555}", 4))
        );
        assert_eq!(dl.curve.as_ref().unwrap().steps.len(), 1);
        assert_eq!(dl.points.len(), 1);
        assert_eq!(decoded_ext.len(), 1);
        assert_eq!(decoded_ext[0].name, "Kenar_Test_Mod");
    }

    #[test]
    fn element_clipboard_payload_roundtrip_and_rejects_basic_shape() {
        let basic = ShapeElement {
            index: 1,
            art_tag_id: ElementType::BasicShape.to_id(),
            ..Default::default()
        };
        assert!(encode_element_clipboard_payload(&basic, &[]).is_none());

        let neck = ShapeElement {
            index: 2,
            art_tag_id: ElementType::Neckline.to_id(),
            name: "V_Yaka".to_string(),
            mirrored: true,
            offset_x_stitches: 0.0,
            offset_y_rows: 120.0,
            left_lines: vec![LineSegment {
                index: 1,
                tag_id: 21,
                rows: 40,
                stitches: 16,
                function: LineFunction::Narrowing,
                ..Default::default()
            }],
            has_left_lines_section: true,
            ..Default::default()
        };
        let encoded = encode_element_clipboard_payload(&neck, &[]).unwrap();
        let (decoded, _) = decode_element_clipboard_payload(&encoded).unwrap();
        assert_eq!(decoded.element_type(), ElementType::Neckline);
        assert_eq!(decoded.name, "V_Yaka");
        assert_eq!(decoded.left_lines.len(), 1);
        assert_eq!(decoded.left_lines[0].rows, 40);
        assert_eq!(decoded.left_lines[0].stitches, 16);
    }
}
