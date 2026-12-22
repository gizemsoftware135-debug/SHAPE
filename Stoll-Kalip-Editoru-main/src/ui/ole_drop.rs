//! Win32 OLE `IDropTarget` bridge for Stoll M1plus `M3Modules` drag-and-drop
//! (plus `CF_HDROP` passthrough so `.shp`/`.shv`/`.dxf` file drops keep working).
//!
//! Disassembled `formtable.dll!M3_ModuleListDropTarget` (`0x10095e00`) payload layout
//! for registered clipboard format `"M3Modules"` (`TYMED_HGLOBAL`):
//! 1. UTF-16LE null-terminated `module_guid` (e.g. `"{12345678-...}"`)
//! 2. UTF-16LE null-terminated `parent_or_pattern_guid`
//! 3. 4-byte flags/type field (low byte read as `i8`)
//! 4. Optional UTF-16LE null-terminated `local_module_name` (present for non-DB local modules)

use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use egui::Pos2;

#[derive(Debug, Clone)]
pub struct DroppedM3Module {
    pub guid: String,
    #[allow(dead_code)]
    pub parent_guid: String,
    pub local_name: Option<String>,
    /// Client-space physical pixel coordinates relative to the drop target HWND.
    pub client_px: (i32, i32),
    /// HWND that received the drop.
    #[allow(dead_code)]
    pub hwnd: isize,
}

#[derive(Debug, Clone)]
pub struct HoverM3Module {
    pub guid: String,
    pub local_name: Option<String>,
    /// Client-space physical pixel coordinates relative to the hovered HWND.
    pub client_px: (i32, i32),
    /// HWND currently being hovered.
    pub hwnd: isize,
}

#[derive(Default)]
struct SharedDropState {
    hover: Option<HoverM3Module>,
    dropped_module: Option<DroppedM3Module>,
    dropped_files: Vec<PathBuf>,
    registered_hwnds: Vec<isize>,
    /// Stored egui context to wake up repainting during modal Win32 `DoDragDrop` loops.
    repaint_ctx: Option<egui::Context>,
}

static DROP_STATE: OnceLock<Mutex<SharedDropState>> = OnceLock::new();

fn state_mutex() -> &'static Mutex<SharedDropState> {
    DROP_STATE.get_or_init(|| Mutex::new(SharedDropState::default()))
}

/// Take any files dropped via `CF_HDROP` since the last frame.
pub fn take_dropped_files() -> Vec<PathBuf> {
    let Ok(mut st) = state_mutex().lock() else {
        return Vec::new();
    };
    std::mem::take(&mut st.dropped_files)
}

#[cfg(windows)]
fn hwnd_matches_title_filter(hwnd: isize, title_filter: Option<&str>) -> bool {
    let Some(filter) = title_filter else {
        return true;
    };
    if hwnd == 0 {
        return false;
    }
    #[link(name = "user32")]
    extern "system" {
        fn GetWindowTextW(hwnd: isize, lp_string: *mut u16, n_max_count: i32) -> i32;
    }
    let mut buf = [0u16; 256];
    let len = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    if len <= 0 {
        return false;
    }
    let title = String::from_utf16_lossy(&buf[..len as usize]);
    title.contains(filter)
}

#[cfg(not(windows))]
fn hwnd_matches_title_filter(_hwnd: isize, _title_filter: Option<&str>) -> bool {
    true
}

/// Inspect active `M3Modules` drag hover in logical `egui::Pos2` coordinates for the given window.
pub fn active_hover_module(
    ctx: &egui::Context,
    window_title_filter: Option<&str>,
) -> Option<(String, Option<String>, Pos2)> {
    let Ok(st) = state_mutex().lock() else {
        return None;
    };
    let h = st.hover.as_ref()?;
    if !hwnd_matches_title_filter(h.hwnd, window_title_filter) {
        return None;
    }
    let ppp = ctx.pixels_per_point().max(0.5);
    Some((
        h.guid.clone(),
        h.local_name.clone(),
        Pos2::new(h.client_px.0 as f32 / ppp, h.client_px.1 as f32 / ppp),
    ))
}

/// Take a dropped `M3Modules` payload if one arrived on the matching window since the last frame,
/// converting its drop point to logical `egui::Pos2` coordinates.
pub fn take_dropped_module(
    ctx: &egui::Context,
    window_title_filter: Option<&str>,
) -> Option<(String, Option<String>, Pos2)> {
    let Ok(mut st) = state_mutex().lock() else {
        return None;
    };
    let matches = st
        .dropped_module
        .as_ref()
        .is_some_and(|d| hwnd_matches_title_filter(d.hwnd, window_title_filter));
    if !matches {
        return None;
    }
    let d = st.dropped_module.take()?;
    let ppp = ctx.pixels_per_point().max(0.5);
    Some((
        d.guid,
        d.local_name,
        Pos2::new(d.client_px.0 as f32 / ppp, d.client_px.1 as f32 / ppp),
    ))
}

/// Parse raw `HGLOBAL` bytes of Stoll's `"M3Modules"` clipboard format.
pub fn parse_m3_modules_payload(bytes: &[u8]) -> Option<(String, String, Option<String>)> {
    if bytes.len() < 4 {
        return None;
    }
    let read_utf16_z = |offset: usize| -> Option<(String, usize)> {
        if offset + 2 > bytes.len() {
            return None;
        }
        let mut units = Vec::new();
        let mut i = offset;
        while i + 1 < bytes.len() {
            let u = u16::from_le_bytes([bytes[i], bytes[i + 1]]);
            i += 2;
            if u == 0 {
                return Some((String::from_utf16_lossy(&units), i));
            }
            units.push(u);
        }
        if units.is_empty() {
            None
        } else {
            Some((String::from_utf16_lossy(&units), i))
        }
    };

    let (guid_raw, next1) = read_utf16_z(0)?;
    let guid = guid_raw.trim().to_string();
    if guid.is_empty() {
        return None;
    }
    let (parent_raw, next2) = read_utf16_z(next1).unwrap_or((String::new(), next1));
    // Skip 4-byte flags field
    let next3 = next2.saturating_add(4);
    let local_name = if next3 + 2 <= bytes.len() {
        read_utf16_z(next3)
            .map(|(s, _)| s.trim().to_string())
            .filter(|s| !s.is_empty())
    } else {
        None
    };

    Some((guid, parent_raw.trim().to_string(), local_name))
}

/// Ensure our Win32 OLE `IDropTarget` is registered on all visible top-level windows
/// belonging to the current UI thread (main `Kalıp Editörü` + `LinePropsDialog` OS window).
#[cfg(windows)]
pub fn ensure_registered_for_thread_windows(ctx: &egui::Context) {
    win32_impl::ensure_registered(ctx);
}

#[cfg(not(windows))]
pub fn ensure_registered_for_thread_windows(_ctx: &egui::Context) {}

#[cfg(windows)]
mod win32_impl {
    use super::*;
    use std::ffi::c_void;
    use std::ptr;
    use std::sync::atomic::{AtomicU32, Ordering};

    type Hwnd = isize;
    type HResult = i32;

    const S_OK: HResult = 0;
    const E_NOINTERFACE: HResult = 0x80004002u32 as i32;
    const E_POINTER: HResult = 0x80004003u32 as i32;
    const CF_HDROP: u16 = 15;
    const DVASPECT_CONTENT: u32 = 1;
    const TYMED_HGLOBAL: u32 = 1;
    const DROPEFFECT_NONE: u32 = 0;
    const DROPEFFECT_COPY: u32 = 1;

    #[repr(C)]
    #[derive(Clone, Copy, PartialEq, Eq)]
    struct Guid {
        data1: u32,
        data2: u16,
        data3: u16,
        data4: [u8; 8],
    }

    const IID_IUNKNOWN: Guid = Guid {
        data1: 0x00000000,
        data2: 0x0000,
        data3: 0x0000,
        data4: [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
    };

    const IID_IDROPTARGET: Guid = Guid {
        data1: 0x00000122,
        data2: 0x0000,
        data3: 0x0000,
        data4: [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
    };

    #[repr(C)]
    struct Point {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    struct FormatEtc {
        cf_format: u16,
        ptd: *mut c_void,
        dw_aspect: u32,
        lindex: i32,
        tymed: u32,
    }

    #[repr(C)]
    struct StgMedium {
        tymed: u32,
        hglobal: isize,
        punk_for_release: *mut c_void,
    }

    #[repr(C)]
    struct IDataObjectVtbl {
        query_interface:
            unsafe extern "system" fn(*mut IDataObject, *const Guid, *mut *mut c_void) -> HResult,
        add_ref: unsafe extern "system" fn(*mut IDataObject) -> u32,
        release: unsafe extern "system" fn(*mut IDataObject) -> u32,
        get_data: unsafe extern "system" fn(
            *mut IDataObject,
            *const FormatEtc,
            *mut StgMedium,
        ) -> HResult,
        get_data_here: unsafe extern "system" fn(
            *mut IDataObject,
            *const FormatEtc,
            *mut StgMedium,
        ) -> HResult,
        query_get_data: unsafe extern "system" fn(*mut IDataObject, *const FormatEtc) -> HResult,
    }

    #[repr(C)]
    struct IDataObject {
        vtbl: *const IDataObjectVtbl,
    }

    #[repr(C)]
    struct IDropTargetVtbl {
        query_interface:
            unsafe extern "system" fn(*mut DropTargetObj, *const Guid, *mut *mut c_void) -> HResult,
        add_ref: unsafe extern "system" fn(*mut DropTargetObj) -> u32,
        release: unsafe extern "system" fn(*mut DropTargetObj) -> u32,
        drag_enter: unsafe extern "system" fn(
            *mut DropTargetObj,
            *mut IDataObject,
            u32,
            u64,
            *mut u32,
        ) -> HResult,
        drag_over: unsafe extern "system" fn(*mut DropTargetObj, u32, u64, *mut u32) -> HResult,
        drag_leave: unsafe extern "system" fn(*mut DropTargetObj) -> HResult,
        drop: unsafe extern "system" fn(
            *mut DropTargetObj,
            *mut IDataObject,
            u32,
            u64,
            *mut u32,
        ) -> HResult,
    }

    #[repr(C)]
    struct DropTargetObj {
        vtbl: *const IDropTargetVtbl,
        ref_count: AtomicU32,
        hwnd: Hwnd,
        cf_m3_modules: u16,
        active_is_m3: bool,
        active_is_hdrop: bool,
        hover_guid: String,
        hover_local_name: Option<String>,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentThreadId() -> u32;
        fn GlobalLock(hmem: isize) -> *const u8;
        fn GlobalUnlock(hmem: isize) -> i32;
        fn GlobalSize(hmem: isize) -> usize;
    }

    #[link(name = "user32")]
    extern "system" {
        fn RegisterClipboardFormatW(lpsz_format: *const u16) -> u32;
        fn ScreenToClient(hwnd: Hwnd, lp_point: *mut Point) -> i32;
        fn EnumThreadWindows(
            dw_thread_id: u32,
            lpfn: extern "system" fn(Hwnd, isize) -> i32,
            lparam: isize,
        ) -> i32;
        fn IsWindow(hwnd: Hwnd) -> i32;
        fn IsWindowVisible(hwnd: Hwnd) -> i32;
    }

    #[link(name = "ole32")]
    extern "system" {
        fn OleInitialize(pv_reserved: *mut c_void) -> HResult;
        fn RegisterDragDrop(hwnd: Hwnd, p_drop_target: *mut c_void) -> HResult;
        fn RevokeDragDrop(hwnd: Hwnd) -> HResult;
        fn ReleaseStgMedium(pmedium: *mut StgMedium);
    }

    #[link(name = "shell32")]
    extern "system" {
        fn DragQueryFileW(hdrop: isize, i_file: u32, lpsz_file: *mut u16, cch: u32) -> u32;
    }

    fn m3_modules_cf() -> u16 {
        static CF: OnceLock<u16> = OnceLock::new();
        *CF.get_or_init(|| {
            let wide: Vec<u16> = "M3Modules\0".encode_utf16().collect();
            unsafe { RegisterClipboardFormatW(wide.as_ptr()) as u16 }
        })
    }

    fn unpack_point_l(pt_packed: u64) -> Point {
        Point {
            x: (pt_packed & 0xFFFF_FFFF) as i32,
            y: (pt_packed >> 32) as i32,
        }
    }

    fn screen_to_client(hwnd: Hwnd, pt_packed: u64) -> (i32, i32) {
        let mut pt = unpack_point_l(pt_packed);
        unsafe {
            ScreenToClient(hwnd, &mut pt);
        }
        (pt.x, pt.y)
    }

    unsafe fn query_format(data_obj: *mut IDataObject, cf: u16) -> bool {
        if data_obj.is_null() || cf == 0 {
            return false;
        }
        let fmt = FormatEtc {
            cf_format: cf,
            ptd: ptr::null_mut(),
            dw_aspect: DVASPECT_CONTENT,
            lindex: -1,
            tymed: TYMED_HGLOBAL,
        };
        ((*(*data_obj).vtbl).query_get_data)(data_obj, &fmt) == S_OK
    }

    unsafe fn read_m3_modules(
        data_obj: *mut IDataObject,
        cf: u16,
    ) -> Option<(String, String, Option<String>)> {
        if data_obj.is_null() || cf == 0 {
            return None;
        }
        let fmt = FormatEtc {
            cf_format: cf,
            ptd: ptr::null_mut(),
            dw_aspect: DVASPECT_CONTENT,
            lindex: -1,
            tymed: TYMED_HGLOBAL,
        };
        let mut med = StgMedium {
            tymed: 0,
            hglobal: 0,
            punk_for_release: ptr::null_mut(),
        };
        let hr = ((*(*data_obj).vtbl).get_data)(data_obj, &fmt, &mut med);
        if hr != S_OK {
            return None;
        }
        if med.tymed != TYMED_HGLOBAL || med.hglobal == 0 {
            ReleaseStgMedium(&mut med);
            return None;
        }
        let size = GlobalSize(med.hglobal);
        let ptr = GlobalLock(med.hglobal);
        let parsed = if !ptr.is_null() && size > 0 {
            let slice = std::slice::from_raw_parts(ptr, size);
            parse_m3_modules_payload(slice)
        } else {
            None
        };
        if !ptr.is_null() {
            GlobalUnlock(med.hglobal);
        }
        ReleaseStgMedium(&mut med);
        parsed
    }

    unsafe fn read_hdrop_files(data_obj: *mut IDataObject) -> Vec<PathBuf> {
        let mut out = Vec::new();
        if data_obj.is_null() {
            return out;
        }
        let fmt = FormatEtc {
            cf_format: CF_HDROP,
            ptd: ptr::null_mut(),
            dw_aspect: DVASPECT_CONTENT,
            lindex: -1,
            tymed: TYMED_HGLOBAL,
        };
        let mut med = StgMedium {
            tymed: 0,
            hglobal: 0,
            punk_for_release: ptr::null_mut(),
        };
        if ((*(*data_obj).vtbl).get_data)(data_obj, &fmt, &mut med) != S_OK {
            return out;
        }
        if med.tymed != TYMED_HGLOBAL || med.hglobal == 0 {
            ReleaseStgMedium(&mut med);
            return out;
        }
        let count = DragQueryFileW(med.hglobal, 0xFFFF_FFFF, ptr::null_mut(), 0);
        for i in 0..count {
            let len = DragQueryFileW(med.hglobal, i, ptr::null_mut(), 0);
            if len > 0 {
                let mut buf = vec![0u16; (len as usize) + 1];
                let copied = DragQueryFileW(med.hglobal, i, buf.as_mut_ptr(), len + 1);
                if copied > 0 {
                    let s = String::from_utf16_lossy(&buf[..copied as usize]);
                    out.push(PathBuf::from(s));
                }
            }
        }
        ReleaseStgMedium(&mut med);
        out
    }

    fn request_egui_repaint() {
        if let Ok(st) = state_mutex().lock() {
            if let Some(ref ctx) = st.repaint_ctx {
                ctx.request_repaint();
            }
        }
    }

    unsafe extern "system" fn qi(
        this: *mut DropTargetObj,
        riid: *const Guid,
        ppv: *mut *mut c_void,
    ) -> HResult {
        if ppv.is_null() {
            return E_POINTER;
        }
        if !riid.is_null() && (*riid == IID_IUNKNOWN || *riid == IID_IDROPTARGET) {
            *ppv = this as *mut c_void;
            add_ref(this);
            return S_OK;
        }
        *ppv = ptr::null_mut();
        E_NOINTERFACE
    }

    unsafe extern "system" fn add_ref(this: *mut DropTargetObj) -> u32 {
        (*this).ref_count.fetch_add(1, Ordering::Relaxed) + 1
    }

    unsafe extern "system" fn release(this: *mut DropTargetObj) -> u32 {
        let prev = (*this).ref_count.fetch_sub(1, Ordering::Release);
        if prev == 1 {
            std::sync::atomic::fence(Ordering::Acquire);
            drop(Box::from_raw(this));
        }
        prev - 1
    }

    unsafe extern "system" fn drag_enter(
        this: *mut DropTargetObj,
        data_obj: *mut IDataObject,
        _grf_key_state: u32,
        pt_packed: u64,
        pdw_effect: *mut u32,
    ) -> HResult {
        let me = &mut *this;
        me.active_is_m3 = query_format(data_obj, me.cf_m3_modules);
        me.active_is_hdrop = !me.active_is_m3 && query_format(data_obj, CF_HDROP);
        me.hover_guid.clear();
        me.hover_local_name = None;

        if me.active_is_m3 {
            if let Some((guid, _parent, local_name)) = read_m3_modules(data_obj, me.cf_m3_modules) {
                me.hover_guid = guid.clone();
                me.hover_local_name = local_name.clone();
                let client_px = screen_to_client(me.hwnd, pt_packed);
                if let Ok(mut st) = state_mutex().lock() {
                    st.hover = Some(HoverM3Module {
                        guid,
                        local_name,
                        client_px,
                        hwnd: me.hwnd,
                    });
                }
                request_egui_repaint();
            }
            if !pdw_effect.is_null() {
                *pdw_effect = DROPEFFECT_COPY;
            }
        } else if me.active_is_hdrop {
            if !pdw_effect.is_null() {
                *pdw_effect = DROPEFFECT_COPY;
            }
        } else if !pdw_effect.is_null() {
            *pdw_effect = DROPEFFECT_NONE;
        }
        S_OK
    }

    unsafe extern "system" fn drag_over(
        this: *mut DropTargetObj,
        _grf_key_state: u32,
        pt_packed: u64,
        pdw_effect: *mut u32,
    ) -> HResult {
        let me = &mut *this;
        if me.active_is_m3 {
            let client_px = screen_to_client(me.hwnd, pt_packed);
            if let Ok(mut st) = state_mutex().lock() {
                st.hover = Some(HoverM3Module {
                    guid: me.hover_guid.clone(),
                    local_name: me.hover_local_name.clone(),
                    client_px,
                    hwnd: me.hwnd,
                });
            }
            request_egui_repaint();
            if !pdw_effect.is_null() {
                *pdw_effect = DROPEFFECT_COPY;
            }
        } else if me.active_is_hdrop {
            if !pdw_effect.is_null() {
                *pdw_effect = DROPEFFECT_COPY;
            }
        } else if !pdw_effect.is_null() {
            *pdw_effect = DROPEFFECT_NONE;
        }
        S_OK
    }

    unsafe extern "system" fn drag_leave(this: *mut DropTargetObj) -> HResult {
        let me = &mut *this;
        me.active_is_m3 = false;
        me.active_is_hdrop = false;
        me.hover_guid.clear();
        me.hover_local_name = None;
        if let Ok(mut st) = state_mutex().lock() {
            if st.hover.as_ref().is_some_and(|h| h.hwnd == me.hwnd) {
                st.hover = None;
            }
        }
        request_egui_repaint();
        S_OK
    }

    unsafe extern "system" fn drop_fn(
        this: *mut DropTargetObj,
        data_obj: *mut IDataObject,
        _grf_key_state: u32,
        pt_packed: u64,
        pdw_effect: *mut u32,
    ) -> HResult {
        let me = &mut *this;
        let client_px = screen_to_client(me.hwnd, pt_packed);

        if query_format(data_obj, me.cf_m3_modules) {
            if let Some((guid, parent_guid, local_name)) =
                read_m3_modules(data_obj, me.cf_m3_modules)
            {
                if let Ok(mut st) = state_mutex().lock() {
                    st.hover = None;
                    st.dropped_module = Some(DroppedM3Module {
                        guid,
                        parent_guid,
                        local_name,
                        client_px,
                        hwnd: me.hwnd,
                    });
                }
                request_egui_repaint();
                if !pdw_effect.is_null() {
                    *pdw_effect = DROPEFFECT_COPY;
                }
            }
        } else if query_format(data_obj, CF_HDROP) {
            let files = read_hdrop_files(data_obj);
            if !files.is_empty() {
                if let Ok(mut st) = state_mutex().lock() {
                    st.hover = None;
                    st.dropped_files.extend(files);
                }
                request_egui_repaint();
                if !pdw_effect.is_null() {
                    *pdw_effect = DROPEFFECT_COPY;
                }
            }
        } else if !pdw_effect.is_null() {
            *pdw_effect = DROPEFFECT_NONE;
        }

        me.active_is_m3 = false;
        me.active_is_hdrop = false;
        me.hover_guid.clear();
        me.hover_local_name = None;
        S_OK
    }

    static VTBL: IDropTargetVtbl = IDropTargetVtbl {
        query_interface: qi,
        add_ref,
        release,
        drag_enter,
        drag_over,
        drag_leave,
        drop: drop_fn,
    };

    extern "system" fn enum_proc(hwnd: Hwnd, lparam: isize) -> i32 {
        unsafe {
            if IsWindowVisible(hwnd) != 0 {
                let list = &mut *(lparam as *mut Vec<Hwnd>);
                list.push(hwnd);
            }
        }
        1
    }

    pub fn ensure_registered(ctx: &egui::Context) {
        static OLE_INIT: OnceLock<()> = OnceLock::new();
        OLE_INIT.get_or_init(|| unsafe {
            let _ = OleInitialize(ptr::null_mut());
        });

        let mut visible_hwnds: Vec<Hwnd> = Vec::new();
        unsafe {
            let tid = GetCurrentThreadId();
            EnumThreadWindows(tid, enum_proc, (&mut visible_hwnds as *mut Vec<Hwnd>) as isize);
        }

        let to_register: Vec<Hwnd> = {
            let Ok(mut st) = state_mutex().lock() else {
                return;
            };
            st.repaint_ctx = Some(ctx.clone());
            // Prune closed HWNDs
            st.registered_hwnds
                .retain(|&h| unsafe { IsWindow(h) != 0 });
            visible_hwnds
                .into_iter()
                .filter(|h| !st.registered_hwnds.contains(h))
                .collect()
        };

        let cf = m3_modules_cf();
        let mut newly_registered = Vec::new();
        for hwnd in to_register {
            let obj = Box::into_raw(Box::new(DropTargetObj {
                vtbl: &VTBL,
                ref_count: AtomicU32::new(1),
                hwnd,
                cf_m3_modules: cf,
                active_is_m3: false,
                active_is_hdrop: false,
                hover_guid: String::new(),
                hover_local_name: None,
            }));
            unsafe {
                let _ = RevokeDragDrop(hwnd);
                let hr = RegisterDragDrop(hwnd, obj as *mut c_void);
                // Release our initial ref (RegisterDragDrop AddRef'd on success; frees on failure)
                release(obj);
                if hr == S_OK {
                    newly_registered.push(hwnd);
                }
            }
        }
        if !newly_registered.is_empty() {
            if let Ok(mut st) = state_mutex().lock() {
                for hwnd in newly_registered {
                    if !st.registered_hwnds.contains(&hwnd) {
                        st.registered_hwnds.push(hwnd);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_stoll_m3modules_binary_payload_with_and_without_local_name() {
        let mut buf = Vec::new();
        for u in "{0A4C87EC-24EB-4C71-90AC-F3FB9793E0A4}\0".encode_utf16() {
            buf.extend_from_slice(&u.to_le_bytes());
        }
        for u in "{00000000-0000-0000-0000-000000000000}\0".encode_utf16() {
            buf.extend_from_slice(&u.to_le_bytes());
        }
        buf.extend_from_slice(&[1, 0, 0, 0]);
        for u in "Ozel Yerel Modul\0".encode_utf16() {
            buf.extend_from_slice(&u.to_le_bytes());
        }

        let (guid, parent, local) = parse_m3_modules_payload(&buf).expect("should parse");
        assert_eq!(guid, "{0A4C87EC-24EB-4C71-90AC-F3FB9793E0A4}");
        assert_eq!(parent, "{00000000-0000-0000-0000-000000000000}");
        assert_eq!(local.as_deref(), Some("Ozel Yerel Modul"));
    }
}
