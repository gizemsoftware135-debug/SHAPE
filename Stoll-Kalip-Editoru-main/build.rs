use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/app.ico");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    // On non-MSVC Windows builds (e.g. local gnullvm without Windows SDK rc.exe),
    // synthesize a standard Win32 `.res` file directly from `assets/app.ico` so `rust-lld.exe`
    // embeds both the application icon and `asInvoker` manifest into the executable.
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") {
        let (Ok(manifest_dir), Ok(out_dir)) = (env::var("CARGO_MANIFEST_DIR"), env::var("OUT_DIR"))
        else {
            return;
        };
        let ico_path = Path::new(&manifest_dir).join("assets").join("app.ico");
        let res_path = Path::new(&out_dir).join("app.res");
        let pkg_ver = env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "1.1.8".to_string());
        let ver_major = env::var("CARGO_PKG_VERSION_MAJOR").unwrap_or_else(|_| "1".to_string());
        let ver_minor = env::var("CARGO_PKG_VERSION_MINOR").unwrap_or_else(|_| "1".to_string());
        let ver_patch = env::var("CARGO_PKG_VERSION_PATCH").unwrap_or_else(|_| "8".to_string());
        let ver_quad_dots = format!("{ver_major}.{ver_minor}.{ver_patch}.0");
        let _ = pkg_ver;
        let manifest_xml = format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity version="{ver_quad_dots}" processorArchitecture="*" name="GokhanYucel.StollKalipEditoru" type="win32"/>
  <description>Stoll .shp / .shv Kalıp Editörü</description>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
</assembly>
"#
        );
        if write_win32_res_from_ico(&ico_path, manifest_xml.as_bytes(), &res_path) {
            println!(
                "cargo:rustc-link-arg-bin=Stoll_Kalip_Editoru={}",
                res_path.display()
            );
        }
        return;
    }

    let Some(rc_exe) = find_rc_exe() else {
        return;
    };

    let Ok(manifest_dir) = env::var("CARGO_MANIFEST_DIR") else {
        return;
    };
    let Ok(out_dir) = env::var("OUT_DIR") else {
        return;
    };

    let ico_path = Path::new(&manifest_dir).join("assets").join("app.ico");
    if !ico_path.exists() {
        return;
    }

    let out_path = Path::new(&out_dir);
    let manifest_path = out_path.join("app.manifest");
    let rc_path = out_path.join("app.rc");
    let res_path = out_path.join("app.res");

    let pkg_ver = env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "1.0.1".to_string());
    let ver_major = env::var("CARGO_PKG_VERSION_MAJOR").unwrap_or_else(|_| "1".to_string());
    let ver_minor = env::var("CARGO_PKG_VERSION_MINOR").unwrap_or_else(|_| "0".to_string());
    let ver_patch = env::var("CARGO_PKG_VERSION_PATCH").unwrap_or_else(|_| "1".to_string());
    let ver_quad_dots = format!("{ver_major}.{ver_minor}.{ver_patch}.0");
    let ver_quad_commas = format!("{ver_major},{ver_minor},{ver_patch},0");

    let manifest_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity version="{ver_quad_dots}" processorArchitecture="*" name="GokhanYucel.StollKalipEditoru" type="win32"/>
  <description>Stoll .shp / .shv Kalıp Editörü</description>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
</assembly>
"#
    );

    if std::fs::write(&manifest_path, manifest_xml.as_bytes()).is_err() {
        return;
    }

    let ico_escaped = ico_path.to_string_lossy().replace('\\', "\\\\");
    let manifest_escaped = manifest_path.to_string_lossy().replace('\\', "\\\\");

    let rc_text = format!(
        "1 ICON \"{ico_escaped}\"\r\n\
         1 24 \"{manifest_escaped}\"\r\n\
         1 VERSIONINFO\r\n\
         FILEVERSION {ver_quad_commas}\r\n\
         PRODUCTVERSION {ver_quad_commas}\r\n\
         FILEFLAGSMASK 0x3fL\r\n\
         FILEFLAGS 0x0L\r\n\
         FILEOS 0x40004L\r\n\
         FILETYPE 0x1L\r\n\
         FILESUBTYPE 0x0L\r\n\
         BEGIN\r\n\
           BLOCK \"StringFileInfo\"\r\n\
           BEGIN\r\n\
             BLOCK \"040904B0\"\r\n\
             BEGIN\r\n\
               VALUE \"CompanyName\", \"Gökhan Yücel\"\r\n\
               VALUE \"FileDescription\", \"Stoll .shp / .shv Kalıp Editörü\"\r\n\
               VALUE \"FileVersion\", \"{pkg_ver}\"\r\n\
               VALUE \"InternalName\", \"Stoll_Kalip_Editoru\"\r\n\
               VALUE \"LegalCopyright\", \"Copyright (c) 2026 Gökhan\"\r\n\
               VALUE \"OriginalFilename\", \"Stoll_Kalip_Editoru.exe\"\r\n\
               VALUE \"ProductName\", \"Stoll Kalıp Editörü\"\r\n\
               VALUE \"ProductVersion\", \"{pkg_ver}\"\r\n\
             END\r\n\
           END\r\n\
           BLOCK \"VarFileInfo\"\r\n\
           BEGIN\r\n\
             VALUE \"Translation\", 0x0409, 1200\r\n\
           END\r\n\
         END\r\n"
    );

    // Write UTF-16LE with BOM so rc.exe preserves Turkish Unicode strings cleanly.
    let mut utf16_bytes = Vec::with_capacity(2 + rc_text.len() * 2);
    utf16_bytes.extend_from_slice(&[0xFF, 0xFE]);
    for unit in rc_text.encode_utf16() {
        utf16_bytes.extend_from_slice(&unit.to_le_bytes());
    }
    if std::fs::write(&rc_path, &utf16_bytes).is_err() {
        return;
    }

    let status = Command::new(&rc_exe)
        .arg("/nologo")
        .arg("/fo")
        .arg(&res_path)
        .arg(&rc_path)
        .status();

    if let Ok(st) = status {
        if st.success() && res_path.exists() {
            println!("cargo:rustc-link-arg-bins={}", res_path.display());
        }
    }
}

fn find_rc_exe() -> Option<PathBuf> {
    if let Ok(path_var) = env::var("PATH") {
        for dir in env::split_paths(&path_var) {
            let candidate = dir.join("rc.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    if let Ok(sdk_dir) = env::var("WindowsSdkDir") {
        if let Some(found) = find_rc_in_kits_bin(&PathBuf::from(sdk_dir).join("bin")) {
            return Some(found);
        }
    }

    for root in [
        r"C:\Program Files (x86)\Windows Kits\10\bin",
        r"C:\Program Files\Windows Kits\10\bin",
    ] {
        if let Some(found) = find_rc_in_kits_bin(Path::new(root)) {
            return Some(found);
        }
    }

    None
}

fn find_rc_in_kits_bin(bin_dir: &Path) -> Option<PathBuf> {
    let entries = std::fs::read_dir(bin_dir).ok()?;
    let mut candidates: Vec<(String, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            let rc = p.join("x64").join("rc.exe");
            if rc.is_file() {
                let ver = entry.file_name().to_string_lossy().into_owned();
                candidates.push((ver, rc));
            }
        }
    }
    candidates.sort_by(|a, b| b.0.cmp(&a.0));
    candidates.into_iter().next().map(|(_, p)| p)
}

fn push_res_entry(out: &mut Vec<u8>, res_type: u16, res_id: u16, data: &[u8]) {
    let data_size = data.len() as u32;
    let header_size: u32 = 32; // fixed header + 2 ordinal DWORDs + 4 fixed fields
    out.extend_from_slice(&data_size.to_le_bytes());
    out.extend_from_slice(&header_size.to_le_bytes());
    // Type ordinal
    out.extend_from_slice(&0xffffu16.to_le_bytes());
    out.extend_from_slice(&res_type.to_le_bytes());
    // Name ordinal
    out.extend_from_slice(&0xffffu16.to_le_bytes());
    out.extend_from_slice(&res_id.to_le_bytes());
    // DataVersion (u32), MemoryFlags (u16), LanguageId (u16), Version (u32), Characteristics (u32)
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0x0030u16.to_le_bytes()); // MOVEABLE | PURE
    out.extend_from_slice(&0x0409u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(data);
    while out.len() % 4 != 0 {
        out.push(0);
    }
}

fn write_win32_res_from_ico(ico_path: &Path, manifest_xml: &[u8], res_path: &Path) -> bool {
    let Ok(ico) = std::fs::read(ico_path) else {
        return false;
    };
    if ico.len() < 6 {
        return false;
    }
    let reserved = u16::from_le_bytes([ico[0], ico[1]]);
    let ico_type = u16::from_le_bytes([ico[2], ico[3]]);
    let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    if reserved != 0 || ico_type != 1 || count == 0 || ico.len() < 6 + count * 16 {
        return false;
    }

    let mut res = Vec::with_capacity(ico.len() + manifest_xml.len() + 512);
    // Empty 32-byte Win32 `.res` sentinel header
    res.extend_from_slice(&0u32.to_le_bytes()); // DataSize = 0
    res.extend_from_slice(&32u32.to_le_bytes()); // HeaderSize = 32
    res.extend_from_slice(&0xffffu16.to_le_bytes());
    res.extend_from_slice(&0u16.to_le_bytes());
    res.extend_from_slice(&0xffffu16.to_le_bytes());
    res.extend_from_slice(&0u16.to_le_bytes());
    res.extend_from_slice(&[0u8; 16]);

    // Build RT_GROUP_ICON (type 14, id 1) while emitting each RT_ICON (type 3, id 1..=count)
    let mut grp = Vec::with_capacity(6 + count * 14);
    grp.extend_from_slice(&ico[0..6]); // ICONDIR header
    for i in 0..count {
        let e = 6 + i * 16;
        let bytes_in_res =
            u32::from_le_bytes([ico[e + 8], ico[e + 9], ico[e + 10], ico[e + 11]]) as usize;
        let img_offset =
            u32::from_le_bytes([ico[e + 12], ico[e + 13], ico[e + 14], ico[e + 15]]) as usize;
        if img_offset.saturating_add(bytes_in_res) > ico.len() {
            return false;
        }
        let icon_id = (i + 1) as u16;
        push_res_entry(&mut res, 3, icon_id, &ico[img_offset..img_offset + bytes_in_res]);
        // GRPICONDIRENTRY: first 12 bytes identical to ICONDIRENTRY + u16 resource ID
        grp.extend_from_slice(&ico[e..e + 12]);
        grp.extend_from_slice(&icon_id.to_le_bytes());
    }
    push_res_entry(&mut res, 14, 1, &grp);
    push_res_entry(&mut res, 24, 1, manifest_xml);

    std::fs::write(res_path, &res).is_ok()
}
