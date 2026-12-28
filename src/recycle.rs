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

        let name_u16: Vec<u16> = display_name.encode_utf16().collect();
        // Never set FILE_ATTRIBUTE_HIDDEN here so listing indices always match metas 1:1
        let attrs = if is_dir { FILE_ATTRIBUTE_DIRECTORY } else { 0 };
        listing.push(&name_u16, size, deleted_ft, attrs);
        metas.push(RecycleItemMeta {
            info_path,
            data_path,
            original_path,
            display_name,
            size,
            deleted_ft,
            is_dir,
        });
    }
}

pub fn scan_recycle_bin(listing: &mut DirListing) -> Result<(Vec<RecycleItemMeta>, u64), String> {
    listing.clear();
    let sid = current_user_sid_string();
    let mut metas = Vec::new();
    let mut scanned = 0u64;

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
                scan_sid_dir(&sid_dir, listing, &mut metas, &mut scanned);
            }
        } else if let Ok(rd) = fs::read_dir(&bin_root) {
            for sub in rd.flatten() {
                let p = sub.path();
                if p.is_dir() {
                    scan_sid_dir(&p, listing, &mut metas, &mut scanned);
                }
            }
        }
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
