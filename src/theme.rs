use std::path::PathBuf;

pub const fn rgb(r: u8, g: u8, b: u8) -> u32 {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

#[derive(Clone, Debug)]
pub struct Theme {
    pub name: String,
    pub is_light: bool,
    pub row_height: f32,
    pub sidebar_width: f32,
    pub bg_tabbar: u32,
    pub bg_main: u32,
    pub bg_sidebar: u32,
    pub bg_surface: u32,
    pub bg_input: u32,
    pub bg_hover: u32,
    pub bg_select: u32,
    pub bg_danger: u32,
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

pub const PRESET_NAMES: &[&str] = &["obsidian", "nord", "gruvbox", "tokyo", "light"];

impl Theme {
    pub fn from_preset(name: &str) -> Self {
        match name.trim().to_ascii_lowercase().as_str() {
            "nord" => Self {
                name: "nord".into(),
                is_light: false,
                row_height: 26.0,
                sidebar_width: 192.0,
                bg_tabbar: rgb(0x24, 0x29, 0x33),
                bg_main: rgb(0x2E, 0x34, 0x40),
                bg_sidebar: rgb(0x29, 0x2E, 0x39),
                bg_surface: rgb(0x33, 0x3A, 0x47),
                bg_input: rgb(0x3B, 0x42, 0x52),
                bg_hover: rgb(0x3B, 0x42, 0x52),
                bg_select: rgb(0x3D, 0x51, 0x6A),
                bg_danger: rgb(0x5B, 0x2C, 0x33),
                border: rgb(0x43, 0x4C, 0x5E),
                text: rgb(0xEC, 0xEF, 0xF4),
                text_cut: rgb(0x7B, 0x88, 0xA1),
                muted: rgb(0xA3, 0xAE, 0xC2),
                accent: rgb(0x88, 0xC0, 0xD0),
                warn: rgb(0xEB, 0xCB, 0x8B),
                danger: rgb(0xBF, 0x61, 0x6A),
                dir: rgb(0xEB, 0xCB, 0x8B),
                zip: rgb(0xB4, 0x8E, 0xAD),
                thumb: rgb(0x4C, 0x56, 0x6A),
                thumb_active: rgb(0x61, 0x6E, 0x88),
                bar_track: rgb(0x43, 0x4C, 0x5E),
            },
            "gruvbox" => Self {
                name: "gruvbox".into(),
                is_light: false,
                row_height: 26.0,
                sidebar_width: 192.0,
                bg_tabbar: rgb(0x1D, 0x20, 0x21),
                bg_main: rgb(0x28, 0x28, 0x28),
                bg_sidebar: rgb(0x24, 0x24, 0x24),
                bg_surface: rgb(0x32, 0x30, 0x2F),
                bg_input: rgb(0x3C, 0x38, 0x36),
                bg_hover: rgb(0x3C, 0x38, 0x36),
                bg_select: rgb(0x4E, 0x43, 0x36),
                bg_danger: rgb(0x5A, 0x23, 0x1E),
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
            "tokyo" => Self {
                name: "tokyo".into(),
                is_light: false,
                row_height: 26.0,
                sidebar_width: 192.0,
                bg_tabbar: rgb(0x13, 0x14, 0x1C),
                bg_main: rgb(0x1A, 0x1B, 0x26),
                bg_sidebar: rgb(0x16, 0x16, 0x1E),
                bg_surface: rgb(0x1F, 0x23, 0x35),
                bg_input: rgb(0x24, 0x28, 0x3B),
                bg_hover: rgb(0x29, 0x2E, 0x42),
                bg_select: rgb(0x2E, 0x3C, 0x64),
                bg_danger: rgb(0x4C, 0x1E, 0x2B),
                border: rgb(0x33, 0x39, 0x52),
                text: rgb(0xC0, 0xCA, 0xF5),
                text_cut: rgb(0x56, 0x5F, 0x89),
                muted: rgb(0x78, 0x82, 0xA8),
                accent: rgb(0x7A, 0xA2, 0xF7),
                warn: rgb(0xE0, 0xAF, 0x68),
                danger: rgb(0xF7, 0x76, 0x8E),
                dir: rgb(0xE0, 0xAF, 0x68),
                zip: rgb(0xBB, 0x9A, 0xF7),
                thumb: rgb(0x3B, 0x42, 0x61),
                thumb_active: rgb(0x54, 0x5C, 0x7E),
                bar_track: rgb(0x33, 0x39, 0x52),
            },
            "light" => Self {
                name: "light".into(),
                is_light: true,
                row_height: 26.0,
                sidebar_width: 192.0,
                bg_tabbar: rgb(0xE5, 0xE8, 0xEE),
                bg_main: rgb(0xFB, 0xFC, 0xFE),
                bg_sidebar: rgb(0xF3, 0xF5, 0xF8),
                bg_surface: rgb(0xF1, 0xF3, 0xF7),
                bg_input: rgb(0xFF, 0xFF, 0xFF),
                bg_hover: rgb(0xEB, 0xEF, 0xF6),
                bg_select: rgb(0xD8, 0xE8, 0xFD),
                bg_danger: rgb(0xFD, 0xE3, 0xE5),
                border: rgb(0xD4, 0xDA, 0xE4),
                text: rgb(0x1A, 0x1E, 0x26),
                text_cut: rgb(0x98, 0xA2, 0xB3),
                muted: rgb(0x5A, 0x64, 0x75),
                accent: rgb(0x1A, 0x73, 0xE8),
                warn: rgb(0xD9, 0x77, 0x06),
                danger: rgb(0xDC, 0x26, 0x26),
                dir: rgb(0xD9, 0x8C, 0x1F),
                zip: rgb(0x7C, 0x3A, 0xED),
                thumb: rgb(0xBD, 0xC6, 0xD4),
                thumb_active: rgb(0x94, 0xA3, 0xB8),
                bar_track: rgb(0xDC, 0xE1, 0xEA),
            },
            _ => Self {
                name: "obsidian".into(),
                is_light: false,
                row_height: 26.0,
                sidebar_width: 192.0,
                bg_tabbar: rgb(0x0D, 0x0F, 0x13),
                bg_main: rgb(0x11, 0x13, 0x17),
                bg_sidebar: rgb(0x14, 0x17, 0x1C),
                bg_surface: rgb(0x17, 0x1A, 0x20),
                bg_input: rgb(0x1D, 0x21, 0x29),
                bg_hover: rgb(0x1D, 0x22, 0x2B),
                bg_select: rgb(0x1E, 0x31, 0x48),
                bg_danger: rgb(0x45, 0x1A, 0x1E),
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
        }
    }

    pub fn next_preset_name(&self) -> &'static str {
        let cur = PRESET_NAMES
            .iter()
            .position(|&p| p.eq_ignore_ascii_case(&self.name))
            .unwrap_or(0);
        PRESET_NAMES[(cur + 1) % PRESET_NAMES.len()]
    }

    pub fn config_path() -> PathBuf {
        if let Ok(appdata) = std::env::var("APPDATA") {
            PathBuf::from(appdata).join("fastfm").join("config.ini")
        } else {
            PathBuf::from("fastfm.ini")
        }
    }

    // Zero disk writes on startup: loads config.ini only if it already exists
    pub fn load() -> Self {
        let path = Self::config_path();
        let Ok(content) = std::fs::read_to_string(&path) else {
            return Self::from_preset("obsidian");
        };
        Self::parse_ini(&content)
    }

    fn parse_ini(content: &str) -> Self {
        let mut preset = "obsidian";
        let mut overrides: Vec<(&str, &str)> = Vec::new();
        for raw_line in content.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with(';') || line.starts_with('[') {
                continue;
            }
            if let Some((k, v)) = line.split_once('=') {
                let key = k.trim();
                let val = v.split('#').next().unwrap_or("").trim();
                if key.eq_ignore_ascii_case("theme") {
                    preset = val;
                } else {
                    overrides.push((key, val));
                }
            }
        }

        let mut t = Self::from_preset(preset);
        for (k, v) in overrides {
            match k.to_ascii_lowercase().as_str() {
                "row_height" => {
                    if let Ok(n) = v.parse::<f32>() {
                        t.row_height = n.clamp(20.0, 40.0);
                    }
                }
                "sidebar_width" => {
                    if let Ok(n) = v.parse::<f32>() {
                        t.sidebar_width = n.clamp(130.0, 320.0);
                    }
                }
                "is_light" => {
                    t.is_light = matches!(v.to_ascii_lowercase().as_str(), "1" | "true" | "yes");
                }
                "bg_tabbar" => if let Some(c) = parse_hex(v) { t.bg_tabbar = c; },
                "bg_main" => if let Some(c) = parse_hex(v) { t.bg_main = c; },
                "bg_sidebar" => if let Some(c) = parse_hex(v) { t.bg_sidebar = c; },
                "bg_surface" => if let Some(c) = parse_hex(v) { t.bg_surface = c; },
                "bg_input" => if let Some(c) = parse_hex(v) { t.bg_input = c; },
                "bg_hover" => if let Some(c) = parse_hex(v) { t.bg_hover = c; },
                "bg_select" => if let Some(c) = parse_hex(v) { t.bg_select = c; },
                "border" => if let Some(c) = parse_hex(v) { t.border = c; },
                "text" => if let Some(c) = parse_hex(v) { t.text = c; },
                "muted" => if let Some(c) = parse_hex(v) { t.muted = c; },
                "accent" => if let Some(c) = parse_hex(v) { t.accent = c; },
                "dir" => if let Some(c) = parse_hex(v) { t.dir = c; },
                "zip" => if let Some(c) = parse_hex(v) { t.zip = c; },
                _ => {}
            }
        }
        t
    }

    pub fn ensure_config_file(current_preset: &str) -> Result<PathBuf, String> {
        let path = Self::config_path();
        if path.exists() {
            return Ok(path);
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let template = format!(
            "# fastfm configuration (press F5 or Right-Click -> Theme -> Reload config to apply)\n\
             # Presets: obsidian, nord, gruvbox, tokyo, light\n\
             theme = {current_preset}\n\
             row_height = 26\n\
             sidebar_width = 192\n\n\
             # Optional hex color overrides (uncomment to customize):\n\
             # bg_main = #111317\n\
             # bg_sidebar = #14171C\n\
             # bg_surface = #171A20\n\
             # bg_select = #1E3148\n\
             # text = #E6EAF0\n\
             # muted = #8892A0\n\
             # accent = #4C9AFF\n\
             # dir = #E5B567\n\
             # zip = #A78BFA\n"
        );
        std::fs::write(&path, template).map_err(|e| e.to_string())?;
        Ok(path)
    }

    pub fn save_preset(preset: &str) -> Result<PathBuf, String> {
        let path = Self::ensure_config_file(preset)?;
        let content = std::fs::read_to_string(&path).unwrap_or_default();
        let mut replaced = false;
        let mut out = String::with_capacity(content.len() + 32);
        for line in content.lines() {
            let trimmed = line.trim();
            if !trimmed.starts_with('#') && !trimmed.starts_with(';') {
                if let Some((k, _)) = trimmed.split_once('=') {
                    if k.trim().eq_ignore_ascii_case("theme") {
                        out.push_str(&format!("theme = {preset}\n"));
                        replaced = true;
                        continue;
                    }
                }
            }
            out.push_str(line);
            out.push('\n');
        }
        if !replaced {
            out.push_str(&format!("theme = {preset}\n"));
        }
        std::fs::write(&path, out).map_err(|e| e.to_string())?;
        Ok(path)
    }
}

fn parse_hex(s: &str) -> Option<u32> {
    let hex = s.trim().trim_start_matches('#');
    if hex.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
    Some(rgb(r, g, b))
}
