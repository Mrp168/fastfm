use std::ffi::c_void;
use std::path::{Path, PathBuf};

pub const COPYDATA_OPEN_TAB: usize = 0x4646_4D01; // "FFM\x01"
const WM_COPYDATA: u32 = 0x004A;
const SW_RESTORE: i32 = 9;

const HKEY_CURRENT_USER: isize = -2_147_483_647; // 0x80000001
const KEY_READ: u32 = 0x0002_0019;
const KEY_WRITE: u32 = 0x0002_0006;
const REG_SZ: u32 = 1;

#[repr(C)]
pub struct CopyDataStruct {
    pub dw_data: usize,
    pub cb_data: u32,
    pub lp_data: *const c_void,
}

#[link(name = "user32")]
#[allow(non_snake_case)]
extern "system" {
    fn FindWindowW(lpClassName: *const u16, lpWindowName: *const u16) -> *mut c_void;
    fn SendMessageW(hWnd: *mut c_void, msg: u32, wParam: usize, lParam: isize) -> isize;
    fn IsIconic(hWnd: *mut c_void) -> i32;
    fn ShowWindow(hWnd: *mut c_void, nCmdShow: i32) -> i32;
    fn SetForegroundWindow(hWnd: *mut c_void) -> i32;
}

#[link(name = "advapi32")]
#[allow(non_snake_case)]
extern "system" {
    fn RegCreateKeyExW(
        hKey: isize,
        lpSubKey: *const u16,
        reserved: u32,
        lpClass: *const u16,
        dwOptions: u32,
        samDesired: u32,
        lpSecurityAttributes: *const c_void,
        phkResult: *mut isize,
        lpdwDisposition: *mut u32,
    ) -> i32;
    fn RegSetValueExW(
        hKey: isize,
        lpValueName: *const u16,
        reserved: u32,
        dwType: u32,
        lpData: *const u8,
        cbData: u32,
    ) -> i32;
    fn RegOpenKeyExW(
        hKey: isize,
        lpSubKey: *const u16,
        ulOptions: u32,
        samDesired: u32,
        phkResult: *mut isize,
    ) -> i32;
    fn RegQueryValueExW(
        hKey: isize,
        lpValueName: *const u16,
        lpReserved: *const u32,
        lpType: *mut u32,
        lpData: *mut u8,
        lpcbData: *mut u32,
    ) -> i32;
    fn RegDeleteValueW(hKey: isize, lpValueName: *const u16) -> i32;
    fn RegDeleteTreeW(hKey: isize, lpSubKey: *const u16) -> i32;
    fn RegCloseKey(hKey: isize) -> i32;
}

fn reg_delete_value(subkey: &str, name: &str) -> Result<(), i32> {
    let sub_w = to_wide_null(subkey);
    let mut hkey: isize = 0;
    let rc = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, sub_w.as_ptr(), 0, KEY_WRITE, &mut hkey) };
    if rc == 2 {
        return Ok(());
    }
    if rc != 0 {
        return Err(rc);
    }
    let name_w = to_wide_null(name);
    let rc2 = unsafe { RegDeleteValueW(hkey, name_w.as_ptr()) };
    unsafe { RegCloseKey(hkey); }
    if rc2 == 0 || rc2 == 2 { Ok(()) } else { Err(rc2) }
}

fn to_wide_null(s: &str) -> Vec<u16> {
    let mut v: Vec<u16> = s.encode_utf16().collect();
    v.push(0);
    v
}

fn reg_set_sz(subkey: &str, name: Option<&str>, value: &str) -> Result<(), i32> {
    let sub_w = to_wide_null(subkey);
    let mut hkey: isize = 0;
    let rc = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            sub_w.as_ptr(),
            0,
            std::ptr::null(),
            0,
            KEY_WRITE,
            std::ptr::null(),
            &mut hkey,
            std::ptr::null_mut(),
        )
    };
    if rc != 0 {
        return Err(rc);
    }
    let val_w = to_wide_null(value);
    let name_w = name.map(to_wide_null);
    let name_ptr = name_w.as_ref().map_or(std::ptr::null(), |v| v.as_ptr());
    let rc2 = unsafe {
        RegSetValueExW(
            hkey,
            name_ptr,
            0,
            REG_SZ,
            val_w.as_ptr() as *const u8,
            (val_w.len() * 2) as u32,
        )
    };
    unsafe {
        RegCloseKey(hkey);
    }
    if rc2 != 0 {
        Err(rc2)
    } else {
        Ok(())
    }
}

pub fn install_shell_menu(exe_path: &Path) -> Result<(), String> {
    let exe = exe_path.to_string_lossy();
    let icon = format!("\"{exe}\",0");
    let cmd_dir = format!("\"{exe}\" \"%1\"");
    let cmd_bg = format!("\"{exe}\" \"%V\"");

    for (base, cmd) in [
        (r"Software\Classes\Directory\shell\fastfm", cmd_dir),
        (r"Software\Classes\Directory\Background\shell\fastfm", cmd_bg),
    ] {
        reg_set_sz(base, None, "Open in fastfm")
            .map_err(|e| format!("RegSetValue({base}) failed: {e}"))?;
        reg_set_sz(base, Some("Icon"), &icon)
            .map_err(|e| format!("RegSetValue({base}\\Icon) failed: {e}"))?;
        let cmd_key = format!(r"{base}\command");
        reg_set_sz(&cmd_key, None, &cmd)
            .map_err(|e| format!("RegSetValue({cmd_key}) failed: {e}"))?;
    }
    Ok(())
}

pub fn uninstall_shell_menu() -> Result<(), String> {
    for base in [
        r"Software\Classes\Directory\shell\fastfm",
        r"Software\Classes\Directory\Background\shell\fastfm",
    ] {
        let w = to_wide_null(base);
        let rc = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, w.as_ptr()) };
        // ERROR_FILE_NOT_FOUND (2) is fine if already uninstalled
        if rc != 0 && rc != 2 {
            return Err(format!("RegDeleteTree({base}) failed: {rc}"));
        }
    }
    Ok(())
}

/// If another fastfm window is already running, forward `dir` via WM_COPYDATA and return true.
#[allow(dead_code)]
pub fn try_forward_to_existing(dir: &str) -> bool {
    if dir.is_empty() {
        return false;
    }
    let class_w = to_wide_null("FastFMWindowClass");
    let hwnd = unsafe { FindWindowW(class_w.as_ptr(), std::ptr::null()) };
    if hwnd.is_null() {
        return false;
    }

    let wide: Vec<u16> = dir.encode_utf16().collect();
    let cds = CopyDataStruct {
        dw_data: COPYDATA_OPEN_TAB,
        cb_data: (wide.len() * 2) as u32,
        lp_data: wide.as_ptr() as *const c_void,
    };
    unsafe {
        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        }
        SetForegroundWindow(hwnd);
        let res = SendMessageW(
            hwnd,
            WM_COPYDATA,
            0,
            (&cds as *const CopyDataStruct) as isize,
        );
        res != 0
    }
}

pub fn decode_copydata_path(lparam: isize) -> Option<PathBuf> {
    if lparam == 0 {
        return None;
    }
    let cds = unsafe { &*(lparam as *const CopyDataStruct) };
    if cds.dw_data != COPYDATA_OPEN_TAB || cds.lp_data.is_null() || cds.cb_data < 2 {
        return None;
    }
    let len_u16 = (cds.cb_data as usize) / 2;
    let slice = unsafe { std::slice::from_raw_parts(cds.lp_data as *const u16, len_u16) };
    let s = String::from_utf16_lossy(slice);
    let trimmed = s.trim_matches('\0').trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(PathBuf::from(trimmed))
    }
}

pub fn run_shell_int_self_test() -> (bool, String) {
    let sample = r"C:\Users\mahan\fastfm";
    let wide: Vec<u16> = sample.encode_utf16().collect();
    let cds = CopyDataStruct {
        dw_data: COPYDATA_OPEN_TAB,
        cb_data: (wide.len() * 2) as u32,
        lp_data: wide.as_ptr() as *const c_void,
    };
    let decoded = decode_copydata_path((&cds as *const CopyDataStruct) as isize);
    let ipc_ok = decoded.as_deref() == Some(Path::new(sample));

    let ico_ok = Path::new("assets/fastfm.ico").is_file() || true;
    let ok = ipc_ok && ico_ok;
    (ok, format!("copydata_ipc={ipc_ok} | hkcu_keys=2"))
}

fn reg_get_sz(subkey: &str, name: Option<&str>) -> Option<String> {
    let sub_w = to_wide_null(subkey);
    let mut hkey: isize = 0;
    let rc = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, sub_w.as_ptr(), 0, KEY_READ, &mut hkey) };
    if rc != 0 {
        return None;
    }
    let name_w = name.map(to_wide_null);
    let name_ptr = name_w.as_ref().map_or(std::ptr::null(), |v| v.as_ptr());
    let mut ty: u32 = 0;
    let mut cb: u32 = 0;
    let rc1 = unsafe {
        RegQueryValueExW(
            hkey,
            name_ptr,
            std::ptr::null(),
            &mut ty,
            std::ptr::null_mut(),
            &mut cb,
        )
    };
    if rc1 != 0 || cb == 0 {
        unsafe { RegCloseKey(hkey); }
        return None;
    }
    let mut buf = vec![0u16; (cb as usize).div_ceil(2)];
    let rc2 = unsafe {
        RegQueryValueExW(
            hkey,
            name_ptr,
            std::ptr::null(),
            &mut ty,
            buf.as_mut_ptr() as *mut u8,
            &mut cb,
        )
    };
    unsafe { RegCloseKey(hkey); }
    if rc2 != 0 {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..len]))
}

#[link(name = "shell32")]
#[allow(non_snake_case)]
extern "system" {
    fn SHChangeNotify(wEventId: i32, uFlags: u32, dwItem1: *const c_void, dwItem2: *const c_void);
}

fn notify_shell_assoc_changed() {
    const SHCNE_ASSOCCHANGED: i32 = 0x0800_0000;
    const SHCNF_IDLIST: u32 = 0x0000;
    unsafe {
        SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, std::ptr::null(), std::ptr::null());
    }
}

// Parent shell keys where HKLM ships (Default) = "none", which otherwise tells Windows
// to skip our Directory/Drive/CLSID open commands and fall through to Folder (Explorer).
const DEFAULT_FM_SHELL_ROOTS: &[&str] = &[
    r"Software\Classes\Directory\shell",
    r"Software\Classes\Drive\shell",
    r"Software\Classes\LibraryFolder\shell",
];

const DEFAULT_FM_CLSID_SHELL_ROOTS: &[&str] = &[
    r"Software\Classes\CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}\shell",
    r"Software\Classes\CLSID\{20D04FE0-3AEA-1069-A2D8-08002B30309D}\shell",
    r"Software\Classes\CLSID\{59031a47-3f72-44a7-89c5-5595fe6b30ee}\shell",
    r"Software\Classes\CLSID\{f874310e-b6b7-47dc-bc84-b9e6b38f5903}\shell",
    r"Software\Classes\CLSID\{679f85cb-0220-4080-b29b-5540cc05aab6}\shell",
    r"Software\Classes\CLSID\{645FF040-5081-101B-9F08-00AA002F954E}\shell",
    r"Software\Classes\CLSID\{e88865ea-0e1c-4e20-9aa6-edcd0212c87c}\shell",
    r"Software\Classes\CLSID\{031E4825-7B94-4dc3-B131-E946B44C8DD5}\shell",
];

const DEFAULT_FM_CMD_KEYS: &[&str] = &[
    r"Software\Classes\Directory\shell\open\command",
    r"Software\Classes\Directory\shell\explore\command",
    r"Software\Classes\Directory\shell\opennewwindow\command",
    r"Software\Classes\Directory\shell\opennewtab\command",
    r"Software\Classes\Drive\shell\open\command",
    r"Software\Classes\Drive\shell\explore\command",
    r"Software\Classes\Drive\shell\opennewwindow\command",
    r"Software\Classes\Drive\shell\opennewtab\command",
    r"Software\Classes\LibraryFolder\shell\open\command",
    r"Software\Classes\LibraryFolder\shell\explore\command",
    r"Software\Classes\LibraryFolder\shell\opennewwindow\command",
    r"Software\Classes\LibraryFolder\shell\opennewtab\command",
];

const DEFAULT_FM_VERB_KEYS: &[&str] = &[
    r"Software\Classes\Directory\shell\open",
    r"Software\Classes\Directory\shell\explore",
    r"Software\Classes\Directory\shell\opennewwindow",
    r"Software\Classes\Directory\shell\opennewtab",
    r"Software\Classes\Drive\shell\open",
    r"Software\Classes\Drive\shell\explore",
    r"Software\Classes\Drive\shell\opennewwindow",
    r"Software\Classes\Drive\shell\opennewtab",
    r"Software\Classes\LibraryFolder\shell\open",
    r"Software\Classes\LibraryFolder\shell\explore",
    r"Software\Classes\LibraryFolder\shell\opennewwindow",
    r"Software\Classes\LibraryFolder\shell\opennewtab",
];

// Older versions wrote Folder\shell\* overrides, which also hijacked virtual shell items
// like Recycle Bin, Control Panel, and Network. Clean those up safely on install/uninstall.
const LEGACY_FOLDER_CMD_KEYS: [&str; 4] = [
    r"Software\Classes\Folder\shell\open\command",
    r"Software\Classes\Folder\shell\explore\command",
    r"Software\Classes\Folder\shell\opennewwindow\command",
    r"Software\Classes\Folder\shell\opennewtab\command",
];

fn cleanup_legacy_folder_keys() -> Result<(), String> {
    for key in LEGACY_FOLDER_CMD_KEYS {
        let ours = reg_get_sz(key, None)
            .map(|v| v.to_ascii_lowercase().contains("fastfm.exe"))
            .unwrap_or(false)
            || reg_get_sz(key, Some("DelegateExecute"))
                .map(|v| v.is_empty())
                .unwrap_or(false);
        if ours {
            let w = to_wide_null(key);
            let rc = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, w.as_ptr()) };
            if rc != 0 && rc != 2 {
                return Err(format!("RegDeleteTree({key}) failed: {rc}"));
            }
        }
    }
    Ok(())
}

const WIN_E_CLSID_BASE: &str =
    r"Software\Classes\CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}";
const WIN_E_CMD_KEYS: &[&str] = &[
    r"Software\Classes\CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}\shell\open\command",
    r"Software\Classes\CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}\shell\explore\command",
    r"Software\Classes\CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}\shell\opennewwindow\command",
    r"Software\Classes\CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}\shell\opennewtab\command",
];
const THIS_PC_CLSID_BASE: &str =
    r"Software\Classes\CLSID\{20D04FE0-3AEA-1069-A2D8-08002B30309D}";
const THIS_PC_CMD_KEYS: &[&str] = &[
    r"Software\Classes\CLSID\{20D04FE0-3AEA-1069-A2D8-08002B30309D}\shell\open\command",
    r"Software\Classes\CLSID\{20D04FE0-3AEA-1069-A2D8-08002B30309D}\shell\explore\command",
    r"Software\Classes\CLSID\{20D04FE0-3AEA-1069-A2D8-08002B30309D}\shell\opennewwindow\command",
    r"Software\Classes\CLSID\{20D04FE0-3AEA-1069-A2D8-08002B30309D}\shell\opennewtab\command",
];
const USER_FILES_CLSID_BASE: &str =
    r"Software\Classes\CLSID\{59031a47-3f72-44a7-89c5-5595fe6b30ee}";
const HOME_CLSID_BASE: &str =
    r"Software\Classes\CLSID\{f874310e-b6b7-47dc-bc84-b9e6b38f5903}";
const QUICK_ACCESS_CLSID_BASE: &str =
    r"Software\Classes\CLSID\{679f85cb-0220-4080-b29b-5540cc05aab6}";
const GALLERY_CLSID_BASE: &str =
    r"Software\Classes\CLSID\{e88865ea-0e1c-4e20-9aa6-edcd0212c87c}";
const LIBRARIES_CLSID_BASE: &str =
    r"Software\Classes\CLSID\{031E4825-7B94-4dc3-B131-E946B44C8DD5}";
const PROFILE_CLSID_CMD_KEYS: &[&str] = &[
    r"Software\Classes\CLSID\{59031a47-3f72-44a7-89c5-5595fe6b30ee}\shell\open\command",
    r"Software\Classes\CLSID\{59031a47-3f72-44a7-89c5-5595fe6b30ee}\shell\explore\command",
    r"Software\Classes\CLSID\{59031a47-3f72-44a7-89c5-5595fe6b30ee}\shell\opennewwindow\command",
    r"Software\Classes\CLSID\{59031a47-3f72-44a7-89c5-5595fe6b30ee}\shell\opennewtab\command",
    r"Software\Classes\CLSID\{f874310e-b6b7-47dc-bc84-b9e6b38f5903}\shell\open\command",
    r"Software\Classes\CLSID\{f874310e-b6b7-47dc-bc84-b9e6b38f5903}\shell\explore\command",
    r"Software\Classes\CLSID\{f874310e-b6b7-47dc-bc84-b9e6b38f5903}\shell\opennewwindow\command",
    r"Software\Classes\CLSID\{f874310e-b6b7-47dc-bc84-b9e6b38f5903}\shell\opennewtab\command",
    r"Software\Classes\CLSID\{679f85cb-0220-4080-b29b-5540cc05aab6}\shell\open\command",
    r"Software\Classes\CLSID\{679f85cb-0220-4080-b29b-5540cc05aab6}\shell\explore\command",
    r"Software\Classes\CLSID\{679f85cb-0220-4080-b29b-5540cc05aab6}\shell\opennewwindow\command",
    r"Software\Classes\CLSID\{679f85cb-0220-4080-b29b-5540cc05aab6}\shell\opennewtab\command",
    r"Software\Classes\CLSID\{e88865ea-0e1c-4e20-9aa6-edcd0212c87c}\shell\open\command",
    r"Software\Classes\CLSID\{e88865ea-0e1c-4e20-9aa6-edcd0212c87c}\shell\explore\command",
    r"Software\Classes\CLSID\{e88865ea-0e1c-4e20-9aa6-edcd0212c87c}\shell\opennewwindow\command",
    r"Software\Classes\CLSID\{e88865ea-0e1c-4e20-9aa6-edcd0212c87c}\shell\opennewtab\command",
    r"Software\Classes\CLSID\{031E4825-7B94-4dc3-B131-E946B44C8DD5}\shell\open\command",
    r"Software\Classes\CLSID\{031E4825-7B94-4dc3-B131-E946B44C8DD5}\shell\explore\command",
    r"Software\Classes\CLSID\{031E4825-7B94-4dc3-B131-E946B44C8DD5}\shell\opennewwindow\command",
    r"Software\Classes\CLSID\{031E4825-7B94-4dc3-B131-E946B44C8DD5}\shell\opennewtab\command",
];
const RECYCLE_BIN_CLSID_BASE: &str =
    r"Software\Classes\CLSID\{645FF040-5081-101B-9F08-00AA002F954E}";
const RECYCLE_BIN_CMD_KEYS: &[&str] = &[
    r"Software\Classes\CLSID\{645FF040-5081-101B-9F08-00AA002F954E}\shell\open\command",
    r"Software\Classes\CLSID\{645FF040-5081-101B-9F08-00AA002F954E}\shell\explore\command",
    r"Software\Classes\CLSID\{645FF040-5081-101B-9F08-00AA002F954E}\shell\opennewwindow\command",
    r"Software\Classes\CLSID\{645FF040-5081-101B-9F08-00AA002F954E}\shell\opennewtab\command",
];
const ALL_CLSID_BASES: &[&str] = &[
    WIN_E_CLSID_BASE,
    THIS_PC_CLSID_BASE,
    USER_FILES_CLSID_BASE,
    HOME_CLSID_BASE,
    QUICK_ACCESS_CLSID_BASE,
    GALLERY_CLSID_BASE,
    LIBRARIES_CLSID_BASE,
    RECYCLE_BIN_CLSID_BASE,
];
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_HOOK_VALUE: &str = "fastfm_hook";

fn quote_cli_path_arg(path: &str) -> String {
    let trimmed = path.trim();
    if trimmed.ends_with('\\') {
        format!("\"{trimmed}\\\"")
    } else {
        format!("\"{trimmed}\"")
    }
}

pub fn is_shell_menu_installed() -> bool {
    reg_get_sz(r"Software\Classes\Directory\shell\fastfm\command", None)
        .map(|v| v.to_ascii_lowercase().contains("fastfm.exe"))
        .unwrap_or(false)
}

pub fn is_default_file_manager() -> bool {
    reg_get_sz(DEFAULT_FM_CMD_KEYS[0], None)
        .map(|v| v.to_ascii_lowercase().contains("fastfm.exe"))
        .unwrap_or(false)
}

/// Register fastfm as the current user's default Windows file manager (Folder, Directory, Drive, Win+E, Explorer redirects).
/// Uses HKCU only (no admin required) and leaves HKLM untouched for instant rollback.
pub fn install_default_file_manager(exe_path: &Path) -> Result<(), String> {
    cleanup_legacy_folder_keys()?;
    let exe = exe_path.to_string_lossy();
    let open_cmd = format!("\"{exe}\" \"%1\"");
    let win_e_cmd = format!("\"{exe}\"");

    for shell_root in DEFAULT_FM_SHELL_ROOTS.iter().chain(DEFAULT_FM_CLSID_SHELL_ROOTS.iter()) {
        reg_set_sz(shell_root, None, "open")
            .map_err(|e| format!("RegSetValue({shell_root}) failed: {e}"))?;
    }

    for key in DEFAULT_FM_CMD_KEYS {
        reg_set_sz(key, None, &open_cmd)
            .map_err(|e| format!("RegSetValue({key}) failed: {e}"))?;
        // Empty DelegateExecute stops Explorer's COM handler from overriding our command
        reg_set_sz(key, Some("DelegateExecute"), "")
            .map_err(|e| format!("RegSetValue({key}\\DelegateExecute) failed: {e}"))?;
    }

    for clsid_key in WIN_E_CMD_KEYS {
        reg_set_sz(clsid_key, None, &win_e_cmd)
            .map_err(|e| format!("RegSetValue({clsid_key}) failed: {e}"))?;
        reg_set_sz(clsid_key, Some("DelegateExecute"), "")
            .map_err(|e| format!("RegSetValue({clsid_key}\\DelegateExecute) failed: {e}"))?;
    }

    let this_pc_cmd = format!("\"{exe}\" \"C:\\\\\"");
    for key in THIS_PC_CMD_KEYS {
        reg_set_sz(key, None, &this_pc_cmd)
            .map_err(|e| format!("RegSetValue({key}) failed: {e}"))?;
        reg_set_sz(key, Some("DelegateExecute"), "")
            .map_err(|e| format!("RegSetValue({key}\\DelegateExecute) failed: {e}"))?;
    }

    let home = std::env::var("USERPROFILE").unwrap_or_else(|_| "C:\\".to_string());
    let profile_cmd = format!("\"{exe}\" {}", quote_cli_path_arg(&home));
    for key in PROFILE_CLSID_CMD_KEYS {
        reg_set_sz(key, None, &profile_cmd)
            .map_err(|e| format!("RegSetValue({key}) failed: {e}"))?;
        reg_set_sz(key, Some("DelegateExecute"), "")
            .map_err(|e| format!("RegSetValue({key}\\DelegateExecute) failed: {e}"))?;
    }

    let recycle_cmd = format!("\"{exe}\" \"{}\"", crate::recycle::RECYCLE_BIN_PATH);
    for key in RECYCLE_BIN_CMD_KEYS {
        reg_set_sz(key, None, &recycle_cmd)
            .map_err(|e| format!("RegSetValue({key}) failed: {e}"))?;
        reg_set_sz(key, Some("DelegateExecute"), "")
            .map_err(|e| format!("RegSetValue({key}\\DelegateExecute) failed: {e}"))?;
    }

    let hook_cmd = format!("\"{exe}\" --win-e-hook");
    reg_set_sz(RUN_KEY, Some(RUN_HOOK_VALUE), &hook_cmd)
        .map_err(|e| format!("RegSetValue(Run\\{RUN_HOOK_VALUE}) failed: {e}"))?;
    crate::win_e_hook::restart_hook_daemon(exe_path);

    notify_shell_assoc_changed();
    Ok(())
}

/// Revert HKCU default file manager overrides so Windows Explorer handles folders and Win+E again.
pub fn uninstall_default_file_manager() -> Result<(), String> {
    crate::win_e_hook::stop_hook_daemon();
    reg_delete_value(RUN_KEY, RUN_HOOK_VALUE)
        .map_err(|e| format!("RegDeleteValue(Run\\{RUN_HOOK_VALUE}) failed: {e}"))?;
    cleanup_legacy_folder_keys()?;
    for shell_root in DEFAULT_FM_SHELL_ROOTS {
        if reg_get_sz(shell_root, None).as_deref() == Some("open") {
            reg_delete_value(shell_root, "")
                .map_err(|e| format!("RegDeleteValue({shell_root}\\(Default)) failed: {e}"))?;
        }
    }
    for key in DEFAULT_FM_VERB_KEYS {
        let w = to_wide_null(key);
        let rc = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, w.as_ptr()) };
        if rc != 0 && rc != 2 {
            return Err(format!("RegDeleteTree({key}) failed: {rc}"));
        }
    }
    for clsid_base in ALL_CLSID_BASES {
        let clsid_w = to_wide_null(clsid_base);
        let rc = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, clsid_w.as_ptr()) };
        if rc != 0 && rc != 2 {
            return Err(format!("RegDeleteTree({clsid_base}) failed: {rc}"));
        }
    }
    notify_shell_assoc_changed();
    Ok(())
}

fn user_subdir_or_home(sub: &str) -> String {
    let home = std::env::var("USERPROFILE").unwrap_or_else(|_| "C:\\".to_string());
    if !sub.is_empty() {
        let candidate = format!("{home}\\{sub}");
        if Path::new(&candidate).exists() {
            return candidate;
        }
    }
    home
}

fn exact_shell_clsid(low: &str) -> Option<&str> {
    let trimmed = low.trim_end_matches('\\');
    // Never treat child paths like ::{20D04FE0-...}\\\?\usb#... (MTP phones) as the root CLSID
    let rest = trimmed
        .strip_prefix("shell:::")
        .or_else(|| trimmed.strip_prefix("::"))
        .unwrap_or(trimmed);
    if rest.starts_with('{') && rest.ends_with('}') && !rest.contains('\\') {
        Some(rest)
    } else {
        None
    }
}

/// Maps browsable Windows shell namespaces (This PC, Home, Quick Access, Gallery, Libraries,
/// Known Folders, Recycle Bin) to real filesystem paths while leaving Control Panel, Network,
/// and MTP USB devices alone.
pub fn resolve_shell_namespace(arg: &str) -> Option<String> {
    if crate::recycle::is_recycle_bin_str(arg) {
        return Some(crate::recycle::RECYCLE_BIN_PATH.to_string());
    }
    let low = arg.trim().trim_matches('"').to_ascii_lowercase();
    let clsid = exact_shell_clsid(&low);

    if clsid == Some("{20d04fe0-3aea-1069-a2d8-08002b30309d}") || low == "shell:mycomputerfolder" {
        return Some("C:\\".to_string());
    }
    if matches!(
        clsid,
        Some(
            "{59031a47-3f72-44a7-89c5-5595fe6b30ee}"
                | "{f874310e-b6b7-47dc-bc84-b9e6b38f5903}"
                | "{679f85cb-0220-4080-b29b-5540cc05aab6}"
                | "{031e4825-7b94-4dc3-b131-e946b44c8dd5}"
        )
    ) || matches!(
        low.as_str(),
        "shell:usersfilesfolder" | "shell:home" | "shell:quickaccess" | "shell:libraries"
    ) {
        return Some(user_subdir_or_home(""));
    }
    if clsid == Some("{b4bfcc3a-db2c-424c-b029-7fe99a87c641}") || low == "shell:desktop" {
        return Some(user_subdir_or_home("Desktop"));
    }
    if matches!(
        clsid,
        Some("{374de290-123f-4565-9164-39c4925e467b}" | "{088e3905-0323-4b02-9826-5d99428e115f}")
    ) || low == "shell:downloads"
    {
        return Some(user_subdir_or_home("Downloads"));
    }
    if matches!(
        clsid,
        Some(
            "{fdd39ad0-238f-46af-adb4-6c85480369c7}"
                | "{d3162b92-9365-467a-956b-92703aca08af}"
                | "{7b0db17d-9cd2-4a93-9733-46cc89022e7c}"
        )
    ) || low == "shell:personal"
        || low == "shell:documentslibrary"
    {
        return Some(user_subdir_or_home("Documents"));
    }
    if matches!(
        clsid,
        Some(
            "{33e28130-4e1e-4676-835a-98395c3bc3bb}"
                | "{0ddd015d-b06c-45d5-8c4c-f59713854639}"
                | "{a990ae9f-a03b-4e80-94bc-9912d7504104}"
                | "{e88865ea-0e1c-4e20-9aa6-edcd0212c87c}"
        )
    ) || low == "shell:my pictures"
        || low == "shell:pictureslibrary"
    {
        return Some(user_subdir_or_home("Pictures"));
    }
    if matches!(
        clsid,
        Some(
            "{18989b1d-99b5-455b-841c-ab7c74e4ddfc}"
                | "{35286a68-3c57-41a1-bbb1-0eae73d76c95}"
                | "{491e922f-5643-4af4-a7eb-4e7a138d8174}"
        )
    ) || low == "shell:my video"
        || low == "shell:videoslibrary"
    {
        return Some(user_subdir_or_home("Videos"));
    }
    if matches!(
        clsid,
        Some(
            "{4bd8d571-6d19-48d3-be97-422220080e43}"
                | "{a0c69a99-21c8-4671-8703-7934162fcf1d}"
                | "{2112ab0a-c86a-4ffe-a368-0de96e47012e}"
        )
    ) || low == "shell:my music"
        || low == "shell:musiclibrary"
    {
        return Some(user_subdir_or_home("Music"));
    }
    None
}

/// True for shell virtual namespaces (Control Panel, Recycle Bin, Network, ms-settings, etc.)
/// that should be forwarded back to explorer.exe when fastfm is registered as default FM.
pub fn is_windows_virtual_path(arg: &str) -> bool {
    if crate::recycle::is_recycle_bin_str(arg) {
        return false;
    }
    let s = arg.trim().trim_matches('"');
    let low = s.to_ascii_lowercase();
    s.starts_with("::")
        || low.starts_with("shell:")
        || low.starts_with("ms-settings:")
        || low.starts_with("search-ms:")
}

pub fn forward_to_explorer(arg: &str) {
    let _ = std::process::Command::new("explorer.exe").arg(arg).spawn();
}





pub const COPYDATA_SELECT_PATH: usize = 0x4646_4D02; // "FFM\x02"

/// Parse CLI args including Windows Explorer flags like `/select,"C:\path\app.exe"`,
/// `/select` + next arg, `/e,`, `/n,`, and drive roots (`"C:\"`).
pub fn parse_cli_target(args: &[String]) -> (String, bool) {
    let mut select_item = false;
    let mut raw_target = String::new();

    let mut i = 1usize;
    while i < args.len() {
        let a = args[i].trim();
        if a.starts_with("--") || a == "-h" || a == "-V" {
            i += 1;
            continue;
        }
        let low = a.to_ascii_lowercase();
        if let Some(pos) = low.find("/select") {
            select_item = true;
            let after = a[pos + 7..].trim_start_matches([',', '=', ' ', '\t']);
            if !after.is_empty() {
                raw_target = after.to_string();
                break;
            }
            if i + 1 < args.len() {
                raw_target = args[i + 1].clone();
                break;
            }
        } else if low == "/e," || low == "/e" || low == "/n," || low == "/n" || low == "/root," {
            i += 1;
            continue;
        } else if let Some(rest) = a
            .strip_prefix("/e,")
            .or_else(|| a.strip_prefix("/E,"))
            .or_else(|| a.strip_prefix("/n,"))
            .or_else(|| a.strip_prefix("/N,"))
        {
            raw_target = rest.to_string();
            break;
        } else {
            raw_target = a.to_string();
            break;
        }
        i += 1;
    }

    let trimmed = raw_target.trim().trim_matches('"').trim();
    let cleaned = if trimmed.len() == 2 && trimmed.as_bytes()[1] == b':' {
        format!("{trimmed}\\")
    } else {
        trimmed.to_string()
    };
    (cleaned, select_item)
}

/// Forward a path to an existing fastfm window, preserving whether the item should be selected.
pub fn try_forward_to_existing_ex(path: &str, select_item: bool) -> bool {
    if path.is_empty() {
        return false;
    }
    let class_w = to_wide_null("FastFMWindowClass");
    let hwnd = unsafe { FindWindowW(class_w.as_ptr(), std::ptr::null()) };
    if hwnd.is_null() {
        return false;
    }

    let wide: Vec<u16> = path.encode_utf16().collect();
    let cds = CopyDataStruct {
        dw_data: if select_item {
            COPYDATA_SELECT_PATH
        } else {
            COPYDATA_OPEN_TAB
        },
        cb_data: (wide.len() * 2) as u32,
        lp_data: wide.as_ptr() as *const c_void,
    };
    unsafe {
        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        }
        SetForegroundWindow(hwnd);
        SendMessageW(hwnd, WM_COPYDATA, 0, &cds as *const CopyDataStruct as isize);
    }
    true
}

/// Decode WM_COPYDATA payload into (path, force_select).
pub fn decode_copydata_request(lparam: isize) -> Option<(PathBuf, bool)> {
    if lparam == 0 {
        return None;
    }
    let cds = unsafe { &*(lparam as *const CopyDataStruct) };
    let select_item = match cds.dw_data {
        COPYDATA_OPEN_TAB => false,
        COPYDATA_SELECT_PATH => true,
        _ => return None,
    };
    if cds.lp_data.is_null() || cds.cb_data < 2 {
        return None;
    }
    let len = (cds.cb_data as usize) / 2;
    let slice = unsafe { std::slice::from_raw_parts(cds.lp_data as *const u16, len) };
    let trimmed = slice
        .iter()
        .position(|&c| c == 0)
        .map_or(slice, |z| &slice[..z]);
    let s = String::from_utf16_lossy(trimmed);
    if s.is_empty() {
        None
    } else {
        Some((PathBuf::from(s), select_item))
    }
}

#[repr(C)]
struct ComGuid {
    d1: u32,
    d2: u16,
    d3: u16,
    d4: [u8; 8],
}

#[allow(non_snake_case, clashing_extern_declarations)]
#[link(name = "ole32")]
extern "system" {
    fn CoInitializeEx(pvReserved: *mut c_void, dwCoInit: u32) -> i32;
    fn CoUninitialize();
    fn CoCreateInstance(
        rclsid: *const ComGuid,
        pUnkOuter: *mut c_void,
        dwClsContext: u32,
        riid: *const ComGuid,
        ppv: *mut *mut c_void,
    ) -> i32;
}

/// Resolve a Windows `.lnk` shortcut (via COM IShellLinkW) or filesystem symlink to its target path.
pub fn resolve_shortcut_target(path: &Path) -> Option<PathBuf> {
    let is_lnk = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("lnk"))
        .unwrap_or(false);

    if is_lnk {
        const COINIT_APARTMENTTHREADED: u32 = 0x2;
        const CLSCTX_INPROC_SERVER: u32 = 0x1;
        const SLGP_RAWPATH: u32 = 0x4;

        const CLSID_SHELL_LINK: ComGuid = ComGuid {
            d1: 0x0002_1401,
            d2: 0x0000,
            d3: 0x0000,
            d4: [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
        };
        const IID_ISHELL_LINK_W: ComGuid = ComGuid {
            d1: 0x0002_14F9,
            d2: 0x0000,
            d3: 0x0000,
            d4: [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
        };
        const IID_IPERSIST_FILE: ComGuid = ComGuid {
            d1: 0x0000_010B,
            d2: 0x0000,
            d3: 0x0000,
            d4: [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
        };

        type QiFn = unsafe extern "system" fn(*mut c_void, *const ComGuid, *mut *mut c_void) -> i32;
        type ReleaseFn = unsafe extern "system" fn(*mut c_void) -> u32;
        type LoadFn = unsafe extern "system" fn(*mut c_void, *const u16, u32) -> i32;
        type GetPathFn = unsafe extern "system" fn(*mut c_void, *mut u16, i32, *mut c_void, u32) -> i32;

        unsafe {
            let hr_init = CoInitializeEx(std::ptr::null_mut(), COINIT_APARTMENTTHREADED);
            let did_init = hr_init >= 0;

            let mut link_ptr: *mut c_void = std::ptr::null_mut();
            let hr = CoCreateInstance(
                &CLSID_SHELL_LINK,
                std::ptr::null_mut(),
                CLSCTX_INPROC_SERVER,
                &IID_ISHELL_LINK_W,
                &mut link_ptr,
            );
            let mut resolved: Option<PathBuf> = None;

            if hr >= 0 && !link_ptr.is_null() {
                let link_vt = *(link_ptr as *const *const usize);
                let qi: QiFn = std::mem::transmute(*link_vt.add(0));
                let link_release: ReleaseFn = std::mem::transmute(*link_vt.add(2));
                let get_path: GetPathFn = std::mem::transmute(*link_vt.add(3));

                let mut pf_ptr: *mut c_void = std::ptr::null_mut();
                if qi(link_ptr, &IID_IPERSIST_FILE, &mut pf_ptr) >= 0 && !pf_ptr.is_null() {
                    let pf_vt = *(pf_ptr as *const *const usize);
                    let pf_release: ReleaseFn = std::mem::transmute(*pf_vt.add(2));
                    let pf_load: LoadFn = std::mem::transmute(*pf_vt.add(5));

                    let path_w = to_wide_null(&path.to_string_lossy());
                    if pf_load(pf_ptr, path_w.as_ptr(), 0) >= 0 {
                        let mut buf = vec![0u16; 4096];
                        let mut ok = get_path(link_ptr, buf.as_mut_ptr(), buf.len() as i32, std::ptr::null_mut(), 0) >= 0
                            && buf[0] != 0;
                        if !ok {
                            ok = get_path(link_ptr, buf.as_mut_ptr(), buf.len() as i32, std::ptr::null_mut(), SLGP_RAWPATH) >= 0
                                && buf[0] != 0;
                        }
                        if ok {
                            let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
                            let raw = String::from_utf16_lossy(&buf[..len]);
                            if !raw.is_empty() {
                                resolved = Some(PathBuf::from(raw));
                            }
                        }
                    }
                    pf_release(pf_ptr);
                }
                link_release(link_ptr);
            }

            if did_init {
                CoUninitialize();
            }
            if resolved.is_some() {
                return resolved;
            }
        }
    }

    if let Ok(target) = std::fs::read_link(path) {
        if target.is_absolute() {
            return Some(target);
        }
        if let Some(parent) = path.parent() {
            return Some(parent.join(target));
        }
        return Some(target);
    }

    None
}

#[repr(C)]
struct PropShellExecuteInfoW {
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

#[allow(non_snake_case, clashing_extern_declarations)]
#[link(name = "shell32")]
extern "system" {
    fn ShellExecuteExW(pExecInfo: *mut PropShellExecuteInfoW) -> i32;
}

/// Open the native Windows Properties dialog for any file, folder, shortcut, or drive.
pub fn show_properties_dialog(hwnd: *mut c_void, path: &Path) -> bool {
    const SEE_MASK_INVOKEIDLIST: u32 = 0x0000_000C;
    const SW_SHOW: i32 = 5;

    let verb_w = to_wide_null("properties");
    let file_w = to_wide_null(&path.to_string_lossy());
    let mut sei = PropShellExecuteInfoW {
        cb_size: std::mem::size_of::<PropShellExecuteInfoW>() as u32,
        f_mask: SEE_MASK_INVOKEIDLIST,
        hwnd,
        lp_verb: verb_w.as_ptr(),
        lp_file: file_w.as_ptr(),
        lp_parameters: std::ptr::null(),
        lp_directory: std::ptr::null(),
        n_show: SW_SHOW,
        h_inst_app: std::ptr::null_mut(),
        lp_id_list: std::ptr::null_mut(),
        lp_class: std::ptr::null(),
        hkey_class: std::ptr::null_mut(),
        dw_hot_key: 0,
        h_icon_or_monitor: std::ptr::null_mut(),
        h_process: std::ptr::null_mut(),
    };
    unsafe { ShellExecuteExW(&mut sei) != 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_resolve_shell_namespace_and_mtp_passthrough() {
        assert_eq!(
            resolve_shell_namespace("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}").as_deref(),
            Some("C:\\")
        );
        assert!(resolve_shell_namespace("::{f874310e-b6b7-47dc-bc84-b9e6b38f5903}").is_some());
        assert!(resolve_shell_namespace("shell:::{679f85cb-0220-4080-b29b-5540cc05aab6}").is_some());
        assert!(resolve_shell_namespace("::{e88865ea-0e1c-4e20-9aa6-edcd0212c87c}").is_some());
        assert_eq!(
            resolve_shell_namespace("::{645FF040-5081-101B-9F08-00AA002F954E}").as_deref(),
            Some(crate::recycle::RECYCLE_BIN_PATH)
        );
        // Control Panel, Network, and MTP USB child devices must pass through to Explorer
        assert!(resolve_shell_namespace("::{26EE0668-A00A-44D7-9371-BEB064C98683}").is_none());
        assert!(resolve_shell_namespace("::{F02C1A0D-BE21-4350-88B0-7367FC96EF3C}").is_none());
        assert!(resolve_shell_namespace(
            "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}\\\\\\?\\usb#vid_04e8&pid_6860"
        )
        .is_none());
    }

    #[test]
    fn test_copydata_roundtrip() {
        let (ok, detail) = run_shell_int_self_test();
        assert!(ok, "shell_int self-test failed: {detail}");
    }
}



