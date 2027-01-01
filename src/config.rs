use std::fs;
use std::path::PathBuf;

pub const PRESETS: [&str; 10] = [
    "carbon",
    "graphite",
    "paper",
    "obsidian",
    "windy",
    "nord",
    "monochrome",
    "gruvbox",
    "tokyo",
    "copper",
];

pub const fn rgb(r: u8, g: u8, b: u8) -> u32 {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ThemeColors {
    pub tabbar: u32,
    pub main: u32,
    pub sidebar: u32,
    pub surface: u32,
    pub input: u32,
    pub hover: u32,
    pub select: u32,
    pub danger_bg: u32,
    pub border: u32,
    pub text: u32,
    pub text_cut: u32,
    pub muted: u32,
    pub accent: u32,
    pub warn: u32,
    pub danger: u32,
    pub dir: u32,
    pub zip: u32,
    pub thumb: u32,
    pub thumb_active: u32,
    pub bar_track: u32,
}

#[derive(Clone)]
pub struct AppConfig {
    pub theme_name: String,
    pub is_dark: bool,
    pub colors: ThemeColors,
    pub font_ui: String,
    pub font_mono: String,
    pub font_size: f32,
    pub row_height: f32,
    pub show_sidebar: bool,
    pub show_statusbar: bool,
    pub show_command_bar: bool,
    pub show_hidden: bool,
    pub single_click_open: bool,
    pub confirm_delete: bool,
    pub restore_session: bool,
    pub startup_dir: String,
    pub enable_usn_sync: bool,
    pub enable_mft_sizes: bool,
    pub copy_threads: usize, // 0 = Auto (adaptive 2T/4T/8T/16T)
    pub pinned_folders: Vec<String>,
}

impl AppConfig {
    /// Returns the directory containing `fastfm.exe` when a `portable.txt`
    /// marker file exists alongside the executable.
    pub fn portable_dir() -> Option<PathBuf> {
        let exe = std::env::current_exe().ok()?;
        let dir = exe.parent()?;
        Self::portable_dir_for(dir)
    }

    pub fn portable_dir_for(exe_dir: &std::path::Path) -> Option<PathBuf> {
        if exe_dir.join("portable.txt").is_file() {
            Some(exe_dir.to_path_buf())
        } else {
            None
        }
    }

    pub fn is_portable() -> bool {
        Self::portable_dir().is_some()
    }

    pub fn config_path() -> PathBuf {
        if let Some(dir) = Self::portable_dir() {
            return dir.join("config.toml");
        }
        let base = std::env::var("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("."));
        base.join("fastfm").join("config.toml")
    }

    pub fn from_preset(name: &str) -> Self {
        let key = name.trim().to_ascii_lowercase();
        let (canonical, is_dark, colors) = match key.as_str() {
            "paper" | "light" => (
                "paper",
                false,
                ThemeColors {
                    tabbar: rgb(0xF0, 0xEF, 0xEC),
                    main: rgb(0xFD, 0xFD, 0xFC),
                    sidebar: rgb(0xF5, 0xF4, 0xF1),
                    surface: rgb(0xF8, 0xF7, 0xF4),
                    input: rgb(0xFF, 0xFF, 0xFF),
                    hover: rgb(0xEE, 0xED, 0xE9),
                    select: rgb(0xE2, 0xE8, 0xF0),
                    danger_bg: rgb(0xFC, 0xE7, 0xE8),
                    border: rgb(0xE4, 0xE3, 0xDE),
                    text: rgb(0x1C, 0x1C, 0x1E),
                    text_cut: rgb(0x9A, 0x9A, 0xA0),
                    muted: rgb(0x6E, 0x6E, 0x73),
                    accent: rgb(0x3B, 0x6E, 0xB8),
                    warn: rgb(0xB8, 0x7A, 0x1E),
                    danger: rgb(0xC9, 0x3B, 0x42),
                    dir: rgb(0xC2, 0x8B, 0x36),
                    zip: rgb(0x9E, 0x6B, 0x47),
                    thumb: rgb(0xCC, 0xCA, 0xC4),
                    thumb_active: rgb(0xA4, 0xA2, 0x9B),
                    bar_track: rgb(0xE6, 0xE4, 0xDF),
                },
            ),
            "windy" => (
                "windy",
                false,
                ThemeColors {
                    tabbar: rgb(0xE8, 0xEC, 0xF2),
                    main: rgb(0xFA, 0xFB, 0xFD),
                    sidebar: rgb(0xF2, 0xF5, 0xF9),
                    surface: rgb(0xF6, 0xF8, 0xFB),
                    input: rgb(0xFF, 0xFF, 0xFF),
                    hover: rgb(0xEB, 0xF0, 0xF7),
                    select: rgb(0xD8, 0xE8, 0xFD),
                    danger_bg: rgb(0xFD, 0xE4, 0xE6),
                    border: rgb(0xDC, 0xE2, 0xEC),
                    text: rgb(0x16, 0x1B, 0x24),
                    text_cut: rgb(0x94, 0xA0, 0xB2),
                    muted: rgb(0x5E, 0x6A, 0x7D),
                    accent: rgb(0x25, 0x73, 0xEB),
                    warn: rgb(0xD4, 0x88, 0x16),
                    danger: rgb(0xD9, 0x38, 0x45),
                    dir: rgb(0xD9, 0x9B, 0x26),
                    zip: rgb(0x7C, 0x4D, 0xFF),
                    thumb: rgb(0xC2, 0xCB, 0xD8),
                    thumb_active: rgb(0x96, 0xA3, 0xB5),
                    bar_track: rgb(0xDF, 0xE5, 0xEE),
                },
            ),
            "obsidian" => (
                "obsidian",
                true,
                ThemeColors {
                    tabbar: rgb(0x0D, 0x0F, 0x13),
                    main: rgb(0x11, 0x13, 0x17),
                    sidebar: rgb(0x14, 0x17, 0x1C),
                    surface: rgb(0x17, 0x1A, 0x20),
                    input: rgb(0x1D, 0x21, 0x29),
                    hover: rgb(0x1D, 0x22, 0x2B),
                    select: rgb(0x1E, 0x31, 0x48),
                    danger_bg: rgb(0x45, 0x1A, 0x1E),
                    border: rgb(0x25, 0x2A, 0x34),
                    text: rgb(0xE6, 0xEA, 0xF0),
                    text_cut: rgb(0x66, 0x70, 0x80),
                    muted: rgb(0x88, 0x92, 0xA0),
                    accent: rgb(0x4C, 0x9A, 0xFF),
                    warn: rgb(0xE5, 0xA9, 0x4C),
                    danger: rgb(0xF0, 0x5A, 0x62),
                    dir: rgb(0xE5, 0xB5, 0x67),
                    zip: rgb(0xA7, 0x8B, 0xFA),
                    thumb: rgb(0x3A, 0x42, 0x52),
                    thumb_active: rgb(0x55, 0x62, 0x7A),
                    bar_track: rgb(0x26, 0x2C, 0x36),
                },
            ),
            "nord" => (
                "nord",
                true,
                ThemeColors {
                    tabbar: rgb(0x24, 0x29, 0x33),
                    main: rgb(0x2E, 0x34, 0x40),
                    sidebar: rgb(0x2A, 0x30, 0x3C),
                    surface: rgb(0x33, 0x3A, 0x47),
                    input: rgb(0x3B, 0x42, 0x52),
                    hover: rgb(0x3B, 0x42, 0x52),
                    select: rgb(0x43, 0x4C, 0x5E),
                    danger_bg: rgb(0x4C, 0x26, 0x2B),
                    border: rgb(0x43, 0x4C, 0x5E),
                    text: rgb(0xEC, 0xEF, 0xF4),
                    text_cut: rgb(0x7B, 0x88, 0xA1),
                    muted: rgb(0x9A, 0xA5, 0xB8),
                    accent: rgb(0x88, 0xC0, 0xD0),
                    warn: rgb(0xEB, 0xCB, 0x8B),
                    danger: rgb(0xBF, 0x61, 0x6A),
                    dir: rgb(0xEB, 0xCB, 0x8B),
                    zip: rgb(0xB4, 0x8E, 0xAD),
                    thumb: rgb(0x4C, 0x56, 0x6A),
                    thumb_active: rgb(0x61, 0x6E, 0x88),
                    bar_track: rgb(0x43, 0x4C, 0x5E),
                },
            ),
            "monochrome" => (
                "monochrome",
                true,
                ThemeColors {
                    tabbar: rgb(0x10, 0x10, 0x10),
                    main: rgb(0x15, 0x15, 0x15),
                    sidebar: rgb(0x12, 0x12, 0x12),
                    surface: rgb(0x19, 0x19, 0x19),
                    input: rgb(0x1E, 0x1E, 0x1E),
                    hover: rgb(0x22, 0x22, 0x22),
                    select: rgb(0x2D, 0x2D, 0x2D),
                    danger_bg: rgb(0x3B, 0x18, 0x1A),
                    border: rgb(0x28, 0x28, 0x28),
                    text: rgb(0xED, 0xED, 0xED),
                    text_cut: rgb(0x6A, 0x6A, 0x6A),
                    muted: rgb(0x8E, 0x8E, 0x8E),
                    accent: rgb(0xD4, 0xD4, 0xD4),
                    warn: rgb(0xC8, 0xC8, 0xC8),
                    danger: rgb(0xE0, 0x5D, 0x62),
                    dir: rgb(0xC8, 0xC8, 0xC8),
                    zip: rgb(0xA4, 0xA4, 0xA4),
                    thumb: rgb(0x3A, 0x3A, 0x3A),
                    thumb_active: rgb(0x58, 0x58, 0x58),
                    bar_track: rgb(0x24, 0x24, 0x24),
                },
            ),
            "gruvbox" => (
                "gruvbox",
                true,
                ThemeColors {
                    tabbar: rgb(0x1D, 0x20, 0x21),
                    main: rgb(0x28, 0x28, 0x28),
                    sidebar: rgb(0x24, 0x24, 0x24),
                    surface: rgb(0x32, 0x30, 0x2F),
                    input: rgb(0x3C, 0x38, 0x36),
                    hover: rgb(0x3C, 0x38, 0x36),
                    select: rgb(0x4E, 0x43, 0x36),
                    danger_bg: rgb(0x5A, 0x23, 0x1E),
                    border: rgb(0x50, 0x49, 0x45),
                    text: rgb(0xEB, 0xDB, 0xB2),
                    text_cut: rgb(0x7C, 0x6F, 0x64),
                    muted: rgb(0xA8, 0x99, 0x84),
                    accent: rgb(0xFE, 0x80, 0x19),
                    warn: rgb(0xFA, 0xBD, 0x2F),
                    danger: rgb(0xFB, 0x49, 0x34),
                    dir: rgb(0xFA, 0xBD, 0x2F),
                    zip: rgb(0xD3, 0x86, 0x9B),
                    thumb: rgb(0x66, 0x5C, 0x54),
                    thumb_active: rgb(0x7C, 0x6F, 0x64),
                    bar_track: rgb(0x50, 0x49, 0x45),
                },
            ),
            "tokyo" => (
                "tokyo",
                true,
                ThemeColors {
                    tabbar: rgb(0x16, 0x16, 0x1E),
                    main: rgb(0x1A, 0x1B, 0x26),
                    sidebar: rgb(0x16, 0x17, 0x21),
                    surface: rgb(0x24, 0x28, 0x3B),
                    input: rgb(0x29, 0x2E, 0x42),
                    hover: rgb(0x29, 0x2E, 0x42),
                    select: rgb(0x33, 0x46, 0x7C),
                    danger_bg: rgb(0x4A, 0x20, 0x2A),
                    border: rgb(0x3B, 0x42, 0x61),
                    text: rgb(0xC0, 0xCA, 0xF5),
                    text_cut: rgb(0x56, 0x5F, 0x89),
                    muted: rgb(0x7A, 0x88, 0xCF),
                    accent: rgb(0x7A, 0xA2, 0xF7),
                    warn: rgb(0xE0, 0xAF, 0x68),
                    danger: rgb(0xF7, 0x76, 0x8E),
                    dir: rgb(0xE0, 0xAF, 0x68),
                    zip: rgb(0xBB, 0x9A, 0xF7),
                    thumb: rgb(0x41, 0x48, 0x68),
                    thumb_active: rgb(0x56, 0x5F, 0x89),
                    bar_track: rgb(0x29, 0x2E, 0x42),
                },
            ),
            "copper" => (
                "copper",
                true,
                ThemeColors {
                    tabbar: rgb(0x0E, 0x0C, 0x0B),
                    main: rgb(0x15, 0x13, 0x12),
                    sidebar: rgb(0x11, 0x0F, 0x0E),
                    surface: rgb(0x1E, 0x1A, 0x18),
                    input: rgb(0x12, 0x10, 0x0F),
                    hover: rgb(0x25, 0x20, 0x1D),
                    select: rgb(0x36, 0x26, 0x1E),
                    danger_bg: rgb(0x3A, 0x1D, 0x1E),
                    border: rgb(0x2D, 0x26, 0x22),
                    text: rgb(0xEC, 0xE4, 0xDC),
                    text_cut: rgb(0x75, 0x6B, 0x64),
                    muted: rgb(0x94, 0x87, 0x7D),
                    accent: rgb(0xE0, 0x7A, 0x48),
                    warn: rgb(0xE2, 0xAC, 0x52),
                    danger: rgb(0xDF, 0x5F, 0x5B),
                    dir: rgb(0xD9, 0xA7, 0x5A),
                    zip: rgb(0xB9, 0x83, 0x9B),
                    thumb: rgb(0x3E, 0x34, 0x2E),
                    thumb_active: rgb(0x5E, 0x4C, 0x42),
                    bar_track: rgb(0x24, 0x1F, 0x1C),
                },
            ),
            "carbon" => (
                "carbon",
                true,
                ThemeColors {
                    tabbar: rgb(0x12, 0x12, 0x11),
                    main: rgb(0x19, 0x19, 0x18),
                    sidebar: rgb(0x15, 0x15, 0x14),
                    surface: rgb(0x1F, 0x1F, 0x1D),
                    input: rgb(0x14, 0x14, 0x13),
                    hover: rgb(0x23, 0x23, 0x21),
                    select: rgb(0x26, 0x2D, 0x33),
                    danger_bg: rgb(0x34, 0x1F, 0x20),
                    border: rgb(0x28, 0x28, 0x26),
                    text: rgb(0xEA, 0xE8, 0xE3),
                    text_cut: rgb(0x73, 0x71, 0x6C),
                    muted: rgb(0x8A, 0x88, 0x82),
                    accent: rgb(0x4E, 0xC4, 0xD6),
                    warn: rgb(0xDD, 0xA8, 0x53),
                    danger: rgb(0xD9, 0x62, 0x5E),
                    dir: rgb(0xD4, 0xA9, 0x6A),
                    zip: rgb(0x9A, 0x8A, 0xC9),
                    thumb: rgb(0x38, 0x38, 0x35),
                    thumb_active: rgb(0x52, 0x52, 0x4D),
                    bar_track: rgb(0x24, 0x24, 0x22),
                },
            ),
            _ => (
                "graphite",
                true,
                ThemeColors {
                    tabbar: rgb(0x18, 0x18, 0x1A),
                    main: rgb(0x1E, 0x1E, 0x21),
                    sidebar: rgb(0x1A, 0x1A, 0x1D),
                    surface: rgb(0x23, 0x23, 0x27),
                    input: rgb(0x26, 0x26, 0x2B),
                    hover: rgb(0x28, 0x28, 0x2D),
                    select: rgb(0x31, 0x34, 0x3E),
                    danger_bg: rgb(0x3E, 0x1F, 0x22),
                    border: rgb(0x2D, 0x2D, 0x32),
                    text: rgb(0xE6, 0xE6, 0xEA),
                    text_cut: rgb(0x6E, 0x6E, 0x76),
                    muted: rgb(0x8C, 0x8C, 0x95),
                    accent: rgb(0x6B, 0x94, 0xD6),
                    warn: rgb(0xD4, 0xA0, 0x54),
                    danger: rgb(0xDF, 0x60, 0x66),
                    dir: rgb(0xD6, 0xA9, 0x62),
                    zip: rgb(0xB8, 0x8A, 0x68),
                    thumb: rgb(0x3E, 0x3E, 0x45),
                    thumb_active: rgb(0x5A, 0x5A, 0x64),
                    bar_track: rgb(0x28, 0x28, 0x2E),
                },
            ),
        };

        Self {
            theme_name: canonical.to_string(),
            is_dark,
            colors,
            font_ui: "Segoe UI Variable Text".to_string(),
            font_mono: "Consolas".to_string(),
            font_size: 13.5,
            row_height: 28.0,
            show_sidebar: true,
            show_statusbar: true,
            show_command_bar: true,
            show_hidden: true,
            single_click_open: false,
            confirm_delete: true,
            restore_session: true,
            startup_dir: String::new(),
            enable_usn_sync: true,
            enable_mft_sizes: true,
            copy_threads: 0,
            pinned_folders: Vec::new(),
        }
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        let Ok(content) = fs::read_to_string(&path) else {
            return Self::from_preset("graphite");
        };
        Self::load_from_str(&content)
    }

    pub fn load_from_str(content: &str) -> Self {
        let mut cfg = Self::from_preset("graphite");
        let mut has_dark_titlebar = false;
        let mut has_main_override = false;

        // Pass 1: apply base theme preset first
        for line in content.lines() {
            if let Some((k, v)) = parse_kv(line) {
                if k == "theme" {
                    if v.eq_ignore_ascii_case("custom") {
                        cfg.theme_name = "custom".to_string();
                    } else {
                        cfg = Self::from_preset(v);
                    }
                }
            }
        }

        // Pass 2: apply explicit field & hex color overrides
        for line in content.lines() {
            let Some((k, v)) = parse_kv(line) else {
                continue;
            };
            match k {
                "dark_titlebar" => {
                    cfg.is_dark = v.eq_ignore_ascii_case("true");
                    has_dark_titlebar = true;
                }
                "show_sidebar" => cfg.show_sidebar = v.eq_ignore_ascii_case("true"),
                "show_statusbar" => cfg.show_statusbar = v.eq_ignore_ascii_case("true"),
                "show_command_bar" => cfg.show_command_bar = v.eq_ignore_ascii_case("true"),
                "show_hidden" => cfg.show_hidden = v.eq_ignore_ascii_case("true"),
                "single_click_open" => cfg.single_click_open = v.eq_ignore_ascii_case("true"),
                "confirm_delete" => cfg.confirm_delete = v.eq_ignore_ascii_case("true"),
                "restore_session" => cfg.restore_session = v.eq_ignore_ascii_case("true"),
                "startup_dir" => cfg.startup_dir = v.to_string(),
                "enable_usn_sync" => cfg.enable_usn_sync = v.eq_ignore_ascii_case("true"),
                "enable_mft_sizes" => cfg.enable_mft_sizes = v.eq_ignore_ascii_case("true"),
                "copy_threads" => {
                    if let Ok(n) = v.parse::<usize>() {
                        cfg.copy_threads = n.min(16);
                    }
                }
                "font_ui" if !v.is_empty() => cfg.font_ui = v.to_string(),
                "font_mono" if !v.is_empty() => cfg.font_mono = v.to_string(),
                "font_size" => {
                    if let Ok(sz) = v.parse::<f32>() {
                        cfg.font_size = sz.clamp(10.0, 20.0);
                    }
                }
                "row_height" => {
                    if let Ok(h) = v.parse::<f32>() {
                        cfg.row_height = h.clamp(22.0, 40.0);
                    }
                }
                "bg_tabbar" => if let Some(c) = parse_hex_color(v) { cfg.colors.tabbar = c },
                "bg_main" => if let Some(c) = parse_hex_color(v) {
                    cfg.colors.main = c;
                    has_main_override = true;
                },
                "bg_sidebar" => if let Some(c) = parse_hex_color(v) { cfg.colors.sidebar = c },
                "bg_surface" => if let Some(c) = parse_hex_color(v) { cfg.colors.surface = c },
                "bg_input" => if let Some(c) = parse_hex_color(v) { cfg.colors.input = c },
                "bg_hover" => if let Some(c) = parse_hex_color(v) { cfg.colors.hover = c },
                "bg_select" => if let Some(c) = parse_hex_color(v) { cfg.colors.select = c },
                "border" => if let Some(c) = parse_hex_color(v) { cfg.colors.border = c },
                "text" => if let Some(c) = parse_hex_color(v) { cfg.colors.text = c },
                "muted" => if let Some(c) = parse_hex_color(v) { cfg.colors.muted = c },
                "accent" => if let Some(c) = parse_hex_color(v) { cfg.colors.accent = c },
                "dir" => if let Some(c) = parse_hex_color(v) { cfg.colors.dir = c },
                "zip" => if let Some(c) = parse_hex_color(v) { cfg.colors.zip = c },
                _ => {}
            }
        }
        if has_main_override && !has_dark_titlebar {
            cfg.is_dark = is_color_dark(cfg.colors.main);
            let dir_step = if cfg.is_dark { 1 } else { -1 };
            cfg.colors.text_cut = blend_rgb(cfg.colors.main, cfg.colors.text, 0.42);
            cfg.colors.thumb = shift_rgb(cfg.colors.main, dir_step * 34);
            cfg.colors.thumb_active = shift_rgb(cfg.colors.main, dir_step * 56);
            cfg.colors.bar_track = shift_rgb(cfg.colors.main, dir_step * 12);
        }
        cfg.pinned_folders = parse_toml_string_array(content, "pinned_folders");
        cfg
    }

    pub fn norm_pin_key(s: &str) -> String {
        let mut out = s.trim().replace('/', "\\").to_ascii_lowercase();
        while out.len() > 3 && out.ends_with('\\') {
            out.pop();
        }
        out
    }

    fn clean_pin_display(path: &std::path::Path) -> String {
        let mut s = path.to_string_lossy().trim().replace('/', "\\");
        while s.len() > 3 && s.ends_with('\\') {
            s.pop();
        }
        s
    }

    pub fn is_pinned(&self, path: &std::path::Path) -> bool {
        let key = Self::norm_pin_key(&path.to_string_lossy());
        self.pinned_folders.iter().any(|p| Self::norm_pin_key(p) == key)
    }

    /// Toggles `path` in `pinned_folders`. Returns `true` if now pinned, `false` if removed.
    pub fn toggle_pin(&mut self, path: &std::path::Path) -> bool {
        let key = Self::norm_pin_key(&path.to_string_lossy());
        if let Some(pos) = self.pinned_folders.iter().position(|p| Self::norm_pin_key(p) == key) {
            self.pinned_folders.remove(pos);
            false
        } else {
            let clean = Self::clean_pin_display(path);
            if clean.is_empty() {
                return false;
            }
            self.pinned_folders.push(clean);
            true
        }
    }

    pub fn pin_move_bounds(&self, path: &std::path::Path) -> (bool, bool) {
        let key = Self::norm_pin_key(&path.to_string_lossy());
        match self.pinned_folders.iter().position(|p| Self::norm_pin_key(p) == key) {
            Some(pos) => (pos > 0, pos + 1 < self.pinned_folders.len()),
            None => (false, false),
        }
    }

    pub fn move_pin(&mut self, path: &std::path::Path, delta: isize) -> bool {
        let key = Self::norm_pin_key(&path.to_string_lossy());
        let Some(pos) = self.pinned_folders.iter().position(|p| Self::norm_pin_key(p) == key) else {
            return false;
        };
        let next = pos as isize + delta;
        if next < 0 || (next as usize) >= self.pinned_folders.len() {
            return false;
        }
        self.pinned_folders.swap(pos, next as usize);
        true
    }

    pub fn apply_preset(&mut self, name: &str) {
        let base = Self::from_preset(name);
        self.theme_name = base.theme_name;
        self.is_dark = base.is_dark;
        self.colors = base.colors;
    }

    pub fn next_preset_name(&self) -> &'static str {
        let idx = PRESETS
            .iter()
            .position(|&p| p == self.theme_name)
            .unwrap_or(0);
        PRESETS[(idx + 1) % PRESETS.len()]
    }

    pub fn custom_color_slot(&self, slot: u8) -> u32 {
        match slot {
            0 => self.colors.main,
            1 => self.colors.surface,
            2 => self.colors.accent,
            3 => self.colors.text,
            _ => self.colors.dir,
        }
    }

    pub fn set_custom_color(&mut self, slot: u8, color: u32) {
        self.theme_name = "custom".to_string();
        match slot {
            0 => {
                self.colors.main = color;
                self.is_dark = is_color_dark(color);
                let step = if self.is_dark { 1 } else { -1 };
                self.colors.tabbar = shift_rgb(color, -step * 9);
                self.colors.sidebar = shift_rgb(color, -step * 5);
                self.colors.surface = shift_rgb(color, step * 10);
                self.colors.input = shift_rgb(color, -step * 4);
                self.colors.hover = shift_rgb(color, step * 16);
                self.colors.select = blend_rgb(color, self.colors.accent, 0.22);
                self.colors.border = shift_rgb(color, step * 24);
                self.colors.thumb = shift_rgb(color, step * 36);
                self.colors.thumb_active = shift_rgb(color, step * 58);
                self.colors.bar_track = shift_rgb(color, step * 14);
                self.colors.danger_bg = blend_rgb(color, self.colors.danger, 0.20);
                self.colors.muted = blend_rgb(color, self.colors.text, 0.56);
                self.colors.text_cut = blend_rgb(color, self.colors.text, 0.42);
            }
            1 => {
                let step = if self.is_dark { 1 } else { -1 };
                self.colors.surface = color;
                self.colors.hover = shift_rgb(color, step * 8);
                self.colors.border = shift_rgb(color, step * 16);
            }
            2 => {
                self.colors.accent = color;
                self.colors.select = blend_rgb(self.colors.main, color, 0.22);
            }
            3 => {
                self.colors.text = color;
                self.colors.muted = blend_rgb(self.colors.main, color, 0.56);
                self.colors.text_cut = blend_rgb(self.colors.main, color, 0.42);
            }
            _ => {
                self.colors.dir = color;
            }
        }
    }

    pub fn format_toml(&self) -> String {
        let pins_toml = format_toml_string_array("pinned_folders", &self.pinned_folders);
        let persist_colors = self.theme_name == "custom"
            || self.colors != Self::from_preset(&self.theme_name).colors;
        let color_section = if persist_colors {
            let c = self.colors;
            format!(
                "# Custom theme colors\n\
                 dark_titlebar = {}\n\
                 bg_tabbar = \"{}\"\n\
                 bg_main = \"{}\"\n\
                 bg_sidebar = \"{}\"\n\
                 bg_surface = \"{}\"\n\
                 bg_input = \"{}\"\n\
                 bg_hover = \"{}\"\n\
                 bg_select = \"{}\"\n\
                 border = \"{}\"\n\
                 text = \"{}\"\n\
                 muted = \"{}\"\n\
                 accent = \"{}\"\n\
                 dir = \"{}\"\n\
                 zip = \"{}\"\n",
                self.is_dark,
                format_hex_color(c.tabbar),
                format_hex_color(c.main),
                format_hex_color(c.sidebar),
                format_hex_color(c.surface),
                format_hex_color(c.input),
                format_hex_color(c.hover),
                format_hex_color(c.select),
                format_hex_color(c.border),
                format_hex_color(c.text),
                format_hex_color(c.muted),
                format_hex_color(c.accent),
                format_hex_color(c.dir),
                format_hex_color(c.zip),
            )
        } else {
            "# Optional hex color overrides (uncomment any line to customize):\n\
             # bg_main = \"#1E1E21\"\n\
             # bg_sidebar = \"#1A1A1D\"\n\
             # bg_surface = \"#232327\"\n\
             # accent = \"#6B94D6\"\n\
             # text = \"#E6E6EA\"\n\
             # dir = \"#D6A962\"\n\
             # zip = \"#B88A68\"\n"
                .to_string()
        };

        format!(
            "# fastfm configuration\n\
             # Presets: carbon, graphite, paper, obsidian, windy, nord, monochrome, gruvbox, tokyo, copper (or custom)\n\
             # Press Ctrl+, for Settings, Ctrl+Shift+P to cycle themes, or F5 to reload.\n\n\
             # Appearance\n\
             theme = \"{}\"\n\
             show_sidebar = {}\n\
             show_statusbar = {}\n\
             show_command_bar = {}\n\
             row_height = {:.0}\n\
             font_size = {:.1}\n\
             font_ui = \"{}\"\n\
             font_mono = \"{}\"\n\n\
             # Behavior\n\
             show_hidden = {}\n\
             single_click_open = {}\n\
             confirm_delete = {}\n\
             restore_session = {}\n\
             startup_dir = \"{}\"\n\n\
             # Quick Access\n\
             {}\n\
             # Performance\n\
             enable_usn_sync = {}\n\
             enable_mft_sizes = {}\n\
             copy_threads = {}\n\n\
             {}",
            self.theme_name,
            self.show_sidebar,
            self.show_statusbar,
            self.show_command_bar,
            self.row_height,
            self.font_size,
            self.font_ui,
            self.font_mono,
            self.show_hidden,
            self.single_click_open,
            self.confirm_delete,
            self.restore_session,
            self.startup_dir.replace('"', ""),
            pins_toml,
            self.enable_usn_sync,
            self.enable_mft_sizes,
            self.copy_threads,
            color_section,
        )
    }

    pub fn save(&self) -> Result<PathBuf, String> {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("Cannot create config dir: {e}"))?;
        }
        let body = self.format_toml();
        fs::write(&path, body).map_err(|e| format!("Cannot write config: {e}"))?;
        Ok(path)
    }
}

fn format_hex_color(c: u32) -> String {
    let r = c & 0xFF;
    let g = (c >> 8) & 0xFF;
    let b = (c >> 16) & 0xFF;
    format!("#{r:02X}{g:02X}{b:02X}")
}

fn is_color_dark(c: u32) -> bool {
    let r = (c & 0xFF) as f32;
    let g = ((c >> 8) & 0xFF) as f32;
    let b = ((c >> 16) & 0xFF) as f32;
    (0.299 * r + 0.587 * g + 0.114 * b) < 128.0
}

fn shift_rgb(c: u32, delta: i32) -> u32 {
    let r = ((c & 0xFF) as i32 + delta).clamp(0, 255) as u8;
    let g = (((c >> 8) & 0xFF) as i32 + delta).clamp(0, 255) as u8;
    let b = (((c >> 16) & 0xFF) as i32 + delta).clamp(0, 255) as u8;
    rgb(r, g, b)
}

fn blend_rgb(a: u32, b: u32, t: f32) -> u32 {
    let t = t.clamp(0.0, 1.0);
    let inv = 1.0 - t;
    let ar = (a & 0xFF) as f32;
    let ag = ((a >> 8) & 0xFF) as f32;
    let ab = ((a >> 16) & 0xFF) as f32;
    let br = (b & 0xFF) as f32;
    let bg = ((b >> 8) & 0xFF) as f32;
    let bb = ((b >> 16) & 0xFF) as f32;
    rgb(
        (ar * inv + br * t).round().clamp(0.0, 255.0) as u8,
        (ag * inv + bg * t).round().clamp(0.0, 255.0) as u8,
        (ab * inv + bb * t).round().clamp(0.0, 255.0) as u8,
    )
}

fn strip_inline_comment(line: &str) -> &str {
    let mut in_quote: Option<char> = None;
    for (idx, ch) in line.char_indices() {
        match in_quote {
            Some(q) if ch == q => in_quote = None,
            Some(_) => {}
            None if ch == '"' || ch == '\'' => in_quote = Some(ch),
            None if ch == '#' => return &line[..idx],
            None => {}
        }
    }
    line
}

fn parse_kv(line: &str) -> Option<(&str, &str)> {
    let trimmed = strip_inline_comment(line).trim();
    if trimmed.is_empty() || trimmed.starts_with('[') {
        return None;
    }
    let (k, v) = trimmed.split_once('=')?;
    let k = k.trim();
    let v = v.trim().trim_matches('"').trim_matches('\'');
    Some((k, v))
}

fn parse_hex_color(s: &str) -> Option<u32> {
    let hex = s.trim().strip_prefix('#').unwrap_or(s.trim());
    if hex.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
    Some(rgb(r, g, b))
}

fn format_toml_string_array(key: &str, items: &[String]) -> String {
    if items.is_empty() {
        return format!("{key} = []\n");
    }
    let mut out = format!("{key} = [\n");
    for item in items {
        let escaped = item.replace('\\', "\\\\").replace('"', "\\\"");
        out.push_str("  \"");
        out.push_str(&escaped);
        out.push_str("\",\n");
    }
    out.push_str("]\n");
    out
}

fn parse_toml_string_array(content: &str, key: &str) -> Vec<String> {
    let mut start_offset: Option<usize> = None;
    let mut byte_pos = 0usize;
    for raw_line in content.split_inclusive('\n') {
        let line = raw_line.trim_start();
        if !line.starts_with('#') {
            if let Some(rest) = line.strip_prefix(key) {
                let rest_trimmed = rest.trim_start();
                if let Some(after_eq) = rest_trimmed.strip_prefix('=') {
                    if let Some(rel_b) = after_eq.find('[') {
                        let line_lead = raw_line.len() - line.len();
                        let after_eq_off =
                            raw_line.len() - after_eq.len();
                        let _ = line_lead;
                        start_offset = Some(byte_pos + after_eq_off + rel_b + 1);
                        break;
                    }
                }
            }
        }
        byte_pos += raw_line.len();
    }

    let Some(offset) = start_offset else {
        return Vec::new();
    };
    let tail = &content[offset..];
    let mut chars = tail.chars().peekable();
    let mut result = Vec::new();
    let mut seen: Vec<String> = Vec::new();

    while let Some(c) = chars.next() {
        match c {
            ']' => break,
            '#' => {
                for cc in chars.by_ref() {
                    if cc == '\n' {
                        break;
                    }
                }
            }
            '"' => {
                let mut s = String::new();
                while let Some(cc) = chars.next() {
                    if cc == '\\' {
                        if let Some(esc) = chars.next() {
                            match esc {
                                '\\' => s.push('\\'),
                                '"' => s.push('"'),
                                'n' => s.push('\n'),
                                't' => s.push('\t'),
                                other => {
                                    s.push('\\');
                                    s.push(other);
                                }
                            }
                        }
                    } else if cc == '"' {
                        break;
                    } else {
                        s.push(cc);
                    }
                }
                let trimmed = s.trim();
                if !trimmed.is_empty() {
                    let norm = AppConfig::norm_pin_key(trimmed);
                    if !seen.contains(&norm) {
                        seen.push(norm);
                        result.push(trimmed.to_string());
                    }
                }
            }
            '\'' => {
                let mut s = String::new();
                for cc in chars.by_ref() {
                    if cc == '\'' {
                        break;
                    }
                    s.push(cc);
                }
                let trimmed = s.trim();
                if !trimmed.is_empty() {
                    let norm = AppConfig::norm_pin_key(trimmed);
                    if !seen.contains(&norm) {
                        seen.push(norm);
                        result.push(trimmed.to_string());
                    }
                }
            }
            _ => {}
        }
    }
    result
}

#[cfg(test)]
mod portable_tests {
    use super::*;

    #[test]
    fn test_portable_marker_detection() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("fastfm_port_{}_{}", std::process::id(), nanos));
        let _ = fs::create_dir_all(&dir);

        assert_eq!(AppConfig::portable_dir_for(&dir), None);

        let marker = dir.join("portable.txt");
        fs::write(&marker, "portable mode\n").unwrap();
        assert_eq!(AppConfig::portable_dir_for(&dir), Some(dir.clone()));

        let _ = fs::remove_file(&marker);
        let _ = fs::remove_dir(&dir);
    }

    #[test]
    fn test_carbon_preset_elevation_and_registration() {
        assert!(PRESETS.contains(&"carbon"));
        let cfg = AppConfig::from_preset("carbon");
        assert_eq!(cfg.theme_name, "carbon");
        assert!(cfg.is_dark);
        assert_ne!(cfg.colors.tabbar, cfg.colors.sidebar);
        assert_ne!(cfg.colors.sidebar, cfg.colors.main);
        assert_ne!(cfg.colors.main, cfg.colors.surface);
        assert_ne!(cfg.colors.input, cfg.colors.surface);
        assert_ne!(cfg.colors.border, cfg.colors.select);
    }

    #[test]
    fn test_pinned_folders_toml_roundtrip() {
        let mut cfg = AppConfig::from_preset("nord");
        assert!(cfg.toggle_pin(std::path::Path::new(r"C:\Users\mahan\fastfm\")));
        assert!(cfg.toggle_pin(std::path::Path::new(r"D:\Projects\C# Apps")));
        assert!(cfg.is_pinned(std::path::Path::new(r"c:\users\mahan\fastfm")));

        let serialized = format_toml_string_array("pinned_folders", &cfg.pinned_folders);
        let parsed = parse_toml_string_array(&serialized, "pinned_folders");
        assert_eq!(
            parsed,
            vec![
                r"C:\Users\mahan\fastfm".to_string(),
                r"D:\Projects\C# Apps".to_string()
            ]
        );

        assert!(cfg.move_pin(std::path::Path::new(r"D:\Projects\C# Apps"), -1));
        assert_eq!(cfg.pinned_folders[0], r"D:\Projects\C# Apps");
        assert!(!cfg.toggle_pin(std::path::Path::new(r"C:\Users\mahan\fastfm")));
        assert_eq!(cfg.pinned_folders.len(), 1);
    }

    #[test]
    fn test_copper_preset_elevation_and_registration() {
        assert!(PRESETS.contains(&"copper"));
        let cfg = AppConfig::from_preset("copper");
        assert_eq!(cfg.theme_name, "copper");
        assert!(cfg.is_dark);
        assert_ne!(cfg.colors.tabbar, cfg.colors.sidebar);
        assert_ne!(cfg.colors.sidebar, cfg.colors.main);
        assert_ne!(cfg.colors.main, cfg.colors.surface);
        assert_ne!(cfg.colors.input, cfg.colors.surface);
        assert_ne!(cfg.colors.border, cfg.colors.select);
    }

    #[test]
    fn test_custom_theme_roundtrip_and_auto_dark_mode() {
        let mut cfg = AppConfig::from_preset("copper");
        cfg.set_custom_color(0, rgb(0xF2, 0xEF, 0xEA));
        cfg.set_custom_color(2, rgb(0xC8, 0x4B, 0x31));
        cfg.set_custom_color(3, rgb(0x1B, 0x1A, 0x18));
        assert_eq!(cfg.theme_name, "custom");
        assert!(!cfg.is_dark);

        let toml = cfg.format_toml();
        let reloaded = AppConfig::load_from_str(&toml);
        assert_eq!(reloaded.theme_name, "custom");
        assert!(!reloaded.is_dark);
        assert_eq!(reloaded.colors.main, rgb(0xF2, 0xEF, 0xEA));
        assert_eq!(reloaded.colors.accent, rgb(0xC8, 0x4B, 0x31));
        assert_eq!(reloaded.colors.text, rgb(0x1B, 0x1A, 0x18));
    }

    #[test]
    fn test_preset_manual_override_preserved_on_save() {
        let raw = "theme = \"nord\"\naccent = \"#E07A48\"\n";
        let cfg = AppConfig::load_from_str(raw);
        assert_eq!(cfg.theme_name, "nord");
        assert_eq!(cfg.colors.accent, rgb(0xE0, 0x7A, 0x48));
        let reloaded = AppConfig::load_from_str(&cfg.format_toml());
        assert_eq!(reloaded.colors.accent, rgb(0xE0, 0x7A, 0x48));
    }
}

