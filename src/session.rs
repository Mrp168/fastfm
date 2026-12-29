use std::ffi::c_void;
use std::fs;
use std::path::{Path, PathBuf};

const SM_XVIRTUALSCREEN: i32 = 76;
const SM_YVIRTUALSCREEN: i32 = 77;
const SM_CXVIRTUALSCREEN: i32 = 78;
const SM_CYVIRTUALSCREEN: i32 = 79;
const SW_SHOWMAXIMIZED: u32 = 3;

#[repr(C)]
#[derive(Default)]
struct Point {
    x: i32,
    y: i32,
}

#[repr(C)]
#[derive(Default)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
#[derive(Default)]
struct WindowPlacement {
    length: u32,
    flags: u32,
    show_cmd: u32,
    pt_min_position: Point,
    pt_max_position: Point,
    rc_normal_position: Rect,
}

#[link(name = "user32")]
#[allow(non_snake_case)]
extern "system" {
    fn GetSystemMetrics(nIndex: i32) -> i32;
    fn GetWindowPlacement(hWnd: *mut c_void, lpwndpl: *mut WindowPlacement) -> i32;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionState {
    pub win_x: Option<i32>,
    pub win_y: Option<i32>,
    pub win_w: i32,
    pub win_h: i32,
    pub maximized: bool,
    pub sidebar_w: i32,
    pub split_ratio_pct: i32,
    pub show_preview: bool,
    pub preview_w: i32,
    pub col_name_w: i32,
    pub col_size_w: i32,
    pub col_date_w: i32,
    pub col_orig_w: i32,
    pub folder_sorts: Vec<(String, u8, bool)>,
    pub active_tab: usize,
    pub tabs: Vec<PathBuf>,
}

impl Default for SessionState {
    fn default() -> Self {
        Self {
            win_x: None,
            win_y: None,
            win_w: 1160,
            win_h: 740,
            maximized: false,
            sidebar_w: 210,
            split_ratio_pct: 50,
            show_preview: false,
            preview_w: 300,
            col_name_w: 340,
            col_size_w: 96,
            col_date_w: 140,
            col_orig_w: 240,
            folder_sorts: Vec::new(),
            active_tab: 0,
            tabs: Vec::new(),
        }
    }
}

impl SessionState {
    pub fn session_path() -> PathBuf {
        if let Some(dir) = crate::config::AppConfig::portable_dir() {
            return dir.join("session.ini");
        }
        if let Ok(appdata) = std::env::var("APPDATA") {
            let dir = PathBuf::from(appdata).join("fastfm");
            let _ = fs::create_dir_all(&dir);
            return dir.join("session.ini");
        }
        PathBuf::from("fastfm_session.ini")
    }

    pub fn load() -> Self {
        Self::load_from(&Self::session_path())
    }

    pub fn load_from(path: &Path) -> Self {
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        let mut s = Self::parse(&raw);
        s.tabs.retain(|p| p.is_dir());
        if s.active_tab >= s.tabs.len() {
            s.active_tab = 0;
        }
        s.clamp_to_virtual_screen();
        s
    }

    pub fn save(&self) {
        let _ = self.save_to(&Self::session_path());
    }

    pub fn save_to(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                let _ = fs::create_dir_all(parent);
            }
        }
        fs::write(path, self.serialize())
    }

    pub fn capture_window_placement(&mut self, hwnd: *mut c_void) {
        let mut wp = WindowPlacement {
            length: std::mem::size_of::<WindowPlacement>() as u32,
            ..Default::default()
        };
        let ok = unsafe { GetWindowPlacement(hwnd, &mut wp) != 0 };
        if ok {
            let r = wp.rc_normal_position;
            let w = (r.right - r.left).max(640);
            let h = (r.bottom - r.top).max(420);
            self.win_x = Some(r.left);
            self.win_y = Some(r.top);
            self.win_w = w;
            self.win_h = h;
            self.maximized = wp.show_cmd == SW_SHOWMAXIMIZED;
        }
    }

    pub fn serialize(&self) -> String {
        let mut out = String::with_capacity(512);
        if let Some(x) = self.win_x {
            out.push_str(&format!("win_x={x}\n"));
        }
        if let Some(y) = self.win_y {
            out.push_str(&format!("win_y={y}\n"));
        }
        out.push_str(&format!("win_w={}\n", self.win_w));
        out.push_str(&format!("win_h={}\n", self.win_h));
        out.push_str(&format!("maximized={}\n", if self.maximized { 1 } else { 0 }));
        out.push_str(&format!("sidebar_w={}\n", self.sidebar_w.clamp(140, 420)));
        out.push_str(&format!("split_ratio_pct={}\n", self.split_ratio_pct.clamp(20, 80)));
        out.push_str(&format!("show_preview={}\n", if self.show_preview { 1 } else { 0 }));
        out.push_str(&format!("preview_w={}\n", self.preview_w.clamp(180, 520)));
        out.push_str(&format!("col_name_w={}\n", self.col_name_w.clamp(110, 900)));
        out.push_str(&format!("col_size_w={}\n", self.col_size_w.clamp(64, 240)));
        out.push_str(&format!("col_date_w={}\n", self.col_date_w.clamp(96, 260)));
        out.push_str(&format!("col_orig_w={}\n", self.col_orig_w.clamp(100, 520)));
        for (dir, key, asc) in self.folder_sorts.iter().take(64) {
            if !dir.is_empty() && !dir.contains('|') && !dir.contains('\n') && !dir.contains('\r') {
                out.push_str(&format!("fsort={}|{}|{}\n", dir, key, if *asc { 1 } else { 0 }));
            }
        }
        out.push_str(&format!("active_tab={}\n", self.active_tab));
        for tab in &self.tabs {
            let s = tab.to_string_lossy();
            if !s.is_empty() && !s.contains('\n') && !s.contains('\r') {
                out.push_str(&format!("tab={s}\n"));
            }
        }
        out
    }

    pub fn parse(raw: &str) -> Self {
        let mut s = Self::default();
        for line in raw.lines() {
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let k = k.trim();
            let v = v.trim();
            match k {
                "win_x" => s.win_x = v.parse::<i32>().ok(),
                "win_y" => s.win_y = v.parse::<i32>().ok(),
                "win_w" => {
                    if let Ok(w) = v.parse::<i32>() {
                        s.win_w = w.clamp(640, 7680);
                    }
                }
                "win_h" => {
                    if let Ok(h) = v.parse::<i32>() {
                        s.win_h = h.clamp(420, 4320);
                    }
                }
                "maximized" => s.maximized = v == "1" || v.eq_ignore_ascii_case("true"),
                "sidebar_w" => {
                    if let Ok(w) = v.parse::<i32>() {
                        s.sidebar_w = w.clamp(140, 420);
                    }
                }
                "split_ratio_pct" => {
                    if let Ok(p) = v.parse::<i32>() {
                        s.split_ratio_pct = p.clamp(20, 80);
                    }
                }
                "show_preview" => s.show_preview = v == "1" || v.eq_ignore_ascii_case("true"),
                "preview_w" => {
                    if let Ok(w) = v.parse::<i32>() {
                        s.preview_w = w.clamp(180, 520);
                    }
                }
                "col_name_w" => {
                    if let Ok(w) = v.parse::<i32>() {
                        s.col_name_w = w.clamp(110, 900);
                    }
                }
                "col_size_w" => {
                    if let Ok(w) = v.parse::<i32>() {
                        s.col_size_w = w.clamp(64, 240);
                    }
                }
                "col_date_w" => {
                    if let Ok(w) = v.parse::<i32>() {
                        s.col_date_w = w.clamp(96, 260);
                    }
                }
                "col_orig_w" => {
                    if let Ok(w) = v.parse::<i32>() {
                        s.col_orig_w = w.clamp(100, 520);
                    }
                }
                "fsort" => {
                    let mut parts = v.split('|');
                    if let (Some(d), Some(k), Some(a)) = (parts.next(), parts.next(), parts.next()) {
                        if let Ok(key) = k.parse::<u8>() {
                            if s.folder_sorts.len() < 64 && !d.is_empty() {
                                s.folder_sorts.push((d.to_string(), key, a == "1"));
                            }
                        }
                    }
                }
                "active_tab" => {
                    if let Ok(idx) = v.parse::<usize>() {
                        s.active_tab = idx;
                    }
                }
                "tab" if !v.is_empty() => s.tabs.push(PathBuf::from(v)),
                _ => {}
            }
        }
        s
    }

    fn clamp_to_virtual_screen(&mut self) {
        let (vx, vy, vw, vh) = unsafe {
            (
                GetSystemMetrics(SM_XVIRTUALSCREEN),
                GetSystemMetrics(SM_YVIRTUALSCREEN),
                GetSystemMetrics(SM_CXVIRTUALSCREEN),
                GetSystemMetrics(SM_CYVIRTUALSCREEN),
            )
        };
        if vw <= 0 || vh <= 0 {
            return;
        }
        self.win_w = self.win_w.clamp(640, vw);
        self.win_h = self.win_h.clamp(420, vh);
        if let (Some(x), Some(y)) = (self.win_x, self.win_y) {
            let max_x = (vx + vw - 160).max(vx);
            let max_y = (vy + vh - 120).max(vy);
            self.win_x = Some(x.clamp(vx, max_x));
            self.win_y = Some(y.clamp(vy, max_y));
        }
    }
}

pub fn run_session_self_test() -> (bool, String) {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    let tmp = std::env::temp_dir().join(format!("fastfm_sess_{}_{}.ini", std::process::id(), nanos));
    let d1 = std::env::temp_dir();
    let d2 = PathBuf::from(r"C:\__fastfm_nonexistent_tab__");
    let orig = SessionState {
        win_x: Some(80),
        win_y: Some(60),
        win_w: 800,
        win_h: 600,
        maximized: true,
        sidebar_w: 260,
        split_ratio_pct: 62,
        show_preview: true,
        preview_w: 340,
        col_name_w: 380,
        col_size_w: 112,
        col_date_w: 164,
        col_orig_w: 260,
        folder_sorts: vec![("c:\\downloads".to_string(), 2, false)],
        active_tab: 0,
        tabs: vec![d1.clone(), d2],
    };
    let save_res = orig.save_to(&tmp);
    let saved = save_res.is_ok();
    let loaded = SessionState::load_from(&tmp);
    let _ = fs::remove_file(&tmp);

    let ok = saved
        && loaded.win_w == 800
        && loaded.win_h == 600
        && loaded.maximized
        && loaded.sidebar_w == 260
        && loaded.split_ratio_pct == 62
        && loaded.tabs.len() == 1
        && loaded.tabs[0] == d1
        && loaded.active_tab == 0;
    let err_note = match save_res {
        Ok(()) => String::new(),
        Err(e) => format!(" | save_err={e}"),
    };
    (
        ok,
        format!(
            "saved={saved} | geom={}x{} max={} | tabs={}/1{err_note}",
            loaded.win_w,
            loaded.win_h,
            loaded.maximized,
            loaded.tabs.len()
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_session_roundtrip() {
        let (ok, detail) = run_session_self_test();
        assert!(ok, "session self-test failed: {detail}");
    }
}






