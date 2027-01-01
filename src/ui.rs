use crate::archive::{choose_unique_zip_path, extract_single_to_temp, is_archive_name_utf16, looks_like_password_error, set_archive_password, split_archive_path};
use crate::config::{AppConfig, ThemeColors};
use crate::ctxmenu::{handle_menu_msg, show_context_menu, CtxAction};
use crate::dnd::{build_hdrop_wide_from_listing, register_drop_target, revoke_drop_target, start_ole_file_drag, DragOutcome, DropCallbacks, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE, DROPEFFECT_NONE, MK_CONTROL, MK_SHIFT, WM_APP_INIT_DND};
use crate::dirsize::{DirSizeWorker, WM_APP_DIR_SIZE};
use crate::icons::{ext_key_from_utf16, IconCache, WM_APP_ICON_READY};
use crate::search::{SearchEngine, SearchUpdate, WM_APP_SEARCH_UPDATE};
use crate::menu::{show_fast_menu, FastMenuAction, MenuContext};
use crate::model::{DirListing, SortKey};
use crate::ops::{
    clipboard_clear, clipboard_has_files, clipboard_read_raw_drop, clipboard_set_dir_items,
    clipboard_set_text, create_new_folder, rename_item, FileOpsWorker, WM_APP_OP_DONE,
};
use crate::sidebar::{norm_path, SidebarData};
use crate::watcher::{DirWatcher, WM_APP_DIR_CHANGED};
use crate::worker::{IoWorker, WM_APP_SCAN_DONE};
use std::collections::HashSet;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use windows::core::{w, Result};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, InvalidateRect, UpdateWindow, PAINTSTRUCT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    VK_APPS, VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_F10, VK_F2, VK_F5,
    VK_HOME, VK_LEFT, VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetClientRect, GetMessageW,
    GetWindowLongPtrW, LoadCursorW, PostQuitMessage, RegisterClassExW, SetWindowLongPtrW,
    ShowWindow, TranslateMessage, CS_DBLCLKS, CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT, GWLP_USERDATA,
    IDC_ARROW, MSG, SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE, SW_SHOW, WM_CHAR, WM_DESTROY,
    WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDBLCLK,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT, WM_RBUTTONDOWN,
    WM_RBUTTONUP, WM_SIZE, WM_SYSKEYDOWN, WM_TIMER, WNDCLASSEXW, WS_EX_APPWINDOW,
    WS_OVERLAPPEDWINDOW,
};

const WM_MBUTTONUP: u32 = 0x0208;
const WM_XBUTTONDOWN: u32 = 0x020B;
const WM_DRAWITEM: u32 = 0x002B;
const WM_MEASUREITEM: u32 = 0x002C;
const WM_INITMENUPOPUP: u32 = 0x0117;
const WM_SYSCHAR: u32 = 0x0106;
const WM_MENUCHAR: u32 = 0x0120;
const CF_UNICODETEXT: u32 = 13;
const OP_TIMER_ID: usize = 1;
const MARQUEE_TIMER_ID: usize = 3;
const SEARCH_IDLE_TIMER_ID: usize = 4;
const SMOOTH_SCROLL_TIMER_ID: usize = 5;
const WM_APP_SHELL_OPEN_DONE: u32 = 0x8000 + 49;
const WM_KILLFOCUS: u32 = 0x0008;
const WM_CANCELMODE: u32 = 0x001F;
const WM_MOUSELEAVE: u32 = 0x02A3;
const TME_LEAVE: u32 = 0x0000_0002;
const SEARCH_IDLE_MS: u32 = 300_000; // 5 minutes idle -> evict MFT index back to ~20 MB
const WM_SETCURSOR: u32 = 0x0020;
const WM_GETMINMAXINFO: u32 = 0x0024;
const WM_CAPTURECHANGED: u32 = 0x0215;

#[repr(C)]
struct MinMaxInfo {
    pt_reserved: POINT,
    pt_max_size: POINT,
    pt_max_position: POINT,
    pt_min_track_size: POINT,
    pt_max_track_size: POINT,
}
const WM_COPYDATA: u32 = 0x004A;
const WM_CLOSE_MSG: u32 = 0x0010;
const WM_NCCALCSIZE: u32 = 0x0083;
const WM_NCHITTEST: u32 = 0x0084;
const SM_CXFRAME: i32 = 32;
const SM_CYFRAME: i32 = 33;
const SM_CXPADDEDBORDER: i32 = 92;
const SWP_NOSIZE: u32 = 0x0001;
const SWP_NOMOVE: u32 = 0x0002;
const SWP_NOZORDER: u32 = 0x0004;
const SWP_NOACTIVATE: u32 = 0x0010;
const SWP_FRAMECHANGED: u32 = 0x0020;

#[repr(C)]
struct NcCalcSizeParams {
    rgrc: [RECT; 3],
    lppos: *mut c_void,
}

const TRANSPARENT: i32 = 1;
const SRCCOPY: u32 = 0x00CC_0020;
const CLEARTYPE_QUALITY: u32 = 5;
const DEFAULT_CHARSET: u32 = 1;
const FW_NORMAL: i32 = 400;
const FW_SEMIBOLD: i32 = 600;

const DT_LEFT: u32 = 0x0000_0000;
const DT_CENTER: u32 = 0x0000_0001;
const DT_RIGHT: u32 = 0x0000_0002;
const DT_VCENTER: u32 = 0x0000_0004;
const DT_SINGLELINE: u32 = 0x0000_0020;
const DT_NOPREFIX: u32 = 0x0000_0800;
const DT_PATH_ELLIPSIS: u32 = 0x0000_4000;
const DT_END_ELLIPSIS: u32 = 0x0000_8000;
const DT_BASE: u32 = DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS;
const DT_PATH_BASE: u32 = DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_PATH_ELLIPSIS;

// Layout constants (DIPs)
unsafe fn apply_dwm_theme(hwnd: HWND, cfg: &AppConfig) {
    let dark: i32 = if cfg.is_dark { 1 } else { 0 };
    let _ = DwmSetWindowAttribute(
        hwnd,
        DWMWA_USE_IMMERSIVE_DARK_MODE,
        &dark as *const i32 as *const c_void,
        std::mem::size_of::<i32>() as u32,
    );
    let caption: u32 = cfg.colors.tabbar;
    let _ = DwmSetWindowAttribute(
        hwnd,
        DWMWA_CAPTION_COLOR,
        &caption as *const u32 as *const c_void,
        std::mem::size_of::<u32>() as u32,
    );
    let text_col: u32 = cfg.colors.text;
    let _ = DwmSetWindowAttribute(
        hwnd,
        DWMWA_TEXT_COLOR,
        &text_col as *const u32 as *const c_void,
        std::mem::size_of::<u32>() as u32,
    );
    let border: u32 = cfg.colors.border;
    let _ = DwmSetWindowAttribute(
        hwnd,
        DWMWA_BORDER_COLOR,
        &border as *const u32 as *const c_void,
        std::mem::size_of::<u32>() as u32,
    );
}

unsafe fn fill_round_rect(
    dc: *mut c_void,
    x1: i32,
    y1: i32,
    x2: i32,
    y2: i32,
    radius: i32,
    brush: *mut c_void,
) {
    if x2 <= x1 || y2 <= y1 {
        return;
    }
    let old_brush = SelectObject(dc, brush);
    const NULL_PEN: i32 = 8;
    let null_pen = GetStockObject(NULL_PEN);
    let old_pen = SelectObject(dc, null_pen);
    let d = radius * 2;
    let _ = RoundRect(dc, x1, y1, x2, y2, d, d);
    SelectObject(dc, old_pen);
    SelectObject(dc, old_brush);
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_round_box(
    dc: *mut c_void,
    x1: i32,
    y1: i32,
    x2: i32,
    y2: i32,
    radius: i32,
    brush: *mut c_void,
    pen: *mut c_void,
) {
    if x2 <= x1 || y2 <= y1 {
        return;
    }
    let old_brush = SelectObject(dc, brush);
    let old_pen = SelectObject(dc, pen);
    let d = radius * 2;
    let _ = RoundRect(dc, x1, y1, x2, y2, d, d);
    SelectObject(dc, old_pen);
    SelectObject(dc, old_brush);
}

fn quick_access_glyph(label_utf16: &[u16]) -> u16 {
    let s = String::from_utf16_lossy(label_utf16);
    match s.to_ascii_lowercase().as_str() {
        "home" => 0xE80F,
        "desktop" => 0xE7F4,
        "downloads" => 0xE896,
        "documents" => 0xE8A5,
        "pictures" => 0xEB9F,
        "music" => 0xE8D6,
        "videos" => 0xE714,
        "recycle bin" => 0xE74D,
        _ => 0xE8B7,
    }
}

fn parse_breadcrumbs(dir: &Path) -> Vec<(Vec<u16>, PathBuf)> {
    if crate::recycle::is_recycle_bin_path(dir) {
        return vec![(
            "Recycle Bin".encode_utf16().collect(),
            PathBuf::from(crate::recycle::RECYCLE_BIN_PATH),
        )];
    }
    let raw = dir.to_string_lossy();
    let trimmed = raw.trim_end_matches(['\\', '/']);
    if trimmed.is_empty() {
        return Vec::new();
    }
    let parts: Vec<&str> = trimmed.split(['\\', '/']).filter(|s| !s.is_empty()).collect();
    let mut out = Vec::with_capacity(parts.len());
    let mut acc = PathBuf::new();
    for (i, part) in parts.iter().enumerate() {
        if i == 0 && part.ends_with(':') {
            acc.push(format!("{part}\\"));
            out.push((part.encode_utf16().collect(), acc.clone()));
        } else {
            acc.push(part);
            out.push((part.encode_utf16().collect(), acc.clone()));
        }
    }
    out
}

const TAB_BAR_H: f32 = 38.0;
const TOP_BAR_H: f32 = 40.0;
const CMD_BAR_H: f32 = 32.0;
const CAPTION_BTN_W: f32 = 46.0;
const CAPTION_AREA_W: f32 = CAPTION_BTN_W * 3.0;
const HEADER_H: f32 = 28.0;
const RECYCLE_BAR_H: f32 = 36.0;
const STATUS_H: f32 = 26.0;
const SHELF_H: f32 = 42.0;
static LIVE_ROW_H: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(28);
static LIVE_FONT_SIZE_TENTHS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(135);

#[inline]
fn live_row_h() -> f32 {
    (LIVE_ROW_H.load(Ordering::Relaxed) as f32).clamp(22.0, 40.0)
}
const SIDEBAR_W: f32 = 204.0;
const SIDEBAR_SEC_H: f32 = 26.0;
const SIDEBAR_QUICK_H: f32 = 28.0;
const SIDEBAR_DRIVE_H: f32 = 44.0;
const SCROLLBAR_W: f32 = 10.0;
#[allow(dead_code)]
const SIZE_COL_W: f32 = 105.0;
#[allow(dead_code)]
const DATE_COL_W: f32 = 148.0;
const DEFAULT_NAME_COL_W: f32 = 340.0;
static LIVE_NAME_COL_W: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(340);
static LIVE_SIZE_COL_W: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(105);
static LIVE_DATE_COL_W: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(148);
static LIVE_ORIG_COL_W: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(240);

#[derive(Clone)]
struct MarqueeDrag {
    pane_right: bool,
    start_x: f32,
    start_y: f32,
    cur_x: f32,
    cur_y: f32,
    start_scroll: f32,
    additive: bool,
    base_bits: Vec<u64>,
    base_count: usize,
}

#[inline]
fn cur_name_col_w() -> f32 {
    LIVE_NAME_COL_W.load(std::sync::atomic::Ordering::Relaxed) as f32
}

/// Computes left-anchored (show_date, size_left, date_left, table_right) so wide panes
/// keep an Arke-style right-hand free-space gutter for marquee selection.
#[inline]
fn pane_columns(p_left: f32, p_right: f32, name_w: f32, size_w: f32, date_w: f32) -> (bool, f32, f32, f32) {
    let pane_inner_right = (p_right - SCROLLBAR_W - 6.0).max(p_left + 120.0);
    let avail = (pane_inner_right - p_left).max(120.0);
    let show_date = avail >= 340.0;
    let actual_date_w = if show_date {
        date_w.min((avail - 160.0).max(80.0))
    } else {
        0.0
    };
    let actual_size_w = size_w.min((avail - actual_date_w - 90.0).max(60.0));
    let max_name_w = (avail - actual_size_w - actual_date_w).max(90.0);
    let actual_name_w = name_w.clamp(90.0, max_name_w);
    let size_left = p_left + actual_name_w;
    let date_left = size_left + actual_size_w;
    let table_right = date_left + actual_date_w;
    (show_date, size_left, date_left, table_right)
}

/// Extended column layout: appends a dedicated "Original Location" column in Recycle Bin view.
/// Returns `(show_date, size_left, date_left, date_right, orig_col, table_right)`.
#[inline]
fn pane_columns_ext(
    p_left: f32,
    p_right: f32,
    name_w: f32,
    size_w: f32,
    date_w: f32,
    is_recycle: bool,
) -> (bool, f32, f32, f32, Option<(f32, f32)>, f32) {
    if !is_recycle {
        let (show_date, size_left, date_left, table_right) =
            pane_columns(p_left, p_right, name_w, size_w, date_w);
        return (show_date, size_left, date_left, table_right, None, table_right);
    }
    let pane_inner_right = (p_right - SCROLLBAR_W - 6.0).max(p_left + 120.0);
    let avail = (pane_inner_right - p_left).max(120.0);
    let show_date = avail >= 340.0;
    let actual_date_w = if show_date {
        date_w.min((avail - 160.0).max(80.0))
    } else {
        0.0
    };
    let actual_size_w = size_w.min((avail - actual_date_w - 90.0).max(60.0));
    if show_date && avail >= 460.0 {
        let orig_req = cur_orig_col_w().clamp(100.0, 520.0);
        let max_orig_w = (avail - actual_size_w - actual_date_w - 110.0).max(100.0);
        let actual_orig_w = orig_req.min(max_orig_w);
        let max_name_w = (avail - actual_size_w - actual_date_w - actual_orig_w).max(110.0);
        let actual_name_w = name_w.clamp(110.0, max_name_w);
        let size_left = p_left + actual_name_w;
        let date_left = size_left + actual_size_w;
        let date_right = date_left + actual_date_w;
        let orig_right = (date_right + actual_orig_w).min(pane_inner_right);
        return (
            true,
            size_left,
            date_left,
            date_right,
            Some((date_right, orig_right)),
            orig_right,
        );
    }
    let (show_date, size_left, date_left, table_right) =
        pane_columns(p_left, p_right, name_w, size_w, date_w);
    (show_date, size_left, date_left, table_right, None, table_right)
}

#[inline]
fn cur_size_col_w() -> f32 {
    LIVE_SIZE_COL_W.load(std::sync::atomic::Ordering::Relaxed) as f32
}

#[inline]
fn cur_date_col_w() -> f32 {
    LIVE_DATE_COL_W.load(std::sync::atomic::Ordering::Relaxed) as f32
}

#[inline]
fn cur_orig_col_w() -> f32 {
    LIVE_ORIG_COL_W.load(std::sync::atomic::Ordering::Relaxed) as f32
}

fn sort_key_to_u8(k: SortKey) -> u8 {
    match k {
        SortKey::Name => 0,
        SortKey::Size => 1,
        SortKey::Modified => 2,
        SortKey::OriginalLocation => 3,
    }
}

fn u8_to_sort_key(v: u8) -> SortKey {
    match v {
        1 => SortKey::Size,
        2 => SortKey::Modified,
        3 => SortKey::OriginalLocation,
        _ => SortKey::Name,
    }
}

fn sort_tab_view(tab: &mut Tab) {
    if tab.is_recycle && tab.sort_key == SortKey::OriginalLocation {
        let metas = &tab.recycle_meta;
        tab.listing.sort_view_by_utf16_key(tab.sort_asc, |idx| {
            metas
                .get(idx as usize)
                .map(|m| m.original_dir_utf16.as_slice())
                .unwrap_or(&[])
        });
    } else {
        let key = if !tab.is_recycle && tab.sort_key == SortKey::OriginalLocation {
            SortKey::Name
        } else {
            tab.sort_key
        };
        tab.listing.sort_view_parallel(key, tab.sort_asc);
    }
}
const FILTER_BOX_W: f32 = 190.0;
const PC_BTN_W: f32 = 72.0;
const SETTINGS_BTN_W: f32 = 30.0;
const PANE_PATH_H: f32 = 24.0;
const SEARCH_ROW_H: f32 = 38.0;
const VK_F3: u16 = 0x72;
const VK_F6: u16 = 0x75;
const VK_F7: u16 = 0x76;
const VK_OEM_5: u16 = 0xDC;
const MK_LBUTTON: u32 = 0x0001;
const NAV_BTN_W: f32 = 28.0;
const NAV_AREA_W: f32 = 132.0;

// Colors loaded dynamically from AppConfig (src/config.rs)

#[repr(C)]
#[derive(Clone, Copy)]
struct GdiRect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
#[derive(Default)]
struct GdiSize {
    cx: i32,
    cy: i32,
}

#[repr(C)]
#[derive(Default)]
struct ProcessMemoryCounters {
    cb: u32,
    page_fault_count: u32,
    peak_working_set_size: usize,
    working_set_size: usize,
    quota_peak_paged_pool_usage: usize,
    quota_paged_pool_usage: usize,
    quota_peak_non_paged_pool_usage: usize,
    quota_non_paged_pool_usage: usize,
    pagefile_usage: usize,
    peak_pagefile_usage: usize,
}

#[link(name = "kernel32")]
#[allow(non_snake_case)]
extern "system" {
    fn GetCurrentProcess() -> *mut c_void;
    fn K32GetProcessMemoryInfo(
        process: *mut c_void,
        ppsmemcounters: *mut c_void,
        cb: u32,
    ) -> i32;
    fn GlobalLock(hMem: *mut c_void) -> *mut c_void;
    fn GlobalUnlock(hMem: *mut c_void) -> i32;
    fn CloseHandle(hObject: *mut c_void) -> i32;
    fn GetLastError() -> u32;
    fn SetProcessWorkingSetSize(
        hProcess: *mut c_void,
        dwMinimumWorkingSetSize: usize,
        dwMaximumWorkingSetSize: usize,
    ) -> i32;
}

#[link(name = "gdi32")]
#[allow(non_snake_case)]
extern "system" {
    fn CreateCompatibleDC(hdc: *mut c_void) -> *mut c_void;
    fn DeleteDC(hdc: *mut c_void) -> i32;
    fn CreateCompatibleBitmap(hdc: *mut c_void, cx: i32, cy: i32) -> *mut c_void;
    fn SelectObject(hdc: *mut c_void, h: *mut c_void) -> *mut c_void;
    fn DeleteObject(ho: *mut c_void) -> i32;
    fn CreateSolidBrush(color: u32) -> *mut c_void;
    fn CreatePen(iStyle: i32, cWidth: i32, color: u32) -> *mut c_void;
    fn GetStockObject(i: i32) -> *mut c_void;
    fn GetTextExtentPoint32W(
        hdc: *mut c_void,
        lpString: *const u16,
        c: i32,
        psizl: *mut GdiSize,
    ) -> i32;
    fn RoundRect(
        hdc: *mut c_void,
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
        width: i32,
        height: i32,
    ) -> i32;
    fn CreateFontW(
        cHeight: i32,
        cWidth: i32,
        cEscapement: i32,
        cOrientation: i32,
        cWeight: i32,
        bItalic: u32,
        bUnderline: u32,
        bStrikeOut: u32,
        iCharSet: u32,
        iOutPrecision: u32,
        iClipPrecision: u32,
        iQuality: u32,
        iPitchAndFamily: u32,
        pszFaceName: *const u16,
    ) -> *mut c_void;
    fn SetBkMode(hdc: *mut c_void, mode: i32) -> i32;
    fn SetTextColor(hdc: *mut c_void, color: u32) -> u32;
    fn SetTextAlign(hdc: *mut c_void, align: u32) -> u32;
    fn ExtTextOutW(
        hdc: *mut c_void,
        x: i32,
        y: i32,
        options: u32,
        lprect: *const GdiRect,
        lpstring: *const u16,
        c: u32,
        lpdx: *const i32,
    ) -> i32;
    fn BitBlt(
        hdc: *mut c_void,
        x: i32,
        y: i32,
        cx: i32,
        cy: i32,
        hdcSrc: *mut c_void,
        x1: i32,
        y1: i32,
        rop: u32,
    ) -> i32;
    fn IntersectClipRect(hdc: *mut c_void, left: i32, top: i32, right: i32, bottom: i32) -> i32;
    fn SelectClipRgn(hdc: *mut c_void, hrgn: *mut c_void) -> i32;
}

#[link(name = "user32")]
#[allow(non_snake_case)]
extern "system" {
    fn FillRect(hdc: *mut c_void, lprc: *const GdiRect, hbr: *mut c_void) -> i32;
    fn FrameRect(hdc: *mut c_void, lprc: *const GdiRect, hbr: *mut c_void) -> i32;
    fn DrawTextW(
        hdc: *mut c_void,
        lpchText: *const u16,
        cchText: i32,
        lprc: *mut GdiRect,
        format: u32,
    ) -> i32;
    fn OpenClipboard(hWndNewOwner: *mut c_void) -> i32;
    fn GetClipboardData(uFormat: u32) -> *mut c_void;
    fn CloseClipboard() -> i32;
    fn SetCapture(hwnd: *mut c_void) -> *mut c_void;
    fn ReleaseCapture() -> i32;
    fn GetKeyState(nVirtKey: i32) -> i16;
    fn SetTimer(
        hwnd: *mut c_void,
        nIDEvent: usize,
        uElapse: u32,
        lpTimerFunc: *const c_void,
    ) -> usize;
    fn KillTimer(hwnd: *mut c_void, uIDEvent: usize) -> i32;
    fn ClientToScreen(hwnd: *mut c_void, lpPoint: *mut POINT) -> i32;
    fn ScreenToClient(hwnd: *mut c_void, lpPoint: *mut POINT) -> i32;
    fn PostMessageW(hwnd: *mut c_void, msg: u32, wparam: usize, lparam: isize) -> i32;
    fn GetGuiResources(hProcess: *mut c_void, uiFlags: u32) -> u32;
    fn AllowSetForegroundWindow(dwProcessId: u32) -> i32;
    fn TrackMouseEvent(lpEventTrack: *mut TrackMouseEventStruct) -> i32;
    fn GetSystemMetricsForDpi(nIndex: i32, dpi: u32) -> i32;
    fn IsZoomed(hwnd: *mut c_void) -> i32;
    fn SetWindowPos(
        hwnd: *mut c_void,
        hwnd_after: *mut c_void,
        x: i32,
        y: i32,
        cx: i32,
        cy: i32,
        flags: u32,
    ) -> i32;
}

#[repr(C)]
struct TrackMouseEventStruct {
    cb_size: u32,
    dw_flags: u32,
    hwnd_track: *mut c_void,
    dw_hover_time: u32,
}

#[repr(C)]
#[allow(dead_code)]
struct ShellExecuteInfoW {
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

#[link(name = "shell32")]
#[allow(non_snake_case)]
extern "system" {
    fn ShellExecuteW(
        hwnd: *mut c_void,
        lpOperation: *const u16,
        lpFile: *const u16,
        lpParameters: *const u16,
        lpDirectory: *const u16,
        nShowCmd: i32,
    ) -> isize;
    fn ShellExecuteExW(pExecInfo: *mut ShellExecuteInfoW) -> i32;
}

#[link(name = "ole32")]
#[allow(non_snake_case)]
extern "system" {
    fn CoInitializeEx(pvReserved: *mut c_void, dwCoInit: u32) -> i32;
}

#[link(name = "advapi32")]
#[allow(non_snake_case)]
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
}

#[link(name = "shlwapi")]
#[allow(non_snake_case)]
extern "system" {
    fn AssocQueryStringW(
        flags: u32,
        str_type: u32,
        pszAssoc: *const u16,
        pszExtra: *const u16,
        pszOut: *mut u16,
        pcchOut: *mut u32,
    ) -> i32;
}

fn is_process_elevated() -> bool {
    const TOKEN_QUERY: u32 = 0x0008;
    const TOKEN_ELEVATION_CLASS: u32 = 20;
    unsafe {
        let mut token: *mut c_void = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 || token.is_null() {
            return false;
        }
        let mut elevated: u32 = 0;
        let mut ret_len: u32 = 0;
        let ok = GetTokenInformation(
            token,
            TOKEN_ELEVATION_CLASS,
            &mut elevated as *mut u32 as *mut c_void,
            std::mem::size_of::<u32>() as u32,
            &mut ret_len,
        );
        CloseHandle(token);
        ok != 0 && elevated != 0
    }
}

fn gdi_object_count() -> u32 {
    unsafe { GetGuiResources(GetCurrentProcess(), 0) }
}

fn user_object_count() -> u32 {
    unsafe { GetGuiResources(GetCurrentProcess(), 1) }
}

fn peak_working_set_mb() -> f64 {
    let mut pmc = ProcessMemoryCounters {
        cb: std::mem::size_of::<ProcessMemoryCounters>() as u32,
        ..Default::default()
    };
    unsafe {
        K32GetProcessMemoryInfo(GetCurrentProcess(), &mut pmc as *mut ProcessMemoryCounters as *mut c_void, pmc.cb);
    }
    pmc.peak_working_set_size as f64 / (1024.0 * 1024.0)
}

fn query_file_assoc(ext: &str) -> Option<String> {
    const ASSOCSTR_EXECUTABLE: u32 = 2;
    let assoc_w: Vec<u16> = ext.encode_utf16().chain(std::iter::once(0)).collect();
    let mut buf = vec![0u16; 512];
    let mut len = buf.len() as u32;
    let hr = unsafe {
        AssocQueryStringW(
            0,
            ASSOCSTR_EXECUTABLE,
            assoc_w.as_ptr(),
            std::ptr::null(),
            buf.as_mut_ptr(),
            &mut len,
        )
    };
    if hr >= 0 && len > 1 {
        let actual = (len as usize).saturating_sub(1).min(buf.len());
        Some(String::from_utf16_lossy(&buf[..actual]))
    } else {
        None
    }
}

struct ShellOpenReport {
    ok: bool,
    method: &'static str,
    h_inst: usize,
    gle: u32,
    elapsed_ms: f64,
    error_msg: Option<String>,
}

struct ShellOpenOutcome {
    ok: bool,
    flash: Option<String>,
    error_msg: Option<String>,
}

unsafe fn shell_exec_once(
    hwnd: *mut c_void,
    verb: *const u16,
    file: *const u16,
    params: *const u16,
    dir: *const u16,
    flags: u32,
) -> (bool, usize, u32) {
    let mut sei = ShellExecuteInfoW {
        cb_size: std::mem::size_of::<ShellExecuteInfoW>() as u32,
        f_mask: flags,
        hwnd,
        lp_verb: verb,
        lp_file: file,
        lp_parameters: params,
        lp_directory: dir,
        n_show: 1,
        h_inst_app: std::ptr::null_mut(),
        lp_id_list: std::ptr::null_mut(),
        lp_class: std::ptr::null(),
        hkey_class: std::ptr::null_mut(),
        dw_hot_key: 0,
        h_icon_or_monitor: std::ptr::null_mut(),
        h_process: std::ptr::null_mut(),
    };
    let ok = ShellExecuteExW(&mut sei) != 0;
    let gle = if ok { 0 } else { GetLastError() };
    (ok, sei.h_inst_app as usize, gle)
}

fn open_path_with_shell(
    hwnd: HWND,
    full: &Path,
    work_dir: Option<&Path>,
    trigger: &str,
) -> ShellOpenReport {
    const SEE_MASK_FLAG_NO_UI: u32 = 0x0000_0400;
    const SEE_MASK_UNICODE: u32 = 0x0000_4000;
    const COINIT_STA_NO_DDE: u32 = 0x2 | 0x4;
    const ERROR_NO_ASSOCIATION: u32 = 1155;
    const ERROR_CANCELLED: u32 = 1223;
    const SE_ERR_NOASSOC: usize = 31;

    let t0 = Instant::now();
    let elevated = is_process_elevated();
    let raw = full.to_string_lossy();
    let clean = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    let clean_path = Path::new(clean);

    if !clean_path.exists() {
        let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
        println!(
            "[open ] {:<8} | method: precheck | ok: false | hInst:   2 | gle:    2 | admin: {:<5} | {:>5.2} ms | {} (missing)",
            trigger, elevated, elapsed_ms, clean
        );
        return ShellOpenReport {
            ok: false,
            method: "precheck",
            h_inst: 2,
            gle: 2,
            elapsed_ms,
            error_msg: Some(format!("File not found: {}", clean)),
        };
    }

    let file_w: Vec<u16> = clean.encode_utf16().chain(std::iter::once(0)).collect();
    let dir_w: Option<Vec<u16>> = work_dir.map(|d| {
        let ds = d.to_string_lossy();
        let dc = ds.strip_prefix(r"\\?\").unwrap_or(&ds);
        dc.encode_utf16().chain(std::iter::once(0)).collect()
    });
    let dir_ptr = dir_w.as_ref().map(|v| v.as_ptr()).unwrap_or(std::ptr::null());

    let (mut ok, mut h_inst, mut gle, mut method) = unsafe {
        let _ = CoInitializeEx(std::ptr::null_mut(), COINIT_STA_NO_DDE);
        let _ = AllowSetForegroundWindow(u32::MAX);
        let (o, h, e) = shell_exec_once(
            hwnd.0,
            std::ptr::null(),
            file_w.as_ptr(),
            std::ptr::null(),
            dir_ptr,
            SEE_MASK_UNICODE | SEE_MASK_FLAG_NO_UI,
        );
        (o, h, e, "default")
    };

    if !ok && gle != ERROR_CANCELLED && gle != ERROR_NO_ASSOCIATION && h_inst != SE_ERR_NOASSOC {
        let open_w: Vec<u16> = "open\0".encode_utf16().collect();
        let (o, h, e) = unsafe {
            shell_exec_once(
                hwnd.0,
                open_w.as_ptr(),
                file_w.as_ptr(),
                std::ptr::null(),
                dir_ptr,
                SEE_MASK_UNICODE | SEE_MASK_FLAG_NO_UI,
            )
        };
        if o || e != 0 {
            ok = o;
            h_inst = h;
            gle = e;
            method = "open";
        }
    }

    if !ok && (gle == ERROR_NO_ASSOCIATION || h_inst == SE_ERR_NOASSOC) {
        let openas_w: Vec<u16> = "openas\0".encode_utf16().collect();
        let (o, h, e) = unsafe {
            shell_exec_once(
                hwnd.0,
                openas_w.as_ptr(),
                file_w.as_ptr(),
                std::ptr::null(),
                dir_ptr,
                SEE_MASK_UNICODE,
            )
        };
        ok = o;
        h_inst = h;
        gle = e;
        method = "openas";
    }

    if !ok && gle != ERROR_CANCELLED {
        let exp_w: Vec<u16> = "explorer.exe\0".encode_utf16().collect();
        let param_w: Vec<u16> = format!("\"{}\"\0", clean).encode_utf16().collect();
        let (o, h, e) = unsafe {
            shell_exec_once(
                hwnd.0,
                std::ptr::null(),
                exp_w.as_ptr(),
                param_w.as_ptr(),
                std::ptr::null(),
                SEE_MASK_UNICODE,
            )
        };
        if o {
            ok = true;
            h_inst = h;
            gle = 0;
            method = "explorer";
        } else {
            gle = e;
            h_inst = h;
        }
    }

    let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
    println!(
        "[open ] {:<8} | method: {:<8} | ok: {:<5} | hInst: {:>3} | gle: {:>4} | admin: {:<5} | {:>5.2} ms | {}",
        trigger, method, ok, h_inst, gle, elevated, elapsed_ms, clean
    );

    let error_msg = if ok || gle == ERROR_CANCELLED {
        None
    } else {
        Some(format!(
            "Failed to open {} (Win32 error {}, hInst {})",
            clean_path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| clean.to_string()),
            gle,
            h_inst
        ))
    };

    ShellOpenReport {
        ok,
        method,
        h_inst,
        gle,
        elapsed_ms,
        error_msg,
    }
}

fn read_clipboard_text(hwnd: HWND) -> Option<String> {
    unsafe {
        if OpenClipboard(hwnd.0) == 0 {
            return None;
        }
        let handle = GetClipboardData(CF_UNICODETEXT);
        let result = if !handle.is_null() {
            let ptr = GlobalLock(handle) as *const u16;
            if !ptr.is_null() {
                let mut len = 0usize;
                while *ptr.add(len) != 0 && len < 4096 {
                    len += 1;
                }
                let slice = std::slice::from_raw_parts(ptr, len);
                let s = String::from_utf16_lossy(slice)
                    .trim()
                    .trim_matches('"')
                    .to_string();
                GlobalUnlock(handle);
                Some(s)
            } else {
                None
            }
        } else {
            None
        };
        CloseClipboard();
        result
    }
}

pub fn working_set_mb() -> f64 {
    let mut pmc = ProcessMemoryCounters {
        cb: std::mem::size_of::<ProcessMemoryCounters>() as u32,
        ..Default::default()
    };
    unsafe {
        K32GetProcessMemoryInfo(GetCurrentProcess(), &mut pmc as *mut ProcessMemoryCounters as *mut c_void, pmc.cb);
    }
    pmc.working_set_size as f64 / (1024.0 * 1024.0)
}

#[derive(Default)]
struct Selection {
    bits: Vec<u64>,
    count: usize,
    cursor: Option<usize>,
    anchor: Option<usize>,
}

impl Selection {
    fn reset(&mut self, entry_count: usize) {
        let words = entry_count.div_ceil(64);
        self.bits.clear();
        self.bits.resize(words, 0);
        self.count = 0;
        self.cursor = None;
        self.anchor = None;
    }

    fn clear_bits(&mut self) {
        self.bits.fill(0);
        self.count = 0;
    }

    #[inline(always)]
    fn contains(&self, entry_idx: u32) -> bool {
        let i = entry_idx as usize;
        let w = i >> 6;
        w < self.bits.len() && (self.bits[w] & (1u64 << (i & 63))) != 0
    }

    #[inline(always)]
    fn set(&mut self, entry_idx: u32, val: bool) {
        let i = entry_idx as usize;
        let w = i >> 6;
        if w >= self.bits.len() {
            return;
        }
        let mask = 1u64 << (i & 63);
        let had = (self.bits[w] & mask) != 0;
        if val && !had {
            self.bits[w] |= mask;
            self.count += 1;
        } else if !val && had {
            self.bits[w] &= !mask;
            self.count -= 1;
        }
    }

    fn select_only(&mut self, row: usize, view: &[u32]) {
        self.clear_bits();
        if let Some(&idx) = view.get(row) {
            self.set(idx, true);
            self.cursor = Some(row);
            self.anchor = Some(row);
        }
    }

    fn toggle(&mut self, row: usize, view: &[u32]) {
        if let Some(&idx) = view.get(row) {
            let now = !self.contains(idx);
            self.set(idx, now);
            self.cursor = Some(row);
            self.anchor = Some(row);
        }
    }

    fn select_range(&mut self, target_row: usize, view: &[u32], keep_existing: bool) {
        if view.is_empty() {
            return;
        }
        let target = target_row.min(view.len() - 1);
        let anchor = self.anchor.or(self.cursor).unwrap_or(0).min(view.len() - 1);
        if !keep_existing {
            self.clear_bits();
        }
        let (lo, hi) = if anchor <= target {
            (anchor, target)
        } else {
            (target, anchor)
        };
        for &idx in &view[lo..=hi] {
            self.set(idx, true);
        }
        self.anchor = Some(anchor);
        self.cursor = Some(target);
    }

    fn select_all(&mut self, view: &[u32]) {
        self.clear_bits();
        for &idx in view {
            self.set(idx, true);
        }
        if !view.is_empty() && self.cursor.is_none() {
            self.cursor = Some(0);
            self.anchor = Some(0);
        }
    }

    fn selected_indices(&self, view: &[u32]) -> Vec<u32> {
        let mut out = Vec::with_capacity(self.count);
        for &idx in view {
            if self.contains(idx) {
                out.push(idx);
            }
        }
        out
    }

    fn selected_bytes(&self, listing: &DirListing) -> u64 {
        let mut total = 0u64;
        for (wi, &word) in self.bits.iter().enumerate() {
            let mut w = word;
            let base = wi * 64;
            while w != 0 {
                let tz = w.trailing_zeros() as usize;
                let idx = base + tz;
                if idx < listing.len() {
                    total += listing.sizes[idx];
                }
                w &= w - 1;
            }
        }
        total
    }
}

fn tab_title_from_path(path: &Path) -> Vec<u16> {
    if crate::recycle::is_recycle_bin_path(path) {
        return "Recycle Bin".encode_utf16().collect();
    }
    let label = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| path.to_string_lossy().into_owned());
    label.encode_utf16().collect()
}

struct Tab {
    id: u64,
    dir: PathBuf,
    dir_norm: String,
    dir_utf16: Vec<u16>,
    title_utf16: Vec<u16>,
    listing: DirListing,
    sel: Selection,
    history: Vec<PathBuf>,
    history_pos: usize,
    filter: String,
    filter_utf16: Vec<u16>,
    sort_key: SortKey,
    sort_asc: bool,
    scroll_px: f32,
    scroll_target_px: f32,
    pending_scan: bool,
    pending_gen: u64,
    last_scan_ms: Option<f32>,
    last_sort_ms: f64,
    last_syscalls: u64,
    is_zip: bool,
    is_recycle: bool,
    recycle_meta: Vec<crate::recycle::RecycleItemMeta>,
    dir_size_state: Vec<u8>,
    max_file_size: u64,
    pending_dir: Option<PathBuf>,
    pending_push_history: bool,
    pending_history_pos: Option<usize>,
}

impl Tab {
    fn new(id: u64, dir: PathBuf) -> Self {
        let dir_utf16: Vec<u16> = dir.to_string_lossy().encode_utf16().collect();
        let title_utf16 = tab_title_from_path(&dir);
        let dir_norm = norm_path(&dir);
        Self {
            id,
            history: vec![dir.clone()],
            history_pos: 0,
            dir,
            dir_norm,
            dir_utf16,
            title_utf16,
            listing: DirListing::with_capacity(256),
            sel: Selection::default(),
            filter: String::new(),
            filter_utf16: Vec::new(),
            sort_key: SortKey::Name,
            sort_asc: true,
            scroll_px: 0.0,
            scroll_target_px: 0.0,
            pending_scan: true,
            pending_gen: 0,
            last_scan_ms: None,
            last_sort_ms: 0.0,
            last_syscalls: 0,
            is_zip: false,
            is_recycle: false,
            recycle_meta: Vec::new(),
            dir_size_state: Vec::new(),
            max_file_size: 0,
            pending_dir: None,
            pending_push_history: false,
            pending_history_pos: None,
        }
    }

    fn set_dir_meta(&mut self, dir: PathBuf) {
        self.dir_utf16 = dir.to_string_lossy().encode_utf16().collect();
        self.title_utf16 = tab_title_from_path(&dir);
        self.dir_norm = norm_path(&dir);
        self.dir = dir;
    }

    fn recompute_max_file_size(&mut self) {
        self.max_file_size = self
            .listing
            .sizes
            .iter()
            .enumerate()
            .filter(|(i, _)| !self.listing.is_dir(*i as u32))
            .map(|(_, &size)| size)
            .max()
            .unwrap_or(0);
    }
}

fn split_display_ext_u16(name: &[u16], is_dir: bool) -> (&[u16], Option<&[u16]>) {
    if is_dir || name.last() == Some(&(b'.' as u16)) {
        return (name, None);
    }
    let Some(dot) = name.iter().rposition(|&ch| ch == b'.' as u16) else {
        return (name, None);
    };
    if dot == 0 {
        return (name, None);
    }
    (&name[..dot], Some(&name[dot..]))
}

fn file_size_bar_width(size: u64, max_size: u64, max_px: i32) -> i32 {
    if size == 0 || max_size == 0 || max_px <= 0 {
        return 0;
    }
    (((size as f64 / max_size as f64) * max_px as f64).round() as i32).clamp(1, max_px)
}

#[inline]
fn chrome_body_top(show_command_bar: bool) -> f32 {
    TAB_BAR_H + TOP_BAR_H + if show_command_bar { CMD_BAR_H } else { 0.0 }
}

#[inline]
fn caption_btn_at(x: f32, y: f32, dip_w: f32) -> ToolbarHover {
    if y < 0.0 || y >= TAB_BAR_H || x < dip_w - CAPTION_AREA_W || x > dip_w {
        return ToolbarHover::None;
    }
    let rel = x - (dip_w - CAPTION_AREA_W);
    if rel < CAPTION_BTN_W {
        ToolbarHover::WinMin
    } else if rel < CAPTION_BTN_W * 2.0 {
        ToolbarHover::WinMax
    } else {
        ToolbarHover::WinClose
    }
}

#[inline]
fn tab_icon_glyph(is_recycle: bool, is_zip: bool, dir: &Path) -> u16 {
    if is_recycle {
        0xE74D
    } else if is_zip {
        0xF012
    } else if dir.parent().map(|p| p.as_os_str().is_empty()).unwrap_or(true) {
        0xEDA2
    } else {
        0xE8B7
    }
}

fn format_scan_ms(ms: f32) -> String {
    let ms = if ms.is_nan() || ms < 0.0 { 0.0 } else { ms };
    if ms < 0.1 { "<0.1 ms".to_string() } else if ms < 10.0 { format!("{ms:.1} ms") } else { format!("{:.0} ms", ms.round()) }
}

#[derive(Clone, PartialEq, Eq)]
enum FocusMode {
    List,
    AddressBar,
    FilterBox,
    InlineRename { row: usize, orig_name: String },
    BatchRename { targets: Vec<PathBuf> },
    NewFolder,
    ConfirmPermDelete { targets: Vec<PathBuf> },
    GlobalSearch,
    ArchivePassword {
        archive_path: PathBuf,
        retry_browse: Option<PathBuf>,
        retry_extract_dest: Option<PathBuf>,
        wrong_attempt: bool,
    },
    CompressZip {
        sources: Vec<PathBuf>,
        dest_dir: PathBuf,
        store_only: bool,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SidebarTarget {
    Quick(usize),
    Drive(usize),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ToolbarHover {
    None,
    NavBack,
    NavFwd,
    NavUp,
    NavRefresh,
    NewTab,
    TabClose(usize),
    WinMin,
    WinMax,
    WinClose,
    Breadcrumb(usize),
    BreadcrumbChevron(usize),
    PcSearch,
    Split,
    Preview,
    CmdBarToggle,
    Settings,
    CmdNew,
    CmdCut,
    CmdCopy,
    CmdPaste,
    CmdRename,
    CmdDelete,
    CmdSort,
    CmdTerminal,
    RecycleRestoreSel,
    RecycleRestoreAll,
    RecycleEmpty,
}

#[derive(Clone, Copy)]
struct PendingDrag {
    start_x: f32,
    start_y: f32,
    row: usize,
    pane_right: bool,
    collapse_on_up: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DropHighlight {
    Pane { right: bool },
    Row { right: bool, row: usize },
    Sidebar(SidebarTarget),
    Tab(usize),
    Shelf,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ShelfHover {
    None,
    CopyHere,
    MoveHere,
    ZipHere,
    Clear,
    Close,
    Chip(usize),
    ChipRemove(usize),
}

struct ShelfLayout {
    bar: (f32, f32, f32, f32),
    header: (f32, f32, f32, f32),
    chips_area: (f32, f32, f32, f32),
    chips: Vec<ChipHit>,
    overflow_count: usize,
    overflow_rect: Option<(f32, f32, f32, f32)>,
    btn_copy: (f32, f32, f32, f32),
    btn_move: (f32, f32, f32, f32),
    btn_zip: (f32, f32, f32, f32),
    btn_clear: (f32, f32, f32, f32),
    btn_close: (f32, f32, f32, f32),
}

#[derive(Clone, PartialEq, Eq)]
struct DropState {
    highlight: DropHighlight,
    dest_dir: PathBuf,
    is_move: bool,
}

struct GdiRenderer {
    mem_dc: *mut c_void,
    mem_bmp: *mut c_void,
    old_bmp: *mut c_void,
    buf_w: i32,
    buf_h: i32,
    font_dpi: f32,
    font_ui_face: String,
    font_mono_face: String,
    font_ui: *mut c_void,
    font_header: *mut c_void,
    font_mono: *mut c_void,
    font_status: *mut c_void,
    font_small: *mut c_void,
    font_icon: *mut c_void,
    font_icon_sm: *mut c_void,
    font_ui_h: i32,
    font_mono_h: i32,
    colors: ThemeColors,
    pen_border: *mut c_void,
    pen_accent: *mut c_void,
    br_tabbar: *mut c_void,
    br_main: *mut c_void,
    br_sidebar: *mut c_void,
    br_surface: *mut c_void,
    br_input: *mut c_void,
    br_hover: *mut c_void,
    br_select: *mut c_void,
    br_danger_bg: *mut c_void,
    br_border: *mut c_void,
    br_accent: *mut c_void,
    br_warn: *mut c_void,
    br_danger: *mut c_void,
    br_dir: *mut c_void,
    br_zip: *mut c_void,
    br_muted: *mut c_void,
    br_thumb: *mut c_void,
    br_thumb_active: *mut c_void,
    br_bar_track: *mut c_void,
    marquee_dc: std::cell::Cell<*mut c_void>,
    marquee_bmp: std::cell::Cell<*mut c_void>,
    marquee_old_bmp: std::cell::Cell<*mut c_void>,
    marquee_color: std::cell::Cell<u32>,
}

impl GdiRenderer {
    fn new(dpi: f32, cfg: &AppConfig) -> Self {
        unsafe {
            let mut r = Self {
                mem_dc: std::ptr::null_mut(),
                mem_bmp: std::ptr::null_mut(),
                old_bmp: std::ptr::null_mut(),
                buf_w: 0,
                buf_h: 0,
                font_dpi: 0.0,
                font_ui_face: cfg.font_ui.clone(),
                font_mono_face: cfg.font_mono.clone(),
                font_ui: std::ptr::null_mut(),
                font_header: std::ptr::null_mut(),
                font_mono: std::ptr::null_mut(),
                font_status: std::ptr::null_mut(),
                font_small: std::ptr::null_mut(),
                font_icon: std::ptr::null_mut(),
                font_icon_sm: std::ptr::null_mut(),
                font_ui_h: 0,
                font_mono_h: 0,
                colors: cfg.colors,
                pen_border: std::ptr::null_mut(),
                pen_accent: std::ptr::null_mut(),
                br_tabbar: std::ptr::null_mut(),
                br_main: std::ptr::null_mut(),
                br_sidebar: std::ptr::null_mut(),
                br_surface: std::ptr::null_mut(),
                br_input: std::ptr::null_mut(),
                br_hover: std::ptr::null_mut(),
                br_select: std::ptr::null_mut(),
                br_danger_bg: std::ptr::null_mut(),
                br_border: std::ptr::null_mut(),
                br_accent: std::ptr::null_mut(),
                br_warn: std::ptr::null_mut(),
                br_danger: std::ptr::null_mut(),
                br_dir: std::ptr::null_mut(),
                br_zip: std::ptr::null_mut(),
                br_muted: std::ptr::null_mut(),
                br_thumb: std::ptr::null_mut(),
                br_thumb_active: std::ptr::null_mut(),
                br_bar_track: std::ptr::null_mut(),
                marquee_dc: std::cell::Cell::new(std::ptr::null_mut()),
                marquee_bmp: std::cell::Cell::new(std::ptr::null_mut()),
                marquee_old_bmp: std::cell::Cell::new(std::ptr::null_mut()),
                marquee_color: std::cell::Cell::new(u32::MAX),
            };
            r.rebuild_brushes(cfg.colors);
            r.ensure_fonts(dpi);
            r
        }
    }

    unsafe fn free_brushes(&mut self) {
        for b in [
            self.br_tabbar,
            self.br_main,
            self.br_sidebar,
            self.br_surface,
            self.br_input,
            self.br_hover,
            self.br_select,
            self.br_danger_bg,
            self.br_border,
            self.br_accent,
            self.br_warn,
            self.br_danger,
            self.br_dir,
            self.br_zip,
            self.br_muted,
            self.br_thumb,
            self.br_thumb_active,
            self.br_bar_track,
            self.pen_border,
            self.pen_accent,
        ] {
            if !b.is_null() {
                DeleteObject(b);
            }
        }
    }

    unsafe fn rebuild_brushes(&mut self, c: ThemeColors) {
        self.free_brushes();
        self.colors = c;
        self.br_tabbar = CreateSolidBrush(c.tabbar);
        self.br_main = CreateSolidBrush(c.main);
        self.br_sidebar = CreateSolidBrush(c.sidebar);
        self.br_surface = CreateSolidBrush(c.surface);
        self.br_input = CreateSolidBrush(c.input);
        self.br_hover = CreateSolidBrush(c.hover);
        self.br_select = CreateSolidBrush(c.select);
        self.br_danger_bg = CreateSolidBrush(c.danger_bg);
        self.br_border = CreateSolidBrush(c.border);
        self.br_accent = CreateSolidBrush(c.accent);
        self.br_warn = CreateSolidBrush(c.warn);
        self.br_danger = CreateSolidBrush(c.danger);
        self.br_dir = CreateSolidBrush(c.dir);
        self.br_zip = CreateSolidBrush(c.zip);
        self.br_muted = CreateSolidBrush(c.muted);
        self.br_thumb = CreateSolidBrush(c.thumb);
        self.br_thumb_active = CreateSolidBrush(c.thumb_active);
        self.br_bar_track = CreateSolidBrush(c.bar_track);
        self.pen_border = CreatePen(0, 1, c.border);
        self.pen_accent = CreatePen(0, 1, c.accent);
    }

    unsafe fn apply_config(&mut self, cfg: &AppConfig, dpi: f32) {
        self.rebuild_brushes(cfg.colors);
        let new_tenths = (cfg.font_size * 10.0).round() as u32;
        let old_tenths = LIVE_FONT_SIZE_TENTHS.swap(new_tenths, Ordering::Relaxed);
        if self.font_ui_face != cfg.font_ui
            || self.font_mono_face != cfg.font_mono
            || old_tenths != new_tenths
        {
            self.font_ui_face = cfg.font_ui.clone();
            self.font_mono_face = cfg.font_mono.clone();
            self.font_dpi = 0.0;
        }
        self.ensure_fonts(dpi);
    }

    unsafe fn make_font(face: &str, dip_px: f32, dpi: f32, weight: i32) -> *mut c_void {
        let wide: Vec<u16> = face.encode_utf16().chain(std::iter::once(0)).collect();
        let h = -((dip_px * dpi / 96.0).round() as i32).max(10);
        CreateFontW(
            h,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            0,
            0,
            CLEARTYPE_QUALITY,
            0,
            wide.as_ptr(),
        )
    }

    unsafe fn ensure_fonts(&mut self, dpi: f32) {
        if (self.font_dpi - dpi).abs() < 0.5 && !self.font_ui.is_null() {
            return;
        }
        for f in [
            self.font_ui,
            self.font_header,
            self.font_mono,
            self.font_status,
            self.font_small,
            self.font_icon,
            self.font_icon_sm,
        ] {
            if !f.is_null() {
                DeleteObject(f);
            }
        }
        let base_fs = (LIVE_FONT_SIZE_TENTHS.load(Ordering::Relaxed) as f32 / 10.0).clamp(10.0, 18.0);
        let fs_scale = base_fs / 13.5;
        self.font_ui = Self::make_font(&self.font_ui_face, (14.0 * fs_scale).clamp(10.0, 22.0), dpi, FW_NORMAL);
        self.font_header = Self::make_font(&self.font_ui_face, (12.0 * fs_scale).clamp(9.5, 19.0), dpi, FW_SEMIBOLD);
        self.font_mono = Self::make_font(&self.font_mono_face, (12.5 * fs_scale).clamp(9.5, 20.0), dpi, FW_NORMAL);
        self.font_status = Self::make_font(&self.font_ui_face, (12.5 * fs_scale).clamp(9.5, 19.0), dpi, FW_NORMAL);
        self.font_small = Self::make_font(&self.font_ui_face, (11.0 * fs_scale).clamp(9.0, 17.0), dpi, FW_NORMAL);
        self.font_icon = Self::make_font("Segoe Fluent Icons", 13.5, dpi, FW_NORMAL);
        self.font_icon_sm = Self::make_font("Segoe Fluent Icons", 10.5, dpi, FW_NORMAL);
        let probe_dc = CreateCompatibleDC(std::ptr::null_mut());
        if !probe_dc.is_null() {
            let sample = [b'A' as u16];
            let mut sz = GdiSize::default();
            let old = SelectObject(probe_dc, self.font_ui);
            if GetTextExtentPoint32W(probe_dc, sample.as_ptr(), 1, &mut sz) != 0 {
                self.font_ui_h = sz.cy;
            }
            SelectObject(probe_dc, self.font_mono);
            if GetTextExtentPoint32W(probe_dc, sample.as_ptr(), 1, &mut sz) != 0 {
                self.font_mono_h = sz.cy;
            }
            SelectObject(probe_dc, old);
            DeleteDC(probe_dc);
        }
        self.font_dpi = dpi;
    }

    unsafe fn ensure_backbuffer(&mut self, screen_dc: *mut c_void, w: i32, h: i32) {
        let w = w.max(1);
        let h = h.max(1);
        if self.mem_dc.is_null() {
            self.mem_dc = CreateCompatibleDC(screen_dc);
            SetBkMode(self.mem_dc, TRANSPARENT);
        }
        let alloc_w = (w.max(1) + 127) & !127;
        let alloc_h = (h.max(1) + 127) & !127;
        let need_grow = w > self.buf_w || h > self.buf_h || self.mem_bmp.is_null();
        let need_shrink = self.buf_w - alloc_w >= 384 || self.buf_h - alloc_h >= 384;
        if need_grow || need_shrink {
            if !self.mem_bmp.is_null() {
                SelectObject(self.mem_dc, self.old_bmp);
                DeleteObject(self.mem_bmp);
            }
            self.mem_bmp = CreateCompatibleBitmap(screen_dc, alloc_w, alloc_h);
            self.old_bmp = SelectObject(self.mem_dc, self.mem_bmp);
            self.buf_w = alloc_w;
            self.buf_h = alloc_h;
        }
    }
}

impl Drop for GdiRenderer {
    fn drop(&mut self) {
        unsafe {
            if !self.mem_dc.is_null() {
                if !self.old_bmp.is_null() {
                    SelectObject(self.mem_dc, self.old_bmp);
                }
                if !self.mem_bmp.is_null() {
                    DeleteObject(self.mem_bmp);
                }
                DeleteDC(self.mem_dc);
            }
            let mq_dc = self.marquee_dc.get();
            if !mq_dc.is_null() {
                let mq_old = self.marquee_old_bmp.get();
                if !mq_old.is_null() {
                    SelectObject(mq_dc, mq_old);
                }
                let mq_bmp = self.marquee_bmp.get();
                if !mq_bmp.is_null() {
                    DeleteObject(mq_bmp);
                }
                DeleteDC(mq_dc);
            }
            for obj in [
                self.font_ui,
                self.font_header,
                self.font_mono,
                self.font_status,
                self.font_small,
                self.font_icon,
                self.font_icon_sm,
                self.pen_border,
                self.pen_accent,
                self.br_tabbar,
                self.br_main,
                self.br_sidebar,
                self.br_surface,
                self.br_input,
                self.br_hover,
                self.br_select,
                self.br_danger_bg,
                self.br_border,
                self.br_accent,
                self.br_warn,
                self.br_danger,
                self.br_dir,
                self.br_zip,
                self.br_muted,
                self.br_thumb,
                self.br_thumb_active,
                self.br_bar_track,
            ] {
                if !obj.is_null() {
                    DeleteObject(obj);
                }
            }
        }
    }
}

#[inline]
fn s_px(dip: f32, scale: f32) -> i32 {
    (dip * scale).round() as i32
}

#[inline]
unsafe fn fill_rect(dc: *mut c_void, l: i32, t: i32, r: i32, b: i32, br: *mut c_void) {
    let rc = GdiRect {
        left: l,
        top: t,
        right: r,
        bottom: b,
    };
    FillRect(dc, &rc, br);
}

#[inline]
unsafe fn frame_rect(dc: *mut c_void, l: i32, t: i32, r: i32, b: i32, br: *mut c_void) {
    let rc = GdiRect {
        left: l,
        top: t,
        right: r,
        bottom: b,
    };
    FrameRect(dc, &rc, br);
}

const ETO_CLIPPED: u32 = 0x0004;
const TA_LEFT: u32 = 0x0000;
const TA_RIGHT: u32 = 0x0002;
const TA_TOP: u32 = 0x0000;

#[inline]
unsafe fn draw_text(
    dc: *mut c_void,
    text: &[u16],
    l: i32,
    t: i32,
    r: i32,
    b: i32,
    flags: u32,
) {
    if text.is_empty() || r <= l || b <= t {
        return;
    }
    let mut rc = GdiRect {
        left: l,
        top: t,
        right: r,
        bottom: b,
    };
    DrawTextW(dc, text.as_ptr(), text.len() as i32, &mut rc, flags);
}

#[inline]
unsafe fn draw_text_eto_left(
    dc: *mut c_void,
    text: &[u16],
    l: i32,
    t: i32,
    r: i32,
    b: i32,
    font_h: i32,
) {
    if text.is_empty() || r <= l || b <= t {
        return;
    }
    let rc = GdiRect {
        left: l,
        top: t,
        right: r,
        bottom: b,
    };
    let y = t + ((b - t) - font_h) / 2;
    ExtTextOutW(
        dc,
        l,
        y,
        ETO_CLIPPED,
        &rc,
        text.as_ptr(),
        text.len() as u32,
        std::ptr::null(),
    );
}

#[inline]
unsafe fn draw_text_eto_right(
    dc: *mut c_void,
    text: &[u16],
    l: i32,
    t: i32,
    r: i32,
    b: i32,
    font_h: i32,
) {
    if text.is_empty() || r <= l || b <= t {
        return;
    }
    let rc = GdiRect {
        left: l,
        top: t,
        right: r,
        bottom: b,
    };
    let y = t + ((b - t) - font_h) / 2;
    SetTextAlign(dc, TA_RIGHT | TA_TOP);
    ExtTextOutW(
        dc,
        r,
        y,
        ETO_CLIPPED,
        &rc,
        text.as_ptr(),
        text.len() as u32,
        std::ptr::null(),
    );
    SetTextAlign(dc, TA_LEFT | TA_TOP);
}

fn char_to_byte(s: &str, char_idx: usize) -> usize {
    s.char_indices()
        .nth(char_idx)
        .map(|(b, _)| b)
        .unwrap_or(s.len())
}

struct AppState {
    hwnd: HWND,
    gdi: GdiRenderer,
    worker: IoWorker,
    ops: FileOpsWorker,
    watcher: DirWatcher,
    icons: IconCache,
    dir_sizes: DirSizeWorker,
    search: SearchEngine,
    search_index_started: bool,
    search_query: String,
    search_query_utf16: Vec<u16>,
    search_state: SearchUpdate,
    search_cursor: usize,
    search_scroll: usize,
    search_hovered: Option<usize>,
    config: AppConfig,
    sidebar: SidebarData,
    show_sidebar: bool,
    sidebar_w: f32,
    split_ratio: f32,
    dragging_splitter: u8,
    hover_splitter: u8,
    show_preview: bool,
    show_command_bar: bool,
    quick_look: bool,
    preview_scroll: usize,
    preview_w: f32,
    col_name_w: f32,
    col_size_w: f32,
    col_date_w: f32,
    col_orig_w: f32,
    folder_sorts: std::collections::HashMap<String, (SortKey, bool)>,
    preview_worker: crate::preview::PreviewWorker,
    preview_req_path: Option<PathBuf>,
    preview_data: crate::preview::PreviewData,
    history: crate::history::UndoHistory,
    tabs: Vec<Tab>,
    active_tab: usize,
    right_tab: Option<Tab>,
    right_active: bool,
    next_tab_id: u64,
    focus: FocusMode,
    addr_edit: String,
    addr_edit_utf16: Vec<u16>,
    addr_select_all: bool,
    addr_ac_matches: Vec<String>,
    addr_ac_idx: usize,
    inline_text: String,
    inline_utf16: Vec<u16>,
    inline_select_len: usize,
    inline_cursor: usize,
    cut_dir: Option<PathBuf>,
    cut_all: bool,
    cut_names: HashSet<Vec<u16>>,
    pending_select_name: Option<String>,
    last_extract_req: Option<(PathBuf, PathBuf)>,
    hovered_row: Option<usize>,
    hovered_pane_right: bool,
    mouse_in_right: bool,
    hovered_tab: Option<usize>,
    hovered_sidebar: Option<SidebarTarget>,
    hovered_toolbar: ToolbarHover,
    pressed_toolbar: ToolbarHover,
    hovered_header: Option<(bool, SortKey)>,
    pressed_header: Option<(bool, SortKey)>,
    shell_open_results: std::sync::Arc<std::sync::Mutex<Vec<ShellOpenOutcome>>>,
    crumb_hits: Vec<(f32, f32, PathBuf, usize)>,
    crumb_chev_hits: Vec<CrumbChevHit>,
    dragging_thumb: bool,
    dragging_pane_right: bool,
    drag_offset_y: f32,
    sidebar_scroll_px: f32,
    dragging_sidebar_thumb: bool,
    sidebar_drag_offset_y: f32,
    closed_tabs: Vec<PathBuf>,
    dragging_tab: Option<(usize, f32, bool)>,
    pending_drag: Option<PendingDrag>,
    marquee: Option<MarqueeDrag>,
    drop_state: Option<DropState>,
    drop_registered: bool,
    px_w: u32,
    px_h: u32,
    dpi: f32,
    last_error: Option<String>,
    status_flash: Option<String>,
    suppress_watch_until: Option<Instant>,
    startup_t0: Instant,
    init_ms: f64,
    nav_t0: Option<Instant>,
    last_dispatch_ms: f64,
    last_render_ms: f64,
    last_ram_mb: f64,
    first_window_logged: bool,
    first_data_pending_paint: bool,
    first_data_logged: bool,
    status_utf16: Vec<u16>,
    status_right_utf16: Vec<u16>,
    shelf_open: bool,
    shelf_items: Vec<PathBuf>,
    shelf_hover: ShelfHover,
    smooth_scroll_active: bool,
    last_scroll_tick: Instant,
    mouse_tracked: bool,
    folder_views: std::collections::HashMap<String, (f32, Option<String>)>,
    deferred_initial_dir_sizes: Option<DeferredDirSizes>,
}

type RectF = (f32, f32, f32, f32);
type ChipHit = (usize, RectF, RectF);
type CrumbChevHit = (f32, f32, i32, i32, PathBuf, usize, Option<String>);
type DeferredDirSizes = (u64, u64, Vec<(u32, PathBuf)>);

impl AppState {
    #[inline]
    fn shelf_height(&self) -> f32 {
        if self.shelf_open { SHELF_H } else { 0.0 }
    }

    #[inline]
    fn status_height(&self) -> f32 {
        if self.config.show_statusbar
            || matches!(self.focus, FocusMode::ConfirmPermDelete { .. })
            || self.ops.progress().is_active()
        {
            STATUS_H
        } else {
            0.0
        }
    }

    #[inline]
    fn list_bottom(&self) -> f32 {
        (self.dip_h() - self.status_height() - self.shelf_height()).max(self.list_top())
    }

    fn arm_mouse_leave(&mut self) {
        if !self.mouse_tracked {
            let mut tme = TrackMouseEventStruct {
                cb_size: std::mem::size_of::<TrackMouseEventStruct>() as u32,
                dw_flags: TME_LEAVE,
                hwnd_track: self.hwnd.0,
                dw_hover_time: 0,
            };
            unsafe {
                if TrackMouseEvent(&mut tme) != 0 {
                    self.mouse_tracked = true;
                }
            }
        }
    }

    fn clear_hover_states(&mut self) {
        let changed = self.hovered_row.is_some()
            || self.hovered_tab.is_some()
            || self.hovered_sidebar.is_some()
            || self.hovered_toolbar != ToolbarHover::None
            || self.shelf_hover != ShelfHover::None;
        self.hovered_row = None;
        self.hovered_tab = None;
        self.hovered_sidebar = None;
        self.hovered_toolbar = ToolbarHover::None;
        self.shelf_hover = ShelfHover::None;
        if changed {
            self.invalidate();
        }
    }

    fn cancel_active_drags(&mut self) -> bool {
        self.cancel_active_drags_inner(true)
    }

    fn cancel_active_drags_inner(&mut self, release_capture: bool) -> bool {
        let mut changed = false;
        let mut had_capture = false;
        if self.dragging_splitter != 0 {
            self.dragging_splitter = 0;
            changed = true;
            had_capture = true;
        }
        if self.dragging_thumb {
            self.dragging_thumb = false;
            changed = true;
            had_capture = true;
        }
        if self.dragging_sidebar_thumb {
            self.dragging_sidebar_thumb = false;
            changed = true;
            had_capture = true;
        }
        if self.dragging_tab.take().is_some() {
            changed = true;
            had_capture = true;
        }
        if self.pending_drag.take().is_some() {
            changed = true;
        }
        if self.marquee.take().is_some() {
            unsafe {
                KillTimer(self.hwnd.0, MARQUEE_TIMER_ID);
            }
            changed = true;
            had_capture = true;
        }
        if self.drop_state.take().is_some() {
            self.refresh_status_text();
            changed = true;
        }
        if changed {
            unsafe {
                if release_capture && had_capture {
                    ReleaseCapture();
                }
            }
            self.invalidate();
            unsafe {
                let _ = UpdateWindow(self.hwnd);
            }
        }
        changed
    }

    fn start_smooth_scroll(&mut self) {
        if !self.smooth_scroll_active {
            self.smooth_scroll_active = true;
            self.last_scroll_tick = Instant::now()
                .checked_sub(Duration::from_millis(12))
                .unwrap_or_else(Instant::now);
            unsafe {
                SetTimer(self.hwnd.0, SMOOTH_SCROLL_TIMER_ID, 8, std::ptr::null());
            }
        }
    }

    fn tick_smooth_scroll(&mut self) {
        let now = Instant::now();
        let dt = now
            .duration_since(self.last_scroll_tick)
            .as_secs_f32()
            .clamp(0.001, 0.05);
        self.last_scroll_tick = now;
        let alpha = 1.0 - (-22.0 * dt).exp();

        let list_h = self.list_height();
        let mut still_moving = false;
        let mut moved = false;

        let step_tab = |t: &mut Tab, moved: &mut bool, still_moving: &mut bool| {
            let max_s = (t.listing.view.len() as f32 * live_row_h() - list_h).max(0.0);
            t.scroll_target_px = t.scroll_target_px.clamp(0.0, max_s);
            let diff = t.scroll_target_px - t.scroll_px;
            if diff.abs() <= 0.35 {
                if (t.scroll_px - t.scroll_target_px).abs() > 0.001 {
                    t.scroll_px = t.scroll_target_px;
                    *moved = true;
                }
            } else {
                t.scroll_px = (t.scroll_px + diff * alpha).clamp(0.0, max_s);
                *moved = true;
                *still_moving = true;
            }
        };

        step_tab(&mut self.tabs[self.active_tab], &mut moved, &mut still_moving);
        if let Some(rt) = &mut self.right_tab {
            step_tab(rt, &mut moved, &mut still_moving);
        }

        if !still_moving && self.smooth_scroll_active {
            self.smooth_scroll_active = false;
            unsafe {
                KillTimer(self.hwnd.0, SMOOTH_SCROLL_TIMER_ID);
            }
        }
        if moved {
            self.invalidate();
        }
    }

    fn save_current_folder_view(&mut self) {
        let t = self.tab();
        if t.dir_norm.is_empty() || t.pending_scan {
            return;
        }
        let cursor_name = t
            .sel
            .cursor
            .and_then(|r| t.listing.view.get(r).copied())
            .map(|idx| String::from_utf16_lossy(t.listing.name_of(idx)));
        let key = t.dir_norm.clone();
        let scroll = t.scroll_target_px.max(0.0);
        if self.folder_views.len() >= 256 && !self.folder_views.contains_key(&key) {
            if let Some(old_k) = self.folder_views.keys().next().cloned() {
                self.folder_views.remove(&old_k);
            }
        }
        self.folder_views.insert(key, (scroll, cursor_name));
    }

    fn toggle_shelf(&mut self) {
        self.shelf_open = !self.shelf_open;
        if !self.shelf_open {
            self.shelf_hover = ShelfHover::None;
        }
        let max_s = self.max_scroll();
        let t = self.tab_mut();
        if t.scroll_px > max_s {
            t.scroll_px = max_s;
        }
        if t.scroll_target_px > max_s {
            t.scroll_target_px = max_s;
        }
        self.status_flash = Some(if self.shelf_open {
            format!(
                "Drop Shelf open ({} staged) ? drop items or Ctrl+Shift+D to add",
                self.shelf_items.len()
            )
        } else if self.shelf_items.is_empty() {
            "Drop Shelf closed".into()
        } else {
            format!(
                "Drop Shelf hidden ({} staged ? Ctrl+Shift+B to reopen)",
                self.shelf_items.len()
            )
        });
        self.refresh_status_text();
        self.invalidate();
    }

    fn shelf_add_paths(&mut self, paths: Vec<PathBuf>) -> usize {
        let mut added = 0usize;
        for p in paths {
            let pn = norm_path(&p);
            if !self.shelf_items.iter().any(|e| norm_path(e) == pn) {
                self.shelf_items.push(p);
                added += 1;
            }
        }
        if added > 0 && !self.shelf_open {
            self.shelf_open = true;
        }
        added
    }

    fn shelf_add_selected(&mut self) {
        if self.tab().is_zip {
            self.status_flash = Some("Extract files before staging them to the Drop Shelf".into());
            self.refresh_status_text();
            self.invalidate();
            return;
        }
        let paths = self.selected_paths();
        if paths.is_empty() {
            if !self.shelf_open {
                self.shelf_open = true;
            }
            self.status_flash = Some("Select files or folders to add to Drop Shelf".into());
            self.refresh_status_text();
            self.invalidate();
            return;
        }
        let added = self.shelf_add_paths(paths);
        self.status_flash = Some(if added > 0 {
            format!(
                "Staged {} item(s) on Drop Shelf ({} total)",
                added,
                self.shelf_items.len()
            )
        } else {
            format!(
                "Selection already on Drop Shelf ({} total)",
                self.shelf_items.len()
            )
        });
        self.last_error = None;
        self.refresh_status_text();
        self.invalidate();
    }

    fn shelf_layout_dip(&self) -> Option<ShelfLayout> {
        if !self.shelf_open {
            return None;
        }
        let w = self.dip_w();
        let sy2 = (self.dip_h() - self.status_height()).max(self.body_top());
        let sy1 = (sy2 - SHELF_H).max(self.body_top());
        let by1 = sy1 + 8.0;
        let by2 = (sy2 - 8.0).max(by1 + 16.0);

        let mut rx = (w - 10.0).max(160.0);
        let btn_close = (rx - 24.0, by1, rx, by2);
        rx -= 30.0;
        let btn_clear = (rx - 50.0, by1, rx, by2);
        rx -= 56.0;
        let btn_zip = (rx - 68.0, by1, rx, by2);
        rx -= 74.0;
        let btn_move = (rx - 78.0, by1, rx, by2);
        rx -= 84.0;
        let btn_copy = (rx - 78.0, by1, rx, by2);
        rx -= 88.0;

        let header = (10.0, by1, 106.0, by2);
        let chips_l = 114.0;
        let chips_r = rx.max(chips_l);
        let mut chips = Vec::new();
        let mut cx = chips_l;
        let mut overflow_count = 0usize;
        let mut overflow_rect = None;
        let total = self.shelf_items.len();

        for (i, p) in self.shelf_items.iter().enumerate() {
            let name_chars = p
                .file_name()
                .map(|n| n.to_string_lossy().chars().count())
                .unwrap_or_else(|| p.to_string_lossy().chars().count());
            let chip_w = (name_chars.min(18) as f32 * 6.8 + 34.0).clamp(68.0, 152.0);
            let reserve = if i + 1 < total { 64.0 } else { 0.0 };
            if cx + chip_w + reserve > chips_r {
                overflow_count = total - i;
                if chips_r - cx >= 46.0 {
                    overflow_rect = Some((cx, by1, (cx + 60.0).min(chips_r), by2));
                }
                break;
            }
            let rect = (cx, by1, cx + chip_w, by2);
            let close_rect = (cx + chip_w - 20.0, by1, cx + chip_w, by2);
            chips.push((i, rect, close_rect));
            cx += chip_w + 6.0;
        }

        Some(ShelfLayout {
            bar: (0.0, sy1, w, sy2),
            header,
            chips_area: (chips_l, by1, chips_r, by2),
            chips,
            overflow_count,
            overflow_rect,
            btn_copy,
            btn_move,
            btn_zip,
            btn_clear,
            btn_close,
        })
    }

    fn shelf_hit_test(&self, x: f32, y: f32) -> ShelfHover {
        let Some(lay) = self.shelf_layout_dip() else {
            return ShelfHover::None;
        };
        if !pt_in_rect(x, y, lay.bar) {
            return ShelfHover::None;
        }
        if pt_in_rect(x, y, lay.btn_close) {
            return ShelfHover::Close;
        }
        if pt_in_rect(x, y, lay.btn_clear) {
            return ShelfHover::Clear;
        }
        if pt_in_rect(x, y, lay.btn_zip) {
            return ShelfHover::ZipHere;
        }
        if pt_in_rect(x, y, lay.btn_move) {
            return ShelfHover::MoveHere;
        }
        if pt_in_rect(x, y, lay.btn_copy) {
            return ShelfHover::CopyHere;
        }
        for (idx, rect, close_rect) in &lay.chips {
            if pt_in_rect(x, y, *close_rect) {
                return ShelfHover::ChipRemove(*idx);
            }
            if pt_in_rect(x, y, *rect) {
                return ShelfHover::Chip(*idx);
            }
        }
        ShelfHover::None
    }

    fn shelf_existing_items(&self) -> Vec<PathBuf> {
        self.shelf_items
            .iter()
            .filter(|p| p.exists())
            .cloned()
            .collect()
    }

    fn shelf_action_transfer(&mut self, is_move: bool) {
        if self.shelf_items.is_empty() {
            return;
        }
        if self.tab().is_zip {
            self.status_flash = Some("Active folder is a read-only archive".into());
            self.refresh_status_text();
            self.invalidate();
            return;
        }
        let dest_dir = self.tab().dir.clone();
        let dest_norm = norm_path(&dest_dir);
        let filtered: Vec<PathBuf> = self
            .shelf_existing_items()
            .into_iter()
            .filter(|src| {
                let sn = norm_path(src);
                if sn == dest_norm {
                    return false;
                }
                if is_move {
                    if let Some(p) = src.parent() {
                        if norm_path(p) == dest_norm {
                            return false;
                        }
                    }
                }
                true
            })
            .collect();
        if filtered.is_empty() {
            self.status_flash = Some(if is_move {
                "Staged items are already in this folder or missing".into()
            } else {
                "No valid staged items found on disk".into()
            });
            self.refresh_status_text();
            self.invalidate();
            return;
        }
        let started = if is_move {
            self.ops.start_move_paths(filtered, dest_dir)
        } else {
            self.ops.start_copy_paths(filtered, dest_dir)
        };
        if started {
            if is_move {
                self.shelf_items.clear();
            }
            self.status_flash = None;
            self.last_error = None;
            self.start_op_timer();
        } else {
            self.status_flash = Some("Another file operation is already running".into());
        }
        self.refresh_status_text();
        self.invalidate();
    }

    fn shelf_action_zip(&mut self) {
        if self.shelf_items.is_empty() {
            return;
        }
        if self.tab().is_zip {
            self.status_flash = Some("Active folder is a read-only archive".into());
            self.refresh_status_text();
            self.invalidate();
            return;
        }
        let sources = self.shelf_existing_items();
        if sources.is_empty() {
            self.status_flash = Some("No valid staged items found on disk".into());
            self.refresh_status_text();
            self.invalidate();
            return;
        }
        let dest_dir = self.tab().dir.clone();
        let dest_zip = choose_unique_zip_path(&dest_dir, &sources);
        if self.ops.start_compress_zip(sources, dest_zip, false) {
            self.status_flash = None;
            self.last_error = None;
            self.start_op_timer();
        } else {
            self.status_flash = Some("Another file operation is already running".into());
        }
        self.refresh_status_text();
        self.invalidate();
    }

    fn handle_shelf_click(&mut self, x: f32, y: f32) -> bool {
        let Some(lay) = self.shelf_layout_dip() else {
            return false;
        };
        if !pt_in_rect(x, y, lay.bar) {
            return false;
        }
        match self.shelf_hit_test(x, y) {
            ShelfHover::Close => self.toggle_shelf(),
            ShelfHover::Clear => {
                if !self.shelf_items.is_empty() {
                    self.shelf_items.clear();
                    self.shelf_hover = ShelfHover::None;
                    self.status_flash = Some("Cleared Drop Shelf".into());
                    self.refresh_status_text();
                    self.invalidate();
                }
            }
            ShelfHover::CopyHere => self.shelf_action_transfer(false),
            ShelfHover::MoveHere => self.shelf_action_transfer(true),
            ShelfHover::ZipHere => self.shelf_action_zip(),
            ShelfHover::ChipRemove(idx) => {
                if idx < self.shelf_items.len() {
                    self.shelf_items.remove(idx);
                    self.shelf_hover = ShelfHover::None;
                    self.status_flash = Some(format!(
                        "Removed item from Drop Shelf ({} remaining)",
                        self.shelf_items.len()
                    ));
                    self.refresh_status_text();
                    self.invalidate();
                }
            }
            ShelfHover::Chip(idx) => {
                if let Some(p) = self.shelf_items.get(idx).cloned() {
                    if let Some(parent) = p.parent() {
                        self.pending_select_name = p
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned());
                        self.status_flash = None;
                        self.navigate(parent.to_path_buf(), true);
                    }
                }
            }
            ShelfHover::None => {}
        }
        true
    }
    #[inline]
    fn is_split(&self) -> bool {
        self.right_tab.is_some()
    }

    #[inline]
    fn tab(&self) -> &Tab {
        if self.right_active {
            if let Some(rt) = &self.right_tab {
                return rt;
            }
        }
        &self.tabs[self.active_tab]
    }

    #[inline]
    fn tab_mut(&mut self) -> &mut Tab {
        if let (true, Some(rt)) = (self.right_active, self.right_tab.as_mut()) {
            return rt;
        }
        &mut self.tabs[self.active_tab]
    }

    #[inline]
    fn px(&self, dip: f32) -> i32 {
        (dip * self.dpi / 96.0).round() as i32
    }

    fn dip_w(&self) -> f32 {
        self.px_w as f32 * 96.0 / self.dpi
    }

    fn dip_h(&self) -> f32 {
        self.px_h as f32 * 96.0 / self.dpi
    }

    fn toolbar_top(&self) -> f32 {
        TAB_BAR_H
    }

    fn cmd_bar_top(&self) -> f32 {
        TAB_BAR_H + TOP_BAR_H
    }

    fn body_top(&self) -> f32 {
        chrome_body_top(self.show_command_bar)
    }

    fn has_recycle_bar(&self) -> bool {
        self.tab().is_recycle
    }

    fn recycle_bar_top(&self) -> f32 {
        self.body_top() + if self.is_split() { PANE_PATH_H } else { 0.0 }
    }

    fn recycle_bar_layout_dip(
        &self,
    ) -> Option<(
        RectF,
        RectF,
        RectF,
        RectF,
    )> {
        if !self.has_recycle_bar() {
            return None;
        }
        let x1 = self.pane_left();
        let x2 = self.pane_right();
        if x2 - x1 < 220.0 {
            return None;
        }
        let y1 = self.recycle_bar_top();
        let y2 = y1 + RECYCLE_BAR_H;
        let by1 = y1 + 6.0;
        let by2 = y2 - 6.0;

        let mut rx = x2 - 12.0;
        let btn_empty = (rx - 124.0, by1, rx, by2);
        rx -= 132.0;
        let btn_restore_all = (rx - 92.0, by1, rx, by2);
        rx -= 100.0;
        let btn_restore_sel = (rx - 114.0, by1, rx, by2);

        Some(((x1, y1, x2, y2), btn_restore_sel, btn_restore_all, btn_empty))
    }

    fn pane_header_top(&self) -> f32 {
        self.recycle_bar_top() + if self.has_recycle_bar() { RECYCLE_BAR_H } else { 0.0 }
    }

    fn list_top(&self) -> f32 {
        self.pane_header_top() + HEADER_H
    }

    fn pane_left(&self) -> f32 {
        if self.show_sidebar && self.dip_w() > 540.0 {
            let max_w = (self.dip_w() * 0.45).clamp(140.0, 420.0);
            self.sidebar_w.clamp(140.0, max_w).round()
        } else {
            0.0
        }
    }

    fn preview_pane_w(&self) -> f32 {
        if self.show_preview && self.dip_w() > 680.0 {
            let max_w = ((self.dip_w() - self.pane_left()) * 0.48).clamp(180.0, 520.0);
            self.preview_w.clamp(180.0, max_w).round()
        } else {
            0.0
        }
    }

    fn pane_right(&self) -> f32 {
        (self.dip_w() - self.preview_pane_w()).max(self.pane_left() + 120.0)
    }

    fn update_marquee(&mut self, allow_scroll: bool) {
        let Some(mq_ref) = self.marquee.as_ref() else {
            return;
        };
        let list_top = self.list_top();
        let list_bot = self.list_bottom();
        let pane_right = mq_ref.pane_right;
        let cur_y = mq_ref.cur_y;
        let moved = (mq_ref.cur_x - mq_ref.start_x).abs() >= 4.0
            || (mq_ref.cur_y - mq_ref.start_y).abs() >= 4.0;
        if allow_scroll {
            let edge = 24.0_f32.min(((list_bot - list_top) * 0.2).max(0.0));
            let scroll_top = list_top + edge;
            let scroll_bot = list_bot - edge;
            if !moved || (cur_y >= scroll_top && cur_y <= scroll_bot) {
                return;
            }
            self.set_active_pane(pane_right);
            let old_scroll = self.tab().scroll_px;
            if cur_y < scroll_top {
                let step = ((scroll_top - cur_y) * 0.30).clamp(3.0, live_row_h() * 1.6);
                let v = (old_scroll - step).max(0.0);
                let t = self.tab_mut();
                t.scroll_px = v;
                t.scroll_target_px = v;
            } else {
                let step = ((cur_y - scroll_bot) * 0.30).clamp(3.0, live_row_h() * 1.6);
                let max_s = self.max_scroll();
                let v = (old_scroll + step).min(max_s);
                let t = self.tab_mut();
                t.scroll_px = v;
                t.scroll_target_px = v;
            }
            if (self.tab().scroll_px - old_scroll).abs() < 0.01 {
                return;
            }
        } else {
            self.set_active_pane(pane_right);
        }

        let (p_left, p_right) = self.pane_bounds_dip(pane_right);
        let (_, _, _, _, _, table_right) = pane_columns_ext(
            p_left,
            p_right,
            self.col_name_w,
            self.col_size_w,
            self.col_date_w,
            self.tab().is_recycle,
        );
        let cur_scroll = self.tab().scroll_px;
        let (start_x, start_y, cur_x, start_scroll, additive, base_bits, base_count) = {
            let mq = self.marquee.as_ref().unwrap();
            (
                mq.start_x,
                mq.start_y,
                mq.cur_x,
                mq.start_scroll,
                mq.additive,
                if mq.additive { mq.base_bits.clone() } else { Vec::new() },
                mq.base_count,
            )
        };
        if (cur_x - start_x).abs() >= 4.0 || (cur_y - start_y).abs() >= 4.0 {
            let min_x = start_x.min(cur_x);
            let max_x = start_x.max(cur_x);
            let touches_rows = min_x <= table_right + 2.0 && max_x >= p_left + 4.0;
            let vy0 = start_y - list_top + start_scroll;
            let vy1 = cur_y.clamp(list_top, list_bot.max(list_top)) - list_top + cur_scroll;
            let min_vy = vy0.min(vy1);
            let max_vy = vy0.max(vy1);
            let t = self.tab_mut();
            let len = t.listing.view.len();
            if additive {
                t.sel.bits = base_bits;
                t.sel.count = base_count;
            } else {
                t.sel.clear_bits();
                t.sel.cursor = None;
                t.sel.anchor = None;
            }
            if touches_rows && len > 0 && max_vy >= 0.0 {
                let r0 = (min_vy.max(0.0) / live_row_h()).floor() as usize;
                let r1 = (max_vy.max(0.0) / live_row_h()).floor() as usize;
                if r0 < len {
                    let hi = r1.min(len - 1);
                    if additive {
                        t.sel.anchor = Some(r0);
                        t.sel.select_range(hi, &t.listing.view, true);
                    } else {
                        t.sel.select_only(r0, &t.listing.view);
                        if hi > r0 {
                            t.sel.select_range(hi, &t.listing.view, false);
                        }
                    }
                }
            }
            self.refresh_status_text();
        }
        self.invalidate();
    }

    fn splitter_hit(&self, x: f32, y: f32) -> u8 {
        let top = self.body_top();
        let bot = self.list_bottom();
        if y < top || y > bot {
            return 0;
        }
        let pl = self.pane_left();
        if pl > 0.0 && (x - pl).abs() <= 4.5 {
            return 1; // Sidebar divider
        }
        let pr = self.pane_right();
        if self.preview_pane_w() > 0.0 && (x - pr).abs() <= 4.5 {
            return 3; // Preview divider
        }
        let hdr_top = self.pane_header_top();
        let hdr_bot = self.list_top();
        if y >= hdr_top && y <= hdr_bot && x >= pl && x <= pr {
            let (p_left, p_right) = if self.is_split() {
                let mid = (pl + (pr - pl) * self.split_ratio).floor();
                if x < mid { (pl, mid - 1.0) } else { (mid + 1.0, pr) }
            } else {
                (pl, pr)
            };
            let (show_date, size_left, date_left, date_right, orig_col, _) = pane_columns_ext(
                p_left,
                p_right,
                self.col_name_w,
                self.col_size_w,
                self.col_date_w,
                self.tab().is_recycle,
            );
            if let Some((_, orig_right)) = orig_col {
                if (x - orig_right).abs() <= 6.5 {
                    return 7; // Original Location right divider
                }
            }
            if show_date && (x - date_right).abs() <= 6.5 {
                return 6; // Modified / Date Deleted right divider
            }
            if show_date && (x - date_left).abs() <= 6.5 {
                return 5; // Size / Modified divider
            }
            if (x - size_left).abs() <= 6.5 {
                return 4; // Name / Size divider
            }
        }
        if self.is_split() {
            let mid = (pl + (pr - pl) * self.split_ratio).floor();
            if (x - mid).abs() <= 4.5 {
                return 2; // Dual-pane divider
            }
        }
        0
    }

    fn pane_bounds_dip(&self, is_right: bool) -> (f32, f32) {
        let pl = self.pane_left();
        let w = self.pane_right();
        if self.is_split() {
            let mid = (pl + (w - pl) * self.split_ratio).floor();
            if is_right {
                (mid + 1.0, w)
            } else {
                (pl, mid)
            }
        } else {
            (pl, w)
        }
    }

    fn scroll_preview(&mut self, delta_lines: isize) {
        let total = match &self.preview_data.content {
            crate::preview::PreviewContent::Text { lines, .. } => lines.len(),
            _ => 0,
        };
        if total == 0 {
            self.preview_scroll = 0;
            return;
        }
        let max_sc = total.saturating_sub(1);
        self.preview_scroll = (self.preview_scroll as isize + delta_lines).clamp(0, max_sc as isize) as usize;
        self.invalidate();
    }

    fn sync_preview_selection(&mut self) {
        if !self.show_preview && !self.quick_look {
            return;
        }
        let target: Option<PathBuf> = {
            let tab = self.tab();
            if tab.is_zip {
                None
            } else if tab.is_recycle {
                tab.sel
                    .cursor
                    .filter(|&c| c < tab.listing.view.len())
                    .and_then(|cur| tab.recycle_meta.get(tab.listing.view[cur] as usize))
                    .filter(|m| !m.is_dir)
                    .map(|m| m.data_path.clone())
            } else if let Some(cur) = tab.sel.cursor.filter(|&c| c < tab.listing.view.len()) {
                let idx = tab.listing.view[cur];
                let name = String::from_utf16_lossy(tab.listing.name_of(idx));
                Some(tab.dir.join(name))
            } else {
                None
            }
        };
        if target == self.preview_req_path {
            return;
        }
        self.preview_scroll = 0;
        self.preview_req_path = target.clone();
        match target {
            Some(p) => {
                self.preview_worker.request(p);
            }
            None => {
                self.preview_worker.cancel();
                self.preview_data = crate::preview::PreviewData::default();
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_preview_pane(
        gdi: &GdiRenderer,
        preview: &crate::preview::PreviewData,
        scroll: usize,
        dc: *mut c_void,
        scale: f32,
        x0: f32,
        x1: f32,
        top: f32,
        bot: f32,
        is_overlay: bool,
    ) {
        if x1 - x0 <= 2.0 {
            return;
        }
        let fmt_sz = |bytes: u64| -> String {
            let mut buf = [0u16; 24];
            let n = format_size_u16(bytes, &mut buf);
            String::from_utf16_lossy(&buf[..n])
        };
        let sx0 = (x0 * scale).round() as i32;
        let sx1 = (x1 * scale).round() as i32;
        let sy0 = (top * scale).round() as i32;
        let sy1 = (bot * scale).round() as i32;
        let pad = (12.0 * scale).round() as i32;
        let inner_l = sx0 + pad;
        let inner_r = (sx1 - pad).max(inner_l + 10);

        unsafe {
            if is_overlay {
                let rad = (10.0 * scale).round() as i32;
                crate::preview::draw_quicklook_box(
                    dc,
                    sx0,
                    sy0,
                    sx1,
                    sy1,
                    gdi.colors.surface,
                    gdi.colors.accent,
                    rad,
                );
            } else {
                SelectObject(dc, gdi.pen_border);
                crate::preview::draw_divider_line(dc, sx0, sy0, sy1);
            }

            let mut cy = sy0 + pad;
            let row_h_hdr = (22.0 * scale).round() as i32;
            let row_h_sub = (18.0 * scale).round() as i32;
            let row_h_code = (16.0 * scale).round() as i32;

            let title = if preview.name.is_empty() {
                "Quick Preview (Alt+P)"
            } else {
                preview.name.as_str()
            };
            SelectObject(dc, gdi.font_header);
            SetTextColor(dc, gdi.colors.text);
            crate::preview::draw_clipped_text(dc, title, inner_l, cy, inner_r, cy + row_h_hdr);
            cy += row_h_hdr + (2.0 * scale).round() as i32;

            let meta_line = match &preview.content {
                crate::preview::PreviewContent::Empty => "Select a file to preview".to_string(),
                crate::preview::PreviewContent::Folder { item_count, truncated } => {
                    if *truncated {
                        "Folder  |  5,000+ items".to_string()
                    } else {
                        format!("Folder  |  {item_count} items")
                    }
                }
                crate::preview::PreviewContent::Image { orig_w, orig_h, .. } => {
                    format!("{} x {} px  |  {}", orig_w, orig_h, fmt_sz(preview.size))
                }
                crate::preview::PreviewContent::Text { lines, truncated } => {
                    let suffix = if *truncated { "+" } else { "" };
                    if scroll > 0 {
                        format!(
                            "Text  |  {}  |  Line {} / {}{}",
                            fmt_sz(preview.size),
                            scroll + 1,
                            lines.len(),
                            suffix
                        )
                    } else {
                        format!(
                            "Text  |  {}  |  {}{} lines  (Wheel/PgDn to scroll)",
                            fmt_sz(preview.size),
                            lines.len(),
                            suffix
                        )
                    }
                }
                crate::preview::PreviewContent::Binary { ext } => {
                    let kind = if ext.is_empty() {
                        "Binary file".to_string()
                    } else {
                        format!("{} file", ext.to_ascii_uppercase())
                    };
                    format!("{kind}  |  {}", fmt_sz(preview.size))
                }
                crate::preview::PreviewContent::Error(e) => e.clone(),
            };

            SelectObject(dc, gdi.font_small);
            SetTextColor(dc, gdi.colors.muted);
            crate::preview::draw_clipped_text(dc, &meta_line, inner_l, cy, inner_r, cy + row_h_sub);
            cy += row_h_sub + (8.0 * scale).round() as i32;

            match &preview.content {
                crate::preview::PreviewContent::Image {
                    thumb_w,
                    thumb_h,
                    bgra,
                    ..
                } => {
                    let avail_w = (inner_r - inner_l).max(1) as f32;
                    let avail_h = (sy1 - pad - cy).max(1) as f32;
                    let tw = (*thumb_w).max(1) as f32;
                    let th = (*thumb_h).max(1) as f32;
                    let fit = (avail_w / tw).min(avail_h / th).min(1.0);
                    let dw = (tw * fit).round().max(1.0) as i32;
                    let dh = (th * fit).round().max(1.0) as i32;
                    let dx = inner_l + ((avail_w as i32 - dw) / 2).max(0);
                    crate::preview::blit_bgra_to_dc(dc, dx, cy, dw, dh, *thumb_w, *thumb_h, bgra);
                }
                crate::preview::PreviewContent::Text { lines, .. } => {
                    SelectObject(dc, gdi.font_mono);
                    SetTextColor(dc, gdi.colors.text);
                    for line in lines.iter().skip(scroll) {
                        if cy + row_h_code > sy1 - pad {
                            break;
                        }
                        crate::preview::draw_clipped_text(
                            dc,
                            line,
                            inner_l,
                            cy,
                            inner_r,
                            cy + row_h_code,
                        );
                        cy += row_h_code;
                    }
                }
                _ => {}
            }
        }
    }

    fn pane_at_x(&self, x: f32) -> Option<bool> {
        if x < self.pane_left() {
            return None;
        }
        if self.is_split() {
            let (_, left_r) = self.pane_bounds_dip(false);
            Some(x > left_r)
        } else {
            Some(false)
        }
    }

    fn list_height(&self) -> f32 {
        (self.list_bottom() - self.list_top()).max(live_row_h())
    }

    fn max_scroll_for(&self, t: &Tab) -> f32 {
        let content_h = t.listing.view.len() as f32 * live_row_h();
        (content_h - self.list_height()).max(0.0)
    }

    fn max_scroll(&self) -> f32 {
        self.max_scroll_for(self.tab())
    }

    fn clamp_scroll(&mut self) {
        let list_h = self.list_height();
        let max_l = (self.tabs[self.active_tab].listing.view.len() as f32 * live_row_h() - list_h).max(0.0);
        self.tabs[self.active_tab].scroll_px = self.tabs[self.active_tab].scroll_px.clamp(0.0, max_l);
        self.tabs[self.active_tab].scroll_target_px =
            self.tabs[self.active_tab].scroll_target_px.clamp(0.0, max_l);
        if let Some(rt) = &mut self.right_tab {
            let max_r = (rt.listing.view.len() as f32 * live_row_h() - list_h).max(0.0);
            rt.scroll_px = rt.scroll_px.clamp(0.0, max_r);
            rt.scroll_target_px = rt.scroll_target_px.clamp(0.0, max_r);
        }
        let max_sb = self.sidebar_max_scroll();
        self.sidebar_scroll_px = self.sidebar_scroll_px.clamp(0.0, max_sb);
    }

    fn tab_width(&self) -> f32 {
        let avail = (self.dip_w() - CAPTION_AREA_W - 56.0).max(110.0);
        let n = self.tabs.len().max(1) as f32;
        (avail / n).clamp(96.0, 210.0)
    }

    fn cmd_toggle_rect_dip(&self) -> (f32, f32, f32, f32) {
        if self.show_command_bar {
            return (0.0, 0.0, 0.0, 0.0);
        }
        let top = self.toolbar_top();
        let right = self.dip_w() - 10.0 - SETTINGS_BTN_W - 4.0;
        (
            (right - 28.0).max(NAV_AREA_W + 150.0),
            top + 6.0,
            right,
            top + TOP_BAR_H - 6.0,
        )
    }

    fn settings_btn_rect_dip(&self) -> (f32, f32, f32, f32) {
        let w = self.dip_w();
        if self.show_command_bar {
            let ct = self.cmd_bar_top();
            (w - 10.0 - SETTINGS_BTN_W, ct + 3.0, w - 10.0, ct + CMD_BAR_H - 3.0)
        } else {
            let top = self.toolbar_top();
            (w - 10.0 - SETTINGS_BTN_W, top + 6.0, w - 10.0, top + TOP_BAR_H - 6.0)
        }
    }

    fn cmd_terminal_rect_dip(&self) -> (f32, f32, f32, f32) {
        let ct = self.cmd_bar_top();
        let right = self.settings_btn_rect_dip().0 - 4.0;
        (right - 30.0, ct + 3.0, right, ct + CMD_BAR_H - 3.0)
    }

    fn preview_btn_rect_dip(&self) -> (f32, f32, f32, f32) {
        if self.show_command_bar {
            let ct = self.cmd_bar_top();
            let right = self.cmd_terminal_rect_dip().0 - 6.0;
            (right - 84.0, ct + 3.0, right, ct + CMD_BAR_H - 3.0)
        } else {
            let top = self.toolbar_top();
            let right = self.cmd_toggle_rect_dip().0 - 4.0;
            (right - 30.0, top + 6.0, right, top + TOP_BAR_H - 6.0)
        }
    }

    fn split_btn_rect_dip(&self) -> (f32, f32, f32, f32) {
        if self.show_command_bar {
            let ct = self.cmd_bar_top();
            let right = self.preview_btn_rect_dip().0 - 6.0;
            (right - 68.0, ct + 3.0, right, ct + CMD_BAR_H - 3.0)
        } else {
            let top = self.toolbar_top();
            let right = self.preview_btn_rect_dip().0 - 4.0;
            (right - 30.0, top + 6.0, right, top + TOP_BAR_H - 6.0)
        }
    }

    fn pc_btn_rect_dip(&self) -> (f32, f32, f32, f32) {
        let top = self.toolbar_top();
        if self.show_command_bar {
            let right = self.dip_w() - 10.0;
            (
                (right - PC_BTN_W).max(NAV_AREA_W + 160.0),
                top + 6.0,
                right,
                top + TOP_BAR_H - 6.0,
            )
        } else {
            let right = self.split_btn_rect_dip().0 - 4.0;
            (
                (right - 30.0).max(NAV_AREA_W + 160.0),
                top + 6.0,
                right,
                top + TOP_BAR_H - 6.0,
            )
        }
    }

    fn filter_rect_dip(&self) -> (f32, f32, f32, f32) {
        let top = self.toolbar_top();
        let right = (self.pc_btn_rect_dip().0 - 8.0).max(NAV_AREA_W + 120.0);
        let fw = FILTER_BOX_W.min((right - NAV_AREA_W - 110.0).max(96.0));
        (
            (right - fw).max(NAV_AREA_W + 100.0),
            top + 6.0,
            right,
            top + TOP_BAR_H - 6.0,
        )
    }

    fn addr_rect_dip(&self) -> (f32, f32, f32, f32) {
        let top = self.toolbar_top();
        let right = (self.filter_rect_dip().0 - 8.0).max(NAV_AREA_W + 100.0);
        (NAV_AREA_W, top + 6.0, right, top + TOP_BAR_H - 6.0)
    }

    fn cmd_left_rects_dip(&self) -> [(ToolbarHover, (f32, f32, f32, f32)); 7] {
        let ct = self.cmd_bar_top();
        let y1 = ct + 3.0;
        let y2 = ct + CMD_BAR_H - 3.0;
        [
            (ToolbarHover::CmdNew, (10.0, y1, 76.0, y2)),
            (ToolbarHover::CmdCut, (88.0, y1, 118.0, y2)),
            (ToolbarHover::CmdCopy, (120.0, y1, 150.0, y2)),
            (ToolbarHover::CmdPaste, (152.0, y1, 182.0, y2)),
            (ToolbarHover::CmdRename, (184.0, y1, 214.0, y2)),
            (ToolbarHover::CmdDelete, (216.0, y1, 246.0, y2)),
            (ToolbarHover::CmdSort, (258.0, y1, 356.0, y2)),
        ]
    }

    fn toggle_preview(&mut self) {
        self.show_preview = !self.show_preview;
        self.preview_req_path = None;
        if self.show_preview {
            self.sync_preview_selection();
        } else {
            self.preview_worker.cancel();
        }
        self.invalidate();
    }

    fn toggle_command_bar(&mut self) {
        self.show_command_bar = !self.show_command_bar;
        self.config.show_command_bar = self.show_command_bar;
        let _ = self.config.save();
        self.status_flash = Some(if self.show_command_bar {
            "Chrome: 3-row command bar (Ctrl+Shift+B to switch)".into()
        } else {
            "Chrome: 2-row compact (Ctrl+Shift+B to switch)".into()
        });
        self.clamp_scroll();
        self.invalidate();
    }

    fn cycle_sort(&mut self) {
        let next = match self.tab().sort_key {
            SortKey::Name => SortKey::Modified,
            SortKey::Modified => SortKey::Size,
            SortKey::Size | SortKey::OriginalLocation => SortKey::Name,
        };
        self.toggle_sort(next);
    }

    fn search_card_rect_dip(&self) -> (f32, f32, f32, f32) {
        let w = self.dip_w();
        let h = self.dip_h();
        let ow = (w * 0.78).clamp(480.0, 860.0).min((w - 24.0).max(260.0));
        let oh = (h * 0.74).clamp(300.0, 560.0).min((h - 40.0).max(220.0));
        let l = (w - ow) * 0.5;
        let t = ((h - oh) * 0.42).max(16.0);
        (l, t, l + ow, t + oh)
    }

    fn search_visible_rows(&self) -> usize {
        let (_, t, _, b) = self.search_card_rect_dip();
        let list_h = ((b - 24.0) - (t + 76.0)).max(SEARCH_ROW_H);
        (list_h / SEARCH_ROW_H).floor().max(1.0) as usize
    }

    fn open_global_search(&mut self) {
        self.focus = FocusMode::GlobalSearch;
        self.search_hovered = None;
        if !self.search_index_started {
            self.search_index_started = true;
            self.search.build_index();
        }
        unsafe {
            SetTimer(self.hwnd.0, SEARCH_IDLE_TIMER_ID, SEARCH_IDLE_MS, std::ptr::null());
        }
        self.sync_search_utf16();
        self.refresh_status_text();
        self.invalidate();
    }

    fn sync_search_utf16(&mut self) {
        self.search_query_utf16 = format!("{}|", self.search_query).encode_utf16().collect();
    }

    fn trigger_search_query(&mut self) {
        if self.search_index_started {
            unsafe {
                SetTimer(self.hwnd.0, SEARCH_IDLE_TIMER_ID, SEARCH_IDLE_MS, std::ptr::null());
            }
        }
        self.sync_search_utf16();
        self.search_cursor = 0;
        self.search_scroll = 0;
        self.search.query(self.search_query.clone());
        self.invalidate();
    }

    fn on_dir_size_ready(&mut self) {
        let updates = self.dir_sizes.drain_ready();
        if updates.is_empty() {
            return;
        }
        let active_tab_id = self.tabs[self.active_tab].id;
        let mut changed_active = false;
        let mut resort_left = false;
        let mut resort_right = false;

        for u in updates {
            let is_right_match = self
                .right_tab
                .as_ref()
                .map(|r| r.id == u.tab_id && r.pending_gen == u.gen)
                .unwrap_or(false);

            if is_right_match {
                if let Some(rt) = self.right_tab.as_mut() {
                    let i = u.entry_idx as usize;
                    if i < rt.listing.sizes.len() && i < rt.dir_size_state.len() {
                        let cur_st = rt.dir_size_state[i];
                        if u.is_final {
                            rt.listing.sizes[i] = u.bytes;
                            rt.dir_size_state[i] = if u.accessible { 1 } else { 2 };
                            if rt.sort_key == SortKey::Size {
                                resort_right = true;
                            }
                            if self.right_active {
                                changed_active = true;
                            }
                        } else if cur_st == 0 || cur_st == 3 {
                            rt.listing.sizes[i] = u.bytes;
                            rt.dir_size_state[i] = 3;
                        }
                    }
                }
            } else if let Some(t) = self
                .tabs
                .iter_mut()
                .find(|t| t.id == u.tab_id && t.pending_gen == u.gen)
            {
                let i = u.entry_idx as usize;
                if i < t.listing.sizes.len() && i < t.dir_size_state.len() {
                    let cur_st = t.dir_size_state[i];
                    if u.is_final {
                        t.listing.sizes[i] = u.bytes;
                        t.dir_size_state[i] = if u.accessible { 1 } else { 2 };
                        if t.sort_key == SortKey::Size && t.id == active_tab_id {
                            resort_left = true;
                        }
                        if !self.right_active && t.id == active_tab_id {
                            changed_active = true;
                        }
                    } else if cur_st == 0 || cur_st == 3 {
                        t.listing.sizes[i] = u.bytes;
                        t.dir_size_state[i] = 3;
                    }
                }
            }
        }

        if resort_left {
            let t = &mut self.tabs[self.active_tab];
            let all_done = (0..t.listing.len()).all(|i| {
                !t.listing.is_dir(i as u32)
                    || matches!(t.dir_size_state.get(i).copied().unwrap_or(0), 1 | 2)
            });
            if all_done {
                t.listing.sort_view_parallel(t.sort_key, t.sort_asc);
            }
        }
        if resort_right {
            if let Some(rt) = self.right_tab.as_mut() {
                let all_done = (0..rt.listing.len()).all(|i| {
                    !rt.listing.is_dir(i as u32)
                        || matches!(rt.dir_size_state.get(i).copied().unwrap_or(0), 1 | 2)
                });
                if all_done {
                    rt.listing.sort_view_parallel(rt.sort_key, rt.sort_asc);
                }
            }
        }

        if changed_active {
            self.refresh_status_text();
        }
        self.invalidate();
    }

    fn on_icons_ready(&mut self) {
        let added = self.icons.drain_ready();
        if added > 0 {
            self.last_ram_mb = working_set_mb();
            println!(
                "[icon ] Cached {:>3} extension icon(s) (+{}) | RAM: {:>4.1} MB",
                self.icons.cached_count(),
                added,
                self.last_ram_mb
            );
            self.invalidate();
        }
    }

    fn on_search_update(&mut self) {
        let mut latest = None;
        while let Some(u) = self.search.try_recv() {
            latest = Some(u);
        }
        if let Some(upd) = latest {
            let same_query = upd.query_gen == self.search_state.query_gen;
            self.search_state = upd;
            let n = self.search_state.hits.len();
            if n == 0 {
                self.search_cursor = 0;
                self.search_scroll = 0;
            } else {
                if self.search_cursor >= n {
                    self.search_cursor = n - 1;
                }
                if !same_query {
                    self.search_scroll = 0;
                } else {
                    let vis = self.search_visible_rows();
                    let max_sc = n.saturating_sub(vis);
                    if self.search_scroll > max_sc {
                        self.search_scroll = max_sc;
                    }
                }
            }
            self.last_ram_mb = working_set_mb();
            if self.focus == FocusMode::GlobalSearch {
                self.refresh_status_text();
                self.invalidate();
            }
        }
    }

    fn move_search_cursor(&mut self, delta: isize) {
        let n = self.search_state.hits.len();
        if n == 0 {
            self.search_cursor = 0;
            self.search_scroll = 0;
            return;
        }
        let next = (self.search_cursor as isize + delta).clamp(0, (n - 1) as isize) as usize;
        self.search_cursor = next;
        let vis = self.search_visible_rows();
        if self.search_cursor < self.search_scroll {
            self.search_scroll = self.search_cursor;
        } else if self.search_cursor >= self.search_scroll + vis {
            self.search_scroll = self.search_cursor + 1 - vis;
        }
        self.invalidate();
    }

    fn activate_search_hit(&mut self, idx: usize, new_tab: bool) {
        let Some(hit) = self.search_state.hits.get(idx).cloned() else {
            return;
        };
        self.focus = FocusMode::List;
        self.status_flash = None;
        if hit.is_dir {
            if new_tab {
                self.open_new_tab(hit.full_path);
            } else {
                self.navigate(hit.full_path, true);
            }
        } else {
            self.pending_select_name = Some(hit.name);
            if new_tab {
                self.open_new_tab(hit.dir);
            } else {
                self.navigate(hit.dir, true);
            }
        }
    }

    fn relaunch_as_admin(&mut self) {
        let Ok(exe) = std::env::current_exe() else {
            self.last_error = Some("Cannot locate fastfm.exe".into());
            self.refresh_status_text();
            self.invalidate();
            return;
        };
        let op: Vec<u16> = "runas\0".encode_utf16().collect();
        let file: Vec<u16> = exe
            .to_string_lossy()
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let params: Vec<u16> = format!("\"{}\"\0", self.tab().dir.display())
            .encode_utf16()
            .collect();
        unsafe {
            ShellExecuteW(
                self.hwnd.0,
                op.as_ptr(),
                file.as_ptr(),
                params.as_ptr(),
                std::ptr::null(),
                1,
            );
        }
    }

    fn thumb_metrics_for(&self, t: &Tab) -> Option<(f32, f32)> {
        let max_s = self.max_scroll_for(t);
        if max_s <= 0.0 {
            return None;
        }
        let list_top = self.list_top();
        let list_h = self.list_height();
        let total_h = t.listing.view.len() as f32 * live_row_h();
        let thumb_h = ((list_h / total_h) * list_h).clamp(26.0f32.min(list_h.max(1.0)), list_h.max(1.0));
        let ratio = t.scroll_px / max_s;
        let thumb_y = list_top + ratio * (list_h - thumb_h);
        Some((thumb_y, thumb_h))
    }

    fn thumb_metrics(&self) -> Option<(f32, f32)> {
        self.thumb_metrics_for(self.tab())
    }

    fn sidebar_content_height(&self) -> f32 {
        let mut h = 8.0f32;
        if !self.sidebar.quick.is_empty() {
            h += SIDEBAR_SEC_H + (self.sidebar.quick.len() as f32 * SIDEBAR_QUICK_H) + 10.0;
        }
        if !self.sidebar.drives.is_empty() {
            h += SIDEBAR_SEC_H + (self.sidebar.drives.len() as f32 * SIDEBAR_DRIVE_H);
        }
        h + 8.0
    }

    fn sidebar_viewport_height(&self) -> f32 {
        (self.list_bottom() - self.body_top()).max(1.0)
    }

    fn sidebar_max_scroll(&self) -> f32 {
        (self.sidebar_content_height() - self.sidebar_viewport_height()).max(0.0)
    }

    fn sidebar_thumb_metrics(&self) -> Option<(f32, f32)> {
        let max_s = self.sidebar_max_scroll();
        if max_s <= 0.0 {
            return None;
        }
        let vp_h = self.sidebar_viewport_height();
        let content_h = self.sidebar_content_height();
        let thumb_h = ((vp_h / content_h) * vp_h).clamp(24.0f32.min(vp_h.max(1.0)), vp_h.max(1.0));
        let thumb_y = self.body_top() + (self.sidebar_scroll_px / max_s) * (vp_h - thumb_h);
        Some((thumb_y, thumb_h))
    }

    fn sidebar_hit_test(&self, x: f32, y: f32) -> Option<SidebarTarget> {
        let pl = self.pane_left();
        if pl <= 0.0 || x < 0.0 || x >= pl || y < self.body_top() || y >= self.list_bottom() {
            return None;
        }
        if self.sidebar_max_scroll() > 0.0 && x >= pl - 11.0 {
            return None;
        }
        let mut cy = self.body_top() + 8.0 - self.sidebar_scroll_px;
        if !self.sidebar.quick.is_empty() {
            cy += SIDEBAR_SEC_H;
            for i in 0..self.sidebar.quick.len() {
                if y >= cy && y < cy + SIDEBAR_QUICK_H {
                    return Some(SidebarTarget::Quick(i));
                }
                cy += SIDEBAR_QUICK_H;
            }
            cy += 10.0;
        }
        if !self.sidebar.drives.is_empty() {
            cy += SIDEBAR_SEC_H;
            for i in 0..self.sidebar.drives.len() {
                if y >= cy && y < cy + SIDEBAR_DRIVE_H {
                    return Some(SidebarTarget::Drive(i));
                }
                cy += SIDEBAR_DRIVE_H;
            }
        }
        None
    }

    fn sidebar_path(&self, target: SidebarTarget) -> Option<PathBuf> {
        match target {
            SidebarTarget::Quick(i) => self.sidebar.quick.get(i).map(|q| q.path.clone()),
            SidebarTarget::Drive(i) => self.sidebar.drives.get(i).map(|d| d.path.clone()),
        }
    }

    fn reload_sidebar(&mut self) {
        self.sidebar = SidebarData::load_with_pins(&self.config.pinned_folders);
        let max_sb = self.sidebar_max_scroll();
        self.sidebar_scroll_px = self.sidebar_scroll_px.clamp(0.0, max_sb);
    }

    fn ensure_sidebar_path_visible(&mut self, dir_norm: &str) {
        let max_sb = self.sidebar_max_scroll();
        if max_sb <= 0.0 || dir_norm.is_empty() {
            self.sidebar_scroll_px = 0.0;
            return;
        }
        let mut cy = 8.0f32;
        let mut exact_range: Option<(f32, f32)> = None;
        let mut drive_prefix_range: Option<(f32, f32)> = None;

        if !self.sidebar.quick.is_empty() {
            cy += SIDEBAR_SEC_H;
            for item in &self.sidebar.quick {
                if item.path_norm == dir_norm {
                    exact_range = Some((cy, cy + SIDEBAR_QUICK_H));
                    break;
                }
                cy += SIDEBAR_QUICK_H;
            }
            if exact_range.is_none() {
                cy += 10.0;
            }
        }
        if exact_range.is_none() && !self.sidebar.drives.is_empty() {
            cy += SIDEBAR_SEC_H;
            for d in &self.sidebar.drives {
                let top = cy;
                let bot = cy + SIDEBAR_DRIVE_H;
                if d.path_norm == dir_norm {
                    exact_range = Some((top, bot));
                    break;
                }
                if drive_prefix_range.is_none()
                    && !d.path_norm.is_empty()
                    && dir_norm.starts_with(&d.path_norm)
                    && (d.path_norm.ends_with('\\')
                        || dir_norm.as_bytes().get(d.path_norm.len()) == Some(&b'\\'))
                {
                    drive_prefix_range = Some((top, bot));
                }
                cy += SIDEBAR_DRIVE_H;
            }
        }

        if let Some((top, bot)) = exact_range.or(drive_prefix_range) {
            let vp_h = self.sidebar_viewport_height();
            if top < self.sidebar_scroll_px + 4.0 {
                self.sidebar_scroll_px = (top - 8.0).clamp(0.0, max_sb);
            } else if bot > self.sidebar_scroll_px + vp_h - 4.0 {
                self.sidebar_scroll_px = (bot - vp_h + 8.0).clamp(0.0, max_sb);
            }
        }
    }

    fn is_builtin_quick_path(&self, path: &Path) -> bool {
        let pn = crate::sidebar::norm_path(path);
        self.sidebar
            .quick
            .iter()
            .any(|q| !q.is_pinned && q.path_norm == pn)
    }

    fn toggle_pin_folder(&mut self, path: &Path) {
        if crate::recycle::is_recycle_bin_path(path) || self.is_builtin_quick_path(path) {
            return;
        }
        let _pinned = self.config.toggle_pin(path);
        if let Err(e) = self.config.save() {
            eprintln!("fastfm config save error: {e}");
        }
        self.reload_sidebar();
        self.invalidate();
    }

    fn move_pinned_folder(&mut self, path: &Path, delta: isize) {
        if self.config.move_pin(path, delta) {
            if let Err(e) = self.config.save() {
                eprintln!("fastfm config save error: {e}");
            }
            self.reload_sidebar();
            self.invalidate();
        }
    }

    fn open_terminal_at(&mut self, path: &Path) {
        if crate::recycle::is_recycle_bin_path(path) {
            return;
        }
        if let Err(e) = crate::menu::open_in_terminal(path) {
            eprintln!("fastfm terminal launch error: {e}");
        }
    }

    fn toggle_split(&mut self) {
        if let Some(removed) = self.right_tab.take() {
            self.dir_sizes.cancel_tab(removed.id);
            if removed.listing.len() <= 4096 {
                self.worker.recycle(removed.listing);
            }
            self.right_active = false;
            self.hovered_pane_right = false;
            self.mouse_in_right = false;
            self.focus = FocusMode::List;
            self.watch_active_tab();
            self.status_flash = Some("Single-pane view".into());
            println!("[split] Closed right pane");
        } else {
            let dir = self.tab().dir.clone();
            let id = self.next_tab_id;
            self.next_tab_id += 1;
            let mut rt = Tab::new(id, dir.clone());
            let gen = self
                .worker
                .request_scan(id, dir.clone(), rt.sort_key, rt.sort_asc, false);
            rt.pending_gen = gen;
            self.right_tab = Some(rt);
            self.right_active = true;
            self.nav_t0 = Some(Instant::now());
            self.last_dispatch_ms = 0.0;
            self.focus = FocusMode::List;
            self.status_flash =
                Some("Split view active  |  Tab: switch pane, F7: copy to other, F6: move to other".into());
            println!("[split] Opened right pane ({})", dir.display());
        }
        self.clamp_scroll();
        self.refresh_status_text();
        self.invalidate();
    }

    fn set_active_pane(&mut self, right: bool) {
        let target = right && self.right_tab.is_some();
        if self.right_active == target {
            return;
        }
        self.right_active = target;
        self.focus = FocusMode::List;
        self.watch_active_tab();
        let dn = self.tab().dir_norm.clone();
        self.ensure_sidebar_path_visible(&dn);
        self.refresh_status_text();
        self.invalidate();
    }

    fn switch_active_pane(&mut self) {
        if self.right_tab.is_some() {
            let t0 = Instant::now();
            self.set_active_pane(!self.right_active);
            println!(
                "[split] Focused {} pane ({}) in {:.2} ms",
                if self.right_active { "RIGHT" } else { "LEFT" },
                self.tab().dir.display(),
                t0.elapsed().as_secs_f64() * 1000.0
            );
        }
    }

    fn other_pane_dir(&self) -> Option<(PathBuf, bool)> {
        let rt = self.right_tab.as_ref()?;
        if self.right_active {
            let lt = &self.tabs[self.active_tab];
            Some((lt.dir.clone(), lt.is_zip))
        } else {
            Some((rt.dir.clone(), rt.is_zip))
        }
    }

    fn copy_or_move_to_other_pane(&mut self, is_move: bool) {
        if self.tab().is_zip {
            self.status_flash = Some("Archives are read-only".into());
            self.refresh_status_text();
            self.invalidate();
            return;
        }
        let Some((dest_dir, dest_is_zip)) = self.other_pane_dir() else {
            self.status_flash = Some("Open split view (F3 or Ctrl+\\) first".into());
            self.refresh_status_text();
            self.invalidate();
            return;
        };
        if dest_is_zip {
            self.status_flash = Some("Other pane is a read-only archive".into());
            self.refresh_status_text();
            self.invalidate();
            return;
        }
        let paths = self.selected_paths();
        if paths.is_empty() {
            return;
        }
        let started = if is_move {
            self.ops.start_move_paths(paths, dest_dir)
        } else {
            self.ops.start_copy_paths(paths, dest_dir)
        };
        if started {
            self.status_flash = None;
            self.last_error = None;
            self.start_op_timer();
            self.refresh_status_text();
            self.invalidate();
        } else {
            self.status_flash = Some("Another file operation is already running".into());
            self.refresh_status_text();
            self.invalidate();
        }
    }

    fn resolve_drop_target(&self, x: f32, y: f32) -> Option<(DropHighlight, PathBuf)> {
        if self.focus == FocusMode::GlobalSearch {
            return None;
        }
        // 1. Tab strip
        if y < TAB_BAR_H && x >= 6.0 {
            let tw = self.tab_width();
            let idx = ((x - 6.0) / (tw + 4.0)).floor() as usize;
            if let Some(t) = self.tabs.get(idx) {
                if !t.is_zip {
                    return Some((DropHighlight::Tab(idx), t.dir.clone()));
                }
            }
            return None;
        }
        // 2. Sidebar Quick Access / Drives
        if let Some(target) = self.sidebar_hit_test(x, y) {
            if let Some(p) = self.sidebar_path(target) {
                return Some((DropHighlight::Sidebar(target), p));
            }
            return None;
        }
        // 0. Drop Shelf staging bar
        if let Some(lay) = self.shelf_layout_dip() {
            if pt_in_rect(x, y, lay.bar) {
                return Some((DropHighlight::Shelf, PathBuf::new()));
            }
        }
        // 3. Left or Right file pane (folder row or pane directory)
        let list_top = self.list_top();
        let list_bot = self.list_bottom();
        if y >= self.body_top() && y < list_bot {
            if let Some(is_r) = self.pane_at_x(x) {
                let t = if is_r {
                    self.right_tab.as_ref().unwrap_or(&self.tabs[self.active_tab])
                } else {
                    &self.tabs[self.active_tab]
                };
                if t.is_zip {
                    return None;
                }
                if y >= list_top {
                    let row = ((y - list_top + t.scroll_px) / live_row_h()).floor() as usize;
                    if let Some(&idx) = t.listing.view.get(row) {
                        if t.listing.is_dir(idx) {
                            let name = String::from_utf16_lossy(t.listing.name_of(idx));
                            return Some((
                                DropHighlight::Row { right: is_r, row },
                                t.dir.join(name),
                            ));
                        }
                    }
                }
                return Some((DropHighlight::Pane { right: is_r }, t.dir.clone()));
            }
        }
        None
    }

    fn refresh_inactive_pane(&mut self) {
        if !self.is_split() {
            return;
        }
        let t = if self.right_active {
            &mut self.tabs[self.active_tab]
        } else {
            self.right_tab.as_mut().unwrap()
        };
        t.pending_scan = true;
        let gen = self
            .worker
            .request_scan(t.id, t.dir.clone(), t.sort_key, t.sort_asc, true);
        t.pending_gen = gen;
    }

    fn open_new_tab(&mut self, dir: PathBuf) {
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        let dn = norm_path(&dir);
        let tab = Tab::new(id, dir.clone());
        self.tabs.push(tab);
        self.active_tab = self.tabs.len() - 1;
        self.right_active = false;
        self.hovered_row = None;
        self.ensure_sidebar_path_visible(&dn);
        self.navigate_internal(dir, false, false, None);
    }

    fn switch_tab(&mut self, idx: usize) {
        if idx >= self.tabs.len() || (!self.right_active && idx == self.active_tab) {
            return;
        }
        let t0 = Instant::now();
        self.active_tab = idx;
        self.right_active = false;
        self.focus = FocusMode::List;
        self.hovered_row = None;
        self.status_flash = None;
        self.last_error = None;
        self.watch_active_tab();
        self.clamp_scroll();
        let dn = self.tab().dir_norm.clone();
        self.ensure_sidebar_path_visible(&dn);
        self.refresh_status_text();
        self.invalidate();
        println!(
            "[tab] Switched to tab #{} ({}) in {:.2} ms",
            idx + 1,
            self.tab().dir.display(),
            t0.elapsed().as_secs_f64() * 1000.0
        );
    }

    fn close_tab(&mut self, idx: usize) {
        if self.tabs.len() <= 1 || idx >= self.tabs.len() {
            return;
        }
        let removed = self.tabs.remove(idx);
        if !removed.dir.as_os_str().is_empty() {
            if self.closed_tabs.len() >= 16 {
                self.closed_tabs.remove(0);
            }
            self.closed_tabs.push(removed.dir);
        }
        self.dir_sizes.cancel_tab(removed.id);
        // Drop large listings immediately so closing a 100k tab releases RAM
        if removed.listing.len() <= 4096 {
            self.worker.recycle(removed.listing);
        }
        if self.active_tab >= self.tabs.len() {
            self.active_tab = self.tabs.len() - 1;
        } else if idx < self.active_tab {
            self.active_tab -= 1;
        }
        self.focus = FocusMode::List;
        self.hovered_row = None;
        self.watch_active_tab();
        let dn = self.tab().dir_norm.clone();
        self.ensure_sidebar_path_visible(&dn);
        self.refresh_status_text();
        self.invalidate();
    }

    fn close_tabs_for_context(&mut self, clicked_idx: usize, close_right: bool) {
        let count = self.tabs.len();
        if count <= 1 || clicked_idx >= count || (close_right && clicked_idx + 1 >= count) {
            return;
        }
        let (keep, new_active) = tab_context_indices(count, self.active_tab, clicked_idx, close_right);
        for idx in (0..count).rev() {
            if !keep.contains(&idx) {
                let removed = self.tabs.remove(idx);
                if !removed.dir.as_os_str().is_empty() {
                    if self.closed_tabs.len() >= 16 {
                        self.closed_tabs.remove(0);
                    }
                    self.closed_tabs.push(removed.dir);
                }
                self.dir_sizes.cancel_tab(removed.id);
                if removed.listing.len() <= 4096 {
                    self.worker.recycle(removed.listing);
                }
            }
        }
        self.active_tab = new_active;
        self.focus = FocusMode::List;
        self.hovered_row = None;
        self.hovered_tab = None;
        self.watch_active_tab();
        let dn = self.tab().dir_norm.clone();
        self.ensure_sidebar_path_visible(&dn);
        self.refresh_status_text();
        self.invalidate();
    }

    fn reopen_closed_tab(&mut self) {
        while let Some(dir) = self.closed_tabs.pop() {
            let valid = crate::recycle::is_recycle_bin_path(&dir)
                || dir.is_dir()
                || split_archive_path(&dir).map(|(z, _)| z.is_file()).unwrap_or(false);
            if valid {
                self.open_new_tab(dir);
                self.status_flash = Some("Reopened closed tab".into());
                self.refresh_status_text();
                self.invalidate();
                return;
            }
        }
        self.status_flash = Some("No closed tabs to reopen".into());
        self.refresh_status_text();
        self.invalidate();
    }

    fn navigate(&mut self, path: PathBuf, push_history: bool) {
        let dn = norm_path(&path);
        self.ensure_sidebar_path_visible(&dn);
        self.navigate_internal(path, push_history, false, None);
    }

    fn navigate_internal(
        &mut self,
        path: PathBuf,
        push_history: bool,
        preserve_view: bool,
        target_history_pos: Option<usize>,
    ) {
        let t0 = Instant::now();
        if !preserve_view {
            self.save_current_folder_view();
        }
        let target_is_recycle = crate::recycle::is_recycle_bin_path(&path);
        let remembered_sort = self.folder_sorts.get(&norm_path(&path)).copied();
        let tab = self.tab_mut();
        if let Some((sk, sa)) = remembered_sort {
            tab.sort_key = sk;
            tab.sort_asc = sa;
        } else if target_is_recycle {
            tab.sort_key = SortKey::Modified;
            tab.sort_asc = false;
        } else if tab.is_recycle || tab.sort_key == SortKey::OriginalLocation {
            tab.sort_key = SortKey::Name;
            tab.sort_asc = true;
        }
        tab.pending_scan = true;
        tab.pending_dir = Some(path.clone());
        tab.pending_push_history = push_history;
        tab.pending_history_pos = target_history_pos;
        let tab_id = tab.id;
        let sort_key = tab.sort_key;
        let sort_asc = tab.sort_asc;
        let gen = self
            .worker
            .request_scan(tab_id, path, sort_key, sort_asc, preserve_view);
        self.tab_mut().pending_gen = gen;

        if !preserve_view {
            self.focus = FocusMode::List;
            self.last_error = None;
        }
        self.nav_t0 = Some(t0);
        self.last_dispatch_ms = t0.elapsed().as_secs_f64() * 1000.0;
        self.refresh_status_text();
        self.invalidate();
    }

    fn go_back(&mut self) {
        let cur_pos = self.tab().pending_history_pos.unwrap_or(self.tab().history_pos);
        if cur_pos > 0 {
            let target_pos = cur_pos - 1;
            let p = self.tab().history[target_pos].clone();
            self.status_flash = None;
            self.navigate_internal(p, false, false, Some(target_pos));
        }
    }

    fn go_forward(&mut self) {
        let cur_pos = self.tab().pending_history_pos.unwrap_or(self.tab().history_pos);
        if cur_pos + 1 < self.tab().history.len() {
            let target_pos = cur_pos + 1;
            let p = self.tab().history[target_pos].clone();
            self.status_flash = None;
            self.navigate_internal(p, false, false, Some(target_pos));
        }
    }

    fn go_parent(&mut self) {
        if self.tab().is_recycle {
            return;
        }
        let cur = self.tab().dir.clone();
        if let Some((zip_file, inner)) = split_archive_path(&cur) {
            if inner.is_empty() {
                self.pending_select_name = zip_file
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned());
            } else if let Some(last) = inner.rsplit('/').next() {
                if !last.is_empty() {
                    self.pending_select_name = Some(last.to_string());
                }
            }
        } else if let Some(name) = cur.file_name() {
            self.pending_select_name = Some(name.to_string_lossy().into_owned());
        }
        if let Some(parent) = cur.parent() {
            if !parent.as_os_str().is_empty() {
                self.status_flash = None;
                self.navigate(parent.to_path_buf(), true);
            }
        }
    }

    fn apply_theme_preset(&mut self, name: &str, save_to_disk: bool) {
        self.config.apply_preset(name);
        self.config.show_sidebar = self.show_sidebar;
        unsafe {
            self.gdi.apply_config(&self.config, self.dpi);
            apply_dwm_theme(self.hwnd, &self.config);
        }
        if save_to_disk {
            match self.config.save() {
                Ok(p) => {
                    self.status_flash = Some(format!(
                        "Theme: {} (saved to {})",
                        self.config.theme_name,
                        p.display()
                    ));
                    self.last_error = None;
                }
                Err(e) => self.last_error = Some(e),
            }
        }
        self.refresh_status_text();
        self.invalidate();
    }

    fn navigate_and_select(&mut self, target: PathBuf, new_tab: bool) {
        let (dir, sel_name) = if let Some(parent) = target.parent().filter(|p| !p.as_os_str().is_empty()) {
            let name = target.file_name().map(|n| n.to_string_lossy().into_owned());
            (parent.to_path_buf(), name)
        } else {
            (target, None)
        };
        if !dir.is_dir() {
            self.last_error = Some(format!("Location not found: {}", dir.display()));
            self.refresh_status_text();
            self.invalidate();
            return;
        }
        self.pending_select_name = sel_name;
        self.status_flash = None;
        self.last_error = None;
        if new_tab {
            self.open_new_tab(dir);
        } else {
            self.navigate(dir, true);
        }
    }

    fn open_file_location(&mut self) {
        let paths = self.selected_paths();
        let Some(first) = paths.into_iter().next() else {
            return;
        };
        if let Some(target) = crate::shell_int::resolve_shortcut_target(&first) {
            self.navigate_and_select(target, false);
        } else {
            self.status_flash = Some("Could not resolve shortcut target".into());
            self.refresh_status_text();
            self.invalidate();
        }
    }

    fn open_properties(&mut self, on_background: bool) {
        let target = if on_background {
            self.tab().dir.clone()
        } else {
            self.selected_paths()
                .into_iter()
                .next()
                .unwrap_or_else(|| self.tab().dir.clone())
        };
        if !crate::shell_int::show_properties_dialog(self.hwnd.0, &target) {
            self.last_error = Some(format!("Cannot open Properties for {}", target.display()));
            self.refresh_status_text();
            self.invalidate();
        }
    }

    fn open_settings_window(&mut self) {
        self.config.show_sidebar = self.show_sidebar;
        crate::settings_ui::open_settings_window(self.hwnd, &self.config);
    }

    fn apply_settings_reload(&mut self) {
        let prev_hidden = self.config.show_hidden;
        let prev_mft = self.config.enable_mft_sizes;
        self.config = AppConfig::load();
        self.show_sidebar = self.config.show_sidebar;
        LIVE_ROW_H.store(self.config.row_height.round() as u32, Ordering::Relaxed);
        crate::model::set_show_hidden(self.config.show_hidden);
        crate::conflict::set_theme(&self.config);
        crate::ops::set_configured_copy_threads(self.config.copy_threads);
        unsafe {
            self.gdi.apply_config(&self.config, self.dpi);
            apply_dwm_theme(self.hwnd, &self.config);
        }
        self.clamp_scroll();
        if self.config.show_hidden != prev_hidden || self.config.enable_mft_sizes != prev_mft {
            self.refresh(true);
            self.refresh_inactive_pane();
        }
        self.refresh_status_text();
        self.invalidate();
    }

    fn reload_config_file(&mut self) {
        self.config = AppConfig::load();
        self.show_sidebar = self.config.show_sidebar;
        crate::ops::set_configured_copy_threads(self.config.copy_threads);
        unsafe {
            self.gdi.apply_config(&self.config, self.dpi);
            apply_dwm_theme(self.hwnd, &self.config);
        }
        self.status_flash = Some(format!("Reloaded config (theme: {})", self.config.theme_name));
        self.last_error = None;
        self.refresh_status_text();
        self.invalidate();
    }

    fn open_config_in_editor(&mut self) {
        let path = AppConfig::config_path();
        if !path.exists() {
            if let Err(e) = self.config.save() {
                self.last_error = Some(e);
                self.refresh_status_text();
                self.invalidate();
                return;
            }
        }
        let rep = open_path_with_shell(self.hwnd, &path, None, "config");
        if rep.ok {
            self.status_flash = Some(format!("Opened {} (press F5 after saving)", path.display()));
        } else {
            self.last_error = rep.error_msg;
        }
        self.refresh_status_text();
        self.invalidate();
    }

    fn do_copy_full_path(&mut self) {
        let paths = if self.tab().is_recycle {
            self.selected_recycle_items()
                .into_iter()
                .map(|m| m.original_path)
                .collect()
        } else {
            self.selected_paths()
        };
        let text = if paths.is_empty() {
            self.tab().dir.to_string_lossy().into_owned()
        } else {
            paths
                .iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("\r\n")
        };
        match clipboard_set_text(self.hwnd, &text) {
            Ok(()) => {
                self.status_flash = Some(format!(
                    "Copied {} path(s) to clipboard",
                    paths.len().max(1)
                ));
                self.last_error = None;
            }
            Err(e) => self.last_error = Some(e),
        }
        self.refresh_status_text();
        self.invalidate();
    }

    fn do_compress_zip(&mut self, store_only: bool) {
        if self.tab().is_zip {
            self.status_flash = Some("Archives are read-only".into());
            self.refresh_status_text();
            self.invalidate();
            return;
        }
        let sources = self.selected_paths();
        if sources.is_empty() {
            return;
        }
        let dest_dir = self.tab().dir.clone();
        let default_path = choose_unique_zip_path(&dest_dir, &sources);
        let default_name = default_path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Archive.zip".into());

        self.inline_text = default_name;
        self.inline_select_len = 0;
        self.inline_cursor = self.inline_text.len();
        self.sync_compress_utf16();
        self.focus = FocusMode::CompressZip {
            sources,
            dest_dir,
            store_only,
        };
        self.status_flash = None;
        self.last_error = None;
        self.refresh_status_text();
        self.invalidate();
    }

    fn sync_compress_utf16(&mut self) {
        let mut s = String::with_capacity(self.inline_text.len() + 1);
        s.push_str(&self.inline_text);
        s.push('|');
        self.inline_utf16 = s.encode_utf16().collect();
    }

    fn commit_compress_zip(&mut self) {
        let mode = std::mem::replace(&mut self.focus, FocusMode::List);
        if let FocusMode::CompressZip {
            sources,
            dest_dir,
            store_only,
        } = mode
        {
            let raw = std::mem::take(&mut self.inline_text);
            let trimmed = raw.trim();
            if !trimmed.is_empty() {
                let mut name = trimmed.to_string();
                if !name.to_ascii_lowercase().ends_with(".zip") {
                    name.push_str(".zip");
                }
                let dest_zip = dest_dir.join(name);
                if self.ops.start_compress_zip(sources, dest_zip, store_only) {
                    self.status_flash = None;
                    self.last_error = None;
                    self.start_op_timer();
                } else {
                    self.status_flash = Some("Another file operation is already running".into());
                }
            }
        }
        self.refresh_status_text();
        self.invalidate();
    }

    fn do_extract_zip(&mut self) {
        let cur_dir = self.tab().dir.clone();
        let (zip_path, dest_dir) = if let Some((z, _)) = split_archive_path(&cur_dir) {
            let dest = z.parent().unwrap_or(Path::new(".")).to_path_buf();
            (z, dest)
        } else {
            let paths = self.selected_paths();
            let Some(first) = paths.into_iter().next() else {
                return;
            };
            (first, cur_dir)
        };
        self.last_extract_req = Some((zip_path.clone(), dest_dir.clone()));
        if self.ops.start_extract_zip(zip_path, dest_dir) {
            self.status_flash = None;
            self.last_error = None;
            self.start_op_timer();
            self.refresh_status_text();
            self.invalidate();
        }
    }

    fn begin_archive_password(
        &mut self,
        archive_path: PathBuf,
        retry_browse: Option<PathBuf>,
        retry_extract_dest: Option<PathBuf>,
        wrong_attempt: bool,
    ) {
        self.inline_text.clear();
        self.inline_select_len = 0;
        self.inline_cursor = 0;
        self.sync_password_utf16();
        self.focus = FocusMode::ArchivePassword {
            archive_path,
            retry_browse,
            retry_extract_dest,
            wrong_attempt,
        };
        self.last_error = None;
        self.status_flash = None;
        self.refresh_status_text();
        self.invalidate();
    }

    fn sync_password_utf16(&mut self) {
        let stars = self.inline_text.chars().count();
        let mut s = String::with_capacity(stars + 1);
        for _ in 0..stars {
            s.push('*');
        }
        s.push('|');
        self.inline_utf16 = s.encode_utf16().collect();
    }

    fn commit_archive_password(&mut self) {
        let mode = std::mem::replace(&mut self.focus, FocusMode::List);
        if let FocusMode::ArchivePassword {
            archive_path,
            retry_browse,
            retry_extract_dest,
            ..
        } = mode
        {
            let pwd = std::mem::take(&mut self.inline_text);
            set_archive_password(&archive_path, pwd);
            if let Some(target_dir) = retry_browse {
                self.navigate(target_dir, false);
                return;
            }
            if let Some(dest_dir) = retry_extract_dest {
                self.last_extract_req = Some((archive_path.clone(), dest_dir.clone()));
                if self.ops.start_extract_zip(archive_path, dest_dir) {
                    self.start_op_timer();
                }
            }
        }
        self.refresh_status_text();
        self.invalidate();
    }

    fn refresh(&mut self, preserve_view: bool) {
        let p = self.tab().dir.clone();
        self.navigate_internal(p, false, preserve_view, None);
    }

    fn watch_active_tab(&self) {
        let t = self.tab();
        if t.is_recycle || crate::recycle::is_recycle_bin_path(&t.dir) {
            self.watcher.watch_many(crate::recycle::recycle_bin_watch_dirs());
        } else {
            let watch_dir = split_archive_path(&t.dir)
                .and_then(|(z, _)| z.parent().map(|p| p.to_path_buf()))
                .unwrap_or_else(|| t.dir.clone());
            self.watcher.watch(watch_dir);
        }
    }

    fn on_dir_changed_event(&mut self) {
        if self.ops.progress().is_active() || self.tab().pending_scan {
            return;
        }
        if let Some(until) = self.suppress_watch_until {
            if Instant::now() < until {
                return;
            }
        }
        // Don't interrupt inline rename typing
        if matches!(
            self.focus,
            FocusMode::InlineRename { .. }
                | FocusMode::BatchRename { .. }
                | FocusMode::NewFolder
                | FocusMode::ConfirmPermDelete { .. }
                | FocusMode::ArchivePassword { .. }
                | FocusMode::CompressZip { .. }
        ) {
            return;
        }
        if !self.tab().is_recycle {
            let cur_dir = self.tab().dir.clone();
            if cur_dir.parent().is_none() {
                self.dir_sizes.invalidate_self_and_ancestors(&cur_dir);
            } else {
                self.dir_sizes.invalidate_scope(&cur_dir);
            }
        }
        self.refresh(true);
    }
    fn on_scan_done(&mut self) {
        enum ScanSlot {
            Left(usize),
            Right,
        }

        while let Some(res) = self.worker.try_recv() {
            let slot = if self.right_tab.as_ref().map(|r| r.id == res.tab_id).unwrap_or(false) {
                ScanSlot::Right
            } else if let Some(idx) = self.tabs.iter().position(|t| t.id == res.tab_id) {
                ScanSlot::Left(idx)
            } else {
                if let Ok(payload) = res.outcome {
                    self.worker.recycle(payload.listing);
                }
                continue;
            };

            let pending_matches = match slot {
                ScanSlot::Right => self.right_tab.as_ref().unwrap().pending_gen == res.gen,
                ScanSlot::Left(idx) => self.tabs[idx].pending_gen == res.gen,
            };
            if !pending_matches {
                if let Ok(payload) = res.outcome {
                    self.worker.recycle(payload.listing);
                }
                continue;
            }

            let is_active_slot = match slot {
                ScanSlot::Right => self.right_active,
                ScanSlot::Left(idx) => !self.right_active && idx == self.active_tab,
            };

            let t_swap = Instant::now();
            let pending_sel = if is_active_slot {
                self.pending_select_name.take()
            } else {
                None
            };

            match res.outcome {
                Ok(mut payload) => {
                    let t: &mut Tab = match slot {
                        ScanSlot::Right => self.right_tab.as_mut().unwrap(),
                        ScanSlot::Left(idx) => &mut self.tabs[idx],
                    };
                    t.pending_scan = false;

                    let prev_cursor_name = if res.preserve_view {
                        t.sel
                            .cursor
                            .and_then(|r| t.listing.view.get(r).copied())
                            .map(|idx| t.listing.name_of(idx).to_vec())
                    } else {
                        None
                    };
                    let prev_scroll = t.scroll_px;

                    if res.preserve_view && !t.filter.is_empty() {
                        payload.listing.filter_view(&t.filter);
                        payload.listing.sort_view_parallel(t.sort_key, t.sort_asc);
                    }

                    let old = std::mem::replace(&mut t.listing, payload.listing);
                    self.worker.recycle(old);
                    t.recompute_max_file_size();
                    t.set_dir_meta(res.dir.clone());
                    if let Some(target_pos) = t.pending_history_pos.take() {
                        if target_pos < t.history.len() {
                            t.history_pos = target_pos;
                        }
                    } else if t.pending_push_history {
                        if t.history.is_empty() {
                            t.history.push(res.dir.clone());
                            t.history_pos = 0;
                        } else if t.history[t.history_pos] != res.dir {
                            t.history.truncate(t.history_pos + 1);
                            t.history.push(res.dir.clone());
                            t.history_pos = t.history.len() - 1;
                        }
                    }
                    t.pending_push_history = false;
                    t.pending_dir = None;

                    let remembered_view = if !res.preserve_view {
                        self.folder_views.get(&t.dir_norm).cloned()
                    } else {
                        None
                    };

                    if !res.preserve_view {
                        t.filter.clear();
                        t.filter_utf16.clear();
                        let restored_scroll = remembered_view.as_ref().map(|(s, _)| *s).unwrap_or(0.0);
                        t.scroll_px = restored_scroll;
                        t.scroll_target_px = restored_scroll;
                    } else {
                        t.scroll_px = prev_scroll;
                        t.scroll_target_px = prev_scroll;
                    }

                    let entry_len = t.listing.len();
                    t.sel.reset(entry_len);

                    let mut selected_target = false;
                    let mut need_scroll_to_cursor = false;
                    if let Some(target_name) = pending_sel {
                        let target_w: Vec<u16> = target_name.encode_utf16().collect();
                        if let Some(row) = t
                            .listing
                            .view
                            .iter()
                            .position(|&idx| eq_utf16_ci(t.listing.name_of(idx), &target_w))
                        {
                            t.sel.select_only(row, &t.listing.view);
                            selected_target = true;
                            need_scroll_to_cursor = true;
                        }
                    }

                    if !selected_target {
                        if let Some((_, Some(saved_name))) = remembered_view {
                            let saved_w: Vec<u16> = saved_name.encode_utf16().collect();
                            if let Some(row) = t
                                .listing
                                .view
                                .iter()
                                .position(|&idx| eq_utf16_ci(t.listing.name_of(idx), &saved_w))
                            {
                                t.sel.select_only(row, &t.listing.view);
                                selected_target = true;
                            }
                        }
                    }

                    if !selected_target {
                        if let Some(prev_w) = prev_cursor_name {
                            if let Some(row) = t
                                .listing
                                .view
                                .iter()
                                .position(|&idx| eq_utf16_ci(t.listing.name_of(idx), &prev_w))
                            {
                                t.sel.select_only(row, &t.listing.view);
                                selected_target = true;
                            }
                        }
                    }

                    if !selected_target && !t.listing.view.is_empty() {
                        t.sel.select_only(0, &t.listing.view);
                    }

                    t.last_scan_ms = Some(payload.scan_ms as f32);
                    t.last_sort_ms = payload.sort_ms;
                    t.last_syscalls = payload.syscalls;
                    t.is_zip = payload.is_zip;
                    t.is_recycle = payload.is_recycle;
                    t.recycle_meta = payload.recycle_meta;
                    if t.is_recycle && t.sort_key == SortKey::OriginalLocation {
                        sort_tab_view(t);
                    }
                    t.dir_size_state.clear();
                    t.dir_size_state.resize(entry_len, 0);

                    let dir_jobs: Vec<(u32, PathBuf)> = if t.is_recycle {
                        t.listing
                            .view
                            .iter()
                            .copied()
                            .filter_map(|idx| {
                                if t.listing.is_dir(idx) {
                                    if t.listing.sizes[idx as usize] > 0 {
                                        t.dir_size_state[idx as usize] = 1;
                                        None
                                    } else {
                                        t.recycle_meta
                                            .get(idx as usize)
                                            .map(|m| (idx, m.data_path.clone()))
                                    }
                                } else {
                                    None
                                }
                            })
                            .collect()
                    } else if !t.is_zip {
                        t.listing
                            .view
                            .iter()
                            .copied()
                            .filter_map(|idx| {
                                if t.listing.is_dir(idx) {
                                    let name = String::from_utf16_lossy(t.listing.name_of(idx));
                                    Some((idx, t.dir.join(name)))
                                } else {
                                    None
                                }
                            })
                            .collect()
                    } else {
                        Vec::new()
                    };

                    if dir_jobs.is_empty() {
                        self.dir_sizes.cancel_tab(res.tab_id);
                    } else if !self.first_window_logged && self.deferred_initial_dir_sizes.is_none() {
                        self.deferred_initial_dir_sizes = Some((res.tab_id, res.gen, dir_jobs));
                    } else {
                        if self.config.enable_mft_sizes {
                            self.dir_sizes.request_sizes(res.tab_id, res.gen, dir_jobs);
                        }
                    }

                    if need_scroll_to_cursor && is_active_slot {
                        self.ensure_cursor_visible();
                    }

                    if is_active_slot {
                        self.watch_active_tab();
                        self.hovered_row = None;
                        self.last_error = None;
                        self.clamp_scroll();
                        self.last_ram_mb = working_set_mb();

                        let swap_ms = t_swap.elapsed().as_secs_f64() * 1000.0;
                        let e2e_ms = self
                            .nav_t0
                            .map(|t0| t0.elapsed().as_secs_f64() * 1000.0)
                            .unwrap_or(0.0);

                        if !self.first_data_logged {
                            self.first_data_pending_paint = true;
                        } else {
                            let tag = if payload.is_zip {
                                "zip"
                            } else if res.preserve_view {
                                "watch"
                            } else {
                                "nav"
                            };
                            println!(
                                "[{:<5}] {:<24} | {:>6} items | UI block: {:>4.2} ms | scan: {:>5.2} ms | sort: {:>4.2} ms | e2e: {:>5.2} ms | RAM: {:>4.1} MB",
                                tag,
                                self.tab().dir.display(),
                                self.tab().listing.len(),
                                self.last_dispatch_ms + swap_ms,
                                payload.scan_ms,
                                payload.sort_ms,
                                e2e_ms,
                                self.last_ram_mb
                            );
                        }
                    } else {
                        self.clamp_scroll();
                    }
                }
                Err(err) => {
                    let t: &mut Tab = match slot {
                        ScanSlot::Right => self.right_tab.as_mut().unwrap(),
                        ScanSlot::Left(idx) => &mut self.tabs[idx],
                    };
                    t.pending_scan = false;
                    t.pending_dir = None;
                    t.pending_push_history = false;
                    t.pending_history_pos = None;
                    if is_active_slot {
                        if looks_like_password_error(&err) {
                            if let Some((arch_path, _)) = split_archive_path(&res.dir) {
                                self.begin_archive_password(arch_path, Some(res.dir), None, err.to_ascii_lowercase().contains("wrong"));
                            } else {
                                self.last_error =
                                    Some(format!("Cannot open {}: {}", res.dir.display(), err));
                            }
                        } else {
                            self.last_error =
                                Some(format!("Cannot open {}: {}", res.dir.display(), err));
                        }
                    }
                }
            }

            self.refresh_status_text();
            self.invalidate();
        }
    }
    fn on_op_done(&mut self) {
        unsafe {
            KillTimer(self.hwnd.0, OP_TIMER_ID);
        }
        while let Some(sum) = self.ops.try_recv() {
            if sum.was_move && sum.errors == 0 && !sum.cancelled {
                self.cut_dir = None;
                self.cut_all = false;
                self.cut_names.clear();
                clipboard_clear(self.hwnd);
            }
            if sum.was_move && !sum.moved_pairs.is_empty() {
                self.history.push(crate::history::UndoAction::Move {
                    pairs: sum.moved_pairs,
                });
            } else if sum.label == "Recycle"
                && sum.errors == 0
                && !sum.cancelled
                && !sum.recycled_paths.is_empty()
            {
                self.history.push(crate::history::UndoAction::Recycle {
                    paths: sum.recycled_paths,
                });
            }
            let secs = (sum.elapsed_ms / 1000.0).max(0.000_001);
            let fps = sum.files as f64 / secs;
            let mb = sum.bytes as f64 / (1024.0 * 1024.0);
            let mbps = mb / secs;

            println!(
                "[op]    {:<7} | {:>6} files ({:>6.1} MB) | {:>7.1} ms | {:>8.0} files/s | {:>6.1} MB/s | {} threads | err: {}",
                sum.label, sum.files, mb, sum.elapsed_ms, fps, mbps, sum.threads, sum.errors
            );

            if let Some(err) = sum.first_error {
                println!("[op]    Error detail: {err}");
                if sum.label == "Extract" && looks_like_password_error(&err) {
                    if let Some((arch_path, dest_dir)) = self.last_extract_req.take() {
                        let wrong = err.to_ascii_lowercase().contains("wrong");
                        self.begin_archive_password(arch_path, None, Some(dest_dir), wrong);
                        return;
                    }
                }
                self.last_error = Some(format!(
                    "{} finished with {} error(s): {}",
                    sum.label, sum.errors, err
                ));
                self.status_flash = None;
            } else if sum.cancelled {
                self.status_flash = Some(format!(
                    "{} cancelled ({} files done)",
                    sum.label, sum.files
                ));
            } else if sum.bytes > 0 {
                self.status_flash = Some(format!(
                    "{}: {} file(s) ({:.1} MB) in {:.1} ms ({:.0} files/s, {:.1} MB/s)",
                    sum.label, sum.files, mb, sum.elapsed_ms, fps, mbps
                ));
            } else {
                self.status_flash = Some(format!(
                    "{}: {} item(s) in {:.1} ms ({:.0} files/s)",
                    sum.label, sum.files, sum.elapsed_ms, fps
                ));
            }

            if sum.select_after.is_some() {
                self.pending_select_name = sum.select_after;
            }
            self.suppress_watch_until = Some(Instant::now() + Duration::from_millis(300));
            let active_dir = self.tab().dir.clone();
            self.dir_sizes.invalidate_scope(&active_dir);
            if let Some((other_dir, _)) = self.other_pane_dir() {
                self.dir_sizes.invalidate_scope(&other_dir);
            }
            if sum.files >= 500 || sum.bytes >= 64 * 1024 * 1024 {
                unsafe {
                    let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
                }
            }
            self.reload_sidebar();
            self.refresh(false);
            self.refresh_inactive_pane();
        }
    }

    fn start_op_timer(&self) {
        unsafe {
            SetTimer(self.hwnd.0, OP_TIMER_ID, 60, std::ptr::null());
        }
    }

    fn selected_names(&self) -> Vec<String> {
        let t = self.tab();
        t.sel
            .selected_indices(&t.listing.view)
            .into_iter()
            .map(|idx| String::from_utf16_lossy(t.listing.name_of(idx)))
            .collect()
    }

    fn selected_paths(&self) -> Vec<PathBuf> {
        let dir = &self.tab().dir;
        self.selected_names()
            .into_iter()
            .map(|name| dir.join(name))
            .collect()
    }

    fn apply_ctx_action(&mut self, action: CtxAction) {
        match action {
            CtxAction::None => {}
            CtxAction::Rename => self.begin_inline_rename(),
            CtxAction::Copy => self.do_copy_or_cut(false),
            CtxAction::Cut => self.do_copy_or_cut(true),
            CtxAction::Paste => self.do_paste(),
            CtxAction::Delete { permanent } => {
                if permanent {
                    self.prompt_perm_delete();
                } else {
                    self.do_recycle_delete();
                }
            }
            CtxAction::ShellInvoked => {
                self.status_flash = None;
                self.refresh(true);
            }
            CtxAction::Error(e) => {
                self.last_error = Some(e);
                self.refresh_status_text();
                self.invalidate();
            }
        }
    }

    fn do_copy_or_cut(&mut self, is_cut: bool) {
        let t0 = Instant::now();
        let t = self.tab();
        let idxs = t.sel.selected_indices(&t.listing.view);
        if idxs.is_empty() {
            return;
        }
        let res = clipboard_set_dir_items(self.hwnd, &t.dir_utf16, &t.listing, &idxs, is_cut);
        let cur_dir = t.dir.clone();
        let total_len = t.listing.len();
        let cut_names = if is_cut && idxs.len() != total_len {
            idxs.iter()
                .map(|&idx| t.listing.name_of(idx).to_vec())
                .collect()
        } else {
            HashSet::new()
        };

        match res {
            Ok(()) => {
                if is_cut {
                    self.cut_dir = Some(cur_dir);
                    self.cut_all = idxs.len() == total_len;
                    self.cut_names = cut_names;
                    self.status_flash = Some(format!("Cut {} item(s) to clipboard", idxs.len()));
                } else {
                    self.cut_dir = None;
                    self.cut_all = false;
                    self.cut_names.clear();
                    self.status_flash = Some(format!("Copied {} item(s) to clipboard", idxs.len()));
                }
                self.last_error = None;
                println!(
                    "[clip]  {:<5} {:>6} items | UI block: {:>5.2} ms",
                    if is_cut { "Cut" } else { "Copy" },
                    idxs.len(),
                    t0.elapsed().as_secs_f64() * 1000.0
                );
            }
            Err(e) => self.last_error = Some(e),
        }
        self.refresh_status_text();
        self.invalidate();
    }

    fn do_paste(&mut self) {
        let t0 = Instant::now();
        let Some(raw) = clipboard_read_raw_drop(self.hwnd) else {
            self.status_flash = Some("Clipboard has no files to paste".into());
            self.refresh_status_text();
            self.invalidate();
            return;
        };
        let dest = self.tab().dir.clone();
        if self.ops.start_paste(raw, dest) {
            println!(
                "[clip]  Paste dispatch   | UI block: {:>5.2} ms",
                t0.elapsed().as_secs_f64() * 1000.0
            );
            self.status_flash = None;
            self.last_error = None;
            self.start_op_timer();
            self.refresh_status_text();
            self.invalidate();
        } else {
            self.status_flash = Some("Another file operation is already running".into());
            self.refresh_status_text();
            self.invalidate();
        }
    }

    fn selected_recycle_items(&self) -> Vec<crate::recycle::RecycleItemMeta> {
        let t = self.tab();
        if !t.is_recycle {
            return Vec::new();
        }
        let mut out = Vec::new();
        for &idx in &t.listing.view {
            if t.sel.contains(idx) {
                if let Some(meta) = t.recycle_meta.get(idx as usize) {
                    out.push(meta.clone());
                }
            }
        }
        if out.is_empty() {
            if let Some(row) = t.sel.cursor {
                if let Some(&idx) = t.listing.view.get(row) {
                    if let Some(meta) = t.recycle_meta.get(idx as usize) {
                        out.push(meta.clone());
                    }
                }
            }
        }
        out
    }

    fn do_restore_recycle_selected(&mut self) {
        let items = self.selected_recycle_items();
        if items.is_empty() {
            return;
        }
        let (ok_n, err_n, last_err) = crate::recycle::restore_items(&items);
        if err_n == 0 {
            self.last_error = None;
            self.status_flash = Some(format!("Restored {ok_n} item(s)"));
        } else {
            self.status_flash = if ok_n > 0 {
                Some(format!("Restored {ok_n} item(s), {err_n} failed"))
            } else {
                None
            };
            self.last_error = last_err;
        }
        self.refresh(false);
    }

    fn do_delete_recycle_selected(&mut self) {
        let items = self.selected_recycle_items();
        if items.is_empty() {
            return;
        }
        let (ok_n, err_n, last_err) = crate::recycle::delete_items_permanently(&items);
        if err_n == 0 {
            self.last_error = None;
            self.status_flash = Some(format!("Permanently deleted {ok_n} item(s)"));
        } else {
            self.status_flash = if ok_n > 0 {
                Some(format!("Deleted {ok_n} item(s), {err_n} failed"))
            } else {
                None
            };
            self.last_error = last_err;
        }
        self.refresh(false);
    }

    fn do_restore_all_recycle(&mut self) {
        let items = self.tab().recycle_meta.clone();
        if items.is_empty() {
            return;
        }
        let (ok_n, err_n, last_err) = crate::recycle::restore_items(&items);
        if err_n == 0 {
            self.last_error = None;
            self.status_flash = Some(format!("Restored all {ok_n} item(s)"));
        } else {
            self.status_flash = if ok_n > 0 {
                Some(format!("Restored {ok_n} item(s), {err_n} failed"))
            } else {
                None
            };
            self.last_error = last_err;
        }
        self.refresh(false);
    }

    fn spawn_recycle_open(&mut self, data_path: PathBuf, display_name: String) {
        self.last_error = None;
        self.status_flash = Some(format!("Opening recycled item: {display_name}..."));
        self.refresh_status_text();
        self.invalidate();

        unsafe {
            let _ = AllowSetForegroundWindow(u32::MAX);
        }

        let hwnd_raw = self.hwnd.0 as usize;
        let out_q = std::sync::Arc::clone(&self.shell_open_results);
        let _ = std::thread::Builder::new()
            .name("fastfm-recycle-open".into())
            .spawn(move || {
                const MAX_TEMP_COPY_BYTES: u64 = 64 * 1024 * 1024;
                let open_target = match std::fs::metadata(&data_path) {
                    Ok(m) if m.len() <= MAX_TEMP_COPY_BYTES => {
                        let preview_dir = std::env::temp_dir().join("fastfm_recycle_preview");
                        let _ = std::fs::create_dir_all(&preview_dir);
                        let safe_name: String = display_name
                            .chars()
                            .map(|c| if matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') { '_' } else { c })
                            .collect();
                        let tmp_path = preview_dir.join(if safe_name.is_empty() { "recycled_item" } else { &safe_name });
                        if std::fs::copy(&data_path, &tmp_path).is_ok() {
                            tmp_path
                        } else {
                            data_path.clone()
                        }
                    }
                    _ => data_path.clone(),
                };

                let rep = open_path_with_shell(
                    HWND(hwnd_raw as *mut c_void),
                    &open_target,
                    open_target.parent(),
                    "recycle",
                );
                let outcome = if rep.ok {
                    ShellOpenOutcome {
                        ok: true,
                        flash: Some(format!("Opened recycled copy: {display_name}")),
                        error_msg: None,
                    }
                } else {
                    ShellOpenOutcome {
                        ok: false,
                        flash: None,
                        error_msg: rep.error_msg,
                    }
                };
                if let Ok(mut q) = out_q.lock() {
                    q.push(outcome);
                }
                unsafe {
                    PostMessageW(hwnd_raw as *mut c_void, WM_APP_SHELL_OPEN_DONE, 0, 0);
                }
            });
    }

    fn do_empty_recycle_bin(&mut self) {
        match crate::recycle::empty_recycle_bin(self.hwnd.0) {
            Ok(true) => {
                self.last_error = None;
                self.status_flash = Some("Recycle Bin emptied".into());
                self.refresh(false);
            }
            Ok(false) => {
                self.refresh(false);
            }
            Err(e) => {
                self.last_error = Some(e);
                self.refresh_status_text();
                self.invalidate();
            }
        }
    }

    fn do_recycle_delete(&mut self) {
        if self.tab().is_recycle {
            self.do_delete_recycle_selected();
            return;
        }
        let targets = self.selected_paths();
        if targets.is_empty() {
            return;
        }
        if self.ops.start_recycle(targets) {
            self.status_flash = None;
            self.last_error = None;
            self.start_op_timer();
            self.refresh_status_text();
            self.invalidate();
        }
    }

    fn prompt_perm_delete(&mut self) {
        if self.tab().is_recycle {
            self.do_delete_recycle_selected();
            return;
        }
        let targets = self.selected_paths();
        if targets.is_empty() {
            return;
        }
        if !self.config.confirm_delete {
            if self.ops.start_perm_delete(targets) {
                self.status_flash = None;
                self.last_error = None;
                self.start_op_timer();
            }
            self.refresh_status_text();
            self.invalidate();
            return;
        }
        self.focus = FocusMode::ConfirmPermDelete { targets };
        self.refresh_status_text();
        self.invalidate();
    }

    fn do_undo(&mut self) {
        match self.history.undo() {
            Ok(Some(msg)) => {
                let dir = self.tab().dir.clone();
                self.status_flash = Some(msg);
                self.last_error = None;
                self.suppress_watch_until = Some(Instant::now() + Duration::from_millis(250));
                self.dir_sizes.invalidate_scope(&dir);
                self.refresh(true);
            }
            Ok(None) => {
                self.status_flash = Some("Nothing to undo".into());
                self.refresh_status_text();
                self.invalidate();
            }
            Err(e) => {
                self.last_error = Some(e);
                self.refresh_status_text();
                self.invalidate();
            }
        }
    }

    fn do_redo(&mut self) {
        match self.history.redo() {
            Ok(Some(msg)) => {
                let dir = self.tab().dir.clone();
                self.status_flash = Some(msg);
                self.last_error = None;
                self.suppress_watch_until = Some(Instant::now() + Duration::from_millis(250));
                self.dir_sizes.invalidate_scope(&dir);
                self.refresh(true);
            }
            Ok(None) => {
                self.status_flash = Some("Nothing to redo".into());
                self.refresh_status_text();
                self.invalidate();
            }
            Err(e) => {
                self.last_error = Some(e);
                self.refresh_status_text();
                self.invalidate();
            }
        }
    }

    fn begin_inline_rename(&mut self) {
        if self.tab().is_zip { return; }
        if self.tab().sel.count > 1 {
            let targets = self.selected_paths();
            if targets.len() > 1 {
                self.inline_text = "{name}_{n:03}.{ext}".to_string();
                self.inline_select_len = self.inline_text.chars().count();
                self.inline_cursor = self.inline_select_len;
                self.sync_inline_utf16();
                self.focus = FocusMode::BatchRename { targets };
                self.refresh_status_text();
                self.invalidate();
                return;
            }
        }
        let t = self.tab();
        let Some(row) = t.sel.cursor else { return };
        let Some(&idx) = t.listing.view.get(row) else {
            return;
        };
        let orig_name = String::from_utf16_lossy(t.listing.name_of(idx));
        let is_dir = t.listing.is_dir(idx);
        let stem_chars = if !is_dir {
            if let Some(dot) = orig_name.rfind('.') {
                if dot > 0 {
                    orig_name[..dot].chars().count()
                } else {
                    orig_name.chars().count()
                }
            } else {
                orig_name.chars().count()
            }
        } else {
            orig_name.chars().count()
        };

        self.inline_text = orig_name.clone();
        self.inline_select_len = stem_chars;
        self.inline_cursor = stem_chars;
        self.sync_inline_utf16();
        self.focus = FocusMode::InlineRename { row, orig_name };
        self.ensure_cursor_visible();
        self.refresh_status_text();
        self.invalidate();
    }

    fn begin_new_folder(&mut self) {
        if self.tab().is_zip { return; }
        self.inline_text = "New folder".to_string();
        self.inline_select_len = self.inline_text.chars().count();
        self.inline_cursor = self.inline_select_len;
        self.sync_inline_utf16();
        self.focus = FocusMode::NewFolder;
        self.refresh_status_text();
        self.invalidate();
    }

    fn sync_inline_utf16(&mut self) {
        let mut display = String::with_capacity(self.inline_text.len() + 2);
        if self.inline_select_len > 0 {
            let b = char_to_byte(&self.inline_text, self.inline_select_len);
            display.push('[');
            display.push_str(&self.inline_text[..b]);
            display.push(']');
            display.push_str(&self.inline_text[b..]);
        } else {
            let b = char_to_byte(&self.inline_text, self.inline_cursor);
            display.push_str(&self.inline_text[..b]);
            display.push('|');
            display.push_str(&self.inline_text[b..]);
        }
        self.inline_utf16 = display.encode_utf16().collect();
    }

    fn inline_insert_str(&mut self, s: &str) {
        if self.inline_select_len > 0 {
            let b = char_to_byte(&self.inline_text, self.inline_select_len);
            self.inline_text.replace_range(0..b, s);
            self.inline_cursor = s.chars().count();
            self.inline_select_len = 0;
        } else {
            let b = char_to_byte(&self.inline_text, self.inline_cursor);
            self.inline_text.insert_str(b, s);
            self.inline_cursor += s.chars().count();
        }
        self.sync_inline_utf16();
    }

    fn commit_inline(&mut self) {
        let mode = std::mem::replace(&mut self.focus, FocusMode::List);
        let dir = self.tab().dir.clone();
        match mode {
            FocusMode::InlineRename { orig_name, .. } => {
                match rename_item(&dir, &orig_name, &self.inline_text) {
                    Ok(new_name) => {
                        if new_name != orig_name {
                            self.pending_select_name = Some(new_name.clone());
                            self.status_flash = Some(format!("Renamed to {new_name}"));
                            self.last_error = None;
                            self.suppress_watch_until =
                                Some(Instant::now() + Duration::from_millis(250));
                            self.dir_sizes.invalidate_scope(&dir);
                            self.refresh(true);
                            return;
                        }
                    }
                    Err(e) => self.last_error = Some(e),
                }
            }
            FocusMode::BatchRename { targets } => {
                match crate::history::execute_batch_rename(&targets, &self.inline_text) {
                    Ok(pairs) => {
                        let count = pairs.len();
                        self.history.push(crate::history::UndoAction::BatchRename { pairs });
                        self.status_flash = Some(format!("Batch renamed {count} item(s)  (Ctrl+Z to undo)"));
                        self.last_error = None;
                        self.suppress_watch_until = Some(Instant::now() + Duration::from_millis(250));
                        self.dir_sizes.invalidate_scope(&dir);
                        self.refresh(true);
                        return;
                    }
                    Err(e) => self.last_error = Some(e),
                }
            }
            FocusMode::NewFolder => match create_new_folder(&dir, &self.inline_text) {
                Ok(created) => {
                    self.history.push(crate::history::UndoAction::CreateDir { path: dir.join(&created) });
                    self.pending_select_name = Some(created.clone());
                    self.status_flash = Some(format!("Created folder {created}"));
                    self.last_error = None;
                    self.suppress_watch_until = Some(Instant::now() + Duration::from_millis(250));
                    self.dir_sizes.invalidate_scope(&dir);
                    self.refresh(true);
                    return;
                }
                Err(e) => self.last_error = Some(e),
            },
            _ => {}
        }
        self.refresh_status_text();
        self.invalidate();
    }

    fn begin_addr_edit(&mut self) {
        self.focus = FocusMode::AddressBar;
        self.addr_edit = self.tab().dir.to_string_lossy().into_owned();
        self.addr_select_all = true;
        self.addr_ac_matches.clear();
        self.addr_ac_idx = 0;
        self.sync_addr_utf16();
        self.invalidate();
    }

    fn sync_addr_utf16(&mut self) {
        if self.addr_ac_matches.len() > 1 {
            self.addr_edit_utf16 = format!(
                "{}|   [{}/{}]",
                self.addr_edit,
                self.addr_ac_idx + 1,
                self.addr_ac_matches.len()
            )
            .encode_utf16()
            .collect();
        } else {
            self.addr_edit_utf16 = format!("{}|", self.addr_edit).encode_utf16().collect();
        }
    }

    fn clear_addr_autocomplete(&mut self) {
        self.addr_ac_matches.clear();
        self.addr_ac_idx = 0;
    }

    fn addr_autocomplete(&mut self, reverse: bool) {
        if self.addr_ac_matches.is_empty() {
            let base_dir = self.tab().dir.clone();
            let matches = complete_dir_prefix(&self.addr_edit, &base_dir, self.config.show_hidden);
            if matches.is_empty() {
                return;
            }
            if matches.len() == 1 {
                let mut chosen = matches[0].clone();
                if !chosen.ends_with('\\') {
                    chosen.push('\\');
                }
                self.addr_edit = chosen;
                self.addr_select_all = false;
                self.clear_addr_autocomplete();
                self.sync_addr_utf16();
                self.invalidate();
                return;
            }
            self.addr_ac_matches = matches;
            self.addr_ac_idx = if reverse {
                self.addr_ac_matches.len() - 1
            } else {
                0
            };
        } else {
            let n = self.addr_ac_matches.len();
            if reverse {
                self.addr_ac_idx = (self.addr_ac_idx + n - 1) % n;
            } else {
                self.addr_ac_idx = (self.addr_ac_idx + 1) % n;
            }
        }
        self.addr_edit = self.addr_ac_matches[self.addr_ac_idx].clone();
        self.addr_select_all = false;
        self.sync_addr_utf16();
        self.invalidate();
    }

    fn open_breadcrumb_menu(
        &mut self,
        client_x: i32,
        client_y: i32,
        dir: &Path,
        active_child: Option<&str>,
    ) {
        if !dir.is_dir() {
            return;
        }
        let entries = list_breadcrumb_subdirs(dir, self.config.show_hidden);
        let mut pt = windows::Win32::Foundation::POINT {
            x: client_x,
            y: client_y,
        };
        unsafe {
            ClientToScreen(self.hwnd.0, &mut pt);
        }
        if let Some(picked) = crate::menu::show_breadcrumb_menu(
            self.hwnd,
            pt.x,
            pt.y,
            &entries,
            active_child,
        ) {
            self.status_flash = None;
            self.navigate(picked, true);
        }
    }

    fn commit_addr_edit(&mut self) {
        self.clear_addr_autocomplete();
        let trimmed = self.addr_edit.trim().trim_matches('"');
        if !trimmed.is_empty() {
            self.status_flash = None;
            self.navigate(PathBuf::from(trimmed), true);
        } else {
            self.focus = FocusMode::List;
            self.invalidate();
        }
    }

    fn apply_filter(&mut self) {
        let t0 = Instant::now();
        let tab = self.tab_mut();
        let query = tab.filter.clone();
        let sk = tab.sort_key;
        let sa = tab.sort_asc;
        let _ = (sk, sa);
        tab.listing.filter_view(&query);
        sort_tab_view(tab);
        tab.last_sort_ms = t0.elapsed().as_secs_f64() * 1000.0;
        tab.scroll_px = 0.0; tab.scroll_target_px = 0.0;
        tab.sel.clear_bits();
        tab.sel.cursor = None;
        tab.sel.anchor = None;
        if !tab.listing.view.is_empty() {
            tab.sel.select_only(0, &tab.listing.view);
        }
        tab.filter_utf16 = tab.filter.encode_utf16().collect();
        self.refresh_status_text();
    }

    fn toggle_sort(&mut self, key: SortKey) {
        let t0 = Instant::now();
        let tab = self.tab_mut();
        if tab.sort_key == key {
            tab.sort_asc = !tab.sort_asc;
        } else {
            tab.sort_key = key;
            tab.sort_asc = matches!(key, SortKey::Name | SortKey::OriginalLocation);
        }
        let sk = tab.sort_key;
        let sa = tab.sort_asc;
        let norm_dir = norm_path(&tab.dir);
        if self.folder_sorts.len() < 64 || self.folder_sorts.contains_key(&norm_dir) {
            self.folder_sorts.insert(norm_dir, (sk, sa));
        }
        let tab = self.tab_mut();
        sort_tab_view(tab);
        tab.last_sort_ms = t0.elapsed().as_secs_f64() * 1000.0;
        tab.scroll_px = 0.0; tab.scroll_target_px = 0.0;
        self.refresh_status_text();
    }

    fn ensure_cursor_visible(&mut self) {
        let view_h = self.list_height();
        let tab = self.tab_mut();
        if let Some(cur) = tab.sel.cursor {
            let row_top = cur as f32 * live_row_h();
            let row_bot = row_top + live_row_h();
            if row_top < tab.scroll_px {
                tab.scroll_px = row_top;
                tab.scroll_target_px = row_top;
            } else if row_bot > tab.scroll_px + view_h {
                let v = row_bot - view_h;
                tab.scroll_px = v;
                tab.scroll_target_px = v;
            }
        }
        self.clamp_scroll();
    }

    fn move_cursor(&mut self, delta: isize, shift: bool) {
        let tab = self.tab_mut();
        let n = tab.listing.view.len();
        if n == 0 {
            tab.sel.cursor = None;
            return;
        }
        let cur = tab.sel.cursor.unwrap_or(0) as isize;
        let next = (cur + delta).clamp(0, (n - 1) as isize) as usize;
        if shift {
            tab.sel.select_range(next, &tab.listing.view, false);
        } else {
            tab.sel.select_only(next, &tab.listing.view);
        }
        self.ensure_cursor_visible();
        self.refresh_status_text();
    }

    fn jump_cursor(&mut self, row: usize, shift: bool) {
        let tab = self.tab_mut();
        if tab.listing.view.is_empty() {
            return;
        }
        let target = row.min(tab.listing.view.len() - 1);
        if shift {
            tab.sel.select_range(target, &tab.listing.view, false);
        } else {
            tab.sel.select_only(target, &tab.listing.view);
        }
        self.ensure_cursor_visible();
        self.refresh_status_text();
    }

    fn activate_cursor(&mut self, trigger: &str) {
        let t = self.tab();
        let Some(row) = t.sel.cursor else { return };
        let Some(&idx) = t.listing.view.get(row) else {
            return;
        };
        let name_u16 = t.listing.name_of(idx);
        let is_zip_entry = !t.is_zip && !t.listing.is_dir(idx) && is_archive_name_utf16(name_u16);
        let name = String::from_utf16_lossy(name_u16);
        let full = t.dir.join(&name);
        let is_dir = t.listing.is_dir(idx);
        let cur_dir = t.dir.clone();
        let in_zip = t.is_zip;
        if t.is_recycle {
            if let Some(meta) = t.recycle_meta.get(idx as usize).cloned() {
                if meta.is_dir {
                    self.status_flash = None;
                    self.navigate(meta.data_path, true);
                } else {
                    self.spawn_recycle_open(meta.data_path, meta.display_name);
                }
            }
            return;
        }

        if is_dir || is_zip_entry {
            self.status_flash = None;
            self.navigate(full, true);
        } else if in_zip {
            if let Some((zip_file, inner_dir)) = split_archive_path(&cur_dir) {
                let inner_file = if inner_dir.is_empty() {
                    name.clone()
                } else {
                    format!("{inner_dir}/{name}")
                };
                self.spawn_zip_extract_and_open(zip_file, inner_file, name);
            }
        } else {
            self.spawn_shell_open(full, Some(cur_dir), name, trigger.to_string());
        }
    }

    fn spawn_shell_open(
        &mut self,
        full: PathBuf,
        work_dir: Option<PathBuf>,
        label: String,
        trigger: String,
    ) {
        self.last_error = None;
        self.status_flash = Some(format!("Opening {label}..."));
        self.refresh_status_text();
        self.invalidate();

        unsafe {
            let _ = AllowSetForegroundWindow(u32::MAX);
        }

        let hwnd_raw = self.hwnd.0 as usize;
        let out_q = std::sync::Arc::clone(&self.shell_open_results);
        let _ = std::thread::Builder::new()
            .name("fastfm-open".into())
            .spawn(move || {
                let rep = open_path_with_shell(
                    HWND(hwnd_raw as *mut c_void),
                    &full,
                    work_dir.as_deref(),
                    &trigger,
                );
                let outcome = if rep.ok {
                    ShellOpenOutcome {
                        ok: true,
                        flash: Some(format!(
                            "Opened {} ({}, {:.1} ms)",
                            label, rep.method, rep.elapsed_ms
                        )),
                        error_msg: None,
                    }
                } else {
                    ShellOpenOutcome {
                        ok: false,
                        flash: None,
                        error_msg: rep.error_msg,
                    }
                };
                if let Ok(mut q) = out_q.lock() {
                    q.push(outcome);
                }
                unsafe {
                    PostMessageW(hwnd_raw as *mut c_void, WM_APP_SHELL_OPEN_DONE, 0, 0);
                }
            });
    }

    fn spawn_zip_extract_and_open(&mut self, zip_file: PathBuf, inner_file: String, label: String) {
        self.last_error = None;
        self.status_flash = Some(format!("Extracting {label}..."));
        self.refresh_status_text();
        self.invalidate();

        unsafe {
            let _ = AllowSetForegroundWindow(u32::MAX);
        }

        let hwnd_raw = self.hwnd.0 as usize;
        let out_q = std::sync::Arc::clone(&self.shell_open_results);
        let _ = std::thread::Builder::new()
            .name("fastfm-zip-open".into())
            .spawn(move || {
                let outcome = match extract_single_to_temp(&zip_file, &inner_file) {
                    Ok(temp_path) => {
                        let rep = open_path_with_shell(
                            HWND(hwnd_raw as *mut c_void),
                            &temp_path,
                            None,
                            "zip",
                        );
                        if rep.ok {
                            ShellOpenOutcome {
                                ok: true,
                                flash: Some(format!(
                                    "Opened from archive: {}",
                                    temp_path.display()
                                )),
                                error_msg: None,
                            }
                        } else {
                            ShellOpenOutcome {
                                ok: false,
                                flash: None,
                                error_msg: rep.error_msg,
                            }
                        }
                    }
                    Err(e) => ShellOpenOutcome {
                        ok: false,
                        flash: None,
                        error_msg: Some(e),
                    },
                };
                if let Ok(mut q) = out_q.lock() {
                    q.push(outcome);
                }
                unsafe {
                    PostMessageW(hwnd_raw as *mut c_void, WM_APP_SHELL_OPEN_DONE, 0, 0);
                }
            });
    }

    fn on_shell_open_done(&mut self) {
        let items = match self.shell_open_results.lock() {
            Ok(mut q) => std::mem::take(&mut *q),
            Err(_) => return,
        };
        if items.is_empty() {
            return;
        }
        for item in items {
            if item.ok {
                self.last_error = None;
                self.status_flash = item.flash;
            } else {
                self.status_flash = None;
                self.last_error = item.error_msg;
            }
        }
        self.refresh_status_text();
        self.invalidate();
    }

    fn refresh_status_text(&mut self) {
        self.sync_preview_selection();
        let tab = self.tab();
        let mut right = String::new();
        let left = if let Some(ds) = &self.drop_state {
            right = "Ctrl: Copy  \u{00B7}  Shift: Move".into();
            format!(
                "Drop to {} into {}",
                if ds.is_move { "Move" } else { "Copy" },
                ds.dest_dir.display()
            )
        } else if let FocusMode::ConfirmPermDelete { targets } = &self.focus {
            format!(
                "Permanently delete {} item(s)? (Skips Recycle Bin)  \u{00B7}  Enter confirms, Esc cancels",
                targets.len()
            )
        } else if self.ops.progress().is_active() {
            let p = self.ops.progress();
            let done = p.files_done.load(Ordering::Relaxed);
            let total = p.files_total.load(Ordering::Relaxed);
            let b_done = p.bytes_done.load(Ordering::Relaxed);
            right = "Esc cancels".into();
            if total > 0 && b_done > 0 {
                let pct = ((done as f64 / total as f64) * 100.0).min(100.0);
                format!(
                    "{}... {} / {} files ({:.1} MB, {:.0}%)",
                    p.kind_label(),
                    done,
                    total,
                    b_done as f64 / (1024.0 * 1024.0),
                    pct
                )
            } else if total > 0 {
                format!("{}... {} / {} items", p.kind_label(), done, total)
            } else {
                format!("{}... preparing", p.kind_label())
            }
        } else if let Some(err) = &self.last_error {
            err.clone()
        } else if let FocusMode::ArchivePassword {
            archive_path,
            wrong_attempt,
            ..
        } = &self.focus
        {
            let name = archive_path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "archive".into());
            if *wrong_attempt {
                format!("Wrong password for {name} - try again and press Enter (Esc cancels)")
            } else {
                format!("Password required for {name}  |  Type password and press Enter (Esc cancels)")
            }
        } else if let FocusMode::CompressZip { store_only, .. } = &self.focus {
            right = "Enter starts  \u{00B7}  Esc cancels".into();
            format!(
                "Compress to ZIP ({})",
                if *store_only { "Store 0%" } else { "Fast Deflate" }
            )
        } else if let FocusMode::BatchRename { targets } = &self.focus {
            right = "Tokens: {name} {ext} {n:03}  |  s/old/new  |  Enter applies".into();
            let sample = targets
                .first()
                .and_then(|p| p.file_name())
                .map(|n| {
                    let orig = n.to_string_lossy();
                    let next = crate::history::apply_rename_pattern(&orig, &self.inline_text, 1);
                    format!("Batch rename ({} items): {} -> {}", targets.len(), orig, next)
                })
                .unwrap_or_else(|| format!("Batch rename ({} items)", targets.len()));
            sample
        } else if let FocusMode::NewFolder = &self.focus {
            right = "Enter creates  \u{00B7}  Esc cancels".into();
            "New folder".to_string()
        } else if let FocusMode::InlineRename { .. } = &self.focus {
            right = "Enter renames  \u{00B7}  Esc cancels".into();
            "Rename item".to_string()
        } else if tab.pending_scan {
            let target = tab.pending_dir.as_ref().unwrap_or(&tab.dir);
            format!("Scanning {}...", target.display())
        } else if let Some(flash) = &self.status_flash {
            right = format!("{:.1} MB", self.last_ram_mb);
            flash.clone()
        } else {
            let shown = tab.listing.view.len();
            let total = tab.listing.len();
            let sel_part = if tab.sel.count > 1 {
                let bytes = tab.sel.selected_bytes(&tab.listing);
                let mut sb = [0u16; 24];
                let sl = format_size_u16(bytes, &mut sb);
                let s_str = String::from_utf16_lossy(&sb[..sl]);
                format!("  \u{00B7}  {} selected ({})", tab.sel.count, s_str)
            } else {
                String::new()
            };
            let recycle_orig = if tab.is_recycle && tab.sel.count <= 1 {
                tab.sel
                    .cursor
                    .and_then(|r| tab.listing.view.get(r).copied())
                    .and_then(|idx| tab.recycle_meta.get(idx as usize))
                    .and_then(|m| m.original_path.parent())
                    .map(|p| format!("  \u{00B7}  From: {}", p.display()))
                    .unwrap_or_default()
            } else {
                String::new()
            };
            let mode = if tab.is_recycle {
                "Recycle Bin"
            } else if tab.is_zip {
                "Archive"
            } else {
                "Live"
            };
            right = format!(
                "{}  \u{00B7}  {:.1} MB  \u{00B7}  {}  \u{00B7}  {}",
                tab.last_scan_ms.map(format_scan_ms).unwrap_or_else(|| "<0.1 ms".to_string()), self.last_ram_mb, mode, self.config.theme_name
            );
            if shown == total {
                format!("{total} items{sel_part}{recycle_orig}")
            } else {
                format!("{shown} of {total} items{sel_part}{recycle_orig}  \u{00B7}  Esc clears filter")
            }
        };
        self.status_utf16 = left.encode_utf16().collect();
        self.status_right_utf16 = right.encode_utf16().collect();
    }

    fn invalidate(&self) {
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }

    fn paint(&mut self, screen_dc: *mut c_void) {
        let t_draw = Instant::now();
        let px_w = self.px_w.max(1) as i32;
        let px_h = self.px_h.max(1) as i32;
        let scale = self.dpi / 96.0;
        let _w = self.dip_w();
        let h = self.dip_h();
        let toolbar_top = self.toolbar_top();
        let body_top = self.body_top();
        let pane_hdr_top = self.pane_header_top();
        let list_top = self.list_top();
        let status_top = (h - self.status_height()).max(list_top);
        let list_bot = self.list_bottom().max(list_top);
        let shelf_layout = self.shelf_layout_dip();
        let shelf_can_write = !self.tab().is_zip && !self.tab().is_recycle && !self.shelf_items.is_empty();
        let recycle_bar_layout = self.recycle_bar_layout_dip();
        let (recycle_item_count, recycle_total_bytes, recycle_has_sel) = if recycle_bar_layout.is_some() {
            let t = self.tab();
            let count = t.listing.len();
            let bytes: u64 = t.listing.sizes.iter().copied().sum();
            let has_sel = count > 0 && (t.sel.count > 0 || t.sel.cursor.is_some());
            (count, bytes, has_sel)
        } else {
            (0usize, 0u64, false)
        };
        let shelf_drop_active = self
            .drop_state
            .as_ref()
            .map(|d| d.highlight == DropHighlight::Shelf)
            .unwrap_or(false);
        let pane_l = self.pane_left();
        let is_split = self.is_split();
        let left_bounds = self.pane_bounds_dip(false);
        let right_bounds = self.pane_bounds_dip(true);

        let (al, at, ar, ab) = self.addr_rect_dip();
        let (fl, ft, fr, fb) = self.filter_rect_dip();
        let (pl, pt, pr, pb) = self.pc_btn_rect_dip();
        let (sl, st, sr, sb) = self.split_btn_rect_dip();
        let (pvl, pvt, pvr, pvb) = self.preview_btn_rect_dip();
        let (ctl, ctt, ctr, ctb) = self.cmd_toggle_rect_dip();
        let (gl, gt, gr, gb) = self.settings_btn_rect_dip();
        let (tml, tmt, tmr, tmb) = self.cmd_terminal_rect_dip();
        let cmd_left_rects = self.cmd_left_rects_dip();
        let cmd_bar_top = self.cmd_bar_top();
        let show_cmd_bar = self.show_command_bar;
        let show_preview = self.show_preview;
        let search_card = self.search_card_rect_dip();
        let tab_w = self.tab_width();

        unsafe {
            self.gdi.ensure_fonts(self.dpi);
            self.gdi.ensure_backbuffer(screen_dc, px_w, px_h);
            let dc = self.gdi.mem_dc;
            let gdi = &self.gdi;
            let tab = if self.right_active {
                self.right_tab.as_ref().unwrap_or(&self.tabs[self.active_tab])
            } else {
                &self.tabs[self.active_tab]
            };
            let icons = &mut self.icons;
            let crumb_hits = &mut self.crumb_hits;
        let crumb_chev_hits = &mut self.crumb_chev_hits;
            let orig_font = SelectObject(dc, gdi.font_ui);
            let r_pill = s_px(6.0, scale).max(4);
            let r_sm = s_px(4.0, scale).max(3);

            fill_rect(dc, 0, 0, px_w, px_h, gdi.br_main);

            // --- 1. Native Integrated Titlebar + Seated Tabs + Caption Controls ---
            let tab_bar_px = s_px(TAB_BAR_H, scale);
            fill_rect(dc, 0, 0, px_w, tab_bar_px, gdi.br_tabbar);
            let mut active_tab_span: Option<(i32, i32)> = None;
            for (i, t) in self.tabs.iter().enumerate() {
                let tx1 = s_px(6.0 + i as f32 * (tab_w + 4.0), scale);
                let tx2 = s_px(6.0 + i as f32 * (tab_w + 4.0) + tab_w, scale);
                let ty1 = s_px(5.0, scale);
                let ty2 = tab_bar_px;
                let is_active = i == self.active_tab;
                let is_drop_tab = self
                    .drop_state
                    .as_ref()
                    .map(|d| d.highlight == DropHighlight::Tab(i))
                    .unwrap_or(false);
                let is_drag_tab = self
                    .dragging_tab
                    .map(|(di, _, moved)| moved && di == i)
                    .unwrap_or(false);
                if is_drop_tab || is_drag_tab {
                    draw_round_box(dc, tx1, ty1, tx2, ty2 - s_px(2.0, scale), r_pill, gdi.br_select, gdi.pen_accent);
                } else if is_active {
                    active_tab_span = Some((tx1, tx2));
                    fill_round_rect(dc, tx1, ty1, tx2, ty2, r_pill, gdi.br_surface);
                    fill_rect(dc, tx1, ty1 + r_pill, tx2, ty2, gdi.br_surface);
                    let inset = (r_pill / 2).max(s_px(2.0, scale));
                    fill_rect(dc, tx1 + inset, ty1, tx2 - inset, ty1 + s_px(2.0, scale).max(2), gdi.br_accent);
                } else if self.hovered_tab == Some(i) {
                    fill_round_rect(dc, tx1, ty1 + s_px(1.0, scale), tx2, ty2 - s_px(4.0, scale), r_pill, gdi.br_hover);
                } else if i + 1 < self.tabs.len()
                    && i + 1 != self.active_tab
                    && self.hovered_tab != Some(i + 1)
                {
                    let sep_x = tx2 + s_px(2.0, scale);
                    fill_rect(dc, sep_x, ty1 + s_px(7.0, scale), sep_x + 1, ty2 - s_px(9.0, scale), gdi.br_border);
                }
                let ico_ch = [tab_icon_glyph(t.is_recycle, t.is_zip, &t.dir)];
                SelectObject(dc, gdi.font_icon_sm);
                SetTextColor(dc, if is_active { gdi.colors.accent } else { gdi.colors.muted });
                draw_text(
                    dc,
                    &ico_ch,
                    tx1 + s_px(9.0, scale),
                    ty1 + 1,
                    tx1 + s_px(24.0, scale),
                    ty2,
                    DT_BASE | DT_CENTER,
                );
                SelectObject(dc, if is_active { gdi.font_header } else { gdi.font_status });
                SetTextColor(dc, if is_active { gdi.colors.text } else { gdi.colors.muted });
                let close_pad = if self.tabs.len() > 1 { 26.0 } else { 10.0 };
                draw_text(
                    dc,
                    &t.title_utf16,
                    tx1 + s_px(27.0, scale),
                    ty1,
                    tx2 - s_px(close_pad, scale),
                    ty2,
                    DT_BASE | DT_LEFT,
                );
                if self.tabs.len() > 1 && (is_active || self.hovered_tab == Some(i) || self.hovered_toolbar == ToolbarHover::TabClose(i)) {
                    let cx1 = tx2 - s_px(22.0, scale);
                    let cx2 = tx2 - s_px(4.0, scale);
                    let cy1 = ty1 + s_px(5.0, scale);
                    let cy2 = ty2 - s_px(5.0, scale);
                    let close_hov = self.hovered_toolbar == ToolbarHover::TabClose(i);
                    if close_hov {
                        fill_round_rect(dc, cx1, cy1, cx2, cy2, r_sm, gdi.br_hover);
                    }
                    SelectObject(dc, gdi.font_icon_sm);
                    SetTextColor(dc, if close_hov { gdi.colors.text } else { gdi.colors.muted });
                    let x_ch = [0xE711u16];
                    draw_text(dc, &x_ch, cx1, cy1, cx2, cy2, DT_BASE | DT_CENTER);
                }
            }
            // Subtle bottom hairline everywhere except under the seated active tab
            if let Some((ax1, ax2)) = active_tab_span {
                if ax1 > 0 {
                    fill_rect(dc, 0, tab_bar_px - 1, ax1, tab_bar_px, gdi.br_border);
                }
                if ax2 < px_w {
                    fill_rect(dc, ax2, tab_bar_px - 1, px_w, tab_bar_px, gdi.br_border);
                }
            } else {
                fill_rect(dc, 0, tab_bar_px - 1, px_w, tab_bar_px, gdi.br_border);
            }
            // Borderless '+' New Tab button (hover pill only)
            let plus_x1 = s_px(8.0 + self.tabs.len() as f32 * (tab_w + 4.0), scale);
            let plus_x2 = plus_x1 + s_px(26.0, scale);
            let plus_y1 = s_px(7.0, scale);
            let plus_y2 = tab_bar_px - s_px(5.0, scale);
            let plus_hov = self.hovered_toolbar == ToolbarHover::NewTab;
            let plus_prs = self.pressed_toolbar == ToolbarHover::NewTab;
            if plus_prs {
                fill_round_rect(dc, plus_x1, plus_y1, plus_x2, plus_y2, r_pill, gdi.br_select);
            } else if plus_hov {
                fill_round_rect(dc, plus_x1, plus_y1, plus_x2, plus_y2, r_pill, gdi.br_hover);
            }
            SelectObject(dc, gdi.font_icon_sm);
            SetTextColor(dc, if plus_hov || plus_prs { gdi.colors.text } else { gdi.colors.muted });
            let plus_ch = [0xE710u16];
            let plus_dy = if plus_prs { 1 } else { 0 };
            draw_text(dc, &plus_ch, plus_x1, plus_y1 + plus_dy, plus_x2, plus_y2 + plus_dy, DT_BASE | DT_CENTER);

            // Native-style GDI Window Caption Controls (Min / Max-Restore / Close)
            let cap_w_px = s_px(CAPTION_BTN_W, scale);
            let is_zoomed = IsZoomed(self.hwnd.0) != 0;
            let cap_items: [(ToolbarHover, u16, bool); 3] = [
                (ToolbarHover::WinMin, 0xE921, false),
                (ToolbarHover::WinMax, if is_zoomed { 0xE923 } else { 0xE922 }, false),
                (ToolbarHover::WinClose, 0xE8BB, true),
            ];
            SelectObject(dc, gdi.font_icon_sm);
            for (ci, (cid, glyph, is_close)) in cap_items.iter().enumerate() {
                let cx1 = px_w - cap_w_px * (3 - ci as i32);
                let cx2 = if ci == 2 { px_w } else { cx1 + cap_w_px };
                let c_hov = self.hovered_toolbar == *cid;
                if c_hov {
                    fill_rect(dc, cx1, 0, cx2, tab_bar_px - 1, if *is_close { gdi.br_danger } else { gdi.br_hover });
                }
                SetTextColor(
                    dc,
                    if c_hov && *is_close {
                        0x00FF_FFFF
                    } else if c_hov {
                        gdi.colors.text
                    } else {
                        gdi.colors.muted
                    },
                );
                draw_text(dc, &[*glyph], cx1, 0, cx2, tab_bar_px - 1, DT_BASE | DT_CENTER);
            }

            // --- 2. Recessed Instrument Bar (Borderless Nav + Tonal Breadcrumb Well + Filter + Ghost Actions) ---
            let cmd_top_px = s_px(cmd_bar_top, scale);
            let body_top_px = s_px(body_top, scale);
            fill_rect(dc, 0, tab_bar_px, px_w, cmd_top_px, gdi.br_surface);

            let nav_y1 = s_px(toolbar_top + 6.0, scale);
            let nav_y2 = s_px(toolbar_top + TOP_BAR_H - 6.0, scale);
            let can_back = tab.history_pos > 0;
            let can_fwd = tab.history_pos + 1 < tab.history.len();
            let can_up = tab.dir.parent().map(|p| !p.as_os_str().is_empty()).unwrap_or(false);
            let nav_items: [(u16, bool, ToolbarHover); 4] = [
                (0xE72B, can_back, ToolbarHover::NavBack),
                (0xE72A, can_fwd, ToolbarHover::NavFwd),
                (0xE74A, can_up, ToolbarHover::NavUp),
                (0xE72C, true, ToolbarHover::NavRefresh),
            ];
            SelectObject(dc, gdi.font_icon);
            for (bi, (glyph, enabled, hov_id)) in nav_items.iter().enumerate() {
                let bx1 = s_px(8.0 + bi as f32 * (NAV_BTN_W + 2.0), scale);
                let bx2 = bx1 + s_px(NAV_BTN_W, scale);
                let is_prs = *enabled && self.pressed_toolbar == *hov_id;
                if is_prs {
                    fill_round_rect(dc, bx1, nav_y1, bx2, nav_y2, r_pill, gdi.br_select);
                } else if *enabled && self.hovered_toolbar == *hov_id {
                    fill_round_rect(dc, bx1, nav_y1, bx2, nav_y2, r_pill, gdi.br_hover);
                }
                SetTextColor(
                    dc,
                    if *enabled {
                        gdi.colors.text
                    } else {
                        gdi.colors.text_cut
                    },
                );
                let nav_dy = if is_prs { 1 } else { 0 };
                draw_text(dc, &[*glyph], bx1, nav_y1 + nav_dy, bx2, nav_y2 + nav_dy, DT_BASE | DT_CENTER);
            }

            // Address / Breadcrumb Recessed Well (borderless at rest, accent ring when focused)
            SelectObject(dc, gdi.font_ui);
            let editing_addr = self.focus == FocusMode::AddressBar;
            let creating_folder = matches!(self.focus, FocusMode::NewFolder | FocusMode::BatchRename { .. });
            let entering_pwd = matches!(self.focus, FocusMode::ArchivePassword { .. });
            let naming_zip = matches!(self.focus, FocusMode::CompressZip { .. });
            let zip_is_store = matches!(
                self.focus,
                FocusMode::CompressZip { store_only: true, .. }
            );
            let (ax1, ay1, ax2, ay2) = (
                s_px(al, scale),
                s_px(at, scale),
                s_px(ar, scale),
                s_px(ab, scale),
            );
            let addr_focused = editing_addr || creating_folder || entering_pwd || naming_zip;
            let addr_fill = if (editing_addr && self.addr_select_all)
                || creating_folder
                || entering_pwd
                || naming_zip
            {
                gdi.br_select
            } else {
                gdi.br_input
            };
            if addr_focused {
                draw_round_box(dc, ax1, ay1, ax2, ay2, r_pill, addr_fill, gdi.pen_accent);
            } else {
                fill_round_rect(dc, ax1, ay1, ax2, ay2, r_pill, addr_fill);
            }
            SetTextColor(dc, gdi.colors.text);
            if creating_folder || entering_pwd || naming_zip {
                crumb_hits.clear();
                crumb_chev_hits.clear();
                let mut label_buf = [0u16; 16];
                let lbl: &[u8] = if entering_pwd {
                    b"Password: "
                } else if naming_zip {
                    if zip_is_store {
                        b"ZIP (Store): "
                    } else {
                        b"ZIP (Fast): "
                    }
                } else {
                    b"New folder: "
                };
                let llen = write_ascii_u16(&mut label_buf, lbl);
                let mut combined = Vec::with_capacity(llen + self.inline_utf16.len());
                combined.extend_from_slice(&label_buf[..llen]);
                combined.extend_from_slice(&self.inline_utf16);
                draw_text(
                    dc,
                    &combined,
                    ax1 + s_px(11.0, scale),
                    ay1,
                    ax2 - s_px(10.0, scale),
                    ay2,
                    DT_BASE | DT_LEFT,
                );
            } else if editing_addr {
                crumb_hits.clear();
                crumb_chev_hits.clear();
                draw_text(
                    dc,
                    &self.addr_edit_utf16,
                    ax1 + s_px(11.0, scale),
                    ay1,
                    ax2 - s_px(10.0, scale),
                    ay2,
                    DT_BASE | DT_LEFT,
                );
            } else {
                // Clickable Breadcrumbs
                crumb_hits.clear();
                crumb_chev_hits.clear();
                let crumbs = parse_breadcrumbs(&tab.dir);
                if crumbs.is_empty() {
                    draw_text(
                        dc,
                        &tab.dir_utf16,
                        ax1 + s_px(11.0, scale),
                        ay1,
                        ax2 - s_px(10.0, scale),
                        ay2,
                        DT_BASE | DT_LEFT,
                    );
                } else {
                    SelectObject(dc, gdi.font_icon_sm);
                    SetTextColor(dc, gdi.colors.muted);
                    let pc_ico = [0xE7F4u16];
                    draw_text(
                        dc,
                        &pc_ico,
                        ax1 + s_px(8.0, scale),
                        ay1 + 1,
                        ax1 + s_px(24.0, scale),
                        ay2,
                        DT_BASE | DT_CENTER,
                    );
                    SelectObject(dc, gdi.font_ui);
                    let pad_h = s_px(7.0, scale);
                    let chev_w = s_px(14.0, scale);
                    let max_w = (ax2 - ax1 - s_px(36.0, scale)).max(40);
                    let mut widths: Vec<i32> = Vec::with_capacity(crumbs.len());
                    for (lbl, _) in &crumbs {
                        let mut sz = GdiSize::default();
                        GetTextExtentPoint32W(dc, lbl.as_ptr(), lbl.len() as i32, &mut sz);
                        widths.push(sz.cx + pad_h * 2);
                    }
                    let mut start_idx = 0usize;
                    let mut total_w: i32 = widths.iter().sum::<i32>()
                        + (crumbs.len().saturating_sub(1) as i32) * chev_w;
                    while total_w > max_w && start_idx + 1 < crumbs.len() {
                        total_w -= widths[start_idx] + chev_w;
                        start_idx += 1;
                    }
                    let mut cx = ax1 + s_px(26.0, scale);
                    if start_idx > 0 {
                        let ell = [0x2026u16];
                        SetTextColor(dc, gdi.colors.muted);
                        draw_text(
                            dc,
                            &ell,
                            cx,
                            ay1,
                            cx + s_px(14.0, scale),
                            ay2,
                            DT_BASE | DT_CENTER,
                        );
                        cx += s_px(14.0, scale);
                    }
                    let last_idx = crumbs.len() - 1;
                    for i in start_idx..crumbs.len() {
                        let (lbl, path) = &crumbs[i];
                        let sw = widths[i].min((ax2 - s_px(6.0, scale) - cx).max(20));
                        let sx1 = cx;
                        let sx2 = cx + sw;
                        let is_hov = self.hovered_toolbar == ToolbarHover::Breadcrumb(i);
                        if is_hov {
                            fill_round_rect(
                                dc,
                                sx1,
                                ay1 + s_px(3.0, scale),
                                sx2,
                                ay2 - s_px(3.0, scale),
                                r_sm,
                                gdi.br_hover,
                            );
                        }
                        SelectObject(dc, gdi.font_ui);
                        SetTextColor(
                            dc,
                            if i == last_idx || is_hov {
                                gdi.colors.text
                            } else {
                                gdi.colors.muted
                            },
                        );
                        draw_text(dc, lbl, sx1 + pad_h, ay1, sx2 - pad_h, ay2, DT_BASE | DT_LEFT);
                        crumb_hits.push((sx1 as f32 / scale, sx2 as f32 / scale, path.clone(), i));
                        cx = sx2;
                        if cx + chev_w < ax2 - s_px(6.0, scale) {
                            let chev_hov =
                                self.hovered_toolbar == ToolbarHover::BreadcrumbChevron(i);
                            if chev_hov {
                                fill_round_rect(
                                    dc,
                                    cx,
                                    ay1 + s_px(3.0, scale),
                                    cx + chev_w,
                                    ay2 - s_px(3.0, scale),
                                    r_sm,
                                    gdi.br_hover,
                                );
                            }
                            SelectObject(dc, gdi.font_icon_sm);
                            SetTextColor(
                                dc,
                                if chev_hov {
                                    gdi.colors.text
                                } else {
                                    gdi.colors.muted
                                },
                            );
                            let chev = [0xE76Cu16];
                            draw_text(dc, &chev, cx, ay1 + 1, cx + chev_w, ay2, DT_BASE | DT_CENTER);
                            let active_child = if i < last_idx {
                                crumbs[i + 1]
                                    .1
                                    .file_name()
                                    .map(|n| n.to_string_lossy().into_owned())
                            } else {
                                None
                            };
                            crumb_chev_hits.push((
                                cx as f32 / scale,
                                (cx + chev_w) as f32 / scale,
                                cx,
                                ay2,
                                path.clone(),
                                i,
                                active_child,
                            ));
                            cx += chev_w;
                        }
                    }
                }
            }

            // Recessed Filter well (borderless at rest, accent outline when active)
            let (fx1, fy1, fx2, fy2) = (
                s_px(fl, scale),
                s_px(ft, scale),
                s_px(fr, scale),
                s_px(fb, scale),
            );
            let filt_active = !tab.filter_utf16.is_empty() || self.focus == FocusMode::FilterBox;
            let filt_fill = if !tab.filter_utf16.is_empty() {
                gdi.br_select
            } else {
                gdi.br_input
            };
            if filt_active {
                draw_round_box(dc, fx1, fy1, fx2, fy2, r_pill, filt_fill, gdi.pen_accent);
            } else {
                fill_round_rect(dc, fx1, fy1, fx2, fy2, r_pill, filt_fill);
            }
            SelectObject(dc, gdi.font_icon_sm);
            SetTextColor(dc, if filt_active { gdi.colors.accent } else { gdi.colors.muted });
            let funnel_ico = [0xE71Cu16];
            draw_text(dc, &funnel_ico, fx1 + s_px(7.0, scale), fy1 + 1, fx1 + s_px(23.0, scale), fy2, DT_BASE | DT_CENTER);
            SelectObject(dc, gdi.font_status);
            if !tab.filter_utf16.is_empty() {
                SetTextColor(dc, gdi.colors.text);
                draw_text(
                    dc,
                    &tab.filter_utf16,
                    fx1 + s_px(25.0, scale),
                    fy1,
                    fx2 - s_px(24.0, scale),
                    fy2,
                    DT_BASE | DT_LEFT,
                );
                SelectObject(dc, gdi.font_icon_sm);
                SetTextColor(dc, gdi.colors.muted);
                let x_ch = [0xE711u16];
                draw_text(dc, &x_ch, fx2 - s_px(22.0, scale), fy1, fx2 - s_px(6.0, scale), fy2, DT_BASE | DT_CENTER);
            } else {
                SetTextColor(dc, gdi.colors.muted);
                let mut hint = [0u16; 32];
                let hlen = write_ascii_u16(&mut hint, b"Filter...");
                draw_text(
                    dc,
                    &hint[..hlen],
                    fx1 + s_px(25.0, scale),
                    fy1,
                    fx2 - s_px(8.0, scale),
                    fy2,
                    DT_BASE | DT_LEFT,
                );
            }

            // Borderless Ghost Search button (Ctrl+K)
            let (px1, py1, px2, py2) = (s_px(pl, scale), s_px(pt, scale), s_px(pr, scale), s_px(pb, scale));
            let search_open = self.focus == FocusMode::GlobalSearch;
            let search_hov = self.hovered_toolbar == ToolbarHover::PcSearch;
            let search_prs = self.pressed_toolbar == ToolbarHover::PcSearch;
            if search_open || search_prs {
                fill_round_rect(dc, px1, py1, px2, py2, r_pill, gdi.br_select);
            } else if search_hov {
                fill_round_rect(dc, px1, py1, px2, py2, r_pill, gdi.br_hover);
            }
            let s_dy = if search_prs { 1 } else { 0 };
            let s_col = if search_open { gdi.colors.accent } else if search_hov || search_prs { gdi.colors.text } else { gdi.colors.muted };
            SelectObject(dc, if show_cmd_bar { gdi.font_icon_sm } else { gdi.font_icon });
            SetTextColor(dc, s_col);
            let s_ico = [0xE721u16];
            if show_cmd_bar {
                draw_text(dc, &s_ico, px1 + s_px(7.0, scale), py1 + 1 + s_dy, px1 + s_px(21.0, scale), py2 + s_dy, DT_BASE | DT_CENTER);
                SelectObject(dc, gdi.font_status);
                SetTextColor(dc, if search_open || search_hov || search_prs { gdi.colors.text } else { gdi.colors.muted });
                let mut pc_lbl = [0u16; 8];
                let pc_len = write_ascii_u16(&mut pc_lbl, b"Search");
                draw_text(dc, &pc_lbl[..pc_len], px1 + s_px(21.0, scale), py1 + s_dy, px2 - s_px(6.0, scale), py2 + s_dy, DT_BASE | DT_LEFT);
            } else {
                draw_text(dc, &s_ico, px1, py1 + 1 + s_dy, px2, py2 + s_dy, DT_BASE | DT_CENTER);
            }

            // Borderless Ghost Command-Bar Expand Chevron (only shown in 2-row mode)
            if !show_cmd_bar {
                let (tx1, ty1, tx2, ty2) = (s_px(ctl, scale), s_px(ctt, scale), s_px(ctr, scale), s_px(ctb, scale));
                let ct_hov = self.hovered_toolbar == ToolbarHover::CmdBarToggle;
                let ct_prs = self.pressed_toolbar == ToolbarHover::CmdBarToggle;
                if ct_prs {
                    fill_round_rect(dc, tx1, ty1, tx2, ty2, r_pill, gdi.br_select);
                } else if ct_hov {
                    fill_round_rect(dc, tx1, ty1, tx2, ty2, r_pill, gdi.br_hover);
                }
                SelectObject(dc, gdi.font_icon_sm);
                SetTextColor(dc, if ct_hov || ct_prs { gdi.colors.text } else { gdi.colors.muted });
                let ct_ico = [0xE70Du16];
                let ct_dy = if ct_prs { 1 } else { 0 };
                draw_text(dc, &ct_ico, tx1, ty1 + 1 + ct_dy, tx2, ty2 + ct_dy, DT_BASE | DT_CENTER);
            }

            // --- 2b. Optional Slim 32px Command Strip (3-Row Mode) ---
            if show_cmd_bar {
                fill_rect(dc, 0, cmd_top_px, px_w, body_top_px, gdi.br_sidebar);
                fill_rect(dc, 0, cmd_top_px, px_w, cmd_top_px + 1, gdi.br_border);

                let can_edit_dir = !tab.is_zip && !tab.is_recycle;
                let has_sel = !tab.listing.view.is_empty() && (tab.sel.count > 0 || tab.sel.cursor.is_some());
                let can_item_op = can_edit_dir && has_sel;

                let div_y1 = cmd_top_px + s_px(7.0, scale);
                let div_y2 = body_top_px - s_px(7.0, scale);
                fill_rect(dc, s_px(82.0, scale), div_y1, s_px(82.0, scale) + 1, div_y2, gdi.br_border);
                fill_rect(dc, s_px(252.0, scale), div_y1, s_px(252.0, scale) + 1, div_y2, gdi.br_border);

                for (id, (cl, ct, cr, cb)) in cmd_left_rects {
                    let (x1, y1, x2, y2) = (s_px(cl, scale), s_px(ct, scale), s_px(cr, scale), s_px(cb, scale));
                    let enabled = match id {
                        ToolbarHover::CmdNew | ToolbarHover::CmdPaste => can_edit_dir,
                        ToolbarHover::CmdDelete => !tab.is_zip && has_sel,
                        ToolbarHover::CmdCut | ToolbarHover::CmdCopy | ToolbarHover::CmdRename => can_item_op,
                        ToolbarHover::CmdSort => true,
                        _ => true,
                    };
                    let hov = enabled && self.hovered_toolbar == id;
                    let prs = enabled && self.pressed_toolbar == id;
                    if prs {
                        fill_round_rect(dc, x1, y1, x2, y2, r_sm, gdi.br_select);
                    } else if hov {
                        fill_round_rect(dc, x1, y1, x2, y2, r_sm, gdi.br_hover);
                    }
                    let dy = if prs { 1 } else { 0 };
                    let fg = if !enabled {
                        gdi.colors.text_cut
                    } else if hov || prs || id == ToolbarHover::CmdNew {
                        gdi.colors.text
                    } else {
                        gdi.colors.muted
                    };
                    match id {
                        ToolbarHover::CmdNew => {
                            SelectObject(dc, gdi.font_icon_sm);
                            SetTextColor(dc, if enabled { gdi.colors.accent } else { gdi.colors.text_cut });
                            draw_text(dc, &[0xE710u16], x1 + s_px(7.0, scale), y1 + 1 + dy, x1 + s_px(22.0, scale), y2 + dy, DT_BASE | DT_CENTER);
                            SelectObject(dc, gdi.font_status);
                            SetTextColor(dc, fg);
                            let mut lbl = [0u16; 8];
                            let n = write_ascii_u16(&mut lbl, b"New");
                            draw_text(dc, &lbl[..n], x1 + s_px(23.0, scale), y1 + dy, x2 - s_px(6.0, scale), y2 + dy, DT_BASE | DT_LEFT);
                        }
                        ToolbarHover::CmdSort => {
                            SelectObject(dc, gdi.font_icon_sm);
                            SetTextColor(dc, if hov || prs { gdi.colors.accent } else { gdi.colors.muted });
                            draw_text(dc, &[0xE8CBu16], x1 + s_px(6.0, scale), y1 + 1 + dy, x1 + s_px(22.0, scale), y2 + dy, DT_BASE | DT_CENTER);
                            SelectObject(dc, gdi.font_status);
                            SetTextColor(dc, if hov || prs { gdi.colors.text } else { gdi.colors.muted });
                            let s_name: &[u8] = match tab.sort_key {
                                SortKey::Name => b"Name ",
                                SortKey::Modified => b"Date ",
                                SortKey::Size => b"Size ",
                                SortKey::OriginalLocation => b"Orig ",
                            };
                            let mut lbl = [0u16; 12];
                            let mut n = write_ascii_u16(&mut lbl, s_name);
                            lbl[n] = if tab.sort_asc { 0x2191 } else { 0x2193 };
                            n += 1;
                            draw_text(dc, &lbl[..n], x1 + s_px(23.0, scale), y1 + dy, x2 - s_px(4.0, scale), y2 + dy, DT_BASE | DT_LEFT);
                        }
                        _ => {
                            let glyph = match id {
                                ToolbarHover::CmdCut => 0xE8C6u16,
                                ToolbarHover::CmdCopy => 0xE8C8u16,
                                ToolbarHover::CmdPaste => 0xE77Fu16,
                                ToolbarHover::CmdRename => 0xE8ACu16,
                                ToolbarHover::CmdDelete => 0xE74Du16,
                                _ => 0xE710u16,
                            };
                            SelectObject(dc, gdi.font_icon);
                            SetTextColor(dc, if hov && id == ToolbarHover::CmdDelete { gdi.colors.danger } else { fg });
                            draw_text(dc, &[glyph], x1, y1 + 1 + dy, x2, y2 + dy, DT_BASE | DT_CENTER);
                        }
                    }
                }

                // Terminal button on Row 3 right cluster
                let (tmx1, tmy1, tmx2, tmy2) = (s_px(tml, scale), s_px(tmt, scale), s_px(tmr, scale), s_px(tmb, scale));
                let tm_hov = can_edit_dir && self.hovered_toolbar == ToolbarHover::CmdTerminal;
                let tm_prs = can_edit_dir && self.pressed_toolbar == ToolbarHover::CmdTerminal;
                if tm_prs {
                    fill_round_rect(dc, tmx1, tmy1, tmx2, tmy2, r_sm, gdi.br_select);
                } else if tm_hov {
                    fill_round_rect(dc, tmx1, tmy1, tmx2, tmy2, r_sm, gdi.br_hover);
                }
                SelectObject(dc, gdi.font_icon);
                SetTextColor(dc, if !can_edit_dir { gdi.colors.text_cut } else if tm_hov || tm_prs { gdi.colors.text } else { gdi.colors.muted });
                let tm_dy = if tm_prs { 1 } else { 0 };
                draw_text(dc, &[0xE756u16], tmx1, tmy1 + 1 + tm_dy, tmx2, tmy2 + tm_dy, DT_BASE | DT_CENTER);
            }

            // Shared Borderless Ghost Split / Preview / Settings Buttons (Row 3 when 3-row ON, Row 2 icons when 2-row OFF)
            let btn_r = if show_cmd_bar { r_sm } else { r_pill };

            // Split button (F3)
            let (sx1, sy1, sx2, sy2) = (s_px(sl, scale), s_px(st, scale), s_px(sr, scale), s_px(sb, scale));
            let split_hov = self.hovered_toolbar == ToolbarHover::Split;
            let split_prs = self.pressed_toolbar == ToolbarHover::Split;
            if is_split || split_prs {
                fill_round_rect(dc, sx1, sy1, sx2, sy2, btn_r, gdi.br_select);
            } else if split_hov {
                fill_round_rect(dc, sx1, sy1, sx2, sy2, btn_r, gdi.br_hover);
            }
            let sp_dy = if split_prs { 1 } else { 0 };
            let sp_ic_br = if is_split { gdi.br_accent } else if split_hov || split_prs { gdi.br_thumb_active } else { gdi.br_thumb };
            let sp_iw = s_px(12.0, scale).max(10);
            let sp_ih = s_px(10.0, scale).max(8);
            let sp_ix = if show_cmd_bar { sx1 + s_px(8.0, scale) } else { (sx1 + sx2 - sp_iw) / 2 };
            let sp_iy = (sy1 + sy2 - sp_ih) / 2 + sp_dy;
            let sp_rc = GdiRect { left: sp_ix, top: sp_iy, right: sp_ix + sp_iw, bottom: sp_iy + sp_ih };
            FrameRect(dc, &sp_rc, sp_ic_br);
            fill_rect(dc, sp_ix + sp_iw / 2, sp_iy + 1, sp_ix + sp_iw / 2 + 1, sp_iy + sp_ih - 1, sp_ic_br);
            if show_cmd_bar {
                SelectObject(dc, gdi.font_status);
                SetTextColor(dc, if is_split || split_hov || split_prs { gdi.colors.text } else { gdi.colors.muted });
                let mut sp_lbl = [0u16; 8];
                let sp_len = write_ascii_u16(&mut sp_lbl, b"Split");
                draw_text(dc, &sp_lbl[..sp_len], sx1 + s_px(25.0, scale), sy1 + sp_dy, sx2 - s_px(4.0, scale), sy2 + sp_dy, DT_BASE | DT_LEFT);
            }

            // Preview button (Alt+P)
            let (pvx1, pvy1, pvx2, pvy2) = (s_px(pvl, scale), s_px(pvt, scale), s_px(pvr, scale), s_px(pvb, scale));
            let pv_hov = self.hovered_toolbar == ToolbarHover::Preview;
            let pv_prs = self.pressed_toolbar == ToolbarHover::Preview;
            if show_preview || pv_prs {
                fill_round_rect(dc, pvx1, pvy1, pvx2, pvy2, btn_r, gdi.br_select);
            } else if pv_hov {
                fill_round_rect(dc, pvx1, pvy1, pvx2, pvy2, btn_r, gdi.br_hover);
            }
            let pv_dy = if pv_prs { 1 } else { 0 };
            SelectObject(dc, if show_cmd_bar { gdi.font_icon_sm } else { gdi.font_icon });
            SetTextColor(dc, if show_preview { gdi.colors.accent } else if pv_hov || pv_prs { gdi.colors.text } else { gdi.colors.muted });
            if show_cmd_bar {
                draw_text(dc, &[0xE89Fu16], pvx1 + s_px(7.0, scale), pvy1 + 1 + pv_dy, pvx1 + s_px(21.0, scale), pvy2 + pv_dy, DT_BASE | DT_CENTER);
                SelectObject(dc, gdi.font_status);
                SetTextColor(dc, if show_preview || pv_hov || pv_prs { gdi.colors.text } else { gdi.colors.muted });
                let mut pv_lbl = [0u16; 10];
                let pv_len = write_ascii_u16(&mut pv_lbl, b"Preview");
                draw_text(dc, &pv_lbl[..pv_len], pvx1 + s_px(23.0, scale), pvy1 + pv_dy, pvx2 - s_px(4.0, scale), pvy2 + pv_dy, DT_BASE | DT_LEFT);
            } else {
                draw_text(dc, &[0xE89Fu16], pvx1, pvy1 + 1 + pv_dy, pvx2, pvy2 + pv_dy, DT_BASE | DT_CENTER);
            }

            // Settings gear button (Ctrl+,)
            let (gx1, gy1, gx2, gy2) = (s_px(gl, scale), s_px(gt, scale), s_px(gr, scale), s_px(gb, scale));
            let set_hov = self.hovered_toolbar == ToolbarHover::Settings;
            let set_prs = self.pressed_toolbar == ToolbarHover::Settings;
            if set_prs {
                fill_round_rect(dc, gx1, gy1, gx2, gy2, btn_r, gdi.br_select);
            } else if set_hov {
                fill_round_rect(dc, gx1, gy1, gx2, gy2, btn_r, gdi.br_hover);
            }
            SelectObject(dc, gdi.font_icon);
            SetTextColor(dc, if set_hov || set_prs { gdi.colors.text } else { gdi.colors.muted });
            let gear_glyph = [0xE713u16];
            let g_dy = if set_prs { 1 } else { 0 };
            draw_text(dc, &gear_glyph, gx1, gy1 + 1 + g_dy, gx2, gy2 + g_dy, DT_BASE | DT_CENTER);

            fill_rect(dc, 0, body_top_px - 1, px_w, body_top_px, gdi.br_border);

            // --- 3. Drives & Quick-Access Sidebar (Fluent Icons + Rounded Pills) ---
            let list_bot_px = s_px(list_bot, scale);
            let pane_l_px = s_px(pane_l, scale);
            if pane_l > 0.0 {
                fill_rect(dc, 0, body_top_px, pane_l_px, list_bot_px, gdi.br_sidebar);
                fill_rect(
                    dc,
                    pane_l_px - 1,
                    body_top_px,
                    pane_l_px,
                    list_bot_px,
                    gdi.br_border,
                );
                IntersectClipRect(dc, 0, body_top_px, pane_l_px - 1, list_bot_px);

                let sb_content_h = {
                    let mut h = 8.0f32;
                    if !self.sidebar.quick.is_empty() {
                        h += SIDEBAR_SEC_H
                            + (self.sidebar.quick.len() as f32 * SIDEBAR_QUICK_H)
                            + 10.0;
                    }
                    if !self.sidebar.drives.is_empty() {
                        h += SIDEBAR_SEC_H + (self.sidebar.drives.len() as f32 * SIDEBAR_DRIVE_H);
                    }
                    h + 8.0
                };
                let sb_vp_h = (list_bot - body_top).max(1.0);
                let sb_max_s = (sb_content_h - sb_vp_h).max(0.0);
                let sb_thumb = if sb_max_s > 0.0 {
                    let thumb_h = ((sb_vp_h / sb_content_h) * sb_vp_h).clamp(24.0f32.min(sb_vp_h.max(1.0)), sb_vp_h.max(1.0));
                    let thumb_y =
                        body_top + (self.sidebar_scroll_px / sb_max_s) * (sb_vp_h - thumb_h);
                    Some((thumb_y, thumb_h))
                } else {
                    None
                };
                let sb_x1 = s_px(8.0, scale);
                let sb_x2 = pane_l_px - s_px(if sb_thumb.is_some() { 13.0 } else { 8.0 }, scale);
                let mut cy = body_top + 8.0 - self.sidebar_scroll_px;
                if !self.sidebar.quick.is_empty() {
                    SelectObject(dc, gdi.font_small);
                    SetTextColor(dc, gdi.colors.muted);
                    let mut hdr = [0u16; 16];
                    let hlen = write_ascii_u16(&mut hdr, b"QUICK ACCESS");
                    draw_text(
                        dc,
                        &hdr[..hlen],
                        s_px(14.0, scale),
                        s_px(cy, scale),
                        sb_x2,
                        s_px(cy + SIDEBAR_SEC_H, scale),
                        DT_BASE | DT_LEFT,
                    );
                    cy += SIDEBAR_SEC_H;

                    for (i, item) in self.sidebar.quick.iter().enumerate() {
                        let y1 = s_px(cy, scale);
                        let y2 = s_px(cy + SIDEBAR_QUICK_H, scale);
                        let active = tab.dir_norm == item.path_norm;
                        let is_drop = self
                            .drop_state
                            .as_ref()
                            .map(|d| d.highlight == DropHighlight::Sidebar(SidebarTarget::Quick(i)))
                            .unwrap_or(false);
                        let hovered = is_drop
                            || self.hovered_sidebar == Some(SidebarTarget::Quick(i));
                        if is_drop {
                            draw_round_box(dc, sb_x1, y1 + 1, sb_x2, y2 - 1, r_pill, gdi.br_select, gdi.pen_accent);
                        } else if active {
                            fill_round_rect(dc, sb_x1, y1 + 1, sb_x2, y2 - 1, r_pill, gdi.br_select);
                            let rail_pad = s_px(3.0, scale).max(2);
                            fill_rect(dc, sb_x1, y1 + rail_pad, sb_x1 + s_px(2.0, scale).max(2), y2 - rail_pad, gdi.br_accent);
                        } else if hovered {
                            fill_round_rect(dc, sb_x1, y1 + 1, sb_x2, y2 - 1, r_pill, gdi.br_hover);
                        }
                        SelectObject(dc, gdi.font_icon);
                        SetTextColor(
                            dc,
                            if active {
                                gdi.colors.accent
                            } else {
                                gdi.colors.muted
                            },
                        );
                        let glyph = [quick_access_glyph(&item.label_utf16)];
                        draw_text(
                            dc,
                            &glyph,
                            s_px(15.0, scale),
                            y1,
                            s_px(33.0, scale),
                            y2,
                            DT_BASE | DT_CENTER,
                        );
                        let label_right = if item.is_pinned {
                            sb_x2 - s_px(24.0, scale)
                        } else {
                            sb_x2 - s_px(6.0, scale)
                        };
                        SelectObject(dc, gdi.font_status);
                        SetTextColor(
                            dc,
                            if active || hovered {
                                gdi.colors.text
                            } else {
                                gdi.colors.muted
                            },
                        );
                        draw_text(
                            dc,
                            &item.label_utf16,
                            s_px(36.0, scale),
                            y1,
                            label_right,
                            y2,
                            DT_BASE | DT_LEFT,
                        );
                        if item.is_pinned {
                            SelectObject(dc, gdi.font_icon);
                            SetTextColor(
                                dc,
                                if active || hovered {
                                    gdi.colors.accent
                                } else {
                                    gdi.colors.muted
                                },
                            );
                            let pin_glyph = [0xE718u16];
                            draw_text(
                                dc,
                                &pin_glyph,
                                sb_x2 - s_px(22.0, scale),
                                y1,
                                sb_x2 - s_px(6.0, scale),
                                y2,
                                DT_BASE | DT_CENTER,
                            );
                        }
                        cy += SIDEBAR_QUICK_H;
                    }
                    cy += 10.0;
                }

                if !self.sidebar.drives.is_empty() {
                    SelectObject(dc, gdi.font_small);
                    SetTextColor(dc, gdi.colors.muted);
                    let mut hdr = [0u16; 16];
                    let hlen = write_ascii_u16(&mut hdr, b"DRIVES");
                    draw_text(
                        dc,
                        &hdr[..hlen],
                        s_px(14.0, scale),
                        s_px(cy, scale),
                        sb_x2,
                        s_px(cy + SIDEBAR_SEC_H, scale),
                        DT_BASE | DT_LEFT,
                    );
                    cy += SIDEBAR_SEC_H;

                    for (i, d) in self.sidebar.drives.iter().enumerate() {
                        let y1 = s_px(cy, scale);
                        let y2 = s_px(cy + SIDEBAR_DRIVE_H, scale);
                        let active = tab.dir_norm == d.path_norm;
                        let is_drop = self
                            .drop_state
                            .as_ref()
                            .map(|ds| ds.highlight == DropHighlight::Sidebar(SidebarTarget::Drive(i)))
                            .unwrap_or(false);
                        let hovered = is_drop
                            || self.hovered_sidebar == Some(SidebarTarget::Drive(i));
                        if is_drop {
                            draw_round_box(dc, sb_x1, y1 + 1, sb_x2, y2 - 2, r_pill, gdi.br_select, gdi.pen_accent);
                        } else if active {
                            fill_round_rect(dc, sb_x1, y1 + 1, sb_x2, y2 - 2, r_pill, gdi.br_select);
                            let rail_pad = s_px(4.0, scale).max(3);
                            fill_rect(dc, sb_x1, y1 + rail_pad, sb_x1 + s_px(2.0, scale).max(2), y2 - rail_pad - 1, gdi.br_accent);
                        } else if hovered {
                            fill_round_rect(dc, sb_x1, y1 + 1, sb_x2, y2 - 2, r_pill, gdi.br_hover);
                        }
                        SelectObject(dc, gdi.font_icon);
                        SetTextColor(dc, if active { gdi.colors.accent } else { gdi.colors.muted });
                        let drv_ico = [0xEDA2u16];
                        draw_text(
                            dc,
                            &drv_ico,
                            s_px(15.0, scale),
                            s_px(cy + 3.0, scale),
                            s_px(33.0, scale),
                            s_px(cy + 21.0, scale),
                            DT_BASE | DT_CENTER,
                        );
                        SelectObject(dc, gdi.font_status);
                        SetTextColor(dc, gdi.colors.text);
                        draw_text(
                            dc,
                            &d.label_utf16,
                            s_px(35.0, scale),
                            s_px(cy + 3.0, scale),
                            sb_x2 - s_px(6.0, scale),
                            s_px(cy + 20.0, scale),
                            DT_BASE | DT_LEFT,
                        );
                        SelectObject(dc, gdi.font_small);
                        SetTextColor(dc, gdi.colors.muted);
                        draw_text(
                            dc,
                            &d.free_utf16,
                            s_px(16.0, scale),
                            s_px(cy + 20.0, scale),
                            sb_x2 - s_px(6.0, scale),
                            s_px(cy + 34.0, scale),
                            DT_BASE | DT_LEFT,
                        );
                        // Rounded 3.5px capacity bar
                        let bx1 = s_px(16.0, scale);
                        let bx2 = sb_x2 - s_px(8.0, scale);
                        let by1 = s_px(cy + 35.0, scale);
                        let by2 = by1 + s_px(3.5, scale).max(3);
                        fill_round_rect(dc, bx1, by1, bx2, by2, 2, gdi.br_bar_track);
                        let fill_w = ((bx2 - bx1) as f32 * d.used_ratio.clamp(0.0, 1.0)).round() as i32;
                        let bar_br = if d.used_ratio >= 0.90 {
                            gdi.br_danger
                        } else if d.used_ratio >= 0.80 {
                            gdi.br_warn
                        } else {
                            gdi.br_accent
                        };
                        if fill_w > 0 {
                            fill_round_rect(dc, bx1, by1, (bx1 + fill_w).min(bx2), by2, 2, bar_br);
                        }
                        cy += SIDEBAR_DRIVE_H;
                    }
                }
                if let Some((thumb_y, thumb_h)) = sb_thumb {
                    fill_round_rect(
                        dc,
                        s_px(pane_l - 8.5, scale),
                        s_px(thumb_y + 2.0, scale),
                        s_px(pane_l - 3.0, scale),
                        s_px(thumb_y + thumb_h - 2.0, scale),
                        s_px(2.5, scale).max(2),
                        if self.dragging_sidebar_thumb {
                            gdi.br_thumb_active
                        } else {
                            gdi.br_thumb
                        },
                    );
                }
                SelectClipRgn(dc, std::ptr::null_mut());
            }

            // --- 3.5 Recycle Bin Top Action Bar ---
            if let Some((bar_r, b_rsel, b_rall, b_empty)) = recycle_bar_layout {
                let bx1 = s_px(bar_r.0, scale);
                let by1 = s_px(bar_r.1, scale);
                let bx2 = s_px(bar_r.2, scale);
                let by2 = s_px(bar_r.3, scale);
                let r_btn = s_px(5.0, scale);
                fill_rect(dc, bx1, by1, bx2, by2, gdi.br_surface);
                fill_rect(dc, bx1, by2 - 1, bx2, by2, gdi.br_border);

                let item_count = recycle_item_count;
                let total_bytes = recycle_total_bytes;
                let mut sb_buf = [0u16; 24];
                let sb_len = format_size_u16(total_bytes, &mut sb_buf);
                let total_str = String::from_utf16_lossy(&sb_buf[..sb_len]);
                let info_str = if item_count == 0 {
                    "Recycle Bin is empty".to_string()
                } else {
                    format!("Recycle Bin  \u{00B7}  {item_count} item(s)  ({total_str})")
                };
                let info_u16: Vec<u16> = info_str.encode_utf16().collect();
                SelectObject(dc, gdi.font_status);
                SetTextColor(dc, gdi.colors.muted);
                draw_text(
                    dc,
                    &info_u16,
                    bx1 + s_px(12.0, scale),
                    by1,
                    s_px(b_rsel.0 - 8.0, scale),
                    by2,
                    DT_BASE | DT_LEFT,
                );

                let has_items = item_count > 0;
                let has_sel = recycle_has_sel;
                let btns = [
                    (b_rsel, "Restore Selected", ToolbarHover::RecycleRestoreSel, has_sel, false),
                    (b_rall, "Restore All", ToolbarHover::RecycleRestoreAll, has_items, false),
                    (b_empty, "Empty Recycle Bin", ToolbarHover::RecycleEmpty, has_items, true),
                ];
                for (rect, lbl, kind, enabled, is_danger) in btns {
                    let rx1 = s_px(rect.0, scale);
                    let ry1 = s_px(rect.1, scale);
                    let rx2 = s_px(rect.2, scale);
                    let ry2 = s_px(rect.3, scale);
                    let hov = enabled && self.hovered_toolbar == kind;
                    let prs = enabled && self.pressed_toolbar == kind;
                    if prs {
                        draw_round_box(
                            dc,
                            rx1,
                            ry1,
                            rx2,
                            ry2,
                            r_btn,
                            if is_danger { gdi.br_danger_bg } else { gdi.br_select },
                            gdi.pen_accent,
                        );
                    } else if hov {
                        fill_round_rect(
                            dc,
                            rx1,
                            ry1,
                            rx2,
                            ry2,
                            r_btn,
                            if is_danger { gdi.br_danger_bg } else { gdi.br_hover },
                        );
                    } else {
                        draw_round_box(dc, rx1, ry1, rx2, ry2, r_btn, gdi.br_input, gdi.pen_border);
                    }
                    SelectObject(dc, gdi.font_status);
                    SetTextColor(
                        dc,
                        if !enabled {
                            gdi.colors.muted
                        } else if is_danger && (hov || prs) {
                            gdi.colors.danger
                        } else {
                            gdi.colors.text
                        },
                    );
                    let lbl_u16: Vec<u16> = lbl.encode_utf16().collect();
                    let dy = if prs { 1 } else { 0 };
                    draw_text(dc, &lbl_u16, rx1, ry1 + dy, rx2, ry2 + dy, DT_BASE | DT_CENTER);
                }
            }

            // --- 4-6. Single or Dual File Panes ---
            let rename_row = match self.focus {
                FocusMode::InlineRename { row, .. } => Some(row),
                _ => None,
            };

            let drop_hl = self.drop_state.as_ref().map(|d| d.highlight);
            let left_drop_pane = drop_hl == Some(DropHighlight::Pane { right: false });
            let left_drop_row = match drop_hl {
                Some(DropHighlight::Row { right: false, row }) => Some(row),
                _ => None,
            };
            let right_drop_pane = drop_hl == Some(DropHighlight::Pane { right: true });
            let right_drop_row = match drop_hl {
                Some(DropHighlight::Row { right: true, row }) => Some(row),
                _ => None,
            };

            let left_tab = &self.tabs[self.active_tab];
            let left_active = !self.right_active || !is_split;
            draw_file_pane(
                dc,
                gdi,
                icons,
                scale,
                left_tab,
                left_bounds.0,
                left_bounds.1,
                body_top,
                pane_hdr_top,
                list_top,
                list_bot,
                is_split,
                false,
                left_active,
                self.cut_dir.as_ref(),
                self.cut_all,
                &self.cut_names,
                if !self.hovered_pane_right {
                    self.hovered_row
                } else {
                    None
                },
                self.dragging_thumb && !self.dragging_pane_right,
                if left_active { rename_row } else { None },
                &self.inline_utf16,
                left_drop_pane,
                left_drop_row,
                self.hovered_header.and_then(|(r, k)| if !r { Some(k) } else { None }),
                self.pressed_header.and_then(|(r, k)| if !r { Some(k) } else { None }),
            );

            if let Some(rt) = &self.right_tab {
                let div_x = s_px(left_bounds.1, scale);
                fill_rect(dc, div_x, body_top_px, div_x + 1, list_bot_px, gdi.br_border);
                draw_file_pane(
                    dc,
                    gdi,
                    icons,
                    scale,
                    rt,
                    right_bounds.0,
                    right_bounds.1,
                    body_top,
                    pane_hdr_top,
                    list_top,
                    list_bot,
                    true,
                    true,
                    self.right_active,
                    self.cut_dir.as_ref(),
                    self.cut_all,
                    &self.cut_names,
                    if self.hovered_pane_right {
                        self.hovered_row
                    } else {
                        None
                    },
                    self.dragging_thumb && self.dragging_pane_right,
                    if self.right_active { rename_row } else { None },
                    &self.inline_utf16,
                    right_drop_pane,
                    right_drop_row,
                    self.hovered_header.and_then(|(r, k)| if r { Some(k) } else { None }),
                    self.pressed_header.and_then(|(r, k)| if r { Some(k) } else { None }),
                );
            }
            if let Some(mq) = &self.marquee {
                let moved = (mq.cur_x - mq.start_x).abs() >= 4.0 || (mq.cur_y - mq.start_y).abs() >= 4.0;
                if moved {
                    let (mp_left, mp_right, cur_scroll) = if mq.pane_right && is_split {
                        if let Some(rt) = &self.right_tab {
                            (right_bounds.0, right_bounds.1, rt.scroll_px)
                        } else {
                            (left_bounds.0, left_bounds.1, left_tab.scroll_px)
                        }
                    } else {
                        (left_bounds.0, left_bounds.1, left_tab.scroll_px)
                    };
                    let max_x_dip = (mp_right - SCROLLBAR_W - 6.0).max(mp_left);
                    let x0 = mq.start_x.clamp(mp_left, max_x_dip);
                    let x1 = mq.cur_x.clamp(mp_left, max_x_dip);
                    let y0 = (mq.start_y + (mq.start_scroll - cur_scroll)).clamp(list_top, list_bot.max(list_top));
                    let y1 = mq.cur_y.clamp(list_top, list_bot.max(list_top));
                    let bx1 = s_px(x0.min(x1), scale);
                    let by1 = s_px(y0.min(y1), scale);
                    let bx2 = s_px(x0.max(x1), scale);
                    let by2 = s_px(y0.max(y1), scale);
                    draw_marquee_rect(dc, gdi, bx1, by1, bx2, by2);
                }
            }
            // --- 6b. Drop Shelf Staging Bar ---
            if let Some(ref lay) = shelf_layout {
                paint_drop_shelf(
                    dc,
                    gdi,
                    scale,
                    lay,
                    &self.shelf_items,
                    self.shelf_hover,
                    shelf_drop_active,
                    shelf_can_write,
                );
            }

            // --- 7. Status Bar ---
            let status_top_px = s_px(status_top, scale);
            let is_danger = matches!(self.focus, FocusMode::ConfirmPermDelete { .. });
            fill_rect(
                dc,
                0,
                status_top_px,
                px_w,
                px_h,
                if is_danger {
                    gdi.br_danger_bg
                } else {
                    gdi.br_surface
                },
            );
            fill_rect(
                dc,
                0,
                status_top_px,
                px_w,
                status_top_px + 1,
                if is_danger {
                    gdi.br_danger
                } else {
                    gdi.br_border
                },
            );

            if self.ops.progress().is_active() {
                let p = self.ops.progress();
                let f_tot = p.files_total.load(Ordering::Relaxed);
                let frac = if f_tot > 0 {
                    (p.files_done.load(Ordering::Relaxed) as f64 / f_tot as f64).clamp(0.0, 1.0)
                } else {
                    0.15
                };
                let bar_w = (px_w as f64 * frac) as i32;
                fill_rect(dc, 0, status_top_px, bar_w, status_top_px + 2, gdi.br_accent);
            }

            let pad_sb = s_px(14.0, scale);
            let mut left_r = px_w - pad_sb;
            if !self.status_right_utf16.is_empty() {
                SelectObject(dc, gdi.font_mono);
                let mut rsz = GdiSize::default();
                GetTextExtentPoint32W(
                    dc,
                    self.status_right_utf16.as_ptr(),
                    self.status_right_utf16.len() as i32,
                    &mut rsz,
                );
                let rx1 = (px_w - pad_sb - rsz.cx - s_px(6.0, scale)).max(px_w / 2);
                SetTextColor(dc, gdi.colors.muted);
                draw_text(
                    dc,
                    &self.status_right_utf16,
                    rx1,
                    status_top_px,
                    px_w - pad_sb,
                    px_h,
                    DT_BASE | DT_RIGHT,
                );
                SelectObject(dc, gdi.font_small);
                left_r = (rx1 - s_px(12.0, scale)).max(pad_sb + 40);
            }
            Self::paint_preview_pane(gdi, &self.preview_data, self.preview_scroll, dc, scale, right_bounds.1, _w, body_top, list_bot, false);
            if self.quick_look {
                let ow = (_w * 0.72).clamp(360.0, 960.0).min((_w - 40.0).max(200.0));
                let oh = ((list_bot - body_top) * 0.84).clamp(240.0, 760.0).min((list_bot - body_top - 24.0).max(160.0));
                let ox0 = ((_w - ow) * 0.5).floor();
                let oy0 = (body_top + ((list_bot - body_top) - oh) * 0.5).floor();
                Self::paint_preview_pane(gdi, &self.preview_data, self.preview_scroll, dc, scale, ox0, ox0 + ow, oy0, oy0 + oh, true);
            }

            let is_wrong_pwd = matches!(
                self.focus,
                FocusMode::ArchivePassword { wrong_attempt: true, .. }
            );
            SelectObject(dc, gdi.font_status);
            SetTextColor(
                dc,
                if is_danger {
                    gdi.colors.text
                } else if self.last_error.is_some() || is_wrong_pwd {
                    gdi.colors.danger
                } else if !self.status_right_utf16.is_empty() {
                    gdi.colors.text
                } else {
                    gdi.colors.muted
                },
            );
            draw_text(
                dc,
                &self.status_utf16,
                pad_sb,
                status_top_px,
                left_r,
                px_h,
                DT_BASE | DT_LEFT,
            );

            if self.focus == FocusMode::GlobalSearch {
                draw_search_overlay(
                    dc,
                    gdi,
                    icons,
                    scale,
                    search_card,
                    &self.search_query_utf16,
                    &self.search_state,
                    self.search_cursor,
                    self.search_scroll,
                    self.search_hovered,
                );
            }

            SelectObject(dc, orig_font);
            BitBlt(screen_dc, 0, 0, px_w, px_h, dc, 0, 0, SRCCOPY);
        }

        self.last_render_ms = t_draw.elapsed().as_secs_f64() * 1000.0;

        if !self.first_window_logged {
            self.first_window_logged = true;
            let ttfp_ms = self.startup_t0.elapsed().as_secs_f64() * 1000.0;
            println!("=== Step 23 Telemetry (Draggable Columns, Per-Folder Sort & Quick Look) ===");
            println!("Process Mode             : {}", if is_process_elevated() { "Elevated (Admin)" } else { "Standard User" });
            println!("Directory                : {}", self.tab().dir.display());
            println!("Win32 + GDI + Sidebar    : {:>7.2} ms", self.init_ms);
            println!("First window paint (TTFP): {:>7.2} ms", ttfp_ms);
        }

        if self.first_data_pending_paint && !self.first_data_logged {
            self.first_data_pending_paint = false;
            self.first_data_logged = true;
            let total_e2e = self.startup_t0.elapsed().as_secs_f64() * 1000.0;
            self.last_ram_mb = working_set_mb();
            self.refresh_status_text();
            println!(
                "Entries loaded           : {} ({} syscalls)",
                self.tab().listing.len(),
                self.tab().last_syscalls
            );
            println!(
                "t=0 NtQuery scan / sort  : {:>7.2} ms / {:.2} ms",
                self.tab().last_scan_ms.unwrap_or(0.0),
                self.tab().last_sort_ms
            );
            println!("First data frame draw    : {:>7.2} ms", self.last_render_ms);
            println!("TOTAL cold start -> data : {:>7.2} ms", total_e2e);
            println!(
                "Working Set / Peak       : {:>7.2} MB / {:.2} MB",
                self.last_ram_mb,
                peak_working_set_mb()
            );
            println!(
                "Handles (GDI / USER)     : {:>7} / {}",
                gdi_object_count(),
                user_object_count()
            );
            unsafe {
                PostMessageW(self.hwnd.0, WM_APP_INIT_DND, 0, 0);
            }
            self.invalidate();
        }
    }
}

fn tab_context_indices(
    tab_count: usize,
    active_tab: usize,
    clicked_idx: usize,
    close_right: bool,
) -> (Vec<usize>, usize) {
    if tab_count == 0 || clicked_idx >= tab_count {
        return (Vec::new(), 0);
    }
    let keep: Vec<usize> = if close_right {
        (0..=clicked_idx).collect()
    } else {
        vec![clicked_idx]
    };
    let active = keep
        .iter()
        .position(|&idx| idx == active_tab)
        .unwrap_or(keep.len() - 1);
    (keep, active)
}

#[inline]
fn fold_u16(c: u16) -> u16 {
    if (b'A' as u16..=b'Z' as u16).contains(&c) {
        c + 32
    } else {
        c
    }
}

fn eq_utf16_ci(a: &[u16], b: &[u16]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b.iter())
            .all(|(&x, &y)| fold_u16(x) == fold_u16(y))
}

#[inline]
fn write_ascii_u16(buf: &mut [u16], bytes: &[u8]) -> usize {
    let n = bytes.len().min(buf.len());
    for i in 0..n {
        buf[i] = bytes[i] as u16;
    }
    n
}

fn format_size_u16(bytes: u64, buf: &mut [u16; 24]) -> usize {
    const UNITS: [&[u8]; 5] = [b" B", b" KB", b" MB", b" GB", b" TB"];
    if bytes < 1024 {
        let mut tmp = [0u8; 24];
        let mut n = write_u64_ascii(bytes, &mut tmp);
        tmp[n..n + 2].copy_from_slice(b" B");
        n += 2;
        return write_ascii_u16(buf, &tmp[..n]);
    }
    let mut val = bytes as f64;
    let mut unit = 0usize;
    while val >= 1024.0 && unit < 4 {
        val /= 1024.0;
        unit += 1;
    }
    let tenths = (val * 10.0 + 0.5) as u64;
    let whole = tenths / 10;
    let frac = tenths % 10;
    let mut tmp = [0u8; 24];
    let mut n = write_u64_ascii(whole, &mut tmp);
    tmp[n] = b'.';
    tmp[n + 1] = b'0' + frac as u8;
    n += 2;
    let u = UNITS[unit];
    tmp[n..n + u.len()].copy_from_slice(u);
    n += u.len();
    write_ascii_u16(buf, &tmp[..n])
}

fn write_u64_ascii(mut v: u64, out: &mut [u8]) -> usize {
    if v == 0 {
        out[0] = b'0';
        return 1;
    }
    let mut digits = [0u8; 20];
    let mut len = 0;
    while v > 0 {
        digits[len] = b'0' + (v % 10) as u8;
        v /= 10;
        len += 1;
    }
    for i in 0..len {
        out[i] = digits[len - 1 - i];
    }
    len
}

fn format_filetime_u16(ft: i64, buf: &mut [u16; 20]) -> usize {
    const EPOCH_DIFF_SECS: i64 = 11_644_473_600;
    let secs = (ft / 10_000_000) - EPOCH_DIFF_SECS;
    if secs < 0 {
        return write_ascii_u16(buf, b"-");
    }
    let days = secs.div_euclid(86_400);
    let day_secs = secs.rem_euclid(86_400);
    let hour = (day_secs / 3600) as u32;
    let min = ((day_secs % 3600) / 60) as u32;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let mut y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    if m <= 2 {
        y += 1;
    }

    let y = y.clamp(0, 9999) as u32;
    let bytes = [
        b'0' + ((y / 1000) % 10) as u8,
        b'0' + ((y / 100) % 10) as u8,
        b'0' + ((y / 10) % 10) as u8,
        b'0' + (y % 10) as u8,
        b'-',
        b'0' + ((m / 10) % 10) as u8,
        b'0' + (m % 10) as u8,
        b'-',
        b'0' + ((d / 10) % 10) as u8,
        b'0' + (d % 10) as u8,
        b' ',
        b'0' + ((hour / 10) % 10) as u8,
        b'0' + (hour % 10) as u8,
        b':',
        b'0' + ((min / 10) % 10) as u8,
        b'0' + (min % 10) as u8,
    ];
    write_ascii_u16(buf, &bytes)
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_file_pane(
    dc: *mut c_void,
    gdi: &GdiRenderer,
    icons: &mut IconCache,
    scale: f32,
    tab: &Tab,
    p_left: f32,
    p_right: f32,
    body_top: f32,
    hdr_top: f32,
    list_top: f32,
    list_bot: f32,
    is_split: bool,
    is_right_pane: bool,
    is_active_pane: bool,
    cut_dir: Option<&PathBuf>,
    cut_all: bool,
    cut_names: &HashSet<Vec<u16>>,
    hovered_row: Option<usize>,
    dragging_thumb: bool,
    rename_row: Option<usize>,
    inline_utf16: &[u16],
    drop_pane: bool,
    drop_row: Option<usize>,
    hovered_header: Option<SortKey>,
    pressed_header: Option<SortKey>,
) {
    let p_left_px = s_px(p_left, scale);
    let p_right_px = s_px(p_right, scale);
    let body_top_px = s_px(body_top, scale);
    let hdr_top_px = s_px(hdr_top, scale);
    let list_top_px = s_px(list_top, scale);
    let list_bot_px = s_px(list_bot, scale);
    let list_h = (list_bot - list_top).max(1.0);

    let (show_date, size_left, date_left, date_right, orig_col, content_right) = pane_columns_ext(
        p_left,
        p_right,
        cur_name_col_w(),
        cur_size_col_w(),
        cur_date_col_w(),
        tab.is_recycle,
    );

    let size_left_px = s_px(size_left, scale);
    let date_left_px = s_px(date_left, scale);
    let date_right_px = s_px(date_right, scale);
    let orig_col_px = orig_col.map(|(l, r)| (s_px(l, scale), s_px(r, scale)));
    let content_right_px = s_px(content_right, scale);
    let name_left_px = s_px(p_left + 34.0, scale);

    // Mini pane path header strip when in Dual-Pane Split View
    if is_split {
        fill_rect(
            dc,
            p_left_px,
            body_top_px,
            p_right_px,
            hdr_top_px,
            if is_active_pane {
                gdi.br_surface
            } else {
                gdi.br_tabbar
            },
        );
        if is_active_pane {
            fill_rect(
                dc,
                p_left_px,
                body_top_px,
                p_right_px,
                body_top_px + s_px(2.0, scale).max(2),
                gdi.br_accent,
            );
        }
        fill_rect(
            dc,
            p_left_px,
            hdr_top_px - 1,
            p_right_px,
            hdr_top_px,
            gdi.br_border,
        );
        SelectObject(dc, gdi.font_small);
        SetTextColor(
            dc,
            if is_active_pane {
                gdi.colors.text
            } else {
                gdi.colors.muted
            },
        );
        let text_r = if is_right_pane {
            p_right_px - s_px(24.0, scale)
        } else {
            p_right_px - s_px(8.0, scale)
        };
        draw_text(
            dc,
            &tab.dir_utf16,
            p_left_px + s_px(10.0, scale),
            body_top_px + 1,
            text_r,
            hdr_top_px,
            DT_BASE | DT_LEFT,
        );
        if is_right_pane {
            SetTextColor(dc, gdi.colors.muted);
            let x_ch = [b'x' as u16];
            draw_text(
                dc,
                &x_ch,
                p_right_px - s_px(22.0, scale),
                body_top_px + 1,
                p_right_px - s_px(4.0, scale),
                hdr_top_px,
                DT_BASE | DT_CENTER,
            );
        }
    }

    // Column headers
    let arrow = if tab.sort_asc { " \u{2191}" } else { " \u{2193}" };
    let h_name: Vec<u16> = if tab.sort_key == SortKey::Name {
        format!("Name{arrow}")
    } else {
        "Name".into()
    }
    .encode_utf16()
    .collect();
    let h_size: Vec<u16> = if tab.sort_key == SortKey::Size {
        format!("Size{arrow}")
    } else {
        "Size".into()
    }
    .encode_utf16()
    .collect();
    let mod_label = if tab.is_recycle { "Date Deleted" } else { "Modified" };
    let h_mod: Vec<u16> = if tab.sort_key == SortKey::Modified {
        format!("{mod_label}{arrow}")
    } else {
        mod_label.into()
    }
    .encode_utf16()
    .collect();
    let h_orig: Vec<u16> = if tab.sort_key == SortKey::OriginalLocation {
        format!("Original Location{arrow}")
    } else {
        "Original Location".into()
    }
    .encode_utf16()
    .collect();

    // Subtle tick at the right edge of the table to mark where the free-space gutter begins
    if content_right + 4.0 < p_right - SCROLLBAR_W - 6.0 {
        let tick_pad = s_px(6.0, scale);
        fill_rect(
            dc,
            content_right_px,
            hdr_top_px + tick_pad,
            content_right_px + 1,
            list_top_px - tick_pad,
            gdi.br_border,
        );
    }
    let hdr_r = s_px(4.0, scale).max(2);
    let hdr_pad_x = s_px(3.0, scale).max(2);
    let hdr_pad_y = s_px(2.0, scale).max(1);
    let hy1 = hdr_top_px + hdr_pad_y;
    let hy2 = list_top_px - hdr_pad_y;

    let name_prs = pressed_header == Some(SortKey::Name);
    let name_hov = hovered_header == Some(SortKey::Name);
    if name_prs {
        draw_round_box(dc, p_left_px + hdr_pad_x, hy1, size_left_px - hdr_pad_x, hy2, hdr_r, gdi.br_select, gdi.pen_accent);
    } else if name_hov {
        fill_round_rect(dc, p_left_px + hdr_pad_x, hy1, size_left_px - hdr_pad_x, hy2, hdr_r, gdi.br_hover);
    }
    SetTextColor(
        dc,
        if name_prs || name_hov || tab.sort_key == SortKey::Name {
            gdi.colors.text
        } else {
            gdi.colors.muted
        },
    );
    SelectObject(dc, gdi.font_header);
    let name_dy = if name_prs { 1 } else { 0 };
    draw_text(
        dc,
        &h_name,
        name_left_px,
        hdr_top_px + name_dy,
        size_left_px - s_px(8.0, scale),
        list_top_px + name_dy,
        DT_BASE | DT_LEFT,
    );

    let size_prs = pressed_header == Some(SortKey::Size);
    let size_hov = hovered_header == Some(SortKey::Size);
    if size_prs {
        draw_round_box(dc, size_left_px + hdr_pad_x, hy1, date_left_px - hdr_pad_x, hy2, hdr_r, gdi.br_select, gdi.pen_accent);
    } else if size_hov {
        fill_round_rect(dc, size_left_px + hdr_pad_x, hy1, date_left_px - hdr_pad_x, hy2, hdr_r, gdi.br_hover);
    }
    SetTextColor(
        dc,
        if size_prs || size_hov || tab.sort_key == SortKey::Size {
            gdi.colors.text
        } else {
            gdi.colors.muted
        },
    );
    SelectObject(dc, gdi.font_mono);
    let size_dy = if size_prs { 1 } else { 0 };
    draw_text(
        dc,
        &h_size,
        size_left_px,
        hdr_top_px + size_dy,
        date_left_px - s_px(12.0, scale),
        list_top_px + size_dy,
        DT_BASE | DT_RIGHT,
    );

    if show_date {
        let mod_prs = pressed_header == Some(SortKey::Modified);
        let mod_hov = hovered_header == Some(SortKey::Modified);
        if mod_prs {
            draw_round_box(dc, date_left_px + hdr_pad_x, hy1, date_right_px - hdr_pad_x, hy2, hdr_r, gdi.br_select, gdi.pen_accent);
        } else if mod_hov {
            fill_round_rect(dc, date_left_px + hdr_pad_x, hy1, date_right_px - hdr_pad_x, hy2, hdr_r, gdi.br_hover);
        }
        SetTextColor(
            dc,
            if mod_prs || mod_hov || tab.sort_key == SortKey::Modified {
                gdi.colors.text
            } else {
                gdi.colors.muted
            },
        );
        let mod_dy = if mod_prs { 1 } else { 0 };
        draw_text(
            dc,
            &h_mod,
            date_left_px,
            hdr_top_px + mod_dy,
            date_right_px - s_px(8.0, scale),
            list_top_px + mod_dy,
            DT_BASE | DT_RIGHT,
        );
    }
    if let Some((orig_l_px, orig_r_px)) = orig_col_px {
        let orig_prs = pressed_header == Some(SortKey::OriginalLocation);
        let orig_hov = hovered_header == Some(SortKey::OriginalLocation);
        if orig_prs {
            draw_round_box(dc, orig_l_px + hdr_pad_x, hy1, orig_r_px - 1, hy2, hdr_r, gdi.br_select, gdi.pen_accent);
        } else if orig_hov {
            fill_round_rect(dc, orig_l_px + hdr_pad_x, hy1, orig_r_px - 1, hy2, hdr_r, gdi.br_hover);
        }
        SelectObject(dc, gdi.font_header);
        SetTextColor(
            dc,
            if orig_prs || orig_hov || tab.sort_key == SortKey::OriginalLocation {
                gdi.colors.text
            } else {
                gdi.colors.muted
            },
        );
        let orig_dy = if orig_prs { 1 } else { 0 };
        draw_text(
            dc,
            &h_orig,
            orig_l_px + s_px(8.0, scale),
            hdr_top_px + orig_dy,
            orig_r_px - s_px(4.0, scale),
            list_top_px + orig_dy,
            DT_BASE | DT_LEFT,
        );
    }
    let div_y1 = hdr_top_px + s_px(5.0, scale);
    let div_y2 = list_top_px - s_px(5.0, scale);
    fill_rect(dc, size_left_px, div_y1, size_left_px + 1, div_y2, gdi.br_border);
    if show_date {
        fill_rect(dc, date_left_px, div_y1, date_left_px + 1, div_y2, gdi.br_border);
    }
    if let Some((orig_l_px, _)) = orig_col_px {
        fill_rect(dc, orig_l_px, div_y1, orig_l_px + 1, div_y2, gdi.br_border);
    }
    fill_rect(
        dc,
        p_left_px,
        list_top_px - 1,
        p_right_px,
        list_top_px,
        gdi.br_border,
    );

    // Virtualized file rows
    IntersectClipRect(dc, p_left_px, list_top_px, p_right_px, list_bot_px);

    let total_rows = tab.listing.view.len();
    let first_row = (tab.scroll_px / live_row_h()).floor() as usize;
    let visible_count = (list_h / live_row_h()).ceil() as usize + 2;
    let end_row = (first_row + visible_count).min(total_rows);
    let in_cut_dir = cut_dir == Some(&tab.dir);

    let mut size_buf = [0u16; 24];
    let mut date_buf = [0u16; 20];

    let row_l = s_px(p_left + 6.0, scale);
    let pad2 = s_px(2.0, scale);
    let pad3 = s_px(3.0, scale);
    let pad4 = s_px(4.0, scale);
    let pad8 = s_px(8.0, scale);
    let pad12 = s_px(12.0, scale);
    let dir_l = s_px(p_left + 16.0, scale);
    let dir_r = s_px(p_left + 27.0, scale);
    let file_l = s_px(p_left + 18.0, scale);
    let file_r = s_px(p_left + 25.0, scale);
    let icon_sz = s_px(16.0, scale);
    let icon_x = s_px(p_left + 13.0, scale);

    for row in first_row..end_row {
        let y = list_top + (row as f32 * live_row_h()) - tab.scroll_px;
        let y1 = s_px(y, scale);
        let y2 = s_px(y + live_row_h(), scale);

        let idx = *tab.listing.view.get_unchecked(row);
        let is_sel = tab.sel.contains(idx);
        let is_cursor = tab.sel.cursor == Some(row);
        let is_drop_row = drop_row == Some(row);

        let r_row = s_px(5.0, scale).max(4);
        let ix1 = row_l;
        let ix2 = content_right_px + pad2;
        if is_drop_row {
            draw_round_box(dc, ix1, y1 + 1, ix2, y2 - 1, r_row, gdi.br_select, gdi.pen_accent);
        } else if is_sel {
            fill_round_rect(
                dc,
                ix1,
                y1 + 1,
                ix2,
                y2 - 1,
                r_row,
                if is_active_pane {
                    gdi.br_select
                } else {
                    gdi.br_hover
                },
            );
            if is_cursor && is_active_pane {
                fill_round_rect(
                    dc,
                    ix1,
                    y1 + pad4 + 1,
                    ix1 + pad3.max(2),
                    y2 - pad4 - 1,
                    2,
                    gdi.br_accent,
                );
            }
        } else if hovered_row == Some(row) {
            fill_round_rect(dc, ix1, y1 + 1, ix2, y2 - 1, r_row, gdi.br_hover);
        } else if is_cursor && is_active_pane {
            draw_round_box(dc, ix1, y1 + 1, ix2, y2 - 1, r_row, gdi.br_main, gdi.pen_border);
        }

        let is_dir = tab.listing.is_dir(idx);
        let name = tab.listing.name_of(idx);
        let is_cut = in_cut_dir && (cut_all || cut_names.contains(name));

        let icon_y = y1 + ((y2 - y1) - icon_sz) / 2;
        let ext_key = ext_key_from_utf16(tab.listing.ext_of(idx), is_dir);
        let icon_opt = if !tab.is_zip && !is_dir && crate::icons::needs_per_file_icon(ext_key) {
            let full = tab.dir.join(String::from_utf16_lossy(tab.listing.name_of(idx)));
            icons.get_or_request_path(&full, ext_key)
        } else {
            icons.get_or_request(ext_key)
        };
        if let Some(hicon) = icon_opt {
            IconCache::draw(dc, icon_x, icon_y, icon_sz, hicon);
        } else if is_dir {
            fill_rect(
                dc,
                dir_l,
                s_px(y + 8.0, scale),
                dir_r,
                s_px(y + 18.0, scale),
                if is_cut { gdi.br_muted } else { gdi.br_dir },
            );
        } else {
            let is_zip_item = !tab.is_zip && is_archive_name_utf16(name);
            fill_rect(
                dc,
                file_l,
                s_px(y + 7.5, scale),
                file_r,
                s_px(y + 18.5, scale),
                if is_zip_item { gdi.br_zip } else { gdi.br_muted },
            );
        }

        SelectObject(dc, gdi.font_ui);
        if rename_row == Some(row) {
            let rx1 = name_left_px - pad4;
            let rx2 = (size_left_px - pad8).max(rx1 + s_px(120.0, scale));
            draw_round_box(dc, rx1, y1 + 2, rx2, y2 - 2, s_px(4.0, scale).max(3), gdi.br_input, gdi.pen_accent);
            SetTextColor(dc, gdi.colors.text);
            draw_text(
                dc,
                inline_utf16,
                rx1 + pad4,
                y1,
                rx2 - pad4,
                y2,
                DT_BASE | DT_LEFT,
            );
        } else {
            SetTextColor(
                dc,
                if is_cut {
                    gdi.colors.text_cut
                } else {
                    gdi.colors.text
                },
            );
            let name_right_px = size_left_px - pad8;
            let (stem, ext) = if is_cut {
                (name, None)
            } else {
                split_display_ext_u16(name, is_dir)
            };
            if let Some(ext) = ext {
                let mut stem_size = GdiSize::default();
                GetTextExtentPoint32W(dc, stem.as_ptr(), stem.len() as i32, &mut stem_size);
                if name_right_px - name_left_px >= stem_size.cx + pad4 {
                    draw_text_eto_left(dc, stem, name_left_px, y1, name_right_px, y2, gdi.font_ui_h);
                    SetTextColor(dc, gdi.colors.muted);
                    draw_text(
                        dc,
                        ext,
                        name_left_px + stem_size.cx,
                        y1,
                        name_right_px,
                        y2,
                        DT_BASE | DT_LEFT,
                    );
                } else {
                    draw_text(dc, name, name_left_px, y1, name_right_px, y2, DT_BASE | DT_LEFT);
                }
            } else {
                draw_text(dc, name, name_left_px, y1, name_right_px, y2, DT_BASE | DT_LEFT);
            }
        }

        SelectObject(dc, gdi.font_mono);
        SetTextColor(dc, gdi.colors.muted);
        let size_len = if is_dir {
            if tab.is_zip {
                write_ascii_u16(&mut size_buf, b"DIR")
            } else {
                match tab.dir_size_state.get(idx as usize).copied().unwrap_or(0) {
                    1 => format_size_u16(*tab.listing.sizes.get_unchecked(idx as usize), &mut size_buf),
                    2 => write_ascii_u16(&mut size_buf, b"-"),
                    3 => {
                        let sz = *tab.listing.sizes.get_unchecked(idx as usize);
                        if sz > 0 {
                            let n = format_size_u16(sz, &mut size_buf).min(size_buf.len() - 1);
                            size_buf.copy_within(0..n, 1);
                            size_buf[0] = b'~' as u16;
                            n + 1
                        } else {
                            write_ascii_u16(&mut size_buf, b"...")
                        }
                    }
                    _ => write_ascii_u16(&mut size_buf, b"..."),
                }
            }
        } else {
            format_size_u16(*tab.listing.sizes.get_unchecked(idx as usize), &mut size_buf)
        };
        if !is_dir {
            let bar_w = file_size_bar_width(
                *tab.listing.sizes.get_unchecked(idx as usize),
                tab.max_file_size,
                (date_left_px - size_left_px - pad12).max(0),
            );
            if bar_w > 0 {
                let bar_h = s_px(2.0, scale).max(2);
                let bar_bottom = y2 - pad2;
                fill_rect(
                    dc,
                    date_left_px - pad12 - bar_w,
                    bar_bottom - bar_h,
                    date_left_px - pad12,
                    bar_bottom,
                    if is_sel { gdi.br_accent } else { gdi.br_border },
                );
            }
        }

        draw_text_eto_right(
            dc,
            &size_buf[..size_len],
            size_left_px,
            y1,
            date_left_px - pad12,
            y2,
            gdi.font_mono_h,
        );

        if show_date {
            let date_len = format_filetime_u16(
                *tab.listing.modified.get_unchecked(idx as usize),
                &mut date_buf,
            );
            draw_text_eto_right(
                dc,
                &date_buf[..date_len],
                date_left_px,
                y1,
                date_right_px - pad8,
                y2,
                gdi.font_mono_h,
            );
        }

        if let Some((orig_l_px, orig_r_px)) = orig_col_px {
            if let Some(meta) = tab.recycle_meta.get(idx as usize) {
                SelectObject(dc, gdi.font_ui);
                SetTextColor(dc, gdi.colors.muted);
                draw_text(
                    dc,
                    &meta.original_dir_utf16,
                    orig_l_px + pad8,
                    y1,
                    orig_r_px - pad4,
                    y2,
                    DT_PATH_BASE | DT_LEFT,
                );
            }
        }
        SelectObject(dc, gdi.font_ui);
    }

    SelectClipRgn(dc, std::ptr::null_mut());

    if drop_pane {
        frame_rect(
            dc,
            p_left_px + 2,
            list_top_px + 2,
            p_right_px - 2,
            list_bot_px - 2,
            gdi.br_accent,
        );
        frame_rect(
            dc,
            p_left_px + 3,
            list_top_px + 3,
            p_right_px - 3,
            list_bot_px - 3,
            gdi.br_accent,
        );
    }

    // Per-pane scrollbar
    let total_h = total_rows as f32 * live_row_h();
    let max_s = (total_h - list_h).max(0.0);
    if max_s > 0.0 {
        let thumb_h = ((list_h / total_h) * list_h).clamp(26.0f32.min(list_h.max(1.0)), list_h.max(1.0));
        let thumb_y = list_top + (tab.scroll_px / max_s) * (list_h - thumb_h);
        fill_round_rect(
            dc,
            s_px(p_right - SCROLLBAR_W - 1.0, scale),
            s_px(thumb_y + 2.0, scale),
            s_px(p_right - 4.0, scale),
            s_px(thumb_y + thumb_h - 2.0, scale),
            s_px(3.0, scale).max(2),
            if dragging_thumb {
                gdi.br_thumb_active
            } else {
                gdi.br_thumb
            },
        );
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_search_overlay(
    dc: *mut c_void,
    gdi: &GdiRenderer,
    icons: &mut IconCache,
    scale: f32,
    card: (f32, f32, f32, f32),
    query_utf16: &[u16],
    st: &SearchUpdate,
    cursor: usize,
    scroll: usize,
    hovered: Option<usize>,
) {
    let (cl, ct, cr, cb) = card;
    let x1 = s_px(cl, scale);
    let y1 = s_px(ct, scale);
    let x2 = s_px(cr, scale);
    let y2 = s_px(cb, scale);

    // Subtle shadow frame + elevated card surface
    fill_rect(dc, x1 + 4, y1 + 4, x2 + 4, y2 + 4, gdi.br_tabbar);
    fill_rect(dc, x1, y1, x2, y2, gdi.br_surface);
    frame_rect(dc, x1, y1, x2, y2, gdi.br_accent);

    // Header strip
    let hdr_b = s_px(ct + 28.0, scale);
    fill_rect(dc, x1 + 1, y1 + 1, x2 - 1, hdr_b, gdi.br_tabbar);
    SelectObject(dc, gdi.font_header);
    SetTextColor(dc, gdi.colors.text);
    let mut title = [0u16; 32];
    let tlen = write_ascii_u16(&mut title, b"Whole-PC Search");
    draw_text(
        dc,
        &title[..tlen],
        x1 + s_px(12.0, scale),
        y1,
        x1 + s_px(180.0, scale),
        hdr_b,
        DT_BASE | DT_LEFT,
    );

    let meta_str = if st.indexing {
        "Indexing fixed drives...".to_string()
    } else if st.index_ready {
        if st.total_matches > 0 {
            format!(
                "{}  |  {} files  |  {} matches ({:.2} ms)",
                st.mode_label, st.total_indexed, st.total_matches, st.query_ms
            )
        } else {
            format!(
                "{}  |  {} files ({:.0} ms)",
                st.mode_label, st.total_indexed, st.index_ms
            )
        }
    } else {
        "Starting indexer...".to_string()
    };
    let meta_u16: Vec<u16> = meta_str.encode_utf16().collect();
    SelectObject(dc, gdi.font_small);
    SetTextColor(dc, gdi.colors.muted);
    draw_text(
        dc,
        &meta_u16,
        x1 + s_px(160.0, scale),
        y1,
        x2 - s_px(12.0, scale),
        hdr_b,
        DT_BASE | DT_RIGHT,
    );

    // Query input box
    let ix1 = s_px(cl + 12.0, scale);
    let iy1 = s_px(ct + 36.0, scale);
    let ix2 = s_px(cr - 12.0, scale);
    let iy2 = s_px(ct + 68.0, scale);
    draw_round_box(dc, ix1, iy1, ix2, iy2, s_px(6.0, scale).max(4), gdi.br_input, gdi.pen_accent);
    SelectObject(dc, gdi.font_ui);
    if query_utf16.len() <= 1 {
        SetTextColor(dc, gdi.colors.muted);
        let mut hint = [0u16; 64];
        let hlen = write_ascii_u16(
            &mut hint,
            b"Type filename or path words (e.g. fastfm rs, bench 999)...",
        );
        draw_text(
            dc,
            &hint[..hlen],
            ix1 + s_px(10.0, scale),
            iy1,
            ix2 - s_px(10.0, scale),
            iy2,
            DT_BASE | DT_LEFT,
        );
    } else {
        SetTextColor(dc, gdi.colors.text);
        draw_text(
            dc,
            query_utf16,
            ix1 + s_px(10.0, scale),
            iy1,
            ix2 - s_px(10.0, scale),
            iy2,
            DT_BASE | DT_LEFT,
        );
    }

    // Results list
    let list_top_dip = ct + 76.0;
    let footer_top_dip = cb - 24.0;
    let list_top_px = s_px(list_top_dip, scale);
    let footer_top_px = s_px(footer_top_dip, scale);
    fill_rect(dc, x1 + 1, list_top_px - 1, x2 - 1, list_top_px, gdi.br_border);

    IntersectClipRect(dc, x1 + 1, list_top_px, x2 - 1, footer_top_px);
    let vis_rows = ((footer_top_dip - list_top_dip) / SEARCH_ROW_H).ceil().max(1.0) as usize;
    let end = (scroll + vis_rows).min(st.hits.len());
    let icon_sz = s_px(16.0, scale);

    if st.hits.is_empty() {
        let msg = if st.indexing {
            "Scanning drives in background... you can start typing now."
        } else if query_utf16.len() <= 1 {
            "Index ready! Type any filename fragment to search your PC instantly."
        } else {
            "No matching files or folders."
        };
        let msg_u16: Vec<u16> = msg.encode_utf16().collect();
        SelectObject(dc, gdi.font_status);
        SetTextColor(dc, gdi.colors.muted);
        draw_text(
            dc,
            &msg_u16,
            x1 + s_px(16.0, scale),
            list_top_px + s_px(12.0, scale),
            x2 - s_px(16.0, scale),
            list_top_px + s_px(38.0, scale),
            DT_BASE | DT_LEFT,
        );
    } else {
        for (slot, hit_idx) in (scroll..end).enumerate() {
            let hit = &st.hits[hit_idx];
            let ry_dip = list_top_dip + slot as f32 * SEARCH_ROW_H;
            let ry1 = s_px(ry_dip, scale);
            let ry2 = s_px(ry_dip + SEARCH_ROW_H, scale);

            let r_sr = s_px(6.0, scale).max(4);
            if hit_idx == cursor {
                fill_round_rect(
                    dc,
                    x1 + s_px(8.0, scale),
                    ry1 + 1,
                    x2 - s_px(8.0, scale),
                    ry2 - 1,
                    r_sr,
                    gdi.br_select,
                );
                fill_round_rect(
                    dc,
                    x1 + s_px(8.0, scale),
                    ry1 + s_px(6.0, scale),
                    x1 + s_px(11.0, scale),
                    ry2 - s_px(6.0, scale),
                    2,
                    gdi.br_accent,
                );
            } else if hovered == Some(hit_idx) {
                fill_round_rect(
                    dc,
                    x1 + s_px(8.0, scale),
                    ry1 + 1,
                    x2 - s_px(8.0, scale),
                    ry2 - 1,
                    r_sr,
                    gdi.br_hover,
                );
            }

            let ix = x1 + s_px(16.0, scale);
            let iy = ry1 + ((ry2 - ry1) - icon_sz) / 2;
            let hit_icon = if hit.ext_key != crate::icons::DIR_ICON_KEY
                && crate::icons::needs_per_file_icon(hit.ext_key)
            {
                let full = hit.dir.join(&hit.name);
                icons.get_or_request_path(&full, hit.ext_key)
            } else {
                icons.get_or_request(hit.ext_key)
            };
            if let Some(hicon) = hit_icon {
                IconCache::draw(dc, ix, iy, icon_sz, hicon);
            } else {
                fill_rect(
                    dc,
                    ix + 2,
                    iy + 2,
                    ix + icon_sz - 2,
                    iy + icon_sz - 2,
                    if hit.is_dir { gdi.br_dir } else { gdi.br_muted },
                );
            }

            let text_l = x1 + s_px(38.0, scale);
            let text_r = x2 - s_px(14.0, scale);
            let mid_y = s_px(ry_dip + 20.0, scale);

            SelectObject(dc, gdi.font_ui);
            SetTextColor(dc, gdi.colors.text);
            draw_text(dc, &hit.name_utf16, text_l, ry1 + 2, text_r, mid_y, DT_BASE | DT_LEFT);

            SelectObject(dc, gdi.font_small);
            SetTextColor(dc, gdi.colors.muted);
            draw_text(dc, &hit.dir_utf16, text_l, mid_y - 1, text_r, ry2 - 2, DT_BASE | DT_LEFT);
        }
    }
    SelectClipRgn(dc, std::ptr::null_mut());

    // Footer bar
    fill_rect(dc, x1 + 1, footer_top_px, x2 - 1, y2 - 1, gdi.br_tabbar);
    fill_rect(dc, x1 + 1, footer_top_px, x2 - 1, footer_top_px + 1, gdi.br_border);
    SelectObject(dc, gdi.font_small);
    SetTextColor(dc, gdi.colors.muted);
    let mut ftr = [0u16; 96];
    let flen = write_ascii_u16(
        &mut ftr,
        b"Enter: Open/Reveal  |  Ctrl+Enter: New Tab  |  F5: Re-index  |  Ctrl+Shift+A: Admin MFT  |  Esc: Close",
    );
    draw_text(
        dc,
        &ftr[..flen],
        x1 + s_px(12.0, scale),
        footer_top_px,
        x2 - s_px(12.0, scale),
        y2,
        DT_BASE | DT_LEFT,
    );
}

#[inline]
fn pt_in_rect(x: f32, y: f32, r: (f32, f32, f32, f32)) -> bool {
    x >= r.0 && x <= r.2 && y >= r.1 && y <= r.3
}

pub fn run(initial_dir: &str) -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| matches!(a.as_str(), "--diag" | "--bench" | "--test")) {
        let test_open = args.iter().any(|a| a == "--test-open");
        let code = run_diagnostics(test_open);
        let _ = std::io::Write::flush(&mut std::io::stdout());
        let _ = std::io::Write::flush(&mut std::io::stderr());
        std::process::exit(code);
    }

    let startup_t0 = Instant::now();

    // t = 0 PARALLEL STARTUP: load saved session & start scanning active tab BEFORE CreateWindowExW!
    let session = crate::session::SessionState::load();
    let (init_raw, init_force_select) = match initial_dir.strip_prefix("select:") {
        Some(rest) => (rest, true),
        None => (initial_dir, false),
    };
    let mut init_pending_select: Option<String> = None;
    let (restored_tabs, restored_active) = if !init_raw.is_empty() {
        let p = PathBuf::from(init_raw);
        if crate::recycle::is_recycle_bin_path(&p) {
            (vec![PathBuf::from(crate::recycle::RECYCLE_BIN_PATH)], 0usize)
        } else if !init_force_select && p.is_dir() {
            (vec![p], 0usize)
        } else if let Some(parent) = p.parent().filter(|pp| pp.is_dir()) {
            init_pending_select = p.file_name().map(|n| n.to_string_lossy().into_owned());
            (vec![parent.to_path_buf()], 0usize)
        } else {
            (vec![p], 0usize)
        }
    } else if !session.tabs.is_empty() {
        let act = session.active_tab.min(session.tabs.len() - 1);
        (session.tabs.clone(), act)
    } else {
        (vec![PathBuf::from(r"C:\")], 0usize)
    };
    let target_path = restored_tabs[restored_active].clone();
    let active_tab_id = (restored_active + 1) as u64;
    let worker = IoWorker::spawn_early();
    let init_gen = worker.request_scan(active_tab_id, target_path.clone(), SortKey::Name, true, false);

    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let hmod = GetModuleHandleW(None)?;
        let hinst = HINSTANCE(hmod.0);
        let class_name = w!("FastFMWindowClass");

        let app_icon = windows::Win32::UI::WindowsAndMessaging::LoadIconW(
            Some(hinst),
            windows::core::PCWSTR(std::ptr::dangling::<u16>()),
        )
        .unwrap_or_default();

        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
            lpfnWndProc: Some(wndproc),
            hInstance: hinst,
            hIcon: app_icon,
            hIconSm: app_icon,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: class_name,
            ..Default::default()
        };
        RegisterClassExW(&wc);

        let hwnd = CreateWindowExW(
            WS_EX_APPWINDOW,
            class_name,
            w!("fastfm"),
            WS_OVERLAPPEDWINDOW,
            session.win_x.unwrap_or(CW_USEDEFAULT),
            session.win_y.unwrap_or(CW_USEDEFAULT),
            session.win_w,
            session.win_h,
            None,
            None,
            Some(hinst),
            None,
        )?;

        let config = AppConfig::load();
        let show_sidebar = config.show_sidebar;
        let show_command_bar = config.show_command_bar;
        LIVE_ROW_H.store(config.row_height.round() as u32, Ordering::Relaxed);
        LIVE_FONT_SIZE_TENTHS.store((config.font_size * 10.0).round() as u32, Ordering::Relaxed);
        crate::model::set_show_hidden(config.show_hidden);
        crate::conflict::set_theme(&config);
        crate::ops::set_configured_copy_threads(config.copy_threads);
        apply_dwm_theme(hwnd, &config);
        SetWindowPos(
            hwnd.0,
            std::ptr::null_mut(),
            0,
            0,
            0,
            0,
            SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );

        let mut rc = RECT::default();
        let _ = GetClientRect(hwnd, &mut rc);
        let px_w = (rc.right - rc.left).max(1) as u32;
        let px_h = (rc.bottom - rc.top).max(1) as u32;
        let dpi = GetDpiForWindow(hwnd).max(96) as f32;

        let gdi = GdiRenderer::new(dpi, &config);
        let sidebar = SidebarData::load_with_pins(&config.pinned_folders);
        let init_ms = startup_t0.elapsed().as_secs_f64() * 1000.0;

        worker.set_hwnd(hwnd);
        let ops = FileOpsWorker::spawn(hwnd);
        let watcher = DirWatcher::spawn(hwnd);
        if crate::recycle::is_recycle_bin_path(&target_path) {
            watcher.watch_many(crate::recycle::recycle_bin_watch_dirs());
        } else {
            watcher.watch(target_path.clone());
        }
        let icons = IconCache::new(hwnd);
        let dir_sizes = DirSizeWorker::spawn(hwnd);
        let search = SearchEngine::spawn(hwnd);
        let preview_worker = crate::preview::PreviewWorker::spawn(hwnd.0);

        let mut init_tabs = Vec::with_capacity(restored_tabs.len());
        for (i, dir) in restored_tabs.into_iter().enumerate() {
            let tid = (i + 1) as u64;
            let mut tab = Tab::new(tid, dir.clone());
            if i == restored_active {
                tab.pending_gen = init_gen;
            } else {
                tab.pending_scan = true;
                tab.pending_gen = worker.request_scan(tid, dir, SortKey::Name, true, false);
            }
            init_tabs.push(tab);
        }
        let next_tid = init_tabs.len() as u64 + 1;

        let mut state = Box::new(AppState {
            hwnd,
            gdi,
            worker,
            ops,
            watcher,
            icons,
            dir_sizes,
            search,
            search_index_started: false,
            search_query: String::new(),
            search_query_utf16: Vec::new(),
            search_state: SearchUpdate::default(),
            search_cursor: 0,
            search_scroll: 0,
            search_hovered: None,
            config,
            sidebar,
            show_sidebar,
            sidebar_w: session.sidebar_w as f32,
            split_ratio: (session.split_ratio_pct as f32 / 100.0).clamp(0.20, 0.80),
            dragging_splitter: 0,
            hover_splitter: 0,
            show_preview: session.show_preview,
            show_command_bar,
            quick_look: false,
            preview_scroll: 0,
            preview_w: session.preview_w as f32,
            col_name_w: {
                let w = session.col_name_w.clamp(110, 900);
                LIVE_NAME_COL_W.store(w, std::sync::atomic::Ordering::Relaxed);
                w as f32
            },
            col_size_w: {
                let w = session.col_size_w.clamp(64, 240);
                LIVE_SIZE_COL_W.store(w, std::sync::atomic::Ordering::Relaxed);
                w as f32
            },
            col_date_w: {
                let w = session.col_date_w.clamp(96, 260);
                LIVE_DATE_COL_W.store(w, std::sync::atomic::Ordering::Relaxed);
                w as f32
            },
            col_orig_w: {
                let w = session.col_orig_w.clamp(100, 520);
                LIVE_ORIG_COL_W.store(w, std::sync::atomic::Ordering::Relaxed);
                w as f32
            },
            folder_sorts: session
                .folder_sorts
                .iter()
                .map(|(d, k, a)| (d.clone(), (u8_to_sort_key(*k), *a)))
                .collect(),
            preview_worker,
            preview_req_path: None,
            preview_data: crate::preview::PreviewData::default(),
            history: crate::history::UndoHistory::default(),
            tabs: init_tabs,
            active_tab: restored_active,
            right_tab: None,
            right_active: false,
            next_tab_id: next_tid,
            focus: FocusMode::List,
            addr_edit: String::new(),
            addr_edit_utf16: Vec::new(),
            addr_select_all: false,
            addr_ac_matches: Vec::new(),
            addr_ac_idx: 0,
            inline_text: String::new(),
            inline_utf16: Vec::new(),
            inline_select_len: 0,
            inline_cursor: 0,
            cut_dir: None,
            cut_all: false,
            cut_names: HashSet::new(),
            pending_select_name: init_pending_select,
            last_extract_req: None,
            hovered_row: None,
            hovered_pane_right: false,
            mouse_in_right: false,
            hovered_tab: None,
            hovered_sidebar: None,
            hovered_toolbar: ToolbarHover::None,
            pressed_toolbar: ToolbarHover::None,
            hovered_header: None,
            pressed_header: None,
            shell_open_results: std::sync::Arc::new(std::sync::Mutex::new(Vec::new())),
            crumb_hits: Vec::new(),
            crumb_chev_hits: Vec::new(),
            dragging_thumb: false,
            dragging_pane_right: false,
            drag_offset_y: 0.0,
            sidebar_scroll_px: 0.0,
            dragging_sidebar_thumb: false,
            sidebar_drag_offset_y: 0.0,
            closed_tabs: Vec::new(),
            dragging_tab: None,
            pending_drag: None,
            marquee: None,
            drop_state: None,
            drop_registered: false,
            px_w,
            px_h,
            dpi,
            last_error: None,
            status_flash: None,
            suppress_watch_until: None,
            startup_t0,
            init_ms,
            nav_t0: Some(startup_t0),
            last_dispatch_ms: 0.0,
            last_render_ms: 0.0,
            last_ram_mb: 0.0,
            first_window_logged: false,
            first_data_pending_paint: false,
            first_data_logged: false,
            status_utf16: Vec::new(),
            status_right_utf16: Vec::new(),
            shelf_open: false,
            shelf_items: Vec::new(),
            shelf_hover: ShelfHover::None,
            smooth_scroll_active: false,
            last_scroll_tick: Instant::now(),
            mouse_tracked: false,
            folder_views: std::collections::HashMap::new(),
            deferred_initial_dir_sizes: None,
        });

        // Harvest the t = 0 scan immediately if it already finished during window creation!
        state.on_scan_done();
        state.refresh_status_text();

        let ptr = Box::into_raw(state);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr as isize);

        let _ = ShowWindow(hwnd, if session.maximized { windows::Win32::UI::WindowsAndMessaging::SW_SHOWMAXIMIZED } else { SW_SHOW });
        let _ = UpdateWindow(hwnd);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    Ok(())
}

unsafe fn start_drag_safe(ptr: *mut AppState) {
    let payload = {
        let state = &mut *ptr;
        let t = state.tab();
        if t.is_zip {
            None
        } else {
            let idxs = t.sel.selected_indices(&t.listing.view);
            if idxs.is_empty() {
                None
            } else {
                let wide = build_hdrop_wide_from_listing(&t.dir_utf16, &t.listing, &idxs);
                Some((wide, idxs.len()))
            }
        }
    };

    let Some((wide_paths, item_count)) = payload else {
        return;
    };

    let t0 = Instant::now();
    let outcome = start_ole_file_drag(wide_paths);

    // Re-acquire state safely after DoDragDrop's nested Win32 modal loop exits
    let state = &mut *ptr;
    state.pending_drag = None;
    let cleared_drag = state.cancel_active_drags_inner(false);
    state.clear_hover_states();
    if cleared_drag {
        state.refresh_status_text();
        state.invalidate();
        let _ = UpdateWindow(state.hwnd);
    }
    state.last_ram_mb = working_set_mb();
    let ms = t0.elapsed().as_secs_f64() * 1000.0;

    match outcome {
        DragOutcome::Dropped(eff) => {
            if eff != DROPEFFECT_NONE {
                let kind = if (eff & DROPEFFECT_MOVE) != 0 {
                    "Move"
                } else if (eff & DROPEFFECT_COPY) != 0 {
                    "Copy"
                } else if (eff & DROPEFFECT_LINK) != 0 {
                    "Link"
                } else {
                    "Done"
                };
                println!(
                    "[dnd  ] Dragged {:>5} item(s) -> {:<6} ({:.0} ms) | RAM: {:>4.1} MB",
                    item_count, kind, ms, state.last_ram_mb
                );
                state.status_flash = Some(format!("Dragged {} item(s) ({})", item_count, kind));
                state.refresh(true);
                state.refresh_inactive_pane();
            }
        }
        DragOutcome::Cancelled => {
            println!(
                "[dnd  ] Drag cancelled ({} item(s), {:.0} ms) | RAM: {:>4.1} MB",
                item_count, ms, state.last_ram_mb
            );
        }
        DragOutcome::Error(hr) => {
            state.last_error = Some(format!("OLE drag failed (HRESULT 0x{:08X})", hr as u32));
            state.refresh_status_text();
            state.invalidate();
        }
    }
}

fn drive_letter_of(path: &Path) -> Option<u8> {
    let s = path.to_string_lossy();
    let b = s.as_bytes();
    if b.len() >= 2 && b[1] == b':' {
        Some(b[0].to_ascii_uppercase())
    } else {
        None
    }
}

fn decide_drop_effect(
    key_state: u32,
    allowed: u32,
    src_drive: Option<u8>,
    dest_dir: &Path,
) -> (u32, bool) {
    let want_move = if (key_state & MK_CONTROL) != 0 {
        false
    } else if (key_state & MK_SHIFT) != 0 {
        true
    } else {
        match (src_drive, drive_letter_of(dest_dir)) {
            (Some(s), Some(d)) => s == d,
            _ => false,
        }
    };

    if want_move && (allowed & DROPEFFECT_MOVE) != 0 {
        (DROPEFFECT_MOVE, true)
    } else if (allowed & DROPEFFECT_COPY) != 0 {
        (DROPEFFECT_COPY, false)
    } else if (allowed & DROPEFFECT_MOVE) != 0 {
        (DROPEFFECT_MOVE, true)
    } else {
        (DROPEFFECT_NONE, false)
    }
}

unsafe fn dnd_on_hover(
    hwnd_raw: *mut c_void,
    screen_x: i32,
    screen_y: i32,
    key_state: u32,
    allowed: u32,
    src_drive: Option<u8>,
) -> u32 {
    let ptr = GetWindowLongPtrW(HWND(hwnd_raw), GWLP_USERDATA) as *mut AppState;
    if ptr.is_null() {
        return DROPEFFECT_NONE;
    }
    let state = &mut *ptr;
    let mut pt = POINT {
        x: screen_x,
        y: screen_y,
    };
    ScreenToClient(hwnd_raw, &mut pt);
    let scale = state.dpi / 96.0;
    let x = pt.x as f32 / scale;
    let y = pt.y as f32 / scale;

    let (eff, new_state) = if let Some((highlight, dest_dir)) = state.resolve_drop_target(x, y) {
        if highlight == DropHighlight::Shelf {
            (
                DROPEFFECT_COPY,
                Some(DropState {
                    highlight,
                    dest_dir,
                    is_move: false,
                }),
            )
        } else {
            let (e, is_move) = decide_drop_effect(key_state, allowed, src_drive, &dest_dir);
            if e != DROPEFFECT_NONE {
                (
                    e,
                    Some(DropState {
                        highlight,
                        dest_dir,
                        is_move,
                    }),
                )
            } else {
                (DROPEFFECT_NONE, None)
            }
        }
    } else {
        (DROPEFFECT_NONE, None)
    };

    if state.drop_state != new_state {
        state.drop_state = new_state;
        state.refresh_status_text();
        state.invalidate();
    }
    eff
}

#[allow(clippy::too_many_arguments)]
unsafe fn paint_drop_shelf(
    dc: *mut c_void,
    gdi: &GdiRenderer,
    scale: f32,
    lay: &ShelfLayout,
    items: &[PathBuf],
    hover: ShelfHover,
    drop_active: bool,
    can_write: bool,
) {
    let bx1 = s_px(lay.bar.0, scale);
    let by1 = s_px(lay.bar.1, scale);
    let bx2 = s_px(lay.bar.2, scale);
    let by2 = s_px(lay.bar.3, scale);
    let r_pill = s_px(6.0, scale);

    fill_rect(
        dc,
        bx1,
        by1,
        bx2,
        by2,
        if drop_active { gdi.br_select } else { gdi.br_sidebar },
    );
    fill_rect(
        dc,
        bx1,
        by1,
        bx2,
        by1 + if drop_active { 2 } else { 1 },
        if drop_active { gdi.br_accent } else { gdi.br_border },
    );

    // Header badge
    let hx1 = s_px(lay.header.0, scale);
    let hy1 = s_px(lay.header.1, scale);
    let hx2 = s_px(lay.header.2, scale);
    let hy2 = s_px(lay.header.3, scale);
    draw_round_box(
        dc,
        hx1,
        hy1,
        hx2,
        hy2,
        r_pill,
        if items.is_empty() { gdi.br_surface } else { gdi.br_select },
        if drop_active || !items.is_empty() { gdi.pen_accent } else { gdi.pen_border },
    );
    SelectObject(dc, gdi.font_small);
    SetTextColor(dc, gdi.colors.text);
    let hdr_txt: Vec<u16> = format!("SHELF ({})", items.len()).encode_utf16().collect();
    draw_text(dc, &hdr_txt, hx1 + s_px(4.0, scale), hy1, hx2 - s_px(4.0, scale), hy2, DT_BASE | DT_CENTER);

    // Staged item chips or empty hint
    if items.is_empty() {
        let cl = s_px(lay.chips_area.0 + 4.0, scale);
        let ct = s_px(lay.chips_area.1, scale);
        let cr = s_px(lay.chips_area.2, scale);
        let cb = s_px(lay.chips_area.3, scale);
        SelectObject(dc, gdi.font_small);
        SetTextColor(dc, if drop_active { gdi.colors.text } else { gdi.colors.muted });
        let hint: Vec<u16> = if drop_active {
            "Release to stage files on Drop Shelf".encode_utf16().collect()
        } else {
            "Drop files here or press Ctrl+Shift+D to stage selected items".encode_utf16().collect()
        };
        draw_text(dc, &hint, cl, ct, cr, cb, DT_BASE | DT_LEFT);
    } else {
        SelectObject(dc, gdi.font_small);
        for (idx, rect, close_rect) in &lay.chips {
            let cx1 = s_px(rect.0, scale);
            let cy1 = s_px(rect.1, scale);
            let cx2 = s_px(rect.2, scale);
            let cy2 = s_px(rect.3, scale);
            let rx1 = s_px(close_rect.0, scale);
            let is_chip_hov = hover == ShelfHover::Chip(*idx);
            let is_rem_hov = hover == ShelfHover::ChipRemove(*idx);

            draw_round_box(
                dc,
                cx1,
                cy1,
                cx2,
                cy2,
                r_pill,
                if is_chip_hov || is_rem_hov { gdi.br_hover } else { gdi.br_input },
                if is_chip_hov { gdi.pen_accent } else { gdi.pen_border },
            );

            let label = items[*idx]
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| items[*idx].to_string_lossy().into_owned());
            let label_u16: Vec<u16> = label.encode_utf16().collect();
            SetTextColor(dc, gdi.colors.text);
            draw_text(
                dc,
                &label_u16,
                cx1 + s_px(8.0, scale),
                cy1,
                rx1 - s_px(2.0, scale),
                cy2,
                DT_BASE | DT_LEFT,
            );

            SetTextColor(dc, if is_rem_hov { gdi.colors.danger } else { gdi.colors.muted });
            let x_u16 = [0x00D7u16]; // multiplication sign
            draw_text(dc, &x_u16, rx1, cy1, cx2 - s_px(2.0, scale), cy2, DT_BASE | DT_CENTER);
        }

        if let Some(orect) = lay.overflow_rect {
            let ox1 = s_px(orect.0, scale);
            let oy1 = s_px(orect.1, scale);
            let ox2 = s_px(orect.2, scale);
            let oy2 = s_px(orect.3, scale);
            draw_round_box(dc, ox1, oy1, ox2, oy2, r_pill, gdi.br_surface, gdi.pen_border);
            SetTextColor(dc, gdi.colors.muted);
            let more_u16: Vec<u16> = format!("+{} more", lay.overflow_count).encode_utf16().collect();
            draw_text(dc, &more_u16, ox1 + 2, oy1, ox2 - 2, oy2, DT_BASE | DT_CENTER);
        }
    }

    // Action buttons
    let draw_btn = |rect: (f32, f32, f32, f32), label: &str, enabled: bool, hovered: bool, primary: bool| {
        let x1 = s_px(rect.0, scale);
        let y1 = s_px(rect.1, scale);
        let x2 = s_px(rect.2, scale);
        let y2 = s_px(rect.3, scale);
        let br = if !enabled {
            gdi.br_surface
        } else if hovered {
            gdi.br_hover
        } else if primary {
            gdi.br_select
        } else {
            gdi.br_input
        };
        let pen = if enabled && (hovered || primary) {
            gdi.pen_accent
        } else {
            gdi.pen_border
        };
        draw_round_box(dc, x1, y1, x2, y2, r_pill, br, pen);
        SetTextColor(dc, if enabled { gdi.colors.text } else { gdi.colors.muted });
        let u16s: Vec<u16> = label.encode_utf16().collect();
        draw_text(dc, &u16s, x1 + 2, y1, x2 - 2, y2, DT_BASE | DT_CENTER);
    };

    SelectObject(dc, gdi.font_small);
    draw_btn(lay.btn_copy, "Copy Here", can_write, hover == ShelfHover::CopyHere, true);
    draw_btn(lay.btn_move, "Move Here", can_write, hover == ShelfHover::MoveHere, false);
    draw_btn(lay.btn_zip, "ZIP Here", can_write, hover == ShelfHover::ZipHere, false);
    draw_btn(lay.btn_clear, "Clear", !items.is_empty(), hover == ShelfHover::Clear, false);
    draw_btn(lay.btn_close, "\u{00D7}", true, hover == ShelfHover::Close, false);
}

unsafe fn dnd_on_leave(hwnd_raw: *mut c_void) {
    let ptr = GetWindowLongPtrW(HWND(hwnd_raw), GWLP_USERDATA) as *mut AppState;
    if ptr.is_null() {
        return;
    }
    let state = &mut *ptr;
    if state.drop_state.take().is_some() {
        state.refresh_status_text();
        state.invalidate();
    }
}

unsafe fn dnd_on_drop(
    hwnd_raw: *mut c_void,
    screen_x: i32,
    screen_y: i32,
    key_state: u32,
    allowed: u32,
    src_drive: Option<u8>,
    paths: Vec<PathBuf>,
) -> u32 {
    let ptr = GetWindowLongPtrW(HWND(hwnd_raw), GWLP_USERDATA) as *mut AppState;
    if ptr.is_null() {
        return DROPEFFECT_NONE;
    }
    let state = &mut *ptr;
    state.drop_state = None;

    let mut pt = POINT {
        x: screen_x,
        y: screen_y,
    };
    ScreenToClient(hwnd_raw, &mut pt);
    let scale = state.dpi / 96.0;
    let x = pt.x as f32 / scale;
    let y = pt.y as f32 / scale;

    let Some((highlight, dest_dir)) = state.resolve_drop_target(x, y) else {
        state.refresh_status_text();
        state.invalidate();
        return DROPEFFECT_NONE;
    };

    if highlight == DropHighlight::Shelf {
        let added = state.shelf_add_paths(paths);
        state.status_flash = Some(if added > 0 {
            format!(
                "Added {} item(s) to Drop Shelf ({} staged)",
                added,
                state.shelf_items.len()
            )
        } else {
            format!("Already on Drop Shelf ({} staged)", state.shelf_items.len())
        });
        state.last_error = None;
        state.refresh_status_text();
        state.invalidate();
        return DROPEFFECT_COPY;
    }

    let (eff, is_move) = decide_drop_effect(key_state, allowed, src_drive, &dest_dir);
    if eff == DROPEFFECT_NONE {
        state.refresh_status_text();
        state.invalidate();
        return DROPEFFECT_NONE;
    }

    let dest_norm = norm_path(&dest_dir);
    let filtered: Vec<PathBuf> = paths
        .into_iter()
        .filter(|src| {
            let sn = norm_path(src);
            if sn == dest_norm {
                return false;
            }
            if is_move {
                if let Some(p) = src.parent() {
                    if norm_path(p) == dest_norm {
                        return false;
                    }
                }
            }
            true
        })
        .collect();

    if filtered.is_empty() {
        state.refresh_status_text();
        state.invalidate();
        return DROPEFFECT_NONE;
    }

    let count = filtered.len();
    let started = if is_move {
        state.ops.start_move_paths(filtered, dest_dir.clone())
    } else {
        state.ops.start_copy_paths(filtered, dest_dir.clone())
    };

    if started {
        println!(
            "[drop ] {} {:>5} item(s) -> {}",
            if is_move { "Move" } else { "Copy" },
            count,
            dest_dir.display()
        );
        state.status_flash = None;
        state.last_error = None;
        state.start_op_timer();
    } else {
        state.status_flash = Some("Another file operation is already running".into());
    }
    state.refresh_status_text();
    state.invalidate();

    // Return DROPEFFECT_NONE for async Move so external source apps don't double-delete files
    if is_move {
        DROPEFFECT_NONE
    } else {
        DROPEFFECT_COPY
    }
}

unsafe fn handle_chrome_lbutton_down(
    hwnd: HWND,
    state: &mut AppState,
    x: f32,
    y: f32,
) -> bool {
    // 1. Integrated Titlebar + Tab Strip clicks
    if y < TAB_BAR_H {
        match caption_btn_at(x, y, state.dip_w()) {
            ToolbarHover::WinMin => {
                let _ = ShowWindow(hwnd, SW_MINIMIZE);
                return true;
            }
            ToolbarHover::WinMax => {
                let cmd = if IsZoomed(hwnd.0) != 0 { SW_RESTORE } else { SW_MAXIMIZE };
                let _ = ShowWindow(hwnd, cmd);
                return true;
            }
            ToolbarHover::WinClose => {
                PostMessageW(hwnd.0, WM_CLOSE_MSG, 0, 0);
                return true;
            }
            _ => {}
        }
        let tw = state.tab_width();
        let plus_l = 8.0 + state.tabs.len() as f32 * (tw + 4.0);
        if x >= plus_l && x <= plus_l + 28.0 && x < state.dip_w() - CAPTION_AREA_W {
            state.pressed_toolbar = ToolbarHover::NewTab;
            let dir = state.tab().dir.clone();
            state.open_new_tab(dir);
            state.invalidate();
            return true;
        }
        if x >= 6.0 && x < state.dip_w() - CAPTION_AREA_W {
            let idx = ((x - 6.0) / (tw + 4.0)).floor() as usize;
            if idx < state.tabs.len() {
                let tab_right = 6.0 + idx as f32 * (tw + 4.0) + tw;
                if state.tabs.len() > 1 && x >= tab_right - 22.0 && x <= tab_right {
                    state.close_tab(idx);
                } else {
                    state.switch_tab(idx);
                    if state.tabs.len() > 1 {
                        state.dragging_tab = Some((idx, x, false));
                        SetCapture(hwnd.0);
                    }
                }
            }
        }
        return true;
    }

    // 2. Row 2 Instrument Bar + Row 3 Command Strip clicks
    let cmd_top = state.cmd_bar_top();
    let body_top = state.body_top();
    if y < body_top {
        if pt_in_rect(x, y, state.settings_btn_rect_dip()) {
            state.open_settings_window();
            return true;
        }
        if pt_in_rect(x, y, state.split_btn_rect_dip()) {
            state.pressed_toolbar = ToolbarHover::Split;
            state.toggle_split();
            state.invalidate();
            return true;
        }
        if pt_in_rect(x, y, state.preview_btn_rect_dip()) {
            state.pressed_toolbar = ToolbarHover::Preview;
            state.toggle_preview();
            return true;
        }
        if pt_in_rect(x, y, state.cmd_toggle_rect_dip()) {
            state.pressed_toolbar = ToolbarHover::CmdBarToggle;
            state.toggle_command_bar();
            return true;
        }
        if y < cmd_top {
            if (8.0..NAV_AREA_W - 4.0).contains(&x) {
                let bi = ((x - 8.0) / (NAV_BTN_W + 2.0)).floor() as usize;
                match bi {
                    0 => {
                        if state.tab().history_pos > 0 {
                            state.pressed_toolbar = ToolbarHover::NavBack;
                            state.go_back();
                            state.invalidate();
                        }
                    }
                    1 => {
                        let t = state.tab();
                        if t.history_pos + 1 < t.history.len() {
                            state.pressed_toolbar = ToolbarHover::NavFwd;
                            state.go_forward();
                            state.invalidate();
                        }
                    }
                    2 => {
                        if state.tab().dir.parent().map(|p| !p.as_os_str().is_empty()).unwrap_or(false) {
                            state.pressed_toolbar = ToolbarHover::NavUp;
                            state.go_parent();
                            state.invalidate();
                        }
                    }
                    3 => {
                        state.pressed_toolbar = ToolbarHover::NavRefresh;
                        state.refresh(true);
                        state.invalidate();
                    }
                    _ => {}
                }
                return true;
            }
            if pt_in_rect(x, y, state.pc_btn_rect_dip()) {
                state.pressed_toolbar = ToolbarHover::PcSearch;
                state.open_global_search();
                state.invalidate();
                return true;
            }
            let addr_rc = state.addr_rect_dip();
            if pt_in_rect(x, y, addr_rc) {
                if state.focus == FocusMode::List {
                    if let Some((_, _, px_x, px_y, parent_dir, _, active_child)) = state
                        .crumb_chev_hits
                        .iter()
                        .find(|(c1, c2, _, _, _, _, _)| x >= *c1 && x <= *c2)
                        .cloned()
                    {
                        state.open_breadcrumb_menu(
                            px_x,
                            px_y,
                            &parent_dir,
                            active_child.as_deref(),
                        );
                        return true;
                    }
                    if let Some(target) = state
                        .crumb_hits
                        .iter()
                        .find(|(c1, c2, _, _)| x >= *c1 && x <= *c2)
                        .map(|(_, _, p, _)| p.clone())
                    {
                        state.status_flash = None;
                        state.navigate(target, true);
                        return true;
                    }
                }
                state.begin_addr_edit();
                return true;
            }
            let filt_rc = state.filter_rect_dip();
            if pt_in_rect(x, y, filt_rc) {
                if !state.tab().filter.is_empty() && x >= filt_rc.2 - 22.0 {
                    state.tab_mut().filter.clear();
                    state.apply_filter();
                    state.focus = FocusMode::List;
                } else {
                    state.focus = FocusMode::FilterBox;
                }
                state.invalidate();
                return true;
            }
            return true;
        }

        // Row 3 Command Strip clicks
        if state.show_command_bar {
            let can_edit_dir = !state.tab().is_zip && !state.tab().is_recycle;
            let has_sel = !state.tab().listing.view.is_empty()
                && (state.tab().sel.count > 0 || state.tab().sel.cursor.is_some());
            if pt_in_rect(x, y, state.cmd_terminal_rect_dip()) {
                if can_edit_dir {
                    state.pressed_toolbar = ToolbarHover::CmdTerminal;
                    let target = state.tab().dir.clone();
                    state.open_terminal_at(&target);
                    state.invalidate();
                }
                return true;
            }
            for (id, rc) in state.cmd_left_rects_dip() {
                if pt_in_rect(x, y, rc) {
                    match id {
                        ToolbarHover::CmdNew if can_edit_dir => {
                            state.pressed_toolbar = id;
                            state.begin_new_folder();
                        }
                        ToolbarHover::CmdCut if can_edit_dir && has_sel => {
                            state.pressed_toolbar = id;
                            state.do_copy_or_cut(true);
                        }
                        ToolbarHover::CmdCopy if can_edit_dir && has_sel => {
                            state.pressed_toolbar = id;
                            state.do_copy_or_cut(false);
                        }
                        ToolbarHover::CmdPaste if can_edit_dir => {
                            state.pressed_toolbar = id;
                            state.do_paste();
                        }
                        ToolbarHover::CmdRename if can_edit_dir && has_sel => {
                            state.pressed_toolbar = id;
                            state.begin_inline_rename();
                        }
                        ToolbarHover::CmdDelete if !state.tab().is_zip && has_sel => {
                            state.pressed_toolbar = id;
                            if state.tab().is_recycle {
                                state.do_delete_recycle_selected();
                            } else if GetKeyState(VK_SHIFT.0 as i32) < 0 {
                                state.prompt_perm_delete();
                            } else {
                                state.do_recycle_delete();
                            }
                        }
                        ToolbarHover::CmdSort => {
                            state.pressed_toolbar = id;
                            if GetKeyState(VK_SHIFT.0 as i32) < 0 {
                                let cur = state.tab().sort_key;
                                state.toggle_sort(cur);
                            } else {
                                state.cycle_sort();
                            }
                        }
                        _ => {}
                    }
                    state.invalidate();
                    return true;
                }
            }
        }
        return true;
    }

    // 2b. Drop Shelf clicks
    if state.handle_shelf_click(x, y) {
        return true;
    }

    // 2.9 Sidebar scrollbar click/drag when sidebar overflows
    let pl_sb = state.pane_left();
    if pl_sb > 0.0
        && x >= pl_sb - 11.0
        && x < pl_sb
        && y >= state.body_top()
        && y < state.list_bottom()
    {
        if let Some((thumb_y, thumb_h)) = state.sidebar_thumb_metrics() {
            if y >= thumb_y && y <= thumb_y + thumb_h {
                state.sidebar_drag_offset_y = y - thumb_y;
            } else {
                let vp_h = state.sidebar_viewport_height();
                let track_span = (vp_h - thumb_h).max(1.0);
                let target_top = (y - state.body_top() - thumb_h * 0.5).clamp(0.0, track_span);
                let max_s = state.sidebar_max_scroll();
                state.sidebar_scroll_px = (target_top / track_span) * max_s;
                state.sidebar_drag_offset_y = thumb_h * 0.5;
            }
            state.dragging_sidebar_thumb = true;
            SetCapture(hwnd.0);
            state.invalidate();
            return true;
        }
    }

    // 3. Sidebar clicks
    if let Some(target) = state.sidebar_hit_test(x, y) {
        if let Some(p) = state.sidebar_path(target) {
            state.status_flash = None;
            state.navigate(p, true);
        }
        return true;
    }

    let Some(clicked_right) = state.pane_at_x(x) else {
        return true;
    };
    let (p_left, p_right) = state.pane_bounds_dip(clicked_right);
    let pane_hdr_top = state.pane_header_top();
    let list_top = state.list_top();
    let list_bot = state.list_bottom();

    // Right pane mini-bar [x] close button
    if state.is_split() && clicked_right && y >= body_top && y < state.recycle_bar_top() && x >= p_right - 24.0 {
        state.toggle_split();
        return true;
    }

    // Recycle Bin top action bar buttons
    if let Some((bar_r, b_rsel, b_rall, b_empty)) = state.recycle_bar_layout_dip() {
        if pt_in_rect(x, y, bar_r) {
            state.focus = FocusMode::List;
            if pt_in_rect(x, y, b_rsel) {
                state.pressed_toolbar = ToolbarHover::RecycleRestoreSel;
                state.do_restore_recycle_selected();
            } else if pt_in_rect(x, y, b_rall) {
                state.pressed_toolbar = ToolbarHover::RecycleRestoreAll;
                state.do_restore_all_recycle();
            } else if pt_in_rect(x, y, b_empty) {
                state.pressed_toolbar = ToolbarHover::RecycleEmpty;
                state.do_empty_recycle_bin();
            }
            state.invalidate();
            return true;
        }
    }

    // 4. Per-pane scrollbar
    if y >= list_top && y < list_bot && x >= p_right - SCROLLBAR_W - 6.0 {
        state.focus = FocusMode::List;
        state.status_flash = None;
        state.last_error = None;
        state.set_active_pane(clicked_right);
        if let Some((thumb_y, thumb_h)) = state.thumb_metrics() {
            if y >= thumb_y && y <= thumb_y + thumb_h {
                state.drag_offset_y = y - thumb_y;
            } else {
                state.drag_offset_y = thumb_h * 0.5;
                let track_span = (state.list_height() - thumb_h).max(1.0);
                let new_top = (y - state.drag_offset_y - list_top).clamp(0.0, track_span);
                let max_s = state.max_scroll();
                {
                    let v = (new_top / track_span) * max_s;
                    let t = state.tab_mut();
                    t.scroll_px = v;
                    t.scroll_target_px = v;
                }
                state.clamp_scroll();
            }
            state.dragging_thumb = true;
            state.dragging_pane_right = clicked_right;
            SetCapture(hwnd.0);
            state.invalidate();
        }
        return true;
    }

    // 5. Per-pane column headers (Name / Size / Modified)
    if y >= pane_hdr_top && y < list_top {
        state.focus = FocusMode::List;
        state.status_flash = None;
        state.last_error = None;
        state.set_active_pane(clicked_right);
        let (show_date, size_left, date_left, date_right, orig_col, _) = pane_columns_ext(
            p_left,
            p_right,
            state.col_name_w,
            state.col_size_w,
            state.col_date_w,
            state.tab().is_recycle,
        );
        let clicked_col = if let Some((orig_l, orig_r)) = orig_col.filter(|&(l, r)| x >= l && x <= r + 4.0) {
            let _ = (orig_l, orig_r);
            Some(SortKey::OriginalLocation)
        } else if show_date && x >= date_left && x <= date_right + 2.0 {
            Some(SortKey::Modified)
        } else if x >= size_left && x < date_left {
            Some(SortKey::Size)
        } else if x < size_left {
            Some(SortKey::Name)
        } else {
            None
        };
        if let Some(col) = clicked_col {
            state.pressed_header = Some((clicked_right, col));
            state.toggle_sort(col);
        }
        state.invalidate();
        return true;
    }

    false
}

unsafe fn open_context_menu_safe(
    hwnd: HWND,
    ptr: *mut AppState,
    client_x: i32,
    client_y: i32,
    on_background: bool,
) {
    let (
        dir,
        names,
        shift,
        ctrl,
        screen_pt,
        in_zip,
        in_recycle,
        recycle_has_items,
        sel_count,
        single_is_dir,
        single_is_zip,
        show_sb,
        active_theme,
        folder_target,
        can_pin,
        target_is_pinned,
    ) = {
        let state = &mut *ptr;
        let t = state.tab();
        let dir = t.dir.clone();
        let names = if on_background {
            Vec::new()
        } else {
            state.selected_names()
        };
        let mut single_is_dir = false;
        let mut single_is_zip = false;
        if !on_background && names.len() == 1 {
            if let Some(row) = t.sel.cursor {
                if let Some(&idx) = t.listing.view.get(row) {
                    single_is_dir = t.listing.is_dir(idx);
                    single_is_zip = !single_is_dir && is_archive_name_utf16(t.listing.name_of(idx));
                }
            }
        }
        let folder_target = if !t.is_zip && !t.is_recycle {
            if on_background {
                Some(dir.clone())
            } else if names.len() == 1 && single_is_dir {
                Some(dir.join(&names[0]))
            } else {
                None
            }
        } else {
            None
        };
        let target_is_pinned = folder_target
            .as_ref()
            .map(|p| state.config.is_pinned(p))
            .unwrap_or(false);
        let can_pin = folder_target
            .as_ref()
            .map(|p| !state.is_builtin_quick_path(p))
            .unwrap_or(false);

        let shift = GetKeyState(VK_SHIFT.0 as i32) < 0;
        let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
        let mut pt = POINT {
            x: client_x,
            y: client_y,
        };
        ClientToScreen(hwnd.0, &mut pt);
        (
            dir,
            names,
            shift,
            ctrl,
            pt,
            t.is_zip,
            t.is_recycle,
            t.listing.len() > 0,
            t.sel.count,
            single_is_dir,
            single_is_zip,
            state.show_sidebar,
            state.config.theme_name.clone(),
            folder_target,
            can_pin,
            target_is_pinned,
        )
    };

    let mut open_win_shell = shift && !in_zip && !in_recycle;
    if !open_win_shell {
        let t0 = Instant::now();
        let ctx = MenuContext {
            in_zip,
            in_recycle,
            recycle_has_items,
            on_background,
            sel_count,
            single_is_dir,
            single_is_zip,
            single_is_link: !in_zip
                && !on_background
                && names.len() == 1
                && (names[0].to_ascii_lowercase().ends_with(".lnk")
                    || std::fs::symlink_metadata(dir.join(&names[0]))
                        .map(|m| m.file_type().is_symlink())
                        .unwrap_or(false)),
            has_clipboard_files: clipboard_has_files(),
            show_sidebar: show_sb,
            can_open_terminal: folder_target.is_some(),
            can_open_explorer: !in_zip && !in_recycle && (on_background || sel_count == 1),
            can_pin,
            target_is_pinned,
            active_theme: &active_theme,
        };
        let action = show_fast_menu(hwnd, screen_pt.x, screen_pt.y, &ctx);
        let ram = working_set_mb();
        println!(
            "[menu]  Zero-COM popup   | RAM: {:>4.1} MB (popup open: {:.0} ms)",
            ram,
            t0.elapsed().as_secs_f64() * 1000.0
        );

        let state = &mut *ptr;
        state.last_ram_mb = ram;
        match action {
            FastMenuAction::None => return,
            FastMenuAction::Open => state.activate_cursor("menu"),
            FastMenuAction::OpenFileLocation => state.open_file_location(),
            FastMenuAction::Properties => state.open_properties(on_background),
            FastMenuAction::OpenInNewTab => {
                if let Some(first) = names.first() {
                    let next = dir.join(first);
                    state.open_new_tab(next);
                }
            }
            FastMenuAction::OpenTerminal => {
                if let Some(ref target) = folder_target {
                    state.open_terminal_at(target);
                }
            }
            FastMenuAction::OpenInExplorer => {
                let (target, select_item) = if !on_background && names.len() == 1 {
                    let p = dir.join(&names[0]);
                    (p, !single_is_dir)
                } else {
                    (dir.clone(), false)
                };
                if let Err(e) = crate::win_e_hook::open_in_windows_explorer(&target, select_item) {
                    eprintln!("[explorer] {e}");
                }
            }
            FastMenuAction::TogglePinQuickAccess => {
                if let Some(ref target) = folder_target {
                    state.toggle_pin_folder(target);
                }
            }
            FastMenuAction::ExtractZip => state.do_extract_zip(),
            FastMenuAction::CompressZip => state.do_compress_zip(false),
            FastMenuAction::CompressZipStore => state.do_compress_zip(true),
            FastMenuAction::Cut => state.do_copy_or_cut(true),
            FastMenuAction::Copy => state.do_copy_or_cut(false),
            FastMenuAction::CopyPath => state.do_copy_full_path(),
            FastMenuAction::ShelfAdd => state.shelf_add_selected(),
            FastMenuAction::ToggleShelf => state.toggle_shelf(),
            FastMenuAction::Paste => state.do_paste(),
            FastMenuAction::Rename => state.begin_inline_rename(),
            FastMenuAction::RecycleDelete => state.do_recycle_delete(),
            FastMenuAction::PermDelete => state.prompt_perm_delete(),
            FastMenuAction::RestoreRecycle => state.do_restore_recycle_selected(),
            FastMenuAction::EmptyRecycleBin => state.do_empty_recycle_bin(),
            FastMenuAction::NewFolder => state.begin_new_folder(),
            FastMenuAction::Refresh => {
                let cur_dir = state.tab().dir.clone();
                state.dir_sizes.invalidate_scope(&cur_dir);
                state.reload_sidebar();
                state.refresh(true);
            }
            FastMenuAction::ToggleSidebar => {
                state.show_sidebar = !state.show_sidebar;
                state.invalidate();
            }
            FastMenuAction::SetTheme(tname) => {
                state.apply_theme_preset(&tname, true);
                crate::conflict::set_theme(&state.config);
            }
            FastMenuAction::OpenSettings => state.open_settings_window(),
            FastMenuAction::OpenConfig => state.open_config_in_editor(),
            FastMenuAction::ReloadConfig => state.reload_config_file(),
            FastMenuAction::OpenWindowsMenu => open_win_shell = true,
        }
    }

    if open_win_shell && !in_zip {
        let action = show_context_menu(hwnd, screen_pt.x, screen_pt.y, &dir, &names, shift, ctrl);
        let state = &mut *ptr;
        state.last_ram_mb = working_set_mb();
        println!("[menu]  Windows shell    | RAM: {:>4.1} MB", state.last_ram_mb);
        state.apply_ctx_action(action);
    }
}

unsafe fn open_sidebar_context_menu_safe(
    hwnd: HWND,
    ptr: *mut AppState,
    client_x: i32,
    client_y: i32,
    target: SidebarTarget,
) {
    let (screen_pt, path, is_recycle, is_pinned, can_move_up, can_move_down) = {
        let state = &*ptr;
        let Some(path) = state.sidebar_path(target) else {
            return;
        };
        let is_recycle = crate::recycle::is_recycle_bin_path(&path);
        let is_pinned = match target {
            SidebarTarget::Quick(i) => state
                .sidebar
                .quick
                .get(i)
                .map(|q| q.is_pinned)
                .unwrap_or(false),
            SidebarTarget::Drive(_) => false,
        };
        let (can_move_up, can_move_down) = if is_pinned {
            state.config.pin_move_bounds(&path)
        } else {
            (false, false)
        };
        let mut pt = POINT {
            x: client_x,
            y: client_y,
        };
        ClientToScreen(hwnd.0, &mut pt);
        (pt, path, is_recycle, is_pinned, can_move_up, can_move_down)
    };

    let ctx = crate::menu::SidebarMenuContext {
        is_recycle,
        is_pinned,
        can_move_up,
        can_move_down,
    };
    let action = crate::menu::show_sidebar_menu(hwnd, screen_pt.x, screen_pt.y, &ctx);
    let state = &mut *ptr;
    match action {
        crate::menu::SidebarMenuAction::None => {}
        crate::menu::SidebarMenuAction::OpenInNewTab => state.open_new_tab(path),
        crate::menu::SidebarMenuAction::OpenTerminal => state.open_terminal_at(&path),
        crate::menu::SidebarMenuAction::MoveUp => state.move_pinned_folder(&path, -1),
        crate::menu::SidebarMenuAction::MoveDown => state.move_pinned_folder(&path, 1),
        crate::menu::SidebarMenuAction::Unpin => state.toggle_pin_folder(&path),
    }
}

unsafe extern "system" fn wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if matches!(
        msg,
        WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM | WM_MENUCHAR
    ) {
        if let Some(res) = handle_menu_msg(msg, wparam, lparam) {
            return res;
        }
    }

    if msg == WM_NCCALCSIZE && wparam.0 != 0 {
        let params = &mut *(lparam.0 as *mut NcCalcSizeParams);
        let dpi = GetDpiForWindow(hwnd).max(96);
        let pad = GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
        let fx = GetSystemMetricsForDpi(SM_CXFRAME, dpi) + pad;
        let fy = GetSystemMetricsForDpi(SM_CYFRAME, dpi) + pad;
        params.rgrc[0].left += fx;
        params.rgrc[0].right -= fx;
        params.rgrc[0].bottom -= fy;
        if IsZoomed(hwnd.0) != 0 {
            params.rgrc[0].top += fy;
        }
        return LRESULT(0);
    }

    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut AppState;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }

    if msg == WM_RBUTTONUP {
        let cx = (lparam.0 & 0xFFFF) as i16 as i32;
        let cy = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
        enum RClickHit {
            Tab(usize),
            Sidebar(SidebarTarget),
            List(bool),
        }
        let hit = {
            let state = &*ptr;
            let scale = state.dpi / 96.0;
            let x_dip = cx as f32 / scale;
            let y_dip = cy as f32 / scale;
            if y_dip < TAB_BAR_H && x_dip >= 6.0 {
                let tw = state.tab_width();
                let idx = ((x_dip - 6.0) / (tw + 4.0)).floor() as usize;
                if idx < state.tabs.len() {
                    Some(RClickHit::Tab(idx))
                } else {
                    None
                }
            } else if let Some(target) = state.sidebar_hit_test(x_dip, y_dip) {
                Some(RClickHit::Sidebar(target))
            } else {
                let list_top = state.list_top();
                let list_bot = state.list_bottom();
                if state.pane_at_x(x_dip).is_some() && y_dip >= list_top && y_dip < list_bot {
                    let row =
                        ((y_dip - list_top + state.tab().scroll_px) / live_row_h()).floor() as usize;
                    Some(RClickHit::List(row >= state.tab().listing.view.len()))
                } else {
                    None
                }
            }
        };
        match hit {
            Some(RClickHit::Tab(idx)) => {
                let clicked_id = (&(*ptr).tabs)[idx].id;
                let mut pt = POINT { x: cx, y: cy };
                ClientToScreen(hwnd.0, &mut pt);
                let can_reopen = !(*ptr).closed_tabs.is_empty();
                let action = crate::menu::show_tab_context_menu(
                    hwnd,
                    pt.x,
                    pt.y,
                    can_reopen,
                    (*ptr).tabs.len(),
                    idx,
                );
                let state = &mut *ptr;
                let live_idx = state.tabs.iter().position(|t| t.id == clicked_id);
                match action {
                    crate::menu::TabMenuAction::Duplicate => {
                        if let Some(idx) = live_idx {
                            let dir = state.tabs[idx].dir.clone();
                            state.open_new_tab(dir);
                        }
                    }
                    crate::menu::TabMenuAction::ReopenClosed => state.reopen_closed_tab(),
                    crate::menu::TabMenuAction::Close => {
                        if let Some(idx) = live_idx {
                            state.close_tab(idx);
                        }
                    }
                    crate::menu::TabMenuAction::CloseOther => {
                        if let Some(idx) = live_idx {
                            state.close_tabs_for_context(idx, false);
                        }
                    }
                    crate::menu::TabMenuAction::CloseRight => {
                        if let Some(idx) = live_idx {
                            state.close_tabs_for_context(idx, true);
                        }
                    }
                    crate::menu::TabMenuAction::None => {}
                }
            }
            Some(RClickHit::Sidebar(target)) => {
                open_sidebar_context_menu_safe(hwnd, ptr, cx, cy, target);
            }
            Some(RClickHit::List(on_background)) => {
                open_context_menu_safe(hwnd, ptr, cx, cy, on_background);
            }
            None => {}
        }
        return LRESULT(0);
    }

    if msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN {
        let vk = wparam.0 as u16;
        let shift = GetKeyState(VK_SHIFT.0 as i32) < 0;
        let trigger_menu = vk == VK_APPS.0 || (shift && vk == VK_F10.0);
        if trigger_menu {
            let popup_pos = {
                let state = &*ptr;
                if state.focus == FocusMode::List {
                    let row = state.tab().sel.cursor.unwrap_or(0);
                    let y_dip = (state.list_top() + (row as f32 * live_row_h()) - state.tab().scroll_px
                        + live_row_h() * 0.7)
                        .clamp(state.list_top() + 8.0, (state.list_bottom() - 8.0).max(state.list_top() + 8.0));
                    let on_bg = state.tab().listing.view.is_empty();
                    let (pl, _) = state.pane_bounds_dip(state.right_active && state.is_split());
                    Some((state.px(pl + 90.0), state.px(y_dip), on_bg))
                } else {
                    None
                }
            };
            if let Some((cx, cy, on_bg)) = popup_pos {
                open_context_menu_safe(hwnd, ptr, cx, cy, on_bg);
                return LRESULT(0);
            }
        }
    }

    if msg == WM_MOUSEMOVE {
        let trigger_drag = {
            let state = &mut *ptr;
            if let Some(pd) = state.pending_drag {
                if (wparam.0 as u32 & MK_LBUTTON) == 0 {
                    state.pending_drag = None;
                    false
                } else {
                    let scale = state.dpi / 96.0;
                    let x = (lparam.0 & 0xFFFF) as i16 as f32 / scale;
                    let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / scale;
                    if (x - pd.start_x).abs() >= 8.0 || (y - pd.start_y).abs() >= 8.0 {
                        state.pending_drag = None;
                        true
                    } else {
                        false
                    }
                }
            } else {
                false
            }
        };
        if trigger_drag {
            start_drag_safe(ptr);
            return LRESULT(0);
        }
    }

    let state = &mut *ptr;

    match msg {
        WM_ERASEBKGND => LRESULT(1),

        WM_NCHITTEST => {
            let mut pt = POINT {
                x: (lparam.0 & 0xFFFF) as i16 as i32,
                y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
            };
            ScreenToClient(hwnd.0, &mut pt);
            let w_px = state.px_w as i32;
            if pt.x >= 0 && pt.x < w_px && pt.y >= 0 {
                let zoomed = IsZoomed(hwnd.0) != 0;
                if !zoomed && pt.y < 5 {
                    if pt.x < 8 {
                        return LRESULT(13); // HTTOPLEFT
                    }
                    if pt.x >= w_px - 8 {
                        return LRESULT(14); // HTTOPRIGHT
                    }
                    return LRESULT(12); // HTTOP
                }
                let scale = state.dpi / 96.0;
                let x = pt.x as f32 / scale;
                let y = pt.y as f32 / scale;
                if y < TAB_BAR_H {
                    if caption_btn_at(x, y, state.dip_w()) != ToolbarHover::None {
                        return LRESULT(1); // HTCLIENT
                    }
                    let tw = state.tab_width();
                    let tabs_end = 8.0 + state.tabs.len() as f32 * (tw + 4.0) + 28.0;
                    if x >= 6.0 && x <= tabs_end {
                        return LRESULT(1); // HTCLIENT
                    }
                    return LRESULT(2); // HTCAPTION (drag / Aero Snap / dblclk maximize)
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }

        WM_APP_SCAN_DONE => {
            state.on_scan_done();
            LRESULT(0)
        }

        WM_APP_OP_DONE => {
            state.on_op_done();
            LRESULT(0)
        }

        WM_APP_DIR_CHANGED => {
            state.on_dir_changed_event();
            LRESULT(0)
        }

        WM_APP_ICON_READY => {
            state.on_icons_ready();
            LRESULT(0)
        }

        WM_APP_SEARCH_UPDATE => {
            state.on_search_update();
            LRESULT(0)
        }

        WM_APP_DIR_SIZE => {
            state.on_dir_size_ready();
            LRESULT(0)
        }

        WM_APP_SHELL_OPEN_DONE => {
            state.on_shell_open_done();
            LRESULT(0)
        }

        WM_APP_INIT_DND => {
            if let Some((tab_id, gen, dir_jobs)) = state.deferred_initial_dir_sizes.take() {
                if state.config.enable_mft_sizes {
                    state.dir_sizes.request_sizes(tab_id, gen, dir_jobs);
                }
            }
            if state.config.enable_mft_sizes {
                state.dir_sizes.prewarm_fixed_drives(Some(&state.tabs[state.active_tab].dir));
            }
            if !state.drop_registered {
                let cbs = DropCallbacks {
                    on_hover: dnd_on_hover,
                    on_leave: dnd_on_leave,
                    on_drop: dnd_on_drop,
                };
                match register_drop_target(hwnd.0, cbs) {
                    Ok(()) => {
                        state.drop_registered = true;
                        println!(
                            "[dnd  ] OLE DropTarget registered | RAM: {:>4.1} MB",
                            working_set_mb()
                        );
                    }
                    Err(hr) => {
                        println!("[dnd  ] RegisterDragDrop failed (0x{:08X})", hr as u32);
                    }
                }
            }
            // MFT index now builds lazily on Ctrl+F and auto-evicts after 5 min idle
            LRESULT(0)
        }

        WM_TIMER => {
            if wparam.0 == OP_TIMER_ID {
                state.refresh_status_text();
                state.invalidate();
            } else if wparam.0 == SEARCH_IDLE_TIMER_ID {
                if state.focus != FocusMode::GlobalSearch {
                    KillTimer(hwnd.0, SEARCH_IDLE_TIMER_ID);
                    if state.search_index_started {
                        state.search_index_started = false;
                        state.search_state = SearchUpdate::default();
                        state.search.evict_index();
                    }
                }
            } else if wparam.0 == MARQUEE_TIMER_ID {
                if state.marquee.is_some() {
                    if GetKeyState(0x01) >= 0 || GetKeyState(0x02) < 0 {
                        state.cancel_active_drags();
                    } else {
                        state.update_marquee(true);
                    }
                } else {
                    KillTimer(hwnd.0, MARQUEE_TIMER_ID);
                }
            } else if wparam.0 == SMOOTH_SCROLL_TIMER_ID {
                state.tick_smooth_scroll();
            }
            LRESULT(0)
        }

        WM_MOUSELEAVE => {
            state.mouse_tracked = false;
            state.clear_hover_states();
            LRESULT(0)
        }

        WM_CANCELMODE | WM_KILLFOCUS => {
            state.cancel_active_drags();
            state.clear_hover_states();
            LRESULT(0)
        }

        WM_CAPTURECHANGED => {
            state.cancel_active_drags_inner(false);
            state.clear_hover_states();
            LRESULT(0)
        }

        WM_GETMINMAXINFO => {
            if lparam.0 != 0 {
                let mmi = &mut *(lparam.0 as *mut MinMaxInfo);
                let scale = (state.dpi / 96.0).max(1.0);
                mmi.pt_min_track_size.x = (480.0 * scale).round() as i32;
                mmi.pt_min_track_size.y = (300.0 * scale).round() as i32;
            }
            LRESULT(0)
        }

        WM_SIZE => {
            state.px_w = (lparam.0 & 0xFFFF) as u32;
            state.px_h = ((lparam.0 >> 16) & 0xFFFF) as u32;
            state.dpi = GetDpiForWindow(hwnd).max(96) as f32;
            state.clamp_scroll();
            state.invalidate();
            LRESULT(0)
        }

        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            state.paint(hdc.0);
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }

        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) as u16) as i16;
            let notches = delta as f32 / 120.0;
            if state.quick_look {
                let step = if notches > 0.0 { -3isize } else { 3isize };
                state.scroll_preview(step);
                return LRESULT(0);
            }
            if state.preview_pane_w() > 0.0 {
                let sx = (lparam.0 & 0xFFFF) as i16 as i32;
                let cx = crate::preview::screen_x_to_client_x(hwnd.0, sx);
                let pr_px = (state.pane_right() * (state.dpi / 96.0)).round() as i32;
                if cx >= pr_px {
                    let step = if notches > 0.0 { -3isize } else { 3isize };
                    state.scroll_preview(step);
                    return LRESULT(0);
                }
            }
            if state.focus == FocusMode::GlobalSearch {
                let vis = state.search_visible_rows();
                let max_sc = state.search_state.hits.len().saturating_sub(vis);
                let step = if notches > 0.0 { -3isize } else { 3isize };
                state.search_scroll =
                    (state.search_scroll as isize + step).clamp(0, max_sc as isize) as usize;
                state.invalidate();
                return LRESULT(0);
            }
            let mut pt = POINT {
                x: (lparam.0 & 0xFFFF) as i16 as i32,
                y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
            };
            ScreenToClient(hwnd.0, &mut pt);
            let scale_w = state.dpi / 96.0;
            let x_dip = pt.x as f32 / scale_w;
            let y_dip = pt.y as f32 / scale_w;
            if state.pane_left() > 0.0
                && x_dip >= 0.0
                && x_dip < state.pane_left()
                && y_dip >= state.body_top()
                && y_dip < state.list_bottom()
            {
                let max_sb = state.sidebar_max_scroll();
                if max_sb > 0.0 {
                    state.sidebar_scroll_px =
                        (state.sidebar_scroll_px - notches * 42.0).clamp(0.0, max_sb);
                    state.hovered_sidebar = state.sidebar_hit_test(x_dip, y_dip);
                    state.invalidate();
                }
                return LRESULT(0);
            }
            if let Some(is_r) = state.pane_at_x(x_dip) {
                state.mouse_in_right = is_r;
            }

            let step_px = notches * live_row_h() * 3.0;
            if state.is_split() && state.mouse_in_right {
                if let Some(rt) = &mut state.right_tab {
                    rt.scroll_target_px -= step_px;
                }
            } else if state.is_split() && !state.mouse_in_right {
                state.tabs[state.active_tab].scroll_target_px -= step_px;
            } else {
                state.tab_mut().scroll_target_px -= step_px;
            }
            state.clamp_scroll();
            state.start_smooth_scroll();
            state.tick_smooth_scroll();
            LRESULT(0)
        }

        WM_MOUSEMOVE => {
            state.arm_mouse_leave();
            let scale = state.dpi / 96.0;
            let x = (lparam.0 & 0xFFFF) as i16 as f32 / scale;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / scale;
            if state.dragging_splitter == 1 {
                let max_w = (state.dip_w() * 0.45).clamp(140.0, 420.0);
                state.sidebar_w = x.clamp(140.0, max_w).round();
                state.invalidate();
                return LRESULT(0);
            } else if state.dragging_splitter == 2 {
                let pl = state.pane_left();
                let avail = (state.pane_right() - pl).max(1.0);
                state.split_ratio = ((x - pl) / avail).clamp(0.20, 0.80);
                state.invalidate();
                return LRESULT(0);
            } else if state.dragging_splitter == 3 {
                let max_pw = ((state.dip_w() - state.pane_left()) * 0.48).clamp(180.0, 520.0);
                state.preview_w = (state.dip_w() - x).clamp(180.0, max_pw).round();
                state.invalidate();
                return LRESULT(0);
            } else if state.dragging_splitter >= 4 && state.dragging_splitter <= 7 {
                let pl = state.pane_left();
                let pr = state.pane_right();
                let (p_left, p_right) = if state.is_split() {
                    let mid = (pl + (pr - pl) * state.split_ratio).floor();
                    if x < mid { (pl, mid - 1.0) } else { (mid + 1.0, pr) }
                } else {
                    (pl, pr)
                };
                let pane_inner_right = (p_right - SCROLLBAR_W - 6.0).max(p_left + 120.0);
                let avail = (pane_inner_right - p_left).max(120.0);
                let show_date = avail >= 340.0;
                let is_rec = state.tab().is_recycle;
                let orig_res = if is_rec && show_date && avail >= 460.0 {
                    state.col_orig_w
                } else {
                    0.0
                };
                if state.dragging_splitter == 4 {
                    let max_name = (avail - state.col_size_w - if show_date { state.col_date_w } else { 0.0 } - orig_res).max(110.0);
                    let w = (x - p_left).clamp(110.0, max_name).round();
                    state.col_name_w = w;
                    LIVE_NAME_COL_W.store(w as i32, std::sync::atomic::Ordering::Relaxed);
                } else if state.dragging_splitter == 5 {
                    let (_, size_left, _, _, _, _) = pane_columns_ext(
                        p_left,
                        p_right,
                        state.col_name_w,
                        state.col_size_w,
                        state.col_date_w,
                        is_rec,
                    );
                    let max_size = (pane_inner_right - size_left - if show_date { state.col_date_w } else { 0.0 } - orig_res).clamp(64.0, 240.0);
                    let w = (x - size_left).clamp(64.0, max_size).round();
                    state.col_size_w = w;
                    LIVE_SIZE_COL_W.store(w as i32, std::sync::atomic::Ordering::Relaxed);
                } else if state.dragging_splitter == 6 && show_date {
                    let (_, _, date_left, _, _, _) = pane_columns_ext(
                        p_left,
                        p_right,
                        state.col_name_w,
                        state.col_size_w,
                        state.col_date_w,
                        is_rec,
                    );
                    let max_date = (pane_inner_right - date_left - orig_res).clamp(96.0, 260.0);
                    let w = (x - date_left).clamp(96.0, max_date).round();
                    state.col_date_w = w;
                    LIVE_DATE_COL_W.store(w as i32, std::sync::atomic::Ordering::Relaxed);
                } else if state.dragging_splitter == 7 && show_date && is_rec {
                    let (_, _, _, date_right, _, _) = pane_columns_ext(
                        p_left,
                        p_right,
                        state.col_name_w,
                        state.col_size_w,
                        state.col_date_w,
                        true,
                    );
                    let max_orig = (pane_inner_right - date_right).clamp(100.0, 520.0);
                    let w = (x - date_right).clamp(100.0, max_orig).round();
                    state.col_orig_w = w;
                    LIVE_ORIG_COL_W.store(w as i32, std::sync::atomic::Ordering::Relaxed);
                }
                state.invalidate();
                return LRESULT(0);
            }
            if state.marquee.is_some() {
                if (wparam.0 as u32 & MK_LBUTTON) == 0 || (wparam.0 as u32 & 0x0002) != 0 {
                    state.cancel_active_drags();
                } else {
                    let pane_right = state.marquee.as_ref().unwrap().pane_right;
                    let (p_left, p_right) = state.pane_bounds_dip(pane_right);
                    let max_x_dip = (p_right - SCROLLBAR_W - 6.0).max(p_left);
                    if let Some(mq) = state.marquee.as_mut() {
                        mq.cur_x = x.clamp(p_left, max_x_dip);
                        mq.cur_y = y;
                    }
                    state.update_marquee(false);
                }
                return LRESULT(0);
            }
            state.hover_splitter = if state.focus == FocusMode::GlobalSearch {
                0
            } else {
                state.splitter_hit(x, y)
            };
            let list_top = state.list_top();
            let list_bot = state.list_bottom();

            if state.focus == FocusMode::GlobalSearch {
                let card = state.search_card_rect_dip();
                let list_top_s = card.1 + 76.0;
                let footer_s = card.3 - 24.0;
                let new_hov = if x >= card.0 && x <= card.2 && y >= list_top_s && y < footer_s {
                    let slot = ((y - list_top_s) / SEARCH_ROW_H).floor() as usize;
                    let idx = state.search_scroll + slot;
                    if idx < state.search_state.hits.len() {
                        Some(idx)
                    } else {
                        None
                    }
                } else {
                    None
                };
                if new_hov != state.search_hovered {
                    state.search_hovered = new_hov;
                    state.invalidate();
                }
                return LRESULT(0);
            }

            if let Some((mut drag_idx, start_x, mut moved)) = state.dragging_tab {
                if (wparam.0 as u32 & MK_LBUTTON) == 0 {
                    state.dragging_tab = None;
                    ReleaseCapture();
                    state.invalidate();
                } else {
                    if !moved && (x - start_x).abs() >= 6.0 {
                        moved = true;
                    }
                    if moved && state.tabs.len() > 1 {
                        let tw = state.tab_width();
                        let raw_slot = ((x - 6.0) / (tw + 4.0)).floor() as isize;
                        let target_idx = raw_slot.clamp(0, (state.tabs.len() - 1) as isize) as usize;
                        if target_idx != drag_idx {
                            let moved_tab = state.tabs.remove(drag_idx);
                            state.tabs.insert(target_idx, moved_tab);
                            if state.active_tab == drag_idx {
                                state.active_tab = target_idx;
                            } else if drag_idx < state.active_tab && target_idx >= state.active_tab {
                                state.active_tab -= 1;
                            } else if drag_idx > state.active_tab && target_idx <= state.active_tab {
                                state.active_tab += 1;
                            }
                            drag_idx = target_idx;
                        }
                    }
                    state.dragging_tab = Some((drag_idx, start_x, moved));
                    state.hovered_tab = Some(drag_idx);
                    state.invalidate();
                }
                return LRESULT(0);
            }
            if state.dragging_sidebar_thumb {
                if (wparam.0 as u32 & MK_LBUTTON) == 0 {
                    state.dragging_sidebar_thumb = false;
                    ReleaseCapture();
                    state.invalidate();
                } else if let Some((_, thumb_h)) = state.sidebar_thumb_metrics() {
                    let track_span = (state.sidebar_viewport_height() - thumb_h).max(1.0);
                    let new_top = (y - state.sidebar_drag_offset_y - state.body_top()).clamp(0.0, track_span);
                    let max_s = state.sidebar_max_scroll();
                    state.sidebar_scroll_px = (new_top / track_span) * max_s;
                    state.invalidate();
                }
                return LRESULT(0);
            }
            if state.dragging_thumb {
                let target_tab = if state.dragging_pane_right {
                    state.right_tab.as_ref().unwrap_or(&state.tabs[state.active_tab])
                } else {
                    &state.tabs[state.active_tab]
                };
                if let Some((_, thumb_h)) = state.thumb_metrics_for(target_tab) {
                    let track_span = (state.list_height() - thumb_h).max(1.0);
                    let new_top = (y - state.drag_offset_y - list_top).clamp(0.0, track_span);
                    let max_s = state.max_scroll_for(target_tab);
                    let new_scroll = (new_top / track_span) * max_s;
                    if state.dragging_pane_right {
                        if let Some(rt) = &mut state.right_tab {
                            rt.scroll_px = new_scroll; rt.scroll_target_px = new_scroll;
                        }
                    } else {
                        state.tabs[state.active_tab].scroll_px = new_scroll; state.tabs[state.active_tab].scroll_target_px = new_scroll;
                    }
                    state.clamp_scroll();
                    state.invalidate();
                }
                return LRESULT(0);
            }

            let mut new_tb_hov = ToolbarHover::None;
            let new_tab_hov = if y < TAB_BAR_H {
                let cap_hov = caption_btn_at(x, y, state.dip_w());
                if cap_hov != ToolbarHover::None {
                    new_tb_hov = cap_hov;
                    None
                } else {
                    let tw = state.tab_width();
                    let plus_l = 8.0 + state.tabs.len() as f32 * (tw + 4.0);
                    if x >= plus_l && x <= plus_l + 28.0 && x < state.dip_w() - CAPTION_AREA_W {
                        new_tb_hov = ToolbarHover::NewTab;
                        None
                    } else if x >= 6.0 && x < state.dip_w() - CAPTION_AREA_W {
                        let idx = ((x - 6.0) / (tw + 4.0)).floor() as usize;
                        if idx < state.tabs.len() {
                            let tab_right = 6.0 + idx as f32 * (tw + 4.0) + tw;
                            if state.tabs.len() > 1 && x >= tab_right - 22.0 && x <= tab_right {
                                new_tb_hov = ToolbarHover::TabClose(idx);
                            }
                            Some(idx)
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                }
            } else {
                None
            };

            let cmd_top = state.cmd_bar_top();
            let body_top = state.body_top();
            if y >= TAB_BAR_H && y < body_top {
                if pt_in_rect(x, y, state.settings_btn_rect_dip()) {
                    new_tb_hov = ToolbarHover::Settings;
                } else if pt_in_rect(x, y, state.split_btn_rect_dip()) {
                    new_tb_hov = ToolbarHover::Split;
                } else if pt_in_rect(x, y, state.preview_btn_rect_dip()) {
                    new_tb_hov = ToolbarHover::Preview;
                } else if pt_in_rect(x, y, state.cmd_toggle_rect_dip()) {
                    new_tb_hov = ToolbarHover::CmdBarToggle;
                } else if y < cmd_top {
                    if (8.0..NAV_AREA_W - 4.0).contains(&x) {
                        let bi = ((x - 8.0) / (NAV_BTN_W + 2.0)).floor() as usize;
                        new_tb_hov = match bi {
                            0 => ToolbarHover::NavBack,
                            1 => ToolbarHover::NavFwd,
                            2 => ToolbarHover::NavUp,
                            3 => ToolbarHover::NavRefresh,
                            _ => ToolbarHover::None,
                        };
                    } else if pt_in_rect(x, y, state.pc_btn_rect_dip()) {
                        new_tb_hov = ToolbarHover::PcSearch;
                    } else if pt_in_rect(x, y, state.addr_rect_dip())
                        && state.focus == FocusMode::List
                    {
                        if let Some((_, _, _, _, _, idx, _)) = state
                            .crumb_chev_hits
                            .iter()
                            .find(|(c1, c2, _, _, _, _, _)| x >= *c1 && x <= *c2)
                        {
                            new_tb_hov = ToolbarHover::BreadcrumbChevron(*idx);
                        } else if let Some((_, _, _, idx)) = state
                            .crumb_hits
                            .iter()
                            .find(|(c1, c2, _, _)| x >= *c1 && x <= *c2)
                        {
                            new_tb_hov = ToolbarHover::Breadcrumb(*idx);
                        }
                    }
                } else if state.show_command_bar {
                    if pt_in_rect(x, y, state.cmd_terminal_rect_dip()) {
                        new_tb_hov = ToolbarHover::CmdTerminal;
                    } else {
                        for (id, rc) in state.cmd_left_rects_dip() {
                            if pt_in_rect(x, y, rc) {
                                new_tb_hov = id;
                                break;
                            }
                        }
                    }
                }
            }

            let new_sb_hov = state.sidebar_hit_test(x, y);
            let pane_opt = state.pane_at_x(x);
            if let Some(is_r) = pane_opt {
                state.mouse_in_right = is_r;
            }

            if let Some((bar_r, b_rsel, b_rall, b_empty)) = state.recycle_bar_layout_dip() {
                if pt_in_rect(x, y, bar_r) {
                    if pt_in_rect(x, y, b_rsel) {
                        new_tb_hov = ToolbarHover::RecycleRestoreSel;
                    } else if pt_in_rect(x, y, b_rall) {
                        new_tb_hov = ToolbarHover::RecycleRestoreAll;
                    } else if pt_in_rect(x, y, b_empty) {
                        new_tb_hov = ToolbarHover::RecycleEmpty;
                    }
                }
            }

            let pane_hdr_top = state.pane_header_top();
            let mut new_hdr_hov: Option<(bool, SortKey)> = None;
            let (new_row_hov, new_pane_r) = if let Some(is_r) = pane_opt {
                let (hp_left, hp_right) = state.pane_bounds_dip(is_r);
                let hp_is_rec = if is_r {
                    state.right_tab.as_ref().is_some_and(|t| t.is_recycle)
                } else {
                    state.tab().is_recycle
                };
                let (show_date, size_left, date_left, date_right, orig_col, table_right) = pane_columns_ext(
                    hp_left,
                    hp_right,
                    state.col_name_w,
                    state.col_size_w,
                    state.col_date_w,
                    hp_is_rec,
                );
                if state.hover_splitter == 0 && y >= pane_hdr_top && y < list_top {
                    if orig_col.is_some_and(|(l, r)| x >= l && x <= r + 4.0) {
                        new_hdr_hov = Some((is_r, SortKey::OriginalLocation));
                    } else if show_date && x >= date_left && x <= date_right + 2.0 {
                        new_hdr_hov = Some((is_r, SortKey::Modified));
                    } else if x >= size_left && x < date_left {
                        new_hdr_hov = Some((is_r, SortKey::Size));
                    } else if x < size_left {
                        new_hdr_hov = Some((is_r, SortKey::Name));
                    }
                }
                if y >= list_top && y < list_bot && x <= table_right + 4.0 {
                    let t = if is_r {
                        state.right_tab.as_ref().unwrap_or(&state.tabs[state.active_tab])
                    } else {
                        &state.tabs[state.active_tab]
                    };
                    let row = ((y - list_top + t.scroll_px) / live_row_h()).floor() as usize;
                    if row < t.listing.view.len() {
                        (Some(row), is_r)
                    } else {
                        (None, is_r)
                    }
                } else {
                    (None, is_r)
                }
            } else {
                (None, false)
            };

            let mut pressed_cleared = false;
            if (wparam.0 as u32 & MK_LBUTTON) == 0 {
                if state.pressed_toolbar != ToolbarHover::None {
                    state.pressed_toolbar = ToolbarHover::None;
                    pressed_cleared = true;
                }
                if state.pressed_header.is_some() {
                    state.pressed_header = None;
                    pressed_cleared = true;
                }
            }

            let new_shelf_hov = state.shelf_hit_test(x, y);
            if new_row_hov != state.hovered_row
                || new_pane_r != state.hovered_pane_right
                || new_tab_hov != state.hovered_tab
                || new_sb_hov != state.hovered_sidebar
                || new_tb_hov != state.hovered_toolbar
                || new_hdr_hov != state.hovered_header
                || new_shelf_hov != state.shelf_hover
                || pressed_cleared
            {
                state.hovered_row = new_row_hov;
                state.hovered_pane_right = new_pane_r;
                state.hovered_tab = new_tab_hov;
                state.hovered_sidebar = new_sb_hov;
                state.hovered_toolbar = new_tb_hov;
                state.hovered_header = new_hdr_hov;
                state.shelf_hover = new_shelf_hov;
                state.invalidate();
            }
            LRESULT(0)
        }

        WM_MBUTTONUP => {
            let scale = state.dpi / 96.0;
            let x = (lparam.0 & 0xFFFF) as i16 as f32 / scale;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / scale;

            // Middle-click tab -> close tab
            if y < TAB_BAR_H && x >= 6.0 {
                let tw = state.tab_width();
                let idx = ((x - 6.0) / (tw + 4.0)).floor() as usize;
                if idx < state.tabs.len() {
                    state.close_tab(idx);
                }
                return LRESULT(0);
            }

            // Middle-click sidebar item -> open in new tab
            if let Some(target) = state.sidebar_hit_test(x, y) {
                if let Some(p) = state.sidebar_path(target) {
                    state.open_new_tab(p);
                }
                return LRESULT(0);
            }

            // Middle-click folder row -> open folder in new tab
            let list_top = state.list_top();
            let list_bot = state.list_bottom();
            if let Some(is_r) = state.pane_at_x(x) {
                let (mp_left, mp_right) = state.pane_bounds_dip(is_r);
                let mp_is_rec = if is_r {
                    state.right_tab.as_ref().is_some_and(|t| t.is_recycle)
                } else {
                    state.tab().is_recycle
                };
                let (_, _, _, _, _, table_right) = pane_columns_ext(
                    mp_left,
                    mp_right,
                    state.col_name_w,
                    state.col_size_w,
                    state.col_date_w,
                    mp_is_rec,
                );
                if y >= list_top && y < list_bot && x <= table_right + 4.0 {
                    let t = if is_r {
                        state.right_tab.as_ref().unwrap_or(&state.tabs[state.active_tab])
                    } else {
                        &state.tabs[state.active_tab]
                    };
                    let row = ((y - list_top + t.scroll_px) / live_row_h()).floor() as usize;
                    if let Some(&idx) = t.listing.view.get(row) {
                        if t.listing.is_dir(idx)
                            || (!t.is_zip && is_archive_name_utf16(t.listing.name_of(idx)))
                        {
                            let name = String::from_utf16_lossy(t.listing.name_of(idx));
                            let full = t.dir.join(name);
                            state.open_new_tab(full);
                        }
                    }
                }
            }
            LRESULT(0)
        }

        WM_RBUTTONDOWN => {
            if state.cancel_active_drags() {
                return LRESULT(0);
            }
            let scale = state.dpi / 96.0;
            let x = (lparam.0 & 0xFFFF) as i16 as f32 / scale;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / scale;
            let list_top = state.list_top();
            let list_bot = state.list_bottom();
            state.focus = FocusMode::List;
            state.status_flash = None;
            state.last_error = None;
            if let Some(is_r) = state.pane_at_x(x) {
                state.set_active_pane(is_r);
                let (rp_left, rp_right) = state.pane_bounds_dip(is_r);
                let (_, _, _, _, _, table_right) = pane_columns_ext(
                    rp_left,
                    rp_right,
                    state.col_name_w,
                    state.col_size_w,
                    state.col_date_w,
                    state.tab().is_recycle,
                );
                if y >= list_top && y < list_bot && x <= table_right + 4.0 {
                    let row = ((y - list_top + state.tab().scroll_px) / live_row_h()).floor() as usize;
                    let t = state.tab_mut();
                    if row < t.listing.view.len() {
                        let idx = t.listing.view[row];
                        if !t.sel.contains(idx) {
                            t.sel.select_only(row, &t.listing.view);
                        } else {
                            t.sel.cursor = Some(row);
                        }
                        state.refresh_status_text();
                        state.invalidate();
                        let _ = UpdateWindow(hwnd);
                    }
                }
            }
            LRESULT(0)
        }

        WM_LBUTTONUP => {
            let mut cleared_press = false;
            if state.pressed_toolbar != ToolbarHover::None {
                state.pressed_toolbar = ToolbarHover::None;
                cleared_press = true;
            }
            if state.pressed_header.is_some() {
                state.pressed_header = None;
                cleared_press = true;
            }
            if cleared_press {
                state.invalidate();
            }
            if state.dragging_splitter != 0 {
                state.dragging_splitter = 0;
                ReleaseCapture();
                state.invalidate();
                return LRESULT(0);
            }
            if state.marquee.take().is_some() {
                KillTimer(hwnd.0, MARQUEE_TIMER_ID);
                ReleaseCapture();
                state.invalidate();
                return LRESULT(0);
            }
            if state.dragging_tab.take().is_some() {
                ReleaseCapture();
                state.invalidate();
                return LRESULT(0);
            }
            if state.dragging_sidebar_thumb {
                state.dragging_sidebar_thumb = false;
                ReleaseCapture();
                state.invalidate();
            }
            if state.dragging_thumb {
                state.dragging_thumb = false;
                ReleaseCapture();
                state.invalidate();
            }
            if let Some(pd) = state.pending_drag.take() {
                if pd.collapse_on_up {
                    state.set_active_pane(pd.pane_right);
                    let t = state.tab_mut();
                    if pd.row < t.listing.view.len() {
                        t.sel.select_only(pd.row, &t.listing.view);
                    }
                    state.refresh_status_text();
                    state.invalidate();
                }
            }
            LRESULT(0)
        }

        WM_LBUTTONDOWN => {
            let scale = state.dpi / 96.0;
            let x = (lparam.0 & 0xFFFF) as i16 as f32 / scale;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / scale;

            if state.focus != FocusMode::GlobalSearch {
                let hit = state.splitter_hit(x, y);
                if hit != 0 {
                    state.dragging_splitter = hit;
                    let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetCapture(hwnd);
                    return LRESULT(0);
                }
            }

            if state.focus == FocusMode::GlobalSearch {
                let card = state.search_card_rect_dip();
                if !pt_in_rect(x, y, card) {
                    state.focus = FocusMode::List;
                    state.invalidate();
                    return LRESULT(0);
                }
                let list_top_s = card.1 + 76.0;
                let footer_s = card.3 - 24.0;
                if y >= list_top_s && y < footer_s {
                    let slot = ((y - list_top_s) / SEARCH_ROW_H).floor() as usize;
                    let idx = state.search_scroll + slot;
                    if idx < state.search_state.hits.len() {
                        state.search_cursor = idx;
                        state.invalidate();
                    }
                }
                return LRESULT(0);
            }

            if handle_chrome_lbutton_down(hwnd, state, x, y) {
                return LRESULT(0);
            }

            state.focus = FocusMode::List;
            state.status_flash = None;
            state.last_error = None;

            let Some(clicked_right) = state.pane_at_x(x) else {
                return LRESULT(0);
            };
            let (p_left, p_right) = state.pane_bounds_dip(clicked_right);
            let list_top = state.list_top();
            let list_bot = state.list_bottom();

            state.set_active_pane(clicked_right);

            if y >= list_top && y < list_bot {
                let row = ((y - list_top + state.tab().scroll_px) / live_row_h()).floor() as usize;
                let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
                let shift = GetKeyState(VK_SHIFT.0 as i32) < 0;
                let (_, _, _, _, _, table_right) = pane_columns_ext(
                    p_left,
                    p_right,
                    state.col_name_w,
                    state.col_size_w,
                    state.col_date_w,
                    state.tab().is_recycle,
                );
                let in_free_space = x > table_right + 4.0;

                let mut start_pd = None;
                let mut start_mq = None;
                let single_click_mode = state.config.single_click_open;
                let mut single_click_activate = false;
                {
                    let t = state.tab_mut();
                    if !in_free_space && row < t.listing.view.len() {
                        let idx = t.listing.view[row];
                        let already_sel = t.sel.contains(idx);
                        let collapse_on_up = !shift && !ctrl && already_sel && t.sel.count > 1;
                        if shift {
                            t.sel.select_range(row, &t.listing.view, ctrl);
                        } else if ctrl {
                            t.sel.toggle(row, &t.listing.view);
                        } else if !collapse_on_up {
                            t.sel.select_only(row, &t.listing.view);
                        } else {
                            t.sel.cursor = Some(row);
                        }
                        if single_click_mode && !ctrl && !shift {
                            single_click_activate = true;
                        } else if !t.is_zip && t.sel.count > 0 {
                            start_pd = Some(PendingDrag {
                                start_x: x,
                                start_y: y,
                                row,
                                pane_right: clicked_right,
                                collapse_on_up,
                            });
                        }
                    } else {
                        let (base_bits, base_count) = if ctrl {
                            (t.sel.bits.clone(), t.sel.count)
                        } else {
                            t.sel.clear_bits();
                            t.sel.cursor = None;
                            t.sel.anchor = None;
                            (Vec::new(), 0)
                        };
                        start_mq = Some(MarqueeDrag {
                            pane_right: clicked_right,
                            start_x: x,
                            start_y: y,
                            cur_x: x,
                            cur_y: y,
                            start_scroll: t.scroll_px,
                            additive: ctrl,
                            base_bits,
                            base_count,
                        });
                    }
                }
                state.pending_drag = start_pd;
                state.marquee = start_mq;
                if state.marquee.is_some() {
                    SetCapture(hwnd.0);
                    SetTimer(hwnd.0, MARQUEE_TIMER_ID, 16, std::ptr::null());
                }
                if single_click_activate {
                    state.activate_cursor("click");
                }
                state.refresh_status_text();
                state.invalidate();
            }
            LRESULT(0)
        }

        crate::settings_ui::WM_APP_SETTINGS_CHANGED => {
            state.apply_settings_reload();
            LRESULT(0)
        }
        crate::settings_ui::WM_APP_OPEN_CONFIG_FILE => {
            state.open_config_in_editor();
            LRESULT(0)
        }
        WM_LBUTTONDBLCLK => {
            if state.focus != FocusMode::GlobalSearch {
                let sc = state.dpi / 96.0;
                let dx = (lparam.0 & 0xFFFF) as i16 as f32 / sc;
                let dy = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / sc;
                match state.splitter_hit(dx, dy) {
                    1 => {
                        state.sidebar_w = SIDEBAR_W;
                        state.invalidate();
                        return LRESULT(0);
                    }
                    2 => {
                        state.split_ratio = 0.5;
                        state.invalidate();
                        return LRESULT(0);
                    }
                    3 => {
                        state.preview_w = 300.0;
                        state.invalidate();
                        return LRESULT(0);
                    }
                    4 => {
                        state.col_name_w = DEFAULT_NAME_COL_W;
                        LIVE_NAME_COL_W.store(DEFAULT_NAME_COL_W as i32, std::sync::atomic::Ordering::Relaxed);
                        state.invalidate();
                        return LRESULT(0);
                    }
                    5 => {
                        state.col_size_w = 105.0;
                        LIVE_SIZE_COL_W.store(105, std::sync::atomic::Ordering::Relaxed);
                        state.invalidate();
                        return LRESULT(0);
                    }
                    6 => {
                        state.col_date_w = 148.0;
                        LIVE_DATE_COL_W.store(148, std::sync::atomic::Ordering::Relaxed);
                        state.invalidate();
                        return LRESULT(0);
                    }
                    7 => {
                        state.col_orig_w = 240.0;
                        LIVE_ORIG_COL_W.store(240, std::sync::atomic::Ordering::Relaxed);
                        state.invalidate();
                        return LRESULT(0);
                    }
                    _ => {}
                }
            }
            state.pending_drag = None;
            if state.marquee.take().is_some() {
                KillTimer(hwnd.0, MARQUEE_TIMER_ID);
                ReleaseCapture();
            }
            let scale = state.dpi / 96.0;
            let x = (lparam.0 & 0xFFFF) as i16 as f32 / scale;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / scale;
            if state.focus == FocusMode::GlobalSearch {
                let card = state.search_card_rect_dip();
                let list_top_s = card.1 + 76.0;
                let footer_s = card.3 - 24.0;
                if x >= card.0 && x <= card.2 && y >= list_top_s && y < footer_s {
                    let slot = ((y - list_top_s) / SEARCH_ROW_H).floor() as usize;
                    let idx = state.search_scroll + slot;
                    if idx < state.search_state.hits.len() {
                        let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
                        state.activate_search_hit(idx, ctrl);
                    }
                }
                return LRESULT(0);
            }
            if handle_chrome_lbutton_down(hwnd, state, x, y) {
                return LRESULT(0);
            }
            let list_top = state.list_top();
            let list_bot = state.list_bottom();
            if let Some(is_r) = state.pane_at_x(x) {
                let (dp_left, dp_right) = state.pane_bounds_dip(is_r);
                let dp_is_rec = if is_r {
                    state.right_tab.as_ref().is_some_and(|t| t.is_recycle)
                } else {
                    state.tab().is_recycle
                };
                let (_, _, _, _, _, table_right) = pane_columns_ext(
                    dp_left,
                    dp_right,
                    state.col_name_w,
                    state.col_size_w,
                    state.col_date_w,
                    dp_is_rec,
                );
                if y >= list_top && y < list_bot && x <= table_right + 4.0 {
                    state.set_active_pane(is_r);
                    let row = ((y - list_top + state.tab().scroll_px) / live_row_h()).floor() as usize;
                    let hit = {
                        let t = state.tab_mut();
                        if row < t.listing.view.len() {
                            t.sel.select_only(row, &t.listing.view);
                            true
                        } else {
                            false
                        }
                    };
                    if hit {
                        state.activate_cursor("dblclick");
                    }
                }
            }
            LRESULT(0)
        }

        WM_XBUTTONDOWN => {
            let btn = ((wparam.0 >> 16) & 0xFFFF) as u16;
            if btn == 1 {
                state.go_back();
            } else if btn == 2 {
                state.go_forward();
            }
            LRESULT(1)
        }

        WM_SYSKEYDOWN => {
            let vk = wparam.0 as u16;
            if vk == VK_RETURN.0 && state.focus == FocusMode::List {
                state.open_properties(false);
                return LRESULT(0);
            }
            if vk == VK_LEFT.0 {
                state.go_back();
                return LRESULT(0);
            }
            if vk == VK_RIGHT.0 {
                state.go_forward();
                return LRESULT(0);
            }
            if vk == b'P' as u16 {
                state.show_preview = !state.show_preview;
                state.preview_req_path = None;
                if state.show_preview {
                    state.sync_preview_selection();
                } else {
                    state.preview_worker.cancel();
                }
                state.invalidate();
                return LRESULT(0);
            }
            if vk == b'T' as u16 && state.focus == FocusMode::List {
                if (lparam.0 & (1 << 30)) == 0 {
                    let t = state.tab();
                    if !t.is_zip && !t.is_recycle {
                        let target = t.dir.clone();
                        state.open_terminal_at(&target);
                    }
                }
                return LRESULT(0);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }

        WM_SYSCHAR => {
            let ch = wparam.0 as u32;
            if matches!(ch, 0x70 | 0x50 | 0x74 | 0x54) {
                return LRESULT(0);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }

        WM_KEYDOWN => {
            let vk = wparam.0 as u16;
            if vk == b'B' as u16
                && GetKeyState(VK_CONTROL.0 as i32) < 0
                && GetKeyState(VK_SHIFT.0 as i32) < 0
            {
                state.toggle_command_bar();
                return LRESULT(0);
            }
            let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
            let shift = GetKeyState(VK_SHIFT.0 as i32) < 0;

            if state.focus == FocusMode::GlobalSearch {
                let page = state.search_visible_rows() as isize;
                if ctrl && shift && vk == b'A' as u16 {
                    state.relaunch_as_admin();
                } else if ctrl && vk == b'V' as u16 {
                    if let Some(clip) = read_clipboard_text(hwnd) {
                        state.search_query.push_str(&clip);
                        state.trigger_search_query();
                    }
                } else if vk == VK_F5.0 {
                    state.search.build_index();
                } else if vk == VK_ESCAPE.0 {
                    state.focus = FocusMode::List;
                    state.refresh_status_text();
                    state.invalidate();
                } else if vk == VK_RETURN.0 {
                    let cur = state.search_cursor;
                    state.activate_search_hit(cur, ctrl);
                } else if vk == VK_DOWN.0 {
                    state.move_search_cursor(1);
                } else if vk == VK_UP.0 {
                    state.move_search_cursor(-1);
                } else if vk == VK_NEXT.0 {
                    state.move_search_cursor(page);
                } else if vk == VK_PRIOR.0 {
                    state.move_search_cursor(-page);
                } else if vk == VK_HOME.0 {
                    state.search_cursor = 0;
                    state.search_scroll = 0;
                    state.invalidate();
                } else if vk == VK_END.0 {
                    let last = state.search_state.hits.len().saturating_sub(1);
                    state.move_search_cursor(last as isize - state.search_cursor as isize);
                } else if vk == VK_BACK.0 {
                    if ctrl {
                        state.search_query.clear();
                    } else {
                        state.search_query.pop();
                    }
                    state.trigger_search_query();
                }
                return LRESULT(0);
            }

            if let FocusMode::ConfirmPermDelete { targets } = &state.focus {
                if vk == VK_RETURN.0 {
                    let t = targets.clone();
                    state.focus = FocusMode::List;
                    if state.ops.start_perm_delete(t) {
                        state.status_flash = None;
                        state.last_error = None;
                        state.start_op_timer();
                    }
                    state.refresh_status_text();
                    state.invalidate();
                } else if vk == VK_ESCAPE.0 {
                    state.focus = FocusMode::List;
                    state.refresh_status_text();
                    state.invalidate();
                }
                return LRESULT(0);
            }

            if matches!(state.focus, FocusMode::ArchivePassword { .. }) {
                if ctrl && vk == b'V' as u16 {
                    if let Some(clip) = read_clipboard_text(hwnd) {
                        state.inline_text.push_str(&clip);
                        state.sync_password_utf16();
                        state.invalidate();
                    }
                } else if vk == VK_RETURN.0 {
                    state.commit_archive_password();
                } else if vk == VK_ESCAPE.0 {
                    state.inline_text.clear();
                    state.focus = FocusMode::List;
                    state.refresh_status_text();
                    state.invalidate();
                } else if vk == VK_BACK.0 {
                    state.inline_text.pop();
                    state.sync_password_utf16();
                    state.invalidate();
                }
                return LRESULT(0);
            }

            if matches!(state.focus, FocusMode::CompressZip { .. }) {
                if ctrl && vk == b'V' as u16 {
                    if let Some(clip) = read_clipboard_text(hwnd) {
                        state.inline_text.push_str(&clip);
                        state.sync_compress_utf16();
                        state.invalidate();
                    }
                } else if vk == VK_RETURN.0 {
                    state.commit_compress_zip();
                } else if vk == VK_ESCAPE.0 {
                    state.inline_text.clear();
                    state.focus = FocusMode::List;
                    state.refresh_status_text();
                    state.invalidate();
                } else if vk == VK_BACK.0 {
                    state.inline_text.pop();
                    state.sync_compress_utf16();
                    state.invalidate();
                }
                return LRESULT(0);
            }

            if matches!(
                state.focus,
                FocusMode::InlineRename { .. } | FocusMode::NewFolder | FocusMode::BatchRename { .. }
            ) {
                let char_len = state.inline_text.chars().count();
                if ctrl && vk == b'A' as u16 {
                    state.inline_select_len = char_len;
                    state.inline_cursor = char_len;
                    state.sync_inline_utf16();
                    state.invalidate();
                } else if ctrl && vk == b'V' as u16 {
                    if let Some(clip) = read_clipboard_text(hwnd) {
                        state.inline_insert_str(&clip);
                        state.invalidate();
                    }
                } else if vk == VK_RETURN.0 {
                    state.commit_inline();
                } else if vk == VK_ESCAPE.0 {
                    state.focus = FocusMode::List;
                    state.refresh_status_text();
                    state.invalidate();
                } else if vk == VK_BACK.0 {
                    if state.inline_select_len > 0 {
                        let b = char_to_byte(&state.inline_text, state.inline_select_len);
                        state.inline_text.replace_range(0..b, "");
                        state.inline_cursor = 0;
                        state.inline_select_len = 0;
                    } else if state.inline_cursor > 0 {
                        let b1 = char_to_byte(&state.inline_text, state.inline_cursor - 1);
                        let b2 = char_to_byte(&state.inline_text, state.inline_cursor);
                        state.inline_text.replace_range(b1..b2, "");
                        state.inline_cursor -= 1;
                    }
                    state.sync_inline_utf16();
                    state.invalidate();
                } else if vk == VK_DELETE.0 {
                    if state.inline_select_len > 0 {
                        let b = char_to_byte(&state.inline_text, state.inline_select_len);
                        state.inline_text.replace_range(0..b, "");
                        state.inline_cursor = 0;
                        state.inline_select_len = 0;
                    } else if state.inline_cursor < char_len {
                        let b1 = char_to_byte(&state.inline_text, state.inline_cursor);
                        let b2 = char_to_byte(&state.inline_text, state.inline_cursor + 1);
                        state.inline_text.replace_range(b1..b2, "");
                    }
                    state.sync_inline_utf16();
                    state.invalidate();
                } else if vk == VK_LEFT.0 {
                    if state.inline_select_len > 0 {
                        state.inline_cursor = 0;
                        state.inline_select_len = 0;
                    } else if state.inline_cursor > 0 {
                        state.inline_cursor -= 1;
                    }
                    state.sync_inline_utf16();
                    state.invalidate();
                } else if vk == VK_RIGHT.0 {
                    if state.inline_select_len > 0 {
                        state.inline_cursor = state.inline_select_len;
                        state.inline_select_len = 0;
                    } else if state.inline_cursor < char_len {
                        state.inline_cursor += 1;
                    }
                    state.sync_inline_utf16();
                    state.invalidate();
                } else if vk == VK_HOME.0 {
                    state.inline_select_len = 0;
                    state.inline_cursor = 0;
                    state.sync_inline_utf16();
                    state.invalidate();
                } else if vk == VK_END.0 {
                    state.inline_select_len = 0;
                    state.inline_cursor = char_len;
                    state.sync_inline_utf16();
                    state.invalidate();
                }
                return LRESULT(0);
            }

            // Tab & Sidebar global shortcuts
            if ctrl && !shift && vk == 0xBC {
                state.open_settings_window();
                return LRESULT(0);
            }
            if ctrl && shift && vk == b'P' as u16 {
                let next = state.config.next_preset_name().to_string();
                state.apply_theme_preset(&next, true);
                crate::conflict::set_theme(&state.config);
                return LRESULT(0);
            }
            if ctrl && shift && vk == b'C' as u16 {
                state.do_copy_full_path();
                return LRESULT(0);
            }
            if ctrl && shift && vk == b'B' as u16 {
                state.toggle_shelf();
                return LRESULT(0);
            }
            if ctrl && shift && vk == b'D' as u16 {
                state.shelf_add_selected();
                return LRESULT(0);
            }
            if ctrl && shift && vk == b'T' as u16 {
                state.reopen_closed_tab();
                return LRESULT(0);
            }
            if ctrl && vk == b'T' as u16 {
                let dir = state.tab().dir.clone();
                state.open_new_tab(dir);
                return LRESULT(0);
            }
            if ctrl && vk == b'W' as u16 {
                let idx = state.active_tab;
                state.close_tab(idx);
                return LRESULT(0);
            }
            if ctrl && vk == VK_TAB.0 {
                let n = state.tabs.len();
                if n > 1 {
                    let next = if shift {
                        (state.active_tab + n - 1) % n
                    } else {
                        (state.active_tab + 1) % n
                    };
                    state.switch_tab(next);
                }
                return LRESULT(0);
            }
            if vk == VK_F3 || (ctrl && vk == VK_OEM_5) {
                state.toggle_split();
                return LRESULT(0);
            }
            if !ctrl && !shift && vk == VK_TAB.0 && state.focus == FocusMode::List && state.is_split() {
                state.switch_active_pane();
                return LRESULT(0);
            }
            if !ctrl && !shift && vk == VK_F7 && state.focus == FocusMode::List {
                state.copy_or_move_to_other_pane(false);
                return LRESULT(0);
            }
            if !ctrl && !shift && vk == VK_F6 && state.focus == FocusMode::List {
                state.copy_or_move_to_other_pane(true);
                return LRESULT(0);
            }
            if ctrl && (b'1' as u16..=b'9' as u16).contains(&vk) {
                let idx = (vk - b'1' as u16) as usize;
                if idx < state.tabs.len() {
                    state.switch_tab(idx);
                }
                return LRESULT(0);
            }
            if ctrl && vk == b'B' as u16 {
                state.show_sidebar = !state.show_sidebar;
                state.invalidate();
                return LRESULT(0);
            }
            if ctrl && vk == b'L' as u16 {
                state.begin_addr_edit();
                return LRESULT(0);
            }
            if ctrl && shift && vk == b'A' as u16 {
                state.relaunch_as_admin();
                return LRESULT(0);
            }
            if (ctrl && vk == b'K' as u16) || (ctrl && shift && vk == b'F' as u16) {
                state.open_global_search();
                return LRESULT(0);
            }
            if ctrl && vk == b'F' as u16 {
                state.focus = FocusMode::FilterBox;
                state.invalidate();
                return LRESULT(0);
            }
            if vk == VK_F5.0 {
                if shift {
                    state.dir_sizes.clear_cache();
                } else {
                    let cur_dir = state.tab().dir.clone();
                    state.dir_sizes.invalidate_scope(&cur_dir);
                }
                state.reload_config_file();
                state.status_flash = None;
                state.reload_sidebar();
                state.refresh(true);
                return LRESULT(0);
            }

            if state.focus == FocusMode::AddressBar {
                if ctrl && vk == b'V' as u16 {
                    if let Some(clip) = read_clipboard_text(hwnd) {
                        if state.addr_select_all {
                            state.addr_edit.clear();
                            state.addr_select_all = false;
                        }
                        state.addr_edit.push_str(&clip);
                        state.clear_addr_autocomplete();
                        state.sync_addr_utf16();
                        state.invalidate();
                    }
                } else if ctrl && vk == b'A' as u16 {
                    state.addr_select_all = true;
                    state.invalidate();
                } else if !ctrl && vk == VK_TAB.0 {
                    state.addr_autocomplete(shift);
                } else if vk == VK_RIGHT.0 || vk == VK_END.0 {
                    if state.addr_select_all {
                        state.addr_select_all = false;
                        if !state.addr_edit.is_empty() && !state.addr_edit.ends_with('\\') {
                            state.addr_edit.push('\\');
                        }
                        state.clear_addr_autocomplete();
                        state.sync_addr_utf16();
                        state.invalidate();
                    }
                } else if vk == VK_RETURN.0 {
                    state.commit_addr_edit();
                } else if vk == VK_ESCAPE.0 {
                    state.clear_addr_autocomplete();
                    state.focus = FocusMode::List;
                    state.invalidate();
                } else if vk == VK_BACK.0 {
                    if state.addr_select_all {
                        state.addr_edit.clear();
                        state.addr_select_all = false;
                    } else {
                        state.addr_edit.pop();
                    }
                    state.clear_addr_autocomplete();
                    state.sync_addr_utf16();
                    state.invalidate();
                }
                return LRESULT(0);
            }

            if ctrl && shift && vk == b'N' as u16 {
                state.begin_new_folder();
                return LRESULT(0);
            }
            if ctrl && shift && vk == b'Z' as u16 {
                state.do_compress_zip(false);
                return LRESULT(0);
            }
            if ctrl && !shift && vk == b'Z' as u16 {
                state.do_undo();
                return LRESULT(0);
            }
            if ctrl && !shift && vk == b'Y' as u16 {
                state.do_redo();
                return LRESULT(0);
            }
            if ctrl && vk == b'A' as u16 {
                let t = state.tab_mut();
                t.sel.select_all(&t.listing.view);
                state.status_flash = None;
                state.refresh_status_text();
                state.invalidate();
                return LRESULT(0);
            }
            if ctrl && vk == b'C' as u16 {
                state.do_copy_or_cut(false);
                return LRESULT(0);
            }
            if ctrl && vk == b'X' as u16 {
                state.do_copy_or_cut(true);
                return LRESULT(0);
            }
            if ctrl && vk == b'V' as u16 {
                state.do_paste();
                return LRESULT(0);
            }
            if vk == VK_F2.0 {
                state.begin_inline_rename();
                return LRESULT(0);
            }
            if vk == 0x20 && !ctrl && state.focus == FocusMode::List && state.tab().filter.is_empty() {
                state.quick_look = !state.quick_look;
                state.preview_scroll = 0;
                state.preview_req_path = None;
                if state.quick_look {
                    state.sync_preview_selection();
                } else if !state.show_preview {
                    state.preview_worker.cancel();
                }
                state.invalidate();
                return LRESULT(0);
            }
            if state.quick_look && (vk == VK_NEXT.0 || vk == VK_PRIOR.0) {
                let step = if vk == VK_NEXT.0 { 15isize } else { -15isize };
                state.scroll_preview(step);
                return LRESULT(0);
            }
            if vk == VK_DELETE.0 {
                if shift {
                    state.prompt_perm_delete();
                } else {
                    state.do_recycle_delete();
                }
                return LRESULT(0);
            }

            let page = (state.list_height() / live_row_h()).floor().max(1.0) as isize;
            if vk == VK_DOWN.0 {
                state.status_flash = None;
                state.move_cursor(1, shift);
                state.invalidate();
            } else if vk == VK_UP.0 {
                state.status_flash = None;
                state.move_cursor(-1, shift);
                state.invalidate();
            } else if vk == VK_NEXT.0 {
                state.status_flash = None;
                state.move_cursor(page, shift);
                state.invalidate();
            } else if vk == VK_PRIOR.0 {
                state.status_flash = None;
                state.move_cursor(-page, shift);
                state.invalidate();
            } else if vk == VK_HOME.0 {
                state.status_flash = None;
                state.jump_cursor(0, shift);
                state.invalidate();
            } else if vk == VK_END.0 {
                state.status_flash = None;
                let last = state.tab().listing.view.len().saturating_sub(1);
                state.jump_cursor(last, shift);
                state.invalidate();
            } else if vk == VK_RETURN.0 {
                if state.focus == FocusMode::FilterBox {
                    state.focus = FocusMode::List;
                    state.invalidate();
                } else {
                    state.activate_cursor("enter");
                }
            } else if vk == VK_ESCAPE.0 {
                if state.quick_look {
                    state.quick_look = false;
                    if !state.show_preview {
                        state.preview_worker.cancel();
                    }
                    state.invalidate();
                    return LRESULT(0);
                }
                if state.ops.progress().is_active() {
                    state.ops.cancel();
                    state.refresh_status_text();
                    state.invalidate();
                    return LRESULT(0);
                }
                state.focus = FocusMode::List;
                state.status_flash = None;
                state.last_error = None;
                if !state.tab().filter.is_empty() {
                    state.tab_mut().filter.clear();
                    state.apply_filter();
                } else {
                    state.refresh_status_text();
                }
                state.invalidate();
            } else if vk == VK_BACK.0 {
                if !state.tab().filter.is_empty() {
                    state.tab_mut().filter.pop();
                    state.apply_filter();
                    state.invalidate();
                } else if state.focus == FocusMode::List {
                    state.go_parent();
                }
            }
            LRESULT(0)
        }

        WM_CHAR => {
            let code = wparam.0 as u32;
            if code >= 0x20 && code != 0x7F {
                if let Some(ch) = char::from_u32(code) {
                    match state.focus {
                        FocusMode::ConfirmPermDelete { .. } => {}
                        FocusMode::GlobalSearch => {
                            state.search_query.push(ch);
                            state.trigger_search_query();
                        }
                        FocusMode::ArchivePassword { .. } => {
                            state.inline_text.push(ch);
                            state.sync_password_utf16();
                            state.invalidate();
                        }
                        FocusMode::CompressZip { .. } => {
                            state.inline_text.push(ch);
                            state.sync_compress_utf16();
                            state.invalidate();
                        }
                        FocusMode::InlineRename { .. } | FocusMode::NewFolder | FocusMode::BatchRename { .. } => {
                            let mut buf = [0u8; 4];
                            state.inline_insert_str(ch.encode_utf8(&mut buf));
                            if matches!(state.focus, FocusMode::BatchRename { .. }) {
                                state.refresh_status_text();
                            }
                            state.invalidate();
                        }
                        FocusMode::AddressBar => {
                            if state.addr_select_all {
                                state.addr_edit.clear();
                                state.addr_select_all = false;
                            }
                            state.addr_edit.push(ch);
                            state.clear_addr_autocomplete();
                            state.sync_addr_utf16();
                            state.invalidate();
                        }
                        FocusMode::List | FocusMode::FilterBox => {
                            if ch == ' ' && (state.quick_look || (state.focus == FocusMode::List && state.tab().filter.is_empty())) {
                                return LRESULT(0);
                            }
                            state.status_flash = None;
                            state.tab_mut().filter.push(ch);
                            state.apply_filter();
                            state.invalidate();
                        }
                    }
                }
            }
            LRESULT(0)
        }

        WM_COPYDATA => {
            if let Some((path, force_select)) = crate::shell_int::decode_copydata_request(lparam.0) {
                if crate::recycle::is_recycle_bin_path(&path) {
                    state.open_new_tab(PathBuf::from(crate::recycle::RECYCLE_BIN_PATH));
                    return LRESULT(1);
                } else if !force_select && path.is_dir() {
                    state.open_new_tab(path);
                    return LRESULT(1);
                } else if path.parent().map(|p| p.is_dir()).unwrap_or(false) {
                    state.navigate_and_select(path, true);
                    return LRESULT(1);
                }
            }
            LRESULT(0)
        }

        crate::preview::WM_APP_PREVIEW_READY => {
            if let Some(data) = state.preview_worker.take_result() {
                state.preview_data = data;
                state.invalidate();
            }
            LRESULT(0)
        }

        WM_SETCURSOR => {
            if (lparam.0 & 0xFFFF) == 1 && (state.dragging_splitter != 0 || state.hover_splitter != 0) {
                if let Ok(cur) = LoadCursorW(None, windows::Win32::UI::WindowsAndMessaging::IDC_SIZEWE) {
                    windows::Win32::UI::WindowsAndMessaging::SetCursor(Some(cur));
                    return LRESULT(1);
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }

        WM_DESTROY => {
            let mut sess = crate::session::SessionState::default();
            sess.capture_window_placement(hwnd.0);
            sess.sidebar_w = state.sidebar_w.round() as i32;
            sess.split_ratio_pct = (state.split_ratio * 100.0).round() as i32;
            sess.show_preview = state.show_preview;
            sess.preview_w = state.preview_w.round() as i32;
            sess.col_name_w = state.col_name_w.round() as i32;
            sess.col_size_w = state.col_size_w.round() as i32;
            sess.col_date_w = state.col_date_w.round() as i32;
            sess.col_orig_w = state.col_orig_w.round() as i32;
            sess.folder_sorts = state
                .folder_sorts
                .iter()
                .take(64)
                .map(|(d, (k, a))| (d.clone(), sort_key_to_u8(*k), *a))
                .collect();
            sess.active_tab = state.active_tab;
            sess.tabs = state
                .tabs
                .iter()
                .filter(|t| !t.is_zip && t.dir.is_dir())
                .map(|t| t.dir.clone())
                .collect();
            sess.save();
            if state.drop_registered {
                revoke_drop_target(hwnd.0);
                state.drop_registered = false;
            }
            KillTimer(hwnd.0, OP_TIMER_ID);
            KillTimer(hwnd.0, MARQUEE_TIMER_ID);
            KillTimer(hwnd.0, SEARCH_IDLE_TIMER_ID);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            drop(Box::from_raw(ptr));
            PostQuitMessage(0);
            LRESULT(0)
        }

        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}






















fn run_diagnostics(test_open: bool) -> i32 {
    use std::fmt::Write as _;
    let mut rpt = String::with_capacity(4096);
    let mut passed = 0usize;
    let mut failed = 0usize;

    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);
    let header = format!(
        "=== fastfm Diagnostics & Benchmark Suite ===\n\
         Process Mode   : {}\n\
         CPU Threads    : {}\n\
         Initial RAM    : {:.2} MB (Peak: {:.2} MB)\n\
         Handles (G/U)  : {} / {}\n",
        if is_process_elevated() { "Elevated (Admin)" } else { "Standard User" },
        threads,
        working_set_mb(),
        peak_working_set_mb(),
        gdi_object_count(),
        user_object_count()
    );
    print!("{header}");
    rpt.push_str(&header);

    println!("\n--- Automated Tests ---");
    let _ = writeln!(rpt, "\n--- Automated Tests ---");

    let mut record = |name: &str, ok: bool, detail: String| {
        if ok {
            passed += 1;
        } else {
            failed += 1;
        }
        let tag = if ok { "PASS" } else { "FAIL" };
        let line = format!("[{tag}] {:<24} | {detail}", name);
        println!("{line}");
        let _ = writeln!(rpt, "{line}");
    };

    // T01: Theme presets
    let mut preset_ok = true;
    for &p in &crate::config::PRESETS {
        let cfg = AppConfig::from_preset(p);
        if cfg.theme_name != p || cfg.colors.main == cfg.colors.text {
            preset_ok = false;
        }
    }
    record(
        "T01_config_presets",
        preset_ok,
        format!("{} presets validated", crate::config::PRESETS.len()),
    );

    // T02: Breadcrumb parsing
    let c1 = parse_breadcrumbs(Path::new(r"C:\"));
    let c2 = parse_breadcrumbs(Path::new(r"C:\Users\mahan\fastfm\"));
    let crumb_ok = c1.len() == 1
        && c1[0].1 == *r"C:\"
        && c2.len() == 4
        && c2[3].1 == *r"C:\Users\mahan\fastfm";
    record(
        "T02_breadcrumbs",
        crumb_ok,
        format!("root={} segs, nested={} segs", c1.len(), c2.len()),
    );

    // T03: Size & Filetime formatters
    let mut sb = [0u16; 24];
    let l0 = format_size_u16(0, &mut sb);
    let s0 = String::from_utf16_lossy(&sb[..l0]);
    let l1 = format_size_u16(1024, &mut sb);
    let s1 = String::from_utf16_lossy(&sb[..l1]);
    let l2 = format_size_u16(17_720_934, &mut sb);
    let s2 = String::from_utf16_lossy(&sb[..l2]);
    let mut db = [0u16; 20];
    let ld = format_filetime_u16(133_800_000_000_000_000, &mut db);
    let d0 = String::from_utf16_lossy(&db[..ld]);
    let fmt_ok = s0 == "0 B" && s1 == "1.0 KB" && s2 == "16.9 MB" && d0.len() == 16;
    record(
        "T03_formatters",
        fmt_ok,
        format!("0B='{s0}', 1K='{s1}', 16.9M='{s2}', date='{d0}'"),
    );

    // T04: Archive name & path helpers (real temp file + nonexistent check)
    let zip_w: Vec<u16> = "test.ZIP".encode_utf16().collect();
    let txt_w: Vec<u16> = "notes.txt".encode_utf16().collect();
    let t04_zip = std::env::temp_dir().join(format!("fastfm_t04_{}.zip", std::process::id()));
    let _ = std::fs::write(&t04_zip, b"PK\x05\x06\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0");
    let sp_real = split_archive_path(&t04_zip.join("sub").join("dir"));
    let sp_missing = split_archive_path(Path::new(r"C:\__fastfm_missing__\demo.zip\sub"));
    let _ = std::fs::remove_file(&t04_zip);
    let arch_ok = is_archive_name_utf16(&zip_w)
        && !is_archive_name_utf16(&txt_w)
        && sp_missing.is_none()
        && matches!(&sp_real, Some((p, inner)) if *p == t04_zip && (inner == "sub/dir" || inner == r"sub\dir"));
    record(
        "T04_archive_helpers",
        arch_ok,
        format!("real={:?}, missing={:?}", sp_real, sp_missing),
    );

    // T05: ShellExecuteInfoW ABI layout check
    let sei_sz = std::mem::size_of::<ShellExecuteInfoW>();
    let expected_sz = if std::mem::size_of::<usize>() == 8 { 112 } else { 60 };
    record(
        "T05_shell_struct_abi",
        sei_sz == expected_sz,
        format!("size_of::<ShellExecuteInfoW>() = {sei_sz} bytes (expected {expected_sz})"),
    );

    // T06: Real filesystem create_new_folder + rename_item + choose_unique_zip_path
    let tmp_root = std::env::temp_dir().join(format!("fastfm_diag_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_root);
    let _ = std::fs::create_dir_all(&tmp_root);
    let ops_ok = match create_new_folder(&tmp_root, "alpha") {
        Ok(created) => match rename_item(&tmp_root, &created, "beta") {
            Ok(renamed) => {
                let z = choose_unique_zip_path(&tmp_root, &[tmp_root.join(&renamed)]);
                tmp_root.join(&renamed).is_dir() && z.file_name().and_then(|n| n.to_str()) == Some("beta.zip")
            }
            Err(_) => false,
        },
        Err(_) => false,
    };
    record("T06_ops_folder_rename", ops_ok, format!("temp={}", tmp_root.display()));

    // T07: NtQuery dirsize exactness (sync vs parallel on known nested tree)
    let tree = tmp_root.join("exact_tree");
    let mut expected_bytes = 0u64;
    let payload = [b'x'; 317];
    for d in 0..10usize {
        let sub = tree.join(format!("sub_{d:02}"));
        let _ = std::fs::create_dir_all(&sub);
        for f in 0..25usize {
            let n = (f + 1) * 10;
            let p = sub.join(format!("f_{f:02}.dat"));
            let _ = std::fs::write(&p, &payload[..n.min(payload.len())]);
            expected_bytes += n.min(payload.len()) as u64;
        }
    }
    let (sb_bytes, sb_files, sb_dirs, sb_ok) = crate::dirsize::measure_dir_sync(&tree);
    let (pb_bytes, pb_files, pb_dirs, pb_threads) = crate::dirsize::measure_dir_parallel(&tree);
    let ds_ok = sb_ok
        && sb_bytes == expected_bytes
        && pb_bytes == expected_bytes
        && sb_files == 250
        && pb_files == 250
        && sb_dirs == 10
        && pb_dirs == 10;
    record(
        "T07_dirsize_exactness",
        ds_ok,
        format!("bytes={pb_bytes}/{expected_bytes}, files={pb_files}/250, dirs={pb_dirs}/10 ({pb_threads}T)"),
    );

    // T08: GDI resource leak check across 60 theme + 10 DPI font rebuilds
    {
        let warm_cfg = AppConfig::from_preset("graphite");
        let _warm = GdiRenderer::new(96.0, &warm_cfg);
    }
    let gdi_before = gdi_object_count();
    let t_gdi = Instant::now();
    {
        let mut cfg = AppConfig::from_preset("graphite");
        let mut r = GdiRenderer::new(96.0, &cfg);
        for round in 0..10 {
            let dpi = if round % 2 == 0 { 96.0 } else { 120.0 };
            for &preset in &crate::config::PRESETS {
                cfg.apply_preset(preset);
                unsafe {
                    r.apply_config(&cfg, dpi);
                }
            }
        }
    }
    let gdi_ms = t_gdi.elapsed().as_secs_f64() * 1000.0;
    let gdi_after = gdi_object_count();
    let gdi_delta = gdi_after as i64 - gdi_before as i64;
    record(
        "T08_gdi_leak_check",
        gdi_delta == 0,
        format!("60 theme + 10 DPI rebuilds in {gdi_ms:.2} ms | GDI handles {gdi_before} -> {gdi_after} (delta {gdi_delta:+})"),
    );

    // T09: Windows file association check
    let exts = [".txt", ".html", ".url", ".exe", ".png"];
    let mut assoc_parts = Vec::new();
    let mut txt_has_assoc = false;
    for ext in exts {
        match query_file_assoc(ext) {
            Some(exe) => {
                if ext == ".txt" {
                    txt_has_assoc = true;
                }
                let short = Path::new(&exe)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or(exe);
                assoc_parts.push(format!("{ext}={short}"));
            }
            None => assoc_parts.push(format!("{ext}=NONE")),
        }
    }
    record("T09_shell_associations", txt_has_assoc, assoc_parts.join(", "));

    // Optional live file-open probe (--test-open)
    if test_open {
        let probe_file = tmp_root.join("fastfm_open_probe.txt");
        let _ = std::fs::write(&probe_file, "fastfm open probe succeeded.\r\n");
        let rep = open_path_with_shell(HWND(std::ptr::null_mut()), &probe_file, Some(&tmp_root), "diag");
        record(
            "T10_live_shell_open",
            rep.ok,
            format!(
                "method={}, hInst={}, gle={}, {:.2} ms{}",
                rep.method,
                rep.h_inst,
                rep.gle,
                rep.elapsed_ms,
                rep.error_msg.map(|m| format!(" ({m})")).unwrap_or_default()
            ),
        );
    }

    // T11: Live NTFS USN Journal Watcher end-to-end test (Create -> Rename -> Delete)
    let usn_rep = crate::search::run_usn_self_test();
    if usn_rep.available {
        let usn_ok = usn_rep.create_ok && usn_rep.rename_ok && usn_rep.delete_ok;
        record(
            "T11_usn_live_sync",
            usn_ok,
            format!(
                "create={:.2}ms ({}) | rename={:.2}ms ({}) | delete={:.2}ms ({}) | events={}",
                usn_rep.create_ms,
                usn_rep.create_ok,
                usn_rep.rename_ms,
                usn_rep.rename_ok,
                usn_rep.delete_ms,
                usn_rep.delete_ok,
                usn_rep.events_seen
            ),
        );
    } else {
        record(
            "T11_usn_live_sync",
            true,
            format!(
                "SKIPPED ({})",
                usn_rep.skipped_reason.unwrap_or_else(|| "unavailable".into())
            ),
        );
    }

    // T12: Scoped folder-size cache invalidation (ancestors/descendants vs siblings/other drives)
    let (sc_ok, sc_detail) = crate::dirsize::run_scoped_cache_self_test();
    record("T12_dirsize_scoped_cache", sc_ok, sc_detail);

    // T13: Multi-part archive output stem stripping & Part 1 auto-routing
    let (mp_ok, mp_detail) = crate::archive::run_multipart_self_test();
    record("T13_archive_multipart", mp_ok, mp_detail);

    // T14: Session state persistence (window geometry + valid tab filtering)
    let (se_ok, se_detail) = crate::session::run_session_self_test();
    record("T14_session_restore", se_ok, se_detail);

    // T15: Quick Preview engine (text, binary, folder metadata)
    let (pr_ok, pr_detail) = crate::preview::run_preview_self_test();
    record("T15_preview_engine", pr_ok, pr_detail);

    // T16: Shell integration & WM_COPYDATA single-instance IPC
    let (sh_ok, sh_detail) = crate::shell_int::run_shell_int_self_test();
    record("T16_shell_integration", sh_ok, sh_detail);

    // T17: Undo/Redo history & Batch Multi-Rename engine
    let (hi_ok, hi_detail) = crate::history::run_history_self_test();
    record("T17_undo_batch_rename", hi_ok, hi_detail);

    // T18: Recycle Bin ($I v1/v2 metadata, Original Location, restore/delete, live multi-drive watch roots)
    let (rb_ok, rb_detail) = crate::recycle::run_recycle_self_test();
    record("T18_recycle_bin", rb_ok, rb_detail);

    println!("\n--- Detailed Benchmarks ---");
    let _ = writeln!(rpt, "\n--- Detailed Benchmarks ---");

    // B01: Sidebar load (5 runs)
    let mut sb_times = Vec::with_capacity(5);
    let mut drives_n = 0usize;
    for _ in 0..5 {
        let t0 = Instant::now();
        let sb = SidebarData::load();
        drives_n = sb.drives.len();
        sb_times.push(t0.elapsed().as_secs_f64() * 1000.0);
    }
    sb_times.sort_by(|a, b| a.total_cmp(b));
    let b1 = format!(
        "[B01] SidebarData::load (5x)   | min: {:>6.2} ms | med: {:>6.2} ms | max: {:>6.2} ms | drives: {}",
        sb_times[0], sb_times[2], sb_times[4], drives_n
    );
    println!("{b1}");
    let _ = writeln!(rpt, "{b1}");

    // B02: 5,000-file NtQuery recursive walk (Sync vs Parallel, 3 runs each)
    let bench_dir = tmp_root.join("bench_5k");
    let t_gen = Instant::now();
    let sample = vec![b'A'; 1024];
    for d in 0..20usize {
        let sub = bench_dir.join(format!("pkg_{d:02}"));
        let _ = std::fs::create_dir_all(&sub);
        for f in 0..250usize {
            let _ = std::fs::write(sub.join(format!("item_{f:04}.txt")), &sample);
        }
    }
    let gen_ms = t_gen.elapsed().as_secs_f64() * 1000.0;

    let mut sync_ms = Vec::with_capacity(3);
    let mut par_ms = Vec::with_capacity(3);
    let mut par_threads = 0usize;
    let mut par_bytes = 0u64;
    for _ in 0..3 {
        let t0 = Instant::now();
        let _ = crate::dirsize::measure_dir_sync(&bench_dir);
        sync_ms.push(t0.elapsed().as_secs_f64() * 1000.0);

        let t1 = Instant::now();
        let (b, _, _, th) = crate::dirsize::measure_dir_parallel(&bench_dir);
        par_bytes = b;
        par_threads = th;
        par_ms.push(t1.elapsed().as_secs_f64() * 1000.0);
    }
    sync_ms.sort_by(|a, b| a.total_cmp(b));
    par_ms.sort_by(|a, b| a.total_cmp(b));
    let par_fps = 5000.0 / (par_ms[1] / 1000.0).max(0.0001);
    let b2 = format!(
        "[B02] NtQuery 5k Sync (3x)     | min: {:>6.2} ms | med: {:>6.2} ms | max: {:>6.2} ms | setup: {:.0} ms",
        sync_ms[0], sync_ms[1], sync_ms[2], gen_ms
    );
    let b3 = format!(
        "[B03] NtQuery 5k Parallel ({}T) | min: {:>6.2} ms | med: {:>6.2} ms | max: {:>6.2} ms | {:.0} files/s | {:.2} MB",
        par_threads,
        par_ms[0],
        par_ms[1],
        par_ms[2],
        par_fps,
        par_bytes as f64 / (1024.0 * 1024.0)
    );
    println!("{b2}");
    println!("{b3}");
    let _ = writeln!(rpt, "{b2}");
    let _ = writeln!(rpt, "{b3}");

    // B04: Cleanup & final resource summary
    if !test_open {
        let _ = std::fs::remove_dir_all(&tmp_root);
    } else {
        let _ = std::fs::remove_dir_all(&bench_dir);
        let _ = std::fs::remove_dir_all(&tree);
    }

    let summary = format!(
        "\nSummary: {} passed, {} failed | Final RAM: {:.2} MB (Peak: {:.2} MB) | Handles (G/U): {} / {}\n",
        passed,
        failed,
        working_set_mb(),
        peak_working_set_mb(),
        gdi_object_count(),
        user_object_count()
    );
    print!("{summary}");
    rpt.push_str(&summary);

    let _ = std::fs::write("diag_report.txt", &rpt);
    println!("Saved report to diag_report.txt");
    if failed == 0 { 0 } else { 1 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_breadcrumbs_and_formatters() {
        let c = parse_breadcrumbs(Path::new(r"D:\Games\MW4\"));
        assert_eq!(c.len(), 3);
        assert_eq!(c[0].1, PathBuf::from(r"D:\"));
        assert_eq!(c[2].1, PathBuf::from(r"D:\Games\MW4"));

        let mut buf = [0u16; 24];
        let n0 = format_size_u16(0, &mut buf);
        assert_eq!(String::from_utf16_lossy(&buf[..n0]), "0 B");
        let n1 = format_size_u16(1536, &mut buf);
        assert_eq!(String::from_utf16_lossy(&buf[..n1]), "1.5 KB");
    }

    #[test]
    fn test_shell_execute_info_size() {
        let expected = if std::mem::size_of::<usize>() == 8 { 112 } else { 60 };
        assert_eq!(std::mem::size_of::<ShellExecuteInfoW>(), expected);
    }

    #[test]
    fn test_display_extensions_u16() {
        let cases = [
            ("report.pdf", false, "report", Some(".pdf")),
            ("archive.tar.gz", false, "archive.tar", Some(".gz")),
            ("v0.1.3", true, "v0.1.3", None),
            (".gitignore", false, ".gitignore", None),
            (".env.local", false, ".env", Some(".local")),
            ("foo.", false, "foo.", None),
        ];
        for (name, is_dir, stem, ext) in cases {
            let name_w: Vec<u16> = name.encode_utf16().collect();
            let (actual_stem, actual_ext) = split_display_ext_u16(&name_w, is_dir);
            assert_eq!(String::from_utf16_lossy(actual_stem), stem);
            assert_eq!(actual_ext.map(String::from_utf16_lossy), ext.map(String::from));
        }
    }

    #[test]
    fn test_file_size_bar_width() {
        assert_eq!(file_size_bar_width(0, 100, 40), 0);
        assert_eq!(file_size_bar_width(10, 0, 40), 0);
        assert_eq!(file_size_bar_width(100, 100, 40), 40);
        assert_eq!(file_size_bar_width(50, 100, 40), 20);
        assert!(file_size_bar_width(1, 1_000_000, 40) >= 1);
    }

    #[test]
    fn test_unified_chrome_heights_and_caption_hits() {
        assert_eq!(chrome_body_top(false), 78.0);
        assert_eq!(chrome_body_top(true), 110.0);
        assert!(caption_btn_at(900.0, 10.0, 1000.0) == ToolbarHover::WinMin);
        assert!(caption_btn_at(940.0, 10.0, 1000.0) == ToolbarHover::WinMax);
        assert!(caption_btn_at(990.0, 10.0, 1000.0) == ToolbarHover::WinClose);
        assert!(caption_btn_at(800.0, 10.0, 1000.0) == ToolbarHover::None);
        assert!(caption_btn_at(990.0, 42.0, 1000.0) == ToolbarHover::None);
    }

    #[test]
    fn test_format_scan_ms() {
        assert_eq!(format_scan_ms(0.04), "<0.1 ms");
        assert_eq!(format_scan_ms(3.12), "3.1 ms");
        assert_eq!(format_scan_ms(9.94), "9.9 ms");
        assert_eq!(format_scan_ms(12.6), "13 ms");
    }

    #[test]
    fn tab_context_close_other_keeps_clicked_and_maps_active() {
        let (keep, active) = tab_context_indices(4, 0, 2, false);
        assert_eq!(keep, vec![2]);
        assert_eq!(active, 0);

        let (keep, active) = tab_context_indices(4, 2, 2, false);
        assert_eq!(keep, vec![2]);
        assert_eq!(active, 0);

        let (keep, active) = tab_context_indices(4, 3, 2, false);
        assert_eq!(keep, vec![2]);
        assert_eq!(active, 0);
    }

    #[test]
    fn tab_context_close_right_preserves_active_before_or_clicked() {
        assert_eq!(tab_context_indices(5, 1, 3, true), (vec![0, 1, 2, 3], 1));
        assert_eq!(tab_context_indices(5, 3, 3, true), (vec![0, 1, 2, 3], 3));
        assert_eq!(tab_context_indices(5, 4, 3, true), (vec![0, 1, 2, 3], 3));
    }
}
























mod marquee_gdi {
    use std::ffi::c_void;
    pub const DC_BRUSH: i32 = 18;
    #[link(name = "gdi32")]
    extern "system" {
        pub fn GetStockObject(i: i32) -> *mut c_void;
        pub fn SetDCBrushColor(hdc: *mut c_void, color: u32) -> u32;
        pub fn CreateCompatibleDC(hdc: *mut c_void) -> *mut c_void;
        pub fn CreateCompatibleBitmap(hdc: *mut c_void, cx: i32, cy: i32) -> *mut c_void;
        pub fn DeleteDC(hdc: *mut c_void) -> i32;
        pub fn SetPixel(hdc: *mut c_void, x: i32, y: i32, color: u32) -> u32;
        pub fn GdiAlphaBlend(
            hdc_dest: *mut c_void,
            x_dest: i32,
            y_dest: i32,
            w_dest: i32,
            h_dest: i32,
            hdc_src: *mut c_void,
            x_src: i32,
            y_src: i32,
            w_src: i32,
            h_src: i32,
            blend_fn: u32,
        ) -> i32;
    }
}

unsafe fn draw_marquee_rect(
    dc: *mut c_void,
    gdi: &GdiRenderer,
    x1: i32,
    y1: i32,
    x2: i32,
    y2: i32,
) {
    let w = x2 - x1;
    let h = y2 - y1;
    if w <= 1 || h <= 1 {
        return;
    }
    let accent = gdi.colors.accent;
    let mut mem_dc = gdi.marquee_dc.get();
    if mem_dc.is_null() {
        mem_dc = marquee_gdi::CreateCompatibleDC(dc);
        if !mem_dc.is_null() {
            let bmp = marquee_gdi::CreateCompatibleBitmap(dc, 1, 1);
            if !bmp.is_null() {
                let old = SelectObject(mem_dc, bmp);
                gdi.marquee_dc.set(mem_dc);
                gdi.marquee_bmp.set(bmp);
                gdi.marquee_old_bmp.set(old);
                gdi.marquee_color.set(u32::MAX);
            } else {
                marquee_gdi::DeleteDC(mem_dc);
                mem_dc = std::ptr::null_mut();
            }
        }
    }
    if !mem_dc.is_null() {
        if gdi.marquee_color.get() != accent {
            marquee_gdi::SetPixel(mem_dc, 0, 0, accent);
            gdi.marquee_color.set(accent);
        }
        let _ = marquee_gdi::GdiAlphaBlend(
            dc,
            x1,
            y1,
            w,
            h,
            mem_dc,
            0,
            0,
            1,
            1,
            48u32 << 16,
        );
    }

    let dc_brush = marquee_gdi::GetStockObject(marquee_gdi::DC_BRUSH);
    marquee_gdi::SetDCBrushColor(dc, accent);
    frame_rect(dc, x1, y1, x2, y2, dc_brush);
}



























fn list_breadcrumb_subdirs(dir: &Path, show_hidden: bool) -> Vec<(String, PathBuf)> {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;

    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut entries: Vec<(String, PathBuf)> = Vec::new();
    for entry in rd.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        let is_dir = if ft.is_dir() {
            true
        } else if ft.is_symlink() {
            path.is_dir()
        } else {
            false
        };
        if !is_dir {
            continue;
        }
        if !show_hidden {
            if let Ok(meta) = entry.metadata() {
                if (meta.file_attributes() & FILE_ATTRIBUTE_HIDDEN) != 0 {
                    continue;
                }
            }
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        entries.push((name, path));
        if entries.len() >= 200 {
            break;
        }
    }
    entries.sort_by_key(|a| a.0.to_ascii_lowercase());
    entries
}

fn complete_dir_prefix(input: &str, base_dir: &Path, show_hidden: bool) -> Vec<String> {
    let raw = input.trim().trim_matches('"');
    if raw.is_empty() {
        return Vec::new();
    }
    let norm = raw.replace('/', "\\");
    let (parent, prefix) = if norm.len() == 2
        && norm.as_bytes()[1] == b':'
        && norm.as_bytes()[0].is_ascii_alphabetic()
    {
        (format!("{norm}\\"), String::new())
    } else if let Some(sep) = norm.rfind('\\') {
        (norm[..=sep].to_string(), norm[sep + 1..].to_string())
    } else {
        let mut p = base_dir.to_string_lossy().replace('/', "\\");
        if !p.is_empty() && !p.ends_with('\\') {
            p.push('\\');
        }
        (p, norm)
    };
    let prefix_low = prefix.to_ascii_lowercase();
    let subdirs = list_breadcrumb_subdirs(Path::new(&parent), show_hidden);
    subdirs
        .into_iter()
        .filter(|(name, _)| prefix_low.is_empty() || name.to_ascii_lowercase().starts_with(&prefix_low))
        .map(|(name, _)| format!("{parent}{name}"))
        .collect()
}

#[cfg(test)]
mod phase1_nav_tests {
    use super::*;

    #[test]
    fn test_complete_dir_prefix_and_breadcrumb_subdirs() {
        let base = std::env::temp_dir().join(format!("fastfm_p1_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("Alpha")).unwrap();
        std::fs::create_dir_all(base.join("Alps")).unwrap();
        std::fs::create_dir_all(base.join("Beta")).unwrap();
        std::fs::write(base.join("AlsoFile.txt"), b"x").unwrap();

        let subdirs = list_breadcrumb_subdirs(&base, true);
        let names: Vec<&str> = subdirs.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, vec!["Alpha", "Alps", "Beta"]);

        let m_al = complete_dir_prefix(&format!("{}\\al", base.display()), &base, true);
        assert_eq!(m_al.len(), 2);
        assert!(m_al[0].ends_with("\\Alpha"));
        assert!(m_al[1].ends_with("\\Alps"));

        let m_rel = complete_dir_prefix("al", &base, true);
        assert_eq!(m_rel.len(), 2);
        assert!(m_rel[0].ends_with("\\Alpha"));
        assert!(m_rel[1].ends_with("\\Alps"));

        let m_be = complete_dir_prefix(&format!("{}\\be", base.display()), &base, true);
        assert_eq!(m_be.len(), 1);
        assert!(m_be[0].ends_with("\\Beta"));

        let _ = std::fs::remove_dir_all(&base);
    }
}