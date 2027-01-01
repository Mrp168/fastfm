use crate::model::{DirListing, FILE_ATTRIBUTE_DIRECTORY};
use std::ffi::c_void;
use std::fs;
use std::path::{Path, PathBuf};

pub const RECYCLE_BIN_PATH: &str = "shell:RecycleBinFolder";
pub const RECYCLE_BIN_CLSID: &str = "{645ff040-5081-101b-9f08-00aa002f954e}";

const DRIVE_REMOVABLE: u32 = 2;
const DRIVE_FIXED: u32 = 3;
const TOKEN_QUERY: u32 = 0x0008;
const TOKEN_USER_CLASS: u32 = 1;
const FILE_ATTRIBUTE_NORMAL: u32 = 0x0000_0080;

const CSIDL_BITBUCKET: i32 = 0x000A;
const SHCNE_UPDATEDIR: i32 = 0x0000_1000;
const SHCNE_UPDATEITEM: i32 = 0x0000_2000;
const SHCNF_IDLIST: u32 = 0x0000;

#[allow(non_snake_case, clashing_extern_declarations)]
#[link(name = "kernel32")]
extern "system" {
    fn GetCurrentProcess() -> *mut c_void;
    fn GetLogicalDrives() -> u32;
    fn GetDriveTypeW(lpRootPathName: *const u16) -> u32;
    fn CloseHandle(hObject: *mut c_void) -> i32;
    fn LocalFree(hMem: *mut c_void) -> *mut c_void;
    fn SetFileAttributesW(lpFileName: *const u16, dwFileAttributes: u32) -> i32;
}

#[allow(non_snake_case, clashing_extern_declarations)]
#[link(name = "advapi32")]
extern "system" {
    fn OpenProcessToken(
        ProcessHandle: *mut c_void,
        DesiredAccess: u32,
        TokenHandle: *mut *mut c_void,
    ) -> i32;
    fn GetTokenInformation(
        TokenHandle: *mut c_void,
        TokenInformationClass: u32,
        TokenInformation: *mut c_void,
        TokenInformationLength: u32,
        ReturnLength: *mut u32,
    ) -> i32;
    fn ConvertSidToStringSidW(Sid: *mut c_void, StringSid: *mut *mut u16) -> i32;
}

#[allow(non_snake_case, clashing_extern_declarations)]
#[link(name = "shell32")]
extern "system" {
    fn SHEmptyRecycleBinW(hwnd: *mut c_void, pszRootPath: *const u16, dwFlags: u32) -> i32;
    fn SHGetSpecialFolderLocation(
        hwnd: *mut c_void,
        csidl: i32,
        ppidl: *mut *mut c_void,
    ) -> i32;
    fn SHChangeNotify(
        wEventId: i32,
        uFlags: u32,
        dwItem1: *const c_void,
        dwItem2: *const c_void,
    );
}

#[allow(non_snake_case, clashing_extern_declarations)]
#[link(name = "ole32")]
extern "system" {
    fn CoTaskMemFree(pv: *mut c_void);
}

#[derive(Clone, Debug)]
pub struct RecycleItemMeta {
    pub info_path: PathBuf,
    pub data_path: PathBuf,
    pub original_path: PathBuf,
    pub original_dir_utf16: Vec<u16>,
    pub display_name: String,
    #[allow(dead_code)]
    pub size: u64,
    #[allow(dead_code)]
    pub deleted_ft: i64,
    pub is_dir: bool,
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn is_recycle_bin_str(raw: &str) -> bool {
    let low = raw
        .trim()
        .trim_matches('"')
        .trim_end_matches(['\\', '/'])
        .to_ascii_lowercase();
    low == "shell:recyclebinfolder"
        || low.contains(RECYCLE_BIN_CLSID)
        || low == "recycle bin"
}

pub fn is_recycle_bin_path(path: &Path) -> bool {
    is_recycle_bin_str(&path.to_string_lossy())
}

fn current_user_sid_string() -> Option<String> {
    unsafe {
        let mut token = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 || token.is_null() {
            return None;
        }
        let mut ret_len = 0u32;
        let _ = GetTokenInformation(token, TOKEN_USER_CLASS, std::ptr::null_mut(), 0, &mut ret_len);
        if ret_len < std::mem::size_of::<*mut c_void>() as u32 {
            CloseHandle(token);
            return None;
        }
        let mut buf = vec![0u8; ret_len as usize];
        let ok = GetTokenInformation(
            token,
            TOKEN_USER_CLASS,
            buf.as_mut_ptr() as *mut c_void,
            ret_len,
            &mut ret_len,
        );
        CloseHandle(token);
        if ok == 0 {
            return None;
        }
        // TOKEN_USER begins with SID_AND_ATTRIBUTES { Sid: PSID, Attributes: DWORD }
        let psid = *(buf.as_ptr() as *const *mut c_void);
        if psid.is_null() {
            return None;
        }
        let mut str_ptr: *mut u16 = std::ptr::null_mut();
        if ConvertSidToStringSidW(psid, &mut str_ptr) == 0 || str_ptr.is_null() {
            return None;
        }
        let mut len = 0usize;
        while len < 256 && *str_ptr.add(len) != 0 {
            len += 1;
        }
        let sid = String::from_utf16_lossy(std::slice::from_raw_parts(str_ptr, len));
        LocalFree(str_ptr as *mut c_void);
        if sid.is_empty() { None } else { Some(sid) }
    }
}

/// Parse a Windows Recycle Bin `$I` metadata file (both v1 Vista/7/8 and v2 Win10/11 formats).
pub fn parse_info_bytes(bytes: &[u8]) -> Option<(u64, i64, PathBuf)> {
    if bytes.len() < 28 {
        return None;
    }
    let version = u64::from_le_bytes(bytes[0..8].try_into().ok()?);
    let orig_size = u64::from_le_bytes(bytes[8..16].try_into().ok()?);
    let deleted_ft = i64::from_le_bytes(bytes[16..24].try_into().ok()?);

    let (path_bytes, max_chars) = match version {
        1 => (&bytes[24..], (bytes.len() - 24) / 2),
        2 => {
            let count = u32::from_le_bytes(bytes[24..28].try_into().ok()?) as usize;
            let avail = (bytes.len() - 28) / 2;
            (&bytes[28..], count.min(avail))
        }
        _ => return None,
    };

    let mut utf16 = Vec::with_capacity(max_chars);
    for i in 0..max_chars {
        let code = u16::from_le_bytes([path_bytes[i * 2], path_bytes[i * 2 + 1]]);
        if code == 0 {
            break;
        }
        utf16.push(code);
    }
    let path_str = String::from_utf16_lossy(&utf16);
    let cleaned = path_str.trim();
    if cleaned.is_empty() {
        return None;
    }
    Some((orig_size, deleted_ft, PathBuf::from(cleaned)))
}

fn scan_sid_dir(
    sid_dir: &Path,
    listing: &mut DirListing,
    metas: &mut Vec<RecycleItemMeta>,
    scanned: &mut u64,
) {
    let Ok(rd) = fs::read_dir(sid_dir) else {
        return;
    };
    for entry in rd.flatten() {
        *scanned += 1;
        let fname = entry.file_name();
        let fname_str = fname.to_string_lossy();
        let Some(suffix) = fname_str
            .strip_prefix("$I")
            .or_else(|| fname_str.strip_prefix("$i"))
        else {
            continue;
        };
        if suffix.is_empty() {
            continue;
        }

        let info_path = entry.path();
        let data_path = sid_dir.join(format!("$R{suffix}"));
        let Ok(data_meta) = fs::symlink_metadata(&data_path) else {
            continue;
        };
        let Ok(info_bytes) = fs::read(&info_path) else {
            continue;
        };
        let Some((orig_size, deleted_ft, original_path)) = parse_info_bytes(&info_bytes) else {
            continue;
        };

        let is_dir = data_meta.is_dir();
        let size = if orig_size > 0 {
            orig_size
        } else if !is_dir {
            data_meta.len()
        } else {
            0
        };
        let display_name = original_path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| original_path.to_string_lossy().into_owned());

        let original_dir_utf16: Vec<u16> = original_path
            .parent()
            .map(|p| p.to_string_lossy().encode_utf16().collect())
            .unwrap_or_default();

        let name_u16: Vec<u16> = display_name.encode_utf16().collect();
        // Never set FILE_ATTRIBUTE_HIDDEN here so listing indices always match metas 1:1
        let attrs = if is_dir { FILE_ATTRIBUTE_DIRECTORY } else { 0 };
        listing.push(&name_u16, size, deleted_ft, attrs);
        metas.push(RecycleItemMeta {
            info_path,
            data_path,
            original_path,
            original_dir_utf16,
            display_name,
            size,
            deleted_ft,
            is_dir,
        });
    }
}

/// Returns all accessible `<Drive>:\$Recycle.Bin\<SID>` directories for scanning and live watching.
pub fn recycle_bin_watch_dirs() -> Vec<PathBuf> {
    let sid = current_user_sid_string();
    let mut dirs = Vec::new();
    let mask = unsafe { GetLogicalDrives() };
    for i in 0..26u32 {
        if (mask & (1 << i)) == 0 {
            continue;
        }
        let letter = (b'A' + i as u8) as char;
        let root = format!("{letter}:\\");
        let root_w = to_wide_null(&root);
        let dtype = unsafe { GetDriveTypeW(root_w.as_ptr()) };
        if dtype != DRIVE_FIXED && dtype != DRIVE_REMOVABLE {
            continue;
        }

        let bin_root = PathBuf::from(format!("{letter}:\\$Recycle.Bin"));
        if let Some(ref user_sid) = sid {
            let sid_dir = bin_root.join(user_sid);
            if sid_dir.is_dir() {
                dirs.push(sid_dir);
            }
        } else if let Ok(rd) = fs::read_dir(&bin_root) {
            for sub in rd.flatten() {
                let p = sub.path();
                if p.is_dir() {
                    dirs.push(p);
                }
            }
        }
    }
    dirs
}

pub fn scan_recycle_bin(listing: &mut DirListing) -> Result<(Vec<RecycleItemMeta>, u64), String> {
    listing.clear();
    let mut metas = Vec::new();
    let mut scanned = 0u64;

    for sid_dir in recycle_bin_watch_dirs() {
        scan_sid_dir(&sid_dir, listing, &mut metas, &mut scanned);
    }

    Ok((metas, scanned))
}

pub fn notify_recycle_bin_changed() {
    unsafe {
        let mut pidl = std::ptr::null_mut();
        if SHGetSpecialFolderLocation(std::ptr::null_mut(), CSIDL_BITBUCKET, &mut pidl) == 0
            && !pidl.is_null()
        {
            SHChangeNotify(SHCNE_UPDATEITEM, SHCNF_IDLIST, pidl, std::ptr::null());
            SHChangeNotify(SHCNE_UPDATEDIR, SHCNF_IDLIST, pidl, std::ptr::null());
            CoTaskMemFree(pidl);
        }
    }
}

fn unique_restore_path(original: &Path) -> PathBuf {
    if !original.exists() {
        return original.to_path_buf();
    }
    let parent = original.parent().unwrap_or_else(|| Path::new(""));
    let stem = original
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "restored".to_string());
    let ext = original
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();

    let first = parent.join(format!("{stem} (Restored){ext}"));
    if !first.exists() {
        return first;
    }
    for n in 2..10_000u32 {
        let cand = parent.join(format!("{stem} (Restored {n}){ext}"));
        if !cand.exists() {
            return cand;
        }
    }
    parent.join(format!("{stem}_restored{ext}"))
}

fn clear_readonly(path: &Path) {
    let w = to_wide_null(&path.to_string_lossy());
    unsafe {
        let _ = SetFileAttributesW(w.as_ptr(), FILE_ATTRIBUTE_NORMAL);
    }
}

fn force_remove_dir_all(dir: &Path) -> std::io::Result<()> {
    if let Ok(rd) = fs::read_dir(dir) {
        for entry in rd.flatten() {
            let p = entry.path();
            if p.is_dir() && !entry.file_type().map(|t| t.is_symlink()).unwrap_or(false) {
                let _ = force_remove_dir_all(&p);
            } else {
                clear_readonly(&p);
                let _ = fs::remove_file(&p);
            }
        }
    }
    clear_readonly(dir);
    fs::remove_dir(dir)
}

pub fn restore_items(items: &[RecycleItemMeta]) -> (usize, usize, Option<String>) {
    let mut restored = 0usize;
    let mut errors = 0usize;
    let mut last_err = None;

    for item in items {
        if let Some(parent) = item.original_path.parent() {
            if !parent.as_os_str().is_empty() && !parent.exists() {
                if let Err(e) = fs::create_dir_all(parent) {
                    errors += 1;
                    last_err = Some(format!("Create {}: {e}", parent.display()));
                    continue;
                }
            }
        }
        let dest = unique_restore_path(&item.original_path);
        match fs::rename(&item.data_path, &dest) {
            Ok(()) => {
                clear_readonly(&item.info_path);
                let _ = fs::remove_file(&item.info_path);
                restored += 1;
            }
            Err(e) => {
                errors += 1;
                last_err = Some(format!("Restore {}: {e}", item.display_name));
            }
        }
    }

    if restored > 0 {
        notify_recycle_bin_changed();
    }
    (restored, errors, last_err)
}

pub fn restore_most_recent_for_paths(orig_paths: &[PathBuf]) -> Result<usize, String> {
    let mut dummy = DirListing::with_capacity(64);
    let (metas, _) = scan_recycle_bin(&mut dummy)?;
    let mut to_restore: Vec<RecycleItemMeta> = Vec::new();
    let mut used_info: std::collections::HashSet<PathBuf> = std::collections::HashSet::new();

    for orig in orig_paths {
        let want = orig.to_string_lossy().to_ascii_lowercase();
        if let Some(best) = metas
            .iter()
            .filter(|m| {
                !used_info.contains(&m.info_path)
                    && m.original_path.to_string_lossy().to_ascii_lowercase() == want
            })
            .max_by_key(|m| m.deleted_ft)
        {
            used_info.insert(best.info_path.clone());
            to_restore.push(best.clone());
        }
    }

    if to_restore.is_empty() {
        return Err("Item(s) no longer found in Recycle Bin".to_string());
    }
    let (restored, errors, last_err) = restore_items(&to_restore);
    if errors > 0 {
        return Err(last_err.unwrap_or_else(|| format!("Restore failed ({errors} error(s))")));
    }
    Ok(restored)
}

pub fn delete_items_permanently(items: &[RecycleItemMeta]) -> (usize, usize, Option<String>) {
    let mut deleted = 0usize;
    let mut errors = 0usize;
    let mut last_err = None;

    for item in items {
        let data_res = if item.is_dir {
            fs::remove_dir_all(&item.data_path).or_else(|_| force_remove_dir_all(&item.data_path))
        } else {
            fs::remove_file(&item.data_path).or_else(|_| {
                clear_readonly(&item.data_path);
                fs::remove_file(&item.data_path)
            })
        };
        match data_res {
            Ok(()) => {
                clear_readonly(&item.info_path);
                let _ = fs::remove_file(&item.info_path);
                deleted += 1;
            }
            Err(e) => {
                errors += 1;
                last_err = Some(format!("Delete {}: {e}", item.display_name));
            }
        }
    }

    if deleted > 0 {
        notify_recycle_bin_changed();
    }
    (deleted, errors, last_err)
}

pub fn empty_recycle_bin(hwnd: *mut c_void) -> Result<bool, String> {
    const E_UNEXPECTED: i32 = -2147418113; // 0x8000FFFF (already empty)
    const HRESULT_CANCELLED: i32 = -2147023673; // 0x800704C7 (user cancelled dialog)

    let hr = unsafe { SHEmptyRecycleBinW(hwnd, std::ptr::null(), 0) };
    if hr == 0 {
        notify_recycle_bin_changed();
        Ok(true)
    } else if hr == 1 || hr == E_UNEXPECTED || hr == HRESULT_CANCELLED {
        Ok(false)
    } else {
        Err(format!("Empty Recycle Bin failed (HRESULT 0x{:08X})", hr as u32))
    }
}

pub fn run_recycle_self_test() -> (bool, String) {
    // 1. Validate $I v1 and v2 binary metadata parsing + path detection
    let sample_path = r"C:\Users\fastfm_test\Docs\report.pdf";
    let path_w: Vec<u16> = sample_path.encode_utf16().chain(std::iter::once(0)).collect();
    let mut v1 = Vec::new();
    v1.extend_from_slice(&1u64.to_le_bytes());
    v1.extend_from_slice(&1024u64.to_le_bytes());
    v1.extend_from_slice(&133_000_000_000_000_000i64.to_le_bytes());
    for c in &path_w {
        v1.extend_from_slice(&c.to_le_bytes());
    }
    let mut v2 = Vec::new();
    v2.extend_from_slice(&2u64.to_le_bytes());
    v2.extend_from_slice(&2048u64.to_le_bytes());
    v2.extend_from_slice(&133_500_000_000_000_000i64.to_le_bytes());
    v2.extend_from_slice(&(path_w.len() as u32).to_le_bytes());
    for c in &path_w {
        v2.extend_from_slice(&c.to_le_bytes());
    }
    if parse_info_bytes(&v1).map(|(s, _, p)| (s, p)) != Some((1024, PathBuf::from(sample_path))) {
        return (false, "$I v1 parse mismatch".into());
    }
    if parse_info_bytes(&v2).map(|(s, _, p)| (s, p)) != Some((2048, PathBuf::from(sample_path))) {
        return (false, "$I v2 parse mismatch".into());
    }
    if !is_recycle_bin_str(RECYCLE_BIN_PATH)
        || !is_recycle_bin_str("::{645FF040-5081-101B-9F08-00AA002F954E}")
        || is_recycle_bin_str(r"C:\Windows")
    {
        return (false, "recycle path detection failed".into());
    }

    // 2. Sandbox end-to-end test: scan_sid_dir, Original Location UTF-16, restore, permanent delete
    let tmp_root = std::env::temp_dir().join(format!("fastfm_t18_recycle_{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp_root);
    let sid_dir = tmp_root.join("sid");
    let orig_dir = tmp_root.join("orig");
    if let Err(e) = fs::create_dir_all(&sid_dir).and_then(|_| fs::create_dir_all(&orig_dir)) {
        return (false, format!("setup temp dir failed: {e}"));
    }

    let make_v2 = |orig_p: &Path, sz: u64, ft: i64| -> Vec<u8> {
        let w: Vec<u16> = orig_p
            .to_string_lossy()
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let mut out = Vec::with_capacity(28 + w.len() * 2);
        out.extend_from_slice(&2u64.to_le_bytes());
        out.extend_from_slice(&sz.to_le_bytes());
        out.extend_from_slice(&ft.to_le_bytes());
        out.extend_from_slice(&(w.len() as u32).to_le_bytes());
        for c in w {
            out.extend_from_slice(&c.to_le_bytes());
        }
        out
    };

    let restore_target = orig_dir.join("restored_doc.txt");
    let purge_target = orig_dir.join("purged_doc.txt");
    let payload = b"fastfm-recycle-v2-check";

    let write_res = fs::write(sid_dir.join("$RTEST01.txt"), payload)
        .and_then(|_| {
            fs::write(
                sid_dir.join("$ITEST01.txt"),
                make_v2(&restore_target, payload.len() as u64, 133_600_000_000_000_000),
            )
        })
        .and_then(|_| fs::write(sid_dir.join("$RTEST02.txt"), b"purge-me"))
        .and_then(|_| {
            fs::write(
                sid_dir.join("$ITEST02.txt"),
                make_v2(&purge_target, 8, 133_600_000_010_000_000),
            )
        });
    if let Err(e) = write_res {
        let _ = fs::remove_dir_all(&tmp_root);
        return (false, format!("write mock $I/$R failed: {e}"));
    }

    let mut listing = DirListing::with_capacity(64);
    let mut metas = Vec::new();
    let mut scanned = 0u64;
    scan_sid_dir(&sid_dir, &mut listing, &mut metas, &mut scanned);

    let orig_dir_expected = orig_dir.to_string_lossy().into_owned();
    let mut err_msg: Option<String> = None;
    if listing.len() != 2 || metas.len() != 2 {
        err_msg = Some(format!("expected 2 mock items, got listing={} metas={}", listing.len(), metas.len()));
    } else if metas
        .iter()
        .any(|m| String::from_utf16_lossy(&m.original_dir_utf16) != orig_dir_expected)
    {
        err_msg = Some("original_dir_utf16 mismatch".into());
    } else {
        let m_restore = metas.iter().find(|m| m.display_name == "restored_doc.txt").cloned();
        let m_purge = metas.iter().find(|m| m.display_name == "purged_doc.txt").cloned();
        match (m_restore, m_purge) {
            (Some(mr), Some(mp)) => {
                let (r_ok, r_err, r_msg) = restore_items(&[mr]);
                let restored_bytes = fs::read(&restore_target).ok();
                let (d_ok, d_err, d_msg) = delete_items_permanently(&[mp]);
                if r_ok != 1 || r_err != 0 || restored_bytes.as_deref() != Some(payload.as_slice()) {
                    err_msg = Some(format!("restore failed: ok={r_ok} err={r_err} msg={r_msg:?}"));
                } else if sid_dir.join("$ITEST01.txt").exists() || sid_dir.join("$RTEST01.txt").exists() {
                    err_msg = Some("restored $I/$R files still exist".into());
                } else if d_ok != 1 || d_err != 0 || sid_dir.join("$ITEST02.txt").exists() || sid_dir.join("$RTEST02.txt").exists() {
                    err_msg = Some(format!("permanent delete failed: ok={d_ok} err={d_err} msg={d_msg:?}"));
                }
            }
            _ => err_msg = Some("missing expected mock recycle entries".into()),
        }
    }
    let _ = fs::remove_dir_all(&tmp_root);
    if let Some(msg) = err_msg {
        return (false, msg);
    }

    // 3. Live multi-drive Recycle Bin scan & watch directory discovery
    let watch_dirs = recycle_bin_watch_dirs();
    let mut live_listing = DirListing::with_capacity(64);
    match scan_recycle_bin(&mut live_listing) {
        Ok((live_metas, _)) => {
            if live_listing.len() != live_metas.len() {
                (
                    false,
                    format!(
                        "live listing/meta mismatch ({} vs {})",
                        live_listing.len(),
                        live_metas.len()
                    ),
                )
            } else {
                (
                    true,
                    format!(
                        "$I v1/v2 + orig_dir + restore/purge ok | live: {} items across {} watch dirs",
                        live_metas.len(),
                        watch_dirs.len()
                    ),
                )
            }
        }
        Err(e) => (false, format!("live scan failed: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_info_v1_and_v2() {
        let path_w: Vec<u16> = "C:\\Users\\test\\report.pdf\0".encode_utf16().collect();

        let mut v1 = Vec::new();
        v1.extend_from_slice(&1u64.to_le_bytes());
        v1.extend_from_slice(&4096u64.to_le_bytes());
        v1.extend_from_slice(&133_000_000_000_000_000i64.to_le_bytes());
        for c in &path_w {
            v1.extend_from_slice(&c.to_le_bytes());
        }
        let (sz1, ft1, p1) = parse_info_bytes(&v1).expect("v1 parse");
        assert_eq!(sz1, 4096);
        assert_eq!(ft1, 133_000_000_000_000_000);
        assert_eq!(p1, PathBuf::from(r"C:\Users\test\report.pdf"));

        let mut v2 = Vec::new();
        v2.extend_from_slice(&2u64.to_le_bytes());
        v2.extend_from_slice(&8192u64.to_le_bytes());
        v2.extend_from_slice(&133_500_000_000_000_000i64.to_le_bytes());
        v2.extend_from_slice(&(path_w.len() as u32).to_le_bytes());
        for c in &path_w {
            v2.extend_from_slice(&c.to_le_bytes());
        }
        let (sz2, ft2, p2) = parse_info_bytes(&v2).expect("v2 parse");
        assert_eq!(sz2, 8192);
        assert_eq!(ft2, 133_500_000_000_000_000);
        assert_eq!(p2, PathBuf::from(r"C:\Users\test\report.pdf"));
    }

    #[test]
    fn test_recycle_path_detection() {
        assert!(is_recycle_bin_str("shell:RecycleBinFolder"));
        assert!(is_recycle_bin_str("::{645FF040-5081-101B-9F08-00AA002F954E}"));
        assert!(!is_recycle_bin_str(r"C:\Users\test"));
    }
}
