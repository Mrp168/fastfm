use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::path::Path;
use windows::core::{Interface, PCSTR, PCWSTR, PSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    IContextMenu, IContextMenu2, IContextMenu3, IShellFolder, SHGetDesktopFolder, CMF_CANRENAME,
    CMF_EXPLORE, CMF_EXTENDEDVERBS, CMF_NORMAL, CMIC_MASK_CONTROL_DOWN, CMIC_MASK_PTINVOKE,
    CMIC_MASK_SHIFT_DOWN, SEE_MASK_UNICODE, CMINVOKECOMMANDINFO, CMINVOKECOMMANDINFOEX, GCS_VERBW,
};
use windows::Win32::UI::WindowsAndMessaging::HMENU;

const TPM_LEFTALIGN: u32 = 0x0000;
const TPM_RIGHTBUTTON: u32 = 0x0002;
const TPM_RETURNCMD: u32 = 0x0100;

#[link(name = "user32")]
#[allow(non_snake_case)]
extern "system" {
    fn CreatePopupMenu() -> *mut c_void;
    fn DestroyMenu(hMenu: *mut c_void) -> i32;
    fn TrackPopupMenuEx(
        hmenu: *mut c_void,
        uFlags: u32,
        x: i32,
        y: i32,
        hwnd: *mut c_void,
        lptpm: *const c_void,
    ) -> u32;
}

pub enum CtxAction {
    None,
    Rename,
    Copy,
    Cut,
    Paste,
    Delete { permanent: bool },
    ShellInvoked,
    Error(String),
}

struct ActiveMenuHandler {
    cm2: Option<IContextMenu2>,
    cm3: Option<IContextMenu3>,
}

thread_local! {
    static COM_INITIALIZED: Cell<bool> = const { Cell::new(false) };
    static ACTIVE_HANDLER: RefCell<Option<ActiveMenuHandler>> = const { RefCell::new(None) };
}

struct ActiveHandlerGuard;

impl Drop for ActiveHandlerGuard {
    fn drop(&mut self) {
        ACTIVE_HANDLER.with(|cell| {
            *cell.borrow_mut() = None;
        });
    }
}

// Forward owner-drawn submenu messages (Open with, Send to, 7-Zip, Git, etc.) cleanly from wndproc
pub fn handle_menu_msg(msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
    ACTIVE_HANDLER.with(|cell| {
        let borrow = cell.borrow();
        let handler = borrow.as_ref()?;
        unsafe {
            if let Some(cm3) = &handler.cm3 {
                let mut lres = LRESULT(0);
                if cm3
                    .HandleMenuMsg2(msg, wparam, lparam, Some(&mut lres))
                    .is_ok()
                {
                    return Some(lres);
                }
            }
            if let Some(cm2) = &handler.cm2 {
                if cm2.HandleMenuMsg(msg, wparam, lparam).is_ok() {
                    return Some(LRESULT(0));
                }
            }
        }
        None
    })
}

fn ensure_com_sta() {
    COM_INITIALIZED.with(|flag| {
        if !flag.get() {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            }
            flag.set(true);
        }
    });
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn show_context_menu(
    hwnd: HWND,
    screen_x: i32,
    screen_y: i32,
    dir: &Path,
    selected_names: &[String],
    shift_down: bool,
    ctrl_down: bool,
) -> CtxAction {
    // Lazy COM init -> keeps cold start at ~25 ms and idle RAM at ~14 MB until first right-click
    ensure_com_sta();

    let mut dir_str = dir.to_string_lossy().into_owned();
    if dir_str.len() == 2 && dir_str.as_bytes()[1] == b':' {
        dir_str.push('\\');
    }
    let dir_wide = to_wide_null(&dir_str);

    unsafe {
        let desktop: IShellFolder = match SHGetDesktopFolder() {
            Ok(d) => d,
            Err(e) => return CtxAction::Error(format!("SHGetDesktopFolder failed: {e}")),
        };

        let mut dir_pidl: *mut ITEMIDLIST = std::ptr::null_mut();
        let mut attrs: u32 = 0;
        if let Err(e) = desktop.ParseDisplayName(
            hwnd,
            None,
            PCWSTR(dir_wide.as_ptr()),
            None,
            &mut dir_pidl,
            &mut attrs,
        ) {
            return CtxAction::Error(format!("Cannot bind folder for menu: {e}"));
        }

        let folder_res: windows::core::Result<IShellFolder> = desktop.BindToObject(dir_pidl, None);
        CoTaskMemFree(Some(dir_pidl as *const c_void));
        let folder = match folder_res {
            Ok(f) => f,
            Err(e) => return CtxAction::Error(format!("BindToObject failed: {e}")),
        };

        // Empty selection -> directory background menu; otherwise -> item/multi-item menu
        let mut child_pidls: Vec<*mut ITEMIDLIST> = Vec::with_capacity(selected_names.len());
        let cm: IContextMenu = if selected_names.is_empty() {
            match folder.CreateViewObject(hwnd) {
                Ok(m) => m,
                Err(e) => return CtxAction::Error(format!("Background menu unavailable: {e}")),
            }
        } else {
            for name in selected_names {
                let w_name = to_wide_null(name);
                let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
                let mut child_attrs: u32 = 0;
                if folder
                    .ParseDisplayName(
                        hwnd,
                        None,
                        PCWSTR(w_name.as_ptr()),
                        None,
                        &mut pidl,
                        &mut child_attrs,
                    )
                    .is_ok()
                    && !pidl.is_null()
                {
                    child_pidls.push(pidl);
                }
            }
            if child_pidls.is_empty() {
                return CtxAction::None;
            }
            let const_ptrs: Vec<*const ITEMIDLIST> =
                child_pidls.iter().map(|&p| p as *const ITEMIDLIST).collect();
            let res: windows::core::Result<IContextMenu> =
                folder.GetUIObjectOf(hwnd, &const_ptrs, None);
            for p in child_pidls {
                CoTaskMemFree(Some(p as *const c_void));
            }
            match res {
                Ok(m) => m,
                Err(e) => return CtxAction::Error(format!("GetUIObjectOf failed: {e}")),
            }
        };

        let hmenu_raw = CreatePopupMenu();
        if hmenu_raw.is_null() {
            return CtxAction::Error("CreatePopupMenu failed".into());
        }
        let hmenu = HMENU(hmenu_raw);

        let mut flags = CMF_NORMAL | CMF_EXPLORE;
        if selected_names.len() == 1 {
            flags |= CMF_CANRENAME;
        }
        if shift_down {
            flags |= CMF_EXTENDEDVERBS;
        }

        let hr = cm.QueryContextMenu(hmenu, 0, 1, 0x7FFF, flags);
        if hr.is_err() {
            DestroyMenu(hmenu_raw);
            return CtxAction::Error(format!("QueryContextMenu failed: 0x{:08X}", hr.0 as u32));
        }

        // Install IContextMenu2/3 handler while TrackPopupMenuEx runs its modal loop
        let cm2 = cm.cast::<IContextMenu2>().ok();
        let cm3 = cm.cast::<IContextMenu3>().ok();
        ACTIVE_HANDLER.with(|cell| {
            *cell.borrow_mut() = Some(ActiveMenuHandler { cm2, cm3 });
        });
        let _guard = ActiveHandlerGuard;

        let cmd = TrackPopupMenuEx(
            hmenu_raw,
            TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_LEFTALIGN,
            screen_x,
            screen_y,
            hwnd.0,
            std::ptr::null(),
        );

        drop(_guard);
        DestroyMenu(hmenu_raw);

        if cmd == 0 {
            return CtxAction::None;
        }

        let cmd_offset = (cmd - 1) as usize;

        // Intercept canonical verbs so fastfm handles Rename/Copy/Cut/Paste/Delete natively
        let mut verb_buf = [0u16; 64];
        if cm
            .GetCommandString(
                cmd_offset,
                GCS_VERBW,
                None,
                PSTR(verb_buf.as_mut_ptr() as *mut u8),
                verb_buf.len() as u32,
            )
            .is_ok()
        {
            let vlen = verb_buf
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(verb_buf.len());
            let verb = String::from_utf16_lossy(&verb_buf[..vlen]).to_ascii_lowercase();
            match verb.as_str() {
                "rename" if selected_names.len() == 1 => return CtxAction::Rename,
                "copy" if !selected_names.is_empty() => return CtxAction::Copy,
                "cut" if !selected_names.is_empty() => return CtxAction::Cut,
                "paste" => return CtxAction::Paste,
                "delete" if !selected_names.is_empty() => {
                    return CtxAction::Delete {
                        permanent: shift_down,
                    };
                }
                _ => {}
            }
        }

        // Invoke all other Windows & 3rd-party shell extensions (Open, Properties, 7-Zip, Git, Terminal, New...)
        let mut mask = SEE_MASK_UNICODE | CMIC_MASK_PTINVOKE;
        if shift_down {
            mask |= CMIC_MASK_SHIFT_DOWN;
        }
        if ctrl_down {
            mask |= CMIC_MASK_CONTROL_DOWN;
        }

        let ici = CMINVOKECOMMANDINFOEX {
            cbSize: std::mem::size_of::<CMINVOKECOMMANDINFOEX>() as u32,
            fMask: mask,
            hwnd,
            lpVerb: PCSTR(cmd_offset as *const u8),
            lpVerbW: PCWSTR(cmd_offset as *const u16),
            lpDirectoryW: PCWSTR(dir_wide.as_ptr()),
            nShow: 1, // SW_SHOWNORMAL
            ptInvoke: POINT {
                x: screen_x,
                y: screen_y,
            },
            ..Default::default()
        };

        if let Err(e) = cm.InvokeCommand(&ici as *const CMINVOKECOMMANDINFOEX as *const CMINVOKECOMMANDINFO) {
            // Cancelled UAC or user abort returns HRESULT_FROM_WIN32(ERROR_CANCELLED)
            if e.code().0 as u32 != 0x8007_04C7 {
                return CtxAction::Error(format!("Shell command failed: {e}"));
            }
            return CtxAction::None;
        }

        CtxAction::ShellInvoked
    }
}

