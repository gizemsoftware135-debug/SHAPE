use std::io::Read;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use crate::i18n::{is_en, tr_en};

pub const CURRENT_VERSION: &str = concat!("v", env!("CARGO_PKG_VERSION"));
pub const GITHUB_REPO_URL: &str = "https://github.com/gokhantr/Stoll-Kalip-Editoru";
pub const GITHUB_API_URL: &str =
    "https://api.github.com/repos/gokhantr/Stoll-Kalip-Editoru/releases/latest";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SelfUpdateState {
    Idle,
    Downloading { downloaded: u64, total: Option<u64> },
    Extracting,
    Installing,
    Restarting,
    Error(String),
}

impl Default for SelfUpdateState {
    fn default() -> Self {
        Self::Idle
    }
}

impl SelfUpdateState {
    pub fn is_busy(&self) -> bool {
        matches!(
            self,
            Self::Downloading { .. } | Self::Extracting | Self::Installing | Self::Restarting
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub tag_name: String,
    pub html_url: String,
    pub download_url: String,
    pub body_notes: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateStatus {
    Idle,
    Checking,
    UpToDate,
    UpdateAvailable(ReleaseInfo),
    Unavailable(String),
}

impl Default for UpdateStatus {
    fn default() -> Self {
        Self::Idle
    }
}

/// Spawn a background thread to check GitHub's latest release via native `winhttp.dll`.
/// Never spawns `powershell.exe` or `curl.exe`.
pub fn spawn_update_check<F>(status: Arc<Mutex<UpdateStatus>>, on_done: F)
where
    F: FnOnce() + Send + 'static,
{
    {
        let mut guard = match status.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        if matches!(*guard, UpdateStatus::Checking) {
            return;
        }
        *guard = UpdateStatus::Checking;
    }

    std::thread::spawn(move || {
        let next = match fetch_latest_release() {
            Ok(info) => {
                if is_newer_version(&info.tag_name, CURRENT_VERSION) {
                    UpdateStatus::UpdateAvailable(info)
                } else {
                    UpdateStatus::UpToDate
                }
            }
            Err(err) => UpdateStatus::Unavailable(err),
        };
        let mut guard = match status.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        *guard = next;
        drop(guard);
        on_done();
    });
}

/// Validate that a URL uses an explicit `https://` or `http://` scheme before invoking ShellExecuteW.
pub fn is_safe_http_url(url: &str) -> bool {
    let trimmed = url.trim();
    trimmed.starts_with("https://") || trimmed.starts_with("http://")
}

/// Fetch and parse GitHub latest release metadata using `GITHUB_API_URL`.
pub fn fetch_latest_release() -> Result<ReleaseInfo, String> {
    let body = winhttp_get_https(
        "api.github.com",
        "/repos/gokhantr/Stoll-Kalip-Editoru/releases/latest",
    )?;
    parse_github_release_json(&body)
}

pub const TELEMETRY_HOST: &str = "kalipeditor-stats.gokhantr.workers.dev";
pub const TELEMETRY_PATH: &str = "/ping";

/// Irreversible daily token derived from random `client_id` + `YYYY-MM-DD` (no PII).
pub fn compute_daily_telemetry_token(client_id: &str, day: &str) -> String {
    let mut h1: u64 = 0xcbf29ce484222325;
    let mut h2: u64 = 0x9e3779b97f4a7c15;
    for b in client_id.as_bytes().iter().chain(b":").chain(day.as_bytes()) {
        h1 ^= *b as u64;
        h1 = h1.wrapping_mul(0x100000001b3);
        h2 ^= (*b as u64).wrapping_add(0x517cc1b727220a95);
        h2 = h2.rotate_left(7).wrapping_mul(0x9e3779b185ebca87);
    }
    format!("{h1:016x}{h2:016x}")
}

/// Send a single anonymous daily startup ping (`token`, `version`) over native WinHTTP.
#[cfg(windows)]
pub fn send_daily_telemetry_ping(daily_token: &str, version: &str) -> Result<(), String> {
    let payload = format!(
        "{{\"token\":\"{}\",\"version\":\"{}\"}}",
        daily_token.replace('"', ""),
        version.replace('"', "")
    );
    let _ = winhttp_request_https(
        "POST",
        TELEMETRY_HOST,
        TELEMETRY_PATH,
        "Content-Type: application/json\r\n",
        Some(payload.as_bytes()),
    )?;
    Ok(())
}

#[cfg(not(windows))]
pub fn send_daily_telemetry_ping(_daily_token: &str, _version: &str) -> Result<(), String> {
    Ok(())
}

/// Format raw Markdown release notes from GitHub's `body` field into a clean, bounded summary.
pub fn format_release_notes_summary(body: &str, max_lines: usize, max_chars: usize) -> String {
    let normalized = body.replace("\r\n", "\n");
    let mut cleaned = String::with_capacity(normalized.len());
    let mut rest = normalized.as_str();
    while let Some(start) = rest.find("<!--") {
        cleaned.push_str(&rest[..start]);
        if let Some(end_rel) = rest[start + 4..].find("-->") {
            rest = &rest[start + 4 + end_rel + 3..];
        } else {
            rest = "";
            break;
        }
    }
    cleaned.push_str(rest);

    let mut lines: Vec<String> = Vec::new();
    for raw_line in cleaned.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let line = if let Some(heading) = trimmed.strip_prefix("###") {
            heading.trim().to_string()
        } else if let Some(heading) = trimmed.strip_prefix("##") {
            heading.trim().to_string()
        } else if let Some(heading) = trimmed.strip_prefix('#') {
            heading.trim().to_string()
        } else if let Some(bullet) = trimmed.strip_prefix("- ").or_else(|| trimmed.strip_prefix("* ")) {
            format!("• {}", bullet.trim())
        } else {
            trimmed.to_string()
        };
        let no_bold = line.replace("**", "");
        if !no_bold.is_empty() {
            lines.push(no_bold);
            if lines.len() >= max_lines {
                break;
            }
        }
    }

    let joined = lines.join("\n");
    if joined.chars().count() <= max_chars {
        return joined;
    }
    let mut out: String = joined.chars().take(max_chars.saturating_sub(3)).collect();
    out.push_str("...");
    out
}

/// Open a URL in the user's default browser without spawning a shell process.
#[cfg(windows)]
pub fn open_url_in_browser(url: &str) {
    if !is_safe_http_url(url) {
        return;
    }
    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteW(
            hwnd: *mut core::ffi::c_void,
            lp_operation: *const u16,
            lp_file: *const u16,
            lp_parameters: *const u16,
            lp_directory: *const u16,
            n_show_cmd: i32,
        ) -> isize;
    }

    let op = to_wide_null("open");
    let target = to_wide_null(url);
    unsafe {
        let _ = ShellExecuteW(
            core::ptr::null_mut(),
            op.as_ptr(),
            target.as_ptr(),
            core::ptr::null(),
            core::ptr::null(),
            1, // SW_SHOWNORMAL
        );
    }
}

#[cfg(not(windows))]
pub fn open_url_in_browser(_url: &str) {}

/// Open a local file (e.g. printable HTML report) with its default handler without spawning `cmd.exe`.
#[cfg(windows)]
pub fn open_local_file(path: &std::path::Path) {
    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteW(
            hwnd: *mut core::ffi::c_void,
            lp_operation: *const u16,
            lp_file: *const u16,
            lp_parameters: *const u16,
            lp_directory: *const u16,
            n_show_cmd: i32,
        ) -> isize;
    }

    let op = to_wide_null("open");
    let target = to_wide_null(&path.to_string_lossy());
    unsafe {
        let _ = ShellExecuteW(
            core::ptr::null_mut(),
            op.as_ptr(),
            target.as_ptr(),
            core::ptr::null(),
            core::ptr::null(),
            1, // SW_SHOWNORMAL
        );
    }
}

#[cfg(not(windows))]
pub fn open_local_file(_path: &std::path::Path) {}

/// Compare semantic version tags (e.g. `"v1.0.1"` > `"v1.0.0"`).
pub fn is_newer_version(latest_tag: &str, current_version: &str) -> bool {
    let parse = |s: &str| -> Option<Vec<u64>> {
        let trimmed = s.trim().trim_start_matches(['v', 'V']);
        let core = trimmed.split(['-', '+']).next().unwrap_or(trimmed);
        if core.is_empty() {
            return None;
        }
        let mut parts = Vec::new();
        for seg in core.split('.') {
            parts.push(seg.parse::<u64>().ok()?);
        }
        Some(parts)
    };

    match (parse(latest_tag), parse(current_version)) {
        (Some(l), Some(c)) => {
            let max_len = l.len().max(c.len());
            for i in 0..max_len {
                let lv = l.get(i).copied().unwrap_or(0);
                let cv = c.get(i).copied().unwrap_or(0);
                if lv != cv {
                    return lv > cv;
                }
            }
            false
        }
        _ => {
            let lt = latest_tag.trim();
            let ct = current_version.trim();
            !lt.is_empty() && !lt.eq_ignore_ascii_case(ct)
        }
    }
}

/// Parse `tag_name`, `html_url`, `body`, and `.exe` `browser_download_url` from GitHub Release JSON.
pub fn parse_github_release_json(json: &str) -> Result<ReleaseInfo, String> {
    let mut tag_name: Option<String> = None;
    let mut html_url: Option<String> = None;
    let mut body_notes: Option<String> = None;
    let mut asset_urls: Vec<String> = Vec::new();

    let bytes = json.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut depth = 0i32;
    let mut assets_array_depth: Option<i32> = None;
    let mut pending_key: Option<(String, i32)> = None;
    let mut expecting_value = false;

    while i < len {
        let b = bytes[i];
        match b {
            b' ' | b'\t' | b'\r' | b'\n' => {
                i += 1;
            }
            b'{' => {
                depth += 1;
                pending_key = None;
                expecting_value = false;
                i += 1;
            }
            b'}' => {
                depth -= 1;
                expecting_value = false;
                i += 1;
            }
            b'[' => {
                if expecting_value {
                    if let Some((ref k, kd)) = pending_key {
                        if k == "assets" && kd == 1 {
                            assets_array_depth = Some(depth + 1);
                        }
                    }
                    pending_key = None;
                    expecting_value = false;
                }
                depth += 1;
                i += 1;
            }
            b']' => {
                if assets_array_depth == Some(depth) {
                    assets_array_depth = None;
                }
                depth -= 1;
                expecting_value = false;
                i += 1;
            }
            b':' => {
                expecting_value = true;
                i += 1;
            }
            b',' => {
                pending_key = None;
                expecting_value = false;
                i += 1;
            }
            b'"' => {
                let (s, next_i) = decode_json_string(json, i)?;
                i = next_i;
                if expecting_value {
                    if let Some((key, kd)) = pending_key.take() {
                        if kd == 1 {
                            match key.as_str() {
                                "tag_name" => tag_name = Some(s),
                                "html_url" => html_url = Some(s),
                                "body" => body_notes = Some(s),
                                _ => {}
                            }
                        } else if assets_array_depth.is_some()
                            && kd >= 2
                            && key == "browser_download_url"
                            && !s.is_empty()
                        {
                            asset_urls.push(s);
                        }
                    }
                    expecting_value = false;
                } else {
                    pending_key = Some((s, depth));
                }
            }
            _ => {
                if expecting_value {
                    pending_key = None;
                    expecting_value = false;
                }
                i += 1;
            }
        }
    }

    let tag = tag_name
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| {
            tr_en(
                "GitHub yanıtında sürüm etiketi (tag_name) bulunamadı.",
                "Release tag (tag_name) not found in GitHub response.",
            )
            .to_string()
        })?;
    let html = html_url
        .filter(|s| !s.trim().is_empty() && is_safe_http_url(s))
        .unwrap_or_else(|| GITHUB_REPO_URL.to_string());
    let exe_url = asset_urls
        .iter()
        .find(|u| is_safe_http_url(u) && u.to_ascii_lowercase().ends_with(".exe"))
        .or_else(|| {
            asset_urls
                .iter()
                .find(|u| is_safe_http_url(u) && u.to_ascii_lowercase().ends_with(".zip"))
        })
        .cloned()
        .unwrap_or_else(|| html.clone());

    Ok(ReleaseInfo {
        tag_name: tag,
        html_url: html,
        download_url: exe_url,
        body_notes: body_notes.unwrap_or_default(),
    })
}

fn decode_json_string(json: &str, start_quote: usize) -> Result<(String, usize), String> {
    let bytes = json.as_bytes();
    let mut out = String::new();
    let mut i = start_quote + 1;

    while i < bytes.len() {
        let b = bytes[i];
        if b == b'"' {
            return Ok((out, i + 1));
        }
        if b == b'\\' {
            i += 1;
            if i >= bytes.len() {
                return Err(tr_en(
                    "Geçersiz JSON kaçış dizisi.",
                    "Invalid JSON escape sequence.",
                )
                .to_string());
            }
            match bytes[i] {
                b'"' => {
                    out.push('"');
                    i += 1;
                }
                b'\\' => {
                    out.push('\\');
                    i += 1;
                }
                b'/' => {
                    out.push('/');
                    i += 1;
                }
                b'b' => {
                    out.push('\u{0008}');
                    i += 1;
                }
                b'f' => {
                    out.push('\u{000C}');
                    i += 1;
                }
                b'n' => {
                    out.push('\n');
                    i += 1;
                }
                b'r' => {
                    out.push('\r');
                    i += 1;
                }
                b't' => {
                    out.push('\t');
                    i += 1;
                }
                b'u' => {
                    let hex = json.get(i + 1..i + 5).ok_or_else(|| {
                        tr_en("Eksik \\uXXXX dizisi.", "Incomplete \\uXXXX sequence.").to_string()
                    })?;
                    let code = u16::from_str_radix(hex, 16).map_err(|_| {
                        tr_en("Geçersiz \\uXXXX dizisi.", "Invalid \\uXXXX sequence.").to_string()
                    })?;
                    i += 5;
                    if (0xD800..=0xDBFF).contains(&code) {
                        if json.as_bytes().get(i..i + 2) == Some(b"\\u") {
                            if let Some(low_hex) = json.get(i + 2..i + 6) {
                                if let Ok(low) = u16::from_str_radix(low_hex, 16) {
                                    if (0xDC00..=0xDFFF).contains(&low) {
                                        let cp = 0x10000
                                            + (((code as u32 - 0xD800) << 10)
                                                | (low as u32 - 0xDC00));
                                        if let Some(ch) = char::from_u32(cp) {
                                            out.push(ch);
                                        }
                                        i += 6;
                                        continue;
                                    }
                                }
                            }
                        }
                    }
                    if let Some(ch) = char::from_u32(code as u32) {
                        out.push(ch);
                    }
                }
                other => {
                    out.push(other as char);
                    i += 1;
                }
            }
        } else {
            let ch = json
                .get(i..)
                .and_then(|s| s.chars().next())
                .ok_or_else(|| {
                    tr_en(
                        "Geçersiz UTF-8 JSON karakteri.",
                        "Invalid UTF-8 JSON character.",
                    )
                    .to_string()
                })?;
            out.push(ch);
            i += ch.len_utf8();
        }
    }

    Err(tr_en("Kapatılmamış JSON metni.", "Unterminated JSON string.").to_string())
}

#[cfg(windows)]
fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(core::iter::once(0)).collect()
}

#[cfg(windows)]
fn winhttp_get_https(host: &str, path: &str) -> Result<String, String> {
    winhttp_request_https(
        "GET",
        host,
        path,
        "Accept: application/vnd.github+json\r\n",
        None,
    )
}

#[cfg(windows)]
fn winhttp_request_https(
    method: &str,
    host: &str,
    path: &str,
    headers: &str,
    body_bytes: Option<&[u8]>,
) -> Result<String, String> {
    use core::ffi::c_void;

    type Hinternet = *mut c_void;
    type Bool = i32;

    const WINHTTP_ACCESS_TYPE_DEFAULT_PROXY: u32 = 0;
    const WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY: u32 = 4;
    const INTERNET_DEFAULT_HTTPS_PORT: u16 = 443;
    const WINHTTP_FLAG_SECURE: u32 = 0x0080_0000;
    const WINHTTP_QUERY_STATUS_CODE: u32 = 19;
    const WINHTTP_QUERY_FLAG_NUMBER: u32 = 0x2000_0000;
    const MAX_BODY_BYTES: usize = 512 * 1024;

    #[link(name = "winhttp")]
    extern "system" {
        fn WinHttpOpen(
            psz_agent_w: *const u16,
            dw_access_type: u32,
            psz_proxy_w: *const u16,
            psz_proxy_bypass_w: *const u16,
            dw_flags: u32,
        ) -> Hinternet;
        fn WinHttpSetTimeouts(
            h_internet: Hinternet,
            n_resolve_timeout: i32,
            n_connect_timeout: i32,
            n_send_timeout: i32,
            n_receive_timeout: i32,
        ) -> Bool;
        fn WinHttpConnect(
            h_session: Hinternet,
            pswz_server_name: *const u16,
            n_server_port: u16,
            dw_reserved: u32,
        ) -> Hinternet;
        fn WinHttpOpenRequest(
            h_connect: Hinternet,
            pwsz_verb: *const u16,
            pwsz_object_name: *const u16,
            pwsz_version: *const u16,
            pwsz_referrer: *const u16,
            ppwsz_accept_types: *const *const u16,
            dw_flags: u32,
        ) -> Hinternet;
        fn WinHttpSendRequest(
            h_request: Hinternet,
            lpsz_headers: *const u16,
            dw_headers_length: u32,
            lp_optional: *mut c_void,
            dw_optional_length: u32,
            dw_total_length: u32,
            dw_context: usize,
        ) -> Bool;
        fn WinHttpReceiveResponse(h_request: Hinternet, lp_reserved: *mut c_void) -> Bool;
        fn WinHttpQueryHeaders(
            h_request: Hinternet,
            dw_info_level: u32,
            pwsz_name: *const u16,
            lp_buffer: *mut c_void,
            lpdw_buffer_length: *mut u32,
            lpdw_index: *mut u32,
        ) -> Bool;
        fn WinHttpQueryDataAvailable(h_request: Hinternet, lpdw_number_of_bytes_available: *mut u32) -> Bool;
        fn WinHttpReadData(
            h_request: Hinternet,
            lp_buffer: *mut c_void,
            dw_number_of_bytes_to_read: u32,
            lpdw_number_of_bytes_read: *mut u32,
        ) -> Bool;
        fn WinHttpCloseHandle(h_internet: Hinternet) -> Bool;
    }

    struct HandleGuard(Hinternet);
    impl Drop for HandleGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    let _ = WinHttpCloseHandle(self.0);
                }
            }
        }
    }

    let agent = to_wide_null("Stoll-Kalip-Editoru/1.0");
    let mut h_session = unsafe {
        WinHttpOpen(
            agent.as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            core::ptr::null(),
            core::ptr::null(),
            0,
        )
    };
    if h_session.is_null() {
        h_session = unsafe {
            WinHttpOpen(
                agent.as_ptr(),
                WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                core::ptr::null(),
                core::ptr::null(),
                0,
            )
        };
    }
    if h_session.is_null() {
        return Err(tr_en(
            "WinHTTP oturumu başlatılamadı.",
            "Failed to initialize WinHTTP session.",
        )
        .to_string());
    }
    let session_guard = HandleGuard(h_session);

    unsafe {
        let _ = WinHttpSetTimeouts(session_guard.0, 5000, 5000, 7000, 7000);
    }

    let host_w = to_wide_null(host);
    let h_connect = unsafe {
        WinHttpConnect(
            session_guard.0,
            host_w.as_ptr(),
            INTERNET_DEFAULT_HTTPS_PORT,
            0,
        )
    };
    if h_connect.is_null() {
        return Err(tr_en(
            "GitHub sunucusuna bağlanılamadı.",
            "Could not connect to GitHub server.",
        )
        .to_string());
    }
    let connect_guard = HandleGuard(h_connect);

    let verb_w = to_wide_null(method);
    let path_w = to_wide_null(path);
    let h_request = unsafe {
        WinHttpOpenRequest(
            connect_guard.0,
            verb_w.as_ptr(),
            path_w.as_ptr(),
            core::ptr::null(),
            core::ptr::null(),
            core::ptr::null(),
            WINHTTP_FLAG_SECURE,
        )
    };
    if h_request.is_null() {
        return Err(tr_en(
            "HTTPS isteği oluşturulamadı.",
            "Failed to create HTTPS request.",
        )
        .to_string());
    }
    let request_guard = HandleGuard(h_request);

    let headers_w = to_wide_null(headers);
    let (opt_ptr, opt_len) = match body_bytes {
        Some(b) if !b.is_empty() => (b.as_ptr() as *mut c_void, b.len() as u32),
        _ => (core::ptr::null_mut(), 0),
    };
    let sent = unsafe {
        WinHttpSendRequest(
            request_guard.0,
            headers_w.as_ptr(),
            u32::MAX,
            opt_ptr,
            opt_len,
            opt_len,
            0,
        )
    };
    if sent == 0 {
        return Err(tr_en(
            "GitHub'a ulaşılamadı (internet bağlantısı yok).",
            "Could not reach GitHub (no internet connection).",
        )
        .to_string());
    }

    if unsafe { WinHttpReceiveResponse(request_guard.0, core::ptr::null_mut()) } == 0 {
        return Err(tr_en(
            "GitHub sunucusundan yanıt alınamadı.",
            "No response received from GitHub server.",
        )
        .to_string());
    }

    let mut status_code: u32 = 0;
    let mut status_size: u32 = core::mem::size_of::<u32>() as u32;
    let qok = unsafe {
        WinHttpQueryHeaders(
            request_guard.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            core::ptr::null(),
            (&mut status_code as *mut u32).cast::<c_void>(),
            &mut status_size,
            core::ptr::null_mut(),
        )
    };
    if qok == 0 {
        return Err(tr_en("HTTP durum kodu okunamadı.", "Could not read HTTP status code.").to_string());
    }
    if status_code != 200 {
        return Err(if is_en() {
            format!("GitHub response code: HTTP {status_code}")
        } else {
            format!("GitHub yanıt kodu: HTTP {status_code}")
        });
    }

    let mut body = Vec::new();
    loop {
        let mut avail: u32 = 0;
        if unsafe { WinHttpQueryDataAvailable(request_guard.0, &mut avail) } == 0 {
            return Err(tr_en("Yanıt verisi okunamadı.", "Could not read response data.").to_string());
        }
        if avail == 0 {
            break;
        }
        let to_read = (avail as usize).min(64 * 1024);
        if body.len() + to_read > MAX_BODY_BYTES {
            return Err(tr_en(
                "GitHub yanıtı beklenenden büyük.",
                "GitHub response is larger than expected.",
            )
            .to_string());
        }
        let mut chunk = vec![0u8; to_read];
        let mut read_bytes: u32 = 0;
        if unsafe {
            WinHttpReadData(
                request_guard.0,
                chunk.as_mut_ptr().cast::<c_void>(),
                to_read as u32,
                &mut read_bytes,
            )
        } == 0
        {
            return Err(tr_en(
                "Veri akışı okunurken hata oluştu.",
                "Error while reading data stream.",
            )
            .to_string());
        }
        if read_bytes == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..read_bytes as usize]);
    }

    String::from_utf8(body).map_err(|_| {
        tr_en(
            "GitHub yanıtı geçerli UTF-8 değil.",
            "GitHub response is not valid UTF-8.",
        )
        .to_string()
    })
}

#[cfg(not(windows))]
fn winhttp_get_https(_host: &str, _path: &str) -> Result<String, String> {
    Err(tr_en(
        "Güncelleme denetimi yalnızca Windows üzerinde desteklenir.",
        "Update checks are only supported on Windows.",
    )
    .to_string())
}

/// Split an `https://` or `http://` URL into `(host, port, path_and_query, is_https)`.
pub fn parse_http_url(url: &str) -> Result<(String, u16, String, bool), String> {
    let trimmed = url.trim();
    let (is_https, rest) = if let Some(r) = trimmed.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = trimmed.strip_prefix("http://") {
        (false, r)
    } else {
        return Err(tr_en(
            "Geçersiz indirme adresi (https:// bekleniyordu).",
            "Invalid download URL (expected https://).",
        )
        .to_string());
    };
    let (authority, path_q) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    if authority.is_empty() {
        return Err(tr_en(
            "İndirme adresinde sunucu adı eksik.",
            "Hostname missing in download URL.",
        )
        .to_string());
    }
    let (host, port) = if let Some(colon) = authority.rfind(':') {
        let p = authority[colon + 1..].parse::<u16>().map_err(|_| {
            tr_en(
                "İndirme adresinde geçersiz port numarası.",
                "Invalid port number in download URL.",
            )
            .to_string()
        })?;
        (&authority[..colon], p)
    } else {
        (authority, if is_https { 443 } else { 80 })
    };
    Ok((host.to_string(), port, path_q.to_string(), is_https))
}

/// Download binary payload over native `winhttp.dll` (follows GitHub HTTPS redirects).
#[cfg(windows)]
fn winhttp_download_binary<F>(url: &str, mut on_progress: F) -> Result<Vec<u8>, String>
where
    F: FnMut(u64, Option<u64>),
{
    use core::ffi::c_void;

    type Hinternet = *mut c_void;
    type Bool = i32;

    const WINHTTP_ACCESS_TYPE_DEFAULT_PROXY: u32 = 0;
    const WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY: u32 = 4;
    const WINHTTP_FLAG_SECURE: u32 = 0x0080_0000;
    const WINHTTP_QUERY_CONTENT_LENGTH: u32 = 5;
    const WINHTTP_QUERY_STATUS_CODE: u32 = 19;
    const WINHTTP_QUERY_FLAG_NUMBER: u32 = 0x2000_0000;
    const MAX_DOWNLOAD_BYTES: usize = 128 * 1024 * 1024;

    #[link(name = "winhttp")]
    extern "system" {
        fn WinHttpOpen(
            psz_agent_w: *const u16,
            dw_access_type: u32,
            psz_proxy_w: *const u16,
            psz_proxy_bypass_w: *const u16,
            dw_flags: u32,
        ) -> Hinternet;
        fn WinHttpSetTimeouts(
            h_internet: Hinternet,
            n_resolve_timeout: i32,
            n_connect_timeout: i32,
            n_send_timeout: i32,
            n_receive_timeout: i32,
        ) -> Bool;
        fn WinHttpConnect(
            h_session: Hinternet,
            pswz_server_name: *const u16,
            n_server_port: u16,
            dw_reserved: u32,
        ) -> Hinternet;
        fn WinHttpOpenRequest(
            h_connect: Hinternet,
            pwsz_verb: *const u16,
            pwsz_object_name: *const u16,
            pwsz_version: *const u16,
            pwsz_referrer: *const u16,
            ppwsz_accept_types: *const *const u16,
            dw_flags: u32,
        ) -> Hinternet;
        fn WinHttpSendRequest(
            h_request: Hinternet,
            lpsz_headers: *const u16,
            dw_headers_length: u32,
            lp_optional: *mut c_void,
            dw_optional_length: u32,
            dw_total_length: u32,
            dw_context: usize,
        ) -> Bool;
        fn WinHttpReceiveResponse(h_request: Hinternet, lp_reserved: *mut c_void) -> Bool;
        fn WinHttpQueryHeaders(
            h_request: Hinternet,
            dw_info_level: u32,
            pwsz_name: *const u16,
            lp_buffer: *mut c_void,
            lpdw_buffer_length: *mut u32,
            lpdw_index: *mut u32,
        ) -> Bool;
        fn WinHttpQueryDataAvailable(
            h_request: Hinternet,
            lpdw_number_of_bytes_available: *mut u32,
        ) -> Bool;
        fn WinHttpReadData(
            h_request: Hinternet,
            lp_buffer: *mut c_void,
            dw_number_of_bytes_to_read: u32,
            lpdw_number_of_bytes_read: *mut u32,
        ) -> Bool;
        fn WinHttpCloseHandle(h_internet: Hinternet) -> Bool;
    }

    struct HandleGuard(Hinternet);
    impl Drop for HandleGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    let _ = WinHttpCloseHandle(self.0);
                }
            }
        }
    }

    let (host, port, path_q, is_https) = parse_http_url(url)?;
    let host_l = host.to_ascii_lowercase();
    let allowed_host = host_l == "github.com" || host_l.ends_with(".githubusercontent.com");
    if !is_https || !allowed_host {
        return Err(if is_en() {
            format!("Blocked unsafe update download URL: {url}")
        } else {
            format!("Güvensiz güncelleme indirme adresi engellendi: {url}")
        });
    }
    let agent = to_wide_null("Stoll-Kalip-Editoru/1.0");
    let mut h_session = unsafe {
        WinHttpOpen(
            agent.as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            core::ptr::null(),
            core::ptr::null(),
            0,
        )
    };
    if h_session.is_null() {
        h_session = unsafe {
            WinHttpOpen(
                agent.as_ptr(),
                WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                core::ptr::null(),
                core::ptr::null(),
                0,
            )
        };
    }
    if h_session.is_null() {
        return Err(tr_en("WinHTTP oturumu açılamadı.", "Failed to open WinHTTP session.").to_string());
    }
    let session_guard = HandleGuard(h_session);
    unsafe {
        let _ = WinHttpSetTimeouts(session_guard.0, 15_000, 15_000, 30_000, 60_000);
    }

    let host_w = to_wide_null(&host);
    let h_connect = unsafe { WinHttpConnect(session_guard.0, host_w.as_ptr(), port, 0) };
    if h_connect.is_null() {
        return Err(tr_en(
            "İndirme sunucusuna bağlanılamadı.",
            "Could not connect to download server.",
        )
        .to_string());
    }
    let connect_guard = HandleGuard(h_connect);

    let verb_w = to_wide_null("GET");
    let path_w = to_wide_null(&path_q);
    let flags = if is_https { WINHTTP_FLAG_SECURE } else { 0 };
    let h_request = unsafe {
        WinHttpOpenRequest(
            connect_guard.0,
            verb_w.as_ptr(),
            path_w.as_ptr(),
            core::ptr::null(),
            core::ptr::null(),
            core::ptr::null(),
            flags,
        )
    };
    if h_request.is_null() {
        return Err(tr_en(
            "İndirme isteği oluşturulamadı.",
            "Failed to create download request.",
        )
        .to_string());
    }
    let request_guard = HandleGuard(h_request);

    let hdr_w = to_wide_null("Accept: application/octet-stream\r\n");
    let send_ok = unsafe {
        WinHttpSendRequest(
            request_guard.0,
            hdr_w.as_ptr(),
            hdr_w.len().saturating_sub(1) as u32,
            core::ptr::null_mut(),
            0,
            0,
            0,
        )
    };
    if send_ok == 0 {
        return Err(tr_en(
            "İndirme isteği gönderilemedi (internet bağlantısını kontrol edin).",
            "Failed to send download request (check internet connection).",
        )
        .to_string());
    }
    if unsafe { WinHttpReceiveResponse(request_guard.0, core::ptr::null_mut()) } == 0 {
        return Err(tr_en(
            "İndirme sunucusundan yanıt alınamadı.",
            "No response from download server.",
        )
        .to_string());
    }

    let mut status_code: u32 = 0;
    let mut status_size: u32 = core::mem::size_of::<u32>() as u32;
    let qok = unsafe {
        WinHttpQueryHeaders(
            request_guard.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            core::ptr::null(),
            (&mut status_code as *mut u32).cast::<c_void>(),
            &mut status_size,
            core::ptr::null_mut(),
        )
    };
    if qok == 0 || status_code != 200 {
        return Err(if is_en() {
            format!("Download failed (HTTP {status_code}).")
        } else {
            format!("İndirme başarısız (HTTP {status_code}).")
        });
    }

    let mut content_len: u32 = 0;
    let mut cl_size: u32 = core::mem::size_of::<u32>() as u32;
    let total = if unsafe {
        WinHttpQueryHeaders(
            request_guard.0,
            WINHTTP_QUERY_CONTENT_LENGTH | WINHTTP_QUERY_FLAG_NUMBER,
            core::ptr::null(),
            (&mut content_len as *mut u32).cast::<c_void>(),
            &mut cl_size,
            core::ptr::null_mut(),
        )
    } != 0
        && content_len > 0
    {
        Some(content_len as u64)
    } else {
        None
    };

    let mut out = Vec::with_capacity(total.unwrap_or(0).min(16 * 1024 * 1024) as usize);
    on_progress(0, total);
    let mut last_reported = 0usize;

    loop {
        let mut avail: u32 = 0;
        if unsafe { WinHttpQueryDataAvailable(request_guard.0, &mut avail) } == 0 {
            return Err(tr_en("İndirme verisi okunamadı.", "Could not read download data.").to_string());
        }
        if avail == 0 {
            break;
        }
        let to_read = (avail as usize).min(64 * 1024);
        if out.len() + to_read > MAX_DOWNLOAD_BYTES {
            return Err(tr_en(
                "İndirilen paket beklenenden büyük.",
                "Downloaded package is larger than expected.",
            )
            .to_string());
        }
        let mut chunk = vec![0u8; to_read];
        let mut read_bytes: u32 = 0;
        if unsafe {
            WinHttpReadData(
                request_guard.0,
                chunk.as_mut_ptr().cast::<c_void>(),
                to_read as u32,
                &mut read_bytes,
            )
        } == 0
        {
            return Err(tr_en("İndirme akışı kesildi.", "Download stream interrupted.").to_string());
        }
        if read_bytes == 0 {
            break;
        }
        out.extend_from_slice(&chunk[..read_bytes as usize]);
        if out.len() - last_reported >= 64 * 1024 {
            last_reported = out.len();
            on_progress(out.len() as u64, total);
        }
    }
    on_progress(out.len() as u64, total);
    Ok(out)
}

#[cfg(not(windows))]
fn winhttp_download_binary<F>(_url: &str, _on_progress: F) -> Result<Vec<u8>, String>
where
    F: FnMut(u64, Option<u64>),
{
    Err(tr_en(
        "Otomatik güncelleme yalnızca Windows üzerinde desteklenir.",
        "Automatic updates are only supported on Windows.",
    )
    .to_string())
}

/// Extract the first `.exe` entry from a standard ZIP archive (Stored or Deflate) using
/// pure Rust (`flate2`), or accept a direct `.exe` payload (`MZ`).
pub fn extract_exe_from_archive_or_raw(bytes: &[u8]) -> Result<Vec<u8>, String> {
    if bytes.starts_with(b"MZ") {
        return Ok(bytes.to_vec());
    }
    if !bytes.starts_with(b"PK\x03\x04") {
        return Err(tr_en(
            "İndirilen paket geçerli bir .zip veya .exe dosyası değil.",
            "Downloaded package is not a valid .zip or .exe file.",
        )
        .to_string());
    }

    let read_u16 = |off: usize| -> Result<u16, String> {
        let s = bytes.get(off..off + 2).ok_or_else(|| {
            tr_en(
                "ZIP arşivi bozuk (eksik başlık).",
                "Corrupt ZIP archive (truncated header).",
            )
            .to_string()
        })?;
        Ok(u16::from_le_bytes([s[0], s[1]]))
    };
    let read_u32 = |off: usize| -> Result<u32, String> {
        let s = bytes.get(off..off + 4).ok_or_else(|| {
            tr_en(
                "ZIP arşivi bozuk (eksik başlık).",
                "Corrupt ZIP archive (truncated header).",
            )
            .to_string()
        })?;
        Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    };

    // Locate End of Central Directory (EOCD: PK\x05\x06) scanning backwards from the end.
    let min_eocd = bytes.len().saturating_sub(65_557);
    let mut eocd_pos = None;
    let mut i = bytes.len().saturating_sub(22);
    loop {
        if bytes.get(i..i + 4) == Some(b"PK\x05\x06") {
            eocd_pos = Some(i);
            break;
        }
        if i <= min_eocd {
            break;
        }
        i -= 1;
    }
    let eocd = eocd_pos.ok_or_else(|| {
        tr_en(
            "ZIP dizin sonu (EOCD) bulunamadı.",
            "ZIP End of Central Directory (EOCD) not found.",
        )
        .to_string()
    })?;
    let entry_count = read_u16(eocd + 10)? as usize;
    let cd_offset = read_u32(eocd + 16)? as usize;

    let mut pos = cd_offset;
    for _ in 0..entry_count {
        if bytes.get(pos..pos + 4) != Some(b"PK\x01\x02") {
            return Err(tr_en(
                "ZIP merkezi dizin kaydı bozuk.",
                "Corrupt ZIP central directory entry.",
            )
            .to_string());
        }
        let method = read_u16(pos + 10)?;
        let comp_size = read_u32(pos + 20)? as usize;
        let uncomp_size = read_u32(pos + 24)? as usize;
        let name_len = read_u16(pos + 28)? as usize;
        let extra_len = read_u16(pos + 30)? as usize;
        let comment_len = read_u16(pos + 32)? as usize;
        let local_hdr_off = read_u32(pos + 42)? as usize;

        let name_bytes = bytes.get(pos + 46..pos + 46 + name_len).ok_or_else(|| {
            tr_en("ZIP dosya adı okunamadı.", "Could not read ZIP entry filename.").to_string()
        })?;
        let name = String::from_utf8_lossy(name_bytes);

        if name.to_ascii_lowercase().ends_with(".exe") {
            if bytes.get(local_hdr_off..local_hdr_off + 4) != Some(b"PK\x03\x04") {
                return Err(tr_en(
                    "ZIP yerel dosya başlığı bozuk.",
                    "Corrupt ZIP local file header.",
                )
                .to_string());
            }
            let l_name_len = read_u16(local_hdr_off + 26)? as usize;
            let l_extra_len = read_u16(local_hdr_off + 28)? as usize;
            let data_start = local_hdr_off + 30 + l_name_len + l_extra_len;
            let data_end = data_start.checked_add(comp_size).ok_or_else(|| {
                tr_en("ZIP veri boyutu taşması.", "ZIP data size overflow.").to_string()
            })?;
            let comp_slice = bytes.get(data_start..data_end).ok_or_else(|| {
                tr_en(
                    "ZIP sıkıştırılmış veri eksik.",
                    "ZIP compressed data truncated.",
                )
                .to_string()
            })?;

            return match method {
                0 => Ok(comp_slice.to_vec()),
                8 => {
                    const MAX_ZIP_EXE_BYTES: usize = 128 * 1024 * 1024;
                    let decoder = flate2::read::DeflateDecoder::new(comp_slice);
                    let mut limited = decoder.take((MAX_ZIP_EXE_BYTES + 1) as u64);
                    let mut out = Vec::with_capacity(uncomp_size.min(64 * 1024 * 1024));
                    limited.read_to_end(&mut out).map_err(|e| {
                        if is_en() {
                            format!("ZIP extraction error: {e}")
                        } else {
                            format!("ZIP açma hatası: {e}")
                        }
                    })?;
                    if out.len() > MAX_ZIP_EXE_BYTES {
                        return Err(tr_en(
                            "ZIP içindeki dosya güvenlik sınırını (128 MB) aşıyor.",
                            "Extracted ZIP binary exceeds safety limit (128 MB).",
                        )
                        .to_string());
                    }
                    Ok(out)
                }
                other => Err(if is_en() {
                    format!("Unsupported ZIP compression method: {other}")
                } else {
                    format!("Desteklenmeyen ZIP sıkıştırma yöntemi: {other}")
                }),
            };
        }

        pos = pos + 46 + name_len + extra_len + comment_len;
    }

    Err(tr_en(
        "ZIP paketi içinde .exe dosyası bulunamadı.",
        "No .exe file found inside ZIP archive.",
    )
    .to_string())
}

/// Verify that downloaded/extracted update bytes are a genuine Stoll Kalıp Editörü PE binary.
pub fn validate_update_exe_bytes(exe: &[u8]) -> Result<(), String> {
    if !exe.starts_with(b"MZ") {
        return Err(tr_en(
            "İndirilen dosya geçerli bir Windows uygulaması (MZ) değil.",
            "Downloaded file is not a valid Windows executable (MZ).",
        )
        .to_string());
    }
    if exe.len() < 500_000 {
        return Err(tr_en(
            "İndirilen dosya eksik veya bozuk görünüyor (boyut çok küçük).",
            "Downloaded file appears incomplete or corrupt (size too small).",
        )
        .to_string());
    }
    const MARKERS: &[&[u8]] = &[
        b"StollKalipEditorMeta",
        b"Stoll_Kalip_Editoru",
        b"stoll_kalip_editoru",
    ];
    if !MARKERS.iter().any(|m| exe.windows(m.len()).any(|w| w == *m)) {
        return Err(tr_en(
            "İndirilen dosya Stoll Kalıp Editörü imzasını taşımıyor.",
            "Downloaded file does not carry the Stoll Shape Editor signature.",
        )
        .to_string());
    }
    Ok(())
}

/// Download the release `.zip`/`.exe`, verify it, replace the running executable (and any
/// M1plus copies that ALREADY have our editor installed — NEVER touching original Stoll),
/// and trigger a clean restart.
pub fn spawn_self_update<F>(
    info: ReleaseInfo,
    reopen_file: Option<PathBuf>,
    custom_defaultform: Option<PathBuf>,
    state: Arc<Mutex<SelfUpdateState>>,
    on_notify: F,
) where
    F: Fn() + Send + Sync + 'static,
{
    {
        let mut g = match state.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        if g.is_busy() {
            return;
        }
        *g = SelfUpdateState::Downloading {
            downloaded: 0,
            total: None,
        };
    }
    on_notify();

    std::thread::spawn(move || {
        let set_state = |next: SelfUpdateState| {
            let mut g = match state.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            *g = next;
            drop(g);
            on_notify();
        };

        let result: Result<(), String> = (|| {
            let payload = winhttp_download_binary(&info.download_url, |downloaded, total| {
                set_state(SelfUpdateState::Downloading { downloaded, total });
            })?;

            set_state(SelfUpdateState::Extracting);
            let exe_bytes = extract_exe_from_archive_or_raw(&payload)?;
            validate_update_exe_bytes(&exe_bytes)?;

            set_state(SelfUpdateState::Installing);
            let safe_tag: String = info
                .tag_name
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' { c } else { '_' })
                .collect();
            let temp_exe = std::env::temp_dir()
                .join(format!("Stoll_Kalip_Editoru_update_{safe_tag}.exe"));
            std::fs::write(&temp_exe, &exe_bytes).map_err(|e| {
                if is_en() {
                    format!("Could not write temporary update file: {e}")
                } else {
                    format!("Geçici güncelleme dosyası yazılamadı: {e}")
                }
            })?;

            let current_exe = std::env::current_exe().map_err(|e| {
                if is_en() {
                    format!("Could not resolve current executable path: {e}")
                } else {
                    format!("Mevcut uygulama yolu alınamadı: {e}")
                }
            })?;

            // Update any OTHER M1plus installations where OUR editor is already installed
            // (NEVER touches OriginalStoll!).
            crate::m1_integration::update_existing_m1_copies_if_ours(
                &temp_exe,
                custom_defaultform.as_deref(),
                Some(&current_exe),
            );

            // Replace current_exe: try direct NTFS rename-while-running first (no UAC needed
            // on Desktop / D:\ / writable folders).
            let old_exe = current_exe.with_extension("exe.old");
            let _ = std::fs::remove_file(&old_exe);
            let direct_ok = if std::fs::rename(&current_exe, &old_exe).is_ok() {
                if std::fs::copy(&temp_exe, &current_exe).is_ok() {
                    true
                } else {
                    let _ = std::fs::rename(&old_exe, &current_exe);
                    false
                }
            } else {
                false
            };

            if direct_ok {
                let _ = std::fs::remove_file(&temp_exe);
                let mut cmd = std::process::Command::new(&current_exe);
                cmd.arg("--cleanup-old").arg(&old_exe);
                if let Some(ref f) = reopen_file {
                    if f.is_file() {
                        cmd.arg(f);
                    }
                }
                cmd.spawn().map_err(|e| {
                    if is_en() {
                        format!("Could not launch new version: {e}")
                    } else {
                        format!("Yeni sürüm başlatılamadı: {e}")
                    }
                })?;
                Ok(())
            } else {
                // Protected folder (e.g. `Program Files\Stoll\M1plus\...\bin\vecformeditor.exe`):
                // launch the downloaded temp exe elevated so it waits for us to exit, replaces
                // current_exe, and relaunches it.
                let pid = std::process::id();
                let target_s = current_exe.to_string_lossy();
                let mut args = format!(
                    "--self-update-replace \"{}\" {}",
                    target_s.trim_end_matches('\\'),
                    pid
                );
                if let Some(ref f) = reopen_file {
                    if f.is_file() {
                        let fs = f.to_string_lossy();
                        args.push_str(&format!(" \"{}\"", fs.trim_end_matches('\\')));
                    }
                }
                crate::m1_integration::launch_elevated_detached(&temp_exe, &args)?;
                Ok(())
            }
        })();

        match result {
            Ok(()) => set_state(SelfUpdateState::Restarting),
            Err(err) => set_state(SelfUpdateState::Error(err)),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_comparison_handles_tags_and_prefixes() {
        assert!(is_newer_version("v1.0.1", "v1.0.0"));
        assert!(is_newer_version("1.1.0", "v1.0.0"));
        assert!(is_newer_version("v2.0.0", "v1.9.9"));
        assert!(!is_newer_version("v1.0.0", "v1.0.0"));
        assert!(!is_newer_version("1.0.0", "v1.0.0"));
        assert!(!is_newer_version("v0.9.9", "v1.0.0"));
        assert!(is_newer_version("v1.0.1-beta", "v1.0.0"));
    }

    #[test]
    fn parses_github_release_json_and_picks_exe_asset() {
        let sample = r#"{
            "url": "https://api.github.com/repos/gokhantr/Stoll-Kalip-Editoru/releases/1",
            "html_url": "https://github.com/gokhantr/Stoll-Kalip-Editoru/releases/tag/v1.0.1",
            "author": {
                "login": "gokhantr",
                "html_url": "https://github.com/gokhantr"
            },
            "tag_name": "v1.0.1",
            "body": "Kavis ve kopyala/yapıştır düzeltmeleri.\nYeni ikon eklendi.",
            "assets": [
                {
                    "name": "checksums.txt",
                    "browser_download_url": "https://github.com/gokhantr/Stoll-Kalip-Editoru/releases/download/v1.0.1/checksums.txt"
                },
                {
                    "name": "Stoll_Kalip_Editoru.exe",
                    "browser_download_url": "https://github.com/gokhantr/Stoll-Kalip-Editoru/releases/download/v1.0.1/Stoll_Kalip_Editoru.exe"
                }
            ]
        }"#;

        let parsed = parse_github_release_json(sample).unwrap();
        assert_eq!(parsed.tag_name, "v1.0.1");
        assert_eq!(
            parsed.html_url,
            "https://github.com/gokhantr/Stoll-Kalip-Editoru/releases/tag/v1.0.1"
        );
        assert_eq!(
            parsed.download_url,
            "https://github.com/gokhantr/Stoll-Kalip-Editoru/releases/download/v1.0.1/Stoll_Kalip_Editoru.exe"
        );
        assert!(parsed.body_notes.contains("Kavis ve kopyala"));

        let summary = format_release_notes_summary(
            "<!-- comment -->\r\n### Yenilikler\r\n- **Kavis** düzeltildi\r\n* İkon eklendi\r\n",
            6,
            200,
        );
        assert_eq!(summary, "Yenilikler\n• Kavis düzeltildi\n• İkon eklendi");
    }

    #[test]
    fn extract_exe_from_deflated_zip_and_parse_url() {
        use flate2::write::DeflateEncoder;
        use flate2::Compression;
        use std::io::Write;

        let (h, port, pq, https) = parse_http_url(
            "https://github.com/gokhantr/Stoll-Kalip-Editoru/releases/download/v1.1.4/Stoll_Kalip_Editoru_v1.1.4.zip",
        )
        .unwrap();
        assert_eq!(h, "github.com");
        assert_eq!(port, 443);
        assert!(https);
        assert!(pq.ends_with(".zip"));

        // Build a valid minimal deflated ZIP containing `Stoll_Kalip_Editoru_v1.1.4.exe`
        let mut fake_exe = vec![0u8; 600_000];
        fake_exe[0] = b'M';
        fake_exe[1] = b'Z';
        fake_exe[100..119].copy_from_slice(b"stoll_kalip_editoru");

        let mut enc = DeflateEncoder::new(Vec::new(), Compression::fast());
        enc.write_all(&fake_exe).unwrap();
        let comp = enc.finish().unwrap();

        let fname = b"Stoll_Kalip_Editoru_v1.1.4.exe";
        let mut zip = Vec::new();
        // Local File Header
        zip.extend_from_slice(b"PK\x03\x04");
        zip.extend_from_slice(&20u16.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&8u16.to_le_bytes()); // Deflate
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&0u32.to_le_bytes());
        zip.extend_from_slice(&(comp.len() as u32).to_le_bytes());
        zip.extend_from_slice(&(fake_exe.len() as u32).to_le_bytes());
        zip.extend_from_slice(&(fname.len() as u16).to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(fname);
        zip.extend_from_slice(&comp);

        let cd_offset = zip.len() as u32;
        // Central Directory Entry
        zip.extend_from_slice(b"PK\x01\x02");
        zip.extend_from_slice(&20u16.to_le_bytes());
        zip.extend_from_slice(&20u16.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&8u16.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&0u32.to_le_bytes());
        zip.extend_from_slice(&(comp.len() as u32).to_le_bytes());
        zip.extend_from_slice(&(fake_exe.len() as u32).to_le_bytes());
        zip.extend_from_slice(&(fname.len() as u16).to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&0u32.to_le_bytes());
        zip.extend_from_slice(&0u32.to_le_bytes());
        zip.extend_from_slice(fname);
        let cd_size = (zip.len() as u32) - cd_offset;

        // End of Central Directory
        zip.extend_from_slice(b"PK\x05\x06");
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&1u16.to_le_bytes());
        zip.extend_from_slice(&1u16.to_le_bytes());
        zip.extend_from_slice(&cd_size.to_le_bytes());
        zip.extend_from_slice(&cd_offset.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());

        let extracted = extract_exe_from_archive_or_raw(&zip).unwrap();
        assert_eq!(extracted.len(), fake_exe.len());
        validate_update_exe_bytes(&extracted).unwrap();
    }
}
