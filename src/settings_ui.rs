use crate::config::{rgb, AppConfig, PRESETS};
use crate::shell_int;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use windows::Win32::Foundation::HWND;

pub const WM_APP_SETTINGS_CHANGED: u32 = 0x805B;
pub const WM_APP_OPEN_CONFIG_FILE: u32 = 0x805C;

static SETTINGS_HWND: AtomicIsize = AtomicIsize::new(0);
static CLASS_REGISTERED: AtomicBool = AtomicBool::new(false);

const WIN_W_DIP: f32 = 620.0;
const WIN_H_DIP: f32 = 474.0;
const NAV_W_DIP: f32 = 142.0;
const FOOT_H_DIP: f32 = 42.0;

const GWLP_USERDATA: i32 = -21;
const CS_HREDRAW: u32 = 0x0002;
const CS_VREDRAW: u32 = 0x0001;
const WS_OVERLAPPED: u32 = 0x0000_0000;
const WS_CAPTION: u32 = 0x00C0_0000;
const WS_SYSMENU: u32 = 0x0008_0000;
const SW_SHOW: i32 = 5;
const SW_RESTORE: i32 = 9;
const SWP_NOZORDER: u32 = 0x0004;
const SWP_NOSIZE: u32 = 0x0001;

const WM_DESTROY: u32 = 0x0002;
const WM_PAINT: u32 = 0x000F;
const WM_CLOSE: u32 = 0x0010;
const WM_ERASEBKGND: u32 = 0x0014;
const WM_SETCURSOR: u32 = 0x0020;
const WM_KEYDOWN: u32 = 0x0100;
const WM_MOUSEMOVE: u32 = 0x0200;
const WM_LBUTTONDOWN: u32 = 0x0201;
const WM_MOUSELEAVE: u32 = 0x02A3;
const WM_DPICHANGED: u32 = 0x02E0;

const VK_ESCAPE: usize = 0x1B;
const TME_LEAVE: u32 = 0x0002;
const HTCLIENT: isize = 1;
const IDC_ARROW: usize = 32512;
const IDC_HAND: usize = 32649;

const TRANSPARENT: i32 = 1;
const SRCCOPY: u32 = 0x00CC_0020;
const NULL_PEN: i32 = 8;
const PS_SOLID: i32 = 0;
const DEFAULT_CHARSET: u32 = 1;
const CLEARTYPE_QUALITY: u32 = 5;
const FW_NORMAL: i32 = 400;
const FW_SEMIBOLD: i32 = 600;

const DT_LEFT: u32 = 0x0000;
const DT_CENTER: u32 = 0x0001;
const DT_RIGHT: u32 = 0x0002;
const DT_VCENTER: u32 = 0x0004;
const DT_SINGLELINE: u32 = 0x0020;
const DT_NOPREFIX: u32 = 0x0800;
const DT_END_ELLIPSIS: u32 = 0x8000;

const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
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
struct TrackMouseEvent {
    cb_size: u32,
    dw_flags: u32,
    hwnd_track: *mut c_void,
    dw_hover_time: u32,
}

#[allow(non_snake_case, clashing_extern_declarations)]
#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(lpModuleName: *const u16) -> *mut c_void;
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
    fn DefWindowProcW(hwnd: *mut c_void, msg: u32, wParam: usize, lParam: isize) -> isize;
    fn GetWindowLongPtrW(hwnd: *mut c_void, nIndex: i32) -> isize;
    fn SetWindowLongPtrW(hwnd: *mut c_void, nIndex: i32, dwNewLong: isize) -> isize;
    fn ShowWindow(hwnd: *mut c_void, nCmdShow: i32) -> i32;
    fn IsIconic(hwnd: *mut c_void) -> i32;
    fn SetForegroundWindow(hwnd: *mut c_void) -> i32;
    fn DestroyWindow(hwnd: *mut c_void) -> i32;
    fn InvalidateRect(hwnd: *mut c_void, lpRect: *const Rect, bErase: i32) -> i32;
    fn GetClientRect(hwnd: *mut c_void, lpRect: *mut Rect) -> i32;
    fn GetWindowRect(hwnd: *mut c_void, lpRect: *mut Rect) -> i32;
    fn AdjustWindowRectExForDpi(
        lpRect: *mut Rect,
        dwStyle: u32,
        bMenu: i32,
        dwExStyle: u32,
        dpi: u32,
    ) -> i32;
    fn SetWindowPos(
        hwnd: *mut c_void,
        hwndInsertAfter: *mut c_void,
        x: i32,
        y: i32,
        cx: i32,
        cy: i32,
        uFlags: u32,
    ) -> i32;
    fn GetDpiForWindow(hwnd: *mut c_void) -> u32;
    fn BeginPaint(hwnd: *mut c_void, lpPaint: *mut PaintStruct) -> *mut c_void;
    fn EndPaint(hwnd: *mut c_void, lpPaint: *const PaintStruct) -> i32;
    fn FillRect(hdc: *mut c_void, lprc: *const Rect, hbr: *mut c_void) -> i32;
    fn DrawTextW(
        hdc: *mut c_void,
        lpchText: *const u16,
        cchText: i32,
        lprc: *mut Rect,
        format: u32,
    ) -> i32;
    fn LoadCursorW(hInstance: *mut c_void, lpCursorName: *const u16) -> *mut c_void;
    fn LoadIconW(hInstance: *mut c_void, lpIconName: *const u16) -> *mut c_void;
    fn SetCursor(hCursor: *mut c_void) -> *mut c_void;
    fn TrackMouseEvent(lpEventTrack: *mut TrackMouseEvent) -> i32;
    fn PostMessageW(hwnd: *mut c_void, msg: u32, wParam: usize, lParam: isize) -> i32;
}

#[allow(non_snake_case, clashing_extern_declarations)]
#[link(name = "gdi32")]
extern "system" {
    fn CreateCompatibleDC(hdc: *mut c_void) -> *mut c_void;
    fn DeleteDC(hdc: *mut c_void) -> i32;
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
    fn CreateSolidBrush(color: u32) -> *mut c_void;
    fn CreatePen(iStyle: i32, cWidth: i32, color: u32) -> *mut c_void;
    fn GetStockObject(i: i32) -> *mut c_void;
    fn SelectObject(hdc: *mut c_void, h: *mut c_void) -> *mut c_void;
    fn DeleteObject(ho: *mut c_void) -> i32;
    fn RoundRect(
        hdc: *mut c_void,
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
        width: i32,
        height: i32,
    ) -> i32;
    fn Ellipse(hdc: *mut c_void, left: i32, top: i32, right: i32, bottom: i32) -> i32;
    fn SetBkMode(hdc: *mut c_void, mode: i32) -> i32;
    fn SetTextColor(hdc: *mut c_void, color: u32) -> u32;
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
}

#[allow(non_snake_case, clashing_extern_declarations)]
#[link(name = "dwmapi")]
extern "system" {
    fn DwmSetWindowAttribute(
        hwnd: *mut c_void,
        dwAttribute: u32,
        pvAttribute: *const c_void,
        cbAttribute: u32,
    ) -> i32;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Category {
    Appearance,
    Behavior,
    Performance,
    Windows,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ControlId {
    TabAppearance,
    TabBehavior,
    TabPerformance,
    TabWindows,
    Theme(usize),
    CustomColor(u8),
    Density(u8),
    FontDec,
    FontInc,
    ToggleSidebar,
    ToggleStatusbar,
    ToggleHidden,
    ToggleSingleClick,
    ToggleConfirmDelete,
    ToggleMftSizes,
    CopyThreads(usize),
    ToggleDefaultFm,
    ToggleShellMenu,
    BtnOpenConfig,
    BtnResetDefaults,
    BtnClose,
}

struct HitBox {
    id: ControlId,
    rc: Rect,
}

struct SettingsState {
    hwnd: *mut c_void,
    owner: *mut c_void,
    dpi: f32,
    cfg: AppConfig,
    cat: Category,
    is_default_fm: bool,
    is_shell_menu: bool,
    hovered: Option<ControlId>,
    mouse_tracked: bool,
    status_msg: String,
    status_err: bool,
    hits: Vec<HitBox>,
    f_title: *mut c_void,
    f_body: *mut c_void,
    f_bold: *mut c_void,
    f_small: *mut c_void,
}

impl SettingsState {
    fn px(&self, dip: f32) -> i32 {
        (dip * self.dpi / 96.0).round() as i32
    }

    unsafe fn rebuild_fonts(&mut self) {
        for f in [&mut self.f_title, &mut self.f_body, &mut self.f_bold, &mut self.f_small] {
            if !f.is_null() {
                DeleteObject(*f);
                *f = std::ptr::null_mut();
            }
        }
        let face = wide(&self.cfg.font_ui);
        let mk = |dip: f32, weight: i32| {
            let h = -((dip * self.dpi / 96.0).round() as i32).max(10);
            CreateFontW(
                h, 0, 0, 0, weight, 0, 0, 0, DEFAULT_CHARSET, 0, 0, CLEARTYPE_QUALITY, 0,
                face.as_ptr(),
            )
        };
        self.f_title = mk(15.0, FW_SEMIBOLD);
        self.f_body = mk(13.0, FW_NORMAL);
        self.f_bold = mk(13.0, FW_SEMIBOLD);
        self.f_small = mk(11.5, FW_NORMAL);
    }

    unsafe fn apply_dwm_dark(&self) {
        let dark: i32 = if self.cfg.is_dark { 1 } else { 0 };
        let _ = DwmSetWindowAttribute(
            self.hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark as *const i32 as *const c_void,
            std::mem::size_of::<i32>() as u32,
        );
    }

    fn save_and_notify(&mut self, msg: impl Into<String>) {
        match self.cfg.save() {
            Ok(_) => {
                self.status_msg = msg.into();
                self.status_err = false;
                unsafe {
                    self.apply_dwm_dark();
                    self.rebuild_fonts();
                    if !self.owner.is_null() {
                        PostMessageW(self.owner, WM_APP_SETTINGS_CHANGED, 0, 0);
                    }
                    InvalidateRect(self.hwnd, std::ptr::null(), 0);
                }
            }
            Err(e) => {
                self.status_msg = e;
                self.status_err = true;
                unsafe { InvalidateRect(self.hwnd, std::ptr::null(), 0); }
            }
        }
    }

    fn handle_click(&mut self, id: ControlId) {
        match id {
            ControlId::TabAppearance => self.cat = Category::Appearance,
            ControlId::TabBehavior => self.cat = Category::Behavior,
            ControlId::TabPerformance => self.cat = Category::Performance,
            ControlId::TabWindows => {
                self.cat = Category::Windows;
                self.is_default_fm = shell_int::is_default_file_manager();
                self.is_shell_menu = shell_int::is_shell_menu_installed();
            }
            ControlId::Theme(idx) => {
                if let Some(&name) = PRESETS.get(idx) {
                    self.cfg.apply_preset(name);
                    self.save_and_notify(format!("Theme: {name}"));
                    return;
                }
            }
            ControlId::CustomColor(slot) => {
                let current = self.cfg.custom_color_slot(slot);
                let seed = [
                    self.cfg.colors.main,
                    self.cfg.colors.surface,
                    self.cfg.colors.accent,
                    self.cfg.colors.text,
                    self.cfg.colors.dir,
                    self.cfg.colors.zip,
                ];
                if let Some(picked) = pick_native_color(self.hwnd, current, &seed) {
                    let label = match slot {
                        0 => "Main",
                        1 => "Surface",
                        2 => "Accent",
                        3 => "Text",
                        _ => "Folders",
                    };
                    self.cfg.set_custom_color(slot, picked);
                    self.save_and_notify(format!("Custom {label}"));
                }
                return;
            }
            ControlId::Density(d) => {
                self.cfg.row_height = match d {
                    0 => 24.0,
                    2 => 34.0,
                    _ => 28.0,
                };
                self.save_and_notify(format!("Row height: {:.0} px", self.cfg.row_height));
                return;
            }
            ControlId::FontDec => {
                self.cfg.font_size = (self.cfg.font_size - 0.5).clamp(10.0, 18.0);
                self.save_and_notify(format!("Font size: {:.1} px", self.cfg.font_size));
                return;
            }
            ControlId::FontInc => {
                self.cfg.font_size = (self.cfg.font_size + 0.5).clamp(10.0, 18.0);
                self.save_and_notify(format!("Font size: {:.1} px", self.cfg.font_size));
                return;
            }
            ControlId::ToggleSidebar => {
                self.cfg.show_sidebar = !self.cfg.show_sidebar;
                self.save_and_notify("Saved");
                return;
            }
            ControlId::ToggleStatusbar => {
                self.cfg.show_statusbar = !self.cfg.show_statusbar;
                self.save_and_notify("Saved");
                return;
            }
            ControlId::ToggleHidden => {
                self.cfg.show_hidden = !self.cfg.show_hidden;
                self.save_and_notify("Saved");
                return;
            }
            ControlId::ToggleSingleClick => {
                self.cfg.single_click_open = !self.cfg.single_click_open;
                self.save_and_notify("Saved");
                return;
            }
            ControlId::ToggleConfirmDelete => {
                self.cfg.confirm_delete = !self.cfg.confirm_delete;
                self.save_and_notify("Saved");
                return;
            }
            ControlId::ToggleMftSizes => {
                self.cfg.enable_mft_sizes = !self.cfg.enable_mft_sizes;
                self.save_and_notify("Saved");
                return;
            }
            ControlId::CopyThreads(n) => {
                self.cfg.copy_threads = n;
                let s = if n == 0 { "Auto".to_string() } else { format!("{n}T") };
                self.save_and_notify(format!("Copy threads: {s}"));
                return;
            }
            ControlId::ToggleDefaultFm => {
                let exe = std::env::current_exe()
                    .unwrap_or_else(|_| std::path::PathBuf::from("fastfm.exe"));
                let res = if self.is_default_fm {
                    shell_int::uninstall_default_file_manager()
                } else {
                    shell_int::install_default_file_manager(&exe)
                };
                self.is_default_fm = shell_int::is_default_file_manager();
                match res {
                    Ok(()) => {
                        self.status_err = false;
                        self.status_msg = if self.is_default_fm {
                            "Default file manager enabled (HKCU)".into()
                        } else {
                            "Restored Windows Explorer".into()
                        };
                    }
                    Err(e) => {
                        self.status_err = true;
                        self.status_msg = e;
                    }
                }
            }
            ControlId::ToggleShellMenu => {
                let exe = std::env::current_exe()
                    .unwrap_or_else(|_| std::path::PathBuf::from("fastfm.exe"));
                let res = if self.is_shell_menu {
                    shell_int::uninstall_shell_menu()
                } else {
                    shell_int::install_shell_menu(&exe)
                };
                self.is_shell_menu = shell_int::is_shell_menu_installed();
                match res {
                    Ok(()) => {
                        self.status_err = false;
                        self.status_msg = if self.is_shell_menu {
                            "Context menu installed".into()
                        } else {
                            "Context menu removed".into()
                        };
                    }
                    Err(e) => {
                        self.status_err = true;
                        self.status_msg = e;
                    }
                }
            }
            ControlId::BtnOpenConfig => {
                if !self.owner.is_null() {
                    unsafe { PostMessageW(self.owner, WM_APP_OPEN_CONFIG_FILE, 0, 0); }
                }
                self.status_msg = "Opened config.toml".into();
                self.status_err = false;
            }
            ControlId::BtnResetDefaults => {
                self.cfg = AppConfig::from_preset("graphite");
                self.save_and_notify("Defaults restored");
                return;
            }
            ControlId::BtnClose => unsafe {
                DestroyWindow(self.hwnd);
                return;
            },
        }
        unsafe { InvalidateRect(self.hwnd, std::ptr::null(), 0); }
    }

    unsafe fn paint(&mut self, hdc: *mut c_void) {
        let mut rc = Rect::default();
        GetClientRect(self.hwnd, &mut rc);
        let w = (rc.right - rc.left).max(1);
        let h = (rc.bottom - rc.top).max(1);

        let mem_dc = CreateCompatibleDC(hdc);
        let bmp = CreateCompatibleBitmap(hdc, w, h);
        let old_bmp = SelectObject(mem_dc, bmp);

        self.hits.clear();
        let c = self.cfg.colors;
        let nav_w = self.px(NAV_W_DIP);
        let foot_h = self.px(FOOT_H_DIP);
        let body_h = (h - foot_h).max(1);

        // Flat surfaces matching fastfm main window
        fill_solid(mem_dc, Rect { left: 0, top: 0, right: nav_w, bottom: body_h }, c.sidebar);
        fill_solid(mem_dc, Rect { left: nav_w, top: 0, right: w, bottom: body_h }, c.main);
        fill_solid(mem_dc, Rect { left: 0, top: body_h, right: w, bottom: h }, c.tabbar);
        fill_solid(mem_dc, Rect { left: nav_w, top: 0, right: nav_w + 1, bottom: body_h }, c.border);
        fill_solid(mem_dc, Rect { left: 0, top: body_h, right: w, bottom: body_h + 1 }, c.border);

        SetBkMode(mem_dc, TRANSPARENT);

        // Left rail items (flat + 2px accent bar on active)
        let tabs = [
            (Category::Appearance, ControlId::TabAppearance, "Appearance"),
            (Category::Behavior, ControlId::TabBehavior, "Behavior"),
            (Category::Performance, ControlId::TabPerformance, "Performance"),
            (Category::Windows, ControlId::TabWindows, "Windows"),
        ];
        let mut ty = self.px(14.0);
        let tab_h = self.px(30.0);
        for (cat, cid, label) in tabs {
            let trc = Rect { left: self.px(8.0), top: ty, right: nav_w - self.px(8.0), bottom: ty + tab_h };
            let active = self.cat == cat;
            let hov = self.hovered == Some(cid);
            if active {
                draw_round(mem_dc, trc, self.px(4.0), c.select, None);
                fill_solid(
                    mem_dc,
                    Rect {
                        left: trc.left + self.px(2.0),
                        top: trc.top + self.px(6.0),
                        right: trc.left + self.px(4.5),
                        bottom: trc.bottom - self.px(6.0),
                    },
                    c.accent,
                );
            } else if hov {
                draw_round(mem_dc, trc, self.px(4.0), c.hover, None);
            }
            draw_str(
                mem_dc,
                if active { self.f_bold } else { self.f_body },
                if active { c.text } else { c.muted },
                label,
                Rect { left: trc.left + self.px(12.0), top: trc.top, right: trc.right - self.px(6.0), bottom: trc.bottom },
                DT_LEFT | DT_VCENTER | DT_SINGLELINE,
            );
            self.hits.push(HitBox { id: cid, rc: trc });
            ty += tab_h + self.px(3.0);
        }

        // Content column
        let cx = nav_w + self.px(22.0);
        let cw = (w - cx - self.px(22.0)).max(120);
        let mut y = self.px(16.0);

        match self.cat {
            Category::Appearance => {
                self.draw_section_header(mem_dc, cx, &mut y, cw, "Theme");

                // 4x3 compact two-tone swatches (10 presets + Custom card)
                let cols = 3;
                let gap = self.px(5.0);
                let cell_w = (cw - gap * (cols - 1)) / cols;
                let cell_h = self.px(27.0);
                for (i, &name) in PRESETS.iter().enumerate() {
                    let col = (i as i32) % cols;
                    let row = (i as i32) / cols;
                    let rx = cx + col * (cell_w + gap);
                    let ry = y + row * (cell_h + gap);
                    let brc = Rect { left: rx, top: ry, right: rx + cell_w, bottom: ry + cell_h };
                    let cid = ControlId::Theme(i);
                    let active = self.cfg.theme_name == name;
                    let hov = self.hovered == Some(cid);
                    let bg = if active { c.select } else if hov { c.hover } else { c.surface };
                    let bd = if active { c.accent } else { c.border };
                    draw_round(mem_dc, brc, self.px(4.0), bg, Some(bd));

                    // Two-tone swatch: theme main bg + accent
                    let pcfg = AppConfig::from_preset(name);
                    let sw = self.px(12.0);
                    let sx = rx + self.px(8.0);
                    let sy = ry + (cell_h - sw) / 2;
                    fill_solid(mem_dc, Rect { left: sx, top: sy, right: sx + sw / 2, bottom: sy + sw }, pcfg.colors.main);
                    fill_solid(mem_dc, Rect { left: sx + sw / 2, top: sy, right: sx + sw, bottom: sy + sw }, pcfg.colors.accent);
                    draw_outline(mem_dc, Rect { left: sx, top: sy, right: sx + sw, bottom: sy + sw }, c.border);

                    let cap = capitalize(name);
                    draw_str(
                        mem_dc,
                        if active { self.f_bold } else { self.f_small },
                        c.text,
                        &cap,
                        Rect { left: sx + sw + self.px(7.0), top: ry, right: brc.right - self.px(4.0), bottom: brc.bottom },
                        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                    );
                    self.hits.push(HitBox { id: cid, rc: brc });
                }

                // Span remaining cells on last row with Custom theme indicator (opens Accent picker)
                let custom_active = self.cfg.theme_name == "custom";
                let last_row = (PRESETS.len() as i32) / cols;
                let cust_col = (PRESETS.len() as i32) % cols;
                if cust_col > 0 {
                    let rx = cx + cust_col * (cell_w + gap);
                    let ry = y + last_row * (cell_h + gap);
                    let span_cols = cols - cust_col;
                    let span_w = cell_w * span_cols + gap * (span_cols - 1);
                    let brc = Rect { left: rx, top: ry, right: rx + span_w, bottom: ry + cell_h };
                    let cid = ControlId::CustomColor(2);
                    let hov = self.hovered == Some(cid);
                    let bg = if custom_active { c.select } else if hov { c.hover } else { c.surface };
                    let bd = if custom_active { c.accent } else { c.border };
                    draw_round(mem_dc, brc, self.px(4.0), bg, Some(bd));

                    let sw = self.px(12.0);
                    let sx = rx + self.px(8.0);
                    let sy = ry + (cell_h - sw) / 2;
                    fill_solid(mem_dc, Rect { left: sx, top: sy, right: sx + sw / 2, bottom: sy + sw }, c.main);
                    fill_solid(mem_dc, Rect { left: sx + sw / 2, top: sy, right: sx + sw, bottom: sy + sw }, c.accent);
                    draw_outline(mem_dc, Rect { left: sx, top: sy, right: sx + sw, bottom: sy + sw }, c.border);

                    let label = if custom_active { "Custom (Active)" } else { "Custom..." };
                    draw_str(
                        mem_dc,
                        if custom_active { self.f_bold } else { self.f_small },
                        c.text,
                        label,
                        Rect { left: sx + sw + self.px(7.0), top: ry, right: brc.right - self.px(4.0), bottom: brc.bottom },
                        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                    );
                    self.hits.push(HitBox { id: cid, rc: brc });
                }

                let rows = (PRESETS.len() as i32 + cols - 1) / cols;
                y += rows * (cell_h + gap) + self.px(6.0);

                // 5-swatch native Win32 color picker strip
                let slots: [(u8, &str, u32); 5] = [
                    (0, "Main", c.main),
                    (1, "Surface", c.surface),
                    (2, "Accent", c.accent),
                    (3, "Text", c.text),
                    (4, "Folders", c.dir),
                ];
                let scol_w = (cw - gap * 4) / 5;
                let sh = self.px(25.0);
                for (idx, &(slot, label, col_val)) in slots.iter().enumerate() {
                    let rx = cx + (idx as i32) * (scol_w + gap);
                    let brc = Rect { left: rx, top: y, right: rx + scol_w, bottom: y + sh };
                    let cid = ControlId::CustomColor(slot);
                    let hov = self.hovered == Some(cid);
                    let bg = if hov { c.hover } else { c.surface };
                    let bd = if hov || custom_active { c.accent } else { c.border };
                    draw_round(mem_dc, brc, self.px(4.0), bg, Some(bd));

                    let sw = self.px(11.0);
                    let sx = rx + self.px(6.0);
                    let sy = y + (sh - sw) / 2;
                    fill_solid(mem_dc, Rect { left: sx, top: sy, right: sx + sw, bottom: sy + sw }, col_val);
                    draw_outline(mem_dc, Rect { left: sx, top: sy, right: sx + sw, bottom: sy + sw }, c.border);

                    draw_str(
                        mem_dc,
                        self.f_small,
                        c.text,
                        label,
                        Rect { left: sx + sw + self.px(5.0), top: y, right: brc.right - self.px(3.0), bottom: brc.bottom },
                        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                    );
                    self.hits.push(HitBox { id: cid, rc: brc });
                }
                y += sh + self.px(10.0);

                let cur_d = if self.cfg.row_height <= 25.0 { 0 } else if self.cfg.row_height >= 32.0 { 2 } else { 1 };
                self.draw_segment_row(
                    mem_dc, cx, &mut y, cw, "Row height",
                    &[
                        (ControlId::Density(0), "Compact", cur_d == 0),
                        (ControlId::Density(1), "Normal", cur_d == 1),
                        (ControlId::Density(2), "Comfy", cur_d == 2),
                    ],
                );
                self.draw_stepper_row(
                    mem_dc, cx, &mut y, cw, "Font size",
                    &format!("{:.1} px", self.cfg.font_size),
                    ControlId::FontDec, ControlId::FontInc,
                );
                self.draw_toggle_row(mem_dc, cx, &mut y, cw, "Sidebar", "Ctrl+B", self.cfg.show_sidebar, ControlId::ToggleSidebar);
                self.draw_toggle_row(mem_dc, cx, &mut y, cw, "Status bar", "", self.cfg.show_statusbar, ControlId::ToggleStatusbar);
            }
            Category::Behavior => {
                self.draw_section_header(mem_dc, cx, &mut y, cw, "Behavior");
                self.draw_toggle_row(mem_dc, cx, &mut y, cw, "Show hidden files", "Windows hidden attribute", self.cfg.show_hidden, ControlId::ToggleHidden);
                self.draw_toggle_row(mem_dc, cx, &mut y, cw, "Single-click to open", "Ctrl / Shift still select", self.cfg.single_click_open, ControlId::ToggleSingleClick);
                self.draw_toggle_row(mem_dc, cx, &mut y, cw, "Confirm permanent delete", "Shift+Del", self.cfg.confirm_delete, ControlId::ToggleConfirmDelete);
            }
            Category::Performance => {
                self.draw_section_header(mem_dc, cx, &mut y, cw, "Performance");
                self.draw_toggle_row(mem_dc, cx, &mut y, cw, "Folder sizes", "MFT when elevated, scan otherwise", self.cfg.enable_mft_sizes, ControlId::ToggleMftSizes);
                self.draw_segment_row(
                    mem_dc, cx, &mut y, cw, "Copy threads",
                    &[
                        (ControlId::CopyThreads(0), "Auto", self.cfg.copy_threads == 0),
                        (ControlId::CopyThreads(1), "1", self.cfg.copy_threads == 1),
                        (ControlId::CopyThreads(2), "2", self.cfg.copy_threads == 2),
                        (ControlId::CopyThreads(4), "4", self.cfg.copy_threads == 4),
                        (ControlId::CopyThreads(8), "8", self.cfg.copy_threads == 8),
                    ],
                );
                y += self.px(6.0);
                draw_str(
                    mem_dc,
                    self.f_small,
                    c.muted,
                    "Auto uses 2T for single-folder small copies and scales up to 16T for large files.",
                    Rect { left: cx, top: y, right: cx + cw, bottom: y + self.px(20.0) },
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
                );
            }
            Category::Windows => {
                self.draw_section_header(mem_dc, cx, &mut y, cw, "Windows");
                self.draw_toggle_row(
                    mem_dc, cx, &mut y, cw,
                    "Default file manager",
                    "Folders, drives, Win+E (HKCU)",
                    self.is_default_fm,
                    ControlId::ToggleDefaultFm,
                );
                self.draw_toggle_row(
                    mem_dc, cx, &mut y, cw,
                    "Explorer context menu",
                    "Open in fastfm (HKCU)",
                    self.is_shell_menu,
                    ControlId::ToggleShellMenu,
                );
                y += self.px(8.0);
                draw_str(
                    mem_dc,
                    self.f_small,
                    c.muted,
                    "Control Panel, Network, and other shell: paths pass through to explorer.exe.",
                    Rect { left: cx, top: y, right: cx + cw, bottom: y + self.px(20.0) },
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
                );
            }
        }

        // Footer
        let bh = self.px(26.0);
        let by = body_h + (foot_h - bh) / 2;
        let cfg_rc = Rect { left: self.px(12.0), top: by, right: self.px(108.0), bottom: by + bh };
        let rst_rc = Rect { left: cfg_rc.right + self.px(6.0), top: by, right: cfg_rc.right + self.px(70.0), bottom: by + bh };
        let cls_rc = Rect { left: w - self.px(76.0), top: by, right: w - self.px(12.0), bottom: by + bh };

        self.draw_flat_btn(mem_dc, cfg_rc, ControlId::BtnOpenConfig, "config.toml");
        self.draw_flat_btn(mem_dc, rst_rc, ControlId::BtnResetDefaults, "Reset");
        self.draw_flat_btn(mem_dc, cls_rc, ControlId::BtnClose, "Close");

        if !self.status_msg.is_empty() {
            draw_str(
                mem_dc,
                self.f_small,
                if self.status_err { c.danger } else { c.muted },
                &self.status_msg,
                Rect { left: rst_rc.right + self.px(12.0), top: body_h, right: cls_rc.left - self.px(10.0), bottom: h },
                DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
        }

        BitBlt(hdc, 0, 0, w, h, mem_dc, 0, 0, SRCCOPY);
        SelectObject(mem_dc, old_bmp);
        DeleteObject(bmp);
        DeleteDC(mem_dc);
    }

    unsafe fn draw_section_header(&self, dc: *mut c_void, x: i32, y: &mut i32, w: i32, title: &str) {
        draw_str(
            dc,
            self.f_title,
            self.cfg.colors.text,
            title,
            Rect { left: x, top: *y, right: x + w, bottom: *y + self.px(24.0) },
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );
        *y += self.px(30.0);
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_toggle_row(
        &mut self,
        dc: *mut c_void,
        x: i32,
        y: &mut i32,
        w: i32,
        label: &str,
        hint: &str,
        on: bool,
        id: ControlId,
    ) {
        let c = self.cfg.colors;
        let rh = self.px(38.0);
        let rc = Rect { left: x, top: *y, right: x + w, bottom: *y + rh };
        if self.hovered == Some(id) {
            fill_solid(dc, Rect { left: rc.left - self.px(6.0), top: rc.top, right: rc.right + self.px(6.0), bottom: rc.bottom - 1 }, c.hover);
        }

        let sw_w = self.px(34.0);
        let sw_h = self.px(18.0);
        let sw_x = rc.right - sw_w;
        let sw_y = rc.top + (rh - sw_h) / 2;

        draw_str(
            dc,
            self.f_body,
            c.text,
            label,
            Rect { left: rc.left, top: rc.top, right: sw_x - self.px(10.0), bottom: rc.bottom },
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
        if !hint.is_empty() {
            draw_str(
                dc,
                self.f_small,
                c.muted,
                hint,
                Rect { left: rc.left + self.px(150.0), top: rc.top, right: sw_x - self.px(14.0), bottom: rc.bottom },
                DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
        }

        let track = Rect { left: sw_x, top: sw_y, right: sw_x + sw_w, bottom: sw_y + sw_h };
        draw_round(dc, track, sw_h, if on { c.accent } else { c.input }, Some(if on { c.accent } else { c.border }));
        let knob = sw_h - self.px(6.0);
        let kx = if on { sw_x + sw_w - knob - self.px(3.0) } else { sw_x + self.px(3.0) };
        let ky = sw_y + self.px(3.0);
        let knob_col = if on && self.cfg.is_dark { rgb(0x14, 0x16, 0x1A) } else if on { rgb(0xFF, 0xFF, 0xFF) } else { c.muted };
        draw_circle(dc, kx, ky, knob, knob_col, knob_col);

        fill_solid(dc, Rect { left: rc.left, top: rc.bottom - 1, right: rc.right, bottom: rc.bottom }, c.border);
        self.hits.push(HitBox { id, rc });
        *y += rh;
    }

    unsafe fn draw_segment_row(
        &mut self,
        dc: *mut c_void,
        x: i32,
        y: &mut i32,
        w: i32,
        label: &str,
        items: &[(ControlId, &str, bool)],
    ) {
        let c = self.cfg.colors;
        let rh = self.px(40.0);
        let rc = Rect { left: x, top: *y, right: x + w, bottom: *y + rh };

        draw_str(
            dc,
            self.f_body,
            c.text,
            label,
            Rect { left: rc.left, top: rc.top, right: rc.left + self.px(150.0), bottom: rc.bottom },
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );

        let n = items.len() as i32;
        let seg_h = self.px(24.0);
        let seg_w = if n <= 3 { self.px(66.0) } else { self.px(42.0) };
        let tot_w = n * seg_w;
        let sx0 = rc.right - tot_w;
        let sy = rc.top + (rh - seg_h) / 2;
        let box_rc = Rect { left: sx0, top: sy, right: rc.right, bottom: sy + seg_h };
        draw_round(dc, box_rc, self.px(4.0), c.input, Some(c.border));

        for (i, &(id, txt, active)) in items.iter().enumerate() {
            let sl = sx0 + (i as i32) * seg_w;
            let sr = sl + seg_w;
            let prc = Rect { left: sl + 1, top: sy + 1, right: sr - 1, bottom: sy + seg_h - 1 };
            if active {
                fill_solid(dc, prc, c.select);
            } else if self.hovered == Some(id) {
                fill_solid(dc, prc, c.hover);
            }
            if i > 0 {
                fill_solid(dc, Rect { left: sl, top: sy + 2, right: sl + 1, bottom: sy + seg_h - 2 }, c.border);
            }
            draw_str(
                dc,
                if active { self.f_bold } else { self.f_small },
                if active { c.text } else { c.muted },
                txt,
                prc,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
            self.hits.push(HitBox { id, rc: Rect { left: sl, top: sy, right: sr, bottom: sy + seg_h } });
        }

        fill_solid(dc, Rect { left: rc.left, top: rc.bottom - 1, right: rc.right, bottom: rc.bottom }, c.border);
        *y += rh;
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_stepper_row(
        &mut self,
        dc: *mut c_void,
        x: i32,
        y: &mut i32,
        w: i32,
        label: &str,
        value: &str,
        dec_id: ControlId,
        inc_id: ControlId,
    ) {
        let c = self.cfg.colors;
        let rh = self.px(40.0);
        let rc = Rect { left: x, top: *y, right: x + w, bottom: *y + rh };

        draw_str(
            dc,
            self.f_body,
            c.text,
            label,
            Rect { left: rc.left, top: rc.top, right: rc.left + self.px(160.0), bottom: rc.bottom },
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );

        let bh = self.px(24.0);
        let bw = self.px(26.0);
        let vw = self.px(56.0);
        let by = rc.top + (rh - bh) / 2;
        let inc_rc = Rect { left: rc.right - bw, top: by, right: rc.right, bottom: by + bh };
        let val_rc = Rect { left: inc_rc.left - vw, top: by, right: inc_rc.left, bottom: by + bh };
        let dec_rc = Rect { left: val_rc.left - bw, top: by, right: val_rc.left, bottom: by + bh };

        self.draw_flat_btn(dc, dec_rc, dec_id, "-");
        draw_str(dc, self.f_body, c.text, value, val_rc, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
        self.draw_flat_btn(dc, inc_rc, inc_id, "+");

        fill_solid(dc, Rect { left: rc.left, top: rc.bottom - 1, right: rc.right, bottom: rc.bottom }, c.border);
        *y += rh;
    }

    unsafe fn draw_flat_btn(&mut self, dc: *mut c_void, rc: Rect, id: ControlId, label: &str) {
        let c = self.cfg.colors;
        let hov = self.hovered == Some(id);
        draw_round(dc, rc, self.px(4.0), if hov { c.hover } else { c.input }, Some(if hov { c.accent } else { c.border }));
        draw_str(dc, self.f_small, c.text, label, rc, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
        self.hits.push(HitBox { id, rc });
    }

    fn hit_test(&self, x: i32, y: i32) -> Option<ControlId> {
        for h in &self.hits {
            if x >= h.rc.left && x < h.rc.right && y >= h.rc.top && y < h.rc.bottom {
                return Some(h.id);
            }
        }
        None
    }
}

impl Drop for SettingsState {
    fn drop(&mut self) {
        unsafe {
            for f in [self.f_title, self.f_body, self.f_bold, self.f_small] {
                if !f.is_null() {
                    DeleteObject(f);
                }
            }
        }
    }
}

fn capitalize(s: &str) -> String {
    let mut ch = s.chars();
    match ch.next() {
        None => String::new(),
        Some(f) => f.to_uppercase().collect::<String>() + ch.as_str(),
    }
}

unsafe fn fill_solid(dc: *mut c_void, rc: Rect, col: u32) {
    let br = CreateSolidBrush(col);
    FillRect(dc, &rc, br);
    DeleteObject(br);
}

unsafe fn draw_outline(dc: *mut c_void, rc: Rect, col: u32) {
    fill_solid(dc, Rect { left: rc.left, top: rc.top, right: rc.right, bottom: rc.top + 1 }, col);
    fill_solid(dc, Rect { left: rc.left, top: rc.bottom - 1, right: rc.right, bottom: rc.bottom }, col);
    fill_solid(dc, Rect { left: rc.left, top: rc.top, right: rc.left + 1, bottom: rc.bottom }, col);
    fill_solid(dc, Rect { left: rc.right - 1, top: rc.top, right: rc.right, bottom: rc.bottom }, col);
}

unsafe fn draw_round(dc: *mut c_void, rc: Rect, rad: i32, fill: u32, border: Option<u32>) {
    let br = CreateSolidBrush(fill);
    let old_br = SelectObject(dc, br);
    let (pen, own_pen) = match border {
        Some(bc) => (CreatePen(PS_SOLID, 1, bc), true),
        None => (GetStockObject(NULL_PEN), false),
    };
    let old_pen = SelectObject(dc, pen);
    RoundRect(dc, rc.left, rc.top, rc.right, rc.bottom, rad, rad);
    SelectObject(dc, old_pen);
    SelectObject(dc, old_br);
    if own_pen {
        DeleteObject(pen);
    }
    DeleteObject(br);
}

unsafe fn draw_circle(dc: *mut c_void, x: i32, y: i32, sz: i32, fill: u32, border: u32) {
    let br = CreateSolidBrush(fill);
    let pen = CreatePen(PS_SOLID, 1, border);
    let old_br = SelectObject(dc, br);
    let old_pen = SelectObject(dc, pen);
    Ellipse(dc, x, y, x + sz, y + sz);
    SelectObject(dc, old_pen);
    SelectObject(dc, old_br);
    DeleteObject(pen);
    DeleteObject(br);
}

unsafe fn draw_str(dc: *mut c_void, font: *mut c_void, col: u32, s: &str, mut rc: Rect, flags: u32) {
    let old_f = SelectObject(dc, font);
    SetTextColor(dc, col);
    let w = wide(s);
    DrawTextW(dc, w.as_ptr(), (w.len() as i32) - 1, &mut rc, flags);
    SelectObject(dc, old_f);
}

unsafe extern "system" fn settings_wndproc(
    hwnd: *mut c_void,
    msg: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut SettingsState;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let st = &mut *ptr;

    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut ps = std::mem::zeroed::<PaintStruct>();
            let hdc = BeginPaint(hwnd, &mut ps);
            st.paint(hdc);
            EndPaint(hwnd, &ps);
            0
        }
        WM_MOUSEMOVE => {
            let x = (lparam & 0xFFFF) as i16 as i32;
            let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
            if !st.mouse_tracked {
                let mut tme = TrackMouseEvent {
                    cb_size: std::mem::size_of::<TrackMouseEvent>() as u32,
                    dw_flags: TME_LEAVE,
                    hwnd_track: hwnd,
                    dw_hover_time: 0,
                };
                TrackMouseEvent(&mut tme);
                st.mouse_tracked = true;
            }
            let h = st.hit_test(x, y);
            if h != st.hovered {
                st.hovered = h;
                InvalidateRect(hwnd, std::ptr::null(), 0);
            }
            0
        }
        WM_MOUSELEAVE => {
            st.mouse_tracked = false;
            if st.hovered.take().is_some() {
                InvalidateRect(hwnd, std::ptr::null(), 0);
            }
            0
        }
        WM_SETCURSOR => {
            if (lparam & 0xFFFF) == HTCLIENT {
                let id = if st.hovered.is_some() { IDC_HAND } else { IDC_ARROW };
                SetCursor(LoadCursorW(std::ptr::null_mut(), id as *const u16));
                return 1;
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_LBUTTONDOWN => {
            let x = (lparam & 0xFFFF) as i16 as i32;
            let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
            if let Some(id) = st.hit_test(x, y) {
                st.handle_click(id);
            }
            0
        }
        WM_KEYDOWN => {
            if wparam == VK_ESCAPE {
                DestroyWindow(hwnd);
                return 0;
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_DPICHANGED => {
            let new_dpi = (wparam & 0xFFFF) as f32;
            if new_dpi >= 72.0 {
                st.dpi = new_dpi;
                st.rebuild_fonts();
                let suggested = *(lparam as *const Rect);
                SetWindowPos(
                    hwnd,
                    std::ptr::null_mut(),
                    suggested.left,
                    suggested.top,
                    suggested.right - suggested.left,
                    suggested.bottom - suggested.top,
                    SWP_NOZORDER,
                );
                InvalidateRect(hwnd, std::ptr::null(), 0);
            }
            0
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            SETTINGS_HWND.store(0, Ordering::SeqCst);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            let owner = st.owner;
            drop(Box::from_raw(ptr));
            if !owner.is_null() {
                SetForegroundWindow(owner);
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

pub fn open_settings_window(owner: HWND, cfg: &AppConfig) {
    let existing = SETTINGS_HWND.load(Ordering::SeqCst) as *mut c_void;
    if !existing.is_null() {
        unsafe {
            if IsIconic(existing) != 0 {
                ShowWindow(existing, SW_RESTORE);
            }
            SetForegroundWindow(existing);
        }
        return;
    }

    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let cls = wide("FastFMSettingsWindow");
        if !CLASS_REGISTERED.swap(true, Ordering::SeqCst) {
            let icon = LoadIconW(hinst, std::ptr::dangling::<u16>());
            let wc = WndClassExW {
                cb_size: std::mem::size_of::<WndClassExW>() as u32,
                style: CS_HREDRAW | CS_VREDRAW,
                lpfn_wnd_proc: Some(settings_wndproc),
                cb_cls_extra: 0,
                cb_wnd_extra: 0,
                h_instance: hinst,
                h_icon: icon,
                h_cursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW as *const u16),
                hbr_background: std::ptr::null_mut(),
                lpsz_menu_name: std::ptr::null(),
                lpsz_class_name: cls.as_ptr(),
                h_icon_sm: icon,
            };
            RegisterClassExW(&wc);
        }

        let owner_raw = owner.0;
        let dpi_u = {
            let d = GetDpiForWindow(owner_raw);
            if d >= 72 { d } else { 96 }
        };
        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU;
        let mut rc = Rect {
            left: 0,
            top: 0,
            right: (WIN_W_DIP * dpi_u as f32 / 96.0).round() as i32,
            bottom: (WIN_H_DIP * dpi_u as f32 / 96.0).round() as i32,
        };
        AdjustWindowRectExForDpi(&mut rc, style, 0, 0, dpi_u);
        let win_w = rc.right - rc.left;
        let win_h = rc.bottom - rc.top;

        let mut orc = Rect::default();
        GetWindowRect(owner_raw, &mut orc);
        let x = orc.left + ((orc.right - orc.left) - win_w) / 2;
        let y = orc.top + ((orc.bottom - orc.top) - win_h) / 2;

        let title = wide("Settings");
        let hwnd = CreateWindowExW(
            0,
            cls.as_ptr(),
            title.as_ptr(),
            style,
            x.max(20),
            y.max(20),
            win_w,
            win_h,
            owner_raw,
            std::ptr::null_mut(),
            hinst,
            std::ptr::null_mut(),
        );
        if hwnd.is_null() {
            return;
        }

        let mut st = Box::new(SettingsState {
            hwnd,
            owner: owner_raw,
            dpi: dpi_u as f32,
            cfg: cfg.clone(),
            cat: Category::Appearance,
            is_default_fm: shell_int::is_default_file_manager(),
            is_shell_menu: shell_int::is_shell_menu_installed(),
            hovered: None,
            mouse_tracked: false,
            status_msg: String::new(),
            status_err: false,
            hits: Vec::with_capacity(32),
            f_title: std::ptr::null_mut(),
            f_body: std::ptr::null_mut(),
            f_bold: std::ptr::null_mut(),
            f_small: std::ptr::null_mut(),
        });
        st.rebuild_fonts();
        st.apply_dwm_dark();

        let raw = Box::into_raw(st);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw as isize);
        SETTINGS_HWND.store(hwnd as isize, Ordering::SeqCst);

        SetWindowPos(hwnd, std::ptr::null_mut(), x.max(20), y.max(20), 0, 0, SWP_NOSIZE | SWP_NOZORDER);
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
    }
}


#[repr(C)]
struct ChooseColorWStruct {
    l_struct_size: u32,
    hwnd_owner: *mut c_void,
    h_instance: *mut c_void,
    rgb_result: u32,
    lp_cust_colors: *mut u32,
    flags: u32,
    l_cust_data: isize,
    lpfn_hook: *mut c_void,
    lp_template_name: *const u16,
}

#[link(name = "comdlg32")]
extern "system" {
    fn ChooseColorW(lpcc: *mut ChooseColorWStruct) -> i32;
}

const CC_RGBINIT: u32 = 0x0000_0001;
const CC_FULLOPEN: u32 = 0x0000_0002;
const CC_ANYCOLOR: u32 = 0x0000_0100;

fn pick_native_color(owner: *mut c_void, initial: u32, seed: &[u32]) -> Option<u32> {
    let mut cust = [0x00FF_FFFFu32; 16];
    for (dst, &src) in cust.iter_mut().zip(seed.iter()) {
        *dst = src;
    }
    let mut cc = ChooseColorWStruct {
        l_struct_size: std::mem::size_of::<ChooseColorWStruct>() as u32,
        hwnd_owner: owner,
        h_instance: std::ptr::null_mut(),
        rgb_result: initial,
        lp_cust_colors: cust.as_mut_ptr(),
        flags: CC_RGBINIT | CC_FULLOPEN | CC_ANYCOLOR,
        l_cust_data: 0,
        lpfn_hook: std::ptr::null_mut(),
        lp_template_name: std::ptr::null(),
    };
    let ok = unsafe { ChooseColorW(&mut cc) };
    if ok != 0 { Some(cc.rgb_result) } else { None }
}

#[cfg(test)]
mod choose_color_abi_tests {
    use super::ChooseColorWStruct;

    #[test]
    fn test_choose_color_struct_abi_size() {
        assert_eq!(std::mem::size_of::<ChooseColorWStruct>(), 72);
    }
}