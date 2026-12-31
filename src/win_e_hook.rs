use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};

const HOOK_CLASS: &str = "FastFMWinEHookWindow";
const HWND_MESSAGE: *mut c_void = (-3isize) as *mut c_void;

const WH_KEYBOARD_LL: i32 = 13;
const LLKHF_INJECTED: u32 = 0x0010;
const WM_DESTROY: u32 = 0x0002;
const WM_CLOSE: u32 = 0x0010;
const WM_KEYDOWN: usize = 0x0100;
const WM_KEYUP: usize = 0x0101;
const WM_SYSKEYDOWN: usize = 0x0104;
const WM_SYSKEYUP: usize = 0x0105;
const WM_TIMER: u32 = 0x0113;
const WM_APP_LAUNCH_WINE: u32 = 0x8061;
const WM_APP_EXPLORER_WINDOW: u32 = 0x8062;
const WM_APP_ALLOW_EXPLORER: u32 = 0x8063;
const WM_APP_LAUNCH_EXPLORER: u32 = 0x8064;

const EXPLORER_POLL_TIMER_ID: usize = 1;
const EXPLORER_POLL_MS: u32 = 25;
const EXPLORER_SELECT_WAIT_MS: u64 = 100;
const EXPLORER_GIVEUP_MS: u64 = 2500;

const EVENT_SYSTEM_FOREGROUND: u32 = 0x0003;
const EVENT_OBJECT_CREATE: u32 = 0x8000;
const EVENT_OBJECT_SHOW: u32 = 0x8002;
const OBJID_WINDOW: i32 = 0;
const CHILDID_SELF: i32 = 0;
const GA_ROOT: u32 = 2;
const WINEVENT_OUTOFCONTEXT: u32 = 0x0000;
const WINEVENT_SKIPOWNPROCESS: u32 = 0x0002;

const COINIT_APARTMENTTHREADED: u32 = 0x2;
const CLSCTX_ALL: u32 = 0x17;
const VT_DISPATCH: u16 = 9;
const VT_UNKNOWN: u16 = 13;
const SVGIO_SELECTION: u32 = 0x0000_0001;
const SIGDN_DESKTOPABSOLUTEPARSING: u32 = 0x8002_8000;
const SIGDN_FILESYSPATH: u32 = 0x8005_8000;

const VK_SHIFT: i32 = 0x10;
const VK_CONTROL: i32 = 0x11;
const VK_MENU: i32 = 0x12;
const VK_LWIN: i32 = 0x5B;
const VK_RWIN: i32 = 0x5C;
const VK_E: u32 = 0x45;
const VK_MASK_KEY: u8 = 0xE8;
const KEYEVENTF_KEYUP: u32 = 0x0002;
const ASFW_ANY: u32 = 0xFFFF_FFFF;

static HOOK_HWND: AtomicIsize = AtomicIsize::new(0);
static FORCE_RECHECK_HWND: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static SWALLOW_E_UP: AtomicBool = AtomicBool::new(false);
static LAST_TRIGGER_MS: AtomicU64 = AtomicU64::new(0);
static ALLOW_EXPLORER_UNTIL_MS: AtomicU64 = AtomicU64::new(0);

#[repr(C)]
#[derive(Clone, Copy)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

const CLSID_SHELL_WINDOWS: Guid = Guid {
    data1: 0x9BA0_5972,
    data2: 0xF6A8,
    data3: 0x11CF,
    data4: [0xA4, 0x42, 0x00, 0xA0, 0xC9, 0x0A, 0x8F, 0x39],
};
const IID_ISHELL_WINDOWS: Guid = Guid {
    data1: 0x85CB_6900,
    data2: 0x4D95,
    data3: 0x11CF,
    data4: [0x96, 0x0C, 0x00, 0x80, 0xC7, 0xF4, 0xEE, 0x85],
};
const IID_IENUM_VARIANT: Guid = Guid {
    data1: 0x0002_0404,
    data2: 0x0000,
    data3: 0x0000,
    data4: [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
};
const IID_IWEB_BROWSER_APP: Guid = Guid {
    data1: 0x0002_DF05,
    data2: 0x0000,
    data3: 0x0000,
    data4: [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
};
const IID_ISERVICE_PROVIDER: Guid = Guid {
    data1: 0x6D51_40C1,
    data2: 0x7436,
    data3: 0x11CE,
    data4: [0x80, 0x34, 0x00, 0xAA, 0x00, 0x60, 0x09, 0xFA],
};
const SID_STOP_LEVEL_BROWSER: Guid = Guid {
    data1: 0x4C96_BE40,
    data2: 0x915C,
    data3: 0x11CF,
    data4: [0x99, 0xD3, 0x00, 0xAA, 0x00, 0x4A, 0xE8, 0x37],
};
const IID_ISHELL_BROWSER: Guid = Guid {
    data1: 0x0002_14E2,
    data2: 0x0000,
    data3: 0x0000,
    data4: [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
};
const IID_IFOLDER_VIEW: Guid = Guid {
    data1: 0xCDE7_25B0,
    data2: 0xCCC9,
    data3: 0x4519,
    data4: [0x91, 0x7E, 0x32, 0x5D, 0x72, 0xFA, 0xB4, 0xCE],
};
const IID_ISHELL_ITEM_ARRAY: Guid = Guid {
    data1: 0xB63E_A76D,
    data2: 0x1F85,
    data3: 0x456F,
    data4: [0xA1, 0x9C, 0x48, 0x15, 0x9E, 0xFA, 0x85, 0x8B],
};
const IID_IPERSIST_FOLDER2: Guid = Guid {
    data1: 0x1AC3_D9F0,
    data2: 0x175C,
    data3: 0x11D1,
    data4: [0x95, 0xBE, 0x00, 0x60, 0x97, 0x97, 0xEA, 0x4F],
};

#[repr(C)]
struct Variant {
    vt: u16,
    w_reserved1: u16,
    w_reserved2: u16,
    w_reserved3: u16,
    data: [usize; 2],
}

impl Default for Variant {
    fn default() -> Self {
        Self {
            vt: 0,
            w_reserved1: 0,
            w_reserved2: 0,
            w_reserved3: 0,
            data: [0; 2],
        }
    }
}

impl Drop for Variant {
    fn drop(&mut self) {
        if self.vt != 0 {
            unsafe {
                let _ = VariantClear(self);
            }
        }
    }
}

struct ComPtr(*mut c_void);

impl ComPtr {
    #[inline]
    fn as_ptr(&self) -> *mut c_void {
        self.0
    }
}

impl Drop for ComPtr {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let release: unsafe extern "system" fn(*mut c_void) -> u32 =
                    std::mem::transmute(vtable_fn(self.0, 2));
                release(self.0);
            }
        }
    }
}

struct Bstr(*mut u16);

impl Drop for Bstr {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                SysFreeString(self.0);
            }
        }
    }
}

struct CoStr(*mut u16);

impl Drop for CoStr {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                CoTaskMemFree(self.0 as *mut c_void);
            }
        }
    }
}

#[repr(C)]
struct KbdLlHookStruct {
    vk_code: u32,
    scan_code: u32,
    flags: u32,
    time: u32,
    dw_extra_info: usize,
}

#[repr(C)]
struct WndClassExW {
    cb_size: u32,
    style: u32,
    lpfn_wnd_proc: Option<unsafe extern "system" fn(*mut c_void, u32, usize, isize) -> isize>,
    cb_cls_extra: i32,
    cb_wnd_extra: i32,
    h_instance: *mut c_void,
    h_icon: *mut c_void,
    h_cursor: *mut c_void,
    hbr_background: *mut c_void,
    lpsz_menu_name: *const u16,
    lpsz_class_name: *const u16,
    h_icon_sm: *mut c_void,
}

#[repr(C)]
struct Msg {
    hwnd: *mut c_void,
    message: u32,
    w_param: usize,
    l_param: isize,
    time: u32,
    pt_x: i32,
    pt_y: i32,
}

#[allow(non_snake_case, clashing_extern_declarations)]
#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(lpModuleName: *const u16) -> *mut c_void;
    fn GetTickCount64() -> u64;
}

#[allow(non_snake_case, clashing_extern_declarations)]
#[link(name = "ole32")]
extern "system" {
    fn CoInitializeEx(pvReserved: *mut c_void, dwCoInit: u32) -> i32;
    fn CoUninitialize();
    fn CoCreateInstance(
        rclsid: *const Guid,
        pUnkOuter: *mut c_void,
        dwClsContext: u32,
        riid: *const Guid,
        ppv: *mut *mut c_void,
    ) -> i32;
    fn CoTaskMemFree(pv: *mut c_void);
}

#[allow(non_snake_case, clashing_extern_declarations)]
#[link(name = "oleaut32")]
extern "system" {
    fn VariantClear(pvarg: *mut Variant) -> i32;
    fn SysFreeString(bstrString: *mut u16);
}

#[allow(non_snake_case, clashing_extern_declarations)]
#[link(name = "shlwapi")]
extern "system" {
    fn PathCreateFromUrlW(
        pszUrl: *const u16,
        pszPath: *mut u16,
        pcchPath: *mut u32,
        dwFlags: u32,
    ) -> i32;
}

#[allow(non_snake_case, clashing_extern_declarations)]
#[link(name = "shell32")]
extern "system" {
    fn SHGetNameFromIDList(pidl: *const c_void, sigdnName: u32, ppszName: *mut *mut u16) -> i32;
}

#[allow(non_snake_case, clashing_extern_declarations)]
#[link(name = "user32")]
extern "system" {
    fn RegisterClassExW(lpwcx: *const WndClassExW) -> u16;
    fn CreateWindowExW(
        dwExStyle: u32,
        lpClassName: *const u16,
        lpWindowName: *const u16,
        dwStyle: u32,
        x: i32,
        y: i32,
        nWidth: i32,
        nHeight: i32,
        hWndParent: *mut c_void,
        hMenu: *mut c_void,
        hInstance: *mut c_void,
        lpParam: *mut c_void,
    ) -> *mut c_void;
    fn FindWindowExW(
        hWndParent: *mut c_void,
        hWndChildAfter: *mut c_void,
        lpszClass: *const u16,
        lpszWindow: *const u16,
    ) -> *mut c_void;
    fn DefWindowProcW(hwnd: *mut c_void, msg: u32, wParam: usize, lParam: isize) -> isize;
    fn DestroyWindow(hwnd: *mut c_void) -> i32;
    fn PostMessageW(hwnd: *mut c_void, msg: u32, wParam: usize, lParam: isize) -> i32;
    fn PostQuitMessage(nExitCode: i32);
    fn GetMessageW(lpMsg: *mut Msg, hWnd: *mut c_void, min: u32, max: u32) -> i32;
    fn TranslateMessage(lpMsg: *const Msg) -> i32;
    fn DispatchMessageW(lpMsg: *const Msg) -> isize;
    fn SetWindowsHookExW(
        idHook: i32,
        lpfn: Option<unsafe extern "system" fn(i32, usize, isize) -> isize>,
        hmod: *mut c_void,
        dwThreadId: u32,
    ) -> *mut c_void;
    fn UnhookWindowsHookEx(hhk: *mut c_void) -> i32;
    fn CallNextHookEx(hhk: *mut c_void, nCode: i32, wParam: usize, lParam: isize) -> isize;
    fn SetWinEventHook(
        eventMin: u32,
        eventMax: u32,
        hmodWinEventProc: *mut c_void,
        pfnWinEventProc: Option<
            unsafe extern "system" fn(*mut c_void, u32, *mut c_void, i32, i32, u32, u32),
        >,
        idProcess: u32,
        idThread: u32,
        dwFlags: u32,
    ) -> *mut c_void;
    fn UnhookWinEvent(hWinEventHook: *mut c_void) -> i32;
    fn GetClassNameW(hWnd: *mut c_void, lpClassName: *mut u16, nMaxCount: i32) -> i32;
    fn GetAncestor(hwnd: *mut c_void, gaFlags: u32) -> *mut c_void;
    fn IsWindow(hWnd: *mut c_void) -> i32;
    fn SetTimer(hWnd: *mut c_void, nIDEvent: usize, uElapse: u32, lpTimerFunc: *mut c_void)
        -> usize;
    fn KillTimer(hWnd: *mut c_void, uIDEvent: usize) -> i32;
    fn GetAsyncKeyState(vKey: i32) -> i16;
    fn keybd_event(bVk: u8, bScan: u8, dwFlags: u32, dwExtraInfo: usize);
    fn AllowSetForegroundWindow(dwProcessId: u32) -> i32;
}

#[inline]
unsafe fn vtable_fn(obj: *mut c_void, slot: usize) -> *const c_void {
    let vtbl = *(obj as *const *const *const c_void);
    *vtbl.add(slot)
}

unsafe fn com_qi(obj: *mut c_void, iid: &Guid) -> Option<ComPtr> {
    let qi: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32 =
        std::mem::transmute(vtable_fn(obj, 0));
    let mut out = std::ptr::null_mut();
    if qi(obj, iid, &mut out) >= 0 && !out.is_null() {
        Some(ComPtr(out))
    } else {
        None
    }
}

unsafe fn read_wide_z(ptr: *const u16) -> String {
    if ptr.is_null() {
        return String::new();
    }
    let mut len = 0usize;
    while len < 32_768 && *ptr.add(len) != 0 {
        len += 1;
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len))
}

struct PendingExplorer {
    hwnd: usize,
    first_seen_ms: u64,
    url_seen_ms: Option<u64>,
}

#[derive(Default)]
struct ExplorerWatcher {
    pending: Vec<PendingExplorer>,
    handled: HashMap<usize, u64>,
    timer_active: bool,
}

thread_local! {
    static EXPLORER_WATCHER: RefCell<ExplorerWatcher> = RefCell::new(ExplorerWatcher::default());
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn find_hook_window() -> *mut c_void {
    let cls = wide(HOOK_CLASS);
    unsafe { FindWindowExW(HWND_MESSAGE, std::ptr::null_mut(), cls.as_ptr(), std::ptr::null()) }
}

pub fn allow_next_explorer(duration_ms: u64) {
    let hwnd = find_hook_window();
    if !hwnd.is_null() {
        unsafe {
            PostMessageW(hwnd, WM_APP_ALLOW_EXPLORER, duration_ms as usize, 0);
        }
    }
}

pub fn open_in_windows_explorer(path: &Path, select_item: bool) -> Result<(), String> {
    allow_next_explorer(4500);
    std::thread::sleep(std::time::Duration::from_millis(15));
    let mut cmd = std::process::Command::new("explorer.exe");
    let path_str = path.to_string_lossy();
    if !path_str.is_empty() {
        if select_item {
            use std::os::windows::process::CommandExt;
            let clean = path_str.replace('"', "");
            cmd.raw_arg(format!("/select,\"{clean}\""));
        } else {
            cmd.arg(path);
        }
    }
    cmd.spawn()
        .map(|_| ())
        .map_err(|e| format!("Failed to open Windows Explorer: {e}"))
}

pub fn start_hook_daemon(exe_path: &Path) {
    if !find_hook_window().is_null() {
        return;
    }
    use std::os::windows::process::CommandExt;
    use std::process::Stdio;
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    let _ = std::process::Command::new(exe_path)
        .arg("--win-e-hook")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(DETACHED_PROCESS)
        .spawn();
}

pub fn stop_hook_daemon() {
    let hwnd = find_hook_window();
    if !hwnd.is_null() {
        unsafe {
            PostMessageW(hwnd, WM_CLOSE, 0, 0);
        }
    }
}

pub fn restart_hook_daemon(exe_path: &Path) {
    if !find_hook_window().is_null() {
        stop_hook_daemon();
        for _ in 0..20 {
            if find_hook_window().is_null() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
    start_hook_daemon(exe_path);
}

fn open_in_fastfm(path: &str, select_item: bool) {
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
    if crate::shell_int::try_forward_to_existing_ex(path, select_item) {
        return;
    }
    let exe = std::env::current_exe().unwrap_or_else(|_| std::path::PathBuf::from("fastfm.exe"));
    use std::os::windows::process::CommandExt;
    use std::process::Stdio;
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    let mut cmd = std::process::Command::new(exe);
    if select_item {
        cmd.arg("/select").arg(path);
    } else if !path.is_empty() {
        cmd.arg(path);
    }
    let _ = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(DETACHED_PROCESS)
        .spawn();
}

fn launch_or_focus_fastfm() {
    let home = std::env::var("USERPROFILE").unwrap_or_else(|_| "C:\\".to_string());
    open_in_fastfm(&home, false);
}

fn has_window_class(hwnd: *mut c_void, target: &[u8]) -> bool {
    if hwnd.is_null() {
        return false;
    }
    let mut buf = [0u16; 40];
    let n = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    if n as usize != target.len() {
        return false;
    }
    for i in 0..target.len() {
        if buf[i] != target[i] as u16 {
            return false;
        }
    }
    true
}

fn is_cabinet_window(hwnd: *mut c_void) -> bool {
    has_window_class(hwnd, b"CabinetWClass")
}

fn is_shell_tab_window(hwnd: *mut c_void) -> bool {
    has_window_class(hwnd, b"ShellTabWindowClass")
}

struct CoMem(*mut c_void);

impl Drop for CoMem {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                CoTaskMemFree(self.0);
            }
        }
    }
}

enum ExplorerProbe {
    NotReady,
    Redirect {
        folder_path: String,
        selected_path: Option<String>,
        allow_select_wait: bool,
        wb_app: ComPtr,
        tab_count: usize,
    },
    Ignore,
}

unsafe fn query_view_folder_paths(wb_app: *mut c_void) -> Option<(Option<String>, Option<String>)> {
    let sp = com_qi(wb_app, &IID_ISERVICE_PROVIDER)?;
    let query_service: unsafe extern "system" fn(
        *mut c_void,
        *const Guid,
        *const Guid,
        *mut *mut c_void,
    ) -> i32 = std::mem::transmute(vtable_fn(sp.as_ptr(), 3));

    let mut sb_raw = std::ptr::null_mut();
    if query_service(
        sp.as_ptr(),
        &SID_STOP_LEVEL_BROWSER,
        &IID_ISHELL_BROWSER,
        &mut sb_raw,
    ) < 0
        || sb_raw.is_null()
    {
        return None;
    }
    let sb = ComPtr(sb_raw);

    let query_active_view: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32 =
        std::mem::transmute(vtable_fn(sb.as_ptr(), 15));
    let mut sv_raw = std::ptr::null_mut();
    if query_active_view(sb.as_ptr(), &mut sv_raw) < 0 || sv_raw.is_null() {
        return None;
    }
    let sv = ComPtr(sv_raw);

    let fv = com_qi(sv.as_ptr(), &IID_IFOLDER_VIEW)?;
    let get_folder: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32 =
        std::mem::transmute(vtable_fn(fv.as_ptr(), 5));
    let mut pf2_raw = std::ptr::null_mut();
    if get_folder(fv.as_ptr(), &IID_IPERSIST_FOLDER2, &mut pf2_raw) < 0 || pf2_raw.is_null() {
        return None;
    }
    let pf2 = ComPtr(pf2_raw);

    let get_cur_folder: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32 =
        std::mem::transmute(vtable_fn(pf2.as_ptr(), 5));
    let mut pidl_raw = std::ptr::null_mut();
    if get_cur_folder(pf2.as_ptr(), &mut pidl_raw) < 0 || pidl_raw.is_null() {
        return None;
    }
    let _pidl = CoMem(pidl_raw);

    let mut fs_ptr = std::ptr::null_mut();
    let fs_path = if SHGetNameFromIDList(pidl_raw, SIGDN_FILESYSPATH, &mut fs_ptr) >= 0
        && !fs_ptr.is_null()
    {
        let _g = CoStr(fs_ptr);
        let s = read_wide_z(fs_ptr);
        if s.is_empty() { None } else { Some(s) }
    } else {
        None
    };

    let mut parse_ptr = std::ptr::null_mut();
    let parse_name = if SHGetNameFromIDList(pidl_raw, SIGDN_DESKTOPABSOLUTEPARSING, &mut parse_ptr)
        >= 0
        && !parse_ptr.is_null()
    {
        let _g = CoStr(parse_ptr);
        let s = read_wide_z(parse_ptr);
        if s.is_empty() { None } else { Some(s) }
    } else {
        None
    };

    Some((fs_path, parse_name))
}

unsafe fn query_selected_item_path(wb_app: *mut c_void) -> Option<String> {
    let sp = com_qi(wb_app, &IID_ISERVICE_PROVIDER)?;
    let query_service: unsafe extern "system" fn(
        *mut c_void,
        *const Guid,
        *const Guid,
        *mut *mut c_void,
    ) -> i32 = std::mem::transmute(vtable_fn(sp.as_ptr(), 3));

    let mut sb_raw = std::ptr::null_mut();
    if query_service(
        sp.as_ptr(),
        &SID_STOP_LEVEL_BROWSER,
        &IID_ISHELL_BROWSER,
        &mut sb_raw,
    ) < 0
        || sb_raw.is_null()
    {
        return None;
    }
    let sb = ComPtr(sb_raw);

    let query_active_view: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32 =
        std::mem::transmute(vtable_fn(sb.as_ptr(), 15));
    let mut sv_raw = std::ptr::null_mut();
    if query_active_view(sb.as_ptr(), &mut sv_raw) < 0 || sv_raw.is_null() {
        return None;
    }
    let sv = ComPtr(sv_raw);

    let fv = com_qi(sv.as_ptr(), &IID_IFOLDER_VIEW)?;
    let items_fn: unsafe extern "system" fn(
        *mut c_void,
        u32,
        *const Guid,
        *mut *mut c_void,
    ) -> i32 = std::mem::transmute(vtable_fn(fv.as_ptr(), 8));
    let mut sia_raw = std::ptr::null_mut();
    if items_fn(
        fv.as_ptr(),
        SVGIO_SELECTION,
        &IID_ISHELL_ITEM_ARRAY,
        &mut sia_raw,
    ) < 0
        || sia_raw.is_null()
    {
        return None;
    }
    let sia = ComPtr(sia_raw);

    let get_count: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32 =
        std::mem::transmute(vtable_fn(sia.as_ptr(), 7));
    let mut count = 0u32;
    if get_count(sia.as_ptr(), &mut count) < 0 || count == 0 {
        return None;
    }

    let get_item_at: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32 =
        std::mem::transmute(vtable_fn(sia.as_ptr(), 8));
    let mut item_raw = std::ptr::null_mut();
    if get_item_at(sia.as_ptr(), 0, &mut item_raw) < 0 || item_raw.is_null() {
        return None;
    }
    let item = ComPtr(item_raw);

    let get_display_name: unsafe extern "system" fn(*mut c_void, u32, *mut *mut u16) -> i32 =
        std::mem::transmute(vtable_fn(item.as_ptr(), 5));
    let mut name_ptr = std::ptr::null_mut();
    if get_display_name(item.as_ptr(), SIGDN_FILESYSPATH, &mut name_ptr) < 0 || name_ptr.is_null()
    {
        return None;
    }
    let _guard = CoStr(name_ptr);
    let path = read_wide_z(name_ptr);
    if path.is_empty() {
        None
    } else {
        Some(path)
    }
}

unsafe fn query_explorer_window(target_hwnd: usize) -> ExplorerProbe {
    let mut sw_raw = std::ptr::null_mut();
    let hr = CoCreateInstance(
        &CLSID_SHELL_WINDOWS,
        std::ptr::null_mut(),
        CLSCTX_ALL,
        &IID_ISHELL_WINDOWS,
        &mut sw_raw,
    );
    if hr < 0 || sw_raw.is_null() {
        return ExplorerProbe::NotReady;
    }
    let sw = ComPtr(sw_raw);

    let new_enum: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32 =
        std::mem::transmute(vtable_fn(sw.as_ptr(), 9));
    let mut unk_raw = std::ptr::null_mut();
    if new_enum(sw.as_ptr(), &mut unk_raw) < 0 || unk_raw.is_null() {
        return ExplorerProbe::NotReady;
    }
    let unk = ComPtr(unk_raw);
    let Some(enum_var) = com_qi(unk.as_ptr(), &IID_IENUM_VARIANT) else {
        return ExplorerProbe::NotReady;
    };

    let next_fn: unsafe extern "system" fn(*mut c_void, u32, *mut Variant, *mut u32) -> i32 =
        std::mem::transmute(vtable_fn(enum_var.as_ptr(), 3));

    let mut matching_tabs: Vec<ComPtr> = Vec::new();
    loop {
        let mut var = Variant::default();
        let mut fetched = 0u32;
        if next_fn(enum_var.as_ptr(), 1, &mut var, &mut fetched) != 0 || fetched == 0 {
            break;
        }
        if var.vt != VT_DISPATCH && var.vt != VT_UNKNOWN {
            continue;
        }
        let disp = var.data[0] as *mut c_void;
        if disp.is_null() {
            continue;
        }
        let Some(wb) = com_qi(disp, &IID_IWEB_BROWSER_APP) else {
            continue;
        };

        let get_hwnd: unsafe extern "system" fn(*mut c_void, *mut isize) -> i32 =
            std::mem::transmute(vtable_fn(wb.as_ptr(), 37));
        let mut win_hwnd = 0isize;
        if get_hwnd(wb.as_ptr(), &mut win_hwnd) >= 0 && win_hwnd as usize == target_hwnd {
            matching_tabs.push(wb);
        }
    }

    let tab_count = matching_tabs.len();
    if tab_count == 0 {
        return ExplorerProbe::NotReady;
    }

    let mut saw_explicit_ignore = false;

    // Inspect newest tabs first so Win11 tabs added to an existing window are caught cleanly
    for wb in matching_tabs.into_iter().rev() {
        // 1. Fast path: file:// LocationURL
        let get_url: unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> i32 =
            std::mem::transmute(vtable_fn(wb.as_ptr(), 30));
        let mut url_raw = std::ptr::null_mut();
        if get_url(wb.as_ptr(), &mut url_raw) >= 0 && !url_raw.is_null() {
            let _url_guard = Bstr(url_raw);
            let url_str = read_wide_z(url_raw);
            if url_str
                .get(..7)
                .map(|p| p.eq_ignore_ascii_case("file://"))
                .unwrap_or(false)
            {
                let mut path_buf = [0u16; 1024];
                let mut path_len = path_buf.len() as u32;
                if PathCreateFromUrlW(url_raw, path_buf.as_mut_ptr(), &mut path_len, 0) >= 0
                    && path_len > 0
                {
                    let end = (path_len as usize).min(path_buf.len());
                    let folder_path = String::from_utf16_lossy(&path_buf[..end])
                        .trim_end_matches('\0')
                        .to_string();
                    if !folder_path.is_empty() && Path::new(&folder_path).exists() {
                        let selected_path = query_selected_item_path(wb.as_ptr())
                            .filter(|p| Path::new(p).exists());
                        return ExplorerProbe::Redirect {
                            folder_path,
                            selected_path,
                            allow_select_wait: true,
                            wb_app: wb,
                            tab_count,
                        };
                    }
                }
            }
        }

        // 2. Shell PIDL path: catches Taskbar Explorer, Start Menu, Home, This PC, Quick Access,
        //    Gallery, Libraries, Recycle Bin, and Known Folders where LocationURL is empty.
        if let Some((fs_path, parse_name)) = query_view_folder_paths(wb.as_ptr()) {
            if let Some(folder_path) = fs_path {
                if Path::new(&folder_path).exists() {
                    let selected_path = query_selected_item_path(wb.as_ptr())
                        .filter(|p| Path::new(p).exists());
                    return ExplorerProbe::Redirect {
                        folder_path,
                        selected_path,
                        allow_select_wait: true,
                        wb_app: wb,
                        tab_count,
                    };
                }
            }
            if let Some(pn) = parse_name {
                if let Some(mapped) = crate::shell_int::resolve_shell_namespace(&pn) {
                    return ExplorerProbe::Redirect {
                        folder_path: mapped,
                        selected_path: None,
                        allow_select_wait: false,
                        wb_app: wb,
                        tab_count,
                    };
                }
                // Confirmed non-browsable virtual view (Control Panel, Network, MTP phone, etc.)
                saw_explicit_ignore = true;
            }
        }
    }

    if saw_explicit_ignore {
        ExplorerProbe::Ignore
    } else {
        ExplorerProbe::NotReady
    }
}

unsafe fn close_explorer_window(wb_app: &ComPtr, hwnd: usize, tab_count: usize) {
    let quit_fn: unsafe extern "system" fn(*mut c_void) -> i32 =
        std::mem::transmute(vtable_fn(wb_app.as_ptr(), 32));
    let hr = quit_fn(wb_app.as_ptr());
    if hr < 0 || tab_count <= 1 {
        PostMessageW(hwnd as *mut c_void, WM_CLOSE, 0, 0);
    }
}

fn enqueue_explorer_window(hook_hwnd: *mut c_void, target_hwnd: usize) {
    let now = unsafe { GetTickCount64() };
    let allow_until = ALLOW_EXPLORER_UNTIL_MS.load(Ordering::SeqCst);
    let mut should_poll = false;
    EXPLORER_WATCHER.with(|cell| {
        let mut w = cell.borrow_mut();
        if w.handled.len() > 128 {
            w.handled.retain(|&h, &mut ts| {
                now.saturating_sub(ts) < 60_000 && unsafe { IsWindow(h as *mut c_void) != 0 }
            });
        }
        if now < allow_until {
            if FORCE_RECHECK_HWND.load(Ordering::Relaxed) == target_hwnd {
                FORCE_RECHECK_HWND.store(0, Ordering::Relaxed);
            }
            w.handled.insert(target_hwnd, now);
            return;
        }
        if FORCE_RECHECK_HWND.load(Ordering::Relaxed) == target_hwnd {
            FORCE_RECHECK_HWND.store(0, Ordering::Relaxed);
            w.handled.remove(&target_hwnd);
        }
        if w.handled.contains_key(&target_hwnd) {
            return;
        }
        if !w.pending.iter().any(|p| p.hwnd == target_hwnd) {
            w.pending.push(PendingExplorer {
                hwnd: target_hwnd,
                first_seen_ms: now,
                url_seen_ms: None,
            });
        }
        if !w.timer_active {
            unsafe {
                SetTimer(
                    hook_hwnd,
                    EXPLORER_POLL_TIMER_ID,
                    EXPLORER_POLL_MS,
                    std::ptr::null_mut(),
                );
            }
            w.timer_active = true;
        }
        should_poll = true;
    });
    if should_poll {
        poll_pending_explorers(hook_hwnd);
    }
}

fn poll_pending_explorers(hook_hwnd: *mut c_void) {
    let now = unsafe { GetTickCount64() };
    let mut redirects: Vec<(String, bool)> = Vec::new();

    EXPLORER_WATCHER.with(|cell| {
        let mut w = cell.borrow_mut();
        let pending = std::mem::take(&mut w.pending);
        let mut still_pending = Vec::with_capacity(pending.len());

        for mut item in pending {
            if unsafe { IsWindow(item.hwnd as *mut c_void) == 0 } {
                continue;
            }
            match unsafe { query_explorer_window(item.hwnd) } {
                ExplorerProbe::Redirect {
                    folder_path,
                    selected_path,
                    allow_select_wait,
                    wb_app,
                    tab_count,
                } => {
                    if let Some(sel) = selected_path {
                        unsafe {
                            close_explorer_window(&wb_app, item.hwnd, tab_count);
                        }
                        w.handled.insert(item.hwnd, now);
                        redirects.push((sel, true));
                    } else if !allow_select_wait {
                        unsafe {
                            close_explorer_window(&wb_app, item.hwnd, tab_count);
                        }
                        w.handled.insert(item.hwnd, now);
                        redirects.push((folder_path, false));
                    } else {
                        let first_url = *item.url_seen_ms.get_or_insert(now);
                        if now.saturating_sub(first_url) >= EXPLORER_SELECT_WAIT_MS {
                            unsafe {
                                close_explorer_window(&wb_app, item.hwnd, tab_count);
                            }
                            w.handled.insert(item.hwnd, now);
                            redirects.push((folder_path, false));
                        } else {
                            still_pending.push(item);
                        }
                    }
                }
                ExplorerProbe::Ignore => {
                    w.handled.insert(item.hwnd, now);
                }
                ExplorerProbe::NotReady => {
                    if now.saturating_sub(item.first_seen_ms) >= EXPLORER_GIVEUP_MS {
                        w.handled.insert(item.hwnd, now);
                    } else {
                        still_pending.push(item);
                    }
                }
            }
        }

        w.pending = still_pending;
        if w.pending.is_empty() && w.timer_active {
            unsafe {
                KillTimer(hook_hwnd, EXPLORER_POLL_TIMER_ID);
            }
            w.timer_active = false;
        }
    });

    for (path, select_item) in redirects {
        open_in_fastfm(&path, select_item);
    }
}

unsafe extern "system" fn win_event_proc(
    _hook: *mut c_void,
    event: u32,
    hwnd: *mut c_void,
    id_object: i32,
    id_child: i32,
    _event_thread: u32,
    _event_time: u32,
) {
    let hook_hwnd = HOOK_HWND.load(Ordering::Relaxed) as *mut c_void;
    if hook_hwnd.is_null() {
        return;
    }
    if event == EVENT_SYSTEM_FOREGROUND {
        if is_cabinet_window(hwnd) {
            PostMessageW(hook_hwnd, WM_APP_EXPLORER_WINDOW, hwnd as usize, 0);
        }
        return;
    }
    if (event == EVENT_OBJECT_SHOW || event == EVENT_OBJECT_CREATE)
        && id_object == OBJID_WINDOW
        && id_child == CHILDID_SELF
    {
        if is_cabinet_window(hwnd) {
            PostMessageW(hook_hwnd, WM_APP_EXPLORER_WINDOW, hwnd as usize, 0);
        } else if is_shell_tab_window(hwnd) {
            let root = GetAncestor(hwnd, GA_ROOT);
            if is_cabinet_window(root) {
                FORCE_RECHECK_HWND.store(root as usize, Ordering::Relaxed);
                PostMessageW(hook_hwnd, WM_APP_EXPLORER_WINDOW, root as usize, 0);
            }
        }
    }
}

unsafe extern "system" fn ll_kbd_proc(code: i32, wparam: usize, lparam: isize) -> isize {
    if code >= 0 {
        let kb = &*(lparam as *const KbdLlHookStruct);
        if (kb.flags & LLKHF_INJECTED) == 0 && kb.vk_code == VK_E {
            if wparam == WM_KEYDOWN || wparam == WM_SYSKEYDOWN {
                let win_down = (GetAsyncKeyState(VK_LWIN) as u16 & 0x8000) != 0
                    || (GetAsyncKeyState(VK_RWIN) as u16 & 0x8000) != 0;
                let ctrl_alt_down = (GetAsyncKeyState(VK_CONTROL) as u16 & 0x8000) != 0
                    || (GetAsyncKeyState(VK_MENU) as u16 & 0x8000) != 0;
                let shift_down = (GetAsyncKeyState(VK_SHIFT) as u16 & 0x8000) != 0;
                if win_down && !ctrl_alt_down {
                    SWALLOW_E_UP.store(true, Ordering::SeqCst);
                    // Mask Win key release so Start Menu does not pop open
                    keybd_event(VK_MASK_KEY, 0, 0, 0);
                    keybd_event(VK_MASK_KEY, 0, KEYEVENTF_KEYUP, 0);

                    let now = GetTickCount64();
                    let prev = LAST_TRIGGER_MS.load(Ordering::Relaxed);
                    if now.saturating_sub(prev) >= 350 {
                        LAST_TRIGGER_MS.store(now, Ordering::Relaxed);
                        let hwnd = HOOK_HWND.load(Ordering::Relaxed) as *mut c_void;
                        if !hwnd.is_null() {
                            let msg = if shift_down {
                                WM_APP_LAUNCH_EXPLORER
                            } else {
                                WM_APP_LAUNCH_WINE
                            };
                            PostMessageW(hwnd, msg, 0, 0);
                        }
                    }
                    return 1;
                }
            } else if (wparam == WM_KEYUP || wparam == WM_SYSKEYUP)
                && SWALLOW_E_UP.swap(false, Ordering::SeqCst)
            {
                return 1;
            }
        }
    }
    CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam)
}

unsafe extern "system" fn hook_wndproc(
    hwnd: *mut c_void,
    msg: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    match msg {
        WM_APP_LAUNCH_WINE => {
            launch_or_focus_fastfm();
            0
        }
        WM_APP_ALLOW_EXPLORER => {
            let dur = (wparam as u64).clamp(500, 15_000);
            ALLOW_EXPLORER_UNTIL_MS.store(GetTickCount64().saturating_add(dur), Ordering::SeqCst);
            0
        }
        WM_APP_LAUNCH_EXPLORER => {
            ALLOW_EXPLORER_UNTIL_MS.store(GetTickCount64().saturating_add(4500), Ordering::SeqCst);
            let _ = std::process::Command::new("explorer.exe").spawn();
            0
        }
        WM_APP_EXPLORER_WINDOW => {
            enqueue_explorer_window(hwnd, wparam);
            0
        }
        WM_TIMER => {
            if wparam == EXPLORER_POLL_TIMER_ID {
                poll_pending_explorers(hwnd);
            }
            0
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            KillTimer(hwnd, EXPLORER_POLL_TIMER_ID);
            HOOK_HWND.store(0, Ordering::SeqCst);
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

pub fn run_hook_loop() -> ! {
    if !find_hook_window().is_null() {
        std::process::exit(0);
    }

    unsafe {
        let com_ok = CoInitializeEx(std::ptr::null_mut(), COINIT_APARTMENTTHREADED) >= 0;

        let hinst = GetModuleHandleW(std::ptr::null());
        let cls = wide(HOOK_CLASS);
        let wc = WndClassExW {
            cb_size: std::mem::size_of::<WndClassExW>() as u32,
            style: 0,
            lpfn_wnd_proc: Some(hook_wndproc),
            cb_cls_extra: 0,
            cb_wnd_extra: 0,
            h_instance: hinst,
            h_icon: std::ptr::null_mut(),
            h_cursor: std::ptr::null_mut(),
            hbr_background: std::ptr::null_mut(),
            lpsz_menu_name: std::ptr::null(),
            lpsz_class_name: cls.as_ptr(),
            h_icon_sm: std::ptr::null_mut(),
        };
        RegisterClassExW(&wc);

        let hwnd = CreateWindowExW(
            0,
            cls.as_ptr(),
            cls.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            std::ptr::null_mut(),
            hinst,
            std::ptr::null_mut(),
        );
        if hwnd.is_null() {
            if com_ok {
                CoUninitialize();
            }
            std::process::exit(1);
        }
        HOOK_HWND.store(hwnd as isize, Ordering::SeqCst);

        let hhook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(ll_kbd_proc), hinst, 0);
        if hhook.is_null() {
            DestroyWindow(hwnd);
            if com_ok {
                CoUninitialize();
            }
            std::process::exit(1);
        }

        let winevent_hook = SetWinEventHook(
            EVENT_OBJECT_CREATE,
            EVENT_OBJECT_SHOW,
            std::ptr::null_mut(),
            Some(win_event_proc),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        );
        let fg_hook = SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            std::ptr::null_mut(),
            Some(win_event_proc),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        );

        let mut msg = std::mem::zeroed::<Msg>();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        if !fg_hook.is_null() {
            UnhookWinEvent(fg_hook);
        }
        if !winevent_hook.is_null() {
            UnhookWinEvent(winevent_hook);
        }
        UnhookWindowsHookEx(hhook);
        if com_ok {
            CoUninitialize();
        }
    }
    std::process::exit(0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_com_struct_layouts() {
        assert_eq!(std::mem::size_of::<Guid>(), 16);
        let expected_variant = if std::mem::size_of::<usize>() == 8 { 24 } else { 16 };
        assert_eq!(std::mem::size_of::<Variant>(), expected_variant);
    }
}

