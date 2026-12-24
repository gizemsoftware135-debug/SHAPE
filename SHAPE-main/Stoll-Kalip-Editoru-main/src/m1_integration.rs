use std::path::{Path, PathBuf};

use crate::i18n::{is_en, tr_en};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum M1EditorStatus {
    OriginalStoll,
    OurEditorCurrent,
    OurEditorDifferentVersion,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct M1Installation {
    pub version_label: String,
    pub bin_dir: PathBuf,
    pub target_exe: PathBuf,
    pub backup_exe: PathBuf,
    pub status: M1EditorStatus,
}

impl M1Installation {
    pub fn status_label_tr(&self) -> &'static str {
        match self.status {
            M1EditorStatus::OriginalStoll => {
                tr_en("Orijinal Stoll Editörü", "Original Stoll Editor")
            }
            M1EditorStatus::OurEditorCurrent => {
                tr_en("Stoll Kalıp Editörü (Aktif)", "Stoll Shape Editor (Active)")
            }
            M1EditorStatus::OurEditorDifferentVersion => tr_en(
                "Stoll Kalıp Editörü (Eski/Farklı kopya)",
                "Stoll Shape Editor (Old/Different copy)",
            ),
        }
    }
}

fn file_fnv1a(path: &Path) -> Option<(u64, u64)> {
    let bytes = std::fs::read(path).ok()?;
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in &bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    Some((bytes.len() as u64, h))
}

pub fn binary_contains_our_marker(path: &Path) -> bool {
    let Ok(bytes) = std::fs::read(path) else {
        return false;
    };
    const MARKERS: &[&[u8]] = &[
        b"StollKalipEditorMeta",
        b"Stoll_Kalip_Editoru",
        b"stoll_kalip_editoru",
    ];
    MARKERS.iter().any(|m| bytes.windows(m.len()).any(|w| w == *m))
}

fn classify_m1_bin(bin_dir: &Path, current_sig: Option<(u64, u64)>) -> Option<M1Installation> {
    let target_exe = bin_dir.join("vecformeditor.exe");
    if !target_exe.is_file() {
        return None;
    }
    let backup_exe = bin_dir.join("vecformeditor_orj.exe");
    let version_label = bin_dir
        .parent()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| bin_dir.to_string_lossy().into_owned());

    let target_sig = file_fnv1a(&target_exe);
    let is_current = current_sig.is_some() && target_sig == current_sig;
    let is_ours = is_current || backup_exe.is_file() || binary_contains_our_marker(&target_exe);

    let status = if is_current {
        M1EditorStatus::OurEditorCurrent
    } else if is_ours {
        M1EditorStatus::OurEditorDifferentVersion
    } else {
        M1EditorStatus::OriginalStoll
    };

    Some(M1Installation {
        version_label,
        bin_dir: bin_dir.to_path_buf(),
        target_exe,
        backup_exe,
        status,
    })
}

/// Scan Stoll M1plus installation `bin\vecformeditor.exe` entries, preferring a cached `bin_dir`
/// and native Windows Registry `MainProgramDir\bin` entries before falling back to `C:`–`G:`.
pub fn discover_m1_installations_fast(
    custom_defaultform: Option<&Path>,
    cached_m1_bin_dir: Option<&Path>,
) -> Vec<M1Installation> {
    let current_exe = std::env::current_exe().ok();
    let current_sig = current_exe.as_deref().and_then(file_fnv1a);

    let mut seen_bins: Vec<PathBuf> = Vec::new();
    let mut out: Vec<M1Installation> = Vec::new();

    let try_bin = |bin_dir: PathBuf,
                   seen_bins: &mut Vec<PathBuf>,
                   out: &mut Vec<M1Installation>| {
        if !bin_dir.is_dir() || !bin_dir.join("vecformeditor.exe").is_file() {
            return;
        }
        let norm = bin_dir
            .canonicalize()
            .unwrap_or_else(|_| bin_dir.clone());
        if seen_bins.iter().any(|b| b == &norm) {
            return;
        }
        seen_bins.push(norm);
        if let Some(inst) = classify_m1_bin(&bin_dir, current_sig) {
            out.push(inst);
        }
    };

    // 1. Persisted cached bin_dir
    if let Some(cached) = cached_m1_bin_dir {
        try_bin(cached.to_path_buf(), &mut seen_bins, &mut out);
    }

    // 2. Always check native Windows Registry `MainProgramDir\bin` (<1 ms, version-agnostic)
    // so multi-version installs (e.g. 8.0.022 + 8.0.010) are never hidden by a single cached entry.
    let (reg_bins, _) = crate::catalog::discover_stoll_registry_dirs();
    for bin_dir in reg_bins {
        try_bin(bin_dir, &mut seen_bins, &mut out);
    }

    // 3. Fallback: scan `C:`–`G:` roots only if nothing found yet (or custom path given)
    if out.is_empty() || custom_defaultform.is_some() {
        let mut candidate_roots: Vec<PathBuf> = if out.is_empty() {
            crate::catalog::discover_all_stoll_candidate_roots()
        } else {
            Vec::new()
        };
        if let Some(p) = custom_defaultform {
            for anc in p.ancestors() {
                if anc
                    .file_name()
                    .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case("M1plus"))
                {
                    candidate_roots.push(anc.to_path_buf());
                    break;
                }
            }
        }
        for root in candidate_roots {
            let Ok(entries) = std::fs::read_dir(&root) else {
                continue;
            };
            for entry in entries.flatten() {
                let ver_dir = entry.path();
                if ver_dir.is_dir() {
                    try_bin(ver_dir.join("bin"), &mut seen_bins, &mut out);
                }
            }
        }
    }

    out.sort_by(|a, b| {
        parse_m1_version_key(&b.version_label)
            .cmp(&parse_m1_version_key(&a.version_label))
            .then_with(|| b.version_label.cmp(&a.version_label))
    });
    out
}

/// Scan standard Stoll M1plus installation roots (plus any custom M1plus path)
/// for `bin\vecformeditor.exe`, sorted newest version first.
pub fn discover_m1_installations(custom_defaultform: Option<&Path>) -> Vec<M1Installation> {
    discover_m1_installations_fast(custom_defaultform, None)
}

/// Extract numeric version components from an M1plus folder name (e.g. `"10.0.1"` > `"9.2.0"`).
fn parse_m1_version_key(label: &str) -> Vec<u32> {
    label
        .split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.parse::<u32>().ok())
        .collect()
}

pub fn is_running_inside_m1_bin() -> bool {
    let Ok(cur) = std::env::current_exe() else {
        return false;
    };
    cur.file_name()
        .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case("vecformeditor.exe"))
}

pub fn execute_m1_install_direct(bin_dir: &Path, source_exe: &Path) -> Result<(), String> {
    let target_exe = bin_dir.join("vecformeditor.exe");
    let backup_exe = bin_dir.join("vecformeditor_orj.exe");
    let tmp_old = bin_dir.join("vecformeditor_old_tmp.exe");
    let _ = std::fs::remove_file(&tmp_old);
    if !source_exe.is_file() {
        return Err(if is_en() {
            format!("Source file not found: {}", source_exe.display())
        } else {
            format!("Kaynak dosya bulunamadı: {}", source_exe.display())
        });
    }
    if target_exe == source_exe {
        return Err(tr_en(
            "Zaten M1plus içindeki kopya üzerinden çalışıyorsunuz.",
            "You are already running from the copy inside M1plus.",
        )
        .to_string());
    }
    let backup_valid = backup_exe
        .metadata()
        .map(|m| m.is_file() && m.len() > 0)
        .unwrap_or(false);
    if !backup_valid && target_exe.is_file() && !binary_contains_our_marker(&target_exe) {
        let backup_tmp = bin_dir.join("vecformeditor_orj.exe.tmp");
        let _ = std::fs::remove_file(&backup_tmp);
        let src_len = std::fs::metadata(&target_exe).map(|m| m.len()).unwrap_or(0);
        std::fs::copy(&target_exe, &backup_tmp).map_err(|e| {
            let _ = std::fs::remove_file(&backup_tmp);
            if is_en() {
                format!("Failed to back up original ({}): {e}", backup_exe.display())
            } else {
                format!("Orijinal yedeklenemedi ({}): {e}", backup_exe.display())
            }
        })?;
        let tmp_len = std::fs::metadata(&backup_tmp).map(|m| m.len()).unwrap_or(0);
        if tmp_len == 0 || (src_len > 0 && tmp_len != src_len) {
            let _ = std::fs::remove_file(&backup_tmp);
            return Err(tr_en(
                "Orijinal yedekleme doğrulaması başarısız (eksik kopya).",
                "Original backup verification failed (incomplete copy).",
            )
            .to_string());
        }
        std::fs::rename(&backup_tmp, &backup_exe).map_err(|e| {
            let _ = std::fs::remove_file(&backup_tmp);
            if is_en() {
                format!("Failed to finalize backup ({}): {e}", backup_exe.display())
            } else {
                format!("Orijinal yedek tamamlanamadı ({}): {e}", backup_exe.display())
            }
        })?;
    }
    if std::fs::copy(source_exe, &target_exe).is_err() {
        let renamed = std::fs::rename(&target_exe, &tmp_old).is_ok();
        if let Err(e) = std::fs::copy(source_exe, &target_exe) {
            if renamed {
                let _ = std::fs::rename(&tmp_old, &target_exe);
            }
            return Err(if is_en() {
                format!("Copy failed ({}): {e}", target_exe.display())
            } else {
                format!("Kopyalama başarısız ({}): {e}", target_exe.display())
            });
        }
    }
    // Silently upgrade an ALREADY-enabled M1plus Add-on without forcing it on if disabled.
    let _ = crate::doubling_addon::upgrade_active_doubling_addon_in_dir(bin_dir);
    Ok(())
}

pub fn execute_m1_restore_direct(bin_dir: &Path) -> Result<(), String> {
    let target_exe = bin_dir.join("vecformeditor.exe");
    let backup_exe = bin_dir.join("vecformeditor_orj.exe");
    let tmp_old = bin_dir.join("vecformeditor_old_tmp.exe");
    let _ = std::fs::remove_file(&tmp_old);
    if !backup_exe.is_file() {
        return Err(tr_en(
            "Orijinal yedek (vecformeditor_orj.exe) bulunamadı.",
            "Original backup (vecformeditor_orj.exe) not found.",
        )
        .to_string());
    }
    // Restore M1plus Add-on back to untouched originals BEFORE replacing `vecformeditor.exe` or deleting
    // backups, so a locked DLL fails cleanly without stranding patched DLLs under original Stoll editor.
    crate::doubling_addon::restore_doubling_addon_if_installed(bin_dir)?;
    // On Windows, a running `.exe` cannot be overwritten directly, but it CAN be renamed
    // on NTFS so the original `vecformeditor_orj.exe` can be restored immediately.
    if std::fs::copy(&backup_exe, &target_exe).is_err() {
        std::fs::rename(&target_exe, &tmp_old).map_err(|e| {
            if is_en() {
                format!("Could not rename running file: {e}")
            } else {
                format!("Çalışan dosya yeniden adlandırılamadı: {e}")
            }
        })?;
        if let Err(e) = std::fs::copy(&backup_exe, &target_exe) {
            let _ = std::fs::rename(&tmp_old, &target_exe);
            return Err(if is_en() {
                format!("Failed to restore original editor: {e}")
            } else {
                format!("Orijinal editör geri yüklenemedi: {e}")
            });
        }
    }
    let _ = std::fs::remove_file(&backup_exe);
    Ok(())
}

/// Strictly update `vecformeditor.exe` inside `bin_dir` ONLY if our editor is ALREADY
/// installed there (`vecformeditor_orj.exe` exists or `vecformeditor.exe` carries our marker).
/// NEVER touches an original Stoll `vecformeditor.exe`.
pub fn execute_m1_update_only_if_ours(bin_dir: &Path, source_exe: &Path) -> Result<(), String> {
    let target_exe = bin_dir.join("vecformeditor.exe");
    let _backup_exe = bin_dir.join("vecformeditor_orj.exe");
    let tmp_old = bin_dir.join("vecformeditor_old_tmp.exe");
    let _ = std::fs::remove_file(&tmp_old);
    if !source_exe.is_file() {
        return Err(if is_en() {
            format!("Source file not found: {}", source_exe.display())
        } else {
            format!("Kaynak dosya bulunamadı: {}", source_exe.display())
        });
    }
    if target_exe == source_exe {
        return Ok(());
    }
    let is_ours = binary_contains_our_marker(&target_exe);
    if !is_ours {
        return Err(tr_en(
            "Orijinal Stoll editörüne güncelleme sırasında dokunulmaz.",
            "Original Stoll editor is never modified during updates.",
        )
        .to_string());
    }
    if std::fs::copy(source_exe, &target_exe).is_err() {
        let renamed = std::fs::rename(&target_exe, &tmp_old).is_ok();
        if let Err(e) = std::fs::copy(source_exe, &target_exe) {
            if renamed {
                let _ = std::fs::rename(&tmp_old, &target_exe);
            }
            return Err(if is_en() {
                format!("Copy failed ({}): {e}", target_exe.display())
            } else {
                format!("Kopyalama başarısız ({}): {e}", target_exe.display())
            });
        }
    }
    // Silently upgrade an ALREADY-enabled M1plus Add-on without forcing it on if disabled.
    let _ = crate::doubling_addon::upgrade_active_doubling_addon_in_dir(bin_dir);
    Ok(())
}

/// Check whether any process whose executable name matches `exe_names` (case-insensitive)
/// is currently running, excluding the current process PID.
pub fn is_other_process_running(exe_names: &[&str]) -> bool {
    #[cfg(windows)]
    {
        use core::ffi::c_void;
        const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
        const INVALID_HANDLE_VALUE: *mut c_void = (-1isize) as *mut c_void;

        #[repr(C)]
        struct ProcessEntry32W {
            dw_size: u32,
            cnt_usage: u32,
            th32_process_id: u32,
            th32_default_heap_id: usize,
            th32_module_id: u32,
            cnt_threads: u32,
            th32_parent_process_id: u32,
            pc_pri_class_base: i32,
            dw_flags: u32,
            sz_exe_file: [u16; 260],
        }

        #[link(name = "kernel32")]
        extern "system" {
            fn GetCurrentProcessId() -> u32;
            fn CreateToolhelp32Snapshot(dw_flags: u32, th32_process_id: u32) -> *mut c_void;
            fn Process32FirstW(h_snapshot: *mut c_void, lppe: *mut ProcessEntry32W) -> i32;
            fn Process32NextW(h_snapshot: *mut c_void, lppe: *mut ProcessEntry32W) -> i32;
            fn CloseHandle(h_object: *mut c_void) -> i32;
        }

        unsafe {
            let my_pid = GetCurrentProcessId();
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap.is_null() || snap == INVALID_HANDLE_VALUE {
                return false;
            }
            let mut pe: ProcessEntry32W = std::mem::zeroed();
            pe.dw_size = std::mem::size_of::<ProcessEntry32W>() as u32;
            let mut found = false;
            if Process32FirstW(snap, &mut pe) != 0 {
                loop {
                    if pe.th32_process_id != my_pid {
                        let len = pe
                            .sz_exe_file
                            .iter()
                            .position(|&c| c == 0)
                            .unwrap_or(pe.sz_exe_file.len());
                        let name = String::from_utf16_lossy(&pe.sz_exe_file[..len]);
                        if exe_names.iter().any(|t| name.eq_ignore_ascii_case(t)) {
                            found = true;
                            break;
                        }
                    }
                    if Process32NextW(snap, &mut pe) == 0 {
                        break;
                    }
                }
            }
            CloseHandle(snap);
            found
        }
    }
    #[cfg(not(windows))]
    {
        let _ = exe_names;
        false
    }
}

/// Returns `true` if another Stoll Shape Editor (`vecformeditor.exe` / `vecformeditor_orj.exe`) is running.
pub fn is_old_stoll_editor_running() -> bool {
    is_other_process_running(&["vecformeditor.exe", "vecformeditor_orj.exe"])
}

/// Returns `true` if Stoll M1plus (`m1.exe` / `m1plus.exe`) is currently running.
pub fn is_m1plus_running() -> bool {
    is_other_process_running(&["m1.exe", "m1plus.exe"])
}

#[cfg(windows)]
fn wait_for_pid_exit(pid: u32, timeout_ms: u32) {
    use core::ffi::c_void;
    const SYNCHRONIZE: u32 = 0x0010_0000;
    #[link(name = "kernel32")]
    extern "system" {
        fn OpenProcess(dw_desired_access: u32, b_inherit_handle: i32, dw_process_id: u32) -> *mut c_void;
        fn WaitForSingleObject(h_handle: *mut c_void, dw_milliseconds: u32) -> u32;
        fn CloseHandle(h_object: *mut c_void) -> i32;
    }
    if pid == 0 {
        return;
    }
    unsafe {
        let h = OpenProcess(SYNCHRONIZE, 0, pid);
        if !h.is_null() {
            let _ = WaitForSingleObject(h, timeout_ms);
            let _ = CloseHandle(h);
        }
    }
}

#[cfg(not(windows))]
fn wait_for_pid_exit(_pid: u32, _timeout_ms: u32) {}

/// Helper executed from the downloaded temporary `.exe` (elevated via UAC when the target
/// lives in a protected folder like `Program Files\...\M1plus\...\bin\vecformeditor.exe`).
/// Waits for `old_pid` to close, verifies `target_exe` is our editor, replaces it, and relaunches.
pub fn execute_self_update_replace(
    target_exe: &Path,
    old_pid: u32,
    reopen_file: Option<&Path>,
) -> Result<(), String> {
    wait_for_pid_exit(old_pid, 10_000);
    let self_exe = std::env::current_exe().map_err(|e| {
        if is_en() {
            format!("Could not get temporary updater path: {e}")
        } else {
            format!("Geçici güncelleme yolu alınamadı: {e}")
        }
    })?;

    // Safety guard: NEVER overwrite an original Stoll binary!
    if target_exe.is_file() && !binary_contains_our_marker(target_exe) {
        return Err(tr_en(
            "Hedef dosya Stoll Kalıp Editörü değil; güvenlik nedeniyle iptal edildi.",
            "Target file is not Stoll Shape Editor; aborted for safety.",
        )
        .to_string());
    }

    let tmp_old = target_exe.with_extension("exe.old");
    let mut replaced = false;
    for _ in 0..25 {
        let _ = std::fs::remove_file(&tmp_old);
        if std::fs::copy(&self_exe, target_exe).is_ok() {
            replaced = true;
            break;
        }
        if std::fs::rename(target_exe, &tmp_old).is_ok() {
            if std::fs::copy(&self_exe, target_exe).is_ok() {
                replaced = true;
                break;
            }
            let _ = std::fs::rename(&tmp_old, target_exe);
        }
        std::thread::sleep(std::time::Duration::from_millis(160));
    }
    if !replaced {
        return Err(if is_en() {
            format!(
                "Could not update target file (may be locked): {}",
                target_exe.display()
            )
        } else {
            format!(
                "Hedef dosya güncellenemedi (kilitli olabilir): {}",
                target_exe.display()
            )
        });
    }

    if let Some(parent_dir) = target_exe.parent() {
        let _ = crate::doubling_addon::upgrade_active_doubling_addon_in_dir(parent_dir);
    }

    let mut cmd = std::process::Command::new(target_exe);
    cmd.arg("--cleanup-old").arg(&self_exe);
    if let Some(f) = reopen_file {
        if f.is_file() {
            cmd.arg(f);
        }
    }
    let _ = cmd.spawn();
    Ok(())
}

/// Handle `--m1-install`, `--m1-restore`, `--m1-update-ours`, or `--self-update-replace`.
/// Returns `Some(exit_code)` if handled, `None` for normal GUI startup.
pub fn try_handle_cli_action() -> Option<i32> {
    let args: Vec<std::ffi::OsString> = std::env::args_os().collect();
    let flag = args.get(1).and_then(|s| s.to_str());
    match flag {
        Some("--m1-install") => {
            let (Some(bin_dir), Some(src_exe)) = (args.get(2), args.get(3)) else {
                return Some(2);
            };
            Some(match execute_m1_install_direct(Path::new(bin_dir), Path::new(src_exe)) {
                Ok(()) => 0,
                Err(_) => 1,
            })
        }
        Some("--m1-update-ours") => {
            let (Some(bin_dir), Some(src_exe)) = (args.get(2), args.get(3)) else {
                return Some(2);
            };
            Some(
                match execute_m1_update_only_if_ours(Path::new(bin_dir), Path::new(src_exe)) {
                    Ok(()) => 0,
                    Err(_) => 1,
                },
            )
        }
        Some("--m1-restore") => {
            let Some(bin_dir) = args.get(2) else {
                return Some(2);
            };
            Some(match execute_m1_restore_direct(Path::new(bin_dir)) {
                Ok(()) => 0,
                Err(_) => 1,
            })
        }
        Some("--self-update-replace") => {
            let (Some(target), Some(pid_os)) = (args.get(2), args.get(3)) else {
                return Some(2);
            };
            let old_pid = pid_os.to_str().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
            let reopen = args.get(4).map(Path::new);
            Some(match execute_self_update_replace(Path::new(target), old_pid, reopen) {
                Ok(()) => 0,
                Err(_) => 1,
            })
        }
        _ => None,
    }
}

/// Filter out internal `--cleanup-old <path>` arguments on normal GUI startup, spawning a
/// tiny background cleanup for the old `.exe.old` or temporary update binary.
pub fn extract_gui_initial_paths_and_cleanup() -> Vec<PathBuf> {
    let raw: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    let mut paths = Vec::new();
    let mut i = 0usize;
    while i < raw.len() {
        if raw[i].to_str() == Some("--cleanup-old") {
            if let Some(old_path) = raw.get(i + 1) {
                let p = PathBuf::from(old_path);
                std::thread::spawn(move || {
                    for _ in 0..15 {
                        if !p.exists() || std::fs::remove_file(&p).is_ok() {
                            break;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(200));
                    }
                });
                i += 2;
                continue;
            }
        }
        paths.push(PathBuf::from(&raw[i]));
        i += 1;
    }
    paths
}

#[cfg(windows)]
pub(crate) fn run_self_elevated(args_str: &str) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| {
        if is_en() {
            format!("Could not resolve application path: {e}")
        } else {
            format!("Uygulama yolu alınamadı: {e}")
        }
    })?;
    run_exe_elevated(&exe, args_str)
}

#[cfg(windows)]
pub(crate) fn run_exe_elevated(exe: &Path, args_str: &str) -> Result<(), String> {
    use core::ffi::c_void;

    #[repr(C)]
    struct ShellExecuteInfoW {
        cb_size: u32,
        f_mask: u32,
        hwnd: *mut c_void,
        lp_verb: *const u16,
        lp_file: *const u16,
        lp_parameters: *const u16,
        lp_directory: *const u16,
        n_show: i32,
        h_inst_app: *mut c_void,
        lp_id_list: *mut c_void,
        lp_class: *const u16,
        hkey_class: *mut c_void,
        dw_hot_key: u32,
        h_icon_or_monitor: *mut c_void,
        h_process: *mut c_void,
    }

    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteExW(p_exec_info: *mut ShellExecuteInfoW) -> i32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn WaitForSingleObject(h_handle: *mut c_void, dw_milliseconds: u32) -> u32;
        fn GetExitCodeProcess(h_process: *mut c_void, lp_exit_code: *mut u32) -> i32;
        fn CloseHandle(h_object: *mut c_void) -> i32;
    }

    const SEE_MASK_NOCLOSEPROCESS: u32 = 0x0000_0040;
    const SW_HIDE: i32 = 0;

    let to_w = |s: &str| -> Vec<u16> { s.encode_utf16().chain(core::iter::once(0)).collect() };
    let verb_w = to_w("runas");
    let file_w = to_w(&exe.to_string_lossy());
    let params_w = to_w(args_str);

    let mut sei = ShellExecuteInfoW {
        cb_size: core::mem::size_of::<ShellExecuteInfoW>() as u32,
        f_mask: SEE_MASK_NOCLOSEPROCESS,
        hwnd: core::ptr::null_mut(),
        lp_verb: verb_w.as_ptr(),
        lp_file: file_w.as_ptr(),
        lp_parameters: params_w.as_ptr(),
        lp_directory: core::ptr::null(),
        n_show: SW_HIDE,
        h_inst_app: core::ptr::null_mut(),
        lp_id_list: core::ptr::null_mut(),
        lp_class: core::ptr::null(),
        hkey_class: core::ptr::null_mut(),
        dw_hot_key: 0,
        h_icon_or_monitor: core::ptr::null_mut(),
        h_process: core::ptr::null_mut(),
    };

    let ok = unsafe { ShellExecuteExW(&mut sei) };
    if ok == 0 || sei.h_process.is_null() {
        return Err(tr_en(
            "Yönetici izni (UAC) onaylanmadı veya başlatılamadı.",
            "Administrator permission (UAC) was declined or could not be started.",
        )
        .to_string());
    }

    unsafe {
        let _ = WaitForSingleObject(sei.h_process, 15_000);
        let mut exit_code: u32 = 1;
        let _ = GetExitCodeProcess(sei.h_process, &mut exit_code);
        let _ = CloseHandle(sei.h_process);
        if exit_code == 0 {
            Ok(())
        } else {
            Err(tr_en(
                "Yönetici işlemi başarısız oldu (M1plus açık olabilir).",
                "Administrator operation failed (M1plus may be running).",
            )
            .to_string())
        }
    }
}

#[cfg(not(windows))]
pub(crate) fn run_self_elevated(_args_str: &str) -> Result<(), String> {
    Err(tr_en(
        "Yönetici yükseltmesi yalnızca Windows'ta desteklenir.",
        "Administrator elevation is only supported on Windows.",
    )
    .to_string())
}

pub fn install_our_editor_to_m1(bin_dir: &Path) -> Result<String, String> {
    if is_running_inside_m1_bin() {
        return Err(tr_en(
            "Şu an M1plus içindeki vecformeditor.exe kopyasından çalışıyorsunuz; güncellemek için masaüstü/indirilen Stoll_Kalip_Editoru.exe dosyasını açın.",
            "You are currently running from vecformeditor.exe inside M1plus; open the desktop/downloaded Stoll_Kalip_Editoru.exe to update.",
        )
        .to_string());
    }
    let source_exe = std::env::current_exe().map_err(|e| {
        if is_en() {
            format!("Could not resolve application path: {e}")
        } else {
            format!("Uygulama yolu alınamadı: {e}")
        }
    })?;
    let ok_msg = tr_en(
        "Stoll Kalıp Editörü, M1plus varsayılan editörü olarak ayarlandı.",
        "Stoll Shape Editor has been set as the default M1plus editor.",
    );
    match execute_m1_install_direct(bin_dir, &source_exe) {
        Ok(()) => Ok(ok_msg.to_string()),
        Err(_) => {
            let bin_str = bin_dir.to_string_lossy();
            let src_str = source_exe.to_string_lossy();
            let args = format!(
                "--m1-install \"{}\" \"{}\"",
                bin_str.trim_end_matches('\\'),
                src_str.trim_end_matches('\\')
            );
            run_self_elevated(&args)?;
            Ok(ok_msg.to_string())
        }
    }
}

pub fn restore_original_m1_editor(bin_dir: &Path) -> Result<String, String> {
    let ok_msg = tr_en(
        "Orijinal Stoll M1plus editörü (vecformeditor.exe) geri yüklendi.",
        "Original Stoll M1plus editor (vecformeditor.exe) has been restored.",
    );
    match execute_m1_restore_direct(bin_dir) {
        Ok(()) => Ok(ok_msg.to_string()),
        Err(_) => {
            let bin_str = bin_dir.to_string_lossy();
            let args = format!("--m1-restore \"{}\"", bin_str.trim_end_matches('\\'));
            run_self_elevated(&args)?;
            Ok(ok_msg.to_string())
        }
    }
}

/// Launch `exe_path` elevated (`runas`) without waiting for it to exit — used when the
/// running process must exit immediately so the elevated helper can replace its `.exe`.
#[cfg(windows)]
pub fn launch_elevated_detached(exe_path: &Path, args_str: &str) -> Result<(), String> {
    use core::ffi::c_void;

    #[repr(C)]
    struct ShellExecuteInfoW {
        cb_size: u32,
        f_mask: u32,
        hwnd: *mut c_void,
        lp_verb: *const u16,
        lp_file: *const u16,
        lp_parameters: *const u16,
        lp_directory: *const u16,
        n_show: i32,
        h_inst_app: *mut c_void,
        lp_id_list: *mut c_void,
        lp_class: *const u16,
        hkey_class: *mut c_void,
        dw_hot_key: u32,
        h_icon_or_monitor: *mut c_void,
        h_process: *mut c_void,
    }

    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteExW(p_exec_info: *mut ShellExecuteInfoW) -> i32;
    }

    const SW_HIDE: i32 = 0;
    let to_w = |s: &str| -> Vec<u16> { s.encode_utf16().chain(core::iter::once(0)).collect() };
    let verb_w = to_w("runas");
    let file_w = to_w(&exe_path.to_string_lossy());
    let params_w = to_w(args_str);

    let mut sei = ShellExecuteInfoW {
        cb_size: core::mem::size_of::<ShellExecuteInfoW>() as u32,
        f_mask: 0,
        hwnd: core::ptr::null_mut(),
        lp_verb: verb_w.as_ptr(),
        lp_file: file_w.as_ptr(),
        lp_parameters: params_w.as_ptr(),
        lp_directory: core::ptr::null(),
        n_show: SW_HIDE,
        h_inst_app: core::ptr::null_mut(),
        lp_id_list: core::ptr::null_mut(),
        lp_class: core::ptr::null(),
        hkey_class: core::ptr::null_mut(),
        dw_hot_key: 0,
        h_icon_or_monitor: core::ptr::null_mut(),
        h_process: core::ptr::null_mut(),
    };

    if unsafe { ShellExecuteExW(&mut sei) } == 0 {
        return Err(tr_en(
            "Yönetici izni (UAC) onaylanmadı veya başlatılamadı.",
            "Administrator permission (UAC) was declined or could not be started.",
        )
        .to_string());
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn launch_elevated_detached(_exe_path: &Path, _args_str: &str) -> Result<(), String> {
    Err(tr_en(
        "Yönetici yükseltmesi yalnızca Windows'ta desteklenir.",
        "Administrator elevation is only supported on Windows.",
    )
    .to_string())
}

/// Update any M1plus `bin\vecformeditor.exe` copies that ALREADY have our editor installed.
/// NEVER modifies any installation with `M1EditorStatus::OriginalStoll`.
pub fn update_existing_m1_copies_if_ours(
    source_exe: &Path,
    custom_defaultform: Option<&Path>,
    skip_target: Option<&Path>,
) {
    let installs = discover_m1_installations(custom_defaultform);
    for inst in installs {
        if inst.status == M1EditorStatus::OriginalStoll {
            continue;
        }
        let norm_skip = skip_target.map(|s| {
            std::fs::canonicalize(s)
                .unwrap_or_else(|_| s.to_path_buf())
                .to_string_lossy()
                .to_ascii_lowercase()
        });
        let norm_inst = std::fs::canonicalize(&inst.target_exe)
            .unwrap_or_else(|_| inst.target_exe.clone())
            .to_string_lossy()
            .to_ascii_lowercase();
        if norm_skip.as_deref() == Some(norm_inst.as_str()) {
            continue;
        }
        // Invoke the NEW `source_exe` binary (not the old running process) so any active
        // Doubling Add-on is upgraded using the NEW binary's payload!
        let bin_str = inst.bin_dir.to_string_lossy();
        let src_str = source_exe.to_string_lossy();
        let direct_ok = std::process::Command::new(source_exe)
            .args([
                "--m1-update-ours",
                bin_str.trim_end_matches('\\'),
                src_str.trim_end_matches('\\'),
            ])
            .status()
            .is_ok_and(|s| s.success());
        if !direct_ok {
            let args = format!(
                "--m1-update-ours \"{}\" \"{}\"",
                bin_str.trim_end_matches('\\'),
                src_str.trim_end_matches('\\')
            );
            let _ = run_exe_elevated(source_exe, &args);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn execute_m1_install_direct_atomic_backup_and_preserves_original() {
        let base = std::env::temp_dir().join(format!(
            "kalip_m1_backup_test_{}",
            uuid::Uuid::new_v4()
        ));
        let bin_dir = base.join("bin");
        std::fs::create_dir_all(&bin_dir).unwrap();

        let orig_bytes = b"ORIGINAL_STOLL_VECFORMEDITOR_BINARY_CONTENT";
        let new_bytes = b"OUR_CUSTOM_EDITOR_BINARY_CONTENT";
        let target_exe = bin_dir.join("vecformeditor.exe");
        let backup_exe = bin_dir.join("vecformeditor_orj.exe");
        let source_exe = base.join("Stoll_Kalip_Editoru.exe");

        std::fs::write(&target_exe, orig_bytes).unwrap();
        std::fs::write(&source_exe, new_bytes).unwrap();

        // 1. If a 0-byte corrupted backup exists, refresh it atomically from the original target.
        std::fs::write(&backup_exe, b"").unwrap();
        execute_m1_install_direct(&bin_dir, &source_exe).unwrap();
        assert_eq!(std::fs::read(&backup_exe).unwrap(), orig_bytes);
        assert_eq!(std::fs::read(&target_exe).unwrap(), new_bytes);
        assert!(!bin_dir.join("vecformeditor_orj.exe.tmp").exists());

        // 2. Re-installing with a newer binary must NEVER overwrite a valid original backup.
        let newer_bytes = b"OUR_NEWER_EDITOR_BINARY_CONTENT";
        std::fs::write(&source_exe, newer_bytes).unwrap();
        execute_m1_install_direct(&bin_dir, &source_exe).unwrap();
        assert_eq!(std::fs::read(&backup_exe).unwrap(), orig_bytes);
        assert_eq!(std::fs::read(&target_exe).unwrap(), newer_bytes);

        let _ = std::fs::remove_dir_all(&base);
    }
}
