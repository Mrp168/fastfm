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
const WM_APP_LAUNCH_WINE: u32 = 0x8061;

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
static SWALLOW_E_UP: AtomicBool = AtomicBool::new(false);
static LAST_TRIGGER_MS: AtomicU64 = AtomicU64::new(0);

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
    fn GetAsyncKeyState(vKey: i32) -> i16;
    fn keybd_event(bVk: u8, bScan: u8, dwFlags: u32, dwExtraInfo: usize);
    fn AllowSetForegroundWindow(dwProcessId: u32) -> i32;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn find_hook_window() -> *mut c_void {
    let cls = wide(HOOK_CLASS);
    unsafe { FindWindowExW(HWND_MESSAGE, std::ptr::null_mut(), cls.as_ptr(), std::ptr::null()) }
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

fn launch_or_focus_fastfm() {
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
    let home = std::env::var("USERPROFILE").unwrap_or_else(|_| "C:\\".to_string());
    if crate::shell_int::try_forward_to_existing(&home) {
        return;
    }
    let exe = std::env::current_exe().unwrap_or_else(|_| std::path::PathBuf::from("fastfm.exe"));
    use std::os::windows::process::CommandExt;
    use std::process::Stdio;
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    let _ = std::process::Command::new(exe)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(DETACHED_PROCESS)
        .spawn();
}

unsafe extern "system" fn ll_kbd_proc(code: i32, wparam: usize, lparam: isize) -> isize {
    if code >= 0 {
        let kb = &*(lparam as *const KbdLlHookStruct);
        if (kb.flags & LLKHF_INJECTED) == 0 && kb.vk_code == VK_E {
            if wparam == WM_KEYDOWN || wparam == WM_SYSKEYDOWN {
                let win_down = (GetAsyncKeyState(VK_LWIN) as u16 & 0x8000) != 0
                    || (GetAsyncKeyState(VK_RWIN) as u16 & 0x8000) != 0;
                let other_mod = (GetAsyncKeyState(VK_CONTROL) as u16 & 0x8000) != 0
                    || (GetAsyncKeyState(VK_MENU) as u16 & 0x8000) != 0
                    || (GetAsyncKeyState(VK_SHIFT) as u16 & 0x8000) != 0;
                if win_down && !other_mod {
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
                            PostMessageW(hwnd, WM_APP_LAUNCH_WINE, 0, 0);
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
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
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
            std::process::exit(1);
        }
        HOOK_HWND.store(hwnd as isize, Ordering::SeqCst);

        let hhook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(ll_kbd_proc), hinst, 0);
        if hhook.is_null() {
            DestroyWindow(hwnd);
            std::process::exit(1);
        }

        let mut msg = std::mem::zeroed::<Msg>();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        UnhookWindowsHookEx(hhook);
    }
    std::process::exit(0);
}


