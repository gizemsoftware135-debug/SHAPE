//! Burst-aware Win32 IPC bridge for Windows Explorer multi-select Open:
//! - Selecting multiple `.shp`/`.shv` files in Explorer and clicking Open (burst within 2s)
//!   groups ALL of them into ONE editor window (`Pencere` menu).
//! - Double-clicking another file later (> 2s apart) opens a SEPARATE independent editor window,
//!   so the user can view two patterns side-by-side in separate windows whenever they want.

use std::path::PathBuf;

pub struct InstanceGuard;

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(my_inbox_dir());
    }
}

/// Normalize Windows `canonicalize()` extended-length paths (`\\?\C:\...` and `\\?\UNC\SERVER\Share\...`)
/// into standard paths (`C:\...` and `\\SERVER\Share\...`).
pub fn clean_canonical_windows_path(raw: &str) -> String {
    if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        raw.to_string()
    }
}

fn ipc_root_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("LOCALAPPDATA") {
        PathBuf::from(dir).join("kalipeditor").join("ipc_open")
    } else if let Some(dir) = std::env::var_os("APPDATA") {
        PathBuf::from(dir).join("kalipeditor").join("ipc_open")
    } else {
        std::env::temp_dir().join("kalipeditor_ipc_open")
    }
}

fn my_inbox_dir() -> PathBuf {
    ipc_root_dir().join(format!("pid_{}", std::process::id()))
}

fn now_unix_ms() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

fn write_forwarded_paths_to_pid(owner_pid: u32, paths: &[PathBuf]) {
    let dir = ipc_root_dir().join(format!("pid_{owner_pid}"));
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp = dir.join(format!("open_{pid}_{nanos}.tmp"));
    let dst = dir.join(format!("open_{pid}_{nanos}.txt"));
    let mut body = String::new();
    for p in paths {
        let abs = p.canonicalize().unwrap_or_else(|_| p.clone());
        let s = abs.to_string_lossy();
        let clean = clean_canonical_windows_path(&s);
        body.push_str(&clean);
        body.push('\n');
    }
    if std::fs::write(&tmp, body).is_ok() {
        let _ = std::fs::rename(&tmp, &dst);
    }
}

/// Poll and consume any file paths forwarded to THIS process during an Explorer multi-select burst.
pub fn poll_forwarded_paths() -> Vec<PathBuf> {
    let dir = my_inbox_dir();
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut txt_files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("txt")))
        .collect();
    if txt_files.is_empty() {
        return Vec::new();
    }
    txt_files.sort();
    let mut out = Vec::new();
    for f in txt_files {
        if let Ok(text) = std::fs::read_to_string(&f) {
            for line in text.lines() {
                let t = line.trim();
                if !t.is_empty() {
                    out.push(PathBuf::from(t));
                }
            }
        }
        let _ = std::fs::remove_file(&f);
    }
    out
}

/// Group rapid Explorer multi-select Open launches (within `2000 ms`) into one editor window,
/// while allowing later single double-clicks to open separate independent editor windows.
#[cfg(windows)]
pub fn try_acquire_or_forward(initial_paths: &[PathBuf]) -> Option<InstanceGuard> {
    if std::env::var_os("KALIPEDITOR_CAPTURE_DIR").is_some() || initial_paths.is_empty() {
        return Some(InstanceGuard);
    }

    const BURST_WINDOW_MS: u128 = 350;
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const STILL_ACTIVE: u32 = 259;

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateMutexW(
            lp_mutex_attributes: *mut std::ffi::c_void,
            b_initial_owner: i32,
            lp_name: *const u16,
        ) -> isize;
        fn WaitForSingleObject(h_handle: isize, dw_milliseconds: u32) -> u32;
        fn ReleaseMutex(h_mutex: isize) -> i32;
        fn CloseHandle(h: isize) -> i32;
        fn OpenProcess(dw_desired_access: u32, b_inherit_handle: i32, dw_process_id: u32) -> isize;
        fn GetExitCodeProcess(h_process: isize, lp_exit_code: *mut u32) -> i32;
    }

    let is_pid_alive = |pid: u32| -> bool {
        if pid == 0 || pid == std::process::id() {
            return false;
        }
        unsafe {
            let hp = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if hp == 0 {
                return false;
            }
            let mut code: u32 = 0;
            let ok = GetExitCodeProcess(hp, &mut code) != 0;
            CloseHandle(hp);
            ok && code == STILL_ACTIVE
        }
    };

    const WAIT_OBJECT_0: u32 = 0x0;
    const WAIT_ABANDONED: u32 = 0x80;

    let name: Vec<u16> = "Local\\StollKalipEditoru_BurstLock_v1\0"
        .encode_utf16()
        .collect();
    let mutex = unsafe { CreateMutexW(std::ptr::null_mut(), 0, name.as_ptr()) };
    let mut locked = false;
    if mutex != 0 {
        let wait_res = unsafe { WaitForSingleObject(mutex, 1500) };
        locked = wait_res == WAIT_OBJECT_0 || wait_res == WAIT_ABANDONED;
    }

    let root = ipc_root_dir();
    let _ = std::fs::create_dir_all(&root);

    // Opportunistically sweep stale `pid_*` inbox directories left by terminated/crashed processes
    let my_pid = std::process::id();
    if let Ok(entries) = std::fs::read_dir(&root) {
        for entry in entries.flatten() {
            let fname = entry.file_name();
            if let Some(pid_s) = fname.to_string_lossy().strip_prefix("pid_") {
                if let Ok(pid) = pid_s.parse::<u32>() {
                    if pid != my_pid && !is_pid_alive(pid) {
                        let _ = std::fs::remove_dir_all(entry.path());
                    }
                }
            }
        }
    }

    let burst_file = root.join("burst_owner.txt");
    let now = now_unix_ms();

    let mut forwarded = false;
    if locked {
        if let Ok(content) = std::fs::read_to_string(&burst_file) {
            let mut parts = content.split_whitespace();
            if let (Some(pid_s), Some(ts_s)) = (parts.next(), parts.next()) {
                if let (Ok(owner_pid), Ok(owner_ts)) = (pid_s.parse::<u32>(), ts_s.parse::<u128>()) {
                    if now.saturating_sub(owner_ts) <= BURST_WINDOW_MS && is_pid_alive(owner_pid) {
                        write_forwarded_paths_to_pid(owner_pid, initial_paths);
                        let _ = std::fs::write(&burst_file, format!("{owner_pid} {now}"));
                        forwarded = true;
                    }
                }
            }
        }

        if !forwarded {
            let _ = std::fs::write(&burst_file, format!("{my_pid} {now}"));
        }
    }

    if mutex != 0 {
        unsafe {
            if locked {
                ReleaseMutex(mutex);
            }
            CloseHandle(mutex);
        }
    }

    if forwarded {
        None
    } else {
        Some(InstanceGuard)
    }
}

#[cfg(not(windows))]
pub fn try_acquire_or_forward(_initial_paths: &[PathBuf]) -> Option<InstanceGuard> {
    Some(InstanceGuard)
}

#[cfg(test)]
mod tests {
    use super::clean_canonical_windows_path;

    #[test]
    fn cleans_unc_and_drive_extended_paths() {
        assert_eq!(
            clean_canonical_windows_path(r"\\?\UNC\SERVER\Share\Model 1.shp"),
            r"\\SERVER\Share\Model 1.shp"
        );
        assert_eq!(
            clean_canonical_windows_path(r"\\?\C:\Kaliplar\Ön_40.shp"),
            r"C:\Kaliplar\Ön_40.shp"
        );
        assert_eq!(
            clean_canonical_windows_path(r"D:\Normal\Test.shv"),
            r"D:\Normal\Test.shv"
        );
    }
}
