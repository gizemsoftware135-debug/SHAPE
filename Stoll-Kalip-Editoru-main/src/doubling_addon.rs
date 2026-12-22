//! Optional "Doubling Eklentisi" (`Doubling Add-on`) manager for Stoll M1plus 8.0.010.
//!
//! Enables per-line doubling settings (1'li / 2'li / 3'lü / 4'lü jacquard racking, even/odd
//! needle parity alignment, and center-out symmetric distribution) encoded inside the
//! unused `AnzahlMaschen` field (`10..=233`) of `Funktion = 1` doubling lines without
//! adding any extra M1plus modules.
//!
//! Safety guarantees:
//! - Strictly verifies the exact supported M1plus `8.0.010` signature before patching.
//! - Uses zero base relocations, zero writable global variables, and zero stack leaks.
//! - Leaves all existing/normal lines (`AnzahlMaschen` outside `10..=233`) 100% unchanged.
//! - Backs up the untouched original atomically and never overwrites a valid backup.
//! - User-facing messages never expose internal DLL filenames.

use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use crate::i18n::{is_en, tr_en};
use crate::m1_integration::{discover_m1_installations_fast, run_self_elevated, M1Installation};

const TARGET_DLL_NAME: &str = "KAW_Utils.dll";
const BACKUP_DLL_NAME: &str = "KAW_Utils_orj.dll";
const IMAGE_BASE: u32 = 0x1000_0000;
/// `.text` VA `0x1000_1000` maps to file offset `0x0400` in M1plus `8.0.010`.
const TEXT_VA_TO_OFF: u32 = 0x1000_0c00;

const CAVE_RVA: u32 = 0x0012_1000;
const CAVE_VA: u32 = IMAGE_BASE + CAVE_RVA;
const CAVE_RAW_OFF: usize = 0x0011_b200;
const CAVE_TOTAL_LEN: usize = 0x2000; // 8192 bytes in dedicated `.klpd` section, 0 relocs
const MARKER_BYTES: &[u8; 8] = b"KLPD27\0\0";
const MARKER_BYTES_V26: &[u8; 8] = b"KLPD26\0\0";
const MARKER_BYTES_V25: &[u8; 8] = b"KLPD25\0\0";
const MARKER_BYTES_V24: &[u8; 8] = b"KLPD24\0\0";
const MARKER_BYTES_V23: &[u8; 8] = b"KLPD23\0\0";
const MARKER_BYTES_V22: &[u8; 8] = b"KLPD22\0\0";
const MARKER_BYTES_V21: &[u8; 8] = b"KLPD21\0\0";
const MARKER_BYTES_V20: &[u8; 8] = b"KLPD20\0\0";
const MARKER_BYTES_V19: &[u8; 8] = b"KLPD19\0\0";
const MARKER_BYTES_V18: &[u8; 8] = b"KLPD18\0\0";
const MARKER_BYTES_V17: &[u8; 8] = b"KLPD17\0\0";
const MARKER_BYTES_V16: &[u8; 8] = b"KLPD16\0\0";
const MARKER_BYTES_V15: &[u8; 8] = b"KLPD15\0\0";
const MARKER_BYTES_V14: &[u8; 8] = b"KLPD14\0\0";
const MARKER_BYTES_V13: &[u8; 8] = b"KLPD13\0\0";
const MARKER_BYTES_V12: &[u8; 8] = b"KLPD12\0\0";
const MARKER_BYTES_V11: &[u8; 8] = b"KLPD11\0\0";
const MARKER_BYTES_V10: &[u8; 8] = b"KLPD10\0\0";
const MARKER_BYTES_V9: &[u8; 8] = b"KLPD9\0\0\0";
const MARKER_BYTES_V8: &[u8; 8] = b"KLPD8\0\0\0";
const MARKER_BYTES_V7: &[u8; 8] = b"KLPD7\0\0\0";
const MARKER_BYTES_V6: &[u8; 8] = b"KLPD6\0\0\0";
const MARKER_BYTES_V5: &[u8; 8] = b"KLPD5\0\0\0";
const MARKER_BYTES_V4: &[u8; 8] = b"KLPD4\0\0\0";
const MARKER_BYTES_V3: &[u8; 8] = b"KLPD3\0\0\0";
const MARKER_BYTES_V2: &[u8; 8] = b"KLPD2\0\0\0";
const MARKER_BYTES_V1: &[u8; 8] = b"KLPD1\0\0\0";
const KLPD_SECTION_NAME: &[u8; 8] = b".klpd\0\0\0";
const ORIG_NUM_SECTIONS: u16 = 5;
const ORIG_SIZE_OF_IMAGE: u32 = 0x0012_1000;
const NEW_SIZE_OF_IMAGE: u32 = 0x0012_3000;

// Verified IAT slots in KAW_Utils.dll 8.0.010 (accessed via position-independent delta)
const IAT_GET_PROC_ADDRESS: u32 = 0x100c_20a0;
const IAT_GET_MODULE_HANDLE_A: u32 = 0x100c_20a8;
const IAT_GET_SUBOBJ: u32 = 0x100c_2824;
const IAT_GET_SHAPE_IDX: u32 = 0x100c_2854;
const IAT_GET_FORM_ATTR: u32 = 0x100c_28d8;
const IAT_GET_GROUP_ID: u32 = 0x100c_2990; // ?GetGroupID@M3_MDV_Form_Attribute@@QBE_NGAAJ@Z
const IAT_GET_ANZAHL_MASCHEN: u32 = 0x100c_2a0c;
const IAT_FAIRISLE_ADD: u32 = 0x100c_27d8; // ?Add@M3_MDV_KAW_FairIsle@@QAEXJABUFairIsleDataType@1@@Z

// Verified targets inside KAW_Utils.dll 8.0.010
const FN_GET_VAR_COV_WIDTH: u32 = 0x1004_0e20;

const SITE_L_COV: u32 = 0x1003_f168; // 5 bytes
const SIG_L_COV: &[u8] = &[0xe8, 0xb3, 0x1c, 0x00, 0x00];

const SITE_R_COV: u32 = 0x1003_fb3d; // 5 bytes
const SIG_R_COV: &[u8] = &[0xe8, 0xde, 0x12, 0x00, 0x00];

const SITE_L_DIV: u32 = 0x1003_f373; // 8 bytes
const SIG_L_DIV: &[u8] = &[0x84, 0xc9, 0x0f, 0x84, 0x3c, 0x01, 0x00, 0x00];
const L_DIV_SKIP: u32 = 0x1003_f4b7;
const L_DIV_TAKE: u32 = 0x1003_f282;
const L_DIV_CONT: u32 = 0x1003_f37b;

const SITE_R_DIV: u32 = 0x1003_fd36; // 8 bytes
const SIG_R_DIV: &[u8] = &[0x84, 0xc9, 0x0f, 0x84, 0x3b, 0x01, 0x00, 0x00];
const R_DIV_SKIP: u32 = 0x1003_fe79;
const R_DIV_TAKE: u32 = 0x1003_fc45;
const R_DIV_CONT: u32 = 0x1003_fd3e;

const SITE_L_MARGIN: u32 = 0x1003_f588; // signature verification only (not hooked in KLPD6)
const SIG_L_MARGIN: &[u8] = &[
    0x33, 0xc9, 0xc7, 0x85, 0x48, 0x9f, 0xff, 0xff, 0x00, 0x00, 0x00, 0x00,
];

const SITE_R_MARGIN: u32 = 0x1003_ff50; // signature verification only (not hooked in KLPD6)
const SIG_R_MARGIN: &[u8] = &[
    0x33, 0xc9, 0xc7, 0x85, 0x44, 0x9f, 0xff, 0xff, 0x00, 0x00, 0x00, 0x00,
];

const SITE_L_PAR: u32 = 0x1003_f7b4; // 15 bytes
const SIG_L_PAR: &[u8] = &[
    0x80, 0xbd, 0x18, 0x9f, 0xff, 0xff, 0x00, 0x89, 0x95, 0xa0, 0x9f, 0xff, 0xff, 0x74, 0x37,
];
const L_PAR_ORIG_JE: u32 = 0x1003_f7fa;
const L_PAR_CONT: u32 = 0x1003_f7c3;
const L_PAR_DONE: u32 = 0x1003_f838;

const SITE_R_PAR: u32 = 0x1004_0177; // 14 bytes
const SIG_R_PAR: &[u8] = &[
    0x89, 0x95, 0xa0, 0x9f, 0xff, 0xff, 0x89, 0x8d, 0x9c, 0x9f, 0xff, 0xff, 0x74, 0x37,
];
const R_PAR_ORIG_JE: u32 = 0x1004_01bc;
const R_PAR_CONT: u32 = 0x1004_0185;
const R_PAR_DONE: u32 = 0x1004_01fa;

// M3_KAW_FairIsleMdvAnalyzer+4 half-width vs full-width decisions (single-sided doubling)
const TBL_FULL_WIDTH_SEGS: u32 = 0x100c_90e0;

const SITE_MDV_L_WIDTH: u32 = 0x1003_79d5; // 9 bytes: cmp [edx+100c90e0],0; je 100379f1
const SIG_MDV_L_WIDTH: &[u8] = &[0x80, 0xba, 0xe0, 0x90, 0x0c, 0x10, 0x00, 0x74, 0x13];
const MDV_L_WIDTH_CONT: u32 = 0x1003_79de;
const MDV_L_WIDTH_FULL: u32 = 0x1003_79ec;
const MDV_L_WIDTH_HALF: u32 = 0x1003_79f1;
const MDV_L_WIDTH_DONE: u32 = 0x1003_7a06;

const SITE_MDV_R_WIDTH: u32 = 0x1003_7e6f; // 9 bytes: cmp [ebx+100c90e0],0; je 10037e8d
const SIG_MDV_R_WIDTH: &[u8] = &[0x80, 0xbb, 0xe0, 0x90, 0x0c, 0x10, 0x00, 0x74, 0x15];
const MDV_R_WIDTH_CONT: u32 = 0x1003_7e78;
const MDV_R_WIDTH_FULL: u32 = 0x1003_7e86;
const MDV_R_WIDTH_HALF: u32 = 0x1003_7e8d;
const MDV_R_WIDTH_DONE: u32 = 0x1003_7e9e;

// CalculateFairIsleData Left & Right Add(mdv_row, &data) call sites (6 bytes; 1 base reloc at +2)
const SITE_L_ADD: u32 = 0x1003_f942;
const SIG_L_ADD: &[u8] = &[0xff, 0x15, 0xd8, 0x27, 0x0c, 0x10];
const L_ADD_CONT: u32 = 0x1003_f948;
const SITE_L_ADD2: u32 = 0x1003_f9c8;
const L_ADD2_CONT: u32 = 0x1003_f9ce;
const SITE_R_ADD: u32 = 0x1004_0304;
const SIG_R_ADD: &[u8] = &[0xff, 0x15, 0xd8, 0x27, 0x0c, 0x10];
const R_ADD_CONT: u32 = 0x1004_030a;
const SITE_R_ADD2: u32 = 0x1004_037e;
const R_ADD2_CONT: u32 = 0x1004_0384;
const SEQ_RIGHT_THEN_LEFT_BIT: u32 = 0x8000;
const SEQ_MARKER_BYTE: u8 = 0x01; // bool stored in FairIsleDataType[+0x1e] (serialized by FairIsle::Store/Load v5)

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DoublingAddonStatus {
    Active,
    NotInstalled,
    UnsupportedVersion,
}

impl DoublingAddonStatus {
    pub fn status_label(self) -> &'static str {
        match self {
            Self::Active => tr_en("Aktif", "Active"),
            Self::NotInstalled => tr_en("Etkin Değil", "Not Enabled"),
            Self::UnsupportedVersion => tr_en("Desteklenmeyen Sürüm", "Unsupported Version"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DoublingAddonInstall {
    pub version_label: String,
    pub bin_dir: PathBuf,
    pub target_dll: PathBuf,
    pub backup_dll: PathBuf,
    pub status: DoublingAddonStatus,
    pub diag_reason: Option<String>,
}

fn va_to_off(va: u32) -> usize {
    (va - TEXT_VA_TO_OFF) as usize
}

fn bytes_match_at(buf: &[u8], va: u32, expected: &[u8]) -> bool {
    let off = va_to_off(va);
    buf.get(off..off + expected.len()) == Some(expected)
}

fn is_supported_original_bytes(buf: &[u8]) -> bool {
    if buf.len() != CAVE_RAW_OFF {
        return false;
    }
    let e_lfanew = u32::from_le_bytes(buf[0x3c..0x40].try_into().unwrap()) as usize;
    if buf.len() < e_lfanew + 0x100 {
        return false;
    }
    let num_sec = u16::from_le_bytes(buf[e_lfanew + 6..e_lfanew + 8].try_into().unwrap());
    let opt_hdr_size =
        u16::from_le_bytes(buf[e_lfanew + 20..e_lfanew + 22].try_into().unwrap()) as usize;
    let size_of_image =
        u32::from_le_bytes(buf[e_lfanew + 24 + 56..e_lfanew + 24 + 60].try_into().unwrap());
    let new_sec_off = e_lfanew + 24 + opt_hdr_size + (num_sec as usize) * 40;
    let sec_hdr_free = buf
        .get(new_sec_off..new_sec_off + 40)
        .is_some_and(|s| s.iter().all(|&b| b == 0));

    num_sec == ORIG_NUM_SECTIONS
        && size_of_image == ORIG_SIZE_OF_IMAGE
        && sec_hdr_free
        && bytes_match_at(buf, SITE_L_COV, SIG_L_COV)
        && bytes_match_at(buf, SITE_R_COV, SIG_R_COV)
        && bytes_match_at(buf, SITE_L_DIV, SIG_L_DIV)
        && bytes_match_at(buf, SITE_R_DIV, SIG_R_DIV)
        && bytes_match_at(buf, SITE_L_MARGIN, SIG_L_MARGIN)
        && bytes_match_at(buf, SITE_R_MARGIN, SIG_R_MARGIN)
        && bytes_match_at(buf, SITE_L_PAR, SIG_L_PAR)
        && bytes_match_at(buf, SITE_R_PAR, SIG_R_PAR)
        && bytes_match_at(buf, SITE_MDV_L_WIDTH, SIG_MDV_L_WIDTH)
        && bytes_match_at(buf, SITE_MDV_R_WIDTH, SIG_MDV_R_WIDTH)
        && bytes_match_at(buf, SITE_L_ADD, SIG_L_ADD)
        && bytes_match_at(buf, SITE_L_ADD2, SIG_L_ADD)
        && bytes_match_at(buf, SITE_R_ADD, SIG_R_ADD)
        && bytes_match_at(buf, SITE_R_ADD2, SIG_R_ADD)
}

fn read_marker_at_tail(path: &Path) -> Option<[u8; 8]> {
    let mut f = std::fs::File::open(path).ok()?;
    let meta = f.metadata().ok()?;
    if meta.len() < (CAVE_RAW_OFF + 8) as u64 {
        return None;
    }
    f.seek(SeekFrom::Start(CAVE_RAW_OFF as u64)).ok()?;
    let mut buf = [0u8; 8];
    f.read_exact(&mut buf).ok()?;
    Some(buf)
}

fn file_has_marker(path: &Path) -> bool {
    read_marker_at_tail(path).as_ref() == Some(MARKER_BYTES)
}

fn file_has_any_klpd_marker(path: &Path) -> bool {
    matches!(
        read_marker_at_tail(path).as_ref(),
        Some(MARKER_BYTES)
            | Some(MARKER_BYTES_V26)
            | Some(MARKER_BYTES_V25)
            | Some(MARKER_BYTES_V24)
            | Some(MARKER_BYTES_V23)
            | Some(MARKER_BYTES_V22)
            | Some(MARKER_BYTES_V21)
            | Some(MARKER_BYTES_V20)
            | Some(MARKER_BYTES_V19)
            | Some(MARKER_BYTES_V18)
            | Some(MARKER_BYTES_V17)
            | Some(MARKER_BYTES_V16)
            | Some(MARKER_BYTES_V15)
            | Some(MARKER_BYTES_V14)
            | Some(MARKER_BYTES_V13)
            | Some(MARKER_BYTES_V12)
            | Some(MARKER_BYTES_V11)
            | Some(MARKER_BYTES_V10)
            | Some(MARKER_BYTES_V9)
            | Some(MARKER_BYTES_V8)
            | Some(MARKER_BYTES_V7)
            | Some(MARKER_BYTES_V6)
            | Some(MARKER_BYTES_V5)
            | Some(MARKER_BYTES_V4)
            | Some(MARKER_BYTES_V3)
            | Some(MARKER_BYTES_V2)
            | Some(MARKER_BYTES_V1)
    )
}

fn is_supported_original_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if meta.len() != CAVE_RAW_OFF as u64 {
        return false;
    }
    std::fs::read(path)
        .map(|b| is_supported_original_bytes(&b))
        .unwrap_or(false)
}

type DiscoveryCache = (Vec<M1Installation>, Vec<DoublingAddonInstall>);

fn addon_io_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

fn cache_gen() -> &'static std::sync::atomic::AtomicU64 {
    static GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    &GEN
}

fn is_permission_io_err(e: &std::io::Error) -> bool {
    e.kind() == std::io::ErrorKind::PermissionDenied || e.raw_os_error() == Some(5)
}

fn addon_err_checked(e: std::io::Error, msg_tr: &str, msg_en: &str) -> (bool, String) {
    (is_permission_io_err(&e), friendly_io_err(e, msg_tr, msg_en))
}

fn discovery_cache() -> &'static Mutex<Option<DiscoveryCache>> {
    static CACHE: OnceLock<Mutex<Option<DiscoveryCache>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(None))
}

fn cached_m1_bin_dir_hint() -> &'static Mutex<Option<PathBuf>> {
    static HINT: OnceLock<Mutex<Option<PathBuf>>> = OnceLock::new();
    HINT.get_or_init(|| Mutex::new(None))
}

pub fn set_cached_m1_bin_dir_hint(dir: Option<PathBuf>) {
    if let Ok(mut guard) = cached_m1_bin_dir_hint().lock() {
        *guard = dir;
    }
}

fn get_cached_m1_bin_dir_hint() -> Option<PathBuf> {
    cached_m1_bin_dir_hint().lock().ok().and_then(|g| g.clone())
}

fn scan_m1_and_addon(
    custom_defaultform: Option<&Path>,
    cached_m1_bin_dir: Option<&Path>,
) -> DiscoveryCache {
    let m1_list = discover_m1_installations_fast(custom_defaultform, cached_m1_bin_dir);
    if let Some(first) = m1_list.first() {
        set_cached_m1_bin_dir_hint(Some(first.bin_dir.clone()));
    }
    let addon_list = m1_list
        .iter()
        .filter_map(|inst| {
            let target_dll = inst.bin_dir.join(TARGET_DLL_NAME);
            if !target_dll.is_file() {
                return None;
            }
            let backup_dll = inst.bin_dir.join(BACKUP_DLL_NAME);
            let status = if file_has_marker(&target_dll)
                && !crate::np_name_addon::np_name_addon_needs_upgrade(&inst.bin_dir)
            {
                DoublingAddonStatus::Active
            } else if backup_dll.is_file() && is_supported_original_file(&backup_dll) {
                DoublingAddonStatus::NotInstalled
            } else if is_supported_original_file(&target_dll) {
                DoublingAddonStatus::NotInstalled
            } else {
                DoublingAddonStatus::UnsupportedVersion
            };
            let diag_reason = if status == DoublingAddonStatus::UnsupportedVersion {
                diagnose_addon_dir(&inst.bin_dir)
            } else {
                None
            };
            Some(DoublingAddonInstall {
                version_label: inst.version_label.clone(),
                bin_dir: inst.bin_dir.clone(),
                target_dll,
                backup_dll,
                status,
                diag_reason,
            })
        })
        .collect();
    (m1_list, addon_list)
}

/// Silently upgrade an older active Doubling Add-on (`KLPD1..KLPD12`) in `bin_dir` to the
/// current version using the existing untouched original backup. Never prompts for UAC, never
/// touches installations where the add-on is not enabled, and skips when M1plus is running.
pub fn upgrade_active_doubling_addon_in_dir(bin_dir: &Path) -> bool {
    if crate::m1_integration::is_m1plus_running()
        || crate::m1_integration::is_old_stoll_editor_running()
    {
        return false;
    }
    let target = bin_dir.join(TARGET_DLL_NAME);
    let backup = bin_dir.join(BACKUP_DLL_NAME);
    if !target.is_file() || !backup.is_file() {
        return false;
    }
    if !file_has_any_klpd_marker(&target) {
        return false;
    }
    if file_has_marker(&target) && !crate::np_name_addon::np_name_addon_needs_upgrade(bin_dir) {
        return false;
    }
    install_doubling_addon_direct(bin_dir).is_ok()
}

/// Warm the M1plus & Doubling Add-on discovery cache in the background on startup
/// so opening Settings or Line Properties is instantaneous. Also silently upgrades any
/// older active Doubling Add-on when M1plus is closed and permissions allow writing.
pub fn warm_m1_and_addon_cache_async(
    custom_defaultform: Option<PathBuf>,
    cached_m1_bin_dir: Option<PathBuf>,
) {
    set_cached_m1_bin_dir_hint(cached_m1_bin_dir.clone());
    std::thread::spawn(move || {
        let start_gen = cache_gen().load(std::sync::atomic::Ordering::SeqCst);
        let mut scanned = scan_m1_and_addon(
            custom_defaultform.as_deref(),
            cached_m1_bin_dir.as_deref(),
        );
        let mut upgraded = false;
        for inst in &scanned.0 {
            if upgrade_active_doubling_addon_in_dir(&inst.bin_dir) {
                upgraded = true;
            }
        }
        if upgraded {
            scanned = scan_m1_and_addon(
                custom_defaultform.as_deref(),
                cached_m1_bin_dir.as_deref(),
            );
        }
        if cache_gen().load(std::sync::atomic::Ordering::SeqCst) == start_gen {
            if let Ok(mut guard) = discovery_cache().lock() {
                if cache_gen().load(std::sync::atomic::Ordering::SeqCst) == start_gen {
                    *guard = Some(scanned);
                }
            }
        }
    });
}

/// Clear the cached M1plus & Doubling Add-on discovery state (call after install/restore/refresh).
pub fn invalidate_m1_and_addon_cache() {
    cache_gen().fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    if let Ok(mut guard) = discovery_cache().lock() {
        *guard = None;
    }
}

/// Clear both discovery cache and saved `bin_dir` hint so next lookup performs a fresh Registry/`C:`–`G:` scan.
pub fn refresh_m1_and_addon_cache(custom_defaultform: Option<&Path>) -> Option<PathBuf> {
    let start_gen = cache_gen().fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
    set_cached_m1_bin_dir_hint(None);
    let scanned = scan_m1_and_addon(custom_defaultform, None);
    let first_bin = scanned.0.first().map(|i| i.bin_dir.clone());
    if cache_gen().load(std::sync::atomic::Ordering::SeqCst) == start_gen {
        if let Ok(mut guard) = discovery_cache().lock() {
            if cache_gen().load(std::sync::atomic::Ordering::SeqCst) == start_gen {
                *guard = Some(scanned);
            }
        }
    }
    first_bin
}

fn get_or_scan_cache(custom_defaultform: Option<&Path>) -> DiscoveryCache {
    if let Ok(guard) = discovery_cache().lock() {
        if let Some(ref c) = *guard {
            return c.clone();
        }
    }
    let start_gen = cache_gen().load(std::sync::atomic::Ordering::SeqCst);
    let hint = get_cached_m1_bin_dir_hint();
    let scanned = scan_m1_and_addon(custom_defaultform, hint.as_deref());
    if cache_gen().load(std::sync::atomic::Ordering::SeqCst) == start_gen {
        if let Ok(mut guard) = discovery_cache().lock() {
            if cache_gen().load(std::sync::atomic::Ordering::SeqCst) == start_gen {
                *guard = Some(scanned.clone());
            }
        }
    }
    scanned
}

pub fn cached_m1_installations(custom_defaultform: Option<&Path>) -> Vec<M1Installation> {
    get_or_scan_cache(custom_defaultform).0
}

pub fn cached_doubling_addon_installs(
    custom_defaultform: Option<&Path>,
) -> Vec<DoublingAddonInstall> {
    get_or_scan_cache(custom_defaultform).1
}

pub fn cached_is_any_doubling_addon_active(custom_defaultform: Option<&Path>) -> bool {
    get_or_scan_cache(custom_defaultform)
        .1
        .into_iter()
        .any(|i| i.status == DoublingAddonStatus::Active)
}

/// Returns `true` if any M1plus installation currently has the Doubling Add-on enabled
/// (either the latest version OR an older version waiting for upgrade).
pub fn cached_has_any_enabled_doubling_addon(custom_defaultform: Option<&Path>) -> bool {
    get_or_scan_cache(custom_defaultform)
        .1
        .into_iter()
        .any(|i| {
            i.status == DoublingAddonStatus::Active
                || (i.backup_dll.is_file() && file_has_any_klpd_marker(&i.target_dll))
        })
}

/// Discover all M1plus installations and report their Doubling Add-on status.
pub fn discover_doubling_addon_installs(
    custom_defaultform: Option<&Path>,
) -> Vec<DoublingAddonInstall> {
    let hint = get_cached_m1_bin_dir_hint();
    scan_m1_and_addon(custom_defaultform, hint.as_deref()).1
}

pub fn is_any_doubling_addon_active(custom_defaultform: Option<&Path>) -> bool {
    discover_doubling_addon_installs(custom_defaultform)
        .into_iter()
        .any(|i| i.status == DoublingAddonStatus::Active)
}

/// Returns a short diagnostic string explaining why `bin_dir` is not active / supported
/// (file name and byte size mismatch). Safe to call for tooltips or troubleshooting labels.
pub fn diagnose_addon_dir(bin_dir: &Path) -> Option<String> {
    let target = bin_dir.join(TARGET_DLL_NAME);
    let backup = bin_dir.join(BACKUP_DLL_NAME);
    if !target.is_file() {
        return Some(format!(
            "{TARGET_DLL_NAME} {}",
            tr_en("bulunamadı", "not found")
        ));
    }
    if file_has_marker(&target) {
        if crate::np_name_addon::np_name_addon_needs_upgrade(bin_dir) {
            return Some(format!(
                "{TARGET_DLL_NAME} {}",
                tr_en(
                    "güncel; yardımcı eklenti dosyaları eksik/eski",
                    "up to date; helper add-on files missing/outdated",
                )
            ));
        }
        return None;
    }
    let check_path = if backup.is_file() { &backup } else { &target };
    let len = std::fs::metadata(check_path).map(|m| m.len()).unwrap_or(0);
    if len != CAVE_RAW_OFF as u64 {
        let fname = check_path.file_name().unwrap_or_default().to_string_lossy();
        return Some(if is_en() {
            format!("{fname} size: {len} B (expected: {CAVE_RAW_OFF} B)")
        } else {
            format!("{fname} boyut: {len} B (beklenen: {CAVE_RAW_OFF} B)")
        });
    }
    if !is_supported_original_file(check_path) {
        let fname = check_path.file_name().unwrap_or_default().to_string_lossy();
        return Some(if is_en() {
            format!("{fname} content signature differs from supported 8.0.010/8.0.022")
        } else {
            format!("{fname} içerik imzası desteklenen 8.0.010/8.0.022 sürümünden farklı")
        });
    }
    Some(tr_en("Etkinleştirilmemiş (hazır)", "Not enabled (ready)").to_string())
}

/// Tiny x86-32 machine code emitter with relative branch/label support.
struct Asm {
    base_va: u32,
    code: Vec<u8>,
}

impl Asm {
    fn new(base_va: u32) -> Self {
        Self {
            base_va,
            code: Vec::with_capacity(CAVE_TOTAL_LEN),
        }
    }

    fn cur_va(&self) -> u32 {
        self.base_va + self.code.len() as u32
    }

    fn emit(&mut self, bytes: &[u8]) {
        self.code.extend_from_slice(bytes);
    }

    fn emit_u32(&mut self, v: u32) {
        self.code.extend_from_slice(&v.to_le_bytes());
    }

    fn emit_i32(&mut self, v: i32) {
        self.code.extend_from_slice(&v.to_le_bytes());
    }

    fn rel_branch_abs(&mut self, op: &[u8], target_va: u32) {
        self.emit(op);
        let next_va = self.cur_va() + 4;
        let rel = (target_va as i64 - next_va as i64) as i32;
        self.emit_i32(rel);
    }

    fn call_abs(&mut self, target_va: u32) {
        self.rel_branch_abs(&[0xe8], target_va);
    }

    fn jmp_abs(&mut self, target_va: u32) {
        self.rel_branch_abs(&[0xe9], target_va);
    }

    fn jmp_placeholder(&mut self, op: &[u8]) -> usize {
        self.emit(op);
        let pos = self.code.len();
        self.emit_i32(0);
        pos
    }

    fn patch_rel(&mut self, pos: usize, target_va: u32) {
        let next_va = self.base_va + pos as u32 + 4;
        let rel = (target_va as i64 - next_va as i64) as i32;
        self.code[pos..pos + 4].copy_from_slice(&rel.to_le_bytes());
    }
}

fn write_jmp_hook(buf: &mut [u8], site_va: u32, site_len: usize, target_va: u32) {
    let off = va_to_off(site_va);
    let rel = (target_va as i64 - (site_va as i64 + 5)) as i32;
    buf[off] = 0xe9;
    buf[off + 1..off + 5].copy_from_slice(&rel.to_le_bytes());
    for b in &mut buf[off + 5..off + site_len] {
        *b = 0x90;
    }
}

fn write_call_hook(buf: &mut [u8], site_va: u32, target_va: u32) {
    let off = va_to_off(site_va);
    let rel = (target_va as i64 - (site_va as i64 + 5)) as i32;
    buf[off] = 0xe8;
    buf[off + 1..off + 5].copy_from_slice(&rel.to_le_bytes());
}

/// Replace any PE base-relocation entries overlapping `[rva_start, rva_start + len)` with
/// `IMAGE_REL_BASED_ABSOLUTE` (`0x0000`) no-op entries so ASLR never corrupts patched `jmp rel32`
/// hooks that replaced an instruction containing an absolute address operand.
fn clear_relocs_in_range(buf: &mut [u8], rva_start: u32, len: usize) -> usize {
    let rva_end = rva_start + len as u32;
    let e_lfanew = u32::from_le_bytes(buf[0x3c..0x40].try_into().unwrap()) as usize;
    let num_sec = u16::from_le_bytes(buf[e_lfanew + 6..e_lfanew + 8].try_into().unwrap()) as usize;
    let opt_hdr_size =
        u16::from_le_bytes(buf[e_lfanew + 20..e_lfanew + 22].try_into().unwrap()) as usize;
    let dd_off = e_lfanew + 24 + 96; // PE32 DataDirectory[0]
    let rel_rva = u32::from_le_bytes(buf[dd_off + 5 * 8..dd_off + 5 * 8 + 4].try_into().unwrap());
    let rel_sz = u32::from_le_bytes(
        buf[dd_off + 5 * 8 + 4..dd_off + 5 * 8 + 8]
            .try_into()
            .unwrap(),
    ) as usize;
    if rel_rva == 0 || rel_sz == 0 {
        return 0;
    }
    let sec_off = e_lfanew + 24 + opt_hdr_size;
    let mut rel_file_off = None;
    for i in 0..num_sec {
        let s = sec_off + i * 40;
        let vsz = u32::from_le_bytes(buf[s + 8..s + 12].try_into().unwrap());
        let va = u32::from_le_bytes(buf[s + 12..s + 16].try_into().unwrap());
        let rsz = u32::from_le_bytes(buf[s + 16..s + 20].try_into().unwrap());
        let rptr = u32::from_le_bytes(buf[s + 20..s + 24].try_into().unwrap());
        if va <= rel_rva && rel_rva < va + vsz.max(rsz) {
            rel_file_off = Some((rptr + (rel_rva - va)) as usize);
            break;
        }
    }
    let Some(base) = rel_file_off else {
        return 0;
    };
    let mut pos = base;
    let limit = (base + rel_sz).min(buf.len());
    let mut cleared = 0usize;
    while pos + 8 <= limit {
        let page = u32::from_le_bytes(buf[pos..pos + 4].try_into().unwrap());
        let bsz = u32::from_le_bytes(buf[pos + 4..pos + 8].try_into().unwrap()) as usize;
        if bsz < 8 || pos + bsz > limit {
            break;
        }
        let mut j = pos + 8;
        while j + 2 <= pos + bsz {
            let ent = u16::from_le_bytes(buf[j..j + 2].try_into().unwrap());
            let typ = ent >> 12;
            let off = (ent & 0x0fff) as u32;
            if typ != 0 {
                let rva = page.wrapping_add(off);
                if rva >= rva_start && rva < rva_end {
                    buf[j..j + 2].copy_from_slice(&0u16.to_le_bytes());
                    cleared += 1;
                }
            }
            j += 2;
        }
        pos += bsz;
    }
    cleared
}

/// Apply the relocation-safe per-line Doubling Add-on patch to clean M1plus `8.0.010` bytes.
pub fn patch_kaw_utils_bytes(orig: &[u8]) -> Result<Vec<u8>, String> {
    if !is_supported_original_bytes(orig) {
        return Err(tr_en(
            "Bu M1plus sürümü Doubling Eklentisi için desteklenmiyor.",
            "This M1plus version is not supported by the Doubling Add-on.",
        )
        .to_string());
    }
    let mut out = orig.to_vec();
    let mut a = Asm::new(CAVE_VA);
    a.emit(MARKER_BYTES);

    // ── fetch_edge_code_mdv(esi = M3_Mdv*, edi = uint16_t edge_index) -> al = code (0 or 10..=233) ──
    // Preserves ebx, ecx, edx, esi, edi, ebp. Zero globals, zero relocations.
    let va_fetch_mdv = a.cur_va();
    a.emit(&[0x53, 0x51, 0x52, 0x56, 0x57]); // push ebx, ecx, edx, esi, edi
    a.emit(&[0x0f, 0xb7, 0xff]); // movzx edi, di (uint16_t edge_index)
    a.emit(&[0x85, 0xff]); // test edi, edi
    let jfm_z1 = a.jmp_placeholder(&[0x0f, 0x84]); // je .ret_zero
    a.emit(&[0x85, 0xf6]); // test esi, esi
    let jfm_z2 = a.jmp_placeholder(&[0x0f, 0x84]); // je .ret_zero

    // PIC delta: ebx = actual_base (so [ebx + (IAT - IMAGE_BASE)] resolves at ANY ASLR base!)
    a.emit(&[0xe8, 0x00, 0x00, 0x00, 0x00]); // call +0
    let va_fm_pic = a.cur_va();
    a.emit(&[0x5b]); // pop ebx
    a.emit(&[0x81, 0xeb]); // sub ebx, (va_fm_pic - IMAGE_BASE)
    a.emit_u32(va_fm_pic - IMAGE_BASE);

    // eax = esi->GetSubobj()
    a.emit(&[0x89, 0xf1]); // mov ecx, esi
    a.emit(&[0xff, 0x93]);
    a.emit_u32(IAT_GET_SUBOBJ - IMAGE_BASE);
    a.emit(&[0x85, 0xc0]); // test eax, eax
    let jfm_z3 = a.jmp_placeholder(&[0x0f, 0x84]);

    // al = eax->GetShapeIdx(0x13)
    a.emit(&[0x6a, 0x13, 0x89, 0xc1]); // push 0x13; mov ecx, eax
    a.emit(&[0xff, 0x93]);
    a.emit_u32(IAT_GET_SHAPE_IDX - IMAGE_BASE);
    a.emit(&[0x3c, 0xff]); // cmp al, 0xff
    let jfm_z4 = a.jmp_placeholder(&[0x0f, 0x84]);

    // eax = esi->GetFormAttribute(shape_idx)
    a.emit(&[0x0f, 0xb6, 0xc0, 0x50, 0x89, 0xf1]); // movzx eax,al; push eax; mov ecx,esi
    a.emit(&[0xff, 0x93]);
    a.emit_u32(IAT_GET_FORM_ATTR - IMAGE_BASE);
    a.emit(&[0x85, 0xc0]); // test eax, eax
    let jfm_z5 = a.jmp_placeholder(&[0x0f, 0x84]);

    // group_id = 0; ok = form_attr->GetGroupID((uint16_t)edge_index, &group_id)
    a.emit(&[0x89, 0xc6]); // mov esi, eax (M3_MDV_Form_Attribute*)
    a.emit(&[0x6a, 0x00, 0x89, 0xe0, 0x50, 0x57, 0x89, 0xf1]); // push 0; mov eax,esp; push eax; push edi; mov ecx,esi
    a.emit(&[0xff, 0x93]); // call [ebx + (IAT_GET_GROUP_ID - IMAGE_BASE)]
    a.emit_u32(IAT_GET_GROUP_ID - IMAGE_BASE);
    a.emit(&[0x5f]); // pop edi (edi = group_id)
    a.emit(&[0x84, 0xc0]); // test al, al
    let jfm_z6 = a.jmp_placeholder(&[0x0f, 0x84]);

    // out = 0; ok = form_attr->GetAnzahlMaschen(group_id, &out)
    a.emit(&[0x6a, 0x00, 0x89, 0xe1, 0x51, 0x57, 0x89, 0xf1]); // push 0; mov ecx,esp; push ecx; push edi; mov ecx,esi
    a.emit(&[0xff, 0x93]);
    a.emit_u32(IAT_GET_ANZAHL_MASCHEN - IMAGE_BASE);
    a.emit(&[0x59]); // pop ecx (cl = out)
    a.emit(&[0x84, 0xc0]); // test al, al
    let jfm_z7 = a.jmp_placeholder(&[0x0f, 0x84]);
    a.emit(&[0x0f, 0xb6, 0xc1]); // movzx eax, cl
    a.emit(&[0x3c, 10]); // cmp al, 10
    let jfm_z8 = a.jmp_placeholder(&[0x0f, 0x82]);
    a.emit(&[0x3c, 233]); // cmp al, 233
    let jfm_z9 = a.jmp_placeholder(&[0x0f, 0x87]);
    let jfm_done = a.jmp_placeholder(&[0xe9]);

    let va_fm_z = a.cur_va();
    for p in [
        jfm_z1, jfm_z2, jfm_z3, jfm_z4, jfm_z5, jfm_z6, jfm_z7, jfm_z8, jfm_z9,
    ] {
        a.patch_rel(p, va_fm_z);
    }
    a.emit(&[0x31, 0xc0]); // xor eax, eax

    let va_fm_done = a.cur_va();
    a.patch_rel(jfm_done, va_fm_done);
    a.emit(&[0x5f, 0x5e, 0x5a, 0x59, 0x5b, 0xc3]); // pop edi,esi,edx,ecx,ebx; ret

    // ── fetch_edge_code(eax = caller_ebp, dl = is_right) -> al = code (0 or 10..=233) ──
    // Preserves ebx, ecx, edx, esi, edi, ebp. Zero globals, zero relocations.
    let va_fetch = a.cur_va();
    a.emit(&[0x56, 0x57]); // push esi, edi
    a.emit(&[0x89, 0xc6]); // mov esi, eax
    a.emit(&[0x8b, 0xbe]); // mov edi, [esi - 0x6084]
    a.emit_i32(-0x6084);
    a.emit(&[0x84, 0xd2]); // test dl, dl
    let jr = a.jmp_placeholder(&[0x0f, 0x85]); // jnz .right
    a.emit(&[0x8b, 0xbc, 0x3e]); // mov edi, [esi + edi - 0x584c]
    a.emit_i32(-0x584c);
    let jhe = a.jmp_placeholder(&[0xe9]); // jmp .have_edge
    let va_right = a.cur_va();
    a.patch_rel(jr, va_right);
    a.emit(&[0x8b, 0xbc, 0x3e]); // mov edi, [esi + edi - 0x384c]
    a.emit_i32(-0x384c);
    let va_have_edge = a.cur_va();
    a.patch_rel(jhe, va_have_edge);
    a.emit(&[0x8b, 0xb6]); // mov esi, [esi - 0x60a4] (M3_Mdv*)
    a.emit_i32(-0x60a4);
    a.call_abs(va_fetch_mdv);
    a.emit(&[0x5f, 0x5e, 0xc3]); // pop edi, esi; ret

    // ── Strings & fetch_edge_margins(eax = caller_ebp, dl = is_right) -> eax = packed OffsetX ──
    // Reads `[Ausblenden] OffsetX` (`margin_left = low u15`, `margin_right = high u15`) via
    // `m3mdv.dll!M3_MDV_Form_Attribute::GetGroupReplaceOffset`. Zero globals, zero relocations.
    // Preserves ebx, ecx, edx, esi, edi, ebp. Returns 0 on any error or unset margin.
    let va_str_m3mdv = a.cur_va();
    a.emit(b"m3mdv.dll\0");
    let va_str_ggro = a.cur_va();
    a.emit(b"?GetGroupReplaceOffset@M3_MDV_Form_Attribute@@QBE_NJAAJ@Z\0");

    let va_fetch_margins_mdv = a.cur_va();
    a.emit(&[0x53, 0x51, 0x52, 0x56, 0x57]); // push ebx, ecx, edx, esi, edi
    a.emit(&[0x0f, 0xb7, 0xff]); // movzx edi, di
    a.emit(&[0x85, 0xff]);
    let jmg_z1 = a.jmp_placeholder(&[0x0f, 0x84]);
    a.emit(&[0x85, 0xf6]);
    let jmg_z2 = a.jmp_placeholder(&[0x0f, 0x84]);
    // PIC delta: ebx = actual_base
    a.emit(&[0xe8, 0x00, 0x00, 0x00, 0x00]);
    let va_mg_pic = a.cur_va();
    a.emit(&[0x5b]);
    a.emit(&[0x81, 0xeb]); a.emit_u32(va_mg_pic - IMAGE_BASE);
    // GetSubobj -> GetShapeIdx(0x13) -> GetFormAttribute -> GetGroupID
    a.emit(&[0x89, 0xf1]);
    a.emit(&[0xff, 0x93]); a.emit_u32(IAT_GET_SUBOBJ - IMAGE_BASE);
    a.emit(&[0x85, 0xc0]);
    let jmg_z3 = a.jmp_placeholder(&[0x0f, 0x84]);
    a.emit(&[0x6a, 0x13, 0x89, 0xc1]);
    a.emit(&[0xff, 0x93]); a.emit_u32(IAT_GET_SHAPE_IDX - IMAGE_BASE);
    a.emit(&[0x3c, 0xff]);
    let jmg_z4 = a.jmp_placeholder(&[0x0f, 0x84]);
    a.emit(&[0x0f, 0xb6, 0xc0, 0x50, 0x89, 0xf1]);
    a.emit(&[0xff, 0x93]); a.emit_u32(IAT_GET_FORM_ATTR - IMAGE_BASE);
    a.emit(&[0x85, 0xc0]);
    let jmg_z5 = a.jmp_placeholder(&[0x0f, 0x84]);
    a.emit(&[0x89, 0xc6]); // esi = form_attr*
    a.emit(&[0x6a, 0x00, 0x89, 0xe0, 0x50, 0x57, 0x89, 0xf1]);
    a.emit(&[0xff, 0x93]); a.emit_u32(IAT_GET_GROUP_ID - IMAGE_BASE);
    a.emit(&[0x5f]); // edi = gid
    a.emit(&[0x84, 0xc0]);
    let jmg_z6 = a.jmp_placeholder(&[0x0f, 0x84]);
    // Resolve GetGroupReplaceOffset from loaded m3mdv.dll
    a.emit(&[0x8d, 0x83]); a.emit_u32(va_str_m3mdv - IMAGE_BASE);
    a.emit(&[0x50]);
    a.emit(&[0xff, 0x93]); a.emit_u32(IAT_GET_MODULE_HANDLE_A - IMAGE_BASE);
    a.emit(&[0x85, 0xc0]);
    let jmg_z7 = a.jmp_placeholder(&[0x0f, 0x84]);
    a.emit(&[0x8d, 0x8b]); a.emit_u32(va_str_ggro - IMAGE_BASE);
    a.emit(&[0x51, 0x50]);
    a.emit(&[0xff, 0x93]); a.emit_u32(IAT_GET_PROC_ADDRESS - IMAGE_BASE);
    a.emit(&[0x85, 0xc0]);
    let jmg_z8 = a.jmp_placeholder(&[0x0f, 0x84]);
    // out = 0; ok = form_attr->GetGroupReplaceOffset(gid, &out)
    a.emit(&[0x6a, 0x00, 0x89, 0xe1, 0x51, 0x57, 0x89, 0xf1]);
    a.emit(&[0xff, 0xd0]); // call eax (__thiscall, cleans 8 bytes)
    a.emit(&[0x59]); // pop ecx (out)
    a.emit(&[0x84, 0xc0]);
    let jmg_z9 = a.jmp_placeholder(&[0x0f, 0x84]);
    a.emit(&[0x89, 0xc8]); // eax = out
    let jmg_done = a.jmp_placeholder(&[0xe9]);
    let va_mg_z = a.cur_va();
    for p in [jmg_z1, jmg_z2, jmg_z3, jmg_z4, jmg_z5, jmg_z6, jmg_z7, jmg_z8, jmg_z9] {
        a.patch_rel(p, va_mg_z);
    }
    a.emit(&[0x31, 0xc0]);
    let va_mg_done = a.cur_va();
    a.patch_rel(jmg_done, va_mg_done);
    a.emit(&[0x5f, 0x5e, 0x5a, 0x59, 0x5b, 0xc3]);

    let va_fetch_margins = a.cur_va();
    a.emit(&[0x56, 0x57]); // push esi, edi
    a.emit(&[0x89, 0xc6]); // mov esi, eax (caller_ebp)
    a.emit(&[0x8b, 0xbe]); a.emit_i32(-0x6084); // mov edi, [esi - 0x6084]
    a.emit(&[0x84, 0xd2]); // test dl, dl
    let jmg_r = a.jmp_placeholder(&[0x0f, 0x85]);
    a.emit(&[0x8b, 0xbc, 0x3e]); a.emit_i32(-0x584c); // Left edge_idx
    let jmg_he = a.jmp_placeholder(&[0xe9]);
    let va_mg_r = a.cur_va();
    a.patch_rel(jmg_r, va_mg_r);
    a.emit(&[0x8b, 0xbc, 0x3e]); a.emit_i32(-0x384c); // Right edge_idx
    let va_mg_he = a.cur_va();
    a.patch_rel(jmg_he, va_mg_he);
    a.emit(&[0x8b, 0xb6]); a.emit_i32(-0x60a4); // mov esi, [esi - 0x60a4] (M3_Mdv*)
    a.call_abs(va_fetch_margins_mdv);
    a.emit(&[0x5f, 0x5e, 0xc3]); // pop edi, esi; ret

    // ── Helper: cov_hook (dl = is_right) ──
    let va_cov_l = a.cur_va();
    a.emit(&[0xb2, 0x00]); // mov dl, 0
    let jc_common = a.jmp_placeholder(&[0xe9]);
    let va_cov_r = a.cur_va();
    a.emit(&[0xb2, 0x01]); // mov dl, 1
    let va_cov_common = a.cur_va();
    a.patch_rel(jc_common, va_cov_common);
    // Forward 5 cdecl args to FN_GET_VAR_COV_WIDTH
    a.emit(&[0x52]); // push edx (save is_right; stack shifts by +4)
    for _ in 0..5 {
        a.emit(&[0xff, 0x74, 0x24, 0x18]); // push [esp + 24]
    }
    a.call_abs(FN_GET_VAR_COV_WIDTH);
    a.emit(&[0x83, 0xc4, 0x14]); // add esp, 20
    a.emit(&[0x5a]); // pop edx (restore is_right)
    a.emit(&[0x89, 0xe8]); // mov eax, ebp
    a.call_abs(va_fetch);
    a.emit(&[0x84, 0xc0]); // test al, al
    let jc_ret0 = a.jmp_placeholder(&[0x0f, 0x84]); // jz .cov_ret
    // decode racking_idx = ((al - 10) / 7) >> 3
    a.emit(&[0x2c, 10, 0x0f, 0xb6, 0xc0, 0xb1, 7, 0xf6, 0xf1, 0xc0, 0xe8, 0x03]);
    a.emit(&[0x84, 0xc0]); // test al, al (0 = Auto1)
    let jc_ret1 = a.jmp_placeholder(&[0x0f, 0x84]); // jz .cov_ret
    a.emit(&[0x0f, 0xb6, 0xc8, 0x41]); // movzx ecx, al; inc ecx (2, 3 or 4)
    // arg2 = [esp+8], arg3 = [esp+12], arg4 = [esp+16], arg5 = [esp+20]
    for &(sp_off, is_cnt) in &[(8u8, true), (12u8, true), (16u8, false), (20u8, false)] {
        a.emit(&[0x8b, 0x44, 0x24, sp_off]); // mov eax, [esp + sp_off]
        a.emit(&[0x85, 0xc0]); // test eax, eax
        let jskip = a.jmp_placeholder(&[0x0f, 0x84]); // jz +next
        if is_cnt {
            a.emit(&[0xc7, 0x00, 0x01, 0x00, 0x00, 0x00]); // mov [eax], 1
        } else {
            a.emit(&[0x89, 0x08]); // mov [eax], ecx
        }
        let next_va = a.cur_va();
        a.patch_rel(jskip, next_va);
    }
    let va_cov_ret = a.cur_va();
    a.patch_rel(jc_ret0, va_cov_ret);
    a.patch_rel(jc_ret1, va_cov_ret);
    a.emit(&[0xc3]); // ret

    // ── div_hook_l & div_hook_r (preserves edx! Supports exact /2 for Jakar2, /3 for Jakar3 and /4 for Jakar4) ──
    let mut emit_div_hook = |is_right: u8, skip_va: u32, take_va: u32, cont_va: u32| -> u32 {
        let entry = a.cur_va();
        a.emit(&[0x84, 0xc9]); // test cl, cl
        let jnz_cont = a.jmp_placeholder(&[0x0f, 0x85]); // jnz cont_va
        a.patch_rel(jnz_cont, cont_va);
        a.emit(&[0x52, 0x89, 0xe8, 0xb2, is_right]); // push edx; mov eax, ebp; mov dl, is_right
        a.call_abs(va_fetch);
        a.emit(&[0x5a]); // pop edx
        a.emit(&[0x84, 0xc0]); // test al, al
        let j_skip0 = a.jmp_placeholder(&[0x0f, 0x84]);
        a.patch_rel(j_skip0, skip_va);
        // decode racking_idx = ((al - 10) / 7) >> 3  (0=Auto1, 1=Jacquard2, 2=Jacquard3, 3=Jacquard4)
        a.emit(&[0x2c, 10, 0x0f, 0xb6, 0xc0, 0xb1, 7, 0xf6, 0xf1, 0xc0, 0xe8, 0x03]);
        a.emit(&[0x3c, 1]); // cmp al, 1 (Jacquard2)
        let je_take2 = a.jmp_placeholder(&[0x0f, 0x84]);
        a.patch_rel(je_take2, take_va);
        a.emit(&[0x3c, 3]); // cmp al, 3 (Jacquard4)
        let jne_not4 = a.jmp_placeholder(&[0x0f, 0x85]);
        // For Jacquard4: count_reg = max(1, count_reg / 2) so Stoll's `* 0.5` yields `count / 4`.
        if is_right == 0 {
            a.emit(&[0xd1, 0xff]); // sar edi, 1
        } else {
            a.emit(&[0xd1, 0xfe]); // sar esi, 1
        }
        let j_ok4 = a.jmp_placeholder(&[0x0f, 0x8f]); // jg .ok4
        if is_right == 0 {
            a.emit(&[0xbf, 0x01, 0x00, 0x00, 0x00]); // mov edi, 1
        } else {
            a.emit(&[0xbe, 0x01, 0x00, 0x00, 0x00]); // mov esi, 1
        }
        let va_ok4 = a.cur_va();
        a.patch_rel(j_ok4, va_ok4);
        a.jmp_abs(take_va);
        let va_not4 = a.cur_va();
        a.patch_rel(jne_not4, va_not4);
        a.emit(&[0x3c, 2]); // cmp al, 2 (Jacquard3)
        let jne_skip = a.jmp_placeholder(&[0x0f, 0x85]);
        a.patch_rel(jne_skip, skip_va);
        // For Jacquard3: count_reg = max(1, (count_reg * 2) / 3) so Stoll's `* 0.5` yields exact `count / 3`!
        // Left uses `edi` (0x1003f282: movd xmm0, edi), Right uses `esi` (0x1003fc45: movd xmm0, esi).
        a.emit(&[0x52]); // push edx
        if is_right == 0 {
            a.emit(&[0x8d, 0x04, 0x3f]); // lea eax, [edi + edi]
        } else {
            a.emit(&[0x8d, 0x04, 0x36]); // lea eax, [esi + esi]
        }
        a.emit(&[0x99, 0x6a, 0x03, 0xf7, 0x3c, 0x24, 0x83, 0xc4, 0x04]); // cdq; push 3; idiv [esp]; add esp,4
        a.emit(&[0x5a]); // pop edx
        a.emit(&[0x85, 0xc0]); // test eax, eax
        let j_ok3 = a.jmp_placeholder(&[0x0f, 0x8f]); // jg .ok3
        a.emit(&[0xb8, 0x01, 0x00, 0x00, 0x00]); // mov eax, 1
        let va_ok3 = a.cur_va();
        a.patch_rel(j_ok3, va_ok3);
        if is_right == 0 {
            a.emit(&[0x89, 0xc7]); // mov edi, eax
        } else {
            a.emit(&[0x89, 0xc6]); // mov esi, eax
        }
        a.jmp_abs(take_va);
        entry
    };
    let va_div_l = emit_div_hook(0, L_DIV_SKIP, L_DIV_TAKE, L_DIV_CONT);
    let va_div_r = emit_div_hook(1, R_DIV_SKIP, R_DIV_TAKE, R_DIV_CONT);

    // ── is_opp_active(eax = caller_ebp, dl = check_right, ecx = seg_byte_off) -> al = 0 / 1 ──
    // Replicates Stoll's exact skip conditions (0x1003f09b..0x1003f11b / 0x1003fa6e..0x1003fae8)
    // plus W_opp > 0, edge_idx != 0, and opp_dx != 0. Skips the `[ebx + 0x28]` edge filter when
    // querying a sibling segment (`ecx != [ebx - 0x6084]`) so unmirrored dual-sided lines match.
    // Preserves ebx, ecx, edx, esi, edi, ebp. Zero globals, zero relocations.
    let va_is_opp_active = a.cur_va();
    a.emit(&[0x53, 0x51, 0x52, 0x56, 0x57]); // push ebx, ecx, edx, esi, edi
    a.emit(&[0x89, 0xc3]); // mov ebx, eax (caller_ebp)
    a.emit(&[0x89, 0xcf]); // mov edi, ecx (seg_byte_off)
    a.emit(&[0x84, 0xd2]); // test dl, dl
    let jio_r = a.jmp_placeholder(&[0x0f, 0x85]); // jne .check_right

    // Check Left segment at edi
    a.emit(&[0x83, 0xbc, 0x3b]); a.emit_i32(-0x5854); a.emit(&[0x00]); // cmp W_L, 0
    let jio_l0 = a.jmp_placeholder(&[0x0f, 0x8e]);
    a.emit(&[0x80, 0xbc, 0x3b]); a.emit_i32(-0x583c); a.emit(&[0x00]); // cmp byte -0x583c, 0
    let jio_l1 = a.jmp_placeholder(&[0x0f, 0x84]);
    a.emit(&[0x83, 0xbc, 0x3b]); a.emit_i32(-0x5850); a.emit(&[0x00]); // cmp dx_L, 0
    let jio_l2 = a.jmp_placeholder(&[0x0f, 0x84]);
    a.emit(&[0x8b, 0xb4, 0x3b]); a.emit_i32(-0x584c); // mov esi, edge_idx_L
    a.emit(&[0x85, 0xf6]); // test esi, esi
    let jio_l3 = a.jmp_placeholder(&[0x0f, 0x84]);
    a.emit(&[0x3b, 0xbb]); a.emit_i32(-0x6084); // cmp edi, [ebx - 0x6084]
    let jio_lcl_sib = a.jmp_placeholder(&[0x0f, 0x85]); // skip edge filter for sibling seg
    a.emit(&[0x8b, 0x4b, 0x28]); // mov ecx, [ebx + 0x28]
    a.emit(&[0x85, 0xc9]); // test ecx, ecx
    let jio_lcl_ok = a.jmp_placeholder(&[0x0f, 0x84]);
    a.emit(&[0x39, 0xf1]); // cmp ecx, esi
    let jio_l4 = a.jmp_placeholder(&[0x0f, 0x85]);
    let va_io_lcl_ok = a.cur_va();
    a.patch_rel(jio_lcl_sib, va_io_lcl_ok);
    a.patch_rel(jio_lcl_ok, va_io_lcl_ok);
    // Stoll Left al check (0x1003f09b..0x1003f0eb)
    a.emit(&[0x8b, 0x43, 0x1c]); // mov eax, [ebx + 0x1c]
    a.emit(&[0x85, 0xc0]);
    let jio_l5 = a.jmp_placeholder(&[0x0f, 0x84]);
    a.emit(&[0x80, 0xbc, 0x3b]); a.emit_i32(-0x583d); a.emit(&[0x00]);
    let jio_la = a.jmp_placeholder(&[0x0f, 0x85]);
    a.emit(&[0x89, 0xfe, 0xc1, 0xee, 0x05]); // mov esi, edi; shr esi, 5
    a.emit(&[0x8a, 0x04, 0x30]); // mov al, [eax + esi]
    let jio_lal = a.jmp_placeholder(&[0xe9]);
    let va_io_la = a.cur_va();
    a.patch_rel(jio_la, va_io_la);
    a.emit(&[0x8b, 0x4b, 0x20]); // mov ecx, [ebx + 0x20]
    a.emit(&[0x85, 0xc9]);
    let jio_l6 = a.jmp_placeholder(&[0x0f, 0x84]);
    a.emit(&[0x80, 0xbc, 0x3b]); a.emit_i32(-0x583f); a.emit(&[0x00]);
    let jio_lb = a.jmp_placeholder(&[0x0f, 0x84]);
    a.emit(&[0x8a, 0x00, 0x0a, 0x40, 0x01, 0x0a, 0x41, 0x04]); // al=[eax]|[eax+1]|[ecx+4]
    let jio_lal2 = a.jmp_placeholder(&[0xe9]);
    let va_io_lb = a.cur_va();
    a.patch_rel(jio_lb, va_io_lb);
    a.emit(&[0x8a, 0x40, 0x02, 0x0a, 0x40, 0x03, 0x0a, 0x41, 0x05]); // al=[eax+2]|[eax+3]|[ecx+5]
    let va_io_lal = a.cur_va();
    a.patch_rel(jio_lal, va_io_lal);
    a.patch_rel(jio_lal2, va_io_lal);
    a.emit(&[0x84, 0xc0]);
    let jio_l7 = a.jmp_placeholder(&[0x0f, 0x84]);
    let jio_ret1_l = a.jmp_placeholder(&[0xe9]);

    // Check Right segment at edi
    let va_io_r = a.cur_va();
    a.patch_rel(jio_r, va_io_r);
    a.emit(&[0x83, 0xbc, 0x3b]); a.emit_i32(-0x3854); a.emit(&[0x00]); // cmp W_R, 0
    let jio_r0 = a.jmp_placeholder(&[0x0f, 0x8e]);
    a.emit(&[0x80, 0xbc, 0x3b]); a.emit_i32(-0x383c); a.emit(&[0x00]); // cmp byte -0x383c, 0
    let jio_r1 = a.jmp_placeholder(&[0x0f, 0x84]);
    a.emit(&[0x83, 0xbc, 0x3b]); a.emit_i32(-0x3850); a.emit(&[0x00]); // cmp dx_R, 0
    let jio_r2 = a.jmp_placeholder(&[0x0f, 0x84]);
    a.emit(&[0x8b, 0xb4, 0x3b]); a.emit_i32(-0x384c); // mov esi, edge_idx_R
    a.emit(&[0x85, 0xf6]); // test esi, esi
    let jio_r3 = a.jmp_placeholder(&[0x0f, 0x84]);
    a.emit(&[0x3b, 0xbb]); a.emit_i32(-0x6084); // cmp edi, [ebx - 0x6084]
    let jio_rcl_sib = a.jmp_placeholder(&[0x0f, 0x85]); // skip edge filter for sibling seg
    a.emit(&[0x8b, 0x4b, 0x28]); // mov ecx, [ebx + 0x28]
    a.emit(&[0x85, 0xc9]); // test ecx, ecx
    let jio_rcl_ok = a.jmp_placeholder(&[0x0f, 0x84]);
    a.emit(&[0x39, 0xf1]); // cmp ecx, esi
    let jio_r4 = a.jmp_placeholder(&[0x0f, 0x85]);
    let va_io_rcl_ok = a.cur_va();
    a.patch_rel(jio_rcl_sib, va_io_rcl_ok);
    a.patch_rel(jio_rcl_ok, va_io_rcl_ok);
    // Stoll Right al check (0x1003fa6e..0x1003fab7)
    a.emit(&[0x8b, 0x43, 0x20]); // mov eax, [ebx + 0x20]
    a.emit(&[0x85, 0xc0]);
    let jio_r5 = a.jmp_placeholder(&[0x0f, 0x84]);
    a.emit(&[0x80, 0xbc, 0x3b]); a.emit_i32(-0x383d); a.emit(&[0x00]);
    let jio_ra = a.jmp_placeholder(&[0x0f, 0x85]);
    a.emit(&[0x89, 0xfe, 0xc1, 0xee, 0x05]); // mov esi, edi; shr esi, 5
    a.emit(&[0x8a, 0x04, 0x30]); // mov al, [eax + esi]
    let jio_ral = a.jmp_placeholder(&[0xe9]);
    let va_io_ra = a.cur_va();
    a.patch_rel(jio_ra, va_io_ra);
    a.emit(&[0x8b, 0x4b, 0x1c]); // mov ecx, [ebx + 0x1c]
    a.emit(&[0x85, 0xc9]);
    let jio_r6 = a.jmp_placeholder(&[0x0f, 0x84]);
    a.emit(&[0x80, 0xbc, 0x3b]); a.emit_i32(-0x383f); a.emit(&[0x00]);
    let jio_rb = a.jmp_placeholder(&[0x0f, 0x84]);
    a.emit(&[0x8a, 0x40, 0x01, 0x0a, 0x01, 0x0a, 0x41, 0x06]); // al=[eax+1]|[ecx]|[ecx+6]
    let jio_ral2 = a.jmp_placeholder(&[0xe9]);
    let va_io_rb = a.cur_va();
    a.patch_rel(jio_rb, va_io_rb);
    a.emit(&[0x8a, 0x40, 0x03, 0x0a, 0x41, 0x02, 0x0a, 0x41, 0x07]); // al=[eax+3]|[ecx+2]|[ecx+7]
    let va_io_ral = a.cur_va();
    a.patch_rel(jio_ral, va_io_ral);
    a.patch_rel(jio_ral2, va_io_ral);
    a.emit(&[0x84, 0xc0]);
    let jio_r7 = a.jmp_placeholder(&[0x0f, 0x84]);

    let va_io_ret1 = a.cur_va();
    a.patch_rel(jio_ret1_l, va_io_ret1);
    a.emit(&[0xb8, 0x01, 0x00, 0x00, 0x00]); // mov eax, 1
    let jio_done = a.jmp_placeholder(&[0xe9]);
    let va_io_ret0 = a.cur_va();
    for p in [
        jio_l0, jio_l1, jio_l2, jio_l3, jio_l4, jio_l5, jio_l6, jio_l7,
        jio_r0, jio_r1, jio_r2, jio_r3, jio_r4, jio_r5, jio_r6, jio_r7,
    ] {
        a.patch_rel(p, va_io_ret0);
    }
    a.emit(&[0x31, 0xc0]); // xor eax, eax
    let va_io_done = a.cur_va();
    a.patch_rel(jio_done, va_io_done);
    a.emit(&[0x5f, 0x5e, 0x5a, 0x59, 0x5b, 0xc3]); // pop edi, esi, edx, ecx, ebx; ret

    // ── compute_spread_pos(eax = caller_ebp, dl = is_right, cl = (spread<<7)|(rack_idx<<4)|mult, ch = shift) -> eax = pos ──
    // Enforces REAL repeat gap width multiples between adjacent doubling icons (AND across the
    // center seam on dual-sided garments!):
    //   - mult = 0 (Otomatik):  gmin = 1, d = 1  (gaps: 1, 2, 3, 4, ...)
    //   - mult = 1 (Tek katı):  gmin = 3, d = 2  (gaps: 3, 5, 7, 9, ...)
    //   - mult = 2 (Çift katı): gmin = 2, d = 2  (gaps: 2, 4, 6, 8, ...)
    //   - mult = 3 (3'ün katı): gmin = 3, d = 3  (gaps: 3, 6, 9, 12, ...)
    // Modes:
    //   - spread = 0 (Eşit şekilde yay kapalı): constant gap g_base across every interval (leftover split to outer edge(s))
    //   - spread = 1 (Eşit şekilde yay açık):   Bresenham mix of g_base and g_base + d filling [lo, hi]
    // Dual-sided seam guarantee: both halves read identical (WL, WR, |dxL|, |dxR|, m_left, m_right, rack)
    // and select the exact same seam gap G_seam = m_sl + m_sr + 1 matching (gmin, d).
    // Preserves ebx, ecx, edx, esi, edi, ebp. Zero globals, zero relocations.
    let va_spread_pos = a.cur_va();
    a.emit(&[0x53, 0x51, 0x52, 0x56, 0x57, 0x55]); // push ebx, ecx, edx, esi, edi, ebp
    a.emit(&[0x81, 0xec]); a.emit_u32(0x80); // sub esp, 128
    a.emit(&[0x89, 0xe5]); // mov ebp, esp (local frame)
    a.emit(&[0x89, 0xc3]); // mov ebx, eax (caller_ebp)
    a.emit(&[0x0f, 0xb6, 0xc2, 0x89, 0x45, 0x00]); // [ebp+0x00] = is_right
    a.emit(&[0x0f, 0xb6, 0xc1, 0xc1, 0xe8, 0x07, 0x89, 0x45, 0x4c]); // [ebp+0x4c] = spread_mode
    a.emit(&[0x0f, 0xb6, 0xc1, 0xc1, 0xe8, 0x04, 0x83, 0xe0, 0x03, 0x40, 0x89, 0x45, 0x5c]); // [ebp+0x5c] = rack (1..=4)
    a.emit(&[0x0f, 0xb6, 0xc1, 0x83, 0xe0, 0x03, 0x89, 0x45, 0x04]); // [ebp+0x04] = mult (0..=3)
    a.emit(&[0x0f, 0xbe, 0xc5, 0x89, 0x45, 0x08]); // [ebp+0x08] = shift
    a.emit(&[0xc7, 0x45, 0x38, 0x00, 0x00, 0x00, 0x00]); // [ebp+0x38] = best_flag = 0
    a.emit(&[0xc7, 0x45, 0x3c, 0x00, 0x00, 0x00, 0x00]); // [ebp+0x3c] = full_span = 0
    a.emit(&[0xc7, 0x45, 0x2c, 0x00, 0x00, 0x00, 0x00]); // [ebp+0x2c] = g_all = 0
    a.emit(&[0xc7, 0x45, 0x60, 0x00, 0x00, 0x00, 0x00]); // [ebp+0x60] = W_opp = 0
    a.emit(&[0xc7, 0x45, 0x64, 0x00, 0x00, 0x00, 0x00]); // [ebp+0x64] = dx_cur = 0
    a.emit(&[0xc7, 0x45, 0x68, 0x00, 0x00, 0x00, 0x00]); // [ebp+0x68] = dx_opp = 0

    // Fetch physical left/right exclusion margins packed in `[Ausblenden] OffsetX`.
    // [ebp+0x40] = m_left_eff, [ebp+0x44] = m_right_eff, [ebp+0x48] = has_custom.
    a.emit(&[0x89, 0xd8, 0x8a, 0x55, 0x00]); // mov eax, ebx; mov dl, [ebp+0]
    a.call_abs(va_fetch_margins);
    a.emit(&[0x89, 0xc1, 0x25, 0xff, 0x7f, 0x00, 0x00]); // eax = left (0..32767)
    a.emit(&[0xc1, 0xe9, 0x10, 0x81, 0xe1, 0xff, 0x7f, 0x00, 0x00]); // ecx = right (0..32767)
    a.emit(&[0x89, 0xc2, 0x09, 0xca]); // edx = left | right
    a.emit(&[0x85, 0xd2]);
    let jsp_hcm_z = a.jmp_placeholder(&[0x0f, 0x84]);
    a.emit(&[0xc7, 0x45, 0x48, 0x01, 0x00, 0x00, 0x00]); // has_custom = 1
    let jsp_hcm_d = a.jmp_placeholder(&[0xe9]);
    let va_hcm_z = a.cur_va();
    a.patch_rel(jsp_hcm_z, va_hcm_z);
    a.emit(&[0xc7, 0x45, 0x48, 0x00, 0x00, 0x00, 0x00]); // has_custom = 0
    let va_hcm_d = a.cur_va();
    a.patch_rel(jsp_hcm_d, va_hcm_d);
    a.emit(&[0x85, 0xc0]);
    let jsp_ml_ok = a.jmp_placeholder(&[0x0f, 0x85]);
    a.emit(&[0xb8, 0x02, 0x00, 0x00, 0x00]); // default left = 2
    let va_ml_ok = a.cur_va();
    a.patch_rel(jsp_ml_ok, va_ml_ok);
    a.emit(&[0x89, 0x45, 0x40]); // [ebp+0x40] = m_left_eff
    a.emit(&[0x85, 0xc9]);
    let jsp_mr_ok = a.jmp_placeholder(&[0x0f, 0x85]);
    a.emit(&[0xb9, 0x02, 0x00, 0x00, 0x00]); // default right = 2
    let va_mr_ok = a.cur_va();
    a.patch_rel(jsp_mr_ok, va_mr_ok);
    a.emit(&[0x89, 0x4d, 0x44]); // [ebp+0x44] = m_right_eff

    // Load side bounds, dx, opp width/dx, and full_span flag
    a.emit(&[0x8b, 0xbb]); a.emit_i32(-0x6084); // mov edi, [ebx - 0x6084]
    a.emit(&[0x83, 0x7d, 0x00, 0x00]); // cmp [ebp+0], 0
    let jsp_r = a.jmp_placeholder(&[0x0f, 0x85]); // jne .is_right

    // ── Left side ──
    a.emit(&[0x8b, 0x84, 0x3b]); a.emit_i32(-0x5858); // S_L
    a.emit(&[0x8b, 0x8c, 0x3b]); a.emit_i32(-0x5854); // W_L
    a.emit(&[0x8d, 0x54, 0x08, 0xff]); // E_L = S_L + W_L - 1
    a.emit(&[0x89, 0x45, 0x0c, 0x89, 0x55, 0x10, 0x89, 0x4d, 0x14]); // S, E, W
    a.emit(&[0x8b, 0x84, 0x3b]); a.emit_i32(-0x5850); // dx_L
    a.emit(&[0x89, 0x45, 0x64]); // [ebp+0x64] = dx_cur
    // Check same-segment Right
    a.emit(&[0x83, 0xbc, 0x3b]); a.emit_i32(-0x3854); a.emit(&[0x00]);
    let jsp_lexp_chk_sib = a.jmp_placeholder(&[0x0f, 0x8e]);
    a.emit(&[0x89, 0xd8, 0xb2, 0x01, 0x89, 0xf9]);
    a.call_abs(va_is_opp_active);
    a.emit(&[0x8b, 0x8c, 0x3b]); a.emit_i32(-0x3854); // W_R
    a.emit(&[0x8b, 0x94, 0x3b]); a.emit_i32(-0x3850); // dx_R
    a.emit(&[0x89, 0x4d, 0x60, 0x89, 0x55, 0x68]); // W_opp = W_R, dx_opp = dx_R
    a.emit(&[0x84, 0xc0]);
    let jsp_lexp_done2 = a.jmp_placeholder(&[0x0f, 0x85]); // active dual-sided (same seg)
    a.emit(&[0x8b, 0x55, 0x10]); // E_L
    a.emit(&[0x8b, 0x84, 0x3b]); a.emit_i32(-0x3858); // E_R
    a.emit(&[0x8b, 0x8c, 0x3b]); a.emit_i32(-0x3854); // W_R
    a.emit(&[0x89, 0xc6, 0x29, 0xce, 0x46]); // S_R = E_R - W_R + 1
    a.emit(&[0x83, 0xc2, 0x02, 0x39, 0xd6]); // cmp S_R, E_L + 2
    let jsp_lexp_done3 = a.jmp_placeholder(&[0x0f, 0x8f]); // non-contiguous gap -> dual-sided with W_opp
    a.emit(&[0x3b, 0x45, 0x10]); // cmp E_R, E_L
    let jsp_lexp_setfull = a.jmp_placeholder(&[0x0f, 0x8e]);
    a.emit(&[0x89, 0x45, 0x10]); // E = E_R
    a.emit(&[0x2b, 0x45, 0x0c, 0x40, 0x89, 0x45, 0x14]); // W = E_R - S_L + 1
    let jsp_lexp_go_full = a.jmp_placeholder(&[0xe9]);

    let va_sp_lexp_sib = a.cur_va();
    a.patch_rel(jsp_lexp_chk_sib, va_sp_lexp_sib);
    a.patch_rel(jsp_lexp_setfull, va_sp_lexp_sib);
    a.emit(&[0xf7, 0xc7, 0x20, 0x00, 0x00, 0x00]); // odd seg?
    let jsp_lexp_sfull1 = a.jmp_placeholder(&[0x0f, 0x85]);
    a.emit(&[0x81, 0xff]); a.emit_u32(0x1fc0);
    let jsp_lexp_sfull2 = a.jmp_placeholder(&[0x0f, 0x83]);
    a.emit(&[0x8d, 0x4f, 0x20]); // sib_edi = edi + 0x20
    a.emit(&[0x83, 0xbc, 0x0b]); a.emit_i32(-0x3854); a.emit(&[0x00]);
    let jsp_lexp_sfull3 = a.jmp_placeholder(&[0x0f, 0x8e]);
    a.emit(&[0x89, 0xd8, 0xb2, 0x01]);
    a.call_abs(va_is_opp_active);
    a.emit(&[0x84, 0xc0]);
    let jsp_lexp_sfull4 = a.jmp_placeholder(&[0x0f, 0x84]);
    a.emit(&[0x8d, 0x4f, 0x20]); // sib_edi
    a.emit(&[0x8b, 0x84, 0x0b]); a.emit_i32(-0x3858); // E_R_sib
    a.emit(&[0x8b, 0x94, 0x0b]); a.emit_i32(-0x3854); // W_R_sib
    a.emit(&[0x8b, 0xb4, 0x0b]); a.emit_i32(-0x3850); // dx_R_sib
    a.emit(&[0x89, 0x55, 0x60, 0x89, 0x75, 0x68]); // W_opp, dx_opp
    a.emit(&[0x89, 0xc6, 0x29, 0xd6, 0x46]); // S_R_sib = E_R_sib - W_R_sib + 1
    a.emit(&[0x8b, 0x55, 0x10, 0x83, 0xc2, 0x02, 0x39, 0xd6]); // cmp S_R_sib, E_L + 2
    let jsp_lexp_sfull5 = a.jmp_placeholder(&[0x0f, 0x8f]);
    a.emit(&[0x3b, 0x45, 0x10]); // cmp E_R_sib, E_L
    let jsp_lexp_sfull6 = a.jmp_placeholder(&[0x0f, 0x8e]);
    let jsp_lexp_dual = a.jmp_placeholder(&[0xe9]); // contiguous active Right sibling -> dual-sided!

    let va_sp_lexp_full = a.cur_va();
    for p in [
        jsp_lexp_go_full,
        jsp_lexp_sfull1,
        jsp_lexp_sfull2,
        jsp_lexp_sfull3,
        jsp_lexp_sfull4,
        jsp_lexp_sfull5,
        jsp_lexp_sfull6,
    ] {
        a.patch_rel(p, va_sp_lexp_full);
    }
    a.emit(&[0xc7, 0x45, 0x3c, 0x01, 0x00, 0x00, 0x00]); // full_span = 1
    let va_sp_lexp_done = a.cur_va();
    for p in [jsp_lexp_done2, jsp_lexp_done3, jsp_lexp_dual] {
        a.patch_rel(p, va_sp_lexp_done);
    }
    a.emit(&[0x8b, 0x83]); a.emit_i32(-0x60bc); a.emit(&[0x89, 0x45, 0x18]); // N
    a.emit(&[0x8b, 0x83]); a.emit_i32(-0x6094); a.emit(&[0x89, 0x45, 0x1c]); // i
    let jsp_hb = a.jmp_placeholder(&[0xe9]);

    // ── Right side ──
    let va_sp_r = a.cur_va();
    a.patch_rel(jsp_r, va_sp_r);
    a.emit(&[0x8b, 0x84, 0x3b]); a.emit_i32(-0x3858); // E_R
    a.emit(&[0x8b, 0x8c, 0x3b]); a.emit_i32(-0x3854); // W_R
    a.emit(&[0x89, 0x45, 0x10, 0x89, 0x4d, 0x14]); // E, W
    a.emit(&[0x29, 0xc8, 0x40, 0x89, 0x45, 0x0c]); // S = E_R - W_R + 1
    a.emit(&[0x8b, 0x84, 0x3b]); a.emit_i32(-0x3850); // dx_R
    a.emit(&[0x89, 0x45, 0x64]); // [ebp+0x64] = dx_cur
    // Check same-segment Left
    a.emit(&[0x83, 0xbc, 0x3b]); a.emit_i32(-0x5854); a.emit(&[0x00]);
    let jsp_rexp_chk_sib = a.jmp_placeholder(&[0x0f, 0x8e]);
    a.emit(&[0x89, 0xd8, 0xb2, 0x00, 0x89, 0xf9]);
    a.call_abs(va_is_opp_active);
    a.emit(&[0x8b, 0x8c, 0x3b]); a.emit_i32(-0x5854); // W_L
    a.emit(&[0x8b, 0x94, 0x3b]); a.emit_i32(-0x5850); // dx_L
    a.emit(&[0x89, 0x4d, 0x60, 0x89, 0x55, 0x68]); // W_opp = W_L, dx_opp = dx_L
    a.emit(&[0x84, 0xc0]);
    let jsp_rexp_done2 = a.jmp_placeholder(&[0x0f, 0x85]);
    a.emit(&[0x8b, 0x45, 0x0c]); // S_R
    a.emit(&[0x8b, 0x94, 0x3b]); a.emit_i32(-0x5858); // S_L
    a.emit(&[0x8b, 0x8c, 0x3b]); a.emit_i32(-0x5854); // W_L
    a.emit(&[0x8d, 0x74, 0x0a, 0x01, 0x39, 0xf0]); // cmp S_R, E_L + 2
    let jsp_rexp_done3 = a.jmp_placeholder(&[0x0f, 0x8f]);
    a.emit(&[0x3b, 0x55, 0x0c]); // cmp S_L, S_R
    let jsp_rexp_setfull = a.jmp_placeholder(&[0x0f, 0x8d]);
    a.emit(&[0x89, 0x55, 0x0c]); // S = S_L
    a.emit(&[0x8b, 0x45, 0x10, 0x29, 0xd0, 0x40, 0x89, 0x45, 0x14]); // W = E_R - S_L + 1
    let jsp_rexp_go_full = a.jmp_placeholder(&[0xe9]);

    let va_sp_rexp_sib = a.cur_va();
    a.patch_rel(jsp_rexp_chk_sib, va_sp_rexp_sib);
    a.patch_rel(jsp_rexp_setfull, va_sp_rexp_sib);
    a.emit(&[0xf7, 0xc7, 0x20, 0x00, 0x00, 0x00]); // odd seg?
    let jsp_rexp_sfull1 = a.jmp_placeholder(&[0x0f, 0x84]);
    a.emit(&[0x8d, 0x4f, 0xe0]); // sib_edi = edi - 0x20
    a.emit(&[0x83, 0xbc, 0x0b]); a.emit_i32(-0x5854); a.emit(&[0x00]);
    let jsp_rexp_sfull2 = a.jmp_placeholder(&[0x0f, 0x8e]);
    a.emit(&[0x89, 0xd8, 0xb2, 0x00]);
    a.call_abs(va_is_opp_active);
    a.emit(&[0x84, 0xc0]);
    let jsp_rexp_sfull3 = a.jmp_placeholder(&[0x0f, 0x84]);
    a.emit(&[0x8d, 0x4f, 0xe0]); // sib_edi
    a.emit(&[0x8b, 0x94, 0x0b]); a.emit_i32(-0x5858); // S_L_sib
    a.emit(&[0x8b, 0xb4, 0x0b]); a.emit_i32(-0x5850); // dx_L_sib (read BEFORE clobbering ecx!)
    a.emit(&[0x8b, 0x8c, 0x0b]); a.emit_i32(-0x5854); // W_L_sib
    a.emit(&[0x89, 0x4d, 0x60, 0x89, 0x75, 0x68]); // W_opp, dx_opp
    a.emit(&[0x8d, 0x74, 0x0a, 0x01]); // E_L_sib + 2
    a.emit(&[0x8b, 0x45, 0x0c, 0x39, 0xf0]); // cmp S_R, E_L_sib + 2
    let jsp_rexp_sfull4 = a.jmp_placeholder(&[0x0f, 0x8f]);
    a.emit(&[0x39, 0xc2]); // cmp S_L_sib, S_R
    let jsp_rexp_sfull5 = a.jmp_placeholder(&[0x0f, 0x8d]);
    let jsp_rexp_dual = a.jmp_placeholder(&[0xe9]); // contiguous active Left sibling -> dual-sided!

    let va_sp_rexp_full = a.cur_va();
    for p in [
        jsp_rexp_go_full,
        jsp_rexp_sfull1,
        jsp_rexp_sfull2,
        jsp_rexp_sfull3,
        jsp_rexp_sfull4,
        jsp_rexp_sfull5,
    ] {
        a.patch_rel(p, va_sp_rexp_full);
    }
    a.emit(&[0xc7, 0x45, 0x3c, 0x01, 0x00, 0x00, 0x00]); // full_span = 1
    let va_sp_rexp_done = a.cur_va();
    for p in [jsp_rexp_done2, jsp_rexp_done3, jsp_rexp_dual] {
        a.patch_rel(p, va_sp_rexp_done);
    }
    a.emit(&[0x8b, 0x83]); a.emit_i32(-0x6094); a.emit(&[0x89, 0x45, 0x18]); // N
    a.emit(&[0x8b, 0x83]); a.emit_i32(-0x607c); a.emit(&[0x89, 0x45, 0x1c]); // i

    let va_sp_hb = a.cur_va();
    a.patch_rel(jsp_hb, va_sp_hb);
    a.emit(&[0x83, 0x7d, 0x14, 0x00]); // W <= 0
    let jsp_rets1 = a.jmp_placeholder(&[0x0f, 0x8e]);
    a.emit(&[0x8b, 0x45, 0x18, 0x85, 0xc0]); // N <= 0
    let jsp_rets2 = a.jmp_placeholder(&[0x0f, 0x8e]);

    // Clamp i into [0, N-1], j = (N - 1) - i -> [ebp+0x1c]
    a.emit(&[0x8b, 0x4d, 0x1c, 0x85, 0xc9]);
    let jsp_ige0 = a.jmp_placeholder(&[0x0f, 0x8d]);
    a.emit(&[0x31, 0xc9]);
    let va_sp_ige0 = a.cur_va();
    a.patch_rel(jsp_ige0, va_sp_ige0);
    a.emit(&[0x39, 0xc1]);
    let jsp_iok = a.jmp_placeholder(&[0x0f, 0x8c]);
    a.emit(&[0x8d, 0x48, 0xff]);
    let va_sp_iok = a.cur_va();
    a.patch_rel(jsp_iok, va_sp_iok);
    a.emit(&[0x29, 0xc8, 0x48, 0x89, 0x45, 0x1c]);

    // Decode (gmin = [ebp+0x24], d = [ebp+0x28]) from mult ([ebp+0x04])
    a.emit(&[0x8b, 0x45, 0x04]);
    a.emit(&[0x83, 0xf8, 0x01]);
    let jsp_mo = a.jmp_placeholder(&[0x0f, 0x84]);
    a.emit(&[0x83, 0xf8, 0x02]);
    let jsp_me = a.jmp_placeholder(&[0x0f, 0x84]);
    a.emit(&[0x83, 0xf8, 0x03]);
    let jsp_m3 = a.jmp_placeholder(&[0x0f, 0x84]);
    // Auto (0): gmin=1, d=1
    a.emit(&[0xc7, 0x45, 0x24, 0x01, 0x00, 0x00, 0x00, 0xc7, 0x45, 0x28, 0x01, 0x00, 0x00, 0x00]);
    let jsp_kr1 = a.jmp_placeholder(&[0xe9]);
    let va_sp_mo = a.cur_va();
    a.patch_rel(jsp_mo, va_sp_mo);
    // Odd (1): gmin=3, d=2 (gaps: 3, 5, 7, ...)
    a.emit(&[0xc7, 0x45, 0x24, 0x03, 0x00, 0x00, 0x00, 0xc7, 0x45, 0x28, 0x02, 0x00, 0x00, 0x00]);
    let jsp_kr2 = a.jmp_placeholder(&[0xe9]);
    let va_sp_me = a.cur_va();
    a.patch_rel(jsp_me, va_sp_me);
    // Even (2): gmin=2, d=2 (gaps: 2, 4, 6, ...)
    a.emit(&[0xc7, 0x45, 0x24, 0x02, 0x00, 0x00, 0x00, 0xc7, 0x45, 0x28, 0x02, 0x00, 0x00, 0x00]);
    let jsp_kr3 = a.jmp_placeholder(&[0xe9]);
    let va_sp_m3 = a.cur_va();
    a.patch_rel(jsp_m3, va_sp_m3);
    // Mult3 (3): gmin=3, d=3 (gaps: 3, 6, 9, ...)
    a.emit(&[0xc7, 0x45, 0x24, 0x03, 0x00, 0x00, 0x00, 0xc7, 0x45, 0x28, 0x03, 0x00, 0x00, 0x00]);

    let va_sp_rule_ready = a.cur_va();
    a.patch_rel(jsp_kr1, va_sp_rule_ready);
    a.patch_rel(jsp_kr2, va_sp_rule_ready);
    a.patch_rel(jsp_kr3, va_sp_rule_ready);
    a.emit(&[0xc7, 0x45, 0x34, 0x00, 0x00, 0x00, 0x00]); // att = 0
    a.emit(&[0x83, 0x7d, 0x3c, 0x00]); // full_span == 0 -> dual-sided
    let jsp_single_att = a.jmp_placeholder(&[0x0f, 0x85]);

    // ── Dual-sided global seamless gap solver (`KLPD22`) ──
    // Uses true `N_cur = [ebp+0x18]` directly (matching KAW_Utils after `0x1003f411` reduction!)
    // and mirrors `N_opp = N_cur` whenever `|dx_opp| == |dx_cur|`.
    a.emit(&[0x8b, 0x75, 0x18]); // esi = N_cur
    a.emit(&[0x83, 0x7d, 0x60, 0x00]); // W_opp > 0?
    let jdc_op_fb1 = a.jmp_placeholder(&[0x0f, 0x8e]);
    a.emit(&[0x8b, 0x45, 0x68]); // eax = dx_opp
    a.emit(&[0x85, 0xc0]);
    let jdc_op_fb2 = a.jmp_placeholder(&[0x0f, 0x84]);
    let jdc_abs2 = a.jmp_placeholder(&[0x0f, 0x8f]);
    a.emit(&[0xf7, 0xd8]); // eax = |dx_opp|
    let va_dc_abs2 = a.cur_va(); a.patch_rel(jdc_abs2, va_dc_abs2);
    a.emit(&[0x8b, 0x4d, 0x64]); // ecx = dx_cur
    a.emit(&[0x85, 0xc9]);
    let jdc_abs1 = a.jmp_placeholder(&[0x0f, 0x8d]);
    a.emit(&[0xf7, 0xd9]); // ecx = |dx_cur|
    let va_dc_abs1 = a.cur_va(); a.patch_rel(jdc_abs1, va_dc_abs1);
    a.emit(&[0x39, 0xc8]); // |dx_opp| == |dx_cur|?
    let jdc_same_n = a.jmp_placeholder(&[0x0f, 0x84]);
    a.emit(&[0x31, 0xd2, 0xf7, 0x75, 0x5c]); // |dx_opp| / rack
    a.emit(&[0x85, 0xc0]);
    let jdc_n2 = a.jmp_placeholder(&[0x0f, 0x85]);
    a.emit(&[0xb8, 0x01, 0x00, 0x00, 0x00]);
    let va_dc_n2 = a.cur_va(); a.patch_rel(jdc_n2, va_dc_n2);
    a.emit(&[0x89, 0xc7]); // edi = N_opp
    let jdc_op_ok = a.jmp_placeholder(&[0xe9]);
    let va_dc_op_fb = a.cur_va();
    a.patch_rel(jdc_op_fb1, va_dc_op_fb);
    a.patch_rel(jdc_op_fb2, va_dc_op_fb);
    a.emit(&[0x8b, 0x45, 0x14, 0x89, 0x45, 0x60]); // W_opp = W_cur
    let va_dc_same_n = a.cur_va();
    a.patch_rel(jdc_same_n, va_dc_same_n);
    a.emit(&[0x89, 0xf7]); // edi = N_cur
    let va_dc_op_ok = a.cur_va(); a.patch_rel(jdc_op_ok, va_dc_op_ok);
    // [ebp+0x50]=W_L, [ebp+0x54]=W_R, [ebp+0x58]=N_L, [ebp+0x6c]=N_R
    a.emit(&[0x83, 0x7d, 0x00, 0x00]); // is_right?
    let jdc_swap = a.jmp_placeholder(&[0x0f, 0x85]);
    a.emit(&[0x8b, 0x45, 0x14, 0x89, 0x45, 0x50]); // W_L = W_cur
    a.emit(&[0x8b, 0x45, 0x60, 0x89, 0x45, 0x54]); // W_R = W_opp
    a.emit(&[0x89, 0x75, 0x58, 0x89, 0x7d, 0x6c]); // N_L = esi, N_R = edi
    let jdc_swd = a.jmp_placeholder(&[0xe9]);
    let va_dc_swap = a.cur_va(); a.patch_rel(jdc_swap, va_dc_swap);
    a.emit(&[0x8b, 0x45, 0x60, 0x89, 0x45, 0x50]); // W_L = W_opp
    a.emit(&[0x8b, 0x45, 0x14, 0x89, 0x45, 0x54]); // W_R = W_cur
    a.emit(&[0x89, 0x7d, 0x58, 0x89, 0x75, 0x6c]); // N_L = edi, N_R = esi
    let va_dc_swd = a.cur_va(); a.patch_rel(jdc_swd, va_dc_swd);

    let va_sp_dual_att = a.cur_va();
    a.emit(&[0x8b, 0x45, 0x34]); // att
    a.emit(&[0x85, 0xc0]);
    let jda_0 = a.jmp_placeholder(&[0x0f, 0x84]);
    a.emit(&[0x83, 0xf8, 0x01]);
    let jda_1 = a.jmp_placeholder(&[0x0f, 0x84]);
    // att == 2: (0, 0)
    a.emit(&[0x31, 0xc9, 0x31, 0xd2]);
    let jda_ok3 = a.jmp_placeholder(&[0xe9]);
    let va_da_0 = a.cur_va(); a.patch_rel(jda_0, va_da_0);
    a.emit(&[0x8b, 0x4d, 0x40, 0x8b, 0x55, 0x44]); // custom: (ml, mr); default: (2, 2)
    let jda_ok1 = a.jmp_placeholder(&[0xe9]);
    let va_da_1 = a.cur_va(); a.patch_rel(jda_1, va_da_1);
    a.emit(&[0x83, 0x7d, 0x48, 0x00]); // has_custom?
    let jda_1_def = a.jmp_placeholder(&[0x0f, 0x84]);
    a.emit(&[0xb9, 0x02, 0x00, 0x00, 0x00, 0xba, 0x02, 0x00, 0x00, 0x00]); // custom fallback: (2, 2)
    let jda_ok2c = a.jmp_placeholder(&[0xe9]);
    let va_da_1_def = a.cur_va(); a.patch_rel(jda_1_def, va_da_1_def);
    a.emit(&[0xb9, 0x01, 0x00, 0x00, 0x00, 0xba, 0x01, 0x00, 0x00, 0x00]); // default retry: (1, 1)
    let va_da_ok = a.cur_va();
    a.patch_rel(jda_ok1, va_da_ok);
    a.patch_rel(jda_ok2c, va_da_ok);
    a.patch_rel(jda_ok3, va_da_ok);
    a.emit(&[0x89, 0x4d, 0x20, 0x89, 0x55, 0x30]); // ol=[ebp+0x20], or_=[ebp+0x30]

    // Check W_L - ol > 0, W_R - or_ > 0, and L_tot = (W_L - ol) + (W_R - or_) - 1 >= M_tot * gmin
    a.emit(&[0x8b, 0x45, 0x50, 0x29, 0xc8, 0x85, 0xc0]);
    let jda_next1 = a.jmp_placeholder(&[0x0f, 0x8e]);
    a.emit(&[0x8b, 0x75, 0x54, 0x29, 0xd6, 0x85, 0xf6]);
    let jda_next2 = a.jmp_placeholder(&[0x0f, 0x8e]);
    a.emit(&[0x01, 0xf0, 0x48]); // eax = L_tot = avail_L + avail_R - 1
    a.emit(&[0x8b, 0x4d, 0x58, 0x03, 0x4d, 0x6c, 0x49]); // ecx = M_tot = N_L + N_R - 1 (>= 1)
    a.emit(&[0x89, 0xca, 0x0f, 0xaf, 0x55, 0x24]); // edx = M_tot * gmin
    a.emit(&[0x39, 0xd0]); // cmp L_tot, M_tot * gmin
    let jda_next3 = a.jmp_placeholder(&[0x0f, 0x8c]);
    // g = floor_rule(L_tot / M_tot, gmin, d) -> esi
    a.emit(&[0x31, 0xd2, 0xf7, 0xf1]); // eax = L_tot / M_tot
    a.emit(&[0x8b, 0x75, 0x24]); // esi = gmin
    a.emit(&[0x39, 0xf0]);
    let jda_gmin = a.jmp_placeholder(&[0x0f, 0x8e]);
    a.emit(&[0x29, 0xf0, 0x31, 0xd2, 0xf7, 0x75, 0x28]); // (q - gmin) / d
    a.emit(&[0x0f, 0xaf, 0x45, 0x28, 0x01, 0xc6]); // esi = g
    let va_da_gmin = a.cur_va(); a.patch_rel(jda_gmin, va_da_gmin);

    // Search largest uniform g >= gmin where rem_l >= 0, rem_r >= 0, rem_l + rem_r >= g - 1
    let va_da_gl = a.cur_va();
    a.emit(&[0x3b, 0x75, 0x24]); // g < gmin?
    let jda_next4 = a.jmp_placeholder(&[0x0f, 0x8c]);
    // rem_l = (W_L - 1 - ol) - (N_L - 1) * g -> ecx
    a.emit(&[0x8b, 0x45, 0x58, 0x48, 0x0f, 0xaf, 0xc6]);
    a.emit(&[0x8b, 0x4d, 0x50, 0x49, 0x2b, 0x4d, 0x20, 0x29, 0xc1]);
    let jda_gnf1 = a.jmp_placeholder(&[0x0f, 0x88]); // rem_l < 0
    // rem_r = (W_R - 1 - or_) - (N_R - 1) * g -> edx
    a.emit(&[0x8b, 0x45, 0x6c, 0x48, 0x0f, 0xaf, 0xc6]);
    a.emit(&[0x8b, 0x55, 0x54, 0x4a, 0x2b, 0x55, 0x30, 0x29, 0xc2]);
    let jda_gnf2 = a.jmp_placeholder(&[0x0f, 0x88]); // rem_r < 0
    // rem_l + rem_r >= g - 1?
    a.emit(&[0x8d, 0x04, 0x11]); // eax = rem_l + rem_r
    a.emit(&[0x8d, 0x7e, 0xff]); // edi = g - 1
    a.emit(&[0x39, 0xf8]); // cmp rem_l + rem_r, g - 1
    let jda_gfit = a.jmp_placeholder(&[0x0f, 0x8d]);
    let va_da_gnf = a.cur_va();
    a.patch_rel(jda_gnf1, va_da_gnf);
    a.patch_rel(jda_gnf2, va_da_gnf);
    a.emit(&[0x2b, 0x75, 0x28]); // g -= d
    a.jmp_abs(va_da_gl);

    // Current att failed to fit any g >= gmin
    let va_da_next = a.cur_va();
    for p in [jda_next1, jda_next2, jda_next3, jda_next4] { a.patch_rel(p, va_da_next); }
    a.emit(&[0x83, 0x7d, 0x38, 0x00]); // already have saved best from (2,2)?
    let jda_rest1 = a.jmp_placeholder(&[0x0f, 0x85]);
    a.emit(&[0x83, 0x7d, 0x34, 0x02]); // att < 2?
    let jda_inc = a.jmp_placeholder(&[0x0f, 0x8c]);
    a.emit(&[0x83, 0x7d, 0x24, 0x01]); // already Auto?
    let jda_force_go = a.jmp_placeholder(&[0x0f, 0x8e]);
    a.emit(&[0xc7, 0x45, 0x24, 0x01, 0x00, 0x00, 0x00, 0xc7, 0x45, 0x28, 0x01, 0x00, 0x00, 0x00]);
    a.emit(&[0xc7, 0x45, 0x34, 0x00, 0x00, 0x00, 0x00, 0xc7, 0x45, 0x38, 0x00, 0x00, 0x00, 0x00]);
    a.jmp_abs(va_sp_dual_att);
    let va_da_inc = a.cur_va(); a.patch_rel(jda_inc, va_da_inc);
    a.emit(&[0xff, 0x45, 0x34]);
    a.jmp_abs(va_sp_dual_att);

    // Current att succeeded with g=esi, rem_l=ecx, rem_r=edx, g-1=edi
    let va_da_gfit = a.cur_va(); a.patch_rel(jda_gfit, va_da_gfit);
    // Compute centered m_sl = clamp((g - 1) >> 1, max(0, (g - 1) - rem_r), min(g - 1, rem_l)) -> ecx, m_sr = (g - 1) - m_sl -> edx
    a.emit(&[0x89, 0xf8, 0x29, 0xd0]); // eax = (g - 1) - rem_r
    a.emit(&[0x85, 0xc0]);
    let jms_lo0 = a.jmp_placeholder(&[0x0f, 0x8d]);
    a.emit(&[0x31, 0xc0]); // lo_s = 0
    let va_ms_lo0 = a.cur_va(); a.patch_rel(jms_lo0, va_ms_lo0);
    a.emit(&[0x50]); // push lo_s
    a.emit(&[0x39, 0xcf]); // cmp (g - 1), rem_l
    let jms_hi0 = a.jmp_placeholder(&[0x0f, 0x8e]);
    a.emit(&[0x89, 0xc8]); // hi_s = rem_l
    let jms_hi1 = a.jmp_placeholder(&[0xe9]);
    let va_ms_hi0 = a.cur_va(); a.patch_rel(jms_hi0, va_ms_hi0);
    a.emit(&[0x89, 0xf8]); // hi_s = g - 1
    let va_ms_hi1 = a.cur_va(); a.patch_rel(jms_hi1, va_ms_hi1);
    a.emit(&[0x5a]); // pop edx = lo_s
    a.emit(&[0x89, 0xf9, 0xd1, 0xe9]); // ecx = target = (g - 1) >> 1
    a.emit(&[0x39, 0xd1]); // cmp ecx, lo_s
    let jms_c1 = a.jmp_placeholder(&[0x0f, 0x8d]);
    a.emit(&[0x89, 0xd1]);
    let va_ms_c1 = a.cur_va(); a.patch_rel(jms_c1, va_ms_c1);
    a.emit(&[0x39, 0xc1]); // cmp ecx, hi_s
    let jms_c2 = a.jmp_placeholder(&[0x0f, 0x8e]);
    a.emit(&[0x89, 0xc1]);
    let va_ms_c2 = a.cur_va(); a.patch_rel(jms_c2, va_ms_c2);
    a.emit(&[0x89, 0xfa, 0x29, 0xca]); // edx = m_sr = (g - 1) - m_sl

    // If best_flag == 1: accept (1,1) ONLY if g (esi) > best_g ([ebp+0x2c]), else restore (2,2)!
    a.emit(&[0x83, 0x7d, 0x38, 0x00]);
    let jda_cmp_best = a.jmp_placeholder(&[0x0f, 0x85]);
    // First success: if !has_custom && spread_mode == 0 && att == 0 -> save best & test (1,1)!
    a.emit(&[0x83, 0x7d, 0x48, 0x00]);
    let jda_acc1 = a.jmp_placeholder(&[0x0f, 0x85]);
    a.emit(&[0x83, 0x7d, 0x4c, 0x00]);
    let jda_acc2 = a.jmp_placeholder(&[0x0f, 0x85]);
    a.emit(&[0x83, 0x7d, 0x34, 0x00]);
    let jda_acc3 = a.jmp_placeholder(&[0x0f, 0x85]);
    a.emit(&[0x8b, 0x45, 0x20, 0x89, 0x45, 0x70]); // best_ol = ol
    a.emit(&[0x8b, 0x45, 0x30, 0x89, 0x45, 0x74]); // best_or = or_
    a.emit(&[0x89, 0x4d, 0x78, 0x89, 0x55, 0x7c]); // best_msl = ecx, best_msr = edx
    a.emit(&[0x89, 0x75, 0x2c]); // best_g = esi
    a.emit(&[0xc7, 0x45, 0x38, 0x01, 0x00, 0x00, 0x00]); // best_flag = 1
    a.emit(&[0xc7, 0x45, 0x34, 0x01, 0x00, 0x00, 0x00]); // att = 1
    a.jmp_abs(va_sp_dual_att);

    let va_da_cmp_best = a.cur_va(); a.patch_rel(jda_cmp_best, va_da_cmp_best);
    a.emit(&[0x3b, 0x75, 0x2c]); // g_cand > best_g?
    let jda_acc4 = a.jmp_placeholder(&[0x0f, 0x8f]);
    let va_da_restore = a.cur_va();
    a.patch_rel(jda_rest1, va_da_restore);
    a.emit(&[0x8b, 0x45, 0x70, 0x89, 0x45, 0x20]); // ol = best_ol
    a.emit(&[0x8b, 0x45, 0x74, 0x89, 0x45, 0x30]); // or_ = best_or
    a.emit(&[0x8b, 0x4d, 0x78, 0x8b, 0x55, 0x7c]); // ecx = best_msl, edx = best_msr
    a.emit(&[0x8b, 0x75, 0x2c]); // esi = best_g
    let jda_chosen_r = a.jmp_placeholder(&[0xe9]);

    let va_da_acc = a.cur_va();
    for p in [jda_acc1, jda_acc2, jda_acc3, jda_acc4] { a.patch_rel(p, va_da_acc); }
    a.emit(&[0x89, 0x75, 0x2c]); // [ebp+0x2c] = g_all

    let va_da_chosen = a.cur_va(); a.patch_rel(jda_chosen_r, va_da_chosen);
    // For spread_mode == 1, upgrade g_seam to g_all + d if rem_tot * 2 >= M_tot and it fits cleanly!
    a.emit(&[0x83, 0x7d, 0x4c, 0x00]);
    let jdu_skip = a.jmp_placeholder(&[0x0f, 0x84]);
    a.emit(&[0x51, 0x52]); // save m_sl, m_sr
    a.emit(&[0x8b, 0x45, 0x50, 0x2b, 0x45, 0x20]); // W_L - ol
    a.emit(&[0x03, 0x45, 0x54, 0x2b, 0x45, 0x30, 0x48]); // eax = L_tot
    a.emit(&[0x8b, 0x4d, 0x58, 0x03, 0x4d, 0x6c, 0x49]); // ecx = M_tot
    a.emit(&[0x89, 0xca, 0x0f, 0xaf, 0x55, 0x24, 0x29, 0xd0]); // eax = L_tot - M_tot * gmin
    a.emit(&[0x31, 0xd2, 0xf7, 0x75, 0x28]); // eax = T_tot
    a.emit(&[0x31, 0xd2, 0xf7, 0xf1]); // edx = rem_tot
    a.emit(&[0x01, 0xd2, 0x39, 0xca]); // rem_tot * 2 >= M_tot?
    let jdu_no1 = a.jmp_placeholder(&[0x0f, 0x8c]);
    a.emit(&[0x8b, 0x75, 0x2c, 0x03, 0x75, 0x28]); // esi = g2 = g_all + d
    // rem_l2 = (W_L - 1 - ol) - (N_L - 1) * g_all -> ecx
    a.emit(&[0x8b, 0x45, 0x58, 0x48, 0x0f, 0xaf, 0x45, 0x2c]);
    a.emit(&[0x8b, 0x4d, 0x50, 0x49, 0x2b, 0x4d, 0x20, 0x29, 0xc1]);
    let jdu_no2 = a.jmp_placeholder(&[0x0f, 0x88]);
    // rem_r2 = (W_R - 1 - or_) - (N_R - 1) * g_all -> edx
    a.emit(&[0x8b, 0x45, 0x6c, 0x48, 0x0f, 0xaf, 0x45, 0x2c]);
    a.emit(&[0x8b, 0x55, 0x54, 0x4a, 0x2b, 0x55, 0x30, 0x29, 0xc2]);
    let jdu_no3 = a.jmp_placeholder(&[0x0f, 0x88]);
    a.emit(&[0x8d, 0x04, 0x11, 0x8d, 0x7e, 0xff, 0x39, 0xf8]); // rem_l2 + rem_r2 >= g2 - 1?
    let jdu_no4 = a.jmp_placeholder(&[0x0f, 0x8c]);
    // Centered split for g2 -> replace saved (m_sl, m_sr)
    a.emit(&[0x83, 0xc4, 0x08]); // drop old m_sl, m_sr
    a.emit(&[0x89, 0xf8, 0x29, 0xd0, 0x85, 0xc0]);
    let jdu_lo0 = a.jmp_placeholder(&[0x0f, 0x8d]);
    a.emit(&[0x31, 0xc0]);
    let va_du_lo0 = a.cur_va(); a.patch_rel(jdu_lo0, va_du_lo0);
    a.emit(&[0x50]); // push lo_s
    a.emit(&[0x39, 0xcf]);
    let jdu_hi0 = a.jmp_placeholder(&[0x0f, 0x8e]);
    a.emit(&[0x89, 0xc8]);
    let jdu_hi1 = a.jmp_placeholder(&[0xe9]);
    let va_du_hi0 = a.cur_va(); a.patch_rel(jdu_hi0, va_du_hi0);
    a.emit(&[0x89, 0xf8]);
    let va_du_hi1 = a.cur_va(); a.patch_rel(jdu_hi1, va_du_hi1);
    a.emit(&[0x5a]); // edx = lo_s
    a.emit(&[0x89, 0xf9, 0xd1, 0xe9, 0x39, 0xd1]);
    let jdu_c1 = a.jmp_placeholder(&[0x0f, 0x8d]);
    a.emit(&[0x89, 0xd1]);
    let va_du_c1 = a.cur_va(); a.patch_rel(jdu_c1, va_du_c1);
    a.emit(&[0x39, 0xc1]);
    let jdu_c2 = a.jmp_placeholder(&[0x0f, 0x8e]);
    a.emit(&[0x89, 0xc1]);
    let va_du_c2 = a.cur_va(); a.patch_rel(jdu_c2, va_du_c2);
    a.emit(&[0x89, 0xfa, 0x29, 0xca]); // edx = m_sr = (g2 - 1) - m_sl
    let jdu_done = a.jmp_placeholder(&[0xe9]);
    let va_du_no = a.cur_va();
    for p in [jdu_no1, jdu_no2, jdu_no3, jdu_no4] { a.patch_rel(p, va_du_no); }
    a.emit(&[0x5a, 0x59]); // restore edx=m_sr, ecx=m_sl
    let va_du_done = a.cur_va();
    a.patch_rel(jdu_skip, va_du_done);
    a.patch_rel(jdu_done, va_du_done);
    let jda_map = a.jmp_placeholder(&[0xe9]);

    let va_da_force = a.cur_va(); a.patch_rel(jda_force_go, va_da_force);
    a.emit(&[0xc7, 0x45, 0x20, 0x00, 0x00, 0x00, 0x00, 0xc7, 0x45, 0x30, 0x00, 0x00, 0x00, 0x00]);
    a.emit(&[0xc7, 0x45, 0x2c, 0x01, 0x00, 0x00, 0x00]);
    let jda_ready_f = a.jmp_placeholder(&[0xe9]);

    let va_da_map = a.cur_va(); a.patch_rel(jda_map, va_da_map);
    a.emit(&[0x83, 0x7d, 0x00, 0x00]); // is_right?
    let jda_mr = a.jmp_placeholder(&[0x0f, 0x85]);
    a.emit(&[0x89, 0x4d, 0x30]); // Left: m_lo stays ol, m_hi = m_sl
    let jda_md = a.jmp_placeholder(&[0xe9]);
    let va_da_mr = a.cur_va(); a.patch_rel(jda_mr, va_da_mr);
    a.emit(&[0x89, 0x55, 0x20]); // Right: m_lo = m_sr, m_hi stays or_
    let va_da_md = a.cur_va();
    a.patch_rel(jda_md, va_da_md);
    a.patch_rel(jda_ready_f, va_da_md);
    let jsp_have_bounds = a.jmp_placeholder(&[0xe9]);

    // ── Single-sided fallback margins: (ml, mr) -> (2, 2) [if has_custom] -> (0, 0) ──
    let va_sp_single_att = a.cur_va();
    a.patch_rel(jsp_single_att, va_sp_single_att);
    a.emit(&[0x8b, 0x45, 0x34]); // att
    a.emit(&[0x85, 0xc0]);
    let jsa_0 = a.jmp_placeholder(&[0x0f, 0x84]);
    a.emit(&[0x83, 0xf8, 0x01]);
    let jsa_1 = a.jmp_placeholder(&[0x0f, 0x84]);
    a.emit(&[0xc7, 0x45, 0x20, 0x00, 0x00, 0x00, 0x00, 0xc7, 0x45, 0x30, 0x00, 0x00, 0x00, 0x00]);
    let jsa_ok3 = a.jmp_placeholder(&[0xe9]);
    let va_sa_0 = a.cur_va(); a.patch_rel(jsa_0, va_sa_0);
    a.emit(&[0x8b, 0x4d, 0x40, 0x89, 0x4d, 0x20, 0x8b, 0x4d, 0x44, 0x89, 0x4d, 0x30]);
    let jsa_ok1 = a.jmp_placeholder(&[0xe9]);
    let va_sa_1 = a.cur_va(); a.patch_rel(jsa_1, va_sa_1);
    a.emit(&[0xc7, 0x45, 0x20, 0x02, 0x00, 0x00, 0x00, 0xc7, 0x45, 0x30, 0x02, 0x00, 0x00, 0x00]);
    let va_sa_ok = a.cur_va();
    a.patch_rel(jsa_ok1, va_sa_ok);
    a.patch_rel(jsa_ok3, va_sa_ok);
    // Compute L = (E - m_hi) - (S + m_lo); check L >= (N - 1) * gmin
    a.emit(&[0x8b, 0x45, 0x0c, 0x03, 0x45, 0x20]); // lo = S + m_lo
    a.emit(&[0x8b, 0x4d, 0x10, 0x2b, 0x4d, 0x30]); // hi = E - m_hi
    a.emit(&[0x29, 0xc1]); // ecx = L = hi - lo
    a.emit(&[0x8b, 0x45, 0x18, 0x48, 0x0f, 0xaf, 0x45, 0x24]); // eax = (N - 1) * gmin
    a.emit(&[0x39, 0xc1]); // cmp L, (N - 1) * gmin
    let jsa_fit = a.jmp_placeholder(&[0x0f, 0x8d]);
    a.emit(&[0x83, 0x7d, 0x34, 0x02]); // att < 2?
    let jsa_adv = a.jmp_placeholder(&[0x0f, 0x8c]);
    a.emit(&[0x83, 0x7d, 0x24, 0x01]); // already Auto?
    let jsa_fit_f = a.jmp_placeholder(&[0x0f, 0x8e]);
    a.emit(&[0xc7, 0x45, 0x24, 0x01, 0x00, 0x00, 0x00, 0xc7, 0x45, 0x28, 0x01, 0x00, 0x00, 0x00]);
    a.emit(&[0xc7, 0x45, 0x34, 0x00, 0x00, 0x00, 0x00]);
    a.jmp_abs(va_sp_single_att);
    let va_sa_adv = a.cur_va(); a.patch_rel(jsa_adv, va_sa_adv);
    a.emit(&[0x83, 0x7d, 0x34, 0x00]); // att == 0 && !has_custom -> jump straight to att = 2
    let jsa_inc1 = a.jmp_placeholder(&[0x0f, 0x85]);
    a.emit(&[0x83, 0x7d, 0x48, 0x00]);
    let jsa_inc2 = a.jmp_placeholder(&[0x0f, 0x85]);
    a.emit(&[0xc7, 0x45, 0x34, 0x02, 0x00, 0x00, 0x00]);
    a.jmp_abs(va_sp_single_att);
    let va_sa_inc = a.cur_va();
    a.patch_rel(jsa_inc1, va_sa_inc);
    a.patch_rel(jsa_inc2, va_sa_inc);
    a.emit(&[0xff, 0x45, 0x34]);
    a.jmp_abs(va_sp_single_att);

    // ── Common interval-multiple placement using [ebp+0x20]=m_lo, [ebp+0x30]=m_hi, [ebp+0x24]=gmin, [ebp+0x28]=d ──
    let va_sp_have_bounds = a.cur_va();
    a.patch_rel(jsp_have_bounds, va_sp_have_bounds);
    a.patch_rel(jsa_fit, va_sp_have_bounds);
    a.patch_rel(jsa_fit_f, va_sp_have_bounds);
    a.emit(&[0x8b, 0x45, 0x0c, 0x03, 0x45, 0x20, 0x89, 0x45, 0x50]); // lo = S + m_lo -> [ebp+0x50]
    a.emit(&[0x8b, 0x4d, 0x10, 0x2b, 0x4d, 0x30, 0x89, 0x4d, 0x54]); // hi = E - m_hi -> [ebp+0x54]
    a.emit(&[0x29, 0xc1, 0x89, 0x4d, 0x58]); // L = hi - lo -> [ebp+0x58]

    // N == 1 special case
    a.emit(&[0x83, 0x7d, 0x18, 0x01]); // cmp N, 1
    let jpl_ngt1 = a.jmp_placeholder(&[0x0f, 0x85]);
    a.emit(&[0x83, 0x7d, 0x3c, 0x00]); // full_span?
    let jpl_n1_fs = a.jmp_placeholder(&[0x0f, 0x85]);
    a.emit(&[0x83, 0x7d, 0x00, 0x00]); // dual-sided: Left->hi, Right->lo (preserves seam = m_sl+m_sr+1!)
    let jpl_n1_r = a.jmp_placeholder(&[0x0f, 0x85]);
    a.emit(&[0x8b, 0x4d, 0x54]); // ecx = hi
    let jpl_n1_d1 = a.jmp_placeholder(&[0xe9]);
    let va_n1_r = a.cur_va(); a.patch_rel(jpl_n1_r, va_n1_r);
    a.emit(&[0x8b, 0x4d, 0x50]); // ecx = lo
    let jpl_n1_d2 = a.jmp_placeholder(&[0xe9]);
    let va_n1_fs = a.cur_va(); a.patch_rel(jpl_n1_fs, va_n1_fs);
    a.emit(&[0x8b, 0x4d, 0x50, 0x03, 0x4d, 0x54, 0xd1, 0xf9]); // ecx = (lo + hi) >> 1 (signed sar)
    let jpl_n1_d3 = a.jmp_placeholder(&[0xe9]);

    let va_pl_ngt1 = a.cur_va(); a.patch_rel(jpl_ngt1, va_pl_ngt1);
    a.emit(&[0x8b, 0x75, 0x18, 0x4e]); // esi = M = N - 1 (>= 1)
    a.emit(&[0x8b, 0x4d, 0x58]); // ecx = L
    a.emit(&[0x85, 0xc9]); // L <= 0 -> pack at anchor
    let jpl_l0 = a.jmp_placeholder(&[0x0f, 0x8e]);
    a.emit(&[0x89, 0xf0, 0x0f, 0xaf, 0x45, 0x24]); // eax = M * gmin
    a.emit(&[0x39, 0xc1]); // cmp L, M * gmin
    let jpl_fits_ok = a.jmp_placeholder(&[0x0f, 0x8d]);
    // Safety net for rare dual-sided mismatch: drop to Auto (gmin=1, d=1) keeping seam margins
    a.emit(&[0xc7, 0x45, 0x24, 0x01, 0x00, 0x00, 0x00, 0xc7, 0x45, 0x28, 0x01, 0x00, 0x00, 0x00]);
    a.emit(&[0x39, 0xf1]); // cmp L, M
    let jpl_fits_auto = a.jmp_placeholder(&[0x0f, 0x8d]);
    // Ultra-narrow (L < M): off = min(j, L)
    a.emit(&[0x8b, 0x45, 0x1c, 0x39, 0xc8]); // cmp j, L
    let jpl_min_j = a.jmp_placeholder(&[0x0f, 0x8e]);
    a.emit(&[0x89, 0xc8]); // eax = L
    let va_min_j = a.cur_va(); a.patch_rel(jpl_min_j, va_min_j);
    let jpl_have_off1 = a.jmp_placeholder(&[0xe9]);

    let va_pl_l0 = a.cur_va(); a.patch_rel(jpl_l0, va_pl_l0);
    a.emit(&[0x31, 0xc0]); // off = 0
    let jpl_have_off2 = a.jmp_placeholder(&[0xe9]);

    // extra = L - M * gmin; T = extra / d; q_base = T / M; rem = T % M; g_base = gmin + q_base * d
    let va_pl_calc = a.cur_va();
    a.patch_rel(jpl_fits_ok, va_pl_calc);
    a.patch_rel(jpl_fits_auto, va_pl_calc);
    a.emit(&[0x89, 0xf0, 0x0f, 0xaf, 0x45, 0x24]); // eax = M * gmin
    a.emit(&[0x8b, 0x4d, 0x58, 0x29, 0xc1]); // ecx = extra = L - M * gmin (>= 0)
    a.emit(&[0x89, 0xc8, 0x31, 0xd2, 0xf7, 0x75, 0x28]); // eax = T = extra / d
    a.emit(&[0x31, 0xd2, 0xf7, 0xf6]); // eax = q_base, edx = rem
    a.emit(&[0x0f, 0xaf, 0x45, 0x28, 0x03, 0x45, 0x24]); // eax = g_base = gmin + q_base * d
    a.emit(&[0x89, 0xc3]); // save g_base in ebx (no longer need caller_ebp!)
    a.emit(&[0x89, 0xd7]); // save rem in edi

    // spread_mode == 0 (constant step) vs 1 (proportional fill)
    a.emit(&[0x83, 0x7d, 0x4c, 0x00]);
    let jpl_uni = a.jmp_placeholder(&[0x0f, 0x84]);
    // spread_mode == 1:
    // used = M * g_base + rem * d; leftover = L - used; pad_lo = full_span ? (leftover >> 1) : 0
    a.emit(&[0x89, 0xf0, 0x0f, 0xaf, 0xc3]); // M * g_base
    a.emit(&[0x89, 0xf9, 0x0f, 0xaf, 0x4d, 0x28]); // rem * d
    a.emit(&[0x01, 0xc8]); // used
    a.emit(&[0x8b, 0x4d, 0x58, 0x29, 0xc1]); // ecx = leftover
    a.emit(&[0x83, 0x7d, 0x3c, 0x00]); // full_span?
    let jpl_p1_fs = a.jmp_placeholder(&[0x0f, 0x85]);
    a.emit(&[0x31, 0xc9]); // pad_lo = 0
    let jpl_p1_d = a.jmp_placeholder(&[0xe9]);
    let va_p1_fs = a.cur_va(); a.patch_rel(jpl_p1_fs, va_p1_fs);
    a.emit(&[0xd1, 0xe9]); // pad_lo = leftover >> 1
    let va_p1_d = a.cur_va(); a.patch_rel(jpl_p1_d, va_p1_d);
    // ec = (2 * j * rem + M) / (2 * M)
    a.emit(&[0x8b, 0x45, 0x1c, 0x01, 0xc0, 0x0f, 0xaf, 0xc7, 0x01, 0xf0]); // eax = 2*j*rem + M
    a.emit(&[0x51]); // save pad_lo
    a.emit(&[0x8d, 0x0c, 0x36, 0x31, 0xd2, 0xf7, 0xf1]); // ecx = 2*M; eax = ec
    a.emit(&[0x0f, 0xaf, 0x45, 0x28]); // eax = ec * d
    a.emit(&[0x59]); // restore pad_lo
    a.emit(&[0x0f, 0xaf, 0x5d, 0x1c]); // ebx = j * g_base
    a.emit(&[0x01, 0xd8, 0x01, 0xc8]); // eax = j * g_base + ec * d + pad_lo
    let jpl_have_off3 = a.jmp_placeholder(&[0xe9]);

    // spread_mode == 0 (constant uniform gap g_base, capped at g_all on dual-sided so seam == sides):
    let va_pl_uni = a.cur_va(); a.patch_rel(jpl_uni, va_pl_uni);
    a.emit(&[0x83, 0x7d, 0x3c, 0x00]); // full_span?
    let jpl_ucap = a.jmp_placeholder(&[0x0f, 0x85]);
    a.emit(&[0x83, 0x7d, 0x2c, 0x00]); // g_all > 0?
    let jpl_ucap2 = a.jmp_placeholder(&[0x0f, 0x8e]);
    a.emit(&[0x3b, 0x5d, 0x2c]); // cmp g_base, g_all
    let jpl_ucap3 = a.jmp_placeholder(&[0x0f, 0x8e]);
    a.emit(&[0x8b, 0x5d, 0x2c]); // g_base = g_all
    let va_pl_ucap = a.cur_va();
    a.patch_rel(jpl_ucap, va_pl_ucap);
    a.patch_rel(jpl_ucap2, va_pl_ucap);
    a.patch_rel(jpl_ucap3, va_pl_ucap);
    a.emit(&[0x89, 0xf0, 0x0f, 0xaf, 0xc3]); // eax = M * g_base (used)
    a.emit(&[0x8b, 0x4d, 0x58, 0x29, 0xc1]); // ecx = leftover = L - used
    a.emit(&[0x83, 0x7d, 0x3c, 0x00]); // full_span?
    let jpl_u_fs = a.jmp_placeholder(&[0x0f, 0x85]);
    a.emit(&[0x31, 0xc9]); // pad_lo = 0
    let jpl_u_d = a.jmp_placeholder(&[0xe9]);
    let va_u_fs = a.cur_va(); a.patch_rel(jpl_u_fs, va_u_fs);
    a.emit(&[0xd1, 0xe9]); // pad_lo = leftover >> 1
    let va_u_d = a.cur_va(); a.patch_rel(jpl_u_d, va_u_d);
    a.emit(&[0x8b, 0x45, 0x1c, 0x0f, 0xaf, 0xc3, 0x01, 0xc8]); // eax = j * g_base + pad_lo

    // Apply direction (Left: hi - off, Right: lo + off)
    let va_pl_have_off = a.cur_va();
    a.patch_rel(jpl_have_off1, va_pl_have_off);
    a.patch_rel(jpl_have_off2, va_pl_have_off);
    a.patch_rel(jpl_have_off3, va_pl_have_off);
    a.emit(&[0x83, 0x7d, 0x00, 0x00]); // is_right?
    let jsp_pr = a.jmp_placeholder(&[0x0f, 0x85]);
    a.emit(&[0x8b, 0x4d, 0x54, 0x29, 0xc1]); // Left: ecx = hi - off
    let jsp_as = a.jmp_placeholder(&[0xe9]);
    let va_sp_pr = a.cur_va(); a.patch_rel(jsp_pr, va_sp_pr);
    a.emit(&[0x8b, 0x4d, 0x50, 0x01, 0xc1]); // Right: ecx = lo + off

    // Apply shift and clamp to [S, E]
    let va_sp_as = a.cur_va();
    a.patch_rel(jsp_as, va_sp_as);
    a.patch_rel(jpl_n1_d1, va_sp_as);
    a.patch_rel(jpl_n1_d2, va_sp_as);
    a.patch_rel(jpl_n1_d3, va_sp_as);
    a.emit(&[0x03, 0x4d, 0x08]); // add ecx, [ebp+0x08] (shift)
    a.emit(&[0x8b, 0x45, 0x0c, 0x39, 0xc1]); // cmp ecx, S
    let jsp_c1 = a.jmp_placeholder(&[0x0f, 0x8d]);
    a.emit(&[0x89, 0xc1]);
    let va_sp_c1 = a.cur_va(); a.patch_rel(jsp_c1, va_sp_c1);
    a.emit(&[0x8b, 0x45, 0x10, 0x39, 0xc1]); // cmp ecx, E
    let jsp_c2 = a.jmp_placeholder(&[0x0f, 0x8e]);
    a.emit(&[0x89, 0xc1]);
    let va_sp_c2 = a.cur_va(); a.patch_rel(jsp_c2, va_sp_c2);
    a.emit(&[0x89, 0xc8]); // eax = ecx
    let jsp_epi1 = a.jmp_placeholder(&[0xe9]);

    let va_sp_rets = a.cur_va();
    a.patch_rel(jsp_rets1, va_sp_rets);
    a.patch_rel(jsp_rets2, va_sp_rets);
    a.emit(&[0x8b, 0x45, 0x0c]); // mov eax, S

    let va_sp_epi = a.cur_va();
    a.patch_rel(jsp_epi1, va_sp_epi);
    a.emit(&[0x81, 0xc4]); a.emit_u32(0x80); // add esp, 128
    a.emit(&[0x5d, 0x5f, 0x5e, 0x5a, 0x59, 0x5b, 0xc3]); // pop ebp, edi, esi, edx, ecx, ebx; ret

    // ── par_hook_l & par_hook_r (equal-spread engine when checked; clean fallback when unchecked) ──
    let mut emit_par_hook = |is_right: u8,
                             orig_je_va: u32,
                             cont_va: u32,
                             done_va: u32|
     -> u32 {
        let entry = a.cur_va();
        if is_right == 0 {
            a.emit(&[0x89, 0x95]); // mov [ebp - 0x6060], edx
            a.emit_i32(-0x6060);
        } else {
            a.emit(&[0x89, 0x95]); // mov [ebp - 0x6060], edx
            a.emit_i32(-0x6060);
            a.emit(&[0x89, 0x8d]); // mov [ebp - 0x6064], ecx
            a.emit_i32(-0x6064);
        }
        a.emit(&[0x52, 0x89, 0xe8, 0xb2, is_right]); // push edx; mov eax, ebp; mov dl, is_right
        a.call_abs(va_fetch);
        a.emit(&[0x84, 0xc0]); // test al, al
        let j_orig_pop = a.jmp_placeholder(&[0x0f, 0x84]); // jz .orig_pop
        // Decode v = al - 10 -> q1 = al, s_idx = ah
        // Pass cl = (center_out << 7) | (rack_idx << 4) | mult, ch = shift into compute_spread_pos:
        //   center_out = 1 (`Eşit şekilde yay` checked): proportional fill using g_base & g_base + d
        //   center_out = 0 (`Eşit şekilde yay` unchecked): constant repeat gap g_base (leftover to outer edges)
        // Untouched Stoll lines (0 / 1) already exited via j_orig_pop above.
        a.emit(&[0x2c, 10, 0x0f, 0xb6, 0xc0, 0x51, 0xb1, 7, 0xf6, 0xf1]); // push ecx; mov cl,7; div cl
        a.emit(&[0x0f, 0xb6, 0xd4, 0x83, 0xea, 0x03]); // movzx edx, ah; sub edx, 3 (dl = shift)
        a.emit(&[0x88, 0xc1, 0x80, 0xe1, 0x01, 0xc0, 0xe1, 0x07]); // cl = (q1 & 1) << 7
        a.emit(&[0x88, 0xc4, 0xc0, 0xec, 0x03, 0x80, 0xe4, 0x03, 0xc0, 0xe4, 0x04, 0x08, 0xe1]); // cl |= ((q1 >> 3) & 3) << 4
        a.emit(&[0xd0, 0xe8, 0x24, 0x03, 0x08, 0xc1]); // al = (q1 >> 1) & 3 (mult); cl |= al
        a.emit(&[0x88, 0xd5]); // mov ch, dl (shift)
        a.emit(&[0x89, 0xe8, 0xb2, is_right]); // mov eax, ebp; mov dl, is_right
        a.call_abs(va_spread_pos);
        a.emit(&[0x83, 0xc4, 0x04]); // add esp, 4 (drop saved orig_ecx)
        a.emit(&[0x89, 0xc1]); // mov ecx, eax
        a.emit(&[0x89, 0x8d]); // mov [ebp - 0x6064], ecx
        a.emit_i32(-0x6064);
        a.emit(&[0x5a]); // pop edx (restore orig_edx)
        a.jmp_abs(done_va);

        let va_orig = a.cur_va();
        a.patch_rel(j_orig_pop, va_orig);
        a.emit(&[0x5a]); // pop edx
        a.emit(&[0x80, 0xbd]); // cmp byte ptr [ebp - 0x60e8], 0
        a.emit_i32(-0x60e8);
        a.emit(&[0x00]);
        let j_oje = a.jmp_placeholder(&[0x0f, 0x84]);
        a.patch_rel(j_oje, orig_je_va);
        a.jmp_abs(cont_va);
        entry
    };
    let va_par_l = emit_par_hook(0, L_PAR_ORIG_JE, L_PAR_CONT, L_PAR_DONE);
    let va_par_r = emit_par_hook(1, R_PAR_ORIG_JE, R_PAR_CONT, R_PAR_DONE);

    // ── mdv_width_hook_l & mdv_width_hook_r ──
    // Prevents M3_KAW_FairIsleMdvAnalyzer+4 from halving single-sided doubling coverage (e.g.
    // 110 -> 55 in `tektarafdabling`) when `Eşit şekilde yay` is enabled and the opposite half
    // has NO active doubling and there is no neckline/hole separating the halves.
    // ── mdv_width_hook_l & mdv_width_hook_r ──
    // M3_KAW_FairIsleMdvAnalyzer+4 splits every piece into two contiguous half segments:
    //   Left half = seg 0 (or 2), Right half = seg 1 (or 3) (e.g. 125..179 and 180..234).
    // When `Eşit şekilde yay` is enabled on a single-sided doubling line and the contiguous
    // sibling segment has NO active doubling on the opposite side (nor on the same side),
    // expand W_out directly to cover both halves (e.g. 55 -> 110) so the doubling icons
    // spread symmetrically across the entire piece width using the active side's own color!
    //
    // Helper: is_opp_fi_active_seg(esi = seg_idx, dl = is_right, ebp = caller_ebp) -> al = 0 / 1
    // Checks whether the opposite side (`0x10` for Left, `0x0c` for Right) has `is_fi != 0`
    // AND non-zero `dx` in segment `esi`. Preserves ebx, ecx, edx, esi, edi, ebp.
    let va_opp_fi_seg = a.cur_va();
    a.emit(&[0x53, 0x51, 0x52, 0x56, 0x57]); // push ebx, ecx, edx, esi, edi
    a.emit(&[0x88, 0xd3]); // mov bl, dl (is_right)
    a.emit(&[0x8b, 0x85]); a.emit_i32(-0x148); // mov eax, [ebp - 0x148] (this)
    a.emit(&[0x8b, 0x8d]); a.emit_i32(-0x138); // mov ecx, [ebp - 0x138] (layer)
    a.emit(&[0x84, 0xdb]); // test bl, bl
    let jo_l = a.jmp_placeholder(&[0x0f, 0x85]);
    a.emit(&[0x8b, 0x40, 0x10]); // Left checks Right matrix [this + 0x10]
    let jo_h = a.jmp_placeholder(&[0xe9]);
    let va_jo_l = a.cur_va();
    a.patch_rel(jo_l, va_jo_l);
    a.emit(&[0x8b, 0x40, 0x0c]); // Right checks Left matrix [this + 0x0c]
    let va_jo_h = a.cur_va();
    a.patch_rel(jo_h, va_jo_h);
    a.emit(&[0x85, 0xc0]);
    let jo_z1 = a.jmp_placeholder(&[0x0f, 0x84]);
    a.emit(&[0x8b, 0x04, 0x88]); // [matrix + layer*4]
    a.emit(&[0x85, 0xc0]);
    let jo_z2 = a.jmp_placeholder(&[0x0f, 0x84]);
    a.emit(&[0x0f, 0xb7, 0x3c, 0xb0]); // movzx edi, word ptr [eax + esi*4] (edge_idx_opp)
    a.emit(&[0x85, 0xff]);
    let jo_z3 = a.jmp_placeholder(&[0x0f, 0x84]);
    // GetGroupID(edge_idx_opp, &gid)
    a.emit(&[0x6a, 0x00, 0x89, 0xe0, 0x50, 0x57]);
    a.emit(&[0x8b, 0x8d]); a.emit_i32(-0x154);
    a.emit(&[0xff, 0x95]); a.emit_i32(-0x160);
    a.emit(&[0x5f]); // pop edi (gid)
    a.emit(&[0x84, 0xc0]);
    let jo_z4 = a.jmp_placeholder(&[0x0f, 0x84]);
    // GetIsFairIsle(gid, &is_fi)
    a.emit(&[0x6a, 0x00, 0x89, 0xe0, 0x50, 0x57]);
    a.emit(&[0x8b, 0x8d]); a.emit_i32(-0x154);
    a.emit(&[0xff, 0x95]); a.emit_i32(-0x164);
    a.emit(&[0x58]); // pop eax (al = is_fi)
    a.emit(&[0x84, 0xc0]);
    let jo_z5 = a.jmp_placeholder(&[0x0f, 0x84]);
    // Check non-zero dx on the opposite side in segment `esi`
    a.emit(&[0x84, 0xdb]); // test bl, bl
    let jo_dx_l = a.jmp_placeholder(&[0x0f, 0x85]);
    // Right dx: [ebp + esi*4 - 0xd0] <= [ebp + esi*4 - 0xa0] && E_R ([ebp + esi*4 - 0x70]) > [ebp + esi*4 - 0xa0]
    a.emit(&[0x8b, 0x84, 0xb5]); a.emit_i32(-0xa0);
    a.emit(&[0x39, 0x84, 0xb5]); a.emit_i32(-0xd0);
    let jo_z6 = a.jmp_placeholder(&[0x0f, 0x8f]);
    a.emit(&[0x39, 0x84, 0xb5]); a.emit_i32(-0x70);
    let jo_z7 = a.jmp_placeholder(&[0x0f, 0x8e]);
    let jo_ret1_a = a.jmp_placeholder(&[0xe9]);
    let va_jo_dx_l = a.cur_va();
    a.patch_rel(jo_dx_l, va_jo_dx_l);
    // Left dx: [ebp + esi*4 - 0xd0] <= [ebp + esi*4 - 0xa0] && [ebp + esi*4 - 0xd0] > S_L ([ebp + esi*4 - 0x40])
    a.emit(&[0x8b, 0x84, 0xb5]); a.emit_i32(-0xd0);
    a.emit(&[0x3b, 0x84, 0xb5]); a.emit_i32(-0xa0);
    let jo_z8 = a.jmp_placeholder(&[0x0f, 0x8f]);
    a.emit(&[0x3b, 0x84, 0xb5]); a.emit_i32(-0x40);
    let jo_z9 = a.jmp_placeholder(&[0x0f, 0x8e]);
    let va_jo_ret1 = a.cur_va();
    a.patch_rel(jo_ret1_a, va_jo_ret1);
    a.emit(&[0xb8, 0x01, 0x00, 0x00, 0x00]); // eax = 1 (active)
    let jo_done = a.jmp_placeholder(&[0xe9]);
    let va_jo_z = a.cur_va();
    for p in [jo_z1, jo_z2, jo_z3, jo_z4, jo_z5, jo_z6, jo_z7, jo_z8, jo_z9] {
        a.patch_rel(p, va_jo_z);
    }
    a.emit(&[0x31, 0xc0]); // eax = 0 (inactive)
    let va_jo_done = a.cur_va();
    a.patch_rel(jo_done, va_jo_done);
    a.emit(&[0x5f, 0x5e, 0x5a, 0x59, 0x5b, 0xc3]); // pop edi, esi, edx, ecx, ebx; ret

    let mut emit_mdv_width_hook = |is_right: u8,
                                   cont_va: u32,
                                   full_va: u32,
                                   half_va: u32,
                                   done_va: u32|
     -> u32 {
        let entry = a.cur_va();
        a.emit(&[0x50, 0x51, 0x52, 0x53, 0x56, 0x57]); // push eax, ecx, edx, ebx, esi, edi
        // seg_idx = edx (Left) or ebx (Right) -> put into esi
        if is_right == 0 {
            a.emit(&[0x89, 0xd6]); // mov esi, edx
        } else {
            a.emit(&[0x89, 0xde]); // mov esi, ebx
        }
        // PIC delta: ebx = actual_base
        a.emit(&[0xe8, 0x00, 0x00, 0x00, 0x00]); // call +0
        let va_mpic = a.cur_va();
        a.emit(&[0x5b]); // pop ebx
        a.emit(&[0x81, 0xeb]); // sub ebx, (va_mpic - IMAGE_BASE)
        a.emit_u32(va_mpic - IMAGE_BASE);

        // 1) Check current edge has Doubling Add-on enabled (code 10..=233).
        //    Applies to BOTH proportional spread and constant uniform-step modes!
        //    If not enabled (0 / 1), run Stoll's exact original table/hole check untouched.
        a.emit(&[0x56]); // push esi (save seg_idx)
        a.emit(&[0x8b, 0x85]); a.emit_i32(-0x148); // mov eax, [ebp - 0x148] (MdvAnalyzer*)
        a.emit(&[0x8b, 0x70, 0x44]); // mov esi, [eax + 0x44] (M3_Mdv*)
        a.emit(&[0x8b, 0x7f, 0xf0]); // mov edi, [edi - 0x10] (edge_idx_cur)
        a.call_abs(va_fetch_mdv);
        a.emit(&[0x5e]); // pop esi (restore seg_idx)
        a.emit(&[0x84, 0xc0]); // test al, al
        let j_orig_tbl1 = a.jmp_placeholder(&[0x0f, 0x84]);

        // 2) Check opposite side is NOT active doubling in the current segment `esi`.
        //    In KLPD25 both Left and Right markers stay on the same row in DesignBasic,
        //    so dual-sided sequential doubling naturally stays half-width while single-sided
        //    doubling keeps full width even if the sequential checkbox is ticked.
        a.emit(&[0xb2, is_right]);
        a.call_abs(va_opp_fi_seg);
        a.emit(&[0x84, 0xc0]);
        let j_half_opp = a.jmp_placeholder(&[0x0f, 0x85]);

        // 3) Check sibling half-segment for contiguous single-sided expansion:
        //    - Left:  seg_idx in {0, 2}, sibling = seg_idx + 1 (right half).
        //             Contiguous iff S_sib <= E_sib && S_sib <= E_cur + 1.
        //    - Right: seg_idx in {1, 3}, sibling = seg_idx - 1 (left half).
        //             Contiguous iff S_sib <= E_sib && S_cur <= E_sib + 1.
        a.emit(&[0x83, 0xfe, 0x04]); // cmp esi, 4
        let j_full_nosib1 = a.jmp_placeholder(&[0x0f, 0x83]); // jae (unsigned bounds check)
        if is_right == 0 {
            a.emit(&[0xf7, 0xc6, 0x01, 0x00, 0x00, 0x00]); // test esi, 1
            let j_full_nosib2 = a.jmp_placeholder(&[0x0f, 0x85]);
            a.emit(&[0x8d, 0x7e, 0x01]); // lea edi, [esi + 1] (sibling right half)
            a.emit(&[0x8b, 0x84, 0xbd]); a.emit_i32(-0x40); // mov eax, [ebp + edi*4 - 0x40] (S_sib)
            a.emit(&[0x8b, 0x8c, 0xbd]); a.emit_i32(-0x70); // mov ecx, [ebp + edi*4 - 0x70] (E_sib)
            a.emit(&[0x39, 0xc8]); // cmp eax, ecx (S_sib > E_sib -> empty)
            let j_full_nosib3 = a.jmp_placeholder(&[0x0f, 0x8f]);
            a.emit(&[0x8b, 0x94, 0xb5]); a.emit_i32(-0x70); // mov edx, [ebp + esi*4 - 0x70] (E_cur)
            a.emit(&[0x42]); // inc edx (E_cur + 1)
            a.emit(&[0x39, 0xd0]); // cmp eax, edx (S_sib > E_cur + 1 -> real hole!)
            let j_half_gap = a.jmp_placeholder(&[0x0f, 0x8f]);
            // Verify opposite side is NOT active doubling in sibling segment `edi` either!
            a.emit(&[0x56, 0x89, 0xfe, 0xb2, 0x00]); // push esi; mov esi, edi; mov dl, 0
            a.call_abs(va_opp_fi_seg);
            a.emit(&[0x5e]); // pop esi
            a.emit(&[0x84, 0xc0]);
            let j_full_sib_active = a.jmp_placeholder(&[0x0f, 0x85]);
            // Compute expanded width W_out = E_sib - S_cur + 1 -> write into [orig_edi - 0x18]
            a.emit(&[0x8b, 0x84, 0xbd]); a.emit_i32(-0x70); // mov eax, [ebp + edi*4 - 0x70] (E_sib)
            a.emit(&[0x2b, 0x84, 0xb5]); a.emit_i32(-0x40); // sub eax, [ebp + esi*4 - 0x40] (S_cur)
            a.emit(&[0x40]); // inc eax (W_out)
            a.emit(&[0x8b, 0x14, 0x24]); // mov edx, [esp] (saved orig_edi)
            a.emit(&[0x89, 0x42, 0xe8]); // mov [edx - 0x18], eax
            a.emit(&[0x5f, 0x5e, 0x5b, 0x5a, 0x59, 0x58]); // pop edi, esi, ebx, edx, ecx, eax
            a.jmp_abs(done_va);

            let va_full = a.cur_va();
            for p in [j_full_nosib1, j_full_nosib2, j_full_nosib3, j_full_sib_active] {
                a.patch_rel(p, va_full);
            }
            a.emit(&[0x5f, 0x5e, 0x5b, 0x5a, 0x59, 0x58]);
            a.jmp_abs(full_va);

            let va_orig_tbl = a.cur_va();
            a.patch_rel(j_orig_tbl1, va_orig_tbl);
            a.emit(&[0x80, 0xbc, 0x33]); // cmp byte ptr [ebx + esi + (TBL_FULL_WIDTH_SEGS - IMAGE_BASE)], 0
            a.emit_u32(TBL_FULL_WIDTH_SEGS - IMAGE_BASE);
            a.emit(&[0x00]);
            let j_orig_half = a.jmp_placeholder(&[0x0f, 0x84]);
            a.emit(&[0x5f, 0x5e, 0x5b, 0x5a, 0x59, 0x58]);
            a.jmp_abs(cont_va);

            let va_half = a.cur_va();
            for p in [j_half_opp, j_half_gap, j_orig_half] {
                a.patch_rel(p, va_half);
            }
            a.emit(&[0x5f, 0x5e, 0x5b, 0x5a, 0x59, 0x58]);
            a.jmp_abs(half_va);
        } else {
            a.emit(&[0xf7, 0xc6, 0x01, 0x00, 0x00, 0x00]); // test esi, 1
            let j_full_nosib2 = a.jmp_placeholder(&[0x0f, 0x84]);
            a.emit(&[0x8d, 0x7e, 0xff]); // lea edi, [esi - 1] (sibling left half)
            a.emit(&[0x8b, 0x84, 0xbd]); a.emit_i32(-0x40); // mov eax, [ebp + edi*4 - 0x40] (S_sib)
            a.emit(&[0x8b, 0x8c, 0xbd]); a.emit_i32(-0x70); // mov ecx, [ebp + edi*4 - 0x70] (E_sib)
            a.emit(&[0x39, 0xc8]); // cmp eax, ecx (S_sib > E_sib -> empty)
            let j_full_nosib3 = a.jmp_placeholder(&[0x0f, 0x8f]);
            a.emit(&[0x8b, 0x94, 0xb5]); a.emit_i32(-0x40); // mov edx, [ebp + esi*4 - 0x40] (S_cur)
            a.emit(&[0x41]); // inc ecx (E_sib + 1)
            a.emit(&[0x39, 0xca]); // cmp edx, ecx (S_cur > E_sib + 1 -> real hole!)
            let j_half_gap = a.jmp_placeholder(&[0x0f, 0x8f]);
            // Verify opposite side is NOT active doubling in sibling segment `edi` either!
            a.emit(&[0x56, 0x89, 0xfe, 0xb2, 0x01]); // push esi; mov esi, edi; mov dl, 1
            a.call_abs(va_opp_fi_seg);
            a.emit(&[0x5e]); // pop esi
            a.emit(&[0x84, 0xc0]);
            let j_full_sib_active = a.jmp_placeholder(&[0x0f, 0x85]);
            // Compute expanded width W_out = E_cur - S_sib + 1 -> write into [orig_edi - 0x18]
            a.emit(&[0x8b, 0x94, 0xb5]); a.emit_i32(-0x70); // mov edx, [ebp + esi*4 - 0x70] (E_cur)
            a.emit(&[0x2b, 0x94, 0xbd]); a.emit_i32(-0x40); // sub edx, [ebp + edi*4 - 0x40] (S_sib)
            a.emit(&[0x42]); // inc edx (W_out)
            a.emit(&[0x8b, 0x04, 0x24]); // mov eax, [esp] (saved orig_edi)
            a.emit(&[0x89, 0x50, 0xe8]); // mov [eax - 0x18], edx
            a.emit(&[0x5f, 0x5e, 0x5b, 0x5a, 0x59, 0x58]);
            a.jmp_abs(done_va);

            let va_full = a.cur_va();
            for p in [j_full_nosib1, j_full_nosib2, j_full_nosib3, j_full_sib_active] {
                a.patch_rel(p, va_full);
            }
            a.emit(&[0x5f, 0x5e, 0x5b, 0x5a, 0x59, 0x58]);
            a.jmp_abs(full_va);

            let va_orig_tbl = a.cur_va();
            a.patch_rel(j_orig_tbl1, va_orig_tbl);
            a.emit(&[0x80, 0xbc, 0x33]); // cmp byte ptr [ebx + esi + (TBL_FULL_WIDTH_SEGS - IMAGE_BASE)], 0
            a.emit_u32(TBL_FULL_WIDTH_SEGS - IMAGE_BASE);
            a.emit(&[0x00]);
            let j_orig_half = a.jmp_placeholder(&[0x0f, 0x84]);
            a.emit(&[0x5f, 0x5e, 0x5b, 0x5a, 0x59, 0x58]);
            a.jmp_abs(cont_va);

            let va_half = a.cur_va();
            for p in [j_half_opp, j_half_gap, j_orig_half] {
                a.patch_rel(p, va_half);
            }
            a.emit(&[0x5f, 0x5e, 0x5b, 0x5a, 0x59, 0x58]);
            a.jmp_abs(half_va);
        }

        entry
    };
    let va_mdv_l = emit_mdv_width_hook(
        0,
        MDV_L_WIDTH_CONT,
        MDV_L_WIDTH_FULL,
        MDV_L_WIDTH_HALF,
        MDV_L_WIDTH_DONE,
    );
    let va_mdv_r = emit_mdv_width_hook(
        1,
        MDV_R_WIDTH_CONT,
        MDV_R_WIDTH_FULL,
        MDV_R_WIDTH_HALF,
        MDV_R_WIDTH_DONE,
    );

    // ── Sequential doubling tag hooks at SITE_L_ADD (0x1003_f942) & SITE_R_ADD (0x1004_0304) ──
    // Leaves ALL markers on their original DesignBasic row (works for Boy: 0, 1, 2, ...).
    // Stamps `FairIsleDataType[+0x1e] = 1` (bool, serialized by FairIsle::Store/Load v5 & Clone)
    // when `OffsetX & 0x8000` is set, else `0x00`. `modulearr.dll` (`KLDS06`) detects rows
    // carrying both Left & Right `+0x1e == 1` markers and splits them during F9/F10 explode
    // by inserting 1 empty row immediately above Right.
    let mut emit_add_tag_hook = |is_right: u8, cont_va: u32| -> u32 {
        let entry = a.cur_va();
        a.emit(&[0x50, 0x51, 0x52, 0x53, 0x56, 0x57]); // push eax, ecx, edx, ebx, esi, edi
        // PIC delta: ebx = actual_base
        a.emit(&[0xe8, 0x00, 0x00, 0x00, 0x00]);
        let va_ap = a.cur_va();
        a.emit(&[0x5b]);
        a.emit(&[0x81, 0xeb]); a.emit_u32(va_ap - IMAGE_BASE);
        // Check edge sequential flag (`OffsetX & 0x8000`).
        a.emit(&[0x89, 0xe8, 0xb2, is_right]); // mov eax, ebp; mov dl, is_right
        a.call_abs(va_fetch_margins);
        a.emit(&[0x8b, 0x4c, 0x24, 0x1c]); // mov ecx, [esp + 28] (&FairIsleDataType)
        a.emit(&[0xa9]); a.emit_u32(SEQ_RIGHT_THEN_LEFT_BIT); // test eax, 0x8000
        let j_clr = a.jmp_placeholder(&[0x0f, 0x84]);
        a.emit(&[0xc6, 0x41, 0x1e, SEQ_MARKER_BYTE]); // mov byte ptr [ecx + 0x1e], 1
        let j_call = a.jmp_placeholder(&[0xe9]);
        let va_clr = a.cur_va();
        a.patch_rel(j_clr, va_clr);
        a.emit(&[0xc6, 0x41, 0x1e, 0x00]); // mov byte ptr [ecx + 0x1e], 0
        let va_call = a.cur_va();
        a.patch_rel(j_call, va_call);
        // Call original FairIsle::Add(orig_mdv_row, &data).
        a.emit(&[0xff, 0x74, 0x24, 0x1c]); // push [esp + 28] (&data)
        a.emit(&[0xff, 0x74, 0x24, 0x1c]); // push [esp + 28] (orig_mdv_row, shifted by +4)
        a.emit(&[0x8b, 0x8d]); a.emit_i32(-0x60b4); // mov ecx, [ebp - 0x60b4]
        a.emit(&[0xff, 0x93]); a.emit_u32(IAT_FAIRISLE_ADD - IMAGE_BASE); // callee cleans 8 bytes
        a.emit(&[0x5f, 0x5e, 0x5b, 0x5a, 0x59, 0x58]); // pop edi, esi, ebx, edx, ecx, eax
        a.emit(&[0x83, 0xc4, 0x08]); // add esp, 8 (discard original Add args)
        a.jmp_abs(cont_va);
        entry
    };
    let va_l_add_hook = emit_add_tag_hook(0, L_ADD_CONT);
    let va_l_add2_hook = emit_add_tag_hook(0, L_ADD2_CONT);
    let va_r_add_hook = emit_add_tag_hook(1, R_ADD_CONT);
    let va_r_add2_hook = emit_add_tag_hook(1, R_ADD2_CONT);

    if a.code.len() > CAVE_TOTAL_LEN {
        return Err(format!(
            "Doubling Eklentisi boyut sınırı aşıldı ({} / {CAVE_TOTAL_LEN}).",
            a.code.len()
        ));
    }

    // Append clean 4 KB executable `.klpd` section (zero relocations, zero header collisions).
    let e_lfanew = u32::from_le_bytes(out[0x3c..0x40].try_into().unwrap()) as usize;
    let opt_hdr_size =
        u16::from_le_bytes(out[e_lfanew + 20..e_lfanew + 22].try_into().unwrap()) as usize;
    let new_sec_off = e_lfanew + 24 + opt_hdr_size + (ORIG_NUM_SECTIONS as usize) * 40;
    out[e_lfanew + 6..e_lfanew + 8].copy_from_slice(&(ORIG_NUM_SECTIONS + 1).to_le_bytes());
    out[e_lfanew + 24 + 56..e_lfanew + 24 + 60].copy_from_slice(&NEW_SIZE_OF_IMAGE.to_le_bytes());

    let mut sec = [0u8; 40];
    sec[0..8].copy_from_slice(KLPD_SECTION_NAME);
    sec[8..12].copy_from_slice(&(CAVE_TOTAL_LEN as u32).to_le_bytes()); // VirtualSize
    sec[12..16].copy_from_slice(&CAVE_RVA.to_le_bytes()); // VirtualAddress
    sec[16..20].copy_from_slice(&(CAVE_TOTAL_LEN as u32).to_le_bytes()); // SizeOfRawData
    sec[20..24].copy_from_slice(&(CAVE_RAW_OFF as u32).to_le_bytes()); // PointerToRawData
    sec[36..40].copy_from_slice(&0x6000_0020u32.to_le_bytes()); // CODE | EXECUTE | READ
    out[new_sec_off..new_sec_off + 40].copy_from_slice(&sec);

    let mut sec_data = vec![0u8; CAVE_TOTAL_LEN];
    sec_data[..a.code.len()].copy_from_slice(&a.code);
    out.extend_from_slice(&sec_data);

    write_call_hook(&mut out, SITE_L_COV, va_cov_l);
    write_call_hook(&mut out, SITE_R_COV, va_cov_r);
    write_jmp_hook(&mut out, SITE_L_DIV, SIG_L_DIV.len(), va_div_l);
    write_jmp_hook(&mut out, SITE_R_DIV, SIG_R_DIV.len(), va_div_r);
    write_jmp_hook(&mut out, SITE_L_PAR, SIG_L_PAR.len(), va_par_l);
    write_jmp_hook(&mut out, SITE_R_PAR, SIG_R_PAR.len(), va_par_r);
    write_jmp_hook(&mut out, SITE_MDV_L_WIDTH, SIG_MDV_L_WIDTH.len(), va_mdv_l);
    write_jmp_hook(&mut out, SITE_MDV_R_WIDTH, SIG_MDV_R_WIDTH.len(), va_mdv_r);
    write_jmp_hook(&mut out, SITE_L_ADD, SIG_L_ADD.len(), va_l_add_hook);
    write_jmp_hook(&mut out, SITE_L_ADD2, SIG_L_ADD.len(), va_l_add2_hook);
    write_jmp_hook(&mut out, SITE_R_ADD, SIG_R_ADD.len(), va_r_add_hook);
    write_jmp_hook(&mut out, SITE_R_ADD2, SIG_R_ADD.len(), va_r_add2_hook);

    // Clear base-relocation entries that overlapped any overwritten hook site
    // (0x379d7, 0x37e71, 0x3f944, 0x3f9ca, 0x40306, 0x40380) so ASLR never corrupts `jmp rel32`.
    for (site_va, site_len) in [
        (SITE_L_COV, SIG_L_COV.len()),
        (SITE_R_COV, SIG_R_COV.len()),
        (SITE_L_DIV, SIG_L_DIV.len()),
        (SITE_R_DIV, SIG_R_DIV.len()),
        (SITE_L_PAR, SIG_L_PAR.len()),
        (SITE_R_PAR, SIG_R_PAR.len()),
        (SITE_MDV_L_WIDTH, SIG_MDV_L_WIDTH.len()),
        (SITE_MDV_R_WIDTH, SIG_MDV_R_WIDTH.len()),
        (SITE_L_ADD, SIG_L_ADD.len()),
        (SITE_L_ADD2, SIG_L_ADD.len()),
        (SITE_R_ADD, SIG_R_ADD.len()),
        (SITE_R_ADD2, SIG_R_ADD.len()),
    ] {
        clear_relocs_in_range(&mut out, site_va - IMAGE_BASE, site_len);
    }

    Ok(out)
}

fn friendly_io_err(e: std::io::Error, verb_tr: &str, verb_en: &str) -> String {
    let raw = e.raw_os_error();
    if matches!(raw, Some(5) | Some(32) | Some(33)) {
        return if is_en() {
            "M1plus may be running or administrator permission is required. Please close M1plus and try again.".to_string()
        } else {
            "M1plus şu an açık olabilir veya yönetici izni gerekiyor. Lütfen M1plus'ı kapatıp tekrar deneyin.".to_string()
        };
    }
    if is_en() {
        format!("{verb_en}: {e}")
    } else {
        format!("{verb_tr}: {e}")
    }
}

fn install_doubling_addon_direct_checked(bin_dir: &Path) -> Result<(), (bool, String)> {
    let _guard = addon_io_lock().lock().ok();
    let target = bin_dir.join(TARGET_DLL_NAME);
    let backup = bin_dir.join(BACKUP_DLL_NAME);
    let backup_tmp = bin_dir.join("KAW_Utils_orj.dll.tmp");
    let target_tmp = bin_dir.join("KAW_Utils_new.dll.tmp");
    let _ = std::fs::remove_file(&backup_tmp);
    let _ = std::fs::remove_file(&target_tmp);

    if !target.is_file() {
        return Err((
            false,
            tr_en(
                "M1plus klasörü eksik görünüyor.",
                "M1plus folder appears incomplete.",
            )
            .to_string(),
        ));
    }

    let backup_valid = backup
        .metadata()
        .map(|m| m.is_file() && m.len() > 0)
        .unwrap_or(false);
    if !backup_valid {
        if file_has_any_klpd_marker(&target) {
            return Err((
                false,
                tr_en(
                    "Orijinal yedek bulunamadı; güvenlik nedeniyle işlem durduruldu.",
                    "Original backup not found; aborted for safety.",
                )
                .to_string(),
            ));
        }
        if !is_supported_original_file(&target) {
            return Err((
                false,
                tr_en(
                    "Bu M1plus sürümü M1plus Eklentisi için desteklenmiyor.",
                    "This M1plus version is not supported by the M1plus Add-on.",
                )
                .to_string(),
            ));
        }
        let src_len = std::fs::metadata(&target).map(|m| m.len()).unwrap_or(0);
        // CopyFileW preserves original LastWriteTime/timestamps on the backup file!
        std::fs::copy(&target, &backup_tmp)
            .map_err(|e| addon_err_checked(e, "Yedek oluşturulamadı", "Backup failed"))?;
        if std::fs::metadata(&backup_tmp).map(|m| m.len()).unwrap_or(0) != src_len {
            let _ = std::fs::remove_file(&backup_tmp);
            return Err((
                false,
                tr_en(
                    "Yedek doğrulaması başarısız.",
                    "Backup verification failed.",
                )
                .to_string(),
            ));
        }
        std::fs::rename(&backup_tmp, &backup).map_err(|e| {
            let _ = std::fs::remove_file(&backup_tmp);
            addon_err_checked(e, "Yedek tamamlanamadı", "Backup finalize failed")
        })?;
    }

    let orig_bytes = std::fs::read(&backup)
        .map_err(|e| addon_err_checked(e, "Orijinal yedek okunamadı", "Backup read failed"))?;
    let patched = patch_kaw_utils_bytes(&orig_bytes).map_err(|e| (false, e))?;
    std::fs::write(&target_tmp, &patched)
        .map_err(|e| addon_err_checked(e, "Eklenti yazılamadı", "Write failed"))?;
    if let Err(e) = std::fs::copy(&target_tmp, &target) {
        let _ = std::fs::remove_file(&target_tmp);
        return Err(addon_err_checked(
            e,
            "M1plus Eklentisi etkinleştirilemedi",
            "Could not enable M1plus Add-on",
        ));
    }
    let _ = std::fs::remove_file(&target_tmp);
    if let Err(err) = crate::np_name_addon::install_np_name_addon_direct_checked(bin_dir) {
        // Roll back KAW_Utils.dll so add-on DLLs never stay partially installed
        let _ = std::fs::copy(&backup, &target);
        return Err(err);
    }
    Ok(())
}

pub fn install_doubling_addon_direct(bin_dir: &Path) -> Result<(), String> {
    install_doubling_addon_direct_checked(bin_dir).map_err(|(_, e)| e)
}

fn restore_doubling_addon_direct_checked(bin_dir: &Path) -> Result<(), (bool, String)> {
    let _guard = addon_io_lock().lock().ok();
    let target = bin_dir.join(TARGET_DLL_NAME);
    let backup = bin_dir.join(BACKUP_DLL_NAME);
    if backup.is_file() {
        if let Err(e) = std::fs::copy(&backup, &target) {
            return Err(addon_err_checked(
                e,
                "Orijinal duruma dönülemedi",
                "Could not restore original state",
            ));
        }
    } else if file_has_any_klpd_marker(&target) {
        return Err((
            false,
            tr_en(
                "Orijinal yedek bulunamadı.",
                "Original backup not found.",
            )
            .to_string(),
        ));
    } else if !crate::np_name_addon::has_any_np_name_addon_state(bin_dir) {
        return Err((
            false,
            tr_en(
                "Orijinal yedek bulunamadı.",
                "Original backup not found.",
            )
            .to_string(),
        ));
    }
    crate::np_name_addon::restore_np_name_addon_direct_checked(bin_dir)?;
    let _ = std::fs::remove_file(&backup);
    crate::np_name_addon::cleanup_np_name_addon_backups(bin_dir);
    Ok(())
}

/// Directly restore the untouched original backups in `bin_dir`.
/// Restores all DLLs first, then deletes backup files only after every restore succeeds.
pub fn restore_doubling_addon_direct(bin_dir: &Path) -> Result<(), String> {
    restore_doubling_addon_direct_checked(bin_dir).map_err(|(_, e)| e)
}

/// Restore M1plus Add-on backups ONLY if any add-on marker or backup exists in `bin_dir`.
/// Returns `Ok(())` cleanly when the add-on was never enabled (or already disabled).
pub fn restore_doubling_addon_if_installed(bin_dir: &Path) -> Result<(), String> {
    let target = bin_dir.join(TARGET_DLL_NAME);
    let backup = bin_dir.join(BACKUP_DLL_NAME);
    let any_active = backup.is_file()
        || file_has_any_klpd_marker(&target)
        || crate::np_name_addon::has_any_np_name_addon_state(bin_dir);
    if !any_active {
        return Ok(());
    }
    restore_doubling_addon_direct(bin_dir)
}

/// Enable the M1plus Add-on (tries directly first; falls back to UAC elevation ONLY on permission denied).
pub fn install_doubling_addon(bin_dir: &Path) -> Result<String, String> {
    if crate::m1_integration::is_m1plus_running()
        || crate::m1_integration::is_old_stoll_editor_running()
    {
        return Err(tr_en(
            "M1plus şu an çalışıyor. Lütfen önce M1plus ve eski Kalıp Editörü pencerelerini kapatıp tekrar deneyin.",
            "M1plus is currently running. Please close M1plus and the old Shape Editor first and retry.",
        )
        .to_string());
    }
    match install_doubling_addon_direct_checked(bin_dir) {
        Ok(()) => {
            return Ok(tr_en(
                "M1plus Eklentisi etkinleştirildi.",
                "M1plus Add-on enabled.",
            )
            .to_string());
        }
        Err((false, msg)) => return Err(msg),
        Err((true, _)) => {}
    }
    let args = format!(
        "--doubling-addon-install \"{}\"",
        bin_dir.to_string_lossy().trim_end_matches('\\')
    );
    run_self_elevated(&args)?;
    if file_has_marker(&bin_dir.join(TARGET_DLL_NAME))
        && !crate::np_name_addon::np_name_addon_needs_upgrade(bin_dir)
    {
        Ok(tr_en(
            "M1plus Eklentisi etkinleştirildi.",
            "M1plus Add-on enabled.",
        )
        .to_string())
    } else {
        Err(tr_en(
            "M1plus Eklentisi etkinleştirilemedi. M1plus açıksa kapatıp tekrar deneyin.",
            "Could not enable M1plus Add-on. Close M1plus if open and retry.",
        )
        .to_string())
    }
}

/// Restore the original state (tries directly first; falls back to UAC elevation ONLY on permission denied).
pub fn restore_doubling_addon(bin_dir: &Path) -> Result<String, String> {
    if crate::m1_integration::is_m1plus_running()
        || crate::m1_integration::is_old_stoll_editor_running()
    {
        return Err(tr_en(
            "M1plus şu an çalışıyor. Lütfen önce M1plus ve eski Kalıp Editörü pencerelerini kapatıp tekrar deneyin.",
            "M1plus is currently running. Please close M1plus and the old Shape Editor first and retry.",
        )
        .to_string());
    }
    match restore_doubling_addon_direct_checked(bin_dir) {
        Ok(()) => {
            return Ok(tr_en(
                "M1plus Eklentisi kaldırıldı, orijinal duruma dönüldü.",
                "M1plus Add-on removed, original state restored.",
            )
            .to_string());
        }
        Err((false, msg)) => return Err(msg),
        Err((true, _)) => {}
    }
    let args = format!(
        "--doubling-addon-restore \"{}\"",
        bin_dir.to_string_lossy().trim_end_matches('\\')
    );
    run_self_elevated(&args)?;
    if !file_has_any_klpd_marker(&bin_dir.join(TARGET_DLL_NAME))
        && !crate::np_name_addon::has_any_np_name_addon_state(bin_dir)
    {
        Ok(tr_en(
            "M1plus Eklentisi kaldırıldı, orijinal duruma dönüldü.",
            "M1plus Add-on removed, original state restored.",
        )
        .to_string())
    } else {
        Err(tr_en(
            "Orijinal duruma dönülemedi. M1plus açıksa kapatıp tekrar deneyin.",
            "Could not restore original state. Close M1plus if open and retry.",
        )
        .to_string())
    }
}

/// Validate that a single doubling (`Reglan M`) line's needle count (`|delta_x|`) is divisible by
/// `2` when 2'li jacquard racking is selected, or by `3` when 3'lü jacquard racking is selected,
/// or by `4` when 4'lü jacquard racking is selected.
pub fn validate_doubling_divisibility_line(
    side_tr: &str,
    side_en: &str,
    line_index: i32,
    line: &crate::model::LineSegment,
) -> Option<String> {
    use crate::model::{DoublingRacking, DoublingSettings, LineFunction};
    let is_narrowing = matches!(
        line.function,
        LineFunction::Narrowing | LineFunction::NarrowingMulti
    );
    if !is_narrowing {
        return None;
    }
    let Some(nr) = line.narrowing.as_ref() else {
        return None;
    };
    let is_doubling = line.function == LineFunction::NarrowingMulti
        || nr.modules.iter().any(|m| m.fair_isle_status != 0);
    if !is_doubling {
        return None;
    }
    let dbl = DoublingSettings::decode_from_stitch_count(nr.stitch_count);
    let dx = if line.curve.is_some() {
        line.stitches.abs()
    } else if line.step_x != 0 {
        line.step_x.abs()
    } else {
        line.stitches.abs()
    };
    let rx = if line.curve.is_none() && line.step_x != 0 {
        line.rest_x.abs()
    } else {
        0
    };
    if dx == 0 && rx == 0 {
        return None;
    }
    let bad_val = match dbl.racking {
        DoublingRacking::Jacquard2 => {
            if dx != 0 && dx % 2 != 0 {
                Some((2, dx))
            } else if rx != 0 && rx % 2 != 0 {
                Some((2, rx))
            } else {
                None
            }
        }
        DoublingRacking::Jacquard3 => {
            if dx != 0 && dx % 3 != 0 {
                Some((3, dx))
            } else if rx != 0 && rx % 3 != 0 {
                Some((3, rx))
            } else {
                None
            }
        }
        DoublingRacking::Jacquard4 => {
            if dx != 0 && dx % 4 != 0 {
                Some((4, dx))
            } else if rx != 0 && rx % 4 != 0 {
                Some((4, rx))
            } else {
                None
            }
        }
        DoublingRacking::Auto1 => None,
    };
    match bad_val {
        Some((2, v)) => Some(if is_en() {
            format!(
                "{side_en} line No: {line_index} — 2-jacquard doubling is selected, but the decrease count ({v}) is odd. Please enter an even number."
            )
        } else {
            format!(
                "{side_tr} çizgi No: {line_index} — 2'li jakar kırmalı doubling seçilmiş ancak eksiltme sayısı ({v}) tek sayı. Lütfen çift sayı girin."
            )
        }),
        Some((3, v)) => Some(if is_en() {
            format!(
                "{side_en} line No: {line_index} — 3-jacquard doubling is selected, but the decrease count ({v}) is not a multiple of 3. Please enter a multiple of 3."
            )
        } else {
            format!(
                "{side_tr} çizgi No: {line_index} — 3'lü jakar kırmalı doubling seçilmiş ancak eksiltme sayısı ({v}) 3'ün katı değil. Lütfen 3'ün katı bir sayı girin."
            )
        }),
        Some((4, v)) => Some(if is_en() {
            format!(
                "{side_en} line No: {line_index} — 4-jacquard doubling is selected, but the decrease count ({v}) is not a multiple of 4. Please enter a multiple of 4."
            )
        } else {
            format!(
                "{side_tr} çizgi No: {line_index} — 4'lü jakar kırmalı doubling seçilmiş ancak eksiltme sayısı ({v}) 4'ün katı değil. Lütfen 4'ün katı bir sayı girin."
            )
        }),
        _ => None,
    }
}

/// Validate all elements and lines in `doc` for 2'li / 3'lü / 4'lü doubling divisibility before saving.
pub fn validate_document_doubling_divisibility(
    doc: &crate::model::FormDocument,
) -> Option<String> {
    for elem in &doc.elements {
        for line in &elem.left_lines {
            if let Some(err) = validate_doubling_divisibility_line("Sol", "Left", line.index, line)
            {
                return Some(err);
            }
        }
        for line in &elem.right_lines {
            if let Some(err) =
                validate_doubling_divisibility_line("Sağ", "Right", line.index, line)
            {
                return Some(err);
            }
        }
    }
    None
}

/// Handle elevated `--doubling-addon-install` / `--doubling-addon-restore` CLI calls.
pub fn try_handle_cli_action() -> Option<i32> {
    let args: Vec<std::ffi::OsString> = std::env::args_os().collect();
    let flag = args.get(1)?.to_str()?;
    match flag {
        "--doubling-addon-install" => {
            let dir = PathBuf::from(args.get(2)?);
            Some(if install_doubling_addon_direct(&dir).is_ok() {
                0
            } else {
                1
            })
        }
        "--doubling-addon-restore" => {
            let dir = PathBuf::from(args.get(2)?);
            Some(if restore_doubling_addon_direct(&dir).is_ok() {
                0
            } else {
                1
            })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_synthetic_supported_dll() -> Vec<u8> {
        let mut buf = vec![0u8; CAVE_RAW_OFF];
        let e_lfanew = 0x100usize;
        buf[0x3c..0x40].copy_from_slice(&(e_lfanew as u32).to_le_bytes());
        buf[e_lfanew + 6..e_lfanew + 8].copy_from_slice(&ORIG_NUM_SECTIONS.to_le_bytes());
        buf[e_lfanew + 20..e_lfanew + 22].copy_from_slice(&0xe0u16.to_le_bytes());
        buf[e_lfanew + 24 + 56..e_lfanew + 24 + 60]
            .copy_from_slice(&ORIG_SIZE_OF_IMAGE.to_le_bytes());
        for (va, sig) in [
            (SITE_L_COV, SIG_L_COV),
            (SITE_R_COV, SIG_R_COV),
            (SITE_L_DIV, SIG_L_DIV),
            (SITE_R_DIV, SIG_R_DIV),
            (SITE_L_MARGIN, SIG_L_MARGIN),
            (SITE_R_MARGIN, SIG_R_MARGIN),
            (SITE_L_PAR, SIG_L_PAR),
            (SITE_R_PAR, SIG_R_PAR),
            (SITE_MDV_L_WIDTH, SIG_MDV_L_WIDTH),
            (SITE_MDV_R_WIDTH, SIG_MDV_R_WIDTH),
            (SITE_L_ADD, SIG_L_ADD),
            (SITE_L_ADD2, SIG_L_ADD),
            (SITE_R_ADD, SIG_R_ADD),
            (SITE_R_ADD2, SIG_R_ADD),
        ] {
            let off = va_to_off(va);
            buf[off..off + sig.len()].copy_from_slice(sig);
        }
        buf
    }

    #[test]
    fn real_kaw_utils_orig_patches_cleanly_in_memory() {
        let p = Path::new(r"C:\Users\gokha\Documents\PlatformIO\kalipeditor\m1_doubling_test_backups\KAW_Utils.dll.orig");
        if !p.is_file() {
            return;
        }
        let orig = std::fs::read(p).unwrap();
        let patched = patch_kaw_utils_bytes(&orig).unwrap();
        if let Some(dump_path) = std::env::var_os("DUMP_KLPD_PATH") {
            let _ = std::fs::write(dump_path, &patched[CAVE_RAW_OFF..CAVE_RAW_OFF + CAVE_TOTAL_LEN]);
        }
        assert_eq!(patched.len(), CAVE_RAW_OFF + CAVE_TOTAL_LEN);
        assert_eq!(&patched[CAVE_RAW_OFF..CAVE_RAW_OFF + 8], MARKER_BYTES);
        let cave_slice = &patched[CAVE_RAW_OFF..CAVE_RAW_OFF + 0x100];
        // Verify fetch_edge_code reads M3_Mdv* directly from [esi - 0x60a4] (8b b6 5c 9f ff ff).
        let mdv_load = [0x8b, 0xb6, 0x5c, 0x9f, 0xff, 0xff];
        assert!(
            cave_slice.windows(mdv_load.len()).any(|w| w == mdv_load),
            "expected mov esi, [esi - 0x60a4] in .klpd section"
        );
        // Verify GetGroupID(edge_index, &group_id) IAT slot (0x100c_2990 - IMAGE_BASE) is referenced.
        let gid_iat_rel = (IAT_GET_GROUP_ID - IMAGE_BASE).to_le_bytes();
        assert!(
            patched[CAVE_RAW_OFF..CAVE_RAW_OFF + CAVE_TOTAL_LEN]
                .windows(4)
                .any(|w| w == gid_iat_rel),
            "expected IAT_GET_GROUP_ID reference in .klpd section"
        );
        // Verify removed IAT_GET_MDV (0x100c_2394 - IMAGE_BASE) is no longer referenced.
        let old_iat_rel = (0x100c_2394u32 - IMAGE_BASE).to_le_bytes();
        assert!(
            !patched[CAVE_RAW_OFF..CAVE_RAW_OFF + CAVE_TOTAL_LEN]
                .windows(4)
                .any(|w| w == old_iat_rel),
            "old IAT_GET_MDV reference should be removed from .klpd section"
        );
        // Verify PIC delta `sub ebx, imm32` subtracts RVA (`0x0012_10xx`), NOT full VA (`0x1012_10xx`).
        let sub_pos = cave_slice
            .windows(3)
            .position(|w| w == [0x5b, 0x81, 0xeb])
            .expect("pop ebx; sub ebx, imm32 not found");
        let imm = u32::from_le_bytes(cave_slice[sub_pos + 3..sub_pos + 7].try_into().unwrap());
        assert!(
            (CAVE_RVA..CAVE_RVA + CAVE_TOTAL_LEN as u32).contains(&imm),
            "PIC delta imm32 should be RVA in .klpd, got 0x{imm:08x}"
        );
        // Verify compute_spread_pos decodes rack_idx into cl bits 4..5 (`c0 e4 04 08 e1`)
        // and encodes KLPD21 interval-multiple table (gmin=3, d=2 for Odd).
        let odd_rule_pat = [0xc7, 0x45, 0x24, 0x03, 0x00, 0x00, 0x00, 0xc7, 0x45, 0x28, 0x02, 0x00, 0x00, 0x00];
        assert!(
            patched[CAVE_RAW_OFF..CAVE_RAW_OFF + CAVE_TOTAL_LEN]
                .windows(odd_rule_pat.len())
                .any(|w| w == odd_rule_pat),
            "expected Odd interval rule (gmin=3, d=2) in .klpd section"
        );
        let rack_bits_pat = [0xc0, 0xec, 0x03, 0x80, 0xe4, 0x03, 0xc0, 0xe4, 0x04, 0x08, 0xe1];
        assert!(
            patched[CAVE_RAW_OFF..CAVE_RAW_OFF + CAVE_TOTAL_LEN]
                .windows(rack_bits_pat.len())
                .any(|w| w == rack_bits_pat),
            "expected rack_idx packing in emit_par_hook"
        );
        // Verify margin merge sites remain 100% original (replaced by equal-spread par hooks).
        assert!(bytes_match_at(&patched, SITE_L_MARGIN, SIG_L_MARGIN));
        assert!(bytes_match_at(&patched, SITE_R_MARGIN, SIG_R_MARGIN));
        // Verify MdvAnalyzer full-width hooks and sequential L_ADD/L_ADD2/R_ADD/R_ADD2 tag hooks are installed cleanly.
        assert!(!bytes_match_at(&patched, SITE_MDV_L_WIDTH, SIG_MDV_L_WIDTH));
        assert!(!bytes_match_at(&patched, SITE_MDV_R_WIDTH, SIG_MDV_R_WIDTH));
        assert!(!bytes_match_at(&patched, SITE_L_ADD, SIG_L_ADD));
        assert!(!bytes_match_at(&patched, SITE_L_ADD2, SIG_L_ADD));
        assert!(!bytes_match_at(&patched, SITE_R_ADD, SIG_R_ADD));
        assert!(!bytes_match_at(&patched, SITE_R_ADD2, SIG_R_ADD));
        // Verify ZERO active base relocations overlap any hook site (ASLR safety!).
        let mut patched_check = patched.clone();
        for (site_va, site_len) in [
            (SITE_L_COV, SIG_L_COV.len()),
            (SITE_R_COV, SIG_R_COV.len()),
            (SITE_L_DIV, SIG_L_DIV.len()),
            (SITE_R_DIV, SIG_R_DIV.len()),
            (SITE_L_PAR, SIG_L_PAR.len()),
            (SITE_R_PAR, SIG_R_PAR.len()),
            (SITE_MDV_L_WIDTH, SIG_MDV_L_WIDTH.len()),
            (SITE_MDV_R_WIDTH, SIG_MDV_R_WIDTH.len()),
            (SITE_L_ADD, SIG_L_ADD.len()),
            (SITE_L_ADD2, SIG_L_ADD.len()),
            (SITE_R_ADD, SIG_R_ADD.len()),
            (SITE_R_ADD2, SIG_R_ADD.len()),
        ] {
            let remaining =
                clear_relocs_in_range(&mut patched_check, site_va - IMAGE_BASE, site_len);
            assert_eq!(
                remaining, 0,
                "active base relocation overlaps hook site 0x{site_va:08x}"
            );
        }
        // Also confirm the original DLL really had the 6 relocs that were safely neutralized.
        let mut orig_check = orig.clone();
        assert_eq!(
            clear_relocs_in_range(
                &mut orig_check,
                SITE_MDV_L_WIDTH - IMAGE_BASE,
                SIG_MDV_L_WIDTH.len()
            ),
            1
        );
        assert_eq!(
            clear_relocs_in_range(
                &mut orig_check,
                SITE_MDV_R_WIDTH - IMAGE_BASE,
                SIG_MDV_R_WIDTH.len()
            ),
            1
        );
        assert_eq!(
            clear_relocs_in_range(&mut orig_check, SITE_L_ADD - IMAGE_BASE, SIG_L_ADD.len()),
            1
        );
        assert_eq!(
            clear_relocs_in_range(&mut orig_check, SITE_L_ADD2 - IMAGE_BASE, SIG_L_ADD.len()),
            1
        );
        assert_eq!(
            clear_relocs_in_range(&mut orig_check, SITE_R_ADD - IMAGE_BASE, SIG_R_ADD.len()),
            1
        );
        assert_eq!(
            clear_relocs_in_range(&mut orig_check, SITE_R_ADD2 - IMAGE_BASE, SIG_R_ADD.len()),
            1
        );
    }

    #[test]
    fn doubling_addon_install_restore_roundtrip_and_preserves_backup() {
        let base = std::env::temp_dir().join(format!(
            "kalip_doubling_addon_test_{}",
            uuid::Uuid::new_v4()
        ));
        let bin_dir = base.join("bin");
        std::fs::create_dir_all(&bin_dir).unwrap();

        let orig = make_synthetic_supported_dll();
        let target = bin_dir.join(TARGET_DLL_NAME);
        let backup = bin_dir.join(BACKUP_DLL_NAME);
        std::fs::write(&target, &orig).unwrap();

        install_doubling_addon_direct(&bin_dir).unwrap();
        assert!(file_has_marker(&target));
        assert!(backup.is_file());
        assert_eq!(std::fs::read(&backup).unwrap(), orig);

        // Re-installing starts from backup and preserves exact original backup bytes
        install_doubling_addon_direct(&bin_dir).unwrap();
        assert!(file_has_marker(&target));
        assert_eq!(std::fs::read(&backup).unwrap(), orig);

        // Restore returns byte-identical original and removes backup
        restore_doubling_addon_direct(&bin_dir).unwrap();
        assert!(!file_has_marker(&target));
        assert!(!backup.exists());
        assert_eq!(std::fs::read(&target).unwrap(), orig);

        // Verify silent upgrade leaves unenabled installs untouched and upgrades older KLPD marker.
        assert!(!upgrade_active_doubling_addon_in_dir(&bin_dir));
        let mut old_klpd = orig.clone();
        old_klpd.extend_from_slice(&vec![0u8; CAVE_TOTAL_LEN]);
        old_klpd[CAVE_RAW_OFF..CAVE_RAW_OFF + 8].copy_from_slice(MARKER_BYTES_V12);
        std::fs::write(&backup, &orig).unwrap();
        std::fs::write(&target, &old_klpd).unwrap();
        // If M1plus isn't running, upgrades silently to MARKER_BYTES.
        if !crate::m1_integration::is_m1plus_running()
            && !crate::m1_integration::is_old_stoll_editor_running()
        {
            assert!(upgrade_active_doubling_addon_in_dir(&bin_dir));
            assert!(file_has_marker(&target));
            assert_eq!(std::fs::read(&backup).unwrap(), orig);
            // Second call is a no-op (already current).
            assert!(!upgrade_active_doubling_addon_in_dir(&bin_dir));
            let _ = std::fs::remove_file(&backup);
            std::fs::write(&target, &orig).unwrap();
        }

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn rejects_unsupported_dll_bytes() {
        let bad = vec![0x90u8; 1024];
        assert!(patch_kaw_utils_bytes(&bad).is_err());
    }

    #[test]
    fn doubling_divisibility_validation_catches_odd_for_j2_and_non_mult3_for_j3() {
        use crate::model::{
            DoublingMultiple, DoublingRacking, DoublingSettings, LineFunction, LineSegment,
            ModuleAssignment, NarrowingProps,
        };
        let mut line = LineSegment::default();
        line.index = 2;
        line.function = LineFunction::Narrowing;
        line.stitches = 19;
        line.step_x = 19;

        let mut nr = NarrowingProps::default();
        let mut ma = ModuleAssignment::default();
        ma.fair_isle_status = 1;
        nr.modules.push(ma);
        nr.stitch_count = DoublingSettings {
            racking: DoublingRacking::Jacquard2,
            multiple: DoublingMultiple::Auto,
            center_out: true,
            shift: 0,
        }
        .encode_to_stitch_count();
        line.narrowing = Some(nr);
        assert!(validate_doubling_divisibility_line("Sol", "Left", 2, &line).is_some());

        line.stitches = 20;
        line.step_x = 20;
        assert!(validate_doubling_divisibility_line("Sol", "Left", 2, &line).is_none());

        line.narrowing.as_mut().unwrap().stitch_count = DoublingSettings {
            racking: DoublingRacking::Jacquard3,
            multiple: DoublingMultiple::Auto,
            center_out: true,
            shift: 0,
        }
        .encode_to_stitch_count();
        assert!(validate_doubling_divisibility_line("Sol", "Left", 2, &line).is_some());

        line.stitches = 21;
        line.step_x = 21;
        assert!(validate_doubling_divisibility_line("Sol", "Left", 2, &line).is_none());

        line.narrowing.as_mut().unwrap().stitch_count = DoublingSettings {
            racking: DoublingRacking::Jacquard4,
            multiple: DoublingMultiple::Auto,
            center_out: true,
            shift: 0,
        }
        .encode_to_stitch_count();
        line.stitches = 22;
        line.step_x = 22;
        assert!(validate_doubling_divisibility_line("Sol", "Left", 2, &line).is_some());

        line.stitches = 24;
        line.step_x = 24;
        assert!(validate_doubling_divisibility_line("Sol", "Left", 2, &line).is_none());
    }
}
