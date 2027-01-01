use crate::model::{DirListing, FILE_ATTRIBUTE_DIRECTORY};
use crate::ops::{OpProgress, OpSummary};
use crate::scanner::{ScanOutcome, Scanner};
use flate2::write::DeflateEncoder;
use flate2::Compression;
use rarchive::{Archive, Entry, Sink};
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::fs;
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::time::{Instant, UNIX_EPOCH};
use zune_inflate::{DeflateDecoder, DeflateOptions};

const EOCD_SIG: u32 = 0x0605_4B50;
const ZIP64_LOCATOR_SIG: u32 = 0x0706_4B50;
const ZIP64_EOCD_SIG: u32 = 0x0606_4B50;
const CD_ENTRY_SIG: u32 = 0x0201_4B50;
const LOCAL_HEADER_SIG: u32 = 0x0403_4B50;

const INVALID_HANDLE_VALUE: *mut c_void = -1isize as *mut c_void;
const GENERIC_READ: u32 = 0x8000_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;
const FILE_SHARE_READ: u32 = 0x0000_0001;
const OPEN_EXISTING: u32 = 3;
const CREATE_ALWAYS: u32 = 2;
const FILE_ATTRIBUTE_NORMAL: u32 = 0x0000_0080;
const PAGE_READONLY: u32 = 0x0002;
const FILE_MAP_READ: u32 = 0x0004;

#[link(name = "kernel32")]
#[allow(non_snake_case)]
extern "system" {
    fn CreateFileW(
        lpFileName: *const u16,
        dwDesiredAccess: u32,
        dwShareMode: u32,
        lpSecurityAttributes: *const c_void,
        dwCreationDisposition: u32,
        dwFlagsAndAttributes: u32,
        hTemplateFile: *mut c_void,
    ) -> *mut c_void;
    fn GetFileSizeEx(hFile: *mut c_void, lpFileSize: *mut i64) -> i32;
    fn CreateFileMappingW(
        hFile: *mut c_void,
        lpFileMappingAttributes: *const c_void,
        flProtect: u32,
        dwMaximumSizeHigh: u32,
        dwMaximumSizeLow: u32,
        lpName: *const u16,
    ) -> *mut c_void;
    fn MapViewOfFile(
        hFileMappingObject: *mut c_void,
        dwDesiredAccess: u32,
        dwFileOffsetHigh: u32,
        dwFileOffsetLow: u32,
        dwNumberOfBytesToMap: usize,
    ) -> *mut c_void;
    fn UnmapViewOfFile(lpBaseAddress: *const c_void) -> i32;
    fn ReadFile(
        hFile: *mut c_void,
        lpBuffer: *mut c_void,
        nNumberOfBytesToRead: u32,
        lpNumberOfBytesRead: *mut u32,
        lpOverlapped: *mut c_void,
    ) -> i32;
    fn WriteFile(
        hFile: *mut c_void,
        lpBuffer: *const c_void,
        nNumberOfBytesToWrite: u32,
        lpNumberOfBytesWritten: *mut u32,
        lpOverlapped: *mut c_void,
    ) -> i32;
    fn CreateDirectoryW(lpPathName: *const u16, lpSecurityAttributes: *const c_void) -> i32;
    fn CloseHandle(hObject: *mut c_void) -> i32;
    fn GetLastError() -> u32;
}

// --- Session Password Cache (for encrypted ZIP / RAR / 7z) ---

fn password_store() -> &'static Mutex<HashMap<String, String>> {
    static STORE: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn norm_key(path: &Path) -> String {
    path.to_string_lossy().to_ascii_lowercase()
}

pub fn set_archive_password(path: &Path, password: String) {
    let resolved = resolve_first_volume(path).unwrap_or_else(|_| path.to_path_buf());
    let mut g = password_store().lock().unwrap();
    if password.is_empty() {
        g.remove(&norm_key(path));
        g.remove(&norm_key(&resolved));
    } else {
        g.insert(norm_key(path), password.clone());
        g.insert(norm_key(&resolved), password);
    }
}

pub fn get_archive_password(path: &Path) -> Option<String> {
    let g = password_store().lock().unwrap();
    if let Some(p) = g.get(&norm_key(path)) {
        return Some(p.clone());
    }
    if let Ok(resolved) = resolve_first_volume(path) {
        if let Some(p) = g.get(&norm_key(&resolved)) {
            return Some(p.clone());
        }
    }
    None
}

pub fn looks_like_password_error(err: &str) -> bool {
    let lower = err.to_ascii_lowercase();
    lower.contains("password")
        || lower.contains("encrypt")
        || lower.contains("wrong key")
        || lower.contains("bad key")
        || lower.contains("decrypt")
        || lower.contains("authentication")
}

fn format_archive_error(err: &str, had_password: bool) -> String {
    if looks_like_password_error(err) {
        return if had_password {
            format!("Wrong password ({err})")
        } else {
            format!("Password required ({err})")
        };
    }
    let lower = err.to_ascii_lowercase();
    if lower.contains("volume")
        || lower.contains("next part")
        || lower.contains("not found")
        || lower.contains("no such file")
        || lower.contains("os error 2")
    {
        format!("Missing archive volume ({err})")
    } else if lower.contains("crc")
        || lower.contains("corrupt")
        || lower.contains("unexpected eof")
        || lower.contains("invalid header")
        || lower.contains("truncated")
    {
        format!("Corrupt or incomplete archive ({err})")
    } else if lower.contains("unsupported") {
        format!("Unsupported archive method ({err})")
    } else {
        err.to_string()
    }
}

fn split_part_suffix(stem: &str) -> Option<(&str, &str, usize, u32)> {
    let dot = stem.rfind('.')?;
    let base = &stem[..dot];
    let tag = &stem[dot + 1..];
    if base.is_empty() || tag.len() <= 4 || !tag[..4].eq_ignore_ascii_case("part") {
        return None;
    }
    let digits = &tag[4..];
    if !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let num = digits.parse::<u32>().ok()?;
    Some((base, &tag[..4], digits.len(), num))
}

fn is_numeric_split_archive<'a>(stem: &'a str, ext: &str) -> Option<(&'a str, u32)> {
    if ext.len() < 2 || !ext.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let num = ext.parse::<u32>().ok()?;
    let lower_stem = stem.to_ascii_lowercase();
    for inner_ext in [".7z", ".zip", ".rar"] {
        if lower_stem.ends_with(inner_ext) && stem.len() > inner_ext.len() {
            return Some((&stem[..stem.len() - inner_ext.len()], num));
        }
    }
    None
}

pub fn archive_output_stem(path: &Path) -> String {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().into_owned())
        .unwrap_or_default();

    let cleaned = if let Some((base, _)) = is_numeric_split_archive(&stem, &ext) {
        base.to_string()
    } else if let Some((base, _, _, _)) = split_part_suffix(&stem) {
        base.to_string()
    } else {
        stem
    };

    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        "extracted".into()
    } else {
        trimmed.to_string()
    }
}

pub fn resolve_first_volume(path: &Path) -> Result<PathBuf, String> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().into_owned())
        .unwrap_or_default();

    // Case 1: *.part02.rar / *.part003.rar / *.part2.rar
    if let Some((base, part_word, width, num)) = split_part_suffix(&stem) {
        if num > 1 {
            let expected = format!("{base}.{part_word}{:0>width$}.{ext}", 1, width = width);
            let mut candidates = vec![expected.clone()];
            for w in [1usize, 2, 3, 4] {
                if w != width {
                    candidates.push(format!("{base}.{part_word}{:0>w$}.{ext}", 1, w = w));
                }
            }
            for cand in candidates {
                let p = parent.join(&cand);
                if p.is_file() {
                    return Ok(p);
                }
            }
            return Err(format!(
                "Multi-part archive: missing first volume '{expected}'"
            ));
        }
        return Ok(path.to_path_buf());
    }

    // Case 2: *.7z.002 / *.zip.002 / *.rar.002
    if let Some((_, num)) = is_numeric_split_archive(&stem, &ext) {
        if num > 1 {
            let expected = format!("{stem}.{:0>width$}", 1, width = ext.len());
            let p = parent.join(&expected);
            if p.is_file() {
                return Ok(p);
            }
            return Err(format!("Split archive: missing first volume '{expected}'"));
        }
        return Ok(path.to_path_buf());
    }

    // Case 3: Legacy split RAR (*.r00, *.r01) or split ZIP (*.z01, *.z02)
    if ext.len() >= 3 && ext[1..].bytes().all(|b| b.is_ascii_digit()) {
        let b0 = ext.as_bytes()[0].to_ascii_lowercase();
        if b0 == b'r' || b0 == b'z' {
            let target_ext = if b0 == b'r' { "rar" } else { "zip" };
            let expected = format!("{stem}.{target_ext}");
            let p = parent.join(&expected);
            if p.is_file() {
                return Ok(p);
            }
            return Err(format!(
                "Multi-part archive: missing first volume '{expected}'"
            ));
        }
    }

    Ok(path.to_path_buf())
}

// --- Archive Extension & Virtual Path Detection (.zip, .rar, .7z) ---

#[inline]
pub fn is_archive_name_utf16(name: &[u16]) -> bool {
    let n = name.len();
    if n >= 4 && name[n - 4] == b'.' as u16 {
        let a = name[n - 3] | 32;
        let b = name[n - 2] | 32;
        let c = name[n - 1] | 32;
        if (a == b'z' as u16 && b == b'i' as u16 && c == b'p' as u16)
            || (a == b'r' as u16 && b == b'a' as u16 && c == b'r' as u16)
        {
            return true;
        }
    }
    if n >= 3 && name[n - 3] == b'.' as u16 {
        let a = name[n - 2];
        let b = name[n - 1] | 32;
        if a == b'7' as u16 && b == b'z' as u16 {
            return true;
        }
    }
    if n >= 7
        && name[n - 4] == b'.' as u16
        && name[n - 3] == b'0' as u16
        && name[n - 2] == b'0' as u16
        && name[n - 1] == b'1' as u16
    {
        return is_archive_name_utf16(&name[..n - 4]);
    }
    false
}

fn is_zip_path(path: &Path) -> bool {
    path.extension()
        .map(|e| e.eq_ignore_ascii_case("zip"))
        .unwrap_or(false)
}

pub fn split_archive_path(path: &Path) -> Option<(PathBuf, String)> {
    let raw = path.to_string_lossy();
    let lower = raw.to_ascii_lowercase();
    const EXTS: [&str; 3] = [".zip", ".rar", ".7z"];

    for ext in EXTS {
        let mut search_from = 0usize;
        while let Some(pos) = lower[search_from..].find(ext) {
            let end = search_from + pos + ext.len();
            let rest = &raw[end..];
            let at_boundary =
                rest.is_empty() || rest.starts_with('\\') || rest.starts_with('/');
            if at_boundary {
                let candidate = PathBuf::from(&raw[..end]);
                if fs::metadata(&candidate).map(|m| m.is_file()).unwrap_or(false) {
                    let inner = rest
                        .trim_start_matches(['\\', '/'])
                        .trim_end_matches(['\\', '/'])
                        .replace('\\', "/");
                    return Some((candidate, inner));
                }
            }
            search_from = end;
        }
    }
    None
}

// --- Zero-Syscall Read-Only Memory Map (Win32) ---

struct MmapFile {
    file: *mut c_void,
    mapping: *mut c_void,
    ptr: *const u8,
    len: usize,
}

unsafe impl Send for MmapFile {}
unsafe impl Sync for MmapFile {}

impl MmapFile {
    fn open(path: &Path) -> Result<Self, String> {
        let wide = to_extended_wide_null(path);
        unsafe {
            let file = CreateFileW(
                wide.as_ptr(),
                GENERIC_READ,
                FILE_SHARE_READ,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                std::ptr::null_mut(),
            );
            if file == INVALID_HANDLE_VALUE {
                return Err(format!("Cannot open archive (Win32 {})", GetLastError()));
            }
            let mut size: i64 = 0;
            if GetFileSizeEx(file, &mut size) == 0 || size <= 0 {
                CloseHandle(file);
                return Err("Archive is empty or unreadable".into());
            }
            let mapping = CreateFileMappingW(
                file,
                std::ptr::null(),
                PAGE_READONLY,
                0,
                0,
                std::ptr::null(),
            );
            if mapping.is_null() {
                let err = GetLastError();
                CloseHandle(file);
                return Err(format!("CreateFileMappingW failed (Win32 {err})"));
            }
            let view = MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, 0);
            if view.is_null() {
                let err = GetLastError();
                CloseHandle(mapping);
                CloseHandle(file);
                return Err(format!("MapViewOfFile failed (Win32 {err})"));
            }
            Ok(Self {
                file,
                mapping,
                ptr: view as *const u8,
                len: size as usize,
            })
        }
    }

    #[inline(always)]
    fn as_bytes(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.ptr, self.len) }
    }
}

impl Drop for MmapFile {
    fn drop(&mut self) {
        unsafe {
            if !self.ptr.is_null() {
                UnmapViewOfFile(self.ptr as *const c_void);
            }
            if !self.mapping.is_null() {
                CloseHandle(self.mapping);
            }
            if self.file != INVALID_HANDLE_VALUE && !self.file.is_null() {
                CloseHandle(self.file);
            }
        }
    }
}

// --- Direct Win32 Fast Path & File Helpers ---

fn to_extended_prefix(path: &Path) -> Vec<u16> {
    let raw = path.to_string_lossy().replace('/', "\\");
    let trimmed = raw.trim_end_matches('\\');
    let bytes = trimmed.as_bytes();
    let mut out = Vec::with_capacity(trimmed.len() + 8);
    if !trimmed.starts_with("\\\\?\\")
        && bytes.len() >= 2
        && bytes[1] == b':'
        && bytes[0].is_ascii_alphabetic()
    {
        out.extend("\\\\?\\".encode_utf16());
    }
    out.extend(trimmed.encode_utf16());
    out
}

fn to_extended_wide_null(path: &Path) -> Vec<u16> {
    let mut w = to_extended_prefix(path);
    w.push(0);
    w
}

fn write_all_handle(h: *mut c_void, data: &[u8]) -> Result<(), u32> {
    let mut off = 0usize;
    while off < data.len() {
        let chunk = (data.len() - off).min(64 * 1024 * 1024) as u32;
        let mut written = 0u32;
        let ok = unsafe {
            WriteFile(
                h,
                data.as_ptr().add(off) as *const c_void,
                chunk,
                &mut written,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 || written == 0 {
            return Err(unsafe { GetLastError() });
        }
        off += written as usize;
    }
    Ok(())
}

fn write_file_win32_wide(wide_null: &[u16], data: &[u8]) -> Result<(), String> {
    unsafe {
        let h = CreateFileW(
            wide_null.as_ptr(),
            GENERIC_WRITE,
            0,
            std::ptr::null(),
            CREATE_ALWAYS,
            FILE_ATTRIBUTE_NORMAL,
            std::ptr::null_mut(),
        );
        if h == INVALID_HANDLE_VALUE {
            return Err(format!("CreateFileW failed (Win32 {})", GetLastError()));
        }
        let res = write_all_handle(h, data);
        CloseHandle(h);
        res.map_err(|e| format!("WriteFile failed (Win32 {e})"))
    }
}

fn create_dir_win32(path: &Path) {
    let w = to_extended_wide_null(path);
    unsafe {
        if CreateDirectoryW(w.as_ptr(), std::ptr::null()) == 0 {
            let _ = fs::create_dir_all(path);
        }
    }
}

fn sanitize_rel_parts(name: &str) -> Option<Vec<&str>> {
    let mut parts = Vec::new();
    for part in name.split(['/', '\\']) {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." || part.contains(':') {
            return None; // Zip-Slip protection
        }
        parts.push(part);
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts)
    }
}

// --- Zero-Syscall Memory-Mapped ZIP / ZIP64 Central Directory Parser ---

struct ZipEntryMeta {
    name: String,
    method: u16,
    comp_size: u64,
    uncomp_size: u64,
    filetime: i64,
    local_offset: u64,
    is_dir: bool,
    encrypted: bool,
}

#[inline(always)]
fn rd_u16(b: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([b[off], b[off + 1]])
}

#[inline(always)]
fn rd_u32(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

#[inline(always)]
fn rd_u64(b: &[u8], off: usize) -> u64 {
    u64::from_le_bytes([
        b[off],
        b[off + 1],
        b[off + 2],
        b[off + 3],
        b[off + 4],
        b[off + 5],
        b[off + 6],
        b[off + 7],
    ])
}

fn dos_to_filetime(dos_date: u16, dos_time: u16) -> i64 {
    let year = ((dos_date >> 9) & 0x7F) as i64 + 1980;
    let month = ((dos_date >> 5) & 0x0F).clamp(1, 12) as i64;
    let day = (dos_date & 0x1F).clamp(1, 31) as i64;
    let hour = ((dos_time >> 11) & 0x1F).min(23) as i64;
    let min = ((dos_time >> 5) & 0x3F).min(59) as i64;
    let sec = ((dos_time & 0x1F) * 2).min(59) as i64;

    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let m = month as u64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + (day as u64) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let unix_days = era * 146_097 + doe as i64 - 719_468;
    let unix_secs = unix_days * 86_400 + hour * 3600 + min * 60 + sec;
    (unix_secs + 11_644_473_600) * 10_000_000
}

fn parse_zip_cd_mmap(data: &[u8]) -> Result<(Vec<ZipEntryMeta>, bool), String> {
    let file_len = data.len();
    if file_len < 22 {
        return Err("Not a valid ZIP archive (too small)".into());
    }

    let tail_start = file_len.saturating_sub(65_557);
    let tail = &data[tail_start..];

    let mut eocd_rel = None;
    for i in (0..=tail.len() - 22).rev() {
        if rd_u32(tail, i) == EOCD_SIG {
            let comment_len = rd_u16(tail, i + 20) as usize;
            if i + 22 + comment_len == tail.len() {
                eocd_rel = Some(i);
                break;
            }
        }
    }
    let eocd_rel = eocd_rel.ok_or_else(|| "ZIP End of Central Directory not found".to_string())?;
    let mut cd_size = rd_u32(tail, eocd_rel + 12) as u64;
    let mut cd_offset = rd_u32(tail, eocd_rel + 16) as u64;

    if (cd_size == u32::MAX as u64 || cd_offset == u32::MAX as u64) && eocd_rel >= 20 {
        let loc = eocd_rel - 20;
        if rd_u32(tail, loc) == ZIP64_LOCATOR_SIG {
            let z64_off = rd_u64(tail, loc + 8) as usize;
            if z64_off + 56 <= file_len && rd_u32(data, z64_off) == ZIP64_EOCD_SIG {
                cd_size = rd_u64(data, z64_off + 40);
                cd_offset = rd_u64(data, z64_off + 48);
            }
        }
    }

    let cd_start = cd_offset as usize;
    let cd_end = cd_start.saturating_add(cd_size as usize);
    if cd_end > file_len || cd_size > 256 * 1024 * 1024 {
        return Err("Invalid ZIP Central Directory bounds".into());
    }

    let cd = &data[cd_start..cd_end];
    let mut entries = Vec::with_capacity((cd.len() / 64).min(200_000));
    let mut all_turbo = true;
    let mut pos = 0usize;

    while pos + 46 <= cd.len() {
        if rd_u32(cd, pos) != CD_ENTRY_SIG {
            break;
        }
        let gp_flag = rd_u16(cd, pos + 8);
        let method = rd_u16(cd, pos + 10);
        let mod_time = rd_u16(cd, pos + 12);
        let mod_date = rd_u16(cd, pos + 14);
        let mut comp_size = rd_u32(cd, pos + 20) as u64;
        let mut uncomp_size = rd_u32(cd, pos + 24) as u64;
        let name_len = rd_u16(cd, pos + 28) as usize;
        let extra_len = rd_u16(cd, pos + 30) as usize;
        let comment_len = rd_u16(cd, pos + 32) as usize;
        let mut local_offset = rd_u32(cd, pos + 42) as u64;

        let next = pos + 46 + name_len + extra_len + comment_len;
        if next > cd.len() {
            break;
        }

        let name_bytes = &cd[pos + 46..pos + 46 + name_len];
        let name = String::from_utf8_lossy(name_bytes).replace('\\', "/");

        if uncomp_size == u32::MAX as u64
            || comp_size == u32::MAX as u64
            || local_offset == u32::MAX as u64
        {
            let extra = &cd[pos + 46 + name_len..pos + 46 + name_len + extra_len];
            let mut ep = 0usize;
            while ep + 4 <= extra.len() {
                let tag = rd_u16(extra, ep);
                let sz = rd_u16(extra, ep + 2) as usize;
                ep += 4;
                if ep + sz > extra.len() {
                    break;
                }
                if tag == 0x0001 {
                    let mut p = ep;
                    if uncomp_size == u32::MAX as u64 && p + 8 <= ep + sz {
                        uncomp_size = rd_u64(extra, p);
                        p += 8;
                    }
                    if comp_size == u32::MAX as u64 && p + 8 <= ep + sz {
                        comp_size = rd_u64(extra, p);
                        p += 8;
                    }
                    if local_offset == u32::MAX as u64 && p + 8 <= ep + sz {
                        local_offset = rd_u64(extra, p);
                    }
                    break;
                }
                ep += sz;
            }
        }

        let is_dir = name.ends_with('/');
        let encrypted = (gp_flag & 1) != 0;
        if !is_dir && (encrypted || (method != 0 && method != 8)) {
            all_turbo = false;
        }

        entries.push(ZipEntryMeta {
            name,
            method,
            comp_size,
            uncomp_size,
            filetime: dos_to_filetime(mod_date, mod_time),
            local_offset,
            is_dir,
            encrypted,
        });
        pos = next;
    }

    Ok((entries, all_turbo))
}

#[inline]
fn mmap_zip_comp_slice<'a>(data: &'a [u8], e: &ZipEntryMeta) -> Result<&'a [u8], String> {
    let lh_off = e.local_offset as usize;
    if lh_off + 30 > data.len() || rd_u32(data, lh_off) != LOCAL_HEADER_SIG {
        return Err("Corrupt ZIP local file header".into());
    }
    let name_len = rd_u16(data, lh_off + 26) as usize;
    let extra_len = rd_u16(data, lh_off + 28) as usize;
    let start = lh_off + 30 + name_len + extra_len;
    let end = start.saturating_add(e.comp_size as usize);
    if end > data.len() {
        return Err("Truncated ZIP entry payload".into());
    }
    Ok(&data[start..end])
}

#[inline]
fn inflate_zune(comp: &[u8], expected_uncomp: u64) -> Result<Vec<u8>, String> {
    if expected_uncomp == 0 && comp.is_empty() {
        return Ok(Vec::new());
    }
    let limit = (expected_uncomp as usize)
        .saturating_add(64 * 1024)
        .max(1024 * 1024);
    let opts = DeflateOptions::default()
        .set_limit(limit)
        .set_confirm_checksum(false);
    let mut dec = DeflateDecoder::new_with_options(comp, opts);
    dec.decode_deflate()
        .map_err(|e| format!("zune-inflate failed: {e:?}"))
}

// --- Public Virtual Directory Browser (ZIP mmap fast path + rarchive for RAR / 7z) ---

fn populate_listing_from_items<I>(inner_dir: &str, items: I, out: &mut DirListing) -> u64
where
    I: Iterator<Item = (String, u64, i64, bool)>,
{
    out.clear();
    let prefix = if inner_dir.is_empty() {
        String::new()
    } else {
        format!("{}/", inner_dir.trim_matches('/'))
    };

    let mut seen_dirs: HashSet<String> = HashSet::new();
    let mut name_buf: Vec<u16> = Vec::with_capacity(128);
    let mut total = 0u64;

    for (raw_name, size, filetime, is_dir) in items {
        total += 1;
        let norm = raw_name.replace('\\', "/");
        let trimmed = norm.trim_start_matches('/');
        if !prefix.is_empty() && !trimmed.starts_with(&prefix) {
            continue;
        }
        let rel = &trimmed[prefix.len()..];
        if rel.is_empty() {
            continue;
        }

        if let Some(slash) = rel.find('/') {
            let dir_name = &rel[..slash];
            if !dir_name.is_empty() && seen_dirs.insert(dir_name.to_ascii_lowercase()) {
                name_buf.clear();
                name_buf.extend(dir_name.encode_utf16());
                out.push(&name_buf, 0, filetime, FILE_ATTRIBUTE_DIRECTORY);
            }
        } else if is_dir {
            let dir_name = rel.trim_end_matches('/');
            if !dir_name.is_empty() && seen_dirs.insert(dir_name.to_ascii_lowercase()) {
                name_buf.clear();
                name_buf.extend(dir_name.encode_utf16());
                out.push(&name_buf, 0, filetime, FILE_ATTRIBUTE_DIRECTORY);
            }
        } else {
            name_buf.clear();
            name_buf.extend(rel.encode_utf16());
            out.push(&name_buf, size, filetime, 0);
        }
    }
    total
}

pub fn scan_archive_dir(
    archive_path: &Path,
    inner_dir: &str,
    out: &mut DirListing,
) -> Result<u64, String> {
    let resolved = resolve_first_volume(archive_path)?;
    // Fast path for standard .zip: zero-syscall mmap Central Directory (preserves exact timestamps)
    if is_zip_path(&resolved) {
        if let Ok(mmap) = MmapFile::open(&resolved) {
            if let Ok((entries, _)) = parse_zip_cd_mmap(mmap.as_bytes()) {
                let count = populate_listing_from_items(
                    inner_dir,
                    entries
                        .into_iter()
                        .map(|e| (e.name, e.uncomp_size, e.filetime, e.is_dir)),
                    out,
                );
                return Ok(count);
            }
        }
    }

    // Universal path via rarchive (RAR 1.5-5, 7z, split/spanned & encrypted archives)
    let pwd = get_archive_password(&resolved);
    let had_pwd = pwd.is_some();
    let archive = Archive::open_with_password(&resolved, pwd.as_deref()).map_err(|e| {
        let raw = format!("{e}");
        if had_pwd && looks_like_password_error(&raw) {
            set_archive_password(&resolved, String::new());
        }
        format_archive_error(&raw, had_pwd)
    })?;
    let count = populate_listing_from_items(
        inner_dir,
        archive
            .entries()
            .iter()
            .map(|e| (e.name.clone(), e.size, 0i64, e.is_dir)),
        out,
    );
    Ok(count)
}

// --- Single-File Preview Extractor (for Double-Click inside any archive) ---

struct SingleEntrySink {
    target_norm: String,
    capturing: bool,
    found: bool,
    buf: Vec<u8>,
}

impl Sink for SingleEntrySink {
    fn begin(&mut self, e: &Entry) -> io::Result<bool> {
        let norm = e.name.replace('\\', "/");
        if !e.is_dir && norm.trim_matches('/').eq_ignore_ascii_case(&self.target_norm) {
            self.capturing = true;
            self.found = true;
            self.buf.clear();
            self.buf.reserve((e.size as usize).min(64 * 1024 * 1024));
            Ok(true)
        } else {
            self.capturing = false;
            Ok(false)
        }
    }

    fn data(&mut self, bytes: &[u8]) -> io::Result<()> {
        if self.capturing {
            self.buf.extend_from_slice(bytes);
        }
        Ok(())
    }

    fn end(&mut self, _: &Entry) -> io::Result<()> {
        self.capturing = false;
        Ok(())
    }
}

pub fn extract_single_to_temp(archive_path: &Path, inner_path: &str) -> Result<PathBuf, String> {
    let target = inner_path.replace('\\', "/");
    let target = target.trim_matches('/');

    let mut extracted_bytes: Option<Vec<u8>> = None;

    // Fast path for unencrypted Store/Deflate ZIP
    if is_zip_path(archive_path) {
        if let Ok(mmap) = MmapFile::open(archive_path) {
            if let Ok((entries, _)) = parse_zip_cd_mmap(mmap.as_bytes()) {
                if let Some(entry) = entries
                    .iter()
                    .find(|e| e.name.trim_matches('/').eq_ignore_ascii_case(target))
                {
                    if !entry.encrypted && (entry.method == 0 || entry.method == 8) {
                        let comp = mmap_zip_comp_slice(mmap.as_bytes(), entry)?;
                        let data = if entry.method == 0 {
                            comp.to_vec()
                        } else {
                            inflate_zune(comp, entry.uncomp_size)?
                        };
                        extracted_bytes = Some(data);
                    }
                }
            }
        }
    }

    let data = match extracted_bytes {
        Some(b) => b,
        None => {
            let pwd = get_archive_password(archive_path);
            let archive = Archive::open_with_password(archive_path, pwd.as_deref())
                .map_err(|e| format!("{e}"))?;
            archive.verify_password().map_err(|e| format!("{e}"))?;
            let mut sink = SingleEntrySink {
                target_norm: target.to_string(),
                capturing: false,
                found: false,
                buf: Vec::new(),
            };
            archive.extract(&mut sink).map_err(|e| format!("{e}"))?;
            if !sink.found {
                return Err(format!("Entry not found in archive: {target}"));
            }
            sink.buf
        }
    };

    let temp_dir = std::env::temp_dir().join("fastfm_archive_preview");
    fs::create_dir_all(&temp_dir).map_err(|e| format!("Create temp dir failed: {e}"))?;
    let file_name = Path::new(target)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "extracted.bin".into());
    let out_path = temp_dir.join(file_name);
    fs::write(&out_path, &data).map_err(|e| format!("Write preview file failed: {e}"))?;
    Ok(out_path)
}

// --- Hybrid Parallel Archive Extractor ---

pub fn extract_archive_parallel(
    archive_path: &Path,
    dest_dir: &Path,
    progress: &Arc<OpProgress>,
) -> OpSummary {
    let resolved = match resolve_first_volume(archive_path) {
        Ok(p) => {
            if p != archive_path {
                println!(
                    "[arch ] Auto-routed volume {} -> {}",
                    archive_path.display(),
                    p.display()
                );
            }
            p
        }
        Err(msg) => {
            return OpSummary {
                label: "Extract",
                files: 0,
                bytes: 0,
                elapsed_ms: 0.0,
                threads: 1,
                cancelled: false,
                errors: 1,
                first_error: Some(msg),
                was_move: false,
        moved_pairs: Vec::new(),
        recycled_paths: Vec::new(),
                select_after: None,
            };
        }
    };

    // 1. Try Turbo Zero-Syscall Memory-Mapped ZIP + zune-inflate fast path
    if is_zip_path(&resolved) {
        if let Ok(mmap) = MmapFile::open(&resolved) {
            if let Ok((entries, true)) = parse_zip_cd_mmap(mmap.as_bytes()) {
                return extract_zip_turbo(&resolved, &mmap, entries, dest_dir, progress);
            }
        }
    }

    // 2. Universal pure-Rust rarchive engine (RAR 1.5-5, 7z, encrypted / Zstd / LZMA ZIPs)
    extract_with_rarchive(&resolved, dest_dir, progress)
}

mod nt_extract {
    use super::{to_extended_wide_null, CreateFileW, INVALID_HANDLE_VALUE};
    use std::ffi::c_void;
    use std::path::Path;

    const FILE_LIST_DIRECTORY: u32 = 0x0001;
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const FILE_SHARE_ALL: u32 = 0x0000_0001 | 0x0000_0002 | 0x0000_0004;
    const OPEN_EXISTING: u32 = 3;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;

    const NT_OBJ_CASE_INSENSITIVE: u32 = 0x0000_0040;
    const NT_FILE_WRITE_DATA: u32 = 0x0000_0002;
    const NT_SYNCHRONIZE: u32 = 0x0010_0000;
    const NT_FILE_OVERWRITE_IF: u32 = 5;
    // FILE_SYNCHRONOUS_IO_NONALERT | FILE_NON_DIRECTORY_FILE | FILE_SEQUENTIAL_ONLY
    const NT_OPEN_DST_OPTS: u32 = 0x0000_0064;
    const FILE_ATTRIBUTE_NORMAL: u32 = 0x0000_0080;

    #[repr(C)]
    struct NtUnicodeString {
        length: u16,
        maximum_length: u16,
        buffer: *const u16,
    }

    #[repr(C)]
    struct NtObjectAttributes {
        length: u32,
        root_directory: *mut c_void,
        object_name: *const NtUnicodeString,
        attributes: u32,
        security_descriptor: *const c_void,
        security_quality_of_service: *const c_void,
    }

    #[repr(C)]
    struct NtIoStatusBlock {
        status: isize,
        information: usize,
    }

    #[link(name = "ntdll")]
    #[allow(non_snake_case, clashing_extern_declarations)]
    extern "system" {
        fn NtCreateFile(
            FileHandle: *mut *mut c_void,
            DesiredAccess: u32,
            ObjectAttributes: *const NtObjectAttributes,
            IoStatusBlock: *mut NtIoStatusBlock,
            AllocationSize: *const i64,
            FileAttributes: u32,
            ShareAccess: u32,
            CreateDisposition: u32,
            CreateOptions: u32,
            EaBuffer: *const c_void,
            EaLength: u32,
        ) -> i32;
        fn NtWriteFile(
            FileHandle: *mut c_void,
            Event: *mut c_void,
            ApcRoutine: *const c_void,
            ApcContext: *const c_void,
            IoStatusBlock: *mut NtIoStatusBlock,
            Buffer: *const c_void,
            Length: u32,
            ByteOffset: *const i64,
            Key: *const u32,
        ) -> i32;
        fn NtClose(Handle: *mut c_void) -> i32;
    }

    pub struct DirHandle {
        raw: *mut c_void,
    }

    unsafe impl Send for DirHandle {}
    unsafe impl Sync for DirHandle {}

    impl DirHandle {
        pub fn open(dir: &Path) -> Self {
            let w = to_extended_wide_null(dir);
            let h = unsafe {
                CreateFileW(
                    w.as_ptr(),
                    FILE_LIST_DIRECTORY | SYNCHRONIZE,
                    FILE_SHARE_ALL,
                    std::ptr::null(),
                    OPEN_EXISTING,
                    FILE_FLAG_BACKUP_SEMANTICS,
                    std::ptr::null_mut(),
                )
            };
            let raw = if h == INVALID_HANDLE_VALUE {
                std::ptr::null_mut()
            } else {
                h
            };
            Self { raw }
        }

        #[inline(always)]
        pub fn ptr(&self) -> *mut c_void {
            self.raw
        }
    }

    impl Drop for DirHandle {
        fn drop(&mut self) {
            if !self.raw.is_null() {
                unsafe {
                    NtClose(self.raw);
                }
            }
        }
    }

    #[inline]
    pub fn write_file_relative_nt(
        dir_handle: *mut c_void,
        leaf_utf16: &[u16],
        data: &[u8],
    ) -> Result<(), String> {
        if leaf_utf16.is_empty() || leaf_utf16.len() > 16_384 {
            return Err("Invalid filename length".into());
        }
        let byte_len = (leaf_utf16.len() * 2) as u16;
        let uname = NtUnicodeString {
            length: byte_len,
            maximum_length: byte_len,
            buffer: leaf_utf16.as_ptr(),
        };
        let oa = NtObjectAttributes {
            length: std::mem::size_of::<NtObjectAttributes>() as u32,
            root_directory: dir_handle,
            object_name: &uname,
            attributes: NT_OBJ_CASE_INSENSITIVE,
            security_descriptor: std::ptr::null(),
            security_quality_of_service: std::ptr::null(),
        };

        unsafe {
            let mut iosb = NtIoStatusBlock {
                status: 0,
                information: 0,
            };
            let alloc = (data.len() as u64).min(i64::MAX as u64) as i64;
            let alloc_ptr = if alloc > 0 {
                &alloc as *const i64
            } else {
                std::ptr::null()
            };

            let mut h: *mut c_void = std::ptr::null_mut();
            let st = NtCreateFile(
                &mut h,
                NT_FILE_WRITE_DATA | NT_SYNCHRONIZE,
                &oa,
                &mut iosb,
                alloc_ptr,
                FILE_ATTRIBUTE_NORMAL,
                0,
                NT_FILE_OVERWRITE_IF,
                NT_OPEN_DST_OPTS,
                std::ptr::null(),
                0,
            );
            if st < 0 || h.is_null() {
                let n = String::from_utf16_lossy(leaf_utf16);
                return Err(format!("NtCreateFile {n} failed (NTSTATUS 0x{:08X})", st as u32));
            }

            let mut res = Ok(());
            let mut off = 0usize;
            while off < data.len() {
                let chunk = (data.len() - off).min(16 * 1024 * 1024) as u32;
                let st_w = NtWriteFile(
                    h,
                    std::ptr::null_mut(),
                    std::ptr::null(),
                    std::ptr::null(),
                    &mut iosb,
                    data.as_ptr().add(off) as *const c_void,
                    chunk,
                    std::ptr::null(),
                    std::ptr::null(),
                );
                if st_w < 0 || iosb.information == 0 {
                    res = Err(format!("NtWriteFile failed (NTSTATUS 0x{:08X})", st_w as u32));
                    break;
                }
                off += iosb.information;
            }
            NtClose(h);
            res
        }
    }
}

fn extract_worker_thread_count(file_count: usize, dir_count: usize, avg_bytes: u64) -> usize {
    if file_count <= 1 {
        return 1;
    }
    let hw = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(8);
    let cap = if avg_bytes < 64 * 1024 {
        if dir_count <= 2 { 4 } else { 6 }
    } else if avg_bytes < 1024 * 1024 {
        8
    } else {
        16
    };
    hw.min(cap).min(file_count).max(1)
}

fn extract_zip_turbo(
    zip_path: &Path,
    mmap: &MmapFile,
    entries: Vec<ZipEntryMeta>,
    dest_dir: &Path,
    progress: &Arc<OpProgress>,
) -> OpSummary {
    const MAX_CACHED_DIR_HANDLES: usize = 512;

    let t0 = Instant::now();
    let stem = archive_output_stem(zip_path);
    let root_out = dest_dir.join(&stem);
    create_dir_win32(&root_out);

    struct TurboTask {
        method: u16,
        name_len: u16,
        dir_idx: u32,
        name_off: u32,
        comp_start: usize,
        comp_len: usize,
        uncomp_size: u64,
    }

    let raw = mmap.as_bytes();
    let mut dir_paths: Vec<PathBuf> = vec![root_out.clone()];
    let mut dir_map: std::collections::HashMap<String, u32> = std::collections::HashMap::with_capacity(64);
    dir_map.insert(String::new(), 0);

    let mut name_arena: Vec<u16> = Vec::with_capacity(entries.len().saturating_mul(24));
    let mut tasks: Vec<TurboTask> = Vec::with_capacity(entries.len());
    let mut total_uncomp: u64 = 0;

    // 1-slot cache avoids HashMap lookups & PathBuf clones when adjacent entries share a directory
    let mut last_raw_parent = String::new();
    let mut last_dir_idx: u32 = 0;
    let mut has_last_parent = false;

    let ensure_dir_chain = |parts: &[&str],
                                dir_paths: &mut Vec<PathBuf>,
                                dir_map: &mut std::collections::HashMap<String, u32>|
     -> u32 {
        let mut cur_key = String::new();
        let mut cur_idx = 0u32;
        for part in parts {
            if !cur_key.is_empty() {
                cur_key.push('\\');
            }
            cur_key.push_str(part);
            if let Some(&existing) = dir_map.get(&cur_key) {
                cur_idx = existing;
            } else {
                let mut next_path = dir_paths[cur_idx as usize].clone();
                next_path.push(part);
                let new_idx = dir_paths.len() as u32;
                dir_paths.push(next_path);
                dir_map.insert(cur_key.clone(), new_idx);
                cur_idx = new_idx;
            }
        }
        cur_idx
    };

    for e in &entries {
        if e.is_dir {
            if let Some(parts) = sanitize_rel_parts(&e.name) {
                let _ = ensure_dir_chain(&parts, &mut dir_paths, &mut dir_map);
            }
            continue;
        }

        // Fast path: reuse validated parent dir when raw parent prefix matches previous entry
        let (dir_idx, leaf): (u32, &str) = if has_last_parent {
            let trimmed = e.name.trim_start_matches(['/', '\\']);
            match trimmed.rfind(['/', '\\']) {
                Some(sep) if &trimmed[..sep] == last_raw_parent.as_str() => {
                    let cand = &trimmed[sep + 1..];
                    if !cand.is_empty() && cand != "." && cand != ".." && !cand.contains(':') {
                        (last_dir_idx, cand)
                    } else {
                        let Some(parts) = sanitize_rel_parts(&e.name) else {
                            continue;
                        };
                        let d_idx = ensure_dir_chain(&parts[..parts.len() - 1], &mut dir_paths, &mut dir_map);
                        (d_idx, *parts.last().unwrap())
                    }
                }
                None if last_raw_parent.is_empty() => {
                    if !trimmed.is_empty() && trimmed != "." && trimmed != ".." && !trimmed.contains(':') {
                        (0, trimmed)
                    } else {
                        continue;
                    }
                }
                _ => {
                    let Some(parts) = sanitize_rel_parts(&e.name) else {
                        continue;
                    };
                    let d_idx = ensure_dir_chain(&parts[..parts.len() - 1], &mut dir_paths, &mut dir_map);
                    last_raw_parent.clear();
                    if let Some(sep) = trimmed.rfind(['/', '\\']) {
                        last_raw_parent.push_str(&trimmed[..sep]);
                    }
                    last_dir_idx = d_idx;
                    (d_idx, *parts.last().unwrap())
                }
            }
        } else {
            let Some(parts) = sanitize_rel_parts(&e.name) else {
                continue;
            };
            let d_idx = ensure_dir_chain(&parts[..parts.len() - 1], &mut dir_paths, &mut dir_map);
            let trimmed = e.name.trim_start_matches(['/', '\\']);
            last_raw_parent.clear();
            if let Some(sep) = trimmed.rfind(['/', '\\']) {
                last_raw_parent.push_str(&trimmed[..sep]);
            }
            last_dir_idx = d_idx;
            has_last_parent = true;
            (d_idx, *parts.last().unwrap())
        };

        let lh_off = e.local_offset as usize;
        if lh_off + 30 > raw.len() || rd_u32(raw, lh_off) != LOCAL_HEADER_SIG {
            continue;
        }
        let name_len_hdr = rd_u16(raw, lh_off + 26) as usize;
        let extra_len = rd_u16(raw, lh_off + 28) as usize;
        let comp_start = lh_off + 30 + name_len_hdr + extra_len;
        let comp_len = e.comp_size as usize;
        if comp_start.saturating_add(comp_len) > raw.len() {
            continue;
        }

        let name_off = name_arena.len() as u32;
        name_arena.extend(leaf.encode_utf16());
        let name_len = (name_arena.len() - name_off as usize).min(u16::MAX as usize) as u16;

        total_uncomp = total_uncomp.saturating_add(e.uncomp_size);
        tasks.push(TurboTask {
            method: e.method,
            name_len,
            dir_idx,
            name_off,
            comp_start,
            comp_len,
            uncomp_size: e.uncomp_size,
        });
    }

    // Ancestors are always inserted before children, so 1..len is already shallowest-first
    for d in &dir_paths[1..] {
        create_dir_win32(d);
    }

    let dir_handles: Vec<nt_extract::DirHandle> = dir_paths
        .iter()
        .take(MAX_CACHED_DIR_HANDLES)
        .map(|d| nt_extract::DirHandle::open(d))
        .collect();

    // Only build extended UTF-16 prefixes for fallback directories (if any handle failed or >512 dirs)
    let needs_fallback = dir_paths.len() > MAX_CACHED_DIR_HANDLES
        || dir_handles.iter().any(|h| h.ptr().is_null());
    let dir_prefixes: Vec<Vec<u16>> = if needs_fallback {
        dir_paths
            .iter()
            .map(|d| {
                let mut p = to_extended_prefix(d);
                p.push(b'\\' as u16);
                p
            })
            .collect()
    } else {
        Vec::new()
    };

    progress
        .files_total
        .store(tasks.len() as u64, Ordering::Release);

    let avg_uncomp = total_uncomp / (tasks.len() as u64).max(1);
    let threads = extract_worker_thread_count(tasks.len(), dir_paths.len(), avg_uncomp);
    let batch_size: usize = if tasks.len() >= 512 { 32 } else { 1 };

    let err_count = AtomicUsize::new(0);
    let first_err = Mutex::new(None::<String>);

    if !tasks.is_empty() {
        let next_idx = AtomicUsize::new(0);
        let next_ref = &next_idx;
        let tasks_ref = tasks.as_slice();
        let arena_ref = name_arena.as_slice();
        let handles_ref = dir_handles.as_slice();
        let prefixes_ref = dir_prefixes.as_slice();
        let prog_ref = progress.as_ref();
        let err_ref = &err_count;
        let first_err_ref = &first_err;

        std::thread::scope(|s| {
            for _ in 0..threads {
                s.spawn(move || {
                    let mut fallback_path: Vec<u16> = Vec::new();
                    loop {
                        if prog_ref.cancel.load(Ordering::Relaxed) {
                            break;
                        }
                        let start = next_ref.fetch_add(batch_size, Ordering::Relaxed);
                        if start >= tasks_ref.len() {
                            break;
                        }
                        let end = (start + batch_size).min(tasks_ref.len());
                        let mut local_files = 0u64;
                        let mut local_bytes = 0u64;

                        for t in &tasks_ref[start..end] {
                            if prog_ref.cancel.load(Ordering::Relaxed) {
                                break;
                            }
                            let off = t.name_off as usize;
                            let leaf = &arena_ref[off..off + t.name_len as usize];
                            let d_idx = t.dir_idx as usize;
                            let dir_h = handles_ref
                                .get(d_idx)
                                .map_or(std::ptr::null_mut(), |h| h.ptr());

                            let comp = &raw[t.comp_start..t.comp_start + t.comp_len];
                            let write_res = if t.method == 0 {
                                if !dir_h.is_null() {
                                    nt_extract::write_file_relative_nt(dir_h, leaf, comp)
                                        .map(|()| comp.len() as u64)
                                } else {
                                    fallback_path.clear();
                                    fallback_path.extend_from_slice(&prefixes_ref[d_idx]);
                                    fallback_path.extend_from_slice(leaf);
                                    fallback_path.push(0);
                                    write_file_win32_wide(&fallback_path, comp)
                                        .map(|()| comp.len() as u64)
                                }
                            } else {
                                inflate_zune(comp, t.uncomp_size).and_then(|decoded| {
                                    let len = decoded.len() as u64;
                                    if !dir_h.is_null() {
                                        nt_extract::write_file_relative_nt(dir_h, leaf, &decoded)
                                            .map(|()| len)
                                    } else {
                                        fallback_path.clear();
                                        fallback_path.extend_from_slice(&prefixes_ref[d_idx]);
                                        fallback_path.extend_from_slice(leaf);
                                        fallback_path.push(0);
                                        write_file_win32_wide(&fallback_path, &decoded)
                                            .map(|()| len)
                                    }
                                })
                            };

                            match write_res {
                                Ok(written) => local_bytes += written,
                                Err(e) => {
                                    err_ref.fetch_add(1, Ordering::Relaxed);
                                    let mut g = first_err_ref.lock().unwrap();
                                    if g.is_none() {
                                        *g = Some(e);
                                    }
                                }
                            }
                            local_files += 1;
                        }

                        if local_bytes > 0 {
                            prog_ref.bytes_done.fetch_add(local_bytes, Ordering::Relaxed);
                        }
                        if local_files > 0 {
                            prog_ref.files_done.fetch_add(local_files, Ordering::Relaxed);
                        }
                    }
                });
            }
        });
    }

    let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
    println!(
        "[arch ] Turbo mmap+zune-inflate ZIP | {} files in {:.1} ms ({} threads)",
        progress.files_done.load(Ordering::Acquire),
        elapsed_ms,
        threads
    );

    OpSummary {
        label: "Extract",
        files: progress.files_done.load(Ordering::Acquire),
        bytes: progress.bytes_done.load(Ordering::Acquire),
        elapsed_ms,
        threads,
        cancelled: progress.cancel.load(Ordering::Acquire),
        errors: err_count.load(Ordering::Acquire),
        first_error: first_err.into_inner().unwrap(),
        was_move: false,
        moved_pairs: Vec::new(),
        recycled_paths: Vec::new(),
        select_after: Some(stem),
    }
}
// --- Universal Parallel rarchive Sink (RAR 1.5-5, 7z, Encrypted / Exotic ZIP) ---

struct Win32ArchiveSink {
    root_out: PathBuf,
    root_prefix: Vec<u16>,
    path_buf: Vec<u16>,
    created_dirs: HashSet<PathBuf>,
    cur_handle: *mut c_void,
    progress: Arc<OpProgress>,
    err_count: Arc<AtomicUsize>,
    first_err: Arc<Mutex<Option<String>>>,
}

unsafe impl Send for Win32ArchiveSink {}

impl Win32ArchiveSink {
    fn new(
        root_out: PathBuf,
        root_prefix: Vec<u16>,
        progress: Arc<OpProgress>,
        err_count: Arc<AtomicUsize>,
        first_err: Arc<Mutex<Option<String>>>,
    ) -> Self {
        let mut path_buf = Vec::with_capacity(root_prefix.len() + 260);
        path_buf.extend_from_slice(&root_prefix);
        Self {
            root_out,
            root_prefix,
            path_buf,
            created_dirs: HashSet::with_capacity(64),
            cur_handle: INVALID_HANDLE_VALUE,
            progress,
            err_count,
            first_err,
        }
    }

    fn close_current(&mut self) {
        if self.cur_handle != INVALID_HANDLE_VALUE && !self.cur_handle.is_null() {
            unsafe {
                CloseHandle(self.cur_handle);
            }
            self.cur_handle = INVALID_HANDLE_VALUE;
        }
    }

    fn record_error(&self, msg: String) {
        self.err_count.fetch_add(1, Ordering::Relaxed);
        let mut g = self.first_err.lock().unwrap();
        if g.is_none() {
            *g = Some(msg);
        }
    }
}

impl Drop for Win32ArchiveSink {
    fn drop(&mut self) {
        self.close_current();
    }
}

impl Sink for Win32ArchiveSink {
    fn begin(&mut self, e: &Entry) -> io::Result<bool> {
        self.close_current();
        if self.progress.cancel.load(Ordering::Relaxed) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "Cancelled"));
        }

        let Some(parts) = sanitize_rel_parts(&e.name) else {
            return Ok(false);
        };

        if e.is_dir {
            let mut dir_path = self.root_out.clone();
            for p in &parts {
                dir_path.push(p);
            }
            if self.created_dirs.insert(dir_path.clone()) {
                create_dir_win32(&dir_path);
            }
            return Ok(false);
        }

        if parts.len() > 1 {
            let mut parent = self.root_out.clone();
            for p in &parts[..parts.len() - 1] {
                parent.push(p);
            }
            if self.created_dirs.insert(parent.clone()) {
                let _ = fs::create_dir_all(&parent);
            }
        }

        self.path_buf.truncate(self.root_prefix.len());
        for (i, part) in parts.iter().enumerate() {
            if i > 0 {
                self.path_buf.push(b'\\' as u16);
            }
            self.path_buf.extend(part.encode_utf16());
        }
        self.path_buf.push(0);

        let h = unsafe {
            CreateFileW(
                self.path_buf.as_ptr(),
                GENERIC_WRITE,
                0,
                std::ptr::null(),
                CREATE_ALWAYS,
                FILE_ATTRIBUTE_NORMAL,
                std::ptr::null_mut(),
            )
        };
        if h == INVALID_HANDLE_VALUE {
            let err = unsafe { GetLastError() };
            self.record_error(format!("Create {} failed (Win32 {err})", e.name));
            return Ok(false);
        }
        self.cur_handle = h;
        Ok(true)
    }

    fn data(&mut self, bytes: &[u8]) -> io::Result<()> {
        if self.progress.cancel.load(Ordering::Relaxed) {
            self.close_current();
            return Err(io::Error::new(io::ErrorKind::Interrupted, "Cancelled"));
        }
        if self.cur_handle != INVALID_HANDLE_VALUE && !bytes.is_empty() {
            if let Err(err) = write_all_handle(self.cur_handle, bytes) {
                self.close_current();
                self.record_error(format!("WriteFile failed (Win32 {err})"));
                return Err(io::Error::from_raw_os_error(err as i32));
            }
            self.progress
                .bytes_done
                .fetch_add(bytes.len() as u64, Ordering::Relaxed);
        }
        Ok(())
    }

    fn end(&mut self, _: &Entry) -> io::Result<()> {
        self.close_current();
        self.progress.files_done.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }
}

fn extract_with_rarchive(
    archive_path: &Path,
    dest_dir: &Path,
    progress: &Arc<OpProgress>,
) -> OpSummary {
    let t0 = Instant::now();
    let pwd = get_archive_password(archive_path);
    let had_pwd = pwd.is_some();
    let archive = match Archive::open_with_password(archive_path, pwd.as_deref()) {
        Ok(a) => a,
        Err(err) => {
            let raw = format!("{err}");
            if had_pwd && looks_like_password_error(&raw) {
                set_archive_password(archive_path, String::new());
            }
            return OpSummary {
                label: "Extract",
                files: 0,
                bytes: 0,
                elapsed_ms: t0.elapsed().as_secs_f64() * 1000.0,
                threads: 1,
                cancelled: false,
                errors: 1,
                first_error: Some(format_archive_error(&raw, had_pwd)),
                was_move: false,
        moved_pairs: Vec::new(),
        recycled_paths: Vec::new(),
                select_after: None,
            };
        }
    };

    if let Err(err) = archive.verify_password() {
        let raw = format!("{err}");
        if had_pwd && looks_like_password_error(&raw) {
            set_archive_password(archive_path, String::new());
        }
        return OpSummary {
            label: "Extract",
            files: 0,
            bytes: 0,
            elapsed_ms: t0.elapsed().as_secs_f64() * 1000.0,
            threads: 1,
            cancelled: false,
            errors: 1,
            first_error: Some(format_archive_error(&raw, had_pwd)),
            was_move: false,
        moved_pairs: Vec::new(),
        recycled_paths: Vec::new(),
            select_after: None,
        };
    }

    let stem = archive_output_stem(archive_path);
    let root_out = dest_dir.join(&stem);
    create_dir_win32(&root_out);

    let file_count = archive.entries().iter().filter(|e| !e.is_dir).count() as u64;
    progress.files_total.store(file_count, Ordering::Release);

    // Pre-create all directories shallowest-first to avoid thread contention on folder creation
    let mut dirs_set: HashSet<PathBuf> = HashSet::new();
    for e in archive.entries() {
        if let Some(parts) = sanitize_rel_parts(&e.name) {
            let depth = if e.is_dir {
                parts.len()
            } else {
                parts.len().saturating_sub(1)
            };
            let mut cur = root_out.clone();
            for p in &parts[..depth] {
                cur.push(p);
                dirs_set.insert(cur.clone());
            }
        }
    }
    let mut dirs_vec: Vec<PathBuf> = dirs_set.into_iter().collect();
    dirs_vec.sort_unstable_by_key(|p| p.as_os_str().len());
    for d in &dirs_vec {
        create_dir_win32(d);
    }

    let mut root_prefix = to_extended_prefix(&root_out);
    root_prefix.push(b'\\' as u16);

    let threads = rarchive::threads();
    let err_count = Arc::new(AtomicUsize::new(0));
    let first_err = Arc::new(Mutex::new(None::<String>));

    let res = archive.extract_parallel(threads, || {
        Win32ArchiveSink::new(
            root_out.clone(),
            root_prefix.clone(),
            Arc::clone(progress),
            Arc::clone(&err_count),
            Arc::clone(&first_err),
        )
    });

    if let Err(err) = res {
        if !progress.cancel.load(Ordering::Acquire) {
            let raw = format!("{err}");
            if had_pwd && looks_like_password_error(&raw) {
                set_archive_password(archive_path, String::new());
            }
            err_count.fetch_add(1, Ordering::Relaxed);
            let mut g = first_err.lock().unwrap();
            if g.is_none() {
                *g = Some(format_archive_error(&raw, had_pwd));
            }
        }
    }

    let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
    println!(
        "[arch ] rarchive parallel engine   | {} files in {:.1} ms ({} threads)",
        progress.files_done.load(Ordering::Acquire),
        elapsed_ms,
        threads
    );

    let first_error = first_err.lock().unwrap().clone();
    OpSummary {
        label: "Extract",
        files: progress.files_done.load(Ordering::Acquire),
        bytes: progress.bytes_done.load(Ordering::Acquire),
        elapsed_ms,
        threads,
        cancelled: progress.cancel.load(Ordering::Acquire),
        errors: err_count.load(Ordering::Acquire),
        first_error,
        was_move: false,
        moved_pairs: Vec::new(),
        recycled_paths: Vec::new(),
        select_after: Some(stem),
    }
}

// =========================================================================
// Parallel ZIP / ZIP64 Compressor (NtQuery Walk + zlib-rs + SIMD CRC32)
// =========================================================================

const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
const FILE_SHARE_WRITE: u32 = 0x0000_0002;
const FLAG_UTF8: u16 = 1 << 11;
const STREAM_THRESHOLD: u64 = 16 * 1024 * 1024;
const ZIP64_STREAM_THRESHOLD: u64 = 0xF000_0000;

#[allow(dead_code)]
pub fn choose_unique_zip_path(dest_dir: &Path, sources: &[PathBuf]) -> PathBuf {
    let base = if sources.len() == 1 {
        let p = &sources[0];
        if p.is_dir() {
            p.file_name()
        } else {
            p.file_stem().or_else(|| p.file_name())
        }
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Archive".into())
    } else {
        dest_dir
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Archive".into())
    };

    let first = dest_dir.join(format!("{base}.zip"));
    if !first.exists() {
        return first;
    }
    for n in 2..10_000u32 {
        let candidate = dest_dir.join(format!("{base} ({n}).zip"));
        if !candidate.exists() {
            return candidate;
        }
    }
    dest_dir.join(format!("{base}_new.zip"))
}

fn filetime_to_dos(ft: i64) -> (u16, u16) {
    let unix_secs = if ft > 116_444_736_000_000_000 {
        (ft / 10_000_000) - 11_644_473_600
    } else {
        1_767_225_600
    };
    let days = unix_secs.div_euclid(86_400);
    let rem = unix_secs.rem_euclid(86_400);
    let hour = (rem / 3600) as u16;
    let min = ((rem % 3600) / 60) as u16;
    let sec = ((rem % 60) / 2) as u16;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u16;
    let month = (if mp < 10 { mp + 3 } else { mp - 9 }) as u16;
    let year = (if month <= 2 { y + 1 } else { y }).clamp(1980, 2107) as u16;

    let dos_time = (hour << 11) | (min << 5) | sec;
    let dos_date = ((year - 1980) << 9) | (month << 5) | day;
    (dos_date, dos_time)
}

fn metadata_to_filetime(meta: &fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| (d.as_secs() as i64 + 11_644_473_600) * 10_000_000)
        .unwrap_or(0)
}

fn should_store_only(name: &str, size: u64) -> bool {
    if size <= 32 {
        return true;
    }
    let Some(dot) = name.rfind('.') else {
        return false;
    };
    let ext = &name[dot + 1..];
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "zip" | "rar" | "7z" | "gz" | "zst" | "xz" | "bz2" | "lz4"
            | "jpg" | "jpeg" | "png" | "webp" | "gif" | "avif"
            | "mp4" | "mkv" | "mov" | "avi" | "webm"
            | "mp3" | "aac" | "ogg" | "opus" | "flac" | "m4a"
            | "pdf" | "woff2" | "pak" | "rpf"
    )
}

fn read_file_win32_into(path: &Path, expected_size: u64, buf: &mut Vec<u8>) -> Result<(), String> {
    let wide = to_extended_wide_null(path);
    unsafe {
        let h = CreateFileW(
            wide.as_ptr(),
            GENERIC_READ,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            std::ptr::null_mut(),
        );
        if h == INVALID_HANDLE_VALUE {
            return Err(format!(
                "Cannot open {} (Win32 {})",
                path.display(),
                GetLastError()
            ));
        }
        let mut size: i64 = 0;
        let file_len = if GetFileSizeEx(h, &mut size) != 0 && size >= 0 {
            size as usize
        } else {
            expected_size as usize
        };
        buf.clear();
        buf.reserve(file_len);
        let mut total = 0usize;
        while total < file_len {
            let want = (file_len - total).min(64 * 1024 * 1024) as u32;
            let mut got = 0u32;
            let ok = ReadFile(
                h,
                buf.as_mut_ptr().add(total) as *mut c_void,
                want,
                &mut got,
                std::ptr::null_mut(),
            );
            if ok == 0 {
                let err = GetLastError();
                CloseHandle(h);
                return Err(format!("ReadFile {} failed (Win32 {err})", path.display()));
            }
            if got == 0 {
                break;
            }
            total += got as usize;
        }
        buf.set_len(total);
        CloseHandle(h);
        Ok(())
    }
}

struct CompressFileTask {
    src_path: PathBuf,
    zip_name: String,
    size: u64,
    dos_date: u16,
    dos_time: u16,
}

struct CompressDirEntry {
    zip_name: String,
    dos_date: u16,
    dos_time: u16,
}

struct CompressedPacket {
    zip_name: String,
    method: u16,
    crc32: u32,
    uncomp_size: u64,
    dos_date: u16,
    dos_time: u16,
    data: Vec<u8>,
}

struct WrittenCdEntry {
    zip_name: String,
    method: u16,
    crc32: u32,
    comp_size: u64,
    uncomp_size: u64,
    dos_date: u16,
    dos_time: u16,
    local_offset: u64,
    is_dir: bool,
}

struct CountingWriter<'a, W: Write> {
    inner: &'a mut W,
    written: u64,
}

impl<W: Write> Write for CountingWriter<'_, W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = self.inner.write(buf)?;
        self.written += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

#[allow(clippy::too_many_arguments)]
fn write_local_header<W: Write>(
    w: &mut W,
    name_bytes: &[u8],
    method: u16,
    dos_date: u16,
    dos_time: u16,
    crc32: u32,
    comp_size: u64,
    uncomp_size: u64,
    force_zip64: bool,
) -> io::Result<u64> {
    let need_z64 =
        force_zip64 || comp_size >= u32::MAX as u64 || uncomp_size >= u32::MAX as u64;
    let ver_need: u16 = if need_z64 { 45 } else { 20 };
    let extra_len: u16 = if need_z64 { 20 } else { 0 };
    let comp32 = if need_z64 { u32::MAX } else { comp_size as u32 };
    let uncomp32 = if need_z64 { u32::MAX } else { uncomp_size as u32 };

    let mut hdr = [0u8; 30];
    hdr[0..4].copy_from_slice(&LOCAL_HEADER_SIG.to_le_bytes());
    hdr[4..6].copy_from_slice(&ver_need.to_le_bytes());
    hdr[6..8].copy_from_slice(&FLAG_UTF8.to_le_bytes());
    hdr[8..10].copy_from_slice(&method.to_le_bytes());
    hdr[10..12].copy_from_slice(&dos_time.to_le_bytes());
    hdr[12..14].copy_from_slice(&dos_date.to_le_bytes());
    hdr[14..18].copy_from_slice(&crc32.to_le_bytes());
    hdr[18..22].copy_from_slice(&comp32.to_le_bytes());
    hdr[22..26].copy_from_slice(&uncomp32.to_le_bytes());
    hdr[26..28].copy_from_slice(&(name_bytes.len() as u16).to_le_bytes());
    hdr[28..30].copy_from_slice(&extra_len.to_le_bytes());
    w.write_all(&hdr)?;
    w.write_all(name_bytes)?;

    if need_z64 {
        let mut ex = [0u8; 20];
        ex[0..2].copy_from_slice(&0x0001u16.to_le_bytes());
        ex[2..4].copy_from_slice(&16u16.to_le_bytes());
        ex[4..12].copy_from_slice(&uncomp_size.to_le_bytes());
        ex[12..20].copy_from_slice(&comp_size.to_le_bytes());
        w.write_all(&ex)?;
    }

    Ok(30 + name_bytes.len() as u64 + extra_len as u64)
}

fn write_central_directory<W: Write>(
    w: &mut W,
    entries: &[WrittenCdEntry],
    cd_offset: u64,
) -> io::Result<()> {
    let mut cd_size = 0u64;

    for e in entries {
        let name_bytes = e.zip_name.as_bytes();
        let ov_uncomp = e.uncomp_size >= u32::MAX as u64;
        let ov_comp = e.comp_size >= u32::MAX as u64;
        let ov_off = e.local_offset >= u32::MAX as u64;
        let need_z64 = ov_uncomp || ov_comp || ov_off;

        let mut extra = [0u8; 28];
        let mut extra_len = 0usize;
        if need_z64 {
            extra[0..2].copy_from_slice(&0x0001u16.to_le_bytes());
            let mut p = 4usize;
            if ov_uncomp {
                extra[p..p + 8].copy_from_slice(&e.uncomp_size.to_le_bytes());
                p += 8;
            }
            if ov_comp {
                extra[p..p + 8].copy_from_slice(&e.comp_size.to_le_bytes());
                p += 8;
            }
            if ov_off {
                extra[p..p + 8].copy_from_slice(&e.local_offset.to_le_bytes());
                p += 8;
            }
            extra[2..4].copy_from_slice(&((p - 4) as u16).to_le_bytes());
            extra_len = p;
        }

        let ver: u16 = if need_z64 { 45 } else { 20 };
        let comp32 = if ov_comp { u32::MAX } else { e.comp_size as u32 };
        let uncomp32 = if ov_uncomp { u32::MAX } else { e.uncomp_size as u32 };
        let off32 = if ov_off { u32::MAX } else { e.local_offset as u32 };
        let ext_attr: u32 = if e.is_dir { 0x10 } else { 0x20 };

        let mut hdr = [0u8; 46];
        hdr[0..4].copy_from_slice(&CD_ENTRY_SIG.to_le_bytes());
        hdr[4..6].copy_from_slice(&ver.to_le_bytes());
        hdr[6..8].copy_from_slice(&ver.to_le_bytes());
        hdr[8..10].copy_from_slice(&FLAG_UTF8.to_le_bytes());
        hdr[10..12].copy_from_slice(&e.method.to_le_bytes());
        hdr[12..14].copy_from_slice(&e.dos_time.to_le_bytes());
        hdr[14..16].copy_from_slice(&e.dos_date.to_le_bytes());
        hdr[16..20].copy_from_slice(&e.crc32.to_le_bytes());
        hdr[20..24].copy_from_slice(&comp32.to_le_bytes());
        hdr[24..28].copy_from_slice(&uncomp32.to_le_bytes());
        hdr[28..30].copy_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        hdr[30..32].copy_from_slice(&(extra_len as u16).to_le_bytes());
        hdr[38..42].copy_from_slice(&ext_attr.to_le_bytes());
        hdr[42..46].copy_from_slice(&off32.to_le_bytes());

        w.write_all(&hdr)?;
        w.write_all(name_bytes)?;
        if extra_len > 0 {
            w.write_all(&extra[..extra_len])?;
        }
        cd_size += 46 + name_bytes.len() as u64 + extra_len as u64;
    }

    let count = entries.len() as u64;
    let need_z64_eocd =
        count >= u16::MAX as u64 || cd_size >= u32::MAX as u64 || cd_offset >= u32::MAX as u64;

    if need_z64_eocd {
        let z64_eocd_off = cd_offset + cd_size;
        let mut z64 = [0u8; 56];
        z64[0..4].copy_from_slice(&ZIP64_EOCD_SIG.to_le_bytes());
        z64[4..12].copy_from_slice(&44u64.to_le_bytes());
        z64[12..14].copy_from_slice(&45u16.to_le_bytes());
        z64[14..16].copy_from_slice(&45u16.to_le_bytes());
        z64[24..32].copy_from_slice(&count.to_le_bytes());
        z64[32..40].copy_from_slice(&count.to_le_bytes());
        z64[40..48].copy_from_slice(&cd_size.to_le_bytes());
        z64[48..56].copy_from_slice(&cd_offset.to_le_bytes());
        w.write_all(&z64)?;

        let mut loc = [0u8; 20];
        loc[0..4].copy_from_slice(&ZIP64_LOCATOR_SIG.to_le_bytes());
        loc[8..16].copy_from_slice(&z64_eocd_off.to_le_bytes());
        loc[16..20].copy_from_slice(&1u32.to_le_bytes());
        w.write_all(&loc)?;
    }

    let count16 = count.min(u16::MAX as u64) as u16;
    let cd_sz32 = cd_size.min(u32::MAX as u64) as u32;
    let cd_off32 = cd_offset.min(u32::MAX as u64) as u32;
    let mut eocd = [0u8; 22];
    eocd[0..4].copy_from_slice(&EOCD_SIG.to_le_bytes());
    eocd[8..10].copy_from_slice(&count16.to_le_bytes());
    eocd[10..12].copy_from_slice(&count16.to_le_bytes());
    eocd[12..16].copy_from_slice(&cd_sz32.to_le_bytes());
    eocd[16..20].copy_from_slice(&cd_off32.to_le_bytes());
    w.write_all(&eocd)?;
    Ok(())
}

fn collect_compress_inputs(
    sources: &[PathBuf],
    dest_zip: &Path,
    cancel: &AtomicBool,
) -> (Vec<CompressDirEntry>, Vec<CompressFileTask>, Vec<CompressFileTask>) {
    let mut empty_dirs = Vec::new();
    let mut small_files = Vec::new();
    let mut large_files = Vec::new();

    let dest_norm = dest_zip.to_string_lossy().to_ascii_lowercase();
    let mut scanner = Scanner::new().ok();
    let mut listing = DirListing::with_capacity(1024);
    let dummy_gen = AtomicU64::new(0);
    let mut stack: Vec<(PathBuf, String, (u16, u16))> = Vec::new();

    for src in sources {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        if src.to_string_lossy().to_ascii_lowercase() == dest_norm {
            continue;
        }
        let Ok(meta) = fs::metadata(src) else {
            continue;
        };
        let Some(name_os) = src.file_name() else {
            continue;
        };
        let top_name = name_os.to_string_lossy().replace('\\', "/");
        let (dos_date, dos_time) = filetime_to_dos(metadata_to_filetime(&meta));

        if meta.is_dir() {
            stack.push((src.clone(), top_name, (dos_date, dos_time)));
        } else {
            let task = CompressFileTask {
                src_path: src.clone(),
                zip_name: top_name,
                size: meta.len(),
                dos_date,
                dos_time,
            };
            if task.size > STREAM_THRESHOLD {
                large_files.push(task);
            } else {
                small_files.push(task);
            }
        }
    }

    while let Some((dir_path, rel_prefix, (dir_date, dir_time))) = stack.pop() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let mut had_child = false;

        if let Some(sc) = scanner.as_mut() {
            let dir_str = dir_path.to_string_lossy();
            if let Ok(ScanOutcome::Completed(_)) =
                sc.scan_into_cancellable(&dir_str, &mut listing, &dummy_gen, 0)
            {
                for i in 0..listing.len() as u32 {
                    let attrs = listing.attrs[i as usize];
                    let is_dir = (attrs & FILE_ATTRIBUTE_DIRECTORY) != 0;
                    let is_reparse = (attrs & FILE_ATTRIBUTE_REPARSE_POINT) != 0;
                    let name = String::from_utf16_lossy(listing.name_of(i));
                    let child_path = dir_path.join(&name);
                    if child_path.to_string_lossy().to_ascii_lowercase() == dest_norm {
                        continue;
                    }
                    had_child = true;
                    let zip_name = format!("{rel_prefix}/{name}");
                    let (dos_date, dos_time) = filetime_to_dos(listing.modified[i as usize]);
                    if is_dir {
                        if !is_reparse {
                            stack.push((child_path, zip_name, (dos_date, dos_time)));
                        }
                    } else {
                        let size = listing.sizes[i as usize];
                        let task = CompressFileTask {
                            src_path: child_path,
                            zip_name,
                            size,
                            dos_date,
                            dos_time,
                        };
                        if size > STREAM_THRESHOLD {
                            large_files.push(task);
                        } else {
                            small_files.push(task);
                        }
                    }
                }
            }
        }

        if !had_child {
            empty_dirs.push(CompressDirEntry {
                zip_name: format!("{rel_prefix}/"),
                dos_date: dir_date,
                dos_time: dir_time,
            });
        }
    }

    (empty_dirs, small_files, large_files)
}

#[allow(dead_code)]
pub fn compress_to_zip_parallel(
    sources: &[PathBuf],
    dest_zip: &Path,
    force_store: bool,
    progress: &Arc<OpProgress>,
) -> OpSummary {
    let t0 = Instant::now();
    let zip_file_name = dest_zip
        .file_name()
        .map(|s| s.to_string_lossy().into_owned());

    let (empty_dirs, small_files, large_files) =
        collect_compress_inputs(sources, dest_zip, &progress.cancel);

    let total_files = (small_files.len() + large_files.len()) as u64;
    progress.files_total.store(total_files, Ordering::Release);

    let out_file = match fs::File::create(dest_zip) {
        Ok(f) => f,
        Err(err) => {
            return OpSummary {
                label: "Compress",
                files: 0,
                bytes: 0,
                elapsed_ms: t0.elapsed().as_secs_f64() * 1000.0,
                threads: 1,
                cancelled: false,
                errors: 1,
                first_error: Some(format!("Cannot create {}: {err}", dest_zip.display())),
                was_move: false,
        moved_pairs: Vec::new(),
        recycled_paths: Vec::new(),
                select_after: None,
            };
        }
    };

    let threads = if small_files.is_empty() {
        1
    } else {
        std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(8)
            .clamp(4, 16)
            .min(small_files.len())
    };

    let mut writer = BufWriter::with_capacity(4 * 1024 * 1024, out_file);
    let mut cursor = 0u64;
    let mut cd_entries: Vec<WrittenCdEntry> =
        Vec::with_capacity(empty_dirs.len() + small_files.len() + large_files.len());

    let err_count = AtomicUsize::new(0);
    let first_err = Mutex::new(None::<String>);
    let write_failed = AtomicBool::new(false);

    let record_err = |msg: String| {
        err_count.fetch_add(1, Ordering::Relaxed);
        let mut g = first_err.lock().unwrap();
        if g.is_none() {
            *g = Some(msg);
        }
    };

    // 1. Write empty directory entries
    for d in &empty_dirs {
        let local_offset = cursor;
        match write_local_header(
            &mut writer,
            d.zip_name.as_bytes(),
            0,
            d.dos_date,
            d.dos_time,
            0,
            0,
            0,
            false,
        ) {
            Ok(n) => {
                cursor += n;
                cd_entries.push(WrittenCdEntry {
                    zip_name: d.zip_name.clone(),
                    method: 0,
                    crc32: 0,
                    comp_size: 0,
                    uncomp_size: 0,
                    dos_date: d.dos_date,
                    dos_time: d.dos_time,
                    local_offset,
                    is_dir: true,
                });
            }
            Err(e) => {
                record_err(format!("ZIP write error: {e}"));
                write_failed.store(true, Ordering::Release);
                break;
            }
        }
    }

    // 2. Parallel compression pipeline for small/medium files (<= 16 MB)
    if !small_files.is_empty() && !write_failed.load(Ordering::Acquire) {
        let next_idx = AtomicUsize::new(0);
        let (tx, rx) = mpsc::sync_channel::<CompressedPacket>(threads * 4);
        let tasks_ref = small_files.as_slice();
        let next_ref = &next_idx;
        let prog_ref = progress.as_ref();
        let err_ref = &err_count;
        let first_err_ref = &first_err;
        let wf_ref = &write_failed;

        std::thread::scope(|s| {
            for _ in 0..threads {
                let tx_w = tx.clone();
                s.spawn(move || {
                    let mut raw_buf: Vec<u8> = Vec::with_capacity(64 * 1024);
                    loop {
                        if prog_ref.cancel.load(Ordering::Relaxed)
                            || wf_ref.load(Ordering::Relaxed)
                        {
                            break;
                        }
                        let idx = next_ref.fetch_add(1, Ordering::Relaxed);
                        if idx >= tasks_ref.len() {
                            break;
                        }
                        let task = &tasks_ref[idx];
                        if let Err(e) = read_file_win32_into(&task.src_path, task.size, &mut raw_buf)
                        {
                            err_ref.fetch_add(1, Ordering::Relaxed);
                            let mut g = first_err_ref.lock().unwrap();
                            if g.is_none() {
                                *g = Some(e);
                            }
                            prog_ref.files_done.fetch_add(1, Ordering::Relaxed);
                            continue;
                        }

                        let uncomp_size = raw_buf.len() as u64;
                        let crc32 = crc32fast::hash(&raw_buf);

                        let (method, data) = if force_store || should_store_only(&task.zip_name, uncomp_size) {
                            (0u16, raw_buf.clone())
                        } else {
                            let cap = (raw_buf.len() / 2).saturating_add(64);
                            let mut enc = DeflateEncoder::new(
                                Vec::with_capacity(cap),
                                Compression::new(3),
                            );
                            match enc.write_all(&raw_buf).and_then(|()| enc.finish()) {
                                Ok(comp) if comp.len() < raw_buf.len() => (8u16, comp),
                                _ => (0u16, raw_buf.clone()),
                            }
                        };

                        let pkt = CompressedPacket {
                            zip_name: task.zip_name.clone(),
                            method,
                            crc32,
                            uncomp_size,
                            dos_date: task.dos_date,
                            dos_time: task.dos_time,
                            data,
                        };
                        if tx_w.send(pkt).is_err() {
                            break;
                        }
                    }
                });
            }
            drop(tx);

            for pkt in rx {
                if progress.cancel.load(Ordering::Relaxed) {
                    break;
                }
                let local_offset = cursor;
                let comp_size = pkt.data.len() as u64;
                let write_res = write_local_header(
                    &mut writer,
                    pkt.zip_name.as_bytes(),
                    pkt.method,
                    pkt.dos_date,
                    pkt.dos_time,
                    pkt.crc32,
                    comp_size,
                    pkt.uncomp_size,
                    false,
                )
                .and_then(|hdr_len| {
                    writer.write_all(&pkt.data)?;
                    Ok(hdr_len + comp_size)
                });

                match write_res {
                    Ok(written) => {
                        cursor += written;
                        cd_entries.push(WrittenCdEntry {
                            zip_name: pkt.zip_name,
                            method: pkt.method,
                            crc32: pkt.crc32,
                            comp_size,
                            uncomp_size: pkt.uncomp_size,
                            dos_date: pkt.dos_date,
                            dos_time: pkt.dos_time,
                            local_offset,
                            is_dir: false,
                        });
                        progress
                            .bytes_done
                            .fetch_add(pkt.uncomp_size, Ordering::Relaxed);
                        progress.files_done.fetch_add(1, Ordering::Relaxed);
                    }
                    Err(e) => {
                        record_err(format!("ZIP write error: {e}"));
                        write_failed.store(true, Ordering::Release);
                        break;
                    }
                }
            }
        });
    }

    // 3. Stream large files (> 16 MB) with constant ~256 KB RAM + Local Header backpatch
    let mut io_buf = vec![0u8; 256 * 1024];
    for task in &large_files {
        if progress.cancel.load(Ordering::Relaxed) || write_failed.load(Ordering::Acquire) {
            break;
        }
        let Ok(mut src_f) = fs::File::open(&task.src_path) else {
            record_err(format!("Cannot open {}", task.src_path.display()));
            progress.files_done.fetch_add(1, Ordering::Relaxed);
            continue;
        };

        let store_only = force_store || should_store_only(&task.zip_name, task.size);
        let method = if store_only { 0u16 } else { 8u16 };
        let force_z64 = task.size >= ZIP64_STREAM_THRESHOLD;
        let local_offset = cursor;

        let hdr_len = match write_local_header(
            &mut writer,
            task.zip_name.as_bytes(),
            method,
            task.dos_date,
            task.dos_time,
            0,
            0,
            task.size,
            force_z64,
        ) {
            Ok(n) => n,
            Err(e) => {
                record_err(format!("ZIP header error: {e}"));
                write_failed.store(true, Ordering::Release);
                break;
            }
        };

        let mut hasher = crc32fast::Hasher::new();
        let mut uncomp_size = 0u64;
        let comp_res: io::Result<u64> = if store_only {
            (|| -> io::Result<u64> {
                let mut written = 0u64;
                loop {
                    if progress.cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    let n = src_f.read(&mut io_buf)?;
                    if n == 0 {
                        break;
                    }
                    hasher.update(&io_buf[..n]);
                    writer.write_all(&io_buf[..n])?;
                    uncomp_size += n as u64;
                    written += n as u64;
                    progress.bytes_done.fetch_add(n as u64, Ordering::Relaxed);
                }
                Ok(written)
            })()
        } else {
            let cw = CountingWriter {
                inner: &mut writer,
                written: 0,
            };
            let mut enc = DeflateEncoder::new(cw, Compression::new(3));
            let mut stream_err = None;
            loop {
                if progress.cancel.load(Ordering::Relaxed) {
                    break;
                }
                match src_f.read(&mut io_buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        hasher.update(&io_buf[..n]);
                        if let Err(e) = enc.write_all(&io_buf[..n]) {
                            stream_err = Some(e);
                            break;
                        }
                        uncomp_size += n as u64;
                        progress.bytes_done.fetch_add(n as u64, Ordering::Relaxed);
                    }
                    Err(e) => {
                        stream_err = Some(e);
                        break;
                    }
                }
            }
            match stream_err {
                Some(e) => Err(e),
                None => enc.finish().map(|cw| cw.written),
            }
        };

        let comp_size = match comp_res {
            Ok(sz) => sz,
            Err(e) => {
                record_err(format!("Stream compress error: {e}"));
                write_failed.store(true, Ordering::Release);
                break;
            }
        };

        let crc32 = hasher.finalize();
        let end_pos = local_offset + hdr_len + comp_size;
        let patch_res = writer
            .flush()
            .and_then(|()| writer.seek(SeekFrom::Start(local_offset)))
            .and_then(|_| {
                write_local_header(
                    &mut writer,
                    task.zip_name.as_bytes(),
                    method,
                    task.dos_date,
                    task.dos_time,
                    crc32,
                    comp_size,
                    uncomp_size,
                    force_z64,
                )
            })
            .and_then(|_| writer.flush())
            .and_then(|()| writer.seek(SeekFrom::Start(end_pos)));

        if let Err(e) = patch_res {
            record_err(format!("ZIP backpatch error: {e}"));
            write_failed.store(true, Ordering::Release);
            break;
        }

        cursor = end_pos;
        cd_entries.push(WrittenCdEntry {
            zip_name: task.zip_name.clone(),
            method,
            crc32,
            comp_size,
            uncomp_size,
            dos_date: task.dos_date,
            dos_time: task.dos_time,
            local_offset,
            is_dir: false,
        });
        progress.files_done.fetch_add(1, Ordering::Relaxed);
    }

    let cancelled = progress.cancel.load(Ordering::Acquire);
    if !cancelled && !write_failed.load(Ordering::Acquire) {
        if let Err(e) = write_central_directory(&mut writer, &cd_entries, cursor)
            .and_then(|()| writer.flush())
        {
            record_err(format!("ZIP finalize error: {e}"));
            write_failed.store(true, Ordering::Release);
        }
    }
    drop(writer);

    if cancelled || write_failed.load(Ordering::Acquire) {
        let _ = fs::remove_file(dest_zip);
    }

    let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let out_bytes = fs::metadata(dest_zip).map(|m| m.len()).unwrap_or(0);
    let in_bytes = progress.bytes_done.load(Ordering::Acquire);
    let ratio = if in_bytes > 0 {
        (out_bytes as f64 / in_bytes as f64) * 100.0
    } else {
        100.0
    };
    let mode_lbl = if force_store {
        "Parallel Store-0% ZIP      "
    } else {
        "Parallel zlib-rs ZIP       "
    };
    println!(
        "[arch ] {} | {} files ({:.2} MB -> {:.2} MB, {:.1}%) in {:.1} ms ({} threads)",
        mode_lbl,
        progress.files_done.load(Ordering::Acquire),
        in_bytes as f64 / (1024.0 * 1024.0),
        out_bytes as f64 / (1024.0 * 1024.0),
        ratio,
        elapsed_ms,
        threads
    );

    let first_error = first_err.into_inner().unwrap();
    OpSummary {
        label: "Compress",
        files: progress.files_done.load(Ordering::Acquire),
        bytes: in_bytes,
        elapsed_ms,
        threads,
        cancelled,
        errors: err_count.load(Ordering::Acquire),
        first_error,
        was_move: false,
        moved_pairs: Vec::new(),
        recycled_paths: Vec::new(),
        select_after: if !cancelled && !write_failed.load(Ordering::Acquire) {
            zip_file_name
        } else {
            None
        },
    }
}



pub fn run_multipart_self_test() -> (bool, String) {
    let s1 = archive_output_stem(Path::new(
        r"D:\games\BeamNG.drive.v0.40.6.0.312033.PirateGames.ir.part01.rar",
    ));
    let s2 = archive_output_stem(Path::new(r"D:\games\pack.PART003.RAR"));
    let s3 = archive_output_stem(Path::new(r"D:\games\archive.7z.001"));
    let s4 = archive_output_stem(Path::new(r"D:\games\archive.zip.002"));
    let s5 = archive_output_stem(Path::new(r"D:\games\my.part.game.rar"));
    let s6 = archive_output_stem(Path::new(r"D:\games\plain.zip"));

    let stems_ok = s1 == "BeamNG.drive.v0.40.6.0.312033.PirateGames.ir"
        && s2 == "pack"
        && s3 == "archive"
        && s4 == "archive"
        && s5 == "my.part.game"
        && s6 == "plain";

    let tmp = std::env::temp_dir().join(format!("fastfm_arch_mp_{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let _ = fs::create_dir_all(&tmp);

    let p1 = tmp.join("demo.part01.rar");
    let p2 = tmp.join("demo.part02.rar");
    let _ = fs::write(&p1, b"");
    let _ = fs::write(&p2, b"");
    let r_ok = resolve_first_volume(&p2).ok().as_deref() == Some(p1.as_path());

    let orphan = tmp.join("solo.part03.rar");
    let _ = fs::write(&orphan, b"");
    let r_miss = matches!(
        resolve_first_volume(&orphan),
        Err(ref m) if m.contains("solo.part01.rar")
    );

    let z1 = tmp.join("split.7z.001");
    let z2 = tmp.join("split.7z.002");
    let _ = fs::write(&z1, b"");
    let _ = fs::write(&z2, b"");
    let z_ok = resolve_first_volume(&z2).ok().as_deref() == Some(z1.as_path());

    let _ = fs::remove_dir_all(&tmp);

    let ok = stems_ok && r_ok && r_miss && z_ok;
    (
        ok,
        format!("stems={stems_ok} | part02->part01={r_ok} | missing_err={r_miss} | 7z.002->001={z_ok}"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_archive_multipart_helpers() {
        let (ok, detail) = run_multipart_self_test();
        assert!(ok, "multipart self-test failed: {detail}");
    }
}

