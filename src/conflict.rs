use crate::config::{AppConfig, ThemeColors};
use std::ffi::c_void;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, Once, OnceLock};

// --- Layout & Typography Knobs (DIP) ---
const SHEET_W_DIP: f32 = 436.0;
const PAD_X_DIP: f32 = 16.0;
const HDR_H_DIP: f32 = 58.0;
const ROW_H_DIP: f32 = 34.0;
const LIST_PAD_Y_DIP: f32 = 6.0;
const FOOT_H_DIP: f32 = 34.0;
const LABEL_COL_W_DIP: f32 = 88.0;
const CANCEL_W_DIP: f32 = 78.0;

const FONT_TITLE_DIP: f32 = 14.0;
const FONT_ROW_DIP: f32 = 13.0;
const FONT_DETAIL_DIP: f32 = 11.5;
const FONT_MONO_DIP: f32 = 11.5;
const FONT_ICON_DIP: f32 = 10.0;

const SHEET_H_DIP: f32 = HDR_H_DIP + 1.0 + (LIST_PAD_Y_DIP * 2.0) + (ROW_H_DIP * 3.0) + 1.0 + FOOT_H_DIP;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConflictAction {
    Replace,
    Skip,
    KeepBoth,
    Cancel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConflictPromptResult {
    pub action: ConflictAction,
    pub apply_to_all: bool,
}

#[derive(Clone, Debug)]
pub struct PlannedTransfer {
    pub src: PathBuf,
    pub replace: bool,
}

#[derive(Clone)]
struct ConflictTheme {
    is_dark: bool,
    colors: ThemeColors,
    font_ui: String,
    font_mono: String,
}

static ACTIVE_THEME: OnceLock<Mutex<ConflictTheme>> = OnceLock::new();

fn theme_store() -> &'static Mutex<ConflictTheme> {
    ACTIVE_THEME.get_or_init(|| {
        let def = AppConfig::from_preset("carbon");
        Mutex::new(ConflictTheme {
            is_dark: def.is_dark,
            colors: def.colors,
            font_ui: def.font_ui,
            font_mono: def.font_mono,
        })
    })
}

pub fn set_theme(cfg: &AppConfig) {
    if let Ok(mut g) = theme_store().lock() {
        g.is_dark = cfg.is_dark;
        g.colors = cfg.colors;
        g.font_ui = cfg.font_ui.clone();
        g.font_mono = cfg.font_mono.clone();
    }
}

fn current_theme() -> ConflictTheme {
    theme_store()
        .lock()
        .map(|g| g.clone())
        .unwrap_or_else(|_| {
            let def = AppConfig::from_preset("carbon");
            ConflictTheme {
                is_dark: def.is_dark,
                colors: def.colors,
                font_ui: def.font_ui,
                font_mono: def.font_mono,
            }
        })
}

fn norm_parent_low(p: &Path) -> String {
    p.to_string_lossy()
        .trim_end_matches('\\')
        .to_ascii_lowercase()
}

pub fn plan_conflicts_with<F>(
    sources: &[PathBuf],
    dest_dir: &Path,
    is_move: bool,
    mut prompt_fn: F,
) -> Option<Vec<PlannedTransfer>>
where
    F: FnMut(&Path, &Path, usize, usize) -> ConflictPromptResult,
{
    let dest_norm = norm_parent_low(dest_dir);

    let mut total_conflicts = 0usize;
    for src in sources {
        let same_parent = src
            .parent()
            .map(|p| norm_parent_low(p) == dest_norm)
            .unwrap_or(false);
        if same_parent {
            continue;
        }
        let Some(name) = src.file_name() else {
            continue;
        };
        if dest_dir.join(name).exists() {
            total_conflicts += 1;
        }
    }

    if total_conflicts == 0 {
        return Some(
            sources
                .iter()
                .map(|s| PlannedTransfer {
                    src: s.clone(),
                    replace: false,
                })
                .collect(),
        );
    }

    let mut planned = Vec::with_capacity(sources.len());
    let mut apply_all: Option<ConflictAction> = None;
    let mut seen_conflicts = 0usize;

    for src in sources {
        let same_parent = src
            .parent()
            .map(|p| norm_parent_low(p) == dest_norm)
            .unwrap_or(false);
        if same_parent {
            if !is_move {
                planned.push(PlannedTransfer {
                    src: src.clone(),
                    replace: false,
                });
            }
            continue;
        }

        let Some(name) = src.file_name() else {
            planned.push(PlannedTransfer {
                src: src.clone(),
                replace: false,
            });
            continue;
        };
        let dst = dest_dir.join(name);
        if !dst.exists() {
            planned.push(PlannedTransfer {
                src: src.clone(),
                replace: false,
            });
            continue;
        }

        seen_conflicts += 1;
        let action = if let Some(a) = apply_all {
            a
        } else {
            let res = prompt_fn(src, &dst, seen_conflicts, total_conflicts);
            if res.apply_to_all && res.action != ConflictAction::Cancel {
                apply_all = Some(res.action);
            }
            res.action
        };

        match action {
            ConflictAction::Replace => planned.push(PlannedTransfer {
                src: src.clone(),
                replace: true,
            }),
            ConflictAction::KeepBoth => planned.push(PlannedTransfer {
                src: src.clone(),
                replace: false,
            }),
            ConflictAction::Skip => {}
            ConflictAction::Cancel => return None,
        }
    }

    Some(planned)
}

#[derive(Clone, Debug)]
struct ItemMeta {
    is_dir: bool,
    size: u64,
    mtime_ft: u64,
    size_text: String,
    date_text: String,
    folder_label: String,
}

fn format_bytes_human(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if b < MB {
        format!("{:.1} KB", b / KB)
    } else if b < GB {
        format!("{:.1} MB", b / MB)
    } else {
        format!("{:.2} GB", b / GB)
    }
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct FileTime {
    low: u32,
    high: u32,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct SystemTime {
    year: u16,
    month: u16,
    day_of_week: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
    milliseconds: u16,
}

fn format_systemtime_compact(st: SystemTime, today: SystemTime) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun",
        "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    if st.year == today.year && st.month == today.month && st.day == today.day {
        format!("Today {:02}:{:02}", st.hour, st.minute)
    } else if st.year == today.year && (1..=12).contains(&st.month) {
        let mon = MONTHS[(st.month - 1) as usize];
        format!("{mon} {:02}, {:02}:{:02}", st.day, st.hour, st.minute)
    } else {
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}",
            st.year, st.month, st.day, st.hour, st.minute
        )
    }
}

fn local_now() -> SystemTime {
    #[link(name = "kernel32")]
    #[allow(non_snake_case)]
    extern "system" {
        fn GetLocalTime(lpSystemTime: *mut SystemTime);
    }
    let mut now = SystemTime::default();
    unsafe {
        GetLocalTime(&mut now);
    }
    now
}

fn format_filetime_compact(ft_u64: u64, today: SystemTime) -> String {
    if ft_u64 == 0 {
        return String::new();
    }
    #[link(name = "kernel32")]
    #[allow(non_snake_case)]
    extern "system" {
        fn FileTimeToLocalFileTime(lpFileTime: *const FileTime, lpLocalFileTime: *mut FileTime) -> i32;
        fn FileTimeToSystemTime(lpFileTime: *const FileTime, lpSystemTime: *mut SystemTime) -> i32;
    }
    let ft = FileTime {
        low: ft_u64 as u32,
        high: (ft_u64 >> 32) as u32,
    };
    let mut local = FileTime::default();
    let mut st = SystemTime::default();
    unsafe {
        if FileTimeToLocalFileTime(&ft, &mut local) != 0 && FileTimeToSystemTime(&local, &mut st) != 0 {
            return format_systemtime_compact(st, today);
        }
    }
    String::new()
}

fn short_folder_name(path: &Path) -> String {
    let Some(parent) = path.parent() else {
        return String::new();
    };
    if let Some(name) = parent.file_name() {
        name.to_string_lossy().into_owned()
    } else {
        parent.to_string_lossy().into_owned()
    }
}

fn inspect_item(path: &Path, today: SystemTime) -> ItemMeta {
    let folder_label = short_folder_name(path);
    match std::fs::symlink_metadata(path) {
        Ok(meta) => {
            const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
            let is_dir = (meta.file_attributes() & FILE_ATTRIBUTE_DIRECTORY) != 0;
            let size = meta.file_size();
            let mtime_ft = meta.last_write_time();
            ItemMeta {
                is_dir,
                size,
                mtime_ft,
                size_text: if is_dir {
                    "Folder".to_string()
                } else {
                    format_bytes_human(size)
                },
                date_text: format_filetime_compact(mtime_ft, today),
                folder_label,
            }
        }
        Err(_) => ItemMeta {
            is_dir: false,
            size: 0,
            mtime_ft: 0,
            size_text: String::new(),
            date_text: String::new(),
            folder_label,
        },
    }
}

fn split_stem_ext(file_name: &str, is_dir: bool) -> (&str, &str) {
    if !is_dir {
        if let Some(dot) = file_name.rfind('.') {
            if dot > 0 {
                return (&file_name[..dot], &file_name[dot..]);
            }
        }
    }
    (file_name, "")
}

fn keep_both_preview_name(dst: &Path, is_dir: bool) -> String {
    let name = dst
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "item".to_string());
    let Some(parent) = dst.parent() else {
        return name;
    };
    let (stem, ext) = split_stem_ext(&name, is_dir);
    let c1 = format!("{stem} - Copy{ext}");
    if !parent.join(&c1).exists() {
        return c1;
    }
    for n in 2..=999 {
        let cn = format!("{stem} - Copy ({n}){ext}");
        if !parent.join(&cn).exists() {
            return cn;
        }
    }
    c1
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DiffLead {
    Incoming,
    Existing,
    Equal,
}

fn build_side_summary(meta: &ItemMeta) -> String {
    if meta.date_text.is_empty() {
        meta.size_text.clone()
    } else if meta.size_text.is_empty() {
        meta.date_text.clone()
    } else {
        format!("{}, {}", meta.size_text, meta.date_text)
    }
}

fn compare_lead(src: &ItemMeta, dst: &ItemMeta) -> DiffLead {
    // 2-second tolerance (20_000_000 * 100ns) handles FAT/NTFS timestamp jitter
    const TWO_SECS_100NS: u64 = 20_000_000;
    if src.mtime_ft > dst.mtime_ft.saturating_add(TWO_SECS_100NS) {
        DiffLead::Incoming
    } else if dst.mtime_ft > src.mtime_ft.saturating_add(TWO_SECS_100NS) {
        DiffLead::Existing
    } else if src.size > dst.size {
        DiffLead::Incoming
    } else if dst.size > src.size {
        DiffLead::Existing
    } else {
        DiffLead::Equal
    }
}

const DIALOG_CLASS: &str = "FastFMConflictCommandSheet";

const WS_POPUP: u32 = 0x8000_0000;
const WS_THICKFRAME: u32 = 0x0004_0000;
const WS_EX_TOPMOST: u32 = 0x0000_0008;
const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;

const SWP_NOSIZE: u32 = 0x0001;
const SWP_NOMOVE: u32 = 0x0002;
const SWP_NOZORDER: u32 = 0x0004;
const SWP_FRAMECHANGED: u32 = 0x0020;

const WM_NCCREATE: u32 = 0x0081;
const WM_NCCALCSIZE: u32 = 0x0083;
const WM_NCHITTEST: u32 = 0x0084;
const WM_PAINT: u32 = 0x000F;
const WM_ERASEBKGND: u32 = 0x0014;
const WM_SETCURSOR: u32 = 0x0020;
const WM_NCLBUTTONDOWN: u32 = 0x00A1;
const WM_MOUSEMOVE: u32 = 0x0200;
const WM_LBUTTONDOWN: u32 = 0x0201;
const WM_LBUTTONUP: u32 = 0x0202;
const WM_KEYDOWN: u32 = 0x0100;
const WM_CHAR: u32 = 0x0102;
const WM_CLOSE: u32 = 0x0010;
const HTCLIENT: isize = 1;
const HTCAPTION: usize = 2;
const GWLP_USERDATA: i32 = -21;

const SM_CXSCREEN: i32 = 0;
const SM_CYSCREEN: i32 = 1;
const SW_SHOW: i32 = 5;
const TRANSPARENT_BK: i32 = 1;
const SRCCOPY: u32 = 0x00CC_0020;

const DT_LEFT: u32 = 0x0000_0000;
const DT_CENTER: u32 = 0x0000_0001;
const DT_RIGHT: u32 = 0x0000_0002;
const DT_VCENTER: u32 = 0x0000_0004;
const DT_SINGLELINE: u32 = 0x0000_0020;
const DT_NOPREFIX: u32 = 0x0000_0800;
const DT_END_ELLIPSIS: u32 = 0x0000_8000;

const VK_TAB: u32 = 0x09;
const VK_RETURN: u32 = 0x0D;
const VK_ESCAPE: u32 = 0x1B;
const VK_SPACE: u32 = 0x20;
const VK_UP: u32 = 0x26;
const VK_DOWN: u32 = 0x28;

const IDC_ARROW: usize = 32512;
const IDC_HAND: usize = 32649;

const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
const DWMWA_BORDER_COLOR: u32 = 34;
const DWMWA_CAPTION_COLOR: u32 = 35;
const DWMWCP_ROUND: u32 = 2;

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Point {
    x: i32,
    y: i32,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Size {
    cx: i32,
    cy: i32,
}

#[repr(C)]
#[derive(Default)]
struct Msg {
    hwnd: *mut c_void,
    message: u32,
    wparam: usize,
    lparam: isize,
    time: u32,
    pt: Point,
}

#[repr(C)]
struct PaintStruct {
    hdc: *mut c_void,
    f_erase: i32,
    rc_paint: Rect,
    f_restore: i32,
    f_inc_update: i32,
    rgb_reserved: [u8; 32],
}

#[repr(C)]
struct CreateStructW {
    lp_create_params: *mut c_void,
    h_instance: *mut c_void,
    h_menu: *mut c_void,
    hwnd_parent: *mut c_void,
    cy: i32,
    cx: i32,
    y: i32,
    x: i32,
    style: i32,
    lpsz_name: *const u16,
    lpsz_class: *const u16,
    dw_ex_style: u32,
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

#[link(name = "kernel32")]
#[allow(non_snake_case)]
extern "system" {
    fn GetModuleHandleW(lpModuleName: *const u16) -> *mut c_void;
    fn GetCurrentThreadId() -> u32;
}

#[link(name = "user32")]
#[allow(non_snake_case)]
extern "system" {
    fn RegisterClassExW(lpwcx: *const WndClassExW) -> u16;
    fn CreateWindowExW(
        dwExStyle: u32,
        lpClassName: *const u16,
        lpWindowName: *const u16,
        dwStyle: u32,
        X: i32,
        Y: i32,
        nWidth: i32,
        nHeight: i32,
        hWndParent: *mut c_void,
        hMenu: *mut c_void,
        hInstance: *mut c_void,
        lpParam: *mut c_void,
    ) -> *mut c_void;
    fn DefWindowProcW(hwnd: *mut c_void, msg: u32, wparam: usize, lparam: isize) -> isize;
    fn DestroyWindow(hwnd: *mut c_void) -> i32;
    fn SetWindowPos(
        hwnd: *mut c_void,
        hwndInsertAfter: *mut c_void,
        X: i32,
        Y: i32,
        cx: i32,
        cy: i32,
        uFlags: u32,
    ) -> i32;
    fn ShowWindow(hwnd: *mut c_void, nCmdShow: i32) -> i32;
    fn UpdateWindow(hwnd: *mut c_void) -> i32;
    fn GetMessageW(lpMsg: *mut Msg, hWnd: *mut c_void, wMsgFilterMin: u32, wMsgFilterMax: u32) -> i32;
    fn TranslateMessage(lpMsg: *const Msg) -> i32;
    fn DispatchMessageW(lpMsg: *const Msg) -> isize;
    fn BeginPaint(hwnd: *mut c_void, lpPaint: *mut PaintStruct) -> *mut c_void;
    fn EndPaint(hwnd: *mut c_void, lpPaint: *const PaintStruct) -> i32;
    fn InvalidateRect(hwnd: *mut c_void, lpRect: *const Rect, bErase: i32) -> i32;
    fn GetClientRect(hwnd: *mut c_void, lpRect: *mut Rect) -> i32;
    fn GetWindowRect(hwnd: *mut c_void, lpRect: *mut Rect) -> i32;
    fn EnableWindow(hwnd: *mut c_void, bEnable: i32) -> i32;
    fn GetForegroundWindow() -> *mut c_void;
    fn GetWindowThreadProcessId(hwnd: *mut c_void, lpdwProcessId: *mut u32) -> u32;
    fn AttachThreadInput(idAttach: u32, idAttachTo: u32, fAttach: i32) -> i32;
    fn BringWindowToTop(hwnd: *mut c_void) -> i32;
    fn SetForegroundWindow(hwnd: *mut c_void) -> i32;
    fn SetActiveWindow(hwnd: *mut c_void) -> *mut c_void;
    fn SetFocus(hwnd: *mut c_void) -> *mut c_void;
    fn GetWindowLongPtrW(hwnd: *mut c_void, nIndex: i32) -> isize;
    fn SetWindowLongPtrW(hwnd: *mut c_void, nIndex: i32, dwNewLong: isize) -> isize;
    fn GetDpiForWindow(hwnd: *mut c_void) -> u32;
    fn LoadCursorW(hInstance: *mut c_void, lpCursorName: *const u16) -> *mut c_void;
    fn SetCursor(hCursor: *mut c_void) -> *mut c_void;
    fn ReleaseCapture() -> i32;
    fn SendMessageW(hwnd: *mut c_void, msg: u32, wparam: usize, lparam: isize) -> isize;
    fn FillRect(hdc: *mut c_void, lprc: *const Rect, hbr: *mut c_void) -> i32;
    fn FrameRect(hdc: *mut c_void, lprc: *const Rect, hbr: *mut c_void) -> i32;
    fn DrawTextW(hdc: *mut c_void, lpchText: *const u16, cchText: i32, lprc: *mut Rect, format: u32) -> i32;
    fn GetSystemMetrics(nIndex: i32) -> i32;
    fn GetKeyState(nVirtKey: i32) -> i16;
}

#[link(name = "gdi32")]
#[allow(non_snake_case)]
extern "system" {
    fn CreateCompatibleDC(hdc: *mut c_void) -> *mut c_void;
    fn CreateCompatibleBitmap(hdc: *mut c_void, cx: i32, cy: i32) -> *mut c_void;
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
    fn DeleteDC(hdc: *mut c_void) -> i32;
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
    fn CreateSolidBrush(color: u32) -> *mut c_void;
    fn SelectObject(hdc: *mut c_void, h: *mut c_void) -> *mut c_void;
    fn DeleteObject(ho: *mut c_void) -> i32;
    fn SetBkMode(hdc: *mut c_void, mode: i32) -> i32;
    fn SetTextColor(hdc: *mut c_void, color: u32) -> u32;
    fn GetTextExtentPoint32W(hdc: *mut c_void, lpString: *const u16, c: i32, psizl: *mut Size) -> i32;
}

#[link(name = "dwmapi")]
#[allow(non_snake_case)]
extern "system" {
    fn DwmSetWindowAttribute(
        hwnd: *mut c_void,
        dwAttribute: u32,
        pvAttribute: *const c_void,
        cbAttribute: u32,
    ) -> i32;
}

fn wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn wide_slice(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

#[inline]
fn pt_in(x: i32, y: i32, r: Rect) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

fn mix_color(a: u32, b: u32, t: f32) -> u32 {
    let t = t.clamp(0.0, 1.0);
    let ar = (a & 0xFF) as f32;
    let ag = ((a >> 8) & 0xFF) as f32;
    let ab = ((a >> 16) & 0xFF) as f32;
    let br = (b & 0xFF) as f32;
    let bg = ((b >> 8) & 0xFF) as f32;
    let bb = ((b >> 16) & 0xFF) as f32;
    let r = (ar + (br - ar) * t).round().clamp(0.0, 255.0) as u32;
    let g = (ag + (bg - ag) * t).round().clamp(0.0, 255.0) as u32;
    let bl = (ab + (bb - ab) * t).round().clamp(0.0, 255.0) as u32;
    r | (g << 8) | (bl << 16)
}

fn contrast_on(bg: u32) -> u32 {
    let r = (bg & 0xFF) as f32;
    let g = ((bg >> 8) & 0xFF) as f32;
    let b = ((bg >> 16) & 0xFF) as f32;
    let lum = 0.299 * r + 0.587 * g + 0.114 * b;
    if lum > 152.0 { 0x0018_1614 } else { 0x00FF_FFFF }
}

unsafe fn make_font(face_name: &str, px: i32, weight: i32) -> *mut c_void {
    let face = wide_null(face_name);
    CreateFontW(-px, 0, 0, 0, weight, 0, 0, 0, 1, 0, 0, 5, 0, face.as_ptr())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HitTarget {
    None,
    Row(usize),
    Checkbox,
    Cancel,
}

struct ActionRowSpec {
    action: ConflictAction,
    label: &'static str,
    detail: String,
    hotkey: &'static str,
}

enum HeaderSubline {
    Folder(String),
    FileDiff {
        src_text: String,
        dst_text: String,
        lead: DiffLead,
    },
}

struct DialogState {
    owner_hwnd: *mut c_void,
    owner_restored: bool,
    scale: f32,
    theme: ConflictTheme,
    item_name: String,
    counter: String,
    subline: HeaderSubline,
    dest_label: String,
    rows: [ActionRowSpec; 3],
    selected: usize,
    hovered: HitTarget,
    pressed: HitTarget,
    show_apply_all: bool,
    apply_label: String,
    apply_all: bool,
    f_title: *mut c_void,
    f_row: *mut c_void,
    f_row_sel: *mut c_void,
    f_detail: *mut c_void,
    f_mono: *mut c_void,
    f_icon: *mut c_void,
    rc_rows: [Rect; 3],
    rc_check: Rect,
    rc_cancel: Rect,
    result: ConflictPromptResult,
    done: bool,
}

impl Drop for DialogState {
    fn drop(&mut self) {
        unsafe {
            for f in [
                self.f_title,
                self.f_row,
                self.f_row_sel,
                self.f_detail,
                self.f_mono,
                self.f_icon,
            ] {
                if !f.is_null() {
                    DeleteObject(f);
                }
            }
        }
    }
}

impl DialogState {
    fn px(&self, v: f32) -> i32 {
        (v * self.scale).round() as i32
    }

    fn compute_layout(&mut self, w: i32, h: i32) {
        let hdr_h = self.px(HDR_H_DIP);
        let foot_h = self.px(FOOT_H_DIP);
        let foot_top = h - foot_h;
        let row_h = self.px(ROW_H_DIP);
        let list_top = hdr_h + 1 + self.px(LIST_PAD_Y_DIP);

        for (i, row) in self.rc_rows.iter_mut().take(3).enumerate() {
            let y = list_top + (i as i32) * row_h;
            *row = Rect {
                left: 0,
                top: y,
                right: w,
                bottom: y + row_h,
            };
        }

        let pad = self.px(PAD_X_DIP);
        let cancel_w = self.px(CANCEL_W_DIP);
        self.rc_cancel = Rect {
            left: w - pad - cancel_w,
            top: foot_top,
            right: w - pad,
            bottom: h,
        };

        if self.show_apply_all {
            self.rc_check = Rect {
                left: pad,
                top: foot_top,
                right: self.rc_cancel.left - self.px(8.0),
                bottom: h,
            };
        } else {
            self.rc_check = Rect::default();
        }
    }

    fn hit_test(&self, x: i32, y: i32) -> HitTarget {
        for (i, &row) in self.rc_rows.iter().take(3).enumerate() {
            if pt_in(x, y, row) {
                return HitTarget::Row(i);
            }
        }
        if self.show_apply_all && pt_in(x, y, self.rc_check) {
            HitTarget::Checkbox
        } else if pt_in(x, y, self.rc_cancel) {
            HitTarget::Cancel
        } else {
            HitTarget::None
        }
    }

    fn restore_owner(&mut self) {
        if !self.owner_restored && !self.owner_hwnd.is_null() {
            self.owner_restored = true;
            unsafe {
                EnableWindow(self.owner_hwnd, 1);
                let cur_tid = GetCurrentThreadId();
                let owner_tid = GetWindowThreadProcessId(self.owner_hwnd, std::ptr::null_mut());
                let attached = owner_tid != 0 && owner_tid != cur_tid
                    && AttachThreadInput(cur_tid, owner_tid, 1) != 0;
                SetForegroundWindow(self.owner_hwnd);
                SetActiveWindow(self.owner_hwnd);
                SetFocus(self.owner_hwnd);
                if attached {
                    AttachThreadInput(cur_tid, owner_tid, 0);
                }
            }
        }
    }

    fn finish(&mut self, hwnd: *mut c_void, action: ConflictAction) {
        self.result = ConflictPromptResult {
            action,
            apply_to_all: self.apply_all,
        };
        self.done = true;
        self.restore_owner();
        unsafe {
            DestroyWindow(hwnd);
        }
    }
}

unsafe fn fill_solid(dc: *mut c_void, rc: Rect, color: u32) {
    let br = CreateSolidBrush(color);
    FillRect(dc, &rc, br);
    DeleteObject(br);
}

unsafe fn frame_solid(dc: *mut c_void, rc: Rect, color: u32) {
    let br = CreateSolidBrush(color);
    FrameRect(dc, &rc, br);
    DeleteObject(br);
}

unsafe fn measure_w(dc: *mut c_void, font: *mut c_void, text: &str) -> i32 {
    SelectObject(dc, font);
    let w = wide_slice(text);
    let mut sz = Size::default();
    if GetTextExtentPoint32W(dc, w.as_ptr(), w.len() as i32, &mut sz) != 0 {
        sz.cx
    } else {
        0
    }
}

unsafe fn draw_str(
    dc: *mut c_void,
    font: *mut c_void,
    color: u32,
    text: &str,
    mut rc: Rect,
    flags: u32,
) {
    SelectObject(dc, font);
    SetTextColor(dc, color);
    let w = wide_slice(text);
    DrawTextW(dc, w.as_ptr(), w.len() as i32, &mut rc, flags | DT_NOPREFIX);
}

unsafe fn draw_subline(dc: *mut c_void, st: &DialogState, rc: Rect) {
    let c = st.theme.colors;
    match &st.subline {
        HeaderSubline::Folder(txt) => {
            draw_str(
                dc,
                st.f_detail,
                c.muted,
                txt,
                rc,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
            );
        }
        HeaderSubline::FileDiff {
            src_text,
            dst_text,
            lead,
        } => {
            let arrow = "  →  ";
            let same_tail = if *lead == DiffLead::Equal { "  (same)" } else { "" };

            let w_src = measure_w(dc, st.f_mono, src_text);
            let w_arr = measure_w(dc, st.f_mono, arrow);
            let w_dst = measure_w(dc, st.f_mono, dst_text);
            let w_same = if same_tail.is_empty() {
                0
            } else {
                measure_w(dc, st.f_detail, same_tail)
            };

            let avail = rc.right - rc.left;
            if w_src + w_arr + w_dst + w_same <= avail {
                let src_col = if *lead == DiffLead::Incoming {
                    c.text
                } else {
                    c.muted
                };
                let dst_col = if *lead == DiffLead::Existing {
                    c.text
                } else {
                    c.muted
                };
                let arr_col = mix_color(c.muted, c.border, 0.35);

                let mut x = rc.left;
                draw_str(
                    dc,
                    st.f_mono,
                    src_col,
                    src_text,
                    Rect { left: x, top: rc.top, right: x + w_src + 2, bottom: rc.bottom },
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE,
                );
                x += w_src;

                draw_str(
                    dc,
                    st.f_mono,
                    arr_col,
                    arrow,
                    Rect { left: x, top: rc.top, right: x + w_arr + 2, bottom: rc.bottom },
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE,
                );
                x += w_arr;

                draw_str(
                    dc,
                    st.f_mono,
                    dst_col,
                    dst_text,
                    Rect { left: x, top: rc.top, right: x + w_dst + 2, bottom: rc.bottom },
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE,
                );
                x += w_dst;

                if !same_tail.is_empty() {
                    draw_str(
                        dc,
                        st.f_detail,
                        c.muted,
                        same_tail,
                        Rect { left: x, top: rc.top, right: rc.right, bottom: rc.bottom },
                        DT_LEFT | DT_VCENTER | DT_SINGLELINE,
                    );
                }
            } else {
                let full = format!("{src_text}{arrow}{dst_text}{same_tail}");
                draw_str(
                    dc,
                    st.f_mono,
                    c.muted,
                    &full,
                    rc,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                );
            }
        }
    }
}

unsafe fn paint_dialog(hwnd: *mut c_void, st: &mut DialogState) {
    let mut ps = std::mem::zeroed::<PaintStruct>();
    let hdc = BeginPaint(hwnd, &mut ps);
    let mut cr = Rect::default();
    GetClientRect(hwnd, &mut cr);
    let w = (cr.right - cr.left).max(1);
    let h = (cr.bottom - cr.top).max(1);
    st.compute_layout(w, h);

    let mem_dc = CreateCompatibleDC(hdc);
    let bmp = CreateCompatibleBitmap(hdc, w, h);
    let old_bmp = SelectObject(mem_dc, bmp);

    let c = st.theme.colors;
    let pad = st.px(PAD_X_DIP);
    let hdr_h = st.px(HDR_H_DIP);
    let foot_h = st.px(FOOT_H_DIP);
    let foot_top = h - foot_h;

    fill_solid(mem_dc, Rect { left: 0, top: 0, right: w, bottom: foot_top }, c.main);
    fill_solid(mem_dc, Rect { left: 0, top: foot_top, right: w, bottom: h }, c.tabbar);
    fill_solid(mem_dc, Rect { left: 0, top: hdr_h, right: w, bottom: hdr_h + 1 }, c.border);
    fill_solid(mem_dc, Rect { left: 0, top: foot_top, right: w, bottom: foot_top + 1 }, c.border);
    SetBkMode(mem_dc, TRANSPARENT_BK);

    // Header: filename + quiet counter + diff subline
    let counter_w = if st.counter.is_empty() { 0 } else { st.px(52.0) };
    draw_str(
        mem_dc,
        st.f_title,
        c.text,
        &st.item_name,
        Rect {
            left: pad,
            top: st.px(11.0),
            right: w - pad - counter_w,
            bottom: st.px(32.0),
        },
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
    );
    if !st.counter.is_empty() {
        draw_str(
            mem_dc,
            st.f_mono,
            c.muted,
            &st.counter,
            Rect {
                left: w - pad - counter_w,
                top: st.px(12.0),
                right: w - pad,
                bottom: st.px(32.0),
            },
            DT_RIGHT | DT_VCENTER | DT_SINGLELINE,
        );
    }

    draw_subline(
        mem_dc,
        st,
        Rect {
            left: pad,
            top: st.px(33.0),
            right: w - pad,
            bottom: st.px(51.0),
        },
    );

    // Action rows: flat full-width rows, 2px left accent rail on selection
    let label_w = st.px(LABEL_COL_W_DIP);
    let key_w = st.px(20.0);
    let bar_w = st.px(2.5).max(2);
    let detail_sel_col = mix_color(c.muted, c.text, 0.45);

    for i in 0..3 {
        let rc = st.rc_rows[i];
        let spec = &st.rows[i];
        let is_sel = st.selected == i;
        let is_prs = st.pressed == HitTarget::Row(i) && st.hovered == HitTarget::Row(i);

        if is_sel {
            fill_solid(mem_dc, rc, if is_prs { c.hover } else { c.select });
            fill_solid(
                mem_dc,
                Rect {
                    left: 0,
                    top: rc.top + st.px(6.0),
                    right: bar_w,
                    bottom: rc.bottom - st.px(6.0),
                },
                c.accent,
            );
        }

        draw_str(
            mem_dc,
            if is_sel { st.f_row_sel } else { st.f_row },
            c.text,
            spec.label,
            Rect {
                left: pad,
                top: rc.top,
                right: pad + label_w,
                bottom: rc.bottom,
            },
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );
        draw_str(
            mem_dc,
            st.f_detail,
            if is_sel { detail_sel_col } else { c.muted },
            &spec.detail,
            Rect {
                left: pad + label_w + st.px(4.0),
                top: rc.top,
                right: w - pad - key_w - st.px(8.0),
                bottom: rc.bottom,
            },
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        );
        draw_str(
            mem_dc,
            st.f_mono,
            if is_sel { c.accent } else { c.muted },
            spec.hotkey,
            Rect {
                left: w - pad - key_w,
                top: rc.top,
                right: w - pad,
                bottom: rc.bottom,
            },
            DT_RIGHT | DT_VCENTER | DT_SINGLELINE,
        );
    }

    // Footer: Apply to remaining checkbox (multi-conflict) or destination hint + Esc Cancel
    if st.show_apply_all {
        let box_sz = st.px(13.0);
        let bx = st.rc_check.left;
        let by = st.rc_check.top + ((st.rc_check.bottom - st.rc_check.top) - box_sz) / 2;
        let box_rc = Rect { left: bx, top: by, right: bx + box_sz, bottom: by + box_sz };
        let hov = st.hovered == HitTarget::Checkbox;
        if st.apply_all {
            fill_solid(mem_dc, box_rc, c.accent);
            let chk = [0xE73Eu16];
            SelectObject(mem_dc, st.f_icon);
            SetTextColor(mem_dc, contrast_on(c.accent));
            let mut tr = box_rc;
            DrawTextW(mem_dc, chk.as_ptr(), 1, &mut tr, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
        } else {
            fill_solid(mem_dc, box_rc, if hov { c.hover } else { c.input });
            frame_solid(mem_dc, box_rc, if hov { c.muted } else { c.border });
        }
        draw_str(
            mem_dc,
            st.f_detail,
            if st.apply_all || hov { c.text } else { c.muted },
            &st.apply_label,
            Rect {
                left: box_rc.right + st.px(7.0),
                top: st.rc_check.top,
                right: st.rc_check.right,
                bottom: st.rc_check.bottom,
            },
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        );
    } else if !st.dest_label.is_empty() {
        draw_str(
            mem_dc,
            st.f_detail,
            c.muted,
            &st.dest_label,
            Rect {
                left: pad,
                top: foot_top,
                right: st.rc_cancel.left - st.px(8.0),
                bottom: h,
            },
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        );
    }

    let cancel_hov = st.hovered == HitTarget::Cancel;
    draw_str(
        mem_dc,
        st.f_detail,
        if cancel_hov { c.text } else { c.muted },
        "Esc  Cancel",
        st.rc_cancel,
        DT_RIGHT | DT_VCENTER | DT_SINGLELINE,
    );

    BitBlt(hdc, 0, 0, w, h, mem_dc, 0, 0, SRCCOPY);
    SelectObject(mem_dc, old_bmp);
    DeleteObject(bmp);
    DeleteDC(mem_dc);
    EndPaint(hwnd, &ps);
}

unsafe extern "system" fn conflict_wndproc(
    hwnd: *mut c_void,
    msg: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    if msg == WM_NCCREATE {
        let cs = &*(lparam as *const CreateStructW);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lp_create_params as isize);
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    if msg == WM_NCCALCSIZE {
        return 0;
    }
    if msg == WM_NCHITTEST {
        return HTCLIENT;
    }

    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut DialogState;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let st = &mut *ptr;

    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            paint_dialog(hwnd, st);
            0
        }
        WM_SETCURSOR => {
            if (lparam as u32 & 0xFFFF) == 1 {
                let id = if st.hovered != HitTarget::None {
                    IDC_HAND
                } else {
                    IDC_ARROW
                };
                SetCursor(LoadCursorW(std::ptr::null_mut(), id as *const u16));
                return 1;
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_MOUSEMOVE => {
            let x = (lparam as i32) as i16 as i32;
            let y = ((lparam as i32) >> 16) as i16 as i32;
            let hit = st.hit_test(x, y);
            let mut dirty = hit != st.hovered;
            st.hovered = hit;
            if let HitTarget::Row(i) = hit {
                if st.selected != i {
                    st.selected = i;
                    dirty = true;
                }
            }
            if dirty {
                InvalidateRect(hwnd, std::ptr::null(), 0);
            }
            0
        }
        WM_LBUTTONDOWN => {
            SetFocus(hwnd);
            let x = (lparam as i32) as i16 as i32;
            let y = ((lparam as i32) >> 16) as i16 as i32;
            let hit = st.hit_test(x, y);
            if hit == HitTarget::None {
                ReleaseCapture();
                SendMessageW(hwnd, WM_NCLBUTTONDOWN, HTCAPTION, 0);
                return 0;
            }
            st.pressed = hit;
            InvalidateRect(hwnd, std::ptr::null(), 0);
            0
        }
        WM_LBUTTONUP => {
            let x = (lparam as i32) as i16 as i32;
            let y = ((lparam as i32) >> 16) as i16 as i32;
            let hit = st.hit_test(x, y);
            if hit == st.pressed {
                match hit {
                    HitTarget::Row(i) => {
                        let act = st.rows[i].action;
                        st.finish(hwnd, act);
                        return 0;
                    }
                    HitTarget::Checkbox => {
                        st.apply_all = !st.apply_all;
                    }
                    HitTarget::Cancel => {
                        st.finish(hwnd, ConflictAction::Cancel);
                        return 0;
                    }
                    HitTarget::None => {}
                }
            }
            st.pressed = HitTarget::None;
            InvalidateRect(hwnd, std::ptr::null(), 0);
            0
        }
        WM_KEYDOWN => {
            let vk = wparam as u32;
            let shift = (GetKeyState(0x10) as u16 & 0x8000) != 0;
            match vk {
                VK_UP => {
                    st.selected = (st.selected + 2) % 3;
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
                VK_DOWN => {
                    st.selected = (st.selected + 1) % 3;
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
                VK_TAB => {
                    st.selected = if shift {
                        (st.selected + 2) % 3
                    } else {
                        (st.selected + 1) % 3
                    };
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
                VK_RETURN => {
                    let act = st.rows[st.selected].action;
                    st.finish(hwnd, act);
                }
                VK_ESCAPE => st.finish(hwnd, ConflictAction::Cancel),
                v if v == b'R' as u32 => st.finish(hwnd, ConflictAction::Replace),
                v if v == b'K' as u32 => st.finish(hwnd, ConflictAction::KeepBoth),
                v if v == b'S' as u32 => st.finish(hwnd, ConflictAction::Skip),
                v if (v == b'A' as u32 || v == VK_SPACE) && st.show_apply_all => {
                    st.apply_all = !st.apply_all;
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
                _ => {}
            }
            0
        }
        WM_CHAR => {
            if wparam == VK_ESCAPE as usize {
                st.finish(hwnd, ConflictAction::Cancel);
            }
            0
        }
        WM_CLOSE => {
            st.finish(hwnd, ConflictAction::Cancel);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

static REGISTER_ONCE: Once = Once::new();

pub fn prompt_conflict(
    owner_hwnd: *mut c_void,
    src: &Path,
    dst: &Path,
    is_move: bool,
    conflict_idx: usize,
    conflict_total: usize,
) -> ConflictPromptResult {
    let theme = current_theme();
    let today = local_now();
    let src_meta = inspect_item(src, today);
    let dst_meta = inspect_item(dst, today);
    let is_folder = src_meta.is_dir || dst_meta.is_dir;

    let item_name = dst
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| dst.display().to_string());

    let counter = if conflict_total > 1 {
        format!("{conflict_idx}/{conflict_total}")
    } else {
        String::new()
    };

    let subline = if is_folder {
        let msg = if dst_meta.folder_label.is_empty() {
            "Folder already exists at destination".to_string()
        } else {
            format!("Folder already exists in {}", dst_meta.folder_label)
        };
        HeaderSubline::Folder(msg)
    } else {
        HeaderSubline::FileDiff {
            src_text: build_side_summary(&src_meta),
            dst_text: build_side_summary(&dst_meta),
            lead: compare_lead(&src_meta, &dst_meta),
        }
    };

    let dest_label = if dst_meta.folder_label.is_empty() {
        if is_move { "Move".to_string() } else { "Copy".to_string() }
    } else if is_move {
        format!("Move to {}", dst_meta.folder_label)
    } else {
        format!("Copy to {}", dst_meta.folder_label)
    };

    let keep_name = keep_both_preview_name(dst, is_folder);
    let rows = [
        ActionRowSpec {
            action: ConflictAction::Replace,
            label: "Replace",
            detail: if is_folder {
                "Merge into existing folder".to_string()
            } else {
                "Overwrite existing file".to_string()
            },
            hotkey: "R",
        },
        ActionRowSpec {
            action: ConflictAction::KeepBoth,
            label: "Keep both",
            detail: keep_name,
            hotkey: "K",
        },
        ActionRowSpec {
            action: ConflictAction::Skip,
            label: "Skip",
            detail: "Leave existing untouched".to_string(),
            hotkey: "S",
        },
    ];

    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let cls_w = wide_null(DIALOG_CLASS);
        REGISTER_ONCE.call_once(|| {
            let wc = WndClassExW {
                cb_size: std::mem::size_of::<WndClassExW>() as u32,
                style: 0,
                lpfn_wnd_proc: Some(conflict_wndproc),
                cb_cls_extra: 0,
                cb_wnd_extra: 0,
                h_instance: hinst,
                h_icon: std::ptr::null_mut(),
                h_cursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW as *const u16),
                hbr_background: std::ptr::null_mut(),
                lpsz_menu_name: std::ptr::null(),
                lpsz_class_name: cls_w.as_ptr(),
                h_icon_sm: std::ptr::null_mut(),
            };
            RegisterClassExW(&wc);
        });

        let dpi = if !owner_hwnd.is_null() {
            let d = GetDpiForWindow(owner_hwnd);
            if d > 0 { d } else { 96 }
        } else {
            96
        };
        let scale = dpi as f32 / 96.0;
        let win_w = (SHEET_W_DIP * scale).round() as i32;
        let win_h = (SHEET_H_DIP * scale).round() as i32;

        let (x, y) = if !owner_hwnd.is_null() {
            let mut r = Rect::default();
            if GetWindowRect(owner_hwnd, &mut r) != 0 {
                let cx = r.left + (r.right - r.left - win_w) / 2;
                let cy = r.top + (r.bottom - r.top - win_h) / 2;
                (cx.max(20), cy.max(20))
            } else {
                (
                    (GetSystemMetrics(SM_CXSCREEN) - win_w) / 2,
                    (GetSystemMetrics(SM_CYSCREEN) - win_h) / 2,
                )
            }
        } else {
            (
                (GetSystemMetrics(SM_CXSCREEN) - win_w) / 2,
                (GetSystemMetrics(SM_CYSCREEN) - win_h) / 2,
            )
        };

        let ui_face = if theme.font_ui.trim().is_empty() {
            "Segoe UI"
        } else {
            theme.font_ui.as_str()
        };
        let mono_face = if theme.font_mono.trim().is_empty() {
            "Cascadia Mono"
        } else {
            theme.font_mono.as_str()
        };

        let remaining = conflict_total.saturating_sub(conflict_idx) + 1;
        let mut state = Box::new(DialogState {
            owner_hwnd,
            owner_restored: false,
            scale,
            theme: theme.clone(),
            item_name,
            counter,
            subline,
            dest_label,
            rows,
            selected: 0,
            hovered: HitTarget::None,
            pressed: HitTarget::None,
            show_apply_all: conflict_total > 1,
            apply_label: format!("Apply to all {remaining} conflicts"),
            apply_all: false,
            f_title: make_font(ui_face, (FONT_TITLE_DIP * scale).round() as i32, 600),
            f_row: make_font(ui_face, (FONT_ROW_DIP * scale).round() as i32, 400),
            f_row_sel: make_font(ui_face, (FONT_ROW_DIP * scale).round() as i32, 600),
            f_detail: make_font(ui_face, (FONT_DETAIL_DIP * scale).round() as i32, 400),
            f_mono: make_font(mono_face, (FONT_MONO_DIP * scale).round() as i32, 400),
            f_icon: make_font("Segoe Fluent Icons", (FONT_ICON_DIP * scale).round() as i32, 400),
            rc_rows: [Rect::default(); 3],
            rc_check: Rect::default(),
            rc_cancel: Rect::default(),
            result: ConflictPromptResult {
                action: ConflictAction::Cancel,
                apply_to_all: false,
            },
            done: false,
        });

        let title_w = wide_null("fastfm");
        let state_ptr: *mut DialogState = &mut *state;
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            cls_w.as_ptr(),
            title_w.as_ptr(),
            WS_POPUP | WS_THICKFRAME,
            x,
            y,
            win_w,
            win_h,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinst,
            state_ptr as *mut c_void,
        );

        if !hwnd.is_null() {
            let dark: i32 = if theme.is_dark { 1 } else { 0 };
            let cap_col = theme.colors.main;
            let brd_col = theme.colors.border;
            let corner = DWMWCP_ROUND;
            let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const i32 as *const c_void, 4);
            let _ = DwmSetWindowAttribute(hwnd, DWMWA_CAPTION_COLOR, &cap_col as *const u32 as *const c_void, 4);
            let _ = DwmSetWindowAttribute(hwnd, DWMWA_BORDER_COLOR, &brd_col as *const u32 as *const c_void, 4);
            let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &corner as *const u32 as *const c_void, 4);
            SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED,
            );

            let cur_tid = GetCurrentThreadId();
            let fg_hwnd = GetForegroundWindow();
            let fg_tid = if !fg_hwnd.is_null() {
                GetWindowThreadProcessId(fg_hwnd, std::ptr::null_mut())
            } else {
                0
            };
            let owner_tid = if !owner_hwnd.is_null() {
                GetWindowThreadProcessId(owner_hwnd, std::ptr::null_mut())
            } else {
                0
            };

            let att_fg = fg_tid != 0 && fg_tid != cur_tid
                && AttachThreadInput(cur_tid, fg_tid, 1) != 0;
            let att_owner = owner_tid != 0 && owner_tid != cur_tid && owner_tid != fg_tid
                && AttachThreadInput(cur_tid, owner_tid, 1) != 0;

            ShowWindow(hwnd, SW_SHOW);
            UpdateWindow(hwnd);
            BringWindowToTop(hwnd);
            SetForegroundWindow(hwnd);
            SetActiveWindow(hwnd);
            SetFocus(hwnd);

            if !owner_hwnd.is_null() {
                EnableWindow(owner_hwnd, 0);
            }

            if att_owner {
                AttachThreadInput(cur_tid, owner_tid, 0);
            }
            if att_fg {
                AttachThreadInput(cur_tid, fg_tid, 0);
            }

            let mut msg = Msg::default();
            loop {
                if std::ptr::read_volatile(&state.done) {
                    break;
                }
                let r = GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0);
                if r <= 0 {
                    break;
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        state.restore_owner();

        state.result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_plan_conflicts_apply_to_all_and_same_dir() {
        let base = std::env::temp_dir().join(format!("fastfm_conf_{}", std::process::id()));
        let src_dir = base.join("src");
        let dst_dir = base.join("dst");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&src_dir).unwrap();
        std::fs::create_dir_all(&dst_dir).unwrap();

        let s1 = src_dir.join("a.txt");
        let s2 = src_dir.join("b.txt");
        let s3 = src_dir.join("c.txt");
        std::fs::write(&s1, b"new_a").unwrap();
        std::fs::write(&s2, b"new_b").unwrap();
        std::fs::write(&s3, b"new_c").unwrap();
        std::fs::write(dst_dir.join("a.txt"), b"old_a").unwrap();
        std::fs::write(dst_dir.join("b.txt"), b"old_b").unwrap();

        let mut prompts = 0usize;
        let plan = plan_conflicts_with(&[s1.clone(), s2.clone(), s3.clone()], &dst_dir, false, |_, _, idx, tot| {
            prompts += 1;
            assert_eq!(idx, 1);
            assert_eq!(tot, 2);
            ConflictPromptResult { action: ConflictAction::Replace, apply_to_all: true }
        }).unwrap();
        assert_eq!(prompts, 1);
        assert_eq!(plan.len(), 3);
        assert!(plan[0].replace);
        assert!(plan[1].replace);
        assert!(!plan[2].replace);

        let plan_skip = plan_conflicts_with(&[s1.clone(), s2.clone(), s3.clone()], &dst_dir, true, |_, _, _, _| {
            ConflictPromptResult { action: ConflictAction::Skip, apply_to_all: true }
        }).unwrap();
        assert_eq!(plan_skip.len(), 1);
        assert_eq!(plan_skip[0].src, s3);

        let plan_cancel = plan_conflicts_with(std::slice::from_ref(&s1), &dst_dir, false, |_, _, _, _| {
            ConflictPromptResult { action: ConflictAction::Cancel, apply_to_all: false }
        });
        assert!(plan_cancel.is_none());

        let mut same_prompts = 0usize;
        let plan_same = plan_conflicts_with(std::slice::from_ref(&s1), &src_dir, false, |_, _, _, _| {
            same_prompts += 1;
            ConflictPromptResult { action: ConflictAction::Cancel, apply_to_all: false }
        }).unwrap();
        assert_eq!(same_prompts, 0);
        assert_eq!(plan_same.len(), 1);
        assert!(!plan_same[0].replace);

        assert_eq!(keep_both_preview_name(&dst_dir.join("a.txt"), false), "a - Copy.txt");
        std::fs::write(dst_dir.join("a - Copy.txt"), b"dup").unwrap();
        assert_eq!(keep_both_preview_name(&dst_dir.join("a.txt"), false), "a - Copy (2).txt");

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn test_compact_date_and_diff_lead() {
        let today = SystemTime {
            year: 2026,
            month: 12,
            day: 31,
            day_of_week: 4,
            hour: 19,
            minute: 53,
            second: 0,
            milliseconds: 0,
        };
        let same_day = SystemTime { hour: 14, minute: 5, ..today };
        let same_year = SystemTime { month: 11, day: 8, hour: 9, minute: 30, ..today };
        let prev_year = SystemTime { year: 2025, month: 4, day: 2, hour: 18, minute: 45, ..today };

        assert_eq!(format_systemtime_compact(same_day, today), "Today 14:05");
        assert_eq!(format_systemtime_compact(same_year, today), "Nov 08, 09:30");
        assert_eq!(format_systemtime_compact(prev_year, today), "2025-04-02 18:45");

        let a = ItemMeta {
            is_dir: false,
            size: 100,
            mtime_ft: 100_000_000,
            size_text: "100 B".into(),
            date_text: "Today 14:05".into(),
            folder_label: "A".into(),
        };
        let b = ItemMeta {
            is_dir: false,
            size: 50,
            mtime_ft: 50_000_000,
            size_text: "50 B".into(),
            date_text: "Today 14:00".into(),
            folder_label: "B".into(),
        };
        assert_eq!(compare_lead(&a, &b), DiffLead::Incoming);
        assert_eq!(compare_lead(&b, &a), DiffLead::Existing);
        assert_eq!(compare_lead(&a, &a), DiffLead::Equal);
    }

    #[test]
    fn test_contrast_on() {
        assert_eq!(contrast_on(0x00FF_FFFF), 0x0018_1614);
        assert_eq!(contrast_on(0x0010_1010), 0x00FF_FFFF);
    }
}