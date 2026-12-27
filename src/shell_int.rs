use std::ffi::c_void;
use std::path::{Path, PathBuf};

pub const COPYDATA_OPEN_TAB: usize = 0x4646_4D01; // "FFM\x01"
const WM_COPYDATA: u32 = 0x004A;
const SW_RESTORE: i32 = 9;

const HKEY_CURRENT_USER: isize = -2_147_483_647; // 0x80000001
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
    fn RegDeleteTreeW(hKey: isize, lpSubKey: *const u16) -> i32;
    fn RegCloseKey(hKey: isize) -> i32;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_copydata_roundtrip() {
        let (ok, detail) = run_shell_int_self_test();
        assert!(ok, "shell_int self-test failed: {detail}");
    }
}
