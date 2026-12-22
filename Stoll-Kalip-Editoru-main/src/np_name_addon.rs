//! M1plus Stitch Length (NP) Custom Name Add-on (`KLNP01`).
//!
//! Bridges per-line `[NPF:<name>]` / `[NPB:<name>]` tags stored inside `[Kante] Kommentar`
//! (100% native Stoll `.shp` compatible) from `formplazieren.dll` to `mdvutil.dll!InsertNewMlEntryCenti`,
//! so M1plus populates the Stitch Length table with the user's custom description instead of `"FF"` / `"K&W"`.
//!
//! Safety guarantees:
//! - Uses dynamic PE import/export/pattern scanning (no hardcoded version RVAs).
//! - Appends a dedicated 4 KB pure-PIC `.klnp` section (zero base relocations, zero globals, zero heap allocations).
//! - Neutralizes any base relocation overlapping the 6-byte patched `call dword ptr [IAT]` sites (ASLR-safe).
//! - Preserves exact original backups (`formplazieren_orj.dll`, `mdvutil_orj.dll`) and never overwrites a valid backup.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

pub const FORMPLAZIEREN_DLL: &str = "formplazieren.dll";
pub const FORMPLAZIEREN_BACKUP: &str = "formplazieren_orj.dll";
pub const MDVUTIL_DLL: &str = "mdvutil.dll";
pub const MDVUTIL_BACKUP: &str = "mdvutil_orj.dll";
pub const MODULEARR_DLL: &str = "modulearr.dll";
pub const MODULEARR_BACKUP: &str = "modulearr_orj.dll";
pub const MDS2SIN_DLL: &str = "mds2sin.dll";
pub const MDS2SIN_BACKUP: &str = "mds2sin_orj.dll";

const KLNP_SECTION_NAME: &[u8; 8] = b".klnp\0\0\0";
pub const KLNP_MARKER: &[u8; 8] = b"KLNP04\0\0";
const KLDS_SECTION_NAME: &[u8; 8] = b".klds\0\0\0";
pub const KLDS_MARKER: &[u8; 8] = b"KLDS18\0\0";
const KLSN_SECTION_NAME: &[u8; 8] = b".klsn\0\0\0";
pub const KLSN_MARKER: &[u8; 8] = b"KLSN01\0\0";
const CAVE_LEN: usize = 0x1000;

fn is_permission_io_err(e: &std::io::Error) -> bool {
    e.kind() == std::io::ErrorKind::PermissionDenied || e.raw_os_error() == Some(5)
}

fn localized_io_err(prefix_tr: &'static str, prefix_en: &'static str, e: &std::io::Error) -> String {
    let base = crate::i18n::tr_en(prefix_tr, prefix_en);
    let reason = if is_permission_io_err(e) {
        crate::i18n::tr_en(
            "Yönetici izni gerekiyor.",
            "Administrator permission required.",
        )
        .to_string()
    } else if e.raw_os_error() == Some(32) || e.raw_os_error() == Some(33) {
        crate::i18n::tr_en(
            "M1plus veya başka bir program dosyayı kullanıyor olabilir. Lütfen kapatıp tekrar deneyin.",
            "M1plus or another program may be using the file. Please close it and try again.",
        )
        .to_string()
    } else {
        e.to_string()
    };
    format!("{base} {reason}")
}

#[derive(Clone, Debug)]
struct PeSection {
    name: [u8; 8],
    vsize: u32,
    va: u32,
    rsize: u32,
    roff: u32,
}

struct PeInfo {
    e_lfanew: usize,
    num_sec: u16,
    opt_hdr_size: usize,
    image_base: u32,
    sec_align: u32,
    file_align: u32,
    size_of_image: u32,
    size_of_headers: u32,
    exp_rva: u32,
    imp_rva: u32,
    reloc_rva: u32,
    reloc_sz: u32,
    sections: Vec<PeSection>,
}

fn rd_u16(b: &[u8], off: usize) -> Option<u16> {
    b.get(off..off + 2).map(|s| u16::from_le_bytes(s.try_into().unwrap()))
}
fn rd_u32(b: &[u8], off: usize) -> Option<u32> {
    b.get(off..off + 4).map(|s| u32::from_le_bytes(s.try_into().unwrap()))
}
fn rd_cstr(b: &[u8], off: usize) -> Option<&str> {
    let slice = b.get(off..)?;
    let end = slice.iter().position(|&c| c == 0)?;
    std::str::from_utf8(&slice[..end]).ok()
}

fn parse_pe(buf: &[u8]) -> Option<PeInfo> {
    if buf.len() < 0x100 || &buf[0..2] != b"MZ" {
        return None;
    }
    let e_lfanew = rd_u32(buf, 0x3c)? as usize;
    if buf.get(e_lfanew..e_lfanew + 4) != Some(b"PE\0\0") {
        return None;
    }
    let num_sec = rd_u16(buf, e_lfanew + 6)?;
    let opt_hdr_size = rd_u16(buf, e_lfanew + 20)? as usize;
    let opt = e_lfanew + 24;
    if rd_u16(buf, opt)? != 0x010b {
        return None; // PE32 (x86) only
    }
    let image_base = rd_u32(buf, opt + 28)?;
    let sec_align = rd_u32(buf, opt + 32)?;
    let file_align = rd_u32(buf, opt + 36)?;
    let size_of_image = rd_u32(buf, opt + 56)?;
    let size_of_headers = rd_u32(buf, opt + 60)?;
    let exp_rva = rd_u32(buf, opt + 96)?;
    let imp_rva = rd_u32(buf, opt + 104)?;
    let reloc_rva = rd_u32(buf, opt + 136)?;
    let reloc_sz = rd_u32(buf, opt + 140)?;

    let mut sections = Vec::with_capacity(num_sec as usize);
    let sec_start = opt + opt_hdr_size;
    for i in 0..num_sec as usize {
        let so = sec_start + i * 40;
        let name: [u8; 8] = buf.get(so..so + 8)?.try_into().ok()?;
        let vsize = rd_u32(buf, so + 8)?;
        let va = rd_u32(buf, so + 12)?;
        let rsize = rd_u32(buf, so + 16)?;
        let roff = rd_u32(buf, so + 20)?;
        sections.push(PeSection { name, vsize, va, rsize, roff });
    }
    Some(PeInfo {
        e_lfanew,
        num_sec,
        opt_hdr_size,
        image_base,
        sec_align,
        file_align,
        size_of_image,
        size_of_headers,
        exp_rva,
        imp_rva,
        reloc_rva,
        reloc_sz,
        sections,
    })
}

impl PeInfo {
    fn rva_to_off(&self, rva: u32) -> Option<usize> {
        for s in &self.sections {
            let span = s.vsize.max(s.rsize);
            if rva >= s.va && rva < s.va.saturating_add(span) {
                return Some((s.roff + (rva - s.va)) as usize);
            }
        }
        None
    }

    fn text_section(&self) -> Option<&PeSection> {
        self.sections.iter().find(|s| &s.name[..5] == b".text")
    }

    fn has_section(&self, name: &[u8; 8]) -> bool {
        self.sections.iter().any(|s| &s.name == name)
    }

    /// Find the IAT slot RVA for a specific `(dll_substring, name_substring_or_ordinal)`.
    fn find_iat_rva(&self, buf: &[u8], dll_match: &str, sym_match: &str, ord_match: Option<u16>) -> Option<u32> {
        if self.imp_rva == 0 {
            return None;
        }
        let mut io = self.rva_to_off(self.imp_rva)?;
        let dll_low = dll_match.to_ascii_lowercase();
        loop {
            let ilt = rd_u32(buf, io)?;
            let dll_rva = rd_u32(buf, io + 12)?;
            let ft = rd_u32(buf, io + 16)?;
            if dll_rva == 0 {
                break;
            }
            let dll_name = rd_cstr(buf, self.rva_to_off(dll_rva)?)?.to_ascii_lowercase();
            if dll_name.contains(&dll_low) {
                let src_rva = if ilt != 0 { ilt } else { ft };
                let mut so = self.rva_to_off(src_rva)?;
                let mut idx: u32 = 0;
                loop {
                    let val = rd_u32(buf, so)?;
                    if val == 0 {
                        break;
                    }
                    if (val & 0x8000_0000) != 0 {
                        if let Some(want_ord) = ord_match {
                            if (val & 0xFFFF) as u16 == want_ord {
                                return Some(ft + idx * 4);
                            }
                        }
                    } else if ord_match.is_none() {
                        if let Some(ho) = self.rva_to_off(val) {
                            if let Some(fn_name) = rd_cstr(buf, ho + 2) {
                                if fn_name.contains(sym_match) {
                                    return Some(ft + idx * 4);
                                }
                            }
                        }
                    }
                    so += 4;
                    idx += 1;
                }
            }
            io += 20;
        }
        None
    }

    fn find_export_rva(&self, buf: &[u8], sym_match: &str) -> Option<u32> {
        if self.exp_rva == 0 {
            return None;
        }
        let eo = self.rva_to_off(self.exp_rva)?;
        let n_names = rd_u32(buf, eo + 24)? as usize;
        let addr_off = self.rva_to_off(rd_u32(buf, eo + 28)?)?;
        let name_off = self.rva_to_off(rd_u32(buf, eo + 32)?)?;
        let ord_off = self.rva_to_off(rd_u32(buf, eo + 36)?)?;
        for i in 0..n_names {
            let nr = rd_u32(buf, name_off + i * 4)?;
            let nm = rd_cstr(buf, self.rva_to_off(nr)?)?;
            if nm.contains(sym_match) {
                let ord = rd_u16(buf, ord_off + i * 2)? as usize;
                return rd_u32(buf, addr_off + ord * 4);
            }
        }
        None
    }
}

fn align_up(v: u32, a: u32) -> u32 {
    if a == 0 {
        v
    } else {
        (v + a - 1) & !(a - 1)
    }
}

fn clear_relocs_in_range(buf: &mut [u8], pe: &PeInfo, rva_start: u32, len: usize) -> usize {
    if pe.reloc_rva == 0 || pe.reloc_sz == 0 {
        return 0;
    }
    let Some(reloc_off) = pe.rva_to_off(pe.reloc_rva) else {
        return 0;
    };
    let rva_end = rva_start + len as u32;
    let mut cleared = 0usize;
    let mut pos = reloc_off;
    let end = (reloc_off + pe.reloc_sz as usize).min(buf.len());
    while pos + 8 <= end {
        let page_rva = u32::from_le_bytes(buf[pos..pos + 4].try_into().unwrap());
        let block_sz = u32::from_le_bytes(buf[pos + 4..pos + 8].try_into().unwrap()) as usize;
        if block_sz < 8 || pos + block_sz > end {
            break;
        }
        let n_entries = (block_sz - 8) / 2;
        for i in 0..n_entries {
            let e_off = pos + 8 + i * 2;
            let entry = u16::from_le_bytes(buf[e_off..e_off + 2].try_into().unwrap());
            let rtype = entry >> 12;
            let roff = (entry & 0x0fff) as u32;
            if rtype == 3 {
                let target_rva = page_rva + roff;
                if target_rva + 4 > rva_start && target_rva < rva_end {
                    buf[e_off..e_off + 2].copy_from_slice(&0u16.to_le_bytes());
                    cleared += 1;
                }
            }
        }
        pos += block_sz;
    }
    cleared
}

fn append_section(
    out: &mut Vec<u8>,
    pe: &PeInfo,
    sec_name: &[u8; 8],
    code: &[u8],
) -> Result<u32, String> {
    if code.len() > CAVE_LEN {
        return Err(format!("Eklenti bölüm boyutu aşıldı ({}/{CAVE_LEN}).", code.len()));
    }
    let new_sec_off = pe.e_lfanew + 24 + pe.opt_hdr_size + (pe.num_sec as usize) * 40;
    let first_raw = pe.sections.iter().map(|s| s.roff).min().unwrap_or(0) as usize;
    let hdr_limit = first_raw.min(pe.size_of_headers as usize);
    if new_sec_off + 40 > hdr_limit {
        return Err("PE başlığında yeni bölüm için yer yok.".to_string());
    }
    let new_rva = align_up(pe.size_of_image, pe.sec_align);
    let new_raw_off = align_up(out.len() as u32, pe.file_align);
    if (new_raw_off as usize) > out.len() {
        out.resize(new_raw_off as usize, 0);
    }
    let new_size_of_image = align_up(new_rva + CAVE_LEN as u32, pe.sec_align);

    out[pe.e_lfanew + 6..pe.e_lfanew + 8].copy_from_slice(&(pe.num_sec + 1).to_le_bytes());
    out[pe.e_lfanew + 24 + 56..pe.e_lfanew + 24 + 60]
        .copy_from_slice(&new_size_of_image.to_le_bytes());

    let mut sec = [0u8; 40];
    sec[0..8].copy_from_slice(sec_name);
    sec[8..12].copy_from_slice(&(CAVE_LEN as u32).to_le_bytes());
    sec[12..16].copy_from_slice(&new_rva.to_le_bytes());
    sec[16..20].copy_from_slice(&(CAVE_LEN as u32).to_le_bytes());
    sec[20..24].copy_from_slice(&new_raw_off.to_le_bytes());
    sec[36..40].copy_from_slice(&0x6000_0020u32.to_le_bytes()); // CODE | EXECUTE | READ
    out[new_sec_off..new_sec_off + 40].copy_from_slice(&sec);

    let mut sec_data = vec![0u8; CAVE_LEN];
    sec_data[..code.len()].copy_from_slice(code);
    out.extend_from_slice(&sec_data);
    Ok(new_rva)
}

fn append_klnp_section(out: &mut Vec<u8>, pe: &PeInfo, code: &[u8]) -> Result<u32, String> {
    append_section(out, pe, KLNP_SECTION_NAME, code)
}

/// Tiny x86 assembler targeting a section starting at `base_rva` (all internal jumps are relative).
struct Asm {
    base_rva: u32,
    code: Vec<u8>,
}

impl Asm {
    fn new(base_rva: u32) -> Self {
        Self { base_rva, code: Vec::with_capacity(1024) }
    }
    fn cur_rva(&self) -> u32 {
        self.base_rva + self.code.len() as u32
    }
    fn emit(&mut self, bytes: &[u8]) {
        self.code.extend_from_slice(bytes);
    }
    fn emit_u16(&mut self, v: u16) {
        self.code.extend_from_slice(&v.to_le_bytes());
    }
    fn emit_u32(&mut self, v: u32) {
        self.code.extend_from_slice(&v.to_le_bytes());
    }
    fn emit_i32(&mut self, v: i32) {
        self.code.extend_from_slice(&v.to_le_bytes());
    }
    fn jmp_placeholder(&mut self, op: &[u8]) -> usize {
        self.emit(op);
        let pos = self.code.len();
        self.emit_i32(0);
        pos
    }
    fn patch_rel(&mut self, pos: usize, target_rva: u32) {
        let next_rva = self.base_rva + (pos as u32) + 4;
        let rel = (target_rva as i64 - next_rva as i64) as i32;
        self.code[pos..pos + 4].copy_from_slice(&rel.to_le_bytes());
    }
    fn call_rva(&mut self, target_rva: u32) {
        let next_rva = self.cur_rva() + 5;
        let rel = (target_rva as i64 - next_rva as i64) as i32;
        self.emit(&[0xe8]);
        self.emit_i32(rel);
    }
}

/// Emit a tiny helper `append_u32_wstr`:
/// In: `eax` = u32 value, `edi` = `wchar_t*` write cursor.
/// Out: `edi` advanced past decimal digits (not NUL-terminated).
/// Clobbers: `eax, ecx, edx`.
fn emit_append_u32_wstr(a: &mut Asm) -> u32 {
    let entry = a.cur_rva();
    a.emit(&[0x53]); // push ebx
    a.emit(&[0x31, 0xc9]); // xor ecx, ecx (digit count)
    a.emit(&[0xbb, 10, 0, 0, 0]); // mov ebx, 10
    let loop_div = a.cur_rva();
    a.emit(&[0x31, 0xd2]); // xor edx, edx
    a.emit(&[0xf7, 0xf3]); // div ebx (eax=q, edx=r)
    a.emit(&[0x83, 0xc2, 0x30]); // add edx, '0'
    a.emit(&[0x52]); // push edx
    a.emit(&[0x41]); // inc ecx
    a.emit(&[0x85, 0xc0]); // test eax, eax
    let jnz = a.jmp_placeholder(&[0x0f, 0x85]);
    a.patch_rel(jnz, loop_div);

    let loop_pop = a.cur_rva();
    a.emit(&[0x58]); // pop eax
    a.emit(&[0x66, 0xab]); // stosw
    a.emit(&[0x49]); // dec ecx
    let jnz2 = a.jmp_placeholder(&[0x0f, 0x85]);
    a.patch_rel(jnz2, loop_pop);

    a.emit(&[0x5b, 0xc3]); // pop ebx; ret
    entry
}

/// Emit `build_env_key_wstr`:
/// In: `edi` = output `wchar_t*` buffer (at least 48 wchars), `ecx` = idx_key (u32), `edx` = val_centi (u32).
/// Writes `L"KLPD_NP_<idx>_<val>\0"`.
/// Clobbers: `eax, ecx, edx, edi`.
fn emit_build_env_key(a: &mut Asm, rva_append_u32: u32) -> u32 {
    let entry = a.cur_rva();
    a.emit(&[0x52, 0x51]); // push edx (val), push ecx (idx)
    // Emit prefix L"KLPD_NP_"
    for &ch in b"KLPD_NP_" {
        a.emit(&[0x66, 0xb8]); // mov ax, imm16
        a.emit_u16(ch as u16);
        a.emit(&[0x66, 0xab]); // stosw
    }
    a.emit(&[0x58]); // pop eax (idx)
    a.call_rva(rva_append_u32);
    a.emit(&[0x66, 0xb8]); a.emit_u16(b'_' as u16); a.emit(&[0x66, 0xab]); // '_'
    a.emit(&[0x58]); // pop eax (val)
    a.call_rva(rva_append_u32);
    a.emit(&[0x66, 0x31, 0xc0, 0x66, 0xab]); // xor ax, ax; stosw (NUL)
    a.emit(&[0xc3]); // ret
    entry
}

/// Patch `formplazieren.dll` in memory: hooks all `SetMLIndex` call sites to publish
/// `[NPF:...]` / `[NPB:...]` names from `M3_FormLinie::GetComment()` via `SetEnvironmentVariableW`.
pub fn patch_formplazieren_bytes(orig: &[u8]) -> Result<Vec<u8>, String> {
    let pe = parse_pe(orig).ok_or_else(|| {
        crate::i18n::tr_en(
            "M1plus Eklentisi: geçersiz dosya yapısı.",
            "M1plus Add-on: invalid binary format.",
        )
        .to_string()
    })?;
    if pe.has_section(KLNP_SECTION_NAME) {
        return Err(crate::i18n::tr_en(
            "M1plus Eklentisi zaten uygulanmış.",
            "M1plus Add-on is already applied.",
        )
        .to_string());
    }
    let text = pe.text_section().ok_or_else(|| {
        crate::i18n::tr_en(
            "M1plus Eklentisi: bu M1plus sürümü desteklenmiyor.",
            "M1plus Add-on: this M1plus version is not supported.",
        )
        .to_string()
    })?;

    let iat_set_ml_index = pe
        .find_iat_rva(orig, "m3mdv.dll", "SetMLIndex@M3_MDV_Form_Attribute", None)
        .ok_or_else(|| {
            crate::i18n::tr_en(
                "M1plus Eklentisi: uyumsuz M1plus sürümü.",
                "M1plus Add-on: incompatible M1plus version.",
            )
            .to_string()
        })?;
    let iat_get_comment = pe
        .find_iat_rva(orig, "formaccess.dll", "GetComment@M3_FormLinie", None)
        .ok_or_else(|| {
            crate::i18n::tr_en(
                "M1plus Eklentisi: uyumsuz M1plus sürümü.",
                "M1plus Add-on: incompatible M1plus version.",
            )
            .to_string()
        })?;
    let iat_cstr_dtor = pe
        .find_iat_rva(orig, "mfc140u.dll", "", Some(1045))
        .ok_or_else(|| {
            crate::i18n::tr_en(
                "M1plus Eklentisi: uyumsuz M1plus sürümü.",
                "M1plus Add-on: incompatible M1plus version.",
            )
            .to_string()
        })?;
    let iat_get_mod = pe
        .find_iat_rva(orig, "kernel32.dll", "GetModuleHandleA", None)
        .ok_or_else(|| {
            crate::i18n::tr_en(
                "M1plus Eklentisi: uyumsuz sistem arabirimi.",
                "M1plus Add-on: incompatible system interface.",
            )
            .to_string()
        })?;
    let iat_get_proc = pe
        .find_iat_rva(orig, "kernel32.dll", "GetProcAddress", None)
        .ok_or_else(|| {
            crate::i18n::tr_en(
                "M1plus Eklentisi: uyumsuz sistem arabirimi.",
                "M1plus Add-on: incompatible system interface.",
            )
            .to_string()
        })?;

    // Find all `call dword ptr [SetMLIndex_VA]` in `.text`
    let target_va = pe.image_base + iat_set_ml_index;
    let mut pat = [0u8; 6];
    pat[0] = 0xff;
    pat[1] = 0x15;
    pat[2..6].copy_from_slice(&target_va.to_le_bytes());

    let t_start = text.roff as usize;
    let t_end = (t_start + text.rsize as usize).min(orig.len());
    let mut sites: Vec<(usize, u32)> = Vec::new();
    let mut pos = t_start;
    while pos + 6 <= t_end {
        if orig[pos..pos + 6] == pat {
            // Verify expected M3_FormLinie `push dword ptr [ebx + 0xc4]` (`ff b3 c4 00 00 00`) precedes call
            let ctx_start = pos.saturating_sub(24);
            let has_ebx_c4 = orig[ctx_start..pos]
                .windows(6)
                .any(|w| w == [0xff, 0xb3, 0xc4, 0x00, 0x00, 0x00]);
            if !has_ebx_c4 {
                return Err(crate::i18n::tr_en(
                    "M1plus Eklentisi: bu M1plus sürümü desteklenmiyor.",
                    "M1plus Add-on: this M1plus version is not supported.",
                )
                .to_string());
            }
            let rva = text.va + (pos - t_start) as u32;
            sites.push((pos, rva));
            pos += 6;
        } else {
            pos += 1;
        }
    }
    if sites.is_empty() || sites.len() > 8 {
        return Err(crate::i18n::tr_en(
            "M1plus Eklentisi: bu M1plus sürümü desteklenmiyor.",
            "M1plus Add-on: this M1plus version is not supported.",
        )
        .to_string());
    }

    let new_rva = align_up(pe.size_of_image, pe.sec_align);
    let mut a = Asm::new(new_rva);
    a.emit(KLNP_MARKER);

    let rva_k32 = a.cur_rva();
    a.emit(b"kernel32.dll\0");
    let rva_setenv = a.cur_rva();
    a.emit(b"SetEnvironmentVariableW\0");
    // Align to 4 bytes
    while a.code.len() % 4 != 0 {
        a.emit(&[0x90]);
    }

    let rva_append_u32 = emit_append_u32_wstr(&mut a);
    let rva_build_key = emit_build_env_key(&mut a, rva_append_u32);

    // Helper `extract_tag_and_setenv`:
    // stdcall-like via registers:
    //   ebx = dll_base
    //   esi = wchar_t* comment_str (non-null)
    //   eax = tag_char ('F' or 'B' as u16)
    //   ecx = np_idx (u32, 0 -> 255)
    //   edx = np_val (u32, must be != 0)
    //   [esp+4] = pfn_SetEnvironmentVariableW
    //   [esp+8] = allow_clear (u32: 1 or 0)
    // Returns: al = 1 if tag was found & set, 0 otherwise.
    // Preserves: ebx, esi, edi, ebp.
    let rva_extract_and_set = a.cur_rva();
    // Prologue: push ebp; mov ebp, esp; sub esp, 0x190 (key_buf[48] @ -0x60, val_buf[128] @ -0x160, locals @ -0x170..-0x190)
    a.emit(&[0x55, 0x89, 0xe5, 0x81, 0xec]); a.emit_u32(0x190);
    a.emit(&[0x53, 0x56, 0x57]); // push ebx, esi, edi
    a.emit(&[0x89, 0x85]); a.emit_i32(-0x168); // [ebp-0x168] = tag_char
    a.emit(&[0x85, 0xc9]); // test ecx, ecx
    let j_idx_nz = a.jmp_placeholder(&[0x0f, 0x85]);
    a.emit(&[0xb9, 0xff, 0, 0, 0]); // mov ecx, 255
    let lbl_idx_ok = a.cur_rva();
    a.patch_rel(j_idx_nz, lbl_idx_ok);
    a.emit(&[0x81, 0xe1, 0xff, 0, 0, 0]); // and ecx, 0xff

    // Build key into [ebp - 0x60]
    a.emit(&[0x8d, 0xbd]); a.emit_i32(-0x60); // lea edi, [ebp - 0x60]
    a.call_rva(rva_build_key);

    // Scan `esi` (wchar_t*) for "[NP<tag_char>:"
    // Note: esi was preserved across build_key.
    let scan_loop = a.cur_rva();
    a.emit(&[0x66, 0x83, 0x3e, 0x00]); // cmp word ptr [esi], 0
    let j_not_found = a.jmp_placeholder(&[0x0f, 0x84]);
    a.emit(&[0x66, 0x83, 0x3e, b'[']); // cmp word ptr [esi], '['
    let j_next_ch1 = a.jmp_placeholder(&[0x0f, 0x85]);
    a.emit(&[0x66, 0x83, 0x7e, 0x02, b'N']); // cmp word ptr [esi+2], 'N'
    let j_next_ch2 = a.jmp_placeholder(&[0x0f, 0x85]);
    a.emit(&[0x66, 0x83, 0x7e, 0x04, b'P']); // cmp word ptr [esi+4], 'P'
    let j_next_ch3 = a.jmp_placeholder(&[0x0f, 0x85]);
    a.emit(&[0x8b, 0x85]); a.emit_i32(-0x168); // mov eax, tag_char
    a.emit(&[0x66, 0x39, 0x46, 0x06]); // cmp word ptr [esi+6], ax
    let j_next_ch4 = a.jmp_placeholder(&[0x0f, 0x85]);
    a.emit(&[0x66, 0x83, 0x7e, 0x08, b':']); // cmp word ptr [esi+8], ':'
    let j_next_ch5 = a.jmp_placeholder(&[0x0f, 0x85]);

    // Found "[NP<F|B>:" -> copy until ']' or NUL (max 115 wchars) into [ebp - 0x156],
    // leaving 5 wchars ([ebp - 0x160..-0x156]) reserved for the "FF - " prefix.
    a.emit(&[0x83, 0xc6, 10]); // add esi, 10 (5 wchars)
    a.emit(&[0x8d, 0xbd]); a.emit_i32(-0x156); // lea edi, [ebp - 0x156]
    a.emit(&[0x31, 0xc9]); // xor ecx, ecx (len)
    let copy_loop = a.cur_rva();
    a.emit(&[0x66, 0x8b, 0x06]); // mov ax, [esi]
    a.emit(&[0x66, 0x85, 0xc0]); // test ax, ax
    let j_copy_eof = a.jmp_placeholder(&[0x0f, 0x84]); // missing ']' -> treat as not found
    a.emit(&[0x66, 0x3d]); a.emit_u16(b']' as u16); // cmp ax, ']'
    let j_copy_done = a.jmp_placeholder(&[0x0f, 0x84]);
    a.emit(&[0x83, 0xf9, 115]); // cmp ecx, 115
    let j_skip_store = a.jmp_placeholder(&[0x0f, 0x83]);
    a.emit(&[0x66, 0xab]); // stosw
    a.emit(&[0x41]); // inc ecx
    let lbl_adv_copy = a.cur_rva();
    a.patch_rel(j_skip_store, lbl_adv_copy);
    a.emit(&[0x83, 0xc6, 2]); // add esi, 2
    let j_copy_back = a.jmp_placeholder(&[0xe9]);
    a.patch_rel(j_copy_back, copy_loop);

    let lbl_next_ch = a.cur_rva();
    for p in [j_next_ch1, j_next_ch2, j_next_ch3, j_next_ch4, j_next_ch5] {
        a.patch_rel(p, lbl_next_ch);
    }
    a.emit(&[0x83, 0xc6, 2]); // add esi, 2
    let j_scan_back = a.jmp_placeholder(&[0xe9]);
    a.patch_rel(j_scan_back, scan_loop);

    let lbl_copy_done = a.cur_rva();
    a.patch_rel(j_copy_done, lbl_copy_done);
    a.emit(&[0x66, 0x31, 0xc0, 0x66, 0xab]); // NUL terminate val_buf
    a.emit(&[0x85, 0xc9]); // test ecx, ecx (empty tag?)
    let j_empty_tag = a.jmp_placeholder(&[0x0f, 0x84]);

    // Prepend "FF - " unless the user text already starts with "FF - " (case-insensitive on FF).
    a.emit(&[0x83, 0xf9, 5]); // cmp ecx, 5
    let j_add_pfx0 = a.jmp_placeholder(&[0x0f, 0x82]);
    a.emit(&[0x0f, 0xb7, 0x85]); a.emit_i32(-0x156); // movzx eax, word ptr [ebp - 0x156]
    a.emit(&[0x83, 0xc8, 0x20, 0x83, 0xf8, b'f']); // or eax, 0x20; cmp eax, 'f'
    let j_add_pfx1 = a.jmp_placeholder(&[0x0f, 0x85]);
    a.emit(&[0x0f, 0xb7, 0x85]); a.emit_i32(-0x154); // movzx eax, word ptr [ebp - 0x154]
    a.emit(&[0x83, 0xc8, 0x20, 0x83, 0xf8, b'f']); // or eax, 0x20; cmp eax, 'f'
    let j_add_pfx2 = a.jmp_placeholder(&[0x0f, 0x85]);
    a.emit(&[0x66, 0x83, 0xbd]); a.emit_i32(-0x152); a.emit(&[b' ']);
    let j_add_pfx3 = a.jmp_placeholder(&[0x0f, 0x85]);
    a.emit(&[0x66, 0x83, 0xbd]); a.emit_i32(-0x150); a.emit(&[b'-']);
    let j_add_pfx4 = a.jmp_placeholder(&[0x0f, 0x85]);
    a.emit(&[0x66, 0x83, 0xbd]); a.emit_i32(-0x14e); a.emit(&[b' ']);
    let j_add_pfx5 = a.jmp_placeholder(&[0x0f, 0x85]);
    a.emit(&[0x8d, 0x85]); a.emit_i32(-0x156); // already prefixed -> use [ebp - 0x156]
    let j_have_val_ptr = a.jmp_placeholder(&[0xe9]);

    let lbl_add_pfx = a.cur_rva();
    for p in [j_add_pfx0, j_add_pfx1, j_add_pfx2, j_add_pfx3, j_add_pfx4, j_add_pfx5] {
        a.patch_rel(p, lbl_add_pfx);
    }
    a.emit(&[0xc7, 0x85]); a.emit_i32(-0x160); a.emit_u32(0x0046_0046); // "FF"
    a.emit(&[0xc7, 0x85]); a.emit_i32(-0x15c); a.emit_u32(0x002d_0020); // " -"
    a.emit(&[0x66, 0xc7, 0x85]); a.emit_i32(-0x158); a.emit_u16(0x0020); // " "
    a.emit(&[0x8d, 0x85]); a.emit_i32(-0x160); // lea eax, [ebp - 0x160] ("FF - <text>")

    let lbl_have_val_ptr = a.cur_rva();
    a.patch_rel(j_have_val_ptr, lbl_have_val_ptr);
    // Call SetEnvironmentVariableW(&key_buf, val_ptr)
    a.emit(&[0x50]); // push val_ptr
    a.emit(&[0x8d, 0x85]); a.emit_i32(-0x60); // lea eax, [ebp - 0x60] (key_buf)
    a.emit(&[0x50]); // push key_buf
    a.emit(&[0xff, 0x55, 0x08]); // call dword ptr [ebp + 8] (SetEnvironmentVariableW, stdcall)
    a.emit(&[0xb0, 0x01]); // mov al, 1
    let j_ret_found = a.jmp_placeholder(&[0xe9]);

    let lbl_not_found = a.cur_rva();
    for p in [j_not_found, j_copy_eof, j_empty_tag] {
        a.patch_rel(p, lbl_not_found);
    }
    // Check allow_clear ([ebp + 0x0c])
    a.emit(&[0x83, 0x7d, 0x0c, 0x00]); // cmp dword ptr [ebp + 0x0c], 0
    let j_no_clear = a.jmp_placeholder(&[0x0f, 0x84]);
    a.emit(&[0x6a, 0x00]); // push NULL
    a.emit(&[0x8d, 0x85]); a.emit_i32(-0x60); // lea eax, [ebp - 0x60] (key_buf)
    a.emit(&[0x50]); // push key_buf
    a.emit(&[0xff, 0x55, 0x08]); // call SetEnvironmentVariableW(key, NULL)
    let lbl_no_clear = a.cur_rva();
    a.patch_rel(j_no_clear, lbl_no_clear);
    a.emit(&[0x30, 0xc0]); // xor al, al

    let lbl_ret_extract = a.cur_rva();
    a.patch_rel(j_ret_found, lbl_ret_extract);
    a.emit(&[0x5f, 0x5e, 0x5b]); // pop edi, esi, ebx
    a.emit(&[0x89, 0xec, 0x5d, 0xc2, 0x08, 0x00]); // mov esp, ebp; pop ebp; ret 8

    // Main hook `hook_set_ml_index`:
    // Called in place of `call dword ptr [SetMLIndex_IAT]` (stdcall/thiscall: ecx=FormAttr*, [esp+4]=gid, [esp+8]=f_idx, [esp+12]=b_idx, ebx=M3_FormLinie*)
    let rva_hook = a.cur_rva();
    a.emit(&[0x55, 0x89, 0xe5, 0x83, 0xec, 0x20]); // push ebp; mov ebp, esp; sub esp, 0x20
    // Locals: [ebp-4]=saved_ret_eax, [ebp-8]=tmp_cstr (CStringW = wchar_t*), [ebp-0x0c]=pfn_setenv, [ebp-0x10]=front_set
    a.emit(&[0x53, 0x56, 0x57]); // push ebx (M3_FormLinie*), esi, edi
    // PIC delta -> edi = dll_base
    a.emit(&[0xe8, 0, 0, 0, 0]);
    let rva_pic = a.cur_rva();
    a.emit(&[0x5f]); // pop edi
    a.emit(&[0x81, 0xef]); a.emit_u32(rva_pic); // sub edi, rva_pic -> edi = actual dll_base

    // 1. Call original SetMLIndex(gid, f_idx, b_idx) with original ecx
    a.emit(&[0xff, 0x75, 0x10]); // push [ebp + 0x10] (b_idx)
    a.emit(&[0xff, 0x75, 0x0c]); // push [ebp + 0x0c] (f_idx)
    a.emit(&[0xff, 0x75, 0x08]); // push [ebp + 0x08] (gid)
    a.emit(&[0xff, 0x97]); a.emit_u32(iat_set_ml_index); // call dword ptr [edi + iat_set_ml_index]
    a.emit(&[0x89, 0x45, 0xfc]); // mov [ebp - 4], eax (save return value)

    // 2. Quick check: if front_val == 0 && back_val == 0, exit immediately
    a.emit(&[0x8b, 0x83]); a.emit_u32(0xb0); // mov eax, [ebx + 0xb0] (front_val)
    a.emit(&[0x0b, 0x83]); a.emit_u32(0xb4); // or  eax, [ebx + 0xb4] (back_val)
    a.emit(&[0x85, 0xc0]); // test eax, eax
    let j_done_fast = a.jmp_placeholder(&[0x0f, 0x84]);

    // 3. Resolve SetEnvironmentVariableW via GetModuleHandleA("kernel32.dll") + GetProcAddress
    a.emit(&[0x8d, 0x87]); a.emit_u32(rva_k32); // lea eax, [edi + rva_k32]
    a.emit(&[0x50]); // push eax
    a.emit(&[0xff, 0x97]); a.emit_u32(iat_get_mod); // call [edi + iat_get_mod]
    a.emit(&[0x85, 0xc0]); // test eax, eax
    let j_no_k32 = a.jmp_placeholder(&[0x0f, 0x84]);
    a.emit(&[0x8d, 0x97]); a.emit_u32(rva_setenv); // lea edx, [edi + rva_setenv]
    a.emit(&[0x52, 0x50]); // push edx; push eax
    a.emit(&[0xff, 0x97]); a.emit_u32(iat_get_proc); // call [edi + iat_get_proc]
    a.emit(&[0x85, 0xc0]); // test eax, eax
    let j_no_proc = a.jmp_placeholder(&[0x0f, 0x84]);
    a.emit(&[0x89, 0x45, 0xf4]); // mov [ebp - 0x0c], eax (pfn_setenv)

    // 4. Call M3_FormLinie::GetComment(&tmp_cstr)
    a.emit(&[0x8d, 0x45, 0xf8]); // lea eax, [ebp - 8] (&tmp_cstr)
    a.emit(&[0x50]); // push eax
    a.emit(&[0x89, 0xd9]); // mov ecx, ebx (M3_FormLinie*)
    a.emit(&[0xff, 0x97]); a.emit_u32(iat_get_comment); // call [edi + iat_get_comment]
    a.emit(&[0x8b, 0x75, 0xf8]); // mov esi, [ebp - 8] (wchar_t* m_pszData)
    a.emit(&[0x85, 0xf6]); // test esi, esi
    let j_null_cstr = a.jmp_placeholder(&[0x0f, 0x84]);

    // 5. Process Front (if [ebx + 0xb0] != 0) — allow_clear = 0 so empty lines never wipe another line's name
    a.emit(&[0xc7, 0x45, 0xf0, 0, 0, 0, 0]); // mov dword ptr [ebp - 0x10], 0 (front_set = 0)
    a.emit(&[0x8b, 0x93]); a.emit_u32(0xb0); // mov edx, [ebx + 0xb0] (front_val)
    a.emit(&[0x85, 0xd2]); // test edx, edx
    let j_skip_front = a.jmp_placeholder(&[0x0f, 0x84]);
    a.emit(&[0x8b, 0x8b]); a.emit_u32(0xc4); // mov ecx, [ebx + 0xc4] (front_idx)
    a.emit(&[0xb8, b'F', 0, 0, 0]); // mov eax, 'F'
    a.emit(&[0x6a, 0x00]); // push 0 (allow_clear = 0)
    a.emit(&[0xff, 0x75, 0xf4]); // push pfn_setenv
    a.call_rva(rva_extract_and_set);
    a.emit(&[0x0f, 0xb6, 0xc0, 0x89, 0x45, 0xf0]); // movzx eax, al; mov [ebp - 0x10], eax

    let lbl_after_front = a.cur_rva();
    a.patch_rel(j_skip_front, lbl_after_front);

    // 6. Process Back (if [ebx + 0xb4] != 0) — allow_clear = 0
    a.emit(&[0x8b, 0x93]); a.emit_u32(0xb4); // mov edx, [ebx + 0xb4] (back_val)
    a.emit(&[0x85, 0xd2]); // test edx, edx
    let j_skip_back = a.jmp_placeholder(&[0x0f, 0x84]);
    a.emit(&[0x6a, 0x00]); // push 0 (allow_clear = 0)
    a.emit(&[0xff, 0x75, 0xf4]); // push pfn_setenv
    a.emit(&[0x8b, 0x8b]); a.emit_u32(0xc8); // mov ecx, [ebx + 0xc8] (back_idx)
    a.emit(&[0xb8, b'B', 0, 0, 0]); // mov eax, 'B'
    a.call_rva(rva_extract_and_set);

    let lbl_dtor = a.cur_rva();
    a.patch_rel(j_skip_back, lbl_dtor);
    // 7. Destroy tmp_cstr (only when non-null)
    a.emit(&[0x8d, 0x4d, 0xf8]); // lea ecx, [ebp - 8]
    a.emit(&[0xff, 0x97]); a.emit_u32(iat_cstr_dtor); // call [edi + iat_cstr_dtor]

    let lbl_exit = a.cur_rva();
    for p in [j_done_fast, j_no_k32, j_no_proc, j_null_cstr] {
        a.patch_rel(p, lbl_exit);
    }
    a.emit(&[0x8b, 0x45, 0xfc]); // mov eax, [ebp - 4] (restore SetMLIndex return value)
    a.emit(&[0x5f, 0x5e, 0x5b]); // pop edi, esi, ebx
    a.emit(&[0x89, 0xec, 0x5d, 0xc2, 0x0c, 0x00]); // mov esp, ebp; pop ebp; ret 12

    let mut out = orig.to_vec();
    let actual_rva = append_klnp_section(&mut out, &pe, &a.code)?;
    debug_assert_eq!(actual_rva, new_rva);

    for (file_off, site_rva) in sites {
        let rel = (rva_hook as i64 - (site_rva as i64 + 5)) as i32;
        out[file_off] = 0xe8;
        out[file_off + 1..file_off + 5].copy_from_slice(&rel.to_le_bytes());
        out[file_off + 5] = 0x90;
        clear_relocs_in_range(&mut out, &pe, site_rva, 6);
    }
    Ok(out)
}

/// Patch `mdvutil.dll` in memory: hooks `M3_MDV_MLTable::SetName` inside `InsertNewMlEntryCenti`
/// to substitute `"FF"` / `"K&W"` with the user's custom NP name when present in `KLPD_NP_<idx>_<val>`.
pub fn patch_mdvutil_bytes(orig: &[u8]) -> Result<Vec<u8>, String> {
    let pe = parse_pe(orig).ok_or_else(|| {
        crate::i18n::tr_en(
            "M1plus Eklentisi: geçersiz dosya yapısı.",
            "M1plus Add-on: invalid binary format.",
        )
        .to_string()
    })?;
    if pe.has_section(KLNP_SECTION_NAME) {
        return Err(crate::i18n::tr_en(
            "M1plus Eklentisi zaten uygulanmış.",
            "M1plus Add-on is already applied.",
        )
        .to_string());
    }
    let fn_rva = pe
        .find_export_rva(orig, "InsertNewMlEntryCenti@M3_MdvUtil")
        .ok_or_else(|| {
            crate::i18n::tr_en(
                "M1plus Eklentisi: bu M1plus sürümü desteklenmiyor.",
                "M1plus Add-on: this M1plus version is not supported.",
            )
            .to_string()
        })?;
    let fn_off = pe.rva_to_off(fn_rva).ok_or_else(|| {
        crate::i18n::tr_en(
            "M1plus Eklentisi: bu M1plus sürümü desteklenmiyor.",
            "M1plus Add-on: this M1plus version is not supported.",
        )
        .to_string()
    })?;

    let iat_set_name = pe
        .find_iat_rva(orig, "m3mdv.dll", "SetName@M3_MDV_MLTable", None)
        .ok_or_else(|| {
            crate::i18n::tr_en(
                "M1plus Eklentisi: uyumsuz M1plus sürümü.",
                "M1plus Add-on: incompatible M1plus version.",
            )
            .to_string()
        })?;
    let iat_put_string = pe
        .find_iat_rva(
            orig,
            "m3_globals.dll",
            "?PutString@M3_MultiLanguageString@@QAEXABV?$basic_string@_W",
            None,
        )
        .ok_or_else(|| {
            crate::i18n::tr_en(
                "M1plus Eklentisi: uyumsuz M1plus sürümü.",
                "M1plus Add-on: incompatible M1plus version.",
            )
            .to_string()
        })?;
    let iat_get_mod = pe
        .find_iat_rva(orig, "kernel32.dll", "GetModuleHandleA", None)
        .ok_or_else(|| {
            crate::i18n::tr_en(
                "M1plus Eklentisi: uyumsuz sistem arabirimi.",
                "M1plus Add-on: incompatible system interface.",
            )
            .to_string()
        })?;
    let iat_get_proc = pe
        .find_iat_rva(orig, "kernel32.dll", "GetProcAddress", None)
        .ok_or_else(|| {
            crate::i18n::tr_en(
                "M1plus Eklentisi: uyumsuz sistem arabirimi.",
                "M1plus Add-on: incompatible system interface.",
            )
            .to_string()
        })?;

    // Find the single `call dword ptr [SetName_VA]` inside InsertNewMlEntryCenti (within 0x350 bytes)
    let target_va = pe.image_base + iat_set_name;
    let mut pat = [0u8; 6];
    pat[0] = 0xff;
    pat[1] = 0x15;
    pat[2..6].copy_from_slice(&target_va.to_le_bytes());

    let scan_end = (fn_off + 0x350).min(orig.len());
    let mut hit: Option<(usize, u32)> = None;
    for pos in fn_off..scan_end.saturating_sub(5) {
        if orig[pos..pos + 6] == pat {
            if hit.is_some() {
                return Err(crate::i18n::tr_en(
                    "M1plus Eklentisi: bu M1plus sürümü desteklenmiyor.",
                    "M1plus Add-on: this M1plus version is not supported.",
                )
                .to_string());
            }
            hit = Some((pos, fn_rva + (pos - fn_off) as u32));
        }
    }
    let (site_off, site_rva) = hit.ok_or_else(|| {
        crate::i18n::tr_en(
            "M1plus Eklentisi: bu M1plus sürümü desteklenmiyor.",
            "M1plus Add-on: this M1plus version is not supported.",
        )
        .to_string()
    })?;

    let new_rva = align_up(pe.size_of_image, pe.sec_align);
    let mut a = Asm::new(new_rva);
    a.emit(KLNP_MARKER);

    let rva_k32 = a.cur_rva();
    a.emit(b"kernel32.dll\0");
    let rva_getenv = a.cur_rva();
    a.emit(b"GetEnvironmentVariableW\0");
    let rva_setenv = a.cur_rva();
    a.emit(b"SetEnvironmentVariableW\0");
    while a.code.len() % 4 != 0 {
        a.emit(&[0x90]);
    }

    let rva_append_u32 = emit_append_u32_wstr(&mut a);
    let rva_build_key = emit_build_env_key(&mut a, rva_append_u32);

    // `hook_set_name`:
    // Entry stack: [esp+0]=ret_addr, [esp+4]=entry_id, [esp+8]=&mls, [esp+12]=1; ecx=M3_MDV_MLTable*
    // Caller's `ebp` is still live: word [ebp+0x0c]=value_centi, byte [ebp+0x14]=np_index
    let rva_hook = a.cur_rva();
    a.emit(&[0x55, 0x89, 0xe5]); // push ebp (caller's ebp saved at [ebp+0]!); mov ebp, esp
    a.emit(&[0x81, 0xec]); a.emit_u32(0x1a0);
    // Stack layout:
    //   [ebp + 0x00] = caller_ebp
    //   [ebp + 0x04] = ret_addr
    //   [ebp + 0x08] = entry_id
    //   [ebp + 0x0c] = &mls (M3_MultiLanguageString*)
    //   [ebp + 0x10] = 1 (bool)
    //   [ebp - 0x60] = key_buf[48]
    //   [ebp - 0x160] = val_buf[128]
    //   [ebp - 0x178] = fake_wstring (24 bytes: +0=ptr, +16=size, +20=res=127)
    //   [ebp - 0x180] = saved ecx (M3_MDV_MLTable*)
    a.emit(&[0x53, 0x56, 0x57]); // push ebx, esi, edi
    a.emit(&[0x89, 0x8d]); a.emit_i32(-0x180); // save ecx

    // PIC delta -> ebx = dll_base
    a.emit(&[0xe8, 0, 0, 0, 0]);
    let rva_pic = a.cur_rva();
    a.emit(&[0x5b]); // pop ebx
    a.emit(&[0x81, 0xeb]); a.emit_u32(rva_pic);

    // Verify standard `push ebp; mov ebp, esp` prologue so caller frame offsets `[ebp+0x0c]` / `[ebp+0x14]` are valid
    if orig.get(fn_off..fn_off + 3) != Some(&[0x55, 0x8b, 0xec]) {
        return Err("mdvutil: uyumsuz M1plus sürümü (fonksiyon başlığı eşleşmedi).".to_string());
    }

    // Load caller_ebp into esi -> ecx = byte [esi+0x14] (np_index), edx = word [esi+0x0c] (val_centi)
    a.emit(&[0x8b, 0x75, 0x00]); // mov esi, [ebp + 0] (caller_ebp)
    a.emit(&[0x0f, 0xb6, 0x4e, 0x14]); // movzx ecx, byte ptr [esi + 0x14]
    a.emit(&[0x85, 0xc9]); // test ecx, ecx (map 0 -> 255 to match formplazieren.dll)
    let j_np_nz = a.jmp_placeholder(&[0x0f, 0x85]);
    a.emit(&[0xb9, 0xff, 0x00, 0x00, 0x00]); // mov ecx, 255
    let lbl_np_ok = a.cur_rva();
    a.patch_rel(j_np_nz, lbl_np_ok);
    a.emit(&[0x0f, 0xb7, 0x56, 0x0c]); // movzx edx, word ptr [esi + 0x0c]

    // Build key into [ebp - 0x60]
    a.emit(&[0x8d, 0xbd]); a.emit_i32(-0x60);
    a.call_rva(rva_build_key);

    // Resolve GetEnvironmentVariableW
    a.emit(&[0x8d, 0x83]); a.emit_u32(rva_k32);
    a.emit(&[0x50]);
    a.emit(&[0xff, 0x93]); a.emit_u32(iat_get_mod);
    a.emit(&[0x85, 0xc0]);
    let j_no_env1 = a.jmp_placeholder(&[0x0f, 0x84]);
    a.emit(&[0x8d, 0x93]); a.emit_u32(rva_getenv);
    a.emit(&[0x52, 0x50]);
    a.emit(&[0xff, 0x93]); a.emit_u32(iat_get_proc);
    a.emit(&[0x85, 0xc0]);
    let j_no_env2 = a.jmp_placeholder(&[0x0f, 0x84]);

    // Call GetEnvironmentVariableW(key_buf, val_buf, 127)
    a.emit(&[0x6a, 127]); // push 127
    a.emit(&[0x8d, 0x95]); a.emit_i32(-0x160); // lea edx, [ebp - 0x160] (val_buf)
    a.emit(&[0x52]); // push val_buf
    a.emit(&[0x8d, 0x8d]); a.emit_i32(-0x60); // lea ecx, [ebp - 0x60] (key_buf)
    a.emit(&[0x51]); // push key_buf
    a.emit(&[0xff, 0xd0]); // call eax
    a.emit(&[0x85, 0xc0]); // test eax, eax
    let j_empty = a.jmp_placeholder(&[0x0f, 0x84]);
    a.emit(&[0x83, 0xf8, 127]); // cmp eax, 127
    let j_too_big = a.jmp_placeholder(&[0x0f, 0x83]);

    // Build fake MSVC x86 `const std::wstring` at [ebp - 0x178]:
    //   +0x00: ptr = &val_buf ([ebp - 0x160])
    //   +0x10: _Mysize = eax (len)
    //   +0x14: _Myres  = 127 (>= 8 -> pointer mode!)
    a.emit(&[0x8d, 0x95]); a.emit_i32(-0x160);
    a.emit(&[0x89, 0x95]); a.emit_i32(-0x178); // [ws + 0] = &val_buf
    a.emit(&[0x89, 0x85]); a.emit_i32(-0x168); // [ws + 16] = len
    a.emit(&[0xc7, 0x85]); a.emit_i32(-0x164); a.emit_u32(127); // [ws + 20] = 127

    // Call M3_MultiLanguageString::PutString(&fake_wstring) on [ebp + 0x0c] (&mls)
    a.emit(&[0x8d, 0x85]); a.emit_i32(-0x178); // lea eax, [ebp - 0x178]
    a.emit(&[0x50]); // push &fake_wstring
    a.emit(&[0x8b, 0x4d, 0x0c]); // mov ecx, [ebp + 0x0c] (&mls)
    a.emit(&[0xff, 0x93]); a.emit_u32(iat_put_string); // call PutString (callee cleans 4 bytes)

    // Consume/clear env var so stale names never leak to a future shape placement
    let lbl_clr_env = a.cur_rva();
    a.patch_rel(j_too_big, lbl_clr_env);
    a.emit(&[0x8d, 0x83]); a.emit_u32(rva_k32);
    a.emit(&[0x50]);
    a.emit(&[0xff, 0x93]); a.emit_u32(iat_get_mod);
    a.emit(&[0x85, 0xc0]);
    let j_no_clr1 = a.jmp_placeholder(&[0x0f, 0x84]);
    a.emit(&[0x8d, 0x93]); a.emit_u32(rva_setenv);
    a.emit(&[0x52, 0x50]);
    a.emit(&[0xff, 0x93]); a.emit_u32(iat_get_proc);
    a.emit(&[0x85, 0xc0]);
    let j_no_clr2 = a.jmp_placeholder(&[0x0f, 0x84]);
    a.emit(&[0x6a, 0x00]); // push NULL
    a.emit(&[0x8d, 0x8d]); a.emit_i32(-0x60); // lea ecx, [ebp - 0x60] (key_buf)
    a.emit(&[0x51]); // push key_buf
    a.emit(&[0xff, 0xd0]); // call SetEnvironmentVariableW(key, NULL)

    let lbl_call_orig = a.cur_rva();
    for p in [j_no_env1, j_no_env2, j_empty, j_no_clr1, j_no_clr2] {
        a.patch_rel(p, lbl_call_orig);
    }

    // Call original M3_MDV_MLTable::SetName(entry_id, &mls, 1) with saved ecx
    a.emit(&[0xff, 0x75, 0x10]); // push 1
    a.emit(&[0xff, 0x75, 0x0c]); // push &mls
    a.emit(&[0xff, 0x75, 0x08]); // push entry_id
    a.emit(&[0x8b, 0x8d]); a.emit_i32(-0x180); // mov ecx, saved M3_MDV_MLTable*
    a.emit(&[0xff, 0x93]); a.emit_u32(iat_set_name); // call SetName (callee cleans 12 bytes)

    a.emit(&[0x5f, 0x5e, 0x5b]); // pop edi, esi, ebx
    a.emit(&[0x89, 0xec, 0x5d, 0xc2, 0x0c, 0x00]); // mov esp, ebp; pop ebp; ret 12

    let mut out = orig.to_vec();
    let actual_rva = append_klnp_section(&mut out, &pe, &a.code)?;
    debug_assert_eq!(actual_rva, new_rva);

    let rel = (rva_hook as i64 - (site_rva as i64 + 5)) as i32;
    out[site_off] = 0xe8;
    out[site_off + 1..site_off + 5].copy_from_slice(&rel.to_le_bytes());
    out[site_off + 5] = 0x90;
    clear_relocs_in_range(&mut out, &pe, site_rva, 6);

    Ok(out)
}

/// Patch `modulearr.dll` (`KLDS14`) to:
/// 1. Before `M3_ModuleArrExpImp::ExpandModuls` runs, split any row carrying BOTH Left (`0x159`)
///    and Right (`0x2a6`) sequential doubling markers (`FairIsleDataType[+0x1e] == 1`) by calling
///    `InsertVisualRow(vis_y, 2)` directly BELOW `orig_row` (`MdvRow` IDs remain permanent across
///    `InsertVisualRow`), copying `InForm` runs onto both new blank rows (`MdvRow(k)` for Right,
///    `MdvRow(k + 1)` for Left), moving markers onto them, and clearing `+0x1e` so re-expanding is
///    idempotent (works for any `Boy` height: `0`, `1`, `2`, ... with zero knitted row in between).
/// 2. After `M3_ModuleArrExpImp::ExpandModuls` completes, automatically clear outer empty needles
///    ("Şekil dışında") on doubling transfer rows (`KLDS04` logic preserved intact).
pub fn patch_modulearr_bytes(orig: &[u8]) -> Result<Vec<u8>, String> {
    let pe = parse_pe(orig).ok_or_else(|| {
        crate::i18n::tr_en(
            "M1plus Eklentisi: geçersiz dosya yapısı.",
            "M1plus Add-on: invalid binary format.",
        )
    })?;
    if pe.has_section(KLDS_SECTION_NAME) {
        return Err(crate::i18n::tr_en(
            "M1plus Eklentisi zaten uygulanmış.",
            "M1plus Add-on is already applied.",
        )
        .to_string());
    }
    let text = pe.text_section().ok_or_else(|| {
        crate::i18n::tr_en(
            "M1plus Eklentisi: bu M1plus sürümü desteklenmiyor.",
            "M1plus Add-on: this M1plus version is not supported.",
        )
    })?;

    // Unique epilogue pattern of `M3_ModuleArrExpImp::ExpandModuls`:
    //   8b cf                   mov ecx, edi
    //   e8 xx xx xx xx          call <internal post-expand>
    //   ff d3                   call ebx
    //   5f 5e 5b 8b e5 5d c3    pop edi; pop esi; pop ebx; mov esp, ebp; pop ebp; ret
    let t_start = text.roff as usize;
    let t_end = (t_start + text.rsize as usize).min(orig.len());
    let mut matches = Vec::new();
    for pos in t_start..t_end.saturating_sub(16) {
        if orig[pos] == 0x8b
            && orig[pos + 1] == 0xcf
            && orig[pos + 2] == 0xe8
            && orig[pos + 7..pos + 16] == [0xff, 0xd3, 0x5f, 0x5e, 0x5b, 0x8b, 0xe5, 0x5d, 0xc3]
        {
            matches.push(pos);
        }
    }
    if matches.len() != 1 {
        return Err(crate::i18n::tr_en(
            "M1plus Eklentisi: bu M1plus sürümü desteklenmiyor.",
            "M1plus Add-on: this M1plus version is not supported.",
        )
        .to_string());
    }
    let site_off = matches[0] + 2;
    let site_rva = text.va + (site_off - t_start) as u32;
    let orig_rel = i32::from_le_bytes(orig[site_off + 1..site_off + 5].try_into().unwrap());
    let orig_target_rva = (site_rva as i64 + 5 + orig_rel as i64) as u32;

    // Unique prologue pattern of `M3_ModuleArrExpImp::ExpandModuls` (first 9 bytes have 0 relocs):
    //   55 8b ec 51 53 8b d9 56 57          push ebp; mov ebp,esp; push ecx; push ebx; mov ebx,ecx; push esi; push edi
    //   89 5d fc 8b 4b 08 c6 83 b1 00 00 00 00
    const PROLOGUE_PAT: &[u8] = &[
        0x55, 0x8b, 0xec, 0x51, 0x53, 0x8b, 0xd9, 0x56, 0x57,
        0x89, 0x5d, 0xfc, 0x8b, 0x4b, 0x08,
        0xc6, 0x83, 0xb1, 0x00, 0x00, 0x00, 0x00,
    ];
    let mut pre_matches = Vec::new();
    for pos in t_start..t_end.saturating_sub(PROLOGUE_PAT.len()) {
        if &orig[pos..pos + PROLOGUE_PAT.len()] == PROLOGUE_PAT {
            pre_matches.push(pos);
        }
    }
    if pre_matches.len() != 1 {
        return Err(crate::i18n::tr_en(
            "M1plus Eklentisi: bu M1plus sürümü desteklenmiyor.",
            "M1plus Add-on: this M1plus version is not supported.",
        )
        .to_string());
    }
    let pre_site_off = pre_matches[0];
    let pre_site_rva = text.va + (pre_site_off - t_start) as u32;
    let pre_cont_rva = pre_site_rva + 9;

    let iat_getmodw = pe
        .find_iat_rva(orig, "kernel32", "GetModuleHandleW", None)
        .ok_or_else(|| {
            crate::i18n::tr_en(
                "M1plus Eklentisi: uyumsuz sistem arabirimi.",
                "M1plus Add-on: incompatible system interface.",
            )
        })?;
    let iat_getproc = pe
        .find_iat_rva(orig, "kernel32", "GetProcAddress", None)
        .ok_or_else(|| {
            crate::i18n::tr_en(
                "M1plus Eklentisi: uyumsuz sistem arabirimi.",
                "M1plus Add-on: incompatible system interface.",
            )
        })?;
    let iat_first_in = pe
        .find_iat_rva(orig, "m3mdv", "GetFirstInFormPositionOfRow", None)
        .ok_or_else(|| {
            crate::i18n::tr_en(
                "M1plus Eklentisi: uyumsuz M1plus sürümü.",
                "M1plus Add-on: incompatible M1plus version.",
            )
        })?;
    let iat_last_in = pe
        .find_iat_rva(orig, "m3mdv", "GetLastInFormPositionOfRow", None)
        .ok_or_else(|| {
            crate::i18n::tr_en(
                "M1plus Eklentisi: uyumsuz M1plus sürümü.",
                "M1plus Add-on: incompatible M1plus version.",
            )
        })?;

    let new_rva = align_up(pe.size_of_image, pe.sec_align);
    let mut a = Asm::new(new_rva);
    a.emit(KLDS_MARKER);

    let rva_m3mdv_w = a.cur_rva();
    for ch in "m3mdv.dll\0".encode_utf16() {
        a.emit_u16(ch);
    }

    let rva_s_fi_row = a.cur_rva();
    a.emit(b"?IsFairIsleMarkerInRow@M3_MDV_KAW_FairIsle@@QAE_NJ@Z\0");
    let rva_s_is_knit = a.cur_rva();
    a.emit(b"?IsAnyKnitRow@M3_MDV_Lds@@QBE_NJ@Z\0");
    let rva_s_get_na = a.cur_rva();
    a.emit(b"?GetTopNeedleAction@M3_MDV_Lds@@QAE_NW4E@M3_MDV_NeedleBed@@JJJPAE@Z\0");
    let rva_s_is_inf = a.cur_rva();
    a.emit(b"?IsInForm@M3_MDV_Shape@@QBE_NJJ@Z\0");
    let rva_s_clr_inf = a.cur_rva();
    a.emit(b"?ClearInFormFlag@M3_MDV_Shape@@QAEXJJJ@Z\0");
    let rva_s_set_out = a.cur_rva();
    a.emit(b"?SetOutlineValidity@M3_MDV_Shape@@QAEX_N@Z\0");
    let rva_s_mdv_row = a.cur_rva();
    a.emit(b"?MdvRow@M3_Mdv@@QBEJJ@Z\0");
    let rva_s_k_first = a.cur_rva();
    a.emit(b"?KnitRowOfFirstNormalMdvRow@M3_Mdv@@UBEJXZ\0");
    let rva_s_k_last = a.cur_rva();
    a.emit(b"?KnitRowOfLastNormalMdvRow@M3_Mdv@@UBEJXZ\0");
    let rva_s_vis_row = a.cur_rva();
    a.emit(b"?VisualRow@M3_Mdv@@QBEJJ@Z\0");
    let rva_s_vis_of_k = a.cur_rva();
    a.emit(b"?VisualRowOfKnitRow@M3_Mdv@@QBEJJ@Z\0");
    let rva_s_grp_vis = a.cur_rva();
    a.emit(b"?GroupStrickRowsToVisualRow@M3_Mdv@@QAE_NJJJ@Z\0");
    let rva_s_mdv_valid = a.cur_rva();
    a.emit(b"?IsMdvRowValid@M3_Mdv@@QBE_NJ@Z\0");
    let rva_s_ins_vis = a.cur_rva();
    a.emit(b"?InsertVisualRow@M3_Mdv@@UAEJJJ@Z\0");
    let rva_s_set_inf_nu = a.cur_rva();
    a.emit(b"?SetInFormFlagWithoutUndo@M3_MDV_Shape@@QAEXJJJ@Z\0");
    let rva_s_it_ctor = a.cur_rva();
    a.emit(b"??0Iterator@M3_MDV_KAW_FairIsle@@QAE@PAV1@JJJJJJ@Z\0");
    let rva_s_it_first = a.cur_rva();
    a.emit(b"?First@Iterator@M3_MDV_KAW_FairIsle@@UAEPBUFairIsleDataType@2@XZ\0");
    let rva_s_it_next = a.cur_rva();
    a.emit(b"?Next@Iterator@M3_MDV_KAW_FairIsle@@UAEPBUFairIsleDataType@2@XZ\0");
    let rva_s_it_rem = a.cur_rva();
    a.emit(b"?RemoveAndGetNext@Iterator@M3_MDV_KAW_FairIsle@@UAEPBUFairIsleDataType@2@XZ\0");
    let rva_s_fi_add = a.cur_rva();
    a.emit(b"?Add@M3_MDV_KAW_FairIsle@@QAEXJABUFairIsleDataType@1@@Z\0");

    while a.code.len() % 4 != 0 {
        a.emit(&[0x90]);
    }

    // ── Pre-expand hook: split dual-sided sequential doubling rows before ExpandModuls ──
    // Entry: exact entry of `M3_ModuleArrExpImp::ExpandModuls` (`ecx = this`, caller stack untouched).
    let rva_pre_entry = a.cur_rva();
    // Save caller ecx/edx/eax only — helper preserves ebx/esi/edi/ebp.
    a.emit(&[0x51]); // push ecx
    let j_call_split = a.jmp_placeholder(&[0xe8]);
    a.emit(&[0x59]); // pop ecx
    // Replay the exact 9 original prologue bytes and jump to ExpandModuls+9.
    a.emit(&[0x55, 0x8b, 0xec, 0x51, 0x53, 0x8b, 0xd9, 0x56, 0x57]);
    let j_pre_cont = a.jmp_placeholder(&[0xe9]);
    a.patch_rel(j_pre_cont, pre_cont_rva);

    // Helper: split_sequential_doubling_rows(ecx = M3_ModuleArrExpImp*)
    // Stack frame (0x100 = 256 bytes):
    //   [ebp - 0x04] = this
    //   [ebp - 0x08] = lds ([this + 0x10])
    //   [ebp - 0x0c] = mdv ([this + 0x08])
    //   [ebp - 0x10] = shape ([this + 0x24])
    //   [ebp - 0x14] = fi ([this + 0x44])
    //   [ebp - 0x18] = pfn_VisualRow
    //   [ebp - 0x1c] = pfn_IsMdvRowValid
    //   [ebp - 0x20] = pfn_InsertVisualRow
    //   [ebp - 0x24] = pfn_IsInForm
    //   [ebp - 0x28] = pfn_SetInFormWithoutUndo
    //   [ebp - 0x2c] = pfn_SetOutlineValidity
    //   [ebp - 0x30] = pfn_IterCtor
    //   [ebp - 0x34] = pfn_IterFirst
    //   [ebp - 0x38] = pfn_IterNext
    //   [ebp - 0x3c] = pfn_IterRemoveNext
    //   [ebp - 0x40] = pfn_FiAdd
    //   [ebp - 0x44] = row (num_rows-1 down to 0)
    //   [ebp - 0x48] = orig_row
    //   [ebp - 0x4c] = new_mdv_row
    //   [ebp - 0x50] = vis_y
    //   [ebp - 0x54] = has_seq_l
    //   [ebp - 0x58] = has_seq_r
    //   [ebp - 0x5c] = first_in
    //   [ebp - 0x60] = last_in
    //   [ebp - 0x64] = x
    //   [ebp - 0x68] = run_start
    //   [ebp - 0x6c] = modified_any
    //   [ebp - 0x90 .. -0x6c] = iter_buf (36 B)
    //   [ebp - 0xb0 .. -0x90] = copy_buf (32 B)
    let rva_split_fn = a.cur_rva();
    a.patch_rel(j_call_split, rva_split_fn);
    a.emit(&[0x55, 0x89, 0xe5, 0x81, 0xec]);
    a.emit_u32(0x140);
    a.emit(&[0x53, 0x56, 0x57]); // push ebx, esi, edi
    a.emit(&[0x89, 0x4d, 0xfc]); // [ebp - 4] = this

    // PIC delta -> ebx = dll_base
    a.emit(&[0xe8, 0, 0, 0, 0]);
    let rva_spic = a.cur_rva();
    a.emit(&[0x5b, 0x81, 0xeb]);
    a.emit_u32(rva_spic);

    let mut s_exit_jmps = Vec::new();
    // Load mdv, lds, shape, fi and guard != NULL
    a.emit(&[0x8b, 0x75, 0xfc]);
    a.emit(&[0x8b, 0x46, 0x08, 0x89, 0x45, 0xf4]); // mdv
    a.emit(&[0x8b, 0x46, 0x10, 0x89, 0x45, 0xf8]); // lds
    a.emit(&[0x8b, 0x46, 0x24, 0x89, 0x45, 0xf0]); // shape
    a.emit(&[0x8b, 0x46, 0x44, 0x89, 0x45, 0xec]); // fi
    for disp in [0xf4u8, 0xf8, 0xf0, 0xec] {
        a.emit(&[0x83, 0x7d, disp, 0x00]);
        s_exit_jmps.push(a.jmp_placeholder(&[0x0f, 0x84]));
    }
    // Check num_rows = [fi + 0x10] in (0 ..= 200000)
    a.emit(&[0x8b, 0x45, 0xec, 0x8b, 0x40, 0x10, 0x85, 0xc0]);
    s_exit_jmps.push(a.jmp_placeholder(&[0x0f, 0x8e]));
    a.emit(&[0x3d]);
    a.emit_u32(200_000);
    s_exit_jmps.push(a.jmp_placeholder(&[0x0f, 0x8f]));
    a.emit(&[0x48, 0x89, 0x45, 0xbc]); // row = num_rows - 1

    // Resolve m3mdv.dll exports
    a.emit(&[0x8d, 0x83]);
    a.emit_u32(rva_m3mdv_w);
    a.emit(&[0x50, 0xff, 0x93]);
    a.emit_u32(iat_getmodw);
    a.emit(&[0x85, 0xc0]);
    s_exit_jmps.push(a.jmp_placeholder(&[0x0f, 0x84]));
    a.emit(&[0x89, 0xc7]); // edi = hM3mdv
    for (sym_rva, disp) in [
        (rva_s_vis_row, 0xe8u8),
        (rva_s_mdv_valid, 0xe4),
        (rva_s_ins_vis, 0xe0),
        (rva_s_is_inf, 0xdc),
        (rva_s_set_inf_nu, 0xd8),
        (rva_s_set_out, 0xd4),
        (rva_s_it_ctor, 0xd0),
        (rva_s_it_first, 0xcc),
        (rva_s_it_next, 0xc8),
        (rva_s_it_rem, 0xc4),
        (rva_s_fi_add, 0xc0),
    ] {
        a.emit(&[0x8d, 0x83]);
        a.emit_u32(sym_rva);
        a.emit(&[0x50, 0x57, 0xff, 0x93]);
        a.emit_u32(iat_getproc);
        a.emit(&[0x85, 0xc0]);
        s_exit_jmps.push(a.jmp_placeholder(&[0x0f, 0x84]));
        a.emit(&[0x89, 0x45, disp]);
    }
    // Resolve pfn_MdvRow -> [ebp - 0xf8], pfn_IsAnyKnitRow -> [ebp - 0xf0]
    a.emit(&[0x8d, 0x83]);
    a.emit_u32(rva_s_mdv_row);
    a.emit(&[0x50, 0x57, 0xff, 0x93]);
    a.emit_u32(iat_getproc);
    a.emit(&[0x85, 0xc0]);
    s_exit_jmps.push(a.jmp_placeholder(&[0x0f, 0x84]));
    a.emit(&[0x89, 0x85]);
    a.emit_i32(-0xf8);
    a.emit(&[0x8d, 0x83]);
    a.emit_u32(rva_s_is_knit);
    a.emit(&[0x50, 0x57, 0xff, 0x93]);
    a.emit_u32(iat_getproc);
    a.emit(&[0x85, 0xc0]);
    s_exit_jmps.push(a.jmp_placeholder(&[0x0f, 0x84]));
    a.emit(&[0x89, 0x85]);
    a.emit_i32(-0xf0);

    // modified_any = 0
    a.emit(&[0xc7, 0x45, 0x94, 0x00, 0x00, 0x00, 0x00]);

    // ── Loop top-down: row = num_rows - 1 down to 0 ──
    let lbl_s_loop = a.cur_rva();
    a.emit(&[0x83, 0x7d, 0xbc, 0x00]); // cmp row, 0
    let js_done = a.jmp_placeholder(&[0x0f, 0x88]); // js .done

    // Fast-path: skip empty row (`fi->hdr->row_ptrs[row] == NULL`)
    a.emit(&[0x8b, 0x45, 0xec]); // eax = fi
    a.emit(&[0x8b, 0x4d, 0xbc, 0x3b, 0x48, 0x10]); // ecx = row; cmp ecx, [fi + 0x10]
    let js_next0 = a.jmp_placeholder(&[0x0f, 0x8d]);
    a.emit(&[0x8b, 0x40, 0x14, 0x85, 0xc0]); // hdr = [fi + 0x14]
    let js_next1 = a.jmp_placeholder(&[0x0f, 0x84]);
    a.emit(&[0x8b, 0x40, 0x1c, 0x85, 0xc0]); // row_ptrs = [hdr + 0x1c]
    let js_next2 = a.jmp_placeholder(&[0x0f, 0x84]);
    a.emit(&[0x83, 0x3c, 0x88, 0x00]); // cmp dword ptr [eax + ecx*4], 0
    let js_next3 = a.jmp_placeholder(&[0x0f, 0x84]);

    // Check mdv->IsMdvRowValid(row)
    a.emit(&[0x51, 0x8b, 0x4d, 0xf4, 0xff, 0x55, 0xe4, 0x84, 0xc0]);
    let js_next4 = a.jmp_placeholder(&[0x0f, 0x84]);

    // Pass 1: check row contains BOTH Left (0x159) and Right (0x2a6) markers with [+0x1e] == 1
    a.emit(&[0xc7, 0x45, 0xac, 0x00, 0x00, 0x00, 0x00]); // has_seq_l = 0
    a.emit(&[0xc7, 0x45, 0xa8, 0x00, 0x00, 0x00, 0x00]); // has_seq_r = 0
    // IterCtor(fi, row, 1, 0, -1, 0x80000000, 0x7fffffff)
    a.emit(&[0x68]); a.emit_u32(0x7fff_ffff);
    a.emit(&[0x68]); a.emit_u32(0x8000_0000);
    a.emit(&[0x6a, 0xff, 0x6a, 0x00, 0x6a, 0x01, 0xff, 0x75, 0xbc, 0xff, 0x75, 0xec]);
    a.emit(&[0x8d, 0x8d]); a.emit_i32(-0x90);
    a.emit(&[0xff, 0x55, 0xd0]); // call IterCtor
    a.emit(&[0x8d, 0x8d]); a.emit_i32(-0x90);
    a.emit(&[0xff, 0x55, 0xcc]); // call IterFirst
    let lbl_p1 = a.cur_rva();
    a.emit(&[0x85, 0xc0]);
    let js_p1_end = a.jmp_placeholder(&[0x0f, 0x84]);
    a.emit(&[0x80, 0x78, 0x1e, 0x01]); // cmp byte ptr [eax + 0x1e], 1
    let js_p1_nxt1 = a.jmp_placeholder(&[0x0f, 0x85]);
    a.emit(&[0xf7, 0x40, 0x04]); a.emit_u32(0x159); // test [eax + 4], 0x159 (LeftDocked|RightV|Left|LeftSleeveLeft|RightSleeveLeft)
    let js_p1_nl = a.jmp_placeholder(&[0x0f, 0x84]);
    a.emit(&[0xc7, 0x45, 0xac, 0x01, 0x00, 0x00, 0x00]); // has_seq_l = 1
    let lbl_p1_nl = a.cur_rva();
    a.patch_rel(js_p1_nl, lbl_p1_nl);
    a.emit(&[0xf7, 0x40, 0x04]); a.emit_u32(0x2a6); // test [eax + 4], 0x2a6 (RightDocked|LeftV|Right|LeftSleeveRight|RightSleeveRight)
    let js_p1_nr = a.jmp_placeholder(&[0x0f, 0x84]);
    a.emit(&[0xc7, 0x45, 0xa8, 0x01, 0x00, 0x00, 0x00]); // has_seq_r = 1
    let lbl_p1_nr = a.cur_rva();
    let lbl_p1_nxt = a.cur_rva();
    a.patch_rel(js_p1_nr, lbl_p1_nr);
    a.patch_rel(js_p1_nxt1, lbl_p1_nxt);
    a.emit(&[0x8d, 0x8d]); a.emit_i32(-0x90);
    a.emit(&[0xff, 0x55, 0xc8]); // call IterNext
    let j_p1_back = a.jmp_placeholder(&[0xe9]);
    a.patch_rel(j_p1_back, lbl_p1);

    let lbl_p1_end = a.cur_rva();
    a.patch_rel(js_p1_end, lbl_p1_end);
    a.emit(&[0x83, 0x7d, 0xac, 0x00]); // has_seq_l != 0?
    let js_next5 = a.jmp_placeholder(&[0x0f, 0x84]);
    a.emit(&[0x83, 0x7d, 0xa8, 0x00]); // has_seq_r != 0?
    let js_next6 = a.jmp_placeholder(&[0x0f, 0x84]);

    // Compute vis_y = mdv->VisualRow(row)
    a.emit(&[0xff, 0x75, 0xbc, 0x8b, 0x4d, 0xf4, 0xff, 0x55, 0xe8, 0x89, 0x45, 0xb0, 0x85, 0xc0]);
    let js_next7 = a.jmp_placeholder(&[0x0f, 0x88]); // vis_y < 0

    // MdvRow IDs are permanent across InsertVisualRow (only KnitRow/VisualRow shifts):
    //   orig_row = row (keeps its physical FairIsle index forever)
    //   Standard Stoll doubling order (proven in bosluklu-son-okey & orgulu-son-okey):
    //     - Blank row (!IsAnyKnitRow(orig)): insert 2 blank rows at vis_y (BELOW orig).
    //     - Knit row  (IsAnyKnitRow(orig)):  insert 2 blank rows at vis_y + 1 (ABOVE orig).
    //   new_r = mdv->MdvRow(k)     (bottom blank row receiving Right 0x2a6)
    //   new_l = mdv->MdvRow(k + 1) (upper blank row receiving Left  0x159)
    //   Post-expand (`KLDS04`) then collapses both blocks via GroupStrickRowsToVisualRow.
    // Locals: [ebp-0x48]=orig, [ebp-0x4c]=new_r, [ebp-0xec]=new_l, [ebp-0xfc]=k, [ebp-0x100]=new_fi_rows
    a.emit(&[0x8b, 0x45, 0xbc, 0x89, 0x45, 0xb8]); // orig = row
    a.emit(&[0xff, 0x75, 0xb8, 0x8b, 0x4d, 0xf8, 0xff, 0x95]); a.emit_i32(-0xf0); // al = lds->IsAnyKnitRow(orig)
    a.emit(&[0x8b, 0x4d, 0xb0]); // ecx = vis_y
    a.emit(&[0x84, 0xc0]);
    let j_ins_blank = a.jmp_placeholder(&[0x0f, 0x84]);
    a.emit(&[0x41]); // inc ecx (knit row -> insert ABOVE orig at vis_y + 1)
    let lbl_ins_here = a.cur_rva();
    a.patch_rel(j_ins_blank, lbl_ins_here);
    a.emit(&[0x6a, 0x02, 0x51, 0x8b, 0x4d, 0xf4, 0xff, 0x55, 0xe0]); // k = mdv->InsertVisualRow(ins_vis, 2)
    a.emit(&[0x89, 0x85]); a.emit_i32(-0xfc);
    a.emit(&[0x85, 0xc0]);
    let js_next8 = a.jmp_placeholder(&[0x0f, 0x88]); // k < 0

    // Read updated fi->num_rows into [ebp - 0x100]
    a.emit(&[0x8b, 0x45, 0xec, 0x8b, 0x40, 0x10, 0x89, 0x85]);
    a.emit_i32(-0x100);

    // new_r = mdv->MdvRow(k)
    a.emit(&[0xff, 0xb5]); a.emit_i32(-0xfc);
    a.emit(&[0x8b, 0x4d, 0xf4, 0xff, 0x95]); a.emit_i32(-0xf8);
    a.emit(&[0x89, 0x45, 0xb4, 0x85, 0xc0]);
    let js_next9 = a.jmp_placeholder(&[0x0f, 0x88]); // new_r < 0
    a.emit(&[0x3b, 0x85]); a.emit_i32(-0x100);
    let js_next_rb = a.jmp_placeholder(&[0x0f, 0x8d]); // new_r >= new_fi_rows
    a.emit(&[0x3b, 0x45, 0xb8]);
    let js_next_ro = a.jmp_placeholder(&[0x0f, 0x84]); // new_r == orig

    // new_l = mdv->MdvRow(k + 1)
    a.emit(&[0x8b, 0x85]); a.emit_i32(-0xfc);
    a.emit(&[0x40, 0x50, 0x8b, 0x4d, 0xf4, 0xff, 0x95]); a.emit_i32(-0xf8);
    a.emit(&[0x89, 0x85]); a.emit_i32(-0xec);
    a.emit(&[0x85, 0xc0]);
    let js_next_ln = a.jmp_placeholder(&[0x0f, 0x88]); // new_l < 0
    a.emit(&[0x3b, 0x85]); a.emit_i32(-0x100);
    let js_next_lb = a.jmp_placeholder(&[0x0f, 0x8d]); // new_l >= new_fi_rows
    a.emit(&[0x3b, 0x45, 0xb8]);
    let js_next_lo = a.jmp_placeholder(&[0x0f, 0x84]); // new_l == orig
    a.emit(&[0x3b, 0x45, 0xb4]);
    let js_next_lr = a.jmp_placeholder(&[0x0f, 0x84]); // new_l == new_r

    // Copy InForm runs from orig_row to new_mdv_row (preserves V-neck / split-piece gaps)
    a.emit(&[0xff, 0x75, 0xb8, 0x8b, 0x4d, 0xf0, 0xff, 0x93]);
    a.emit_u32(iat_first_in);
    a.emit(&[0x89, 0x45, 0xa4, 0x85, 0xc0]); // first_in < 0?
    let js_inf_done1 = a.jmp_placeholder(&[0x0f, 0x88]);
    a.emit(&[0xff, 0x75, 0xb8, 0x8b, 0x4d, 0xf0, 0xff, 0x93]);
    a.emit_u32(iat_last_in);
    a.emit(&[0x89, 0x45, 0xa0, 0x3b, 0x45, 0xa4]); // last_in < first_in?
    let js_inf_done2 = a.jmp_placeholder(&[0x0f, 0x8c]);
    a.emit(&[0x8b, 0x45, 0xa4, 0x89, 0x45, 0x9c]); // x = first_in
    let lbl_inf_outer = a.cur_rva();
    a.emit(&[0x8b, 0x45, 0x9c, 0x3b, 0x45, 0xa0]); // x <= last_in?
    let js_inf_done3 = a.jmp_placeholder(&[0x0f, 0x8f]);
    // Skip out-of-form x
    a.emit(&[0xff, 0x75, 0x9c, 0xff, 0x75, 0xb8, 0x8b, 0x4d, 0xf0, 0xff, 0x55, 0xdc, 0x84, 0xc0]);
    let js_inf_in = a.jmp_placeholder(&[0x0f, 0x85]);
    a.emit(&[0xff, 0x45, 0x9c]); // x++
    let j_inf_b1 = a.jmp_placeholder(&[0xe9]);
    a.patch_rel(j_inf_b1, lbl_inf_outer);
    let lbl_inf_in = a.cur_rva();
    a.patch_rel(js_inf_in, lbl_inf_in);
    a.emit(&[0x8b, 0x45, 0x9c, 0x89, 0x45, 0x98]); // run_start = x
    let lbl_inf_run = a.cur_rva();
    a.emit(&[0xff, 0x45, 0x9c]); // x++
    a.emit(&[0x8b, 0x45, 0x9c, 0x3b, 0x45, 0xa0]); // x > last_in?
    let js_run_end1 = a.jmp_placeholder(&[0x0f, 0x8f]);
    a.emit(&[0xff, 0x75, 0x9c, 0xff, 0x75, 0xb8, 0x8b, 0x4d, 0xf0, 0xff, 0x55, 0xdc, 0x84, 0xc0]);
    let js_run_end2 = a.jmp_placeholder(&[0x0f, 0x84]);
    let j_run_back = a.jmp_placeholder(&[0xe9]);
    a.patch_rel(j_run_back, lbl_inf_run);
    let lbl_run_end = a.cur_rva();
    a.patch_rel(js_run_end1, lbl_run_end);
    a.patch_rel(js_run_end2, lbl_run_end);
    // count = x - run_start; copy InForm run to BOTH new_r and new_l
    a.emit(&[0x8b, 0x45, 0x9c, 0x2b, 0x45, 0x98, 0x85, 0xc0]);
    let js_run_skip = a.jmp_placeholder(&[0x0f, 0x8e]);
    a.emit(&[0x50, 0xff, 0x75, 0x98, 0xff, 0x75, 0xb4, 0x8b, 0x4d, 0xf0, 0xff, 0x55, 0xd8]);
    a.emit(&[0x8b, 0x45, 0x9c, 0x2b, 0x45, 0x98]);
    a.emit(&[0x50, 0xff, 0x75, 0x98, 0xff, 0xb5]); a.emit_i32(-0xec);
    a.emit(&[0x8b, 0x4d, 0xf0, 0xff, 0x55, 0xd8]);
    let lbl_run_skip = a.cur_rva();
    a.patch_rel(js_run_skip, lbl_run_skip);
    let j_inf_b2 = a.jmp_placeholder(&[0xe9]);
    a.patch_rel(j_inf_b2, lbl_inf_outer);

    let lbl_inf_done = a.cur_rva();
    for p in [js_inf_done1, js_inf_done2, js_inf_done3] {
        a.patch_rel(p, lbl_inf_done);
    }

    // Pass 2a: move Right (0x2a6) markers with [+0x1e] == 1 from orig_row to new_r (lower blank row)
    a.emit(&[0x68]); a.emit_u32(0x7fff_ffff);
    a.emit(&[0x68]); a.emit_u32(0x8000_0000);
    a.emit(&[0x6a, 0xff, 0x68]); a.emit_u32(0x2a6);
    a.emit(&[0x6a, 0x01, 0xff, 0x75, 0xb8, 0xff, 0x75, 0xec]);
    a.emit(&[0x8d, 0x8d]); a.emit_i32(-0x90);
    a.emit(&[0xff, 0x55, 0xd0]); // IterCtor
    a.emit(&[0x8d, 0x8d]); a.emit_i32(-0x90);
    a.emit(&[0xff, 0x55, 0xcc]); // IterFirst
    let lbl_p2r_mv = a.cur_rva();
    a.emit(&[0x85, 0xc0]);
    let js_p2r_mv_end = a.jmp_placeholder(&[0x0f, 0x84]);
    a.emit(&[0x80, 0x78, 0x1e, 0x01]);
    let js_p2r_mv_skip = a.jmp_placeholder(&[0x0f, 0x85]);
    a.emit(&[0x89, 0xc6]);
    a.emit(&[0x8d, 0xbd]); a.emit_i32(-0xb0);
    a.emit(&[0xb9, 0x08, 0x00, 0x00, 0x00, 0xf3, 0xa5]);
    a.emit(&[0xc6, 0x85]); a.emit_i32(-0xb0 + 0x1e); a.emit(&[0x00]);
    a.emit(&[0x8d, 0x85]); a.emit_i32(-0xb0);
    a.emit(&[0x50, 0xff, 0x75, 0xb4, 0x8b, 0x4d, 0xec, 0xff, 0x55, 0xc0]); // fi->Add(new_r, &copy_buf)
    a.emit(&[0x8d, 0x8d]); a.emit_i32(-0x90);
    a.emit(&[0xff, 0x55, 0xc4]); // RemoveAndGetNext
    let j_p2r_b1 = a.jmp_placeholder(&[0xe9]);
    a.patch_rel(j_p2r_b1, lbl_p2r_mv);
    let lbl_p2r_mv_skip = a.cur_rva();
    a.patch_rel(js_p2r_mv_skip, lbl_p2r_mv_skip);
    a.emit(&[0x8d, 0x8d]); a.emit_i32(-0x90);
    a.emit(&[0xff, 0x55, 0xc8]); // Next
    let j_p2r_b2 = a.jmp_placeholder(&[0xe9]);
    a.patch_rel(j_p2r_b2, lbl_p2r_mv);
    let lbl_p2r_mv_end = a.cur_rva();
    a.patch_rel(js_p2r_mv_end, lbl_p2r_mv_end);

    // Pass 2b: move Left (0x159) markers with [+0x1e] == 1 from orig_row to new_l (upper blank row)
    a.emit(&[0x68]); a.emit_u32(0x7fff_ffff);
    a.emit(&[0x68]); a.emit_u32(0x8000_0000);
    a.emit(&[0x6a, 0xff, 0x68]); a.emit_u32(0x159);
    a.emit(&[0x6a, 0x01, 0xff, 0x75, 0xb8, 0xff, 0x75, 0xec]);
    a.emit(&[0x8d, 0x8d]); a.emit_i32(-0x90);
    a.emit(&[0xff, 0x55, 0xd0]); // IterCtor
    a.emit(&[0x8d, 0x8d]); a.emit_i32(-0x90);
    a.emit(&[0xff, 0x55, 0xcc]); // IterFirst
    let lbl_p2l_mv = a.cur_rva();
    a.emit(&[0x85, 0xc0]);
    let js_p2l_mv_end = a.jmp_placeholder(&[0x0f, 0x84]);
    a.emit(&[0x80, 0x78, 0x1e, 0x01]);
    let js_p2l_mv_skip = a.jmp_placeholder(&[0x0f, 0x85]);
    a.emit(&[0x89, 0xc6]);
    a.emit(&[0x8d, 0xbd]); a.emit_i32(-0xb0);
    a.emit(&[0xb9, 0x08, 0x00, 0x00, 0x00, 0xf3, 0xa5]);
    a.emit(&[0xc6, 0x85]); a.emit_i32(-0xb0 + 0x1e); a.emit(&[0x00]);
    a.emit(&[0x8d, 0x85]); a.emit_i32(-0xb0);
    a.emit(&[0x50, 0xff, 0xb5]); a.emit_i32(-0xec);
    a.emit(&[0x8b, 0x4d, 0xec, 0xff, 0x55, 0xc0]); // fi->Add(new_l, &copy_buf)
    a.emit(&[0x8d, 0x8d]); a.emit_i32(-0x90);
    a.emit(&[0xff, 0x55, 0xc4]); // RemoveAndGetNext
    let j_p2l_b1 = a.jmp_placeholder(&[0xe9]);
    a.patch_rel(j_p2l_b1, lbl_p2l_mv);
    let lbl_p2l_mv_skip = a.cur_rva();
    a.patch_rel(js_p2l_mv_skip, lbl_p2l_mv_skip);
    a.emit(&[0x8d, 0x8d]); a.emit_i32(-0x90);
    a.emit(&[0xff, 0x55, 0xc8]); // Next
    let j_p2l_b2 = a.jmp_placeholder(&[0xe9]);
    a.patch_rel(j_p2l_b2, lbl_p2l_mv);
    let lbl_p2l_mv_end = a.cur_rva();
    a.patch_rel(js_p2l_mv_end, lbl_p2l_mv_end);

    a.emit(&[0xc7, 0x45, 0x94, 0x01, 0x00, 0x00, 0x00]); // modified_any = 1

    let lbl_s_next = a.cur_rva();
    for p in [
        js_next0, js_next1, js_next2, js_next3, js_next4, js_next5, js_next6, js_next7,
        js_next8, js_next9, js_next_rb, js_next_ro, js_next_ln, js_next_lb, js_next_lo, js_next_lr,
    ] {
        a.patch_rel(p, lbl_s_next);
    }
    a.emit(&[0xff, 0x4d, 0xbc]); // row--
    let j_s_back = a.jmp_placeholder(&[0xe9]);
    a.patch_rel(j_s_back, lbl_s_loop);

    let lbl_s_done = a.cur_rva();
    a.patch_rel(js_done, lbl_s_done);
    a.emit(&[0x83, 0x7d, 0x94, 0x00]);
    let js_no_inv = a.jmp_placeholder(&[0x0f, 0x84]);
    a.emit(&[0x6a, 0x00, 0x8b, 0x4d, 0xf0, 0xff, 0x55, 0xd4]); // shape->SetOutlineValidity(false)
    let lbl_s_exit = a.cur_rva();
    a.patch_rel(js_no_inv, lbl_s_exit);
    for p in s_exit_jmps {
        a.patch_rel(p, lbl_s_exit);
    }
    a.emit(&[0x5f, 0x5e, 0x5b, 0x89, 0xec, 0x5d, 0xc3]);

    // Hook entry: called in place of `call orig_target_rva` with ecx = M3_ModuleArrExpImp*
    let rva_entry = a.cur_rva();
    a.emit(&[0x51]); // push ecx
    a.call_rva(orig_target_rva);
    a.emit(&[0x59]); // pop ecx

    // Stack frame: 0x900 (2304 bytes < 4096, safe without _chkstk)
    //   [ebp - 0x04] = this (M3_ModuleArrExpImp*)
    //   [ebp - 0x08] = dll_base
    //   [ebp - 0x0c] = mdv    ([this + 0x08])
    //   [ebp - 0x10] = lds    ([this + 0x10])
    //   [ebp - 0x14] = shape  ([this + 0x24])
    //   [ebp - 0x18] = fi     ([this + 0x44])
    //   [ebp - 0x1c] = k_first
    //   [ebp - 0x20] = pfn_IsFairIsleMarkerInRow
    //   [ebp - 0x24] = pfn_IsAnyKnitRow
    //   [ebp - 0x28] = pfn_MdvRow
    //   [ebp - 0x2c] = pfn_GetTopNeedleAction
    //   [ebp - 0x30] = pfn_ClearInFormFlag
    //   [ebp - 0x34] = pfn_SetOutlineValidity
    //   [ebp - 0x38] = k
    //   [ebp - 0x3c] = k_lo
    //   [ebp - 0x40] = k_hi
    //   [ebp - 0x44] = block_left
    //   [ebp - 0x48] = block_right
    //   [ebp - 0x4c] = block_w
    //   [ebp - 0x50] = top_left
    //   [ebp - 0x54] = top_right
    //   [ebp - 0x58] = cur_min
    //   [ebp - 0x5c] = cur_max
    //   [ebp - 0x60] = trimmed_any
    //   [ebp - 0x64] = kk
    //   [ebp - 0x68] = bed
    //   [ebp - 0x6c] = k_last
    //   [ebp - 0x70] = yy
    //   [ebp - 0x74] = pfn_k_first
    //   [ebp - 0x78] = pfn_IsInForm
    //   [ebp - 0x7c] = pfn_k_last
    //   [ebp - 0x80] = x_probe
    //   [ebp - 0x8e0 .. -0xe0] = na_buf[2048]
    a.emit(&[0x55, 0x89, 0xe5, 0x81, 0xec]);
    a.emit_u32(0x900);
    a.emit(&[0x53, 0x56, 0x57]); // push ebx, esi, edi
    a.emit(&[0x89, 0x4d, 0xfc]); // [ebp - 4] = this

    // PIC base -> ebx
    a.emit(&[0xe8, 0, 0, 0, 0]);
    let rva_pic = a.cur_rva();
    a.emit(&[0x5b, 0x81, 0xeb]);
    a.emit_u32(rva_pic);
    a.emit(&[0x89, 0x5d, 0xf8]);

    // Load mdv, lds, shape, fi and guard against NULL
    a.emit(&[0x8b, 0x75, 0xfc]);
    a.emit(&[0x8b, 0x46, 0x08, 0x89, 0x45, 0xf4]);
    a.emit(&[0x8b, 0x46, 0x10, 0x89, 0x45, 0xf0]);
    a.emit(&[0x8b, 0x46, 0x24, 0x89, 0x45, 0xec]);
    a.emit(&[0x8b, 0x46, 0x44, 0x89, 0x45, 0xe8]);
    let mut exit_jmps = Vec::new();
    for disp in [0xf4u8, 0xf0, 0xec, 0xe8] {
        a.emit(&[0x83, 0x7d, disp, 0x00]);
        exit_jmps.push(a.jmp_placeholder(&[0x0f, 0x84]));
    }

    // Resolve m3mdv.dll exports
    a.emit(&[0x8d, 0x83]);
    a.emit_u32(rva_m3mdv_w);
    a.emit(&[0x50, 0xff, 0x93]);
    a.emit_u32(iat_getmodw);
    a.emit(&[0x85, 0xc0]);
    exit_jmps.push(a.jmp_placeholder(&[0x0f, 0x84]));
    a.emit(&[0x89, 0xc7]); // edi = hM3mdv
    for (sym_rva, disp) in [
        (rva_s_fi_row, 0xe0u8),
        (rva_s_is_knit, 0xdc),
        (rva_s_mdv_row, 0xd8),
        (rva_s_get_na, 0xd4),
        (rva_s_is_inf, 0x88),
        (rva_s_clr_inf, 0xd0),
        (rva_s_set_out, 0xcc),
        (rva_s_k_first, 0x8c),
        (rva_s_k_last, 0x84),
    ] {
        a.emit(&[0x8d, 0x83]);
        a.emit_u32(sym_rva);
        a.emit(&[0x50, 0x57, 0xff, 0x93]);
        a.emit_u32(iat_getproc);
        a.emit(&[0x85, 0xc0]);
        exit_jmps.push(a.jmp_placeholder(&[0x0f, 0x84]));
        a.emit(&[0x89, 0x45, disp]);
    }

    // Resolve pfn_VisualRowOfKnitRow -> [ebp - 0x84], pfn_GroupStrickRows -> [ebp - 0x88]
    for (sym_rva, slot) in [(rva_s_vis_of_k, -0x84i32), (rva_s_grp_vis, -0x88i32)] {
        a.emit(&[0x8d, 0x83]);
        a.emit_u32(sym_rva);
        a.emit(&[0x50, 0x57, 0xff, 0x93]);
        a.emit_u32(iat_getproc);
        a.emit(&[0x85, 0xc0]);
        exit_jmps.push(a.jmp_placeholder(&[0x0f, 0x84]));
        a.emit(&[0x89, 0x85]);
        a.emit_i32(slot);
    }

    // k_first = mdv->KnitRowOfFirstNormalMdvRow(), k_last = mdv->KnitRowOfLastNormalMdvRow()
    a.emit(&[0x8b, 0x4d, 0xf4, 0xff, 0x55, 0x8c, 0x89, 0x45, 0xe4]);
    a.emit(&[0x8b, 0x4d, 0xf4, 0xff, 0x55, 0x84, 0x89, 0x45, 0x94]);
    // Require k_first >= 0 && k_last - k_first >= 3
    a.emit(&[0x83, 0x7d, 0xe4, 0x00]);
    exit_jmps.push(a.jmp_placeholder(&[0x0f, 0x88]));
    a.emit(&[0x8b, 0x45, 0x94, 0x2b, 0x45, 0xe4, 0x83, 0xf8, 0x03]);
    exit_jmps.push(a.jmp_placeholder(&[0x0f, 0x8c]));

    // trimmed_any = 0, k = k_first
    a.emit(&[0xc7, 0x45, 0xa0, 0x00, 0x00, 0x00, 0x00]);
    a.emit(&[0x8b, 0x45, 0xe4, 0x89, 0x45, 0xc8]);

    // ---- Outer loop over visual/knit rows k in [k_first .. k_last - 1] ----
    let lbl_outer = a.cur_rva();
    a.emit(&[0x8b, 0x45, 0xc8, 0x3b, 0x45, 0x94]);
    let j_outer_done = a.jmp_placeholder(&[0x0f, 0x8d]);

    // yy = mdv->MdvRow(k); skip invalid sentinels (< 0 or >= 0xfffe)
    a.emit(&[0xff, 0x75, 0xc8, 0x8b, 0x4d, 0xf4, 0xff, 0x55, 0xd8, 0x89, 0x45, 0x90]);
    a.emit(&[0x3d, 0xfe, 0xff, 0x00, 0x00]);
    let j_next_k0 = a.jmp_placeholder(&[0x0f, 0x83]);

    // !lds->IsAnyKnitRow(yy)
    a.emit(&[0xff, 0x75, 0x90, 0x8b, 0x4d, 0xf0, 0xff, 0x55, 0xdc, 0x84, 0xc0]);
    let j_next_k1 = a.jmp_placeholder(&[0x0f, 0x85]);

    // block_left, block_right
    a.emit(&[0xff, 0x75, 0x90, 0x8b, 0x4d, 0xec, 0xff, 0x93]);
    a.emit_u32(iat_first_in);
    a.emit(&[0x89, 0x45, 0xbc, 0x85, 0xc0]);
    let j_next_k2 = a.jmp_placeholder(&[0x0f, 0x88]);
    a.emit(&[0xff, 0x75, 0x90, 0x8b, 0x4d, 0xec, 0xff, 0x93]);
    a.emit_u32(iat_last_in);
    a.emit(&[0x89, 0x45, 0xb8, 0x3b, 0x45, 0xbc]);
    let j_next_k3 = a.jmp_placeholder(&[0x0f, 0x8c]);

    // k_lo = k, k_hi = k
    a.emit(&[0x8b, 0x45, 0xc8, 0x89, 0x45, 0xc4, 0x89, 0x45, 0xc0]);

    // Extend k_hi while k_hi + 1 < k_last && !IsAnyKnitRow(MdvRow(k_hi+1)) && same bounds
    let lbl_ext = a.cur_rva();
    a.emit(&[0x8b, 0x75, 0xc0, 0x46]); // esi = k_hi + 1
    a.emit(&[0x3b, 0x75, 0x94]);
    let j_ext_done1 = a.jmp_placeholder(&[0x0f, 0x8d]);
    a.emit(&[0x56, 0x8b, 0x4d, 0xf4, 0xff, 0x55, 0xd8, 0x89, 0xc7, 0x3d, 0xfe, 0xff, 0x00, 0x00]);
    let j_ext_done0 = a.jmp_placeholder(&[0x0f, 0x83]);
    a.emit(&[0x57, 0x8b, 0x4d, 0xf0, 0xff, 0x55, 0xdc, 0x84, 0xc0]);
    let j_ext_done2 = a.jmp_placeholder(&[0x0f, 0x85]);
    a.emit(&[0x57, 0x8b, 0x4d, 0xec, 0xff, 0x93]);
    a.emit_u32(iat_first_in);
    a.emit(&[0x3b, 0x45, 0xbc]);
    let j_ext_done3 = a.jmp_placeholder(&[0x0f, 0x85]);
    a.emit(&[0x57, 0x8b, 0x4d, 0xec, 0xff, 0x93]);
    a.emit_u32(iat_last_in);
    a.emit(&[0x3b, 0x45, 0xb8]);
    let j_ext_done4 = a.jmp_placeholder(&[0x0f, 0x85]);
    a.emit(&[0x89, 0x75, 0xc0]); // k_hi = esi
    let j_ext_back = a.jmp_placeholder(&[0xe9]);
    a.patch_rel(j_ext_back, lbl_ext);

    let lbl_ext_done = a.cur_rva();
    for p in [j_ext_done0, j_ext_done1, j_ext_done2, j_ext_done3, j_ext_done4] {
        a.patch_rel(p, lbl_ext_done);
    }

    // Require block_len = k_hi - k_lo + 1 >= 2
    a.emit(&[0x8b, 0x45, 0xc0, 0x2b, 0x45, 0xc4, 0x40, 0x83, 0xf8, 0x02]);
    let j_skip_blk1 = a.jmp_placeholder(&[0x0f, 0x8c]);

    // Check top row k_hi + 1 -> y_top = MdvRow(k_hi + 1) (< 0xfffe)
    a.emit(&[0x8b, 0x75, 0xc0, 0x46]);
    a.emit(&[0x56, 0x8b, 0x4d, 0xf4, 0xff, 0x55, 0xd8, 0x89, 0xc7, 0x3d, 0xfe, 0xff, 0x00, 0x00]);
    let j_skip_blk2a = a.jmp_placeholder(&[0x0f, 0x83]);
    a.emit(&[0x57, 0x8b, 0x4d, 0xec, 0xff, 0x93]);
    a.emit_u32(iat_first_in);
    a.emit(&[0x89, 0x45, 0xb0, 0x85, 0xc0]);
    let j_skip_blk2 = a.jmp_placeholder(&[0x0f, 0x88]);
    a.emit(&[0x57, 0x8b, 0x4d, 0xec, 0xff, 0x93]);
    a.emit_u32(iat_last_in);
    a.emit(&[0x89, 0x45, 0xac, 0x3b, 0x45, 0xb0]);
    let j_skip_blk3 = a.jmp_placeholder(&[0x0f, 0x8c]);

    // Require top_left > block_left || top_right < block_right
    a.emit(&[0x8b, 0x45, 0xb0, 0x3b, 0x45, 0xbc]);
    let j_is_narrow1 = a.jmp_placeholder(&[0x0f, 0x8f]);
    a.emit(&[0x8b, 0x45, 0xac, 0x3b, 0x45, 0xb8]);
    let j_skip_blk4 = a.jmp_placeholder(&[0x0f, 0x8d]);

    let lbl_is_narrow = a.cur_rva();
    a.patch_rel(j_is_narrow1, lbl_is_narrow);

    // Confirm doubling block via IsFairIsleMarkerInRow on [max(k_first, k_lo-2) .. min(k_last, k_hi+2)]
    a.emit(&[0x8b, 0x75, 0xc4, 0x83, 0xee, 0x02, 0x3b, 0x75, 0xe4]);
    let j_kk_ge = a.jmp_placeholder(&[0x0f, 0x8d]);
    a.emit(&[0x8b, 0x75, 0xe4]);
    let lbl_kk_ge = a.cur_rva();
    a.patch_rel(j_kk_ge, lbl_kk_ge);

    a.emit(&[0x8b, 0x7d, 0xc0, 0x83, 0xc7, 0x02, 0x3b, 0x7d, 0x94]);
    let j_kk_le = a.jmp_placeholder(&[0x0f, 0x8e]);
    a.emit(&[0x8b, 0x7d, 0x94]);
    let lbl_kk_le = a.cur_rva();
    a.patch_rel(j_kk_le, lbl_kk_le);

    let lbl_fi_loop = a.cur_rva();
    a.emit(&[0x39, 0xfe]);
    let j_no_fi = a.jmp_placeholder(&[0x0f, 0x8f]);
    a.emit(&[0x56, 0x8b, 0x4d, 0xf4, 0xff, 0x55, 0xd8]);
    a.emit(&[0x3d, 0xfe, 0xff, 0x00, 0x00]);
    let j_fi_next = a.jmp_placeholder(&[0x0f, 0x83]);
    a.emit(&[0x50, 0x8b, 0x4d, 0xe8, 0xff, 0x55, 0xe0, 0x84, 0xc0]);
    let j_fi_ok = a.jmp_placeholder(&[0x0f, 0x85]);
    let lbl_fi_next = a.cur_rva();
    a.patch_rel(j_fi_next, lbl_fi_next);
    a.emit(&[0x46]);
    let j_fi_back = a.jmp_placeholder(&[0xe9]);
    a.patch_rel(j_fi_back, lbl_fi_loop);

    let lbl_fi_ok = a.cur_rva();
    a.patch_rel(j_fi_ok, lbl_fi_ok);

    // Check 1 <= block_w <= 2048
    a.emit(&[0x8b, 0x45, 0xb8, 0x2b, 0x45, 0xbc, 0x40, 0x89, 0x45, 0xb4]);
    a.emit(&[0x85, 0xc0]);
    let j_skip_blk5 = a.jmp_placeholder(&[0x0f, 0x8e]);
    a.emit(&[0x3d]);
    a.emit_u32(2048);
    let j_skip_blk6 = a.jmp_placeholder(&[0x0f, 0x8f]);

    // cur_min = clamp(top_left, block_left, block_right)
    a.emit(&[0x8b, 0x45, 0xb0, 0x3b, 0x45, 0xbc]);
    let j_c1 = a.jmp_placeholder(&[0x0f, 0x8d]);
    a.emit(&[0x8b, 0x45, 0xbc]);
    let lbl_c1 = a.cur_rva();
    a.patch_rel(j_c1, lbl_c1);
    a.emit(&[0x3b, 0x45, 0xb8]);
    let j_c2 = a.jmp_placeholder(&[0x0f, 0x8e]);
    a.emit(&[0x8b, 0x45, 0xb8]);
    let lbl_c2 = a.cur_rva();
    a.patch_rel(j_c2, lbl_c2);
    a.emit(&[0x89, 0x45, 0xa8]);

    // cur_max = clamp(top_right, block_left, block_right)
    a.emit(&[0x8b, 0x45, 0xac, 0x3b, 0x45, 0xbc]);
    let j_c3 = a.jmp_placeholder(&[0x0f, 0x8d]);
    a.emit(&[0x8b, 0x45, 0xbc]);
    let lbl_c3 = a.cur_rva();
    a.patch_rel(j_c3, lbl_c3);
    a.emit(&[0x3b, 0x45, 0xb8]);
    let j_c4 = a.jmp_placeholder(&[0x0f, 0x8e]);
    a.emit(&[0x8b, 0x45, 0xb8]);
    let lbl_c4 = a.cur_rva();
    a.patch_rel(j_c4, lbl_c4);
    a.emit(&[0x89, 0x45, 0xa4]);

    // Top-down visual loop: kk = k_hi down to k_lo
    a.emit(&[0x8b, 0x45, 0xc0, 0x89, 0x45, 0x9c]);
    let lbl_td = a.cur_rva();
    a.emit(&[0x8b, 0x45, 0x9c, 0x3b, 0x45, 0xc4]);
    let j_td_done = a.jmp_placeholder(&[0x0f, 0x8c]);

    // yy = mdv->MdvRow(kk) (< 0xfffe)
    a.emit(&[0xff, 0x75, 0x9c, 0x8b, 0x4d, 0xf4, 0xff, 0x55, 0xd8, 0x89, 0x45, 0x90]);
    a.emit(&[0x3d, 0xfe, 0xff, 0x00, 0x00]);
    let j_td_next = a.jmp_placeholder(&[0x0f, 0x83]);

    // Scan bed = 0 (Front) and bed = 1 (Back)
    a.emit(&[0xc7, 0x45, 0x98, 0x00, 0x00, 0x00, 0x00]);
    let lbl_bed = a.cur_rva();
    a.emit(&[0x8d, 0x85]);
    a.emit_i32(-0x8e0);
    a.emit(&[0x50, 0xff, 0x75, 0xb4, 0xff, 0x75, 0xbc, 0xff, 0x75, 0x90, 0xff, 0x75, 0x98]);
    a.emit(&[0x8b, 0x4d, 0xf0, 0xff, 0x55, 0xd4]); // lds->GetTopNeedleAction

    a.emit(&[0x8d, 0xb5]);
    a.emit_i32(-0x8e0);
    a.emit(&[0x31, 0xc9, 0x8b, 0x55, 0xb4]);
    let lbl_scan = a.cur_rva();
    a.emit(&[0x39, 0xd1]);
    let j_scan_done = a.jmp_placeholder(&[0x0f, 0x8d]);
    a.emit(&[0x80, 0x3c, 0x0e, 0x01]); // <= 1 is empty (0=None, 1=Empty/Miss), >= 2 is active
    let j_scan_next = a.jmp_placeholder(&[0x0f, 0x86]);
    a.emit(&[0x8b, 0x45, 0xbc, 0x01, 0xc8]); // x = block_left + i
    a.emit(&[0x3b, 0x45, 0xa8]);
    let j_nlt = a.jmp_placeholder(&[0x0f, 0x8d]);
    a.emit(&[0x89, 0x45, 0xa8]);
    let lbl_nlt = a.cur_rva();
    a.patch_rel(j_nlt, lbl_nlt);
    a.emit(&[0x3b, 0x45, 0xa4]);
    let j_ngt = a.jmp_placeholder(&[0x0f, 0x8e]);
    a.emit(&[0x89, 0x45, 0xa4]);
    let lbl_ngt = a.cur_rva();
    a.patch_rel(j_ngt, lbl_ngt);
    let lbl_scan_next = a.cur_rva();
    a.patch_rel(j_scan_next, lbl_scan_next);
    a.emit(&[0x41]);
    let j_sb = a.jmp_placeholder(&[0xe9]);
    a.patch_rel(j_sb, lbl_scan);

    let lbl_scan_done = a.cur_rva();
    a.patch_rel(j_scan_done, lbl_scan_done);
    a.emit(&[0xff, 0x45, 0x98, 0x83, 0x7d, 0x98, 0x02]);
    let j_bb = a.jmp_placeholder(&[0x0f, 0x8c]);
    a.patch_rel(j_bb, lbl_bed);

    // Clear left outer margin walking outward from cur_min - 1 down to block_left,
    // stopping at any out-of-form V-neck / split-piece gap (`!shape->IsInForm(yy, x)`).
    a.emit(&[0x8b, 0x45, 0xa8, 0x3b, 0x45, 0xbc]); // cmp cur_min, block_left
    let j_nol_cmp = a.jmp_placeholder(&[0x0f, 0x8e]);
    a.emit(&[0x48, 0x89, 0x45, 0x80]); // dec eax; mov [ebp - 0x80], eax (x_probe = cur_min - 1)
    let lbl_l_scan = a.cur_rva();
    a.emit(&[0x8b, 0x45, 0x80, 0x3b, 0x45, 0xbc]); // cmp x_probe, block_left
    let j_l_done1 = a.jmp_placeholder(&[0x0f, 0x8c]); // jl
    a.emit(&[0xff, 0x75, 0x80, 0xff, 0x75, 0x90, 0x8b, 0x4d, 0xec, 0xff, 0x55, 0x88, 0x84, 0xc0]);
    let j_l_done2 = a.jmp_placeholder(&[0x0f, 0x84]); // jz (!IsInForm)
    a.emit(&[0xff, 0x4d, 0x80]); // dec dword ptr [ebp - 0x80]
    let j_l_back = a.jmp_placeholder(&[0xe9]);
    a.patch_rel(j_l_back, lbl_l_scan);
    let lbl_l_done = a.cur_rva();
    a.patch_rel(j_l_done1, lbl_l_done);
    a.patch_rel(j_l_done2, lbl_l_done);
    a.emit(&[0x8b, 0x55, 0x80, 0x42, 0x8b, 0x45, 0xa8, 0x29, 0xd0, 0x85, 0xc0]); // edx = x_probe+1, eax = cur_min - edx
    let j_nol_cnt = a.jmp_placeholder(&[0x0f, 0x8e]);
    a.emit(&[0x50, 0x52, 0xff, 0x75, 0x90, 0x8b, 0x4d, 0xec, 0xff, 0x55, 0xd0]);
    a.emit(&[0xc7, 0x45, 0xa0, 0x01, 0x00, 0x00, 0x00]);
    let lbl_nol = a.cur_rva();
    a.patch_rel(j_nol_cmp, lbl_nol);
    a.patch_rel(j_nol_cnt, lbl_nol);

    // Clear right outer margin walking outward from cur_max + 1 up to block_right,
    // stopping at any out-of-form V-neck / split-piece gap (`!shape->IsInForm(yy, x)`).
    a.emit(&[0x8b, 0x45, 0xb8, 0x3b, 0x45, 0xa4]); // cmp block_right, cur_max
    let j_nor_cmp = a.jmp_placeholder(&[0x0f, 0x8e]);
    a.emit(&[0x8b, 0x45, 0xa4, 0x40, 0x89, 0x45, 0x80]); // mov eax, cur_max; inc eax; mov [ebp - 0x80], eax
    let lbl_r_scan = a.cur_rva();
    a.emit(&[0x8b, 0x45, 0x80, 0x3b, 0x45, 0xb8]); // cmp x_probe, block_right
    let j_r_done1 = a.jmp_placeholder(&[0x0f, 0x8f]); // jg
    a.emit(&[0xff, 0x75, 0x80, 0xff, 0x75, 0x90, 0x8b, 0x4d, 0xec, 0xff, 0x55, 0x88, 0x84, 0xc0]);
    let j_r_done2 = a.jmp_placeholder(&[0x0f, 0x84]); // jz (!IsInForm)
    a.emit(&[0xff, 0x45, 0x80]); // inc dword ptr [ebp - 0x80]
    let j_r_back = a.jmp_placeholder(&[0xe9]);
    a.patch_rel(j_r_back, lbl_r_scan);
    let lbl_r_done = a.cur_rva();
    a.patch_rel(j_r_done1, lbl_r_done);
    a.patch_rel(j_r_done2, lbl_r_done);
    a.emit(&[0x8b, 0x55, 0xa4, 0x42, 0x8b, 0x45, 0x80, 0x29, 0xd0, 0x85, 0xc0]); // edx = cur_max+1, eax = x_probe - edx
    let j_nor_cnt = a.jmp_placeholder(&[0x0f, 0x8e]);
    a.emit(&[0x50, 0x52, 0xff, 0x75, 0x90, 0x8b, 0x4d, 0xec, 0xff, 0x55, 0xd0]);
    a.emit(&[0xc7, 0x45, 0xa0, 0x01, 0x00, 0x00, 0x00]);
    let lbl_nor = a.cur_rva();
    a.patch_rel(j_nor_cmp, lbl_nor);
    a.patch_rel(j_nor_cnt, lbl_nor);

    let lbl_td_next = a.cur_rva();
    a.patch_rel(j_td_next, lbl_td_next);
    a.emit(&[0xff, 0x4d, 0x9c]); // kk--
    let j_tdb = a.jmp_placeholder(&[0xe9]);
    a.patch_rel(j_tdb, lbl_td);

    let lbl_td_done = a.cur_rva();
    a.patch_rel(j_td_done, lbl_td_done);

    // Fold this completed doubling transfer block [k_lo .. k_hi] into the previous row's
    // VisualRow (starting from the FIRST knit row of that VisualRow so GroupStrickRowsToVisualRow
    // includes `orig`/prev row instead of splitting it off at k_lo - 1!).
    a.emit(&[0x8b, 0x45, 0xc4, 0x3b, 0x45, 0xe4]); // cmp k_lo, k_first
    let j_no_grp1 = a.jmp_placeholder(&[0x0f, 0x8e]);
    a.emit(&[0x48, 0x89, 0xc7]); // dec eax; mov edi, eax (k_start = k_lo - 1)
    a.emit(&[0x57, 0x8b, 0x4d, 0xf4, 0xff, 0x95]); a.emit_i32(-0x84); // target_vis = VisualRowOfKnitRow(k_start)
    a.emit(&[0x85, 0xc0]);
    let j_no_grp2 = a.jmp_placeholder(&[0x0f, 0x88]);
    a.emit(&[0x89, 0xc6]); // esi = target_vis
    a.emit(&[0xff, 0x75, 0xc4, 0x8b, 0x4d, 0xf4, 0xff, 0x95]); a.emit_i32(-0x84); // cur_vis = VisualRowOfKnitRow(k_lo)
    a.emit(&[0x85, 0xc0]);
    let j_no_grp3 = a.jmp_placeholder(&[0x0f, 0x88]);
    a.emit(&[0x39, 0xf0]); // cur_vis == target_vis?
    let j_no_grp4 = a.jmp_placeholder(&[0x0f, 0x84]);
    // Walk edi back to the first knit row sharing target_vis (keeps multi-block merges in ONE F8 group).
    let lbl_grp_walk = a.cur_rva();
    a.emit(&[0x3b, 0x7d, 0xe4]); // cmp edi, k_first
    let j_grp_go1 = a.jmp_placeholder(&[0x0f, 0x8e]);
    a.emit(&[0x8d, 0x47, 0xff, 0x50, 0x8b, 0x4d, 0xf4, 0xff, 0x95]); a.emit_i32(-0x84); // VisualRowOfKnitRow(edi - 1)
    a.emit(&[0x39, 0xf0]); // == target_vis?
    let j_grp_go2 = a.jmp_placeholder(&[0x0f, 0x85]);
    a.emit(&[0x4f]); // dec edi
    let j_grp_wb = a.jmp_placeholder(&[0xe9]);
    a.patch_rel(j_grp_wb, lbl_grp_walk);
    let lbl_grp_go = a.cur_rva();
    a.patch_rel(j_grp_go1, lbl_grp_go);
    a.patch_rel(j_grp_go2, lbl_grp_go);
    a.emit(&[0x56, 0xff, 0x75, 0xc0, 0x57, 0x8b, 0x4d, 0xf4, 0xff, 0x95]); a.emit_i32(-0x88); // GroupStrickRowsToVisualRow(k_start, k_hi, target_vis)
    let lbl_no_grp = a.cur_rva();
    for p in [j_no_grp1, j_no_grp2, j_no_grp3, j_no_grp4] {
        a.patch_rel(p, lbl_no_grp);
    }

    let lbl_skip_blk = a.cur_rva();
    for p in [
        j_skip_blk1,
        j_skip_blk2a,
        j_skip_blk2,
        j_skip_blk3,
        j_skip_blk4,
        j_no_fi,
        j_skip_blk5,
        j_skip_blk6,
    ] {
        a.patch_rel(p, lbl_skip_blk);
    }
    a.emit(&[0x8b, 0x45, 0xc0, 0x40, 0x89, 0x45, 0xc8]); // k = k_hi + 1
    let j_ob1 = a.jmp_placeholder(&[0xe9]);
    a.patch_rel(j_ob1, lbl_outer);

    let lbl_next_k = a.cur_rva();
    for p in [j_next_k0, j_next_k1, j_next_k2, j_next_k3] {
        a.patch_rel(p, lbl_next_k);
    }
    a.emit(&[0xff, 0x45, 0xc8]); // k++
    let j_ob2 = a.jmp_placeholder(&[0xe9]);
    a.patch_rel(j_ob2, lbl_outer);

    let lbl_outer_done = a.cur_rva();
    a.patch_rel(j_outer_done, lbl_outer_done);
    a.emit(&[0x83, 0x7d, 0xa0, 0x00]);
    let j_ec = a.jmp_placeholder(&[0x0f, 0x84]);
    a.emit(&[0x6a, 0x00, 0x8b, 0x4d, 0xec, 0xff, 0x55, 0xcc]); // shape->SetOutlineValidity(false)

    let lbl_exit = a.cur_rva();
    for p in exit_jmps {
        a.patch_rel(p, lbl_exit);
    }
    a.patch_rel(j_ec, lbl_exit);
    a.emit(&[0x5f, 0x5e, 0x5b, 0x89, 0xec, 0x5d, 0xc3]);

    let mut out = orig.to_vec();
    let actual_rva = append_section(&mut out, &pe, KLDS_SECTION_NAME, &a.code)?;
    debug_assert_eq!(actual_rva, new_rva);

    let rel = (rva_entry as i64 - (site_rva as i64 + 5)) as i32;
    out[site_off] = 0xe8;
    out[site_off + 1..site_off + 5].copy_from_slice(&rel.to_le_bytes());
    clear_relocs_in_range(&mut out, &pe, site_rva, 5);

    let pre_rel = (rva_pre_entry as i64 - (pre_site_rva as i64 + 5)) as i32;
    out[pre_site_off] = 0xe9;
    out[pre_site_off + 1..pre_site_off + 5].copy_from_slice(&pre_rel.to_le_bytes());
    out[pre_site_off + 5..pre_site_off + 9].copy_from_slice(&[0x90, 0x90, 0x90, 0x90]);
    clear_relocs_in_range(&mut out, &pe, pre_site_rva, 9);

    Ok(out)
}

fn find_off_to_rva(pe: &PeInfo, file_off: usize) -> Option<u32> {
    let off = file_off as u32;
    for s in &pe.sections {
        if off >= s.roff && off < s.roff.saturating_add(s.rsize) {
            return Some(s.va + (off - s.roff));
        }
    }
    None
}

/// Patch `mds2sin.dll` (`KLSN01`) so Sintral line 111 writes `"C IF RS17=1 S0YCR0"`
/// instead of `"IF RS17=1 S0YCR0"`.
///
/// Uses dynamic string + `push imm32` scanning and preserves the existing `.reloc` entry
/// on the `push` immediate so ASLR relocates the new `.klsn` string automatically.
pub fn patch_mds2sin_bytes(orig: &[u8]) -> Result<Vec<u8>, String> {
    let pe = parse_pe(orig).ok_or_else(|| {
        crate::i18n::tr_en(
            "M1plus Eklentisi: geçersiz dosya yapısı.",
            "M1plus Add-on: invalid binary format.",
        )
    })?;
    if pe.has_section(KLSN_SECTION_NAME) {
        return Err(crate::i18n::tr_en(
            "M1plus Eklentisi zaten uygulanmış.",
            "M1plus Add-on is already applied.",
        )
        .to_string());
    }
    let text = pe.text_section().ok_or_else(|| {
        crate::i18n::tr_en(
            "M1plus Eklentisi: bu M1plus sürümü desteklenmiyor.",
            "M1plus Add-on: this M1plus version is not supported.",
        )
    })?;
    let t_start = text.roff as usize;
    let t_end = (t_start + text.rsize as usize).min(orig.len());

    // Locate either the original `"IF RS17=1 S0YCR0\0"` or an already-commented `"C IF RS17=1 S0YCR0\0"`
    let mut push_sites = Vec::new();
    for needle in [b"IF RS17=1 S0YCR0\0".as_slice(), b"C IF RS17=1 S0YCR0\0".as_slice()] {
        let mut search_from = 0usize;
        while let Some(rel_pos) = orig[search_from..].windows(needle.len()).position(|w| w == needle) {
            let str_off = search_from + rel_pos;
            search_from = str_off + 1;
            // Skip substring match inside `"C IF RS17=1 S0YCR0\0"` when searching for `"IF RS17=1 S0YCR0\0"`
            if needle[0] == b'I' && str_off >= 2 && &orig[str_off - 2..str_off] == b"C " {
                continue;
            }
            if let Some(str_rva) = find_off_to_rva(&pe, str_off) {
                let str_va = pe.image_base.wrapping_add(str_rva);
                let mut pat = [0u8; 5];
                pat[0] = 0x68; // push imm32
                pat[1..5].copy_from_slice(&str_va.to_le_bytes());
                for pos in t_start..t_end.saturating_sub(5) {
                    if orig[pos..pos + 5] == pat {
                        push_sites.push(pos);
                    }
                }
            }
        }
        if !push_sites.is_empty() {
            break;
        }
    }

    if push_sites.len() != 1 {
        return Err(crate::i18n::tr_en(
            "M1plus Eklentisi: bu M1plus sürümü desteklenmiyor.",
            "M1plus Add-on: this M1plus version is not supported.",
        )
        .to_string());
    }
    let push_off = push_sites[0];

    let new_rva = align_up(pe.size_of_image, pe.sec_align);
    let mut data = Vec::with_capacity(64);
    data.extend_from_slice(KLSN_MARKER);
    let str_rva_in_klsn = new_rva + data.len() as u32;
    data.extend_from_slice(b"C IF RS17=1 S0YCR0\0");

    let mut out = orig.to_vec();
    let actual_rva = append_section(&mut out, &pe, KLSN_SECTION_NAME, &data)?;
    debug_assert_eq!(actual_rva, new_rva);

    let new_va = pe.image_base.wrapping_add(str_rva_in_klsn);
    out[push_off + 1..push_off + 5].copy_from_slice(&new_va.to_le_bytes());
    Ok(out)
}

/// Fast check: does `path` end with a 4 KB `.klnp` section starting with `KLNP_MARKER`?
pub fn file_has_current_klnp_marker(path: &Path) -> bool {
    let Ok(mut f) = std::fs::File::open(path) else {
        return false;
    };
    let Ok(len) = f.metadata().map(|m| m.len()) else {
        return false;
    };
    if len < CAVE_LEN as u64 {
        return false;
    }
    if f.seek(SeekFrom::End(-(CAVE_LEN as i64))).is_err() {
        return false;
    }
    let mut head = [0u8; 8];
    f.read_exact(&mut head).is_ok() && &head == KLNP_MARKER
}

/// Fast check: does `path` have ANY `KLNP*` marker in its last 4 KB?
pub fn file_has_any_klnp_marker(path: &Path) -> bool {
    let Ok(mut f) = std::fs::File::open(path) else {
        return false;
    };
    let Ok(len) = f.metadata().map(|m| m.len()) else {
        return false;
    };
    if len < CAVE_LEN as u64 {
        return false;
    }
    if f.seek(SeekFrom::End(-(CAVE_LEN as i64))).is_err() {
        return false;
    }
    let mut head = [0u8; 8];
    f.read_exact(&mut head).is_ok() && &head[..4] == b"KLNP"
}

/// Fast check: does `path` end with a 4 KB `.klds` section starting with `KLDS_MARKER`?
pub fn file_has_current_klds_marker(path: &Path) -> bool {
    let Ok(mut f) = std::fs::File::open(path) else {
        return false;
    };
    let Ok(len) = f.metadata().map(|m| m.len()) else {
        return false;
    };
    if len < CAVE_LEN as u64 {
        return false;
    }
    if f.seek(SeekFrom::End(-(CAVE_LEN as i64))).is_err() {
        return false;
    }
    let mut head = [0u8; 8];
    f.read_exact(&mut head).is_ok() && &head == KLDS_MARKER
}

/// Fast check: does `path` have ANY `KLDS*` marker in its last 4 KB?
pub fn file_has_any_klds_marker(path: &Path) -> bool {
    let Ok(mut f) = std::fs::File::open(path) else {
        return false;
    };
    let Ok(len) = f.metadata().map(|m| m.len()) else {
        return false;
    };
    if len < CAVE_LEN as u64 {
        return false;
    }
    if f.seek(SeekFrom::End(-(CAVE_LEN as i64))).is_err() {
        return false;
    }
    let mut head = [0u8; 8];
    f.read_exact(&mut head).is_ok() && &head[..4] == b"KLDS"
}

/// Fast check: does `path` end with a 4 KB `.klsn` section starting with `KLSN_MARKER`?
pub fn file_has_current_klsn_marker(path: &Path) -> bool {
    let Ok(mut f) = std::fs::File::open(path) else {
        return false;
    };
    let Ok(len) = f.metadata().map(|m| m.len()) else {
        return false;
    };
    if len < CAVE_LEN as u64 {
        return false;
    }
    if f.seek(SeekFrom::End(-(CAVE_LEN as i64))).is_err() {
        return false;
    }
    let mut head = [0u8; 8];
    f.read_exact(&mut head).is_ok() && &head == KLSN_MARKER
}

/// Fast check: does `path` have ANY `KLSN*` marker in its last 4 KB?
pub fn file_has_any_klsn_marker(path: &Path) -> bool {
    let Ok(mut f) = std::fs::File::open(path) else {
        return false;
    };
    let Ok(len) = f.metadata().map(|m| m.len()) else {
        return false;
    };
    if len < CAVE_LEN as u64 {
        return false;
    }
    if f.seek(SeekFrom::End(-(CAVE_LEN as i64))).is_err() {
        return false;
    }
    let mut head = [0u8; 8];
    f.read_exact(&mut head).is_ok() && &head[..4] == b"KLSN"
}

fn prepare_one_dll(
    bin_dir: &Path,
    dll_name: &str,
    backup_name: &str,
    patcher: fn(&[u8]) -> Result<Vec<u8>, String>,
) -> Result<Option<(std::path::PathBuf, std::path::PathBuf, Vec<u8>)>, (bool, String)> {
    let target = bin_dir.join(dll_name);
    if !target.is_file() {
        return Ok(None); // Graceful skip in synthetic test directories without all M1 DLLs
    }
    let backup = bin_dir.join(backup_name);
    let backup_valid = backup
        .metadata()
        .map(|m| m.is_file() && m.len() > 0)
        .unwrap_or(false);
    let orig_bytes = if backup_valid {
        std::fs::read(&backup).map_err(|e| {
            (
                is_permission_io_err(&e),
                localized_io_err("Orijinal yedek okunamadı.", "Failed to read original backup.", &e),
            )
        })?
    } else {
        if file_has_any_klnp_marker(&target)
            || file_has_any_klds_marker(&target)
            || file_has_any_klsn_marker(&target)
        {
            return Err((
                false,
                crate::i18n::tr_en(
                    "Orijinal yedek bulunamadı; güvenlik nedeniyle işlem durduruldu.",
                    "Original backup not found; aborted for safety.",
                )
                .to_string(),
            ));
        }
        std::fs::read(&target).map_err(|e| {
            (
                is_permission_io_err(&e),
                localized_io_err("M1plus dosyası okunamadı.", "Failed to read M1plus file.", &e),
            )
        })?
    };
    let patched = patcher(&orig_bytes).map_err(|e| (false, e))?;
    Ok(Some((target, backup, patched)))
}

fn commit_prepared_dll(
    bin_dir: &Path,
    dll_name: &str,
    backup_name: &str,
    target: &Path,
    backup: &Path,
    patched: &[u8],
) -> Result<(), (bool, String)> {
    let backup_tmp = bin_dir.join(format!("{backup_name}.tmp"));
    let target_tmp = bin_dir.join(format!("{dll_name}.new.tmp"));
    let _ = std::fs::remove_file(&backup_tmp);
    let _ = std::fs::remove_file(&target_tmp);

    let backup_valid = backup
        .metadata()
        .map(|m| m.is_file() && m.len() > 0)
        .unwrap_or(false);
    if !backup_valid {
        let src_len = std::fs::metadata(target).map(|m| m.len()).unwrap_or(0);
        std::fs::copy(target, &backup_tmp).map_err(|e| {
            (
                is_permission_io_err(&e),
                localized_io_err("Yedek oluşturulamadı.", "Could not create backup.", &e),
            )
        })?;
        if std::fs::metadata(&backup_tmp).map(|m| m.len()).unwrap_or(0) != src_len {
            let _ = std::fs::remove_file(&backup_tmp);
            return Err((
                false,
                crate::i18n::tr_en("Yedek doğrulaması başarısız.", "Backup verification failed.")
                    .to_string(),
            ));
        }
        std::fs::rename(&backup_tmp, backup).map_err(|e| {
            let _ = std::fs::remove_file(&backup_tmp);
            (
                is_permission_io_err(&e),
                localized_io_err("Yedek tamamlanamadı.", "Could not finalize backup.", &e),
            )
        })?;
    }

    std::fs::write(&target_tmp, patched).map_err(|e| {
        (
            is_permission_io_err(&e),
            localized_io_err("Eklenti yazılamadı.", "Failed to write add-on.", &e),
        )
    })?;
    if let Err(e) = std::fs::copy(&target_tmp, target) {
        let _ = std::fs::remove_file(&target_tmp);
        return Err((
            is_permission_io_err(&e),
            localized_io_err("M1plus Eklentisi etkinleştirilemedi.", "Could not enable M1plus Add-on.", &e),
        ));
    }
    let _ = std::fs::remove_file(&target_tmp);
    Ok(())
}

fn restore_one_dll_copy_only(
    bin_dir: &Path,
    dll_name: &str,
    backup_name: &str,
) -> Result<(), (bool, String)> {
    let target = bin_dir.join(dll_name);
    let backup = bin_dir.join(backup_name);
    if !backup.is_file() {
        return Ok(());
    }
    std::fs::copy(&backup, &target).map_err(|e| {
        (
            is_permission_io_err(&e),
            localized_io_err(
                "Orijinal duruma dönülemedi.",
                "Could not restore original state.",
                &e,
            ),
        )
    })?;
    Ok(())
}

/// Remove NP name + doubling trim + Sintral line 111 add-on backup files (call ONLY after ALL DLLs have been restored cleanly).
pub fn cleanup_np_name_addon_backups(bin_dir: &Path) {
    let _ = std::fs::remove_file(bin_dir.join(FORMPLAZIEREN_BACKUP));
    let _ = std::fs::remove_file(bin_dir.join(MDVUTIL_BACKUP));
    let _ = std::fs::remove_file(bin_dir.join(MODULEARR_BACKUP));
    let _ = std::fs::remove_file(bin_dir.join(MDS2SIN_BACKUP));
}

/// Internal variant returning `(is_permission_denied, user_message)` on failure after pre-validating all DLLs in memory.
pub(crate) fn install_np_name_addon_direct_checked(bin_dir: &Path) -> Result<(), (bool, String)> {
    let p_fp = prepare_one_dll(bin_dir, FORMPLAZIEREN_DLL, FORMPLAZIEREN_BACKUP, patch_formplazieren_bytes)?;
    let p_mu = prepare_one_dll(bin_dir, MDVUTIL_DLL, MDVUTIL_BACKUP, patch_mdvutil_bytes)?;
    let p_ma = prepare_one_dll(bin_dir, MODULEARR_DLL, MODULEARR_BACKUP, patch_modulearr_bytes)?;
    let p_ms = prepare_one_dll(bin_dir, MDS2SIN_DLL, MDS2SIN_BACKUP, patch_mds2sin_bytes)?;

    let specs = [
        (FORMPLAZIEREN_DLL, FORMPLAZIEREN_BACKUP, p_fp),
        (MDVUTIL_DLL, MDVUTIL_BACKUP, p_mu),
        (MODULEARR_DLL, MODULEARR_BACKUP, p_ma),
        (MDS2SIN_DLL, MDS2SIN_BACKUP, p_ms),
    ];
    let mut committed: Vec<(&str, &str)> = Vec::new();
    for (dll_name, backup_name, item) in specs {
        if let Some((target, backup, patched)) = item {
            if let Err(err) = commit_prepared_dll(bin_dir, dll_name, backup_name, &target, &backup, &patched) {
                for (c_dll, c_bak) in committed {
                    let _ = restore_one_dll_copy_only(bin_dir, c_dll, c_bak);
                }
                return Err(err);
            }
            committed.push((dll_name, backup_name));
        }
    }
    Ok(())
}

/// Install/upgrade NP custom name + doubling shape-trim + Sintral line 111 support in `bin_dir`.
/// Pre-validates all DLLs in memory before touching disk and rolls back previously updated DLLs on write failure.
pub fn install_np_name_addon_direct(bin_dir: &Path) -> Result<(), String> {
    install_np_name_addon_direct_checked(bin_dir).map_err(|(_, e)| e)
}

/// Restore original NP / doubling trim / Sintral backups if present, preserving `(is_permission_denied, user_message)`.
pub(crate) fn restore_np_name_addon_direct_checked(bin_dir: &Path) -> Result<(), (bool, String)> {
    restore_one_dll_copy_only(bin_dir, FORMPLAZIEREN_DLL, FORMPLAZIEREN_BACKUP)?;
    restore_one_dll_copy_only(bin_dir, MDVUTIL_DLL, MDVUTIL_BACKUP)?;
    restore_one_dll_copy_only(bin_dir, MODULEARR_DLL, MODULEARR_BACKUP)?;
    restore_one_dll_copy_only(bin_dir, MDS2SIN_DLL, MDS2SIN_BACKUP)?;
    Ok(())
}

/// Restore original add-on DLL backups if present.
pub fn restore_np_name_addon_direct(bin_dir: &Path) -> Result<(), String> {
    restore_np_name_addon_direct_checked(bin_dir).map_err(|(_, e)| e)
}

/// True if any of the 4 secondary add-on backups or markers exists in `bin_dir`.
pub fn has_any_np_name_addon_state(bin_dir: &Path) -> bool {
    [
        (FORMPLAZIEREN_DLL, FORMPLAZIEREN_BACKUP, file_has_any_klnp_marker as fn(&Path) -> bool),
        (MDVUTIL_DLL, MDVUTIL_BACKUP, file_has_any_klnp_marker as fn(&Path) -> bool),
        (MODULEARR_DLL, MODULEARR_BACKUP, file_has_any_klds_marker as fn(&Path) -> bool),
        (MDS2SIN_DLL, MDS2SIN_BACKUP, file_has_any_klsn_marker as fn(&Path) -> bool),
    ]
    .iter()
    .any(|(dll, bak, chk)| bin_dir.join(bak).is_file() || chk(&bin_dir.join(dll)))
}

/// Returns true if `formplazieren.dll`, `mdvutil.dll`, `modulearr.dll`, or `mds2sin.dll` exist and need add-on installation/upgrade.
pub fn np_name_addon_needs_upgrade(bin_dir: &Path) -> bool {
    let fp = bin_dir.join(FORMPLAZIEREN_DLL);
    let mu = bin_dir.join(MDVUTIL_DLL);
    let ma = bin_dir.join(MODULEARR_DLL);
    let ms = bin_dir.join(MDS2SIN_DLL);
    if fp.is_file() && !file_has_current_klnp_marker(&fp) {
        return true;
    }
    if mu.is_file() && !file_has_current_klnp_marker(&mu) {
        return true;
    }
    if ma.is_file() && !file_has_current_klds_marker(&ma) {
        return true;
    }
    if ms.is_file() && !file_has_current_klsn_marker(&ms) {
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn real_formplazieren_and_mdvutil_patch_cleanly_in_memory() {
        let bin = Path::new(r"C:\Program Files (x86)\Stoll\M1plus\8.0.010\bin");
        let fp_path = if bin.join(FORMPLAZIEREN_BACKUP).is_file() {
            bin.join(FORMPLAZIEREN_BACKUP)
        } else {
            bin.join(FORMPLAZIEREN_DLL)
        };
        let mu_path = if bin.join(MDVUTIL_BACKUP).is_file() {
            bin.join(MDVUTIL_BACKUP)
        } else {
            bin.join(MDVUTIL_DLL)
        };
        if !fp_path.is_file() || !mu_path.is_file() {
            return;
        }
        let fp_orig = std::fs::read(&fp_path).unwrap();
        let fp_patched = patch_formplazieren_bytes(&fp_orig).unwrap();
        assert_eq!(&fp_patched[fp_patched.len() - CAVE_LEN..fp_patched.len() - CAVE_LEN + 8], KLNP_MARKER);

        let mu_orig = std::fs::read(&mu_path).unwrap();
        let mu_patched = patch_mdvutil_bytes(&mu_orig).unwrap();
        assert_eq!(&mu_patched[mu_patched.len() - CAVE_LEN..mu_patched.len() - CAVE_LEN + 8], KLNP_MARKER);
    }

    #[test]
    fn real_modulearr_orig_patches_cleanly_in_memory() {
        let bin = Path::new(r"C:\Program Files (x86)\Stoll\M1plus\8.0.010\bin");
        let fallback = Path::new(r"C:\Users\gokha\Documents\PlatformIO\kalipeditor\m1_doubling_test_backups\modulearr_orj.dll");
        let ma_path = if bin.join(MODULEARR_BACKUP).is_file() {
            bin.join(MODULEARR_BACKUP)
        } else if fallback.is_file() {
            fallback.to_path_buf()
        } else {
            bin.join(MODULEARR_DLL)
        };
        if !ma_path.is_file() {
            return;
        }
        let ma_orig = std::fs::read(&ma_path).unwrap();
        let ma_patched = patch_modulearr_bytes(&ma_orig).unwrap();
        if let Some(dump_path) = std::env::var_os("DUMP_KLDS_PATH") {
            let _ = std::fs::write(dump_path, &ma_patched[ma_patched.len() - CAVE_LEN..]);
        }
        assert_eq!(
            &ma_patched[ma_patched.len() - CAVE_LEN..ma_patched.len() - CAVE_LEN + 8],
            KLDS_MARKER
        );
        // Double-patch must be rejected cleanly
        assert!(patch_modulearr_bytes(&ma_patched).is_err());
    }

    #[test]
    fn real_mds2sin_orig_patches_cleanly_in_memory() {
        let bin = Path::new(r"C:\Program Files (x86)\Stoll\M1plus\8.0.010\bin");
        let ms_path = if bin.join(MDS2SIN_BACKUP).is_file() {
            bin.join(MDS2SIN_BACKUP)
        } else if bin.join("mds2sin-orj.dll").is_file() {
            bin.join("mds2sin-orj.dll")
        } else {
            bin.join(MDS2SIN_DLL)
        };
        if !ms_path.is_file() {
            return;
        }
        let ms_orig = std::fs::read(&ms_path).unwrap();
        let ms_patched = patch_mds2sin_bytes(&ms_orig).unwrap();
        let tail = &ms_patched[ms_patched.len() - CAVE_LEN..];
        assert_eq!(&tail[..8], KLSN_MARKER);
        assert_eq!(&tail[8..27], b"C IF RS17=1 S0YCR0\0");
        // Double-patch must be rejected cleanly
        assert!(patch_mds2sin_bytes(&ms_patched).is_err());
    }
}
