use crate::config::PRESETS;
use std::ffi::c_void;
use windows::Win32::Foundation::HWND;

const MF_STRING: u32 = 0x0000;
const MF_GRAYED: u32 = 0x0001;
const MF_CHECKED: u32 = 0x0008;
const MF_POPUP: u32 = 0x0010;
const MF_SEPARATOR: u32 = 0x0800;

const TPM_LEFTALIGN: u32 = 0x0000;
const TPM_RIGHTBUTTON: u32 = 0x0002;
const TPM_RETURNCMD: u32 = 0x0100;

const CMD_OPEN: u32 = 100;
const CMD_OPEN_NEW_TAB: u32 = 101;
const CMD_EXTRACT_ZIP: u32 = 102;
const CMD_CUT: u32 = 103;
const CMD_COPY: u32 = 104;
const CMD_COPY_PATH: u32 = 105;
const CMD_PASTE: u32 = 106;
const CMD_RENAME: u32 = 107;
const CMD_RECYCLE: u32 = 108;
const CMD_PERM_DELETE: u32 = 109;
const CMD_NEW_FOLDER: u32 = 110;
const CMD_REFRESH: u32 = 111;
const CMD_TOGGLE_SIDEBAR: u32 = 112;
const CMD_OPEN_CONFIG: u32 = 113;
const CMD_RELOAD_CONFIG: u32 = 114;
const CMD_WINDOWS_MENU: u32 = 115;
const CMD_COMPRESS_ZIP: u32 = 116;
const CMD_COMPRESS_ZIP_STORE: u32 = 117;
const CMD_SHELF_ADD: u32 = 118;
const CMD_TOGGLE_SHELF: u32 = 119;
const CMD_SETTINGS: u32 = 120;
const CMD_OPEN_FILE_LOCATION: u32 = 121;
const CMD_PROPERTIES: u32 = 122;
const CMD_RESTORE: u32 = 123;
const CMD_EMPTY_RECYCLE: u32 = 124;
const CMD_OPEN_TERMINAL: u32 = 125;
const CMD_PIN_TOGGLE: u32 = 126;
const CMD_SIDEBAR_MOVE_UP: u32 = 127;
const CMD_SIDEBAR_MOVE_DOWN: u32 = 128;
const CMD_OPEN_EXPLORER: u32 = 129;
const CMD_THEME_BASE: u32 = 200;
const CMD_TAB_DUPLICATE: u32 = 300;
const CMD_TAB_REOPEN: u32 = 301;
const CMD_TAB_CLOSE: u32 = 302;
const CMD_TAB_CLOSE_OTHER: u32 = 303;
const CMD_TAB_CLOSE_RIGHT: u32 = 304;

#[link(name = "user32")]
#[allow(non_snake_case)]
extern "system" {
    fn CreatePopupMenu() -> *mut c_void;
    fn DestroyMenu(hMenu: *mut c_void) -> i32;
    fn AppendMenuW(hMenu: *mut c_void, uFlags: u32, uIDNewItem: usize, lpNewItem: *const u16) -> i32;
    fn TrackPopupMenuEx(
        hmenu: *mut c_void,
        uFlags: u32,
        x: i32,
        y: i32,
        hwnd: *mut c_void,
        lptpm: *const c_void,
    ) -> u32;
}

pub struct MenuContext<'a> {
    pub in_zip: bool,
    pub in_recycle: bool,
    pub recycle_has_items: bool,
    pub on_background: bool,
    pub sel_count: usize,
    pub single_is_dir: bool,
    pub single_is_zip: bool,
    pub single_is_link: bool,
    pub has_clipboard_files: bool,
    pub show_sidebar: bool,
    pub can_open_terminal: bool,
    pub can_open_explorer: bool,
    pub can_pin: bool,
    pub target_is_pinned: bool,
    pub active_theme: &'a str,
}

pub enum FastMenuAction {
    None,
    Open,
    OpenInNewTab,
    OpenTerminal,
    OpenInExplorer,
    TogglePinQuickAccess,
    OpenFileLocation,
    Properties,
    ExtractZip,
    CompressZip,
    CompressZipStore,
    Cut,
    Copy,
    CopyPath,
    ShelfAdd,
    ToggleShelf,
    Paste,
    Rename,
    RecycleDelete,
    PermDelete,
    RestoreRecycle,
    EmptyRecycleBin,
    NewFolder,
    Refresh,
    ToggleSidebar,
    SetTheme(String),
    OpenSettings,
    OpenConfig,
    ReloadConfig,
    OpenWindowsMenu,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe fn add_item(menu: *mut c_void, id: u32, label: &str, enabled: bool) {
    let w = wide(label);
    let flags = if enabled { MF_STRING } else { MF_STRING | MF_GRAYED };
    AppendMenuW(menu, flags, id as usize, w.as_ptr());
}

unsafe fn add_sep(menu: *mut c_void) {
    AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        None => String::new(),
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
    }
}

pub fn show_fast_menu(
    hwnd: HWND,
    screen_x: i32,
    screen_y: i32,
    ctx: &MenuContext,
) -> FastMenuAction {
    unsafe {
        let hmenu = CreatePopupMenu();
        if hmenu.is_null() {
            return FastMenuAction::None;
        }

        if ctx.in_recycle {
            if !ctx.on_background && ctx.sel_count > 0 {
                add_item(hmenu, CMD_RESTORE, "Restore", true);
                add_item(hmenu, CMD_PERM_DELETE, "Delete Permanently\tDel", true);
                add_item(hmenu, CMD_COPY_PATH, "Copy Original Path\tCtrl+Shift+C", true);
                add_sep(hmenu);
            }
            add_item(hmenu, CMD_EMPTY_RECYCLE, "Empty Recycle Bin...", ctx.recycle_has_items);
            add_item(hmenu, CMD_REFRESH, "Refresh\tF5", true);
            if ctx.on_background {
                add_sep(hmenu);
                add_item(
                    hmenu,
                    CMD_TOGGLE_SIDEBAR,
                    if ctx.show_sidebar {
                        "Hide Sidebar\tCtrl+B"
                    } else {
                        "Show Sidebar\tCtrl+B"
                    },
                    true,
                );
                append_theme_submenu(hmenu, ctx.active_theme);
                add_item(hmenu, CMD_SETTINGS, "Settings...\tCtrl+,", true);
            }
        } else if ctx.in_zip {
            if !ctx.on_background && ctx.sel_count == 1 {
                add_item(hmenu, CMD_OPEN, "Open\tEnter", true);
                if ctx.single_is_dir {
                    add_item(hmenu, CMD_OPEN_NEW_TAB, "Open in New Tab", true);
                }
                add_sep(hmenu);
            }
            add_item(hmenu, CMD_EXTRACT_ZIP, "Extract Archive Here...", true);
            if !ctx.on_background && ctx.sel_count > 0 {
                add_item(hmenu, CMD_COPY_PATH, "Copy Path\tCtrl+Shift+C", true);
            }
            add_sep(hmenu);
            add_item(hmenu, CMD_REFRESH, "Refresh\tF5", true);
        } else if !ctx.on_background && ctx.sel_count > 0 {
            if ctx.sel_count == 1 {
                add_item(hmenu, CMD_OPEN, "Open\tEnter", true);
                if ctx.single_is_link {
                    add_item(hmenu, CMD_OPEN_FILE_LOCATION, "Open File Location", true);
                }
                if ctx.single_is_dir || ctx.single_is_zip {
                    add_item(hmenu, CMD_OPEN_NEW_TAB, "Open in New Tab", true);
                }
                if ctx.can_open_terminal {
                    add_item(hmenu, CMD_OPEN_TERMINAL, "Open in Terminal", true);
                }
                if ctx.can_open_explorer {
                    add_item(hmenu, CMD_OPEN_EXPLORER, "Open in Windows Explorer", true);
                }
                if ctx.can_pin {
                    let pin_label = if ctx.target_is_pinned {
                        "Unpin from Quick Access"
                    } else {
                        "Pin to Quick Access"
                    };
                    add_item(hmenu, CMD_PIN_TOGGLE, pin_label, true);
                }
                if ctx.single_is_zip {
                    add_item(hmenu, CMD_EXTRACT_ZIP, "Extract Archive Here...", true);
                }
            }
            add_item(hmenu, CMD_COMPRESS_ZIP, "Compress to ZIP...\tCtrl+Shift+Z", true);
            add_item(hmenu, CMD_COMPRESS_ZIP_STORE, "Compress to ZIP (Store 0%)...", true);
            add_sep(hmenu);
            add_item(hmenu, CMD_CUT, "Cut\tCtrl+X", true);
            add_item(hmenu, CMD_COPY, "Copy\tCtrl+C", true);
            add_item(hmenu, CMD_COPY_PATH, "Copy Full Path\tCtrl+Shift+C", true);
            add_item(hmenu, CMD_SHELF_ADD, "Add to Drop Shelf\tCtrl+Shift+D", true);
            add_item(hmenu, CMD_PASTE, "Paste\tCtrl+V", ctx.has_clipboard_files);
            add_sep(hmenu);
            if ctx.sel_count == 1 {
                add_item(hmenu, CMD_RENAME, "Rename\tF2", true);
            }
            add_item(hmenu, CMD_RECYCLE, "Delete (Recycle Bin)\tDel", true);
            add_item(hmenu, CMD_PERM_DELETE, "Delete Permanently\tShift+Del", true);
            add_sep(hmenu);
            add_item(hmenu, CMD_PROPERTIES, "Properties\tAlt+Enter", true);
            add_item(hmenu, CMD_WINDOWS_MENU, "Windows Shell Menu...\tShift+Right-Click", true);
        } else {
            add_item(hmenu, CMD_PASTE, "Paste\tCtrl+V", ctx.has_clipboard_files);
            add_item(hmenu, CMD_NEW_FOLDER, "New Folder\tCtrl+Shift+N", true);
            if ctx.can_open_terminal {
                add_item(hmenu, CMD_OPEN_TERMINAL, "Open in Terminal\tAlt+T", true);
            }
            if ctx.can_open_explorer {
                add_item(hmenu, CMD_OPEN_EXPLORER, "Open in Windows Explorer", true);
            }
            if ctx.can_pin {
                let pin_label = if ctx.target_is_pinned {
                    "Unpin Folder from Quick Access"
                } else {
                    "Pin Folder to Quick Access"
                };
                add_item(hmenu, CMD_PIN_TOGGLE, pin_label, true);
            }
            add_item(hmenu, CMD_REFRESH, "Refresh\tF5", true);
            add_sep(hmenu);
            add_item(
                hmenu,
                CMD_TOGGLE_SIDEBAR,
                if ctx.show_sidebar {
                    "Hide Sidebar\tCtrl+B"
                } else {
                    "Show Sidebar\tCtrl+B"
                },
                true,
            );
            add_item(hmenu, CMD_TOGGLE_SHELF, "Toggle Drop Shelf\tCtrl+Shift+B", true);
            append_theme_submenu(hmenu, ctx.active_theme);
            add_item(hmenu, CMD_SETTINGS, "Settings...\tCtrl+,", true);
            add_sep(hmenu);
            add_item(hmenu, CMD_PROPERTIES, "Properties\tAlt+Enter", true);
            add_item(hmenu, CMD_WINDOWS_MENU, "Windows Shell Menu...\tShift+Right-Click", true);
        }

        if ctx.in_zip || (!ctx.on_background && ctx.sel_count > 0) {
            add_sep(hmenu);
            append_theme_submenu(hmenu, ctx.active_theme);
        }

        let cmd = TrackPopupMenuEx(
            hmenu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_LEFTALIGN,
            screen_x,
            screen_y,
            hwnd.0,
            std::ptr::null(),
        );
        DestroyMenu(hmenu);

        if cmd >= CMD_THEME_BASE && cmd < CMD_THEME_BASE + PRESETS.len() as u32 {
            let idx = (cmd - CMD_THEME_BASE) as usize;
            return FastMenuAction::SetTheme(PRESETS[idx].to_string());
        }

        match cmd {
            CMD_OPEN => FastMenuAction::Open,
            CMD_OPEN_NEW_TAB => FastMenuAction::OpenInNewTab,
            CMD_OPEN_TERMINAL => FastMenuAction::OpenTerminal,
            CMD_OPEN_EXPLORER => FastMenuAction::OpenInExplorer,
            CMD_PIN_TOGGLE => FastMenuAction::TogglePinQuickAccess,
            CMD_OPEN_FILE_LOCATION => FastMenuAction::OpenFileLocation,
            CMD_PROPERTIES => FastMenuAction::Properties,
            CMD_EXTRACT_ZIP => FastMenuAction::ExtractZip,
            CMD_COMPRESS_ZIP => FastMenuAction::CompressZip,
            CMD_COMPRESS_ZIP_STORE => FastMenuAction::CompressZipStore,
            CMD_CUT => FastMenuAction::Cut,
            CMD_COPY => FastMenuAction::Copy,
            CMD_COPY_PATH => FastMenuAction::CopyPath,
            CMD_SHELF_ADD => FastMenuAction::ShelfAdd,
            CMD_TOGGLE_SHELF => FastMenuAction::ToggleShelf,
            CMD_PASTE => FastMenuAction::Paste,
            CMD_RENAME => FastMenuAction::Rename,
            CMD_RECYCLE => FastMenuAction::RecycleDelete,
            CMD_PERM_DELETE => FastMenuAction::PermDelete,
            CMD_RESTORE => FastMenuAction::RestoreRecycle,
            CMD_EMPTY_RECYCLE => FastMenuAction::EmptyRecycleBin,
            CMD_NEW_FOLDER => FastMenuAction::NewFolder,
            CMD_REFRESH => FastMenuAction::Refresh,
            CMD_TOGGLE_SIDEBAR => FastMenuAction::ToggleSidebar,
            CMD_SETTINGS => FastMenuAction::OpenSettings,
            CMD_OPEN_CONFIG => FastMenuAction::OpenConfig,
            CMD_RELOAD_CONFIG => FastMenuAction::ReloadConfig,
            CMD_WINDOWS_MENU => FastMenuAction::OpenWindowsMenu,
            _ => FastMenuAction::None,
        }
    }
}

unsafe fn append_theme_submenu(parent: *mut c_void, active_theme: &str) {
    let sub = CreatePopupMenu();
    if sub.is_null() {
        return;
    }
    for (i, &preset) in PRESETS.iter().enumerate() {
        let label = if preset == "windy" {
            "Windy (Light)".to_string()
        } else {
            capitalize(preset)
        };
        let w = wide(&label);
        let flags = if preset == active_theme {
            MF_STRING | MF_CHECKED
        } else {
            MF_STRING
        };
        AppendMenuW(sub, flags, (CMD_THEME_BASE + i as u32) as usize, w.as_ptr());
    }
    add_sep(sub);
    add_item(sub, CMD_SETTINGS, "Settings...\tCtrl+,", true);
    add_item(sub, CMD_OPEN_CONFIG, "Edit config.toml...", true);
    add_item(sub, CMD_RELOAD_CONFIG, "Reload config.toml", true);

    let title = wide("Theme\tCtrl+Shift+P");
    AppendMenuW(parent, MF_POPUP, sub as usize, title.as_ptr());
}

pub struct SidebarMenuContext {
    pub is_recycle: bool,
    pub is_pinned: bool,
    pub can_move_up: bool,
    pub can_move_down: bool,
}

pub enum SidebarMenuAction {
    None,
    OpenInNewTab,
    OpenTerminal,
    MoveUp,
    MoveDown,
    Unpin,
}

pub enum TabMenuAction {
    None,
    Duplicate,
    ReopenClosed,
    Close,
    CloseOther,
    CloseRight,
}

pub fn show_tab_context_menu(
    hwnd: HWND,
    screen_x: i32,
    screen_y: i32,
    can_reopen: bool,
    tab_count: usize,
    clicked_idx: usize,
) -> TabMenuAction {
    unsafe {
        let hmenu = CreatePopupMenu();
        if hmenu.is_null() {
            return TabMenuAction::None;
        }
        add_item(hmenu, CMD_TAB_DUPLICATE, "Duplicate Tab", true);
        add_item(
            hmenu,
            CMD_TAB_REOPEN,
            "Reopen Closed Tab\tCtrl+Shift+T",
            can_reopen,
        );
        add_sep(hmenu);
        add_item(hmenu, CMD_TAB_CLOSE, "Close Tab\tCtrl+W", tab_count > 1);
        add_item(hmenu, CMD_TAB_CLOSE_OTHER, "Close Other Tabs", tab_count > 1);
        add_item(
            hmenu,
            CMD_TAB_CLOSE_RIGHT,
            "Close Tabs to the Right",
            clicked_idx + 1 < tab_count,
        );
        let cmd = TrackPopupMenuEx(
            hmenu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_LEFTALIGN,
            screen_x,
            screen_y,
            hwnd.0,
            std::ptr::null(),
        );
        DestroyMenu(hmenu);
        match cmd {
            CMD_TAB_DUPLICATE => TabMenuAction::Duplicate,
            CMD_TAB_REOPEN => TabMenuAction::ReopenClosed,
            CMD_TAB_CLOSE => TabMenuAction::Close,
            CMD_TAB_CLOSE_OTHER => TabMenuAction::CloseOther,
            CMD_TAB_CLOSE_RIGHT => TabMenuAction::CloseRight,
            _ => TabMenuAction::None,
        }
    }
}

pub fn show_sidebar_menu(
    hwnd: HWND,
    screen_x: i32,
    screen_y: i32,
    ctx: &SidebarMenuContext,
) -> SidebarMenuAction {
    unsafe {
        let hmenu = CreatePopupMenu();
        if hmenu.is_null() {
            return SidebarMenuAction::None;
        }

        add_item(hmenu, CMD_OPEN_NEW_TAB, "Open in New Tab", true);
        if !ctx.is_recycle {
            add_item(hmenu, CMD_OPEN_TERMINAL, "Open in Terminal", true);
        }
        if ctx.is_pinned {
            add_sep(hmenu);
            add_item(hmenu, CMD_SIDEBAR_MOVE_UP, "Move Up", ctx.can_move_up);
            add_item(hmenu, CMD_SIDEBAR_MOVE_DOWN, "Move Down", ctx.can_move_down);
            add_sep(hmenu);
            add_item(hmenu, CMD_PIN_TOGGLE, "Unpin from Quick Access", true);
        }

        let cmd = TrackPopupMenuEx(
            hmenu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_LEFTALIGN,
            screen_x,
            screen_y,
            hwnd.0,
            std::ptr::null(),
        );
        DestroyMenu(hmenu);

        match cmd {
            CMD_OPEN_NEW_TAB => SidebarMenuAction::OpenInNewTab,
            CMD_OPEN_TERMINAL => SidebarMenuAction::OpenTerminal,
            CMD_SIDEBAR_MOVE_UP => SidebarMenuAction::MoveUp,
            CMD_SIDEBAR_MOVE_DOWN => SidebarMenuAction::MoveDown,
            CMD_PIN_TOGGLE => SidebarMenuAction::Unpin,
            _ => SidebarMenuAction::None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TerminalLaunch {
    exe: std::path::PathBuf,
    args: Vec<String>,
    needs_new_console: bool,
}

fn find_on_path(exe_name: &str) -> Option<std::path::PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let cand = dir.join(exe_name);
        if cand.is_file() {
            return Some(cand);
        }
    }
    None
}

fn clean_terminal_dir(dir: &std::path::Path) -> String {
    let mut s = dir.to_string_lossy().replace('/', "\\");
    while s.len() > 3 && s.ends_with('\\') {
        s.pop();
    }
    s
}

fn resolve_terminal_launch_with(
    dir: &std::path::Path,
    wt_exe: Option<std::path::PathBuf>,
    pwsh_exe: Option<std::path::PathBuf>,
) -> TerminalLaunch {
    let dir_str = clean_terminal_dir(dir);
    if let Some(wt) = wt_exe {
        return TerminalLaunch {
            exe: wt,
            args: vec!["-d".to_string(), dir_str],
            needs_new_console: false,
        };
    }
    if let Some(pwsh) = pwsh_exe {
        return TerminalLaunch {
            exe: pwsh,
            args: vec!["-NoExit".to_string(), "-WorkingDirectory".to_string(), dir_str],
            needs_new_console: true,
        };
    }
    let escaped = dir_str.replace('\'', "''");
    TerminalLaunch {
        exe: std::path::PathBuf::from("powershell.exe"),
        args: vec![
            "-NoExit".to_string(),
            "-Command".to_string(),
            format!("Set-Location -LiteralPath '{escaped}'"),
        ],
        needs_new_console: true,
    }
}

fn detect_wt_exe() -> Option<std::path::PathBuf> {
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let cand = std::path::PathBuf::from(local)
            .join("Microsoft")
            .join("WindowsApps")
            .join("wt.exe");
        if cand.is_file() {
            return Some(cand);
        }
    }
    find_on_path("wt.exe")
}

fn detect_pwsh_exe() -> Option<std::path::PathBuf> {
    if let Some(p) = find_on_path("pwsh.exe") {
        return Some(p);
    }
    if let Ok(pf) = std::env::var("ProgramFiles") {
        let cand = std::path::PathBuf::from(pf)
            .join("PowerShell")
            .join("7")
            .join("pwsh.exe");
        if cand.is_file() {
            return Some(cand);
        }
    }
    None
}

pub fn open_in_terminal(dir: &std::path::Path) -> Result<(), String> {
    let launch = resolve_terminal_launch_with(dir, detect_wt_exe(), detect_pwsh_exe());
    let mut cmd = std::process::Command::new(&launch.exe);
    cmd.args(&launch.args);
    if dir.is_dir() {
        cmd.current_dir(dir);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
        if launch.needs_new_console {
            cmd.creation_flags(CREATE_NEW_CONSOLE);
        }
    }
    cmd.spawn()
        .map(|_| ())
        .map_err(|e| format!("Failed to open terminal ({}): {e}", launch.exe.display()))
}

fn escape_menu_amp(label: &str) -> String {
    if label.contains('&') {
        label.replace('&', "&&")
    } else {
        label.to_string()
    }
}

pub fn show_breadcrumb_menu(
    hwnd: HWND,
    screen_x: i32,
    screen_y: i32,
    entries: &[(String, std::path::PathBuf)],
    active_child: Option<&str>,
) -> Option<std::path::PathBuf> {
    const MF_STRING_LOCAL: u32 = 0x0000;
    const MF_GRAYED_LOCAL: u32 = 0x0001;
    const MF_CHECKED_LOCAL: u32 = 0x0008;

    unsafe {
        let hmenu = CreatePopupMenu();
        if hmenu.is_null() {
            return None;
        }
        if entries.is_empty() {
            let empty_w: Vec<u16> = "(No subfolders)\0".encode_utf16().collect();
            AppendMenuW(hmenu, MF_STRING_LOCAL | MF_GRAYED_LOCAL, 0, empty_w.as_ptr());
        } else {
            let active_low = active_child.map(|s| s.to_ascii_lowercase());
            for (i, (name, _)) in entries.iter().enumerate() {
                let mut flags = MF_STRING_LOCAL;
                if let Some(ref act) = active_low {
                    if name.to_ascii_lowercase() == *act {
                        flags |= MF_CHECKED_LOCAL;
                    }
                }
                let escaped = escape_menu_amp(name);
                let w: Vec<u16> = escaped.encode_utf16().chain(std::iter::once(0)).collect();
                AppendMenuW(hmenu, flags, i + 1, w.as_ptr());
            }
        }
        let cmd = TrackPopupMenuEx(
            hmenu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_LEFTALIGN,
            screen_x,
            screen_y,
            hwnd.0,
            std::ptr::null(),
        );
        DestroyMenu(hmenu);
        if cmd >= 1 && (cmd as usize) <= entries.len() {
            Some(entries[(cmd as usize) - 1].1.clone())
        } else {
            None
        }
    }
}

#[cfg(test)]
mod terminal_tests {
    use super::*;
    use std::path::{Path, PathBuf};

    #[test]
    fn test_terminal_launch_fallback_order() {
        let dir = Path::new(r"C:\Users\mahan\fastfm\");
        let wt = resolve_terminal_launch_with(
            dir,
            Some(PathBuf::from(r"C:\Apps\wt.exe")),
            Some(PathBuf::from(r"C:\Apps\pwsh.exe")),
        );
        assert_eq!(wt.args, vec!["-d", r"C:\Users\mahan\fastfm"]);
        assert!(!wt.needs_new_console);

        let pwsh = resolve_terminal_launch_with(
            dir,
            None,
            Some(PathBuf::from(r"C:\Apps\pwsh.exe")),
        );
        assert_eq!(pwsh.args, vec!["-NoExit", "-WorkingDirectory", r"C:\Users\mahan\fastfm"]);
        assert!(pwsh.needs_new_console);

        let ps = resolve_terminal_launch_with(Path::new(r"D:\O'Reilly\Books"), None, None);
        assert_eq!(ps.exe, PathBuf::from("powershell.exe"));
        assert_eq!(
            ps.args,
            vec!["-NoExit", "-Command", "Set-Location -LiteralPath 'D:\\O''Reilly\\Books'"]
        );
        assert!(ps.needs_new_console);
    }

    #[test]
    fn test_escape_menu_amp() {
        assert_eq!(escape_menu_amp("R&D"), "R&&D");
        assert_eq!(escape_menu_amp("src"), "src");
    }
}






