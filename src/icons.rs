use std::collections::{HashMap, VecDeque};
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};

pub const WM_APP_ICON_READY: u32 = 0x8000 + 4;

const SHGFI_ICON: u32 = 0x0000_0100;
const SHGFI_SMALLICON: u32 = 0x0000_0001;
const SHGFI_USEFILEATTRIBUTES: u32 = 0x0000_0010;
const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x0000_0010;
const FILE_ATTRIBUTE_NORMAL: u32 = 0x0000_0080;
const DI_NORMAL: u32 = 0x0003;
const MAX_PATH_ICONS: usize = 512;

pub const DIR_ICON_KEY: [u8; 8] = [0xFF; 8];
pub const GENERIC_FILE_KEY: [u8; 8] = [0u8; 8];

#[repr(C)]
struct ShFileInfoW {
    h_icon: *mut c_void,
    i_icon: i32,
    dw_attributes: u32,
    sz_display_name: [u16; 260],
    sz_type_name: [u16; 80],
}

#[link(name = "shell32")]
#[allow(non_snake_case)]
extern "system" {
    fn SHGetFileInfoW(
        pszPath: *const u16,
        dwFileAttributes: u32,
        psfi: *mut ShFileInfoW,
        cbFileInfo: u32,
        uFlags: u32,
    ) -> usize;
}

#[link(name = "user32")]
#[allow(non_snake_case)]
extern "system" {
    fn DrawIconEx(
        hdc: *mut c_void,
        xLeft: i32,
        yTop: i32,
        hIcon: *mut c_void,
        cxWidth: i32,
        cyHeight: i32,
        istepIfAniCur: u32,
        hbrFlickerFreeDraw: *mut c_void,
        diFlags: u32,
    ) -> i32;
    fn DestroyIcon(hIcon: *mut c_void) -> i32;
    fn PostMessageW(hwnd: *mut c_void, msg: u32, wparam: usize, lparam: isize) -> i32;
}

#[inline(always)]
pub fn ext_key_from_utf16(ext: &[u16], is_dir: bool) -> [u8; 8] {
    if is_dir {
        return DIR_ICON_KEY;
    }
    if ext.is_empty() || ext.len() > 8 {
        return GENERIC_FILE_KEY;
    }
    let mut key = [0u8; 8];
    for (i, &c) in ext.iter().enumerate() {
        if c == 0 || c > 127 {
            return GENERIC_FILE_KEY;
        }
        let b = c as u8;
        key[i] = if b.is_ascii_uppercase() { b + 32 } else { b };
    }
    key
}

#[inline]
pub fn ext_key_from_name_str(name: &str, is_dir: bool) -> [u8; 8] {
    if is_dir {
        return DIR_ICON_KEY;
    }
    let Some(dot) = name.rfind('.') else {
        return GENERIC_FILE_KEY;
    };
    if dot == 0 || dot + 1 >= name.len() {
        return GENERIC_FILE_KEY;
    }
    let ext = &name[dot + 1..];
    if ext.len() > 8 || !ext.is_ascii() {
        return GENERIC_FILE_KEY;
    }
    let mut key = [0u8; 8];
    for (i, b) in ext.bytes().enumerate() {
        key[i] = b.to_ascii_lowercase();
    }
    key
}

#[inline(always)]
pub fn needs_per_file_icon(key: [u8; 8]) -> bool {
    matches!(
        &key,
        b"exe\0\0\0\0\0"
            | b"lnk\0\0\0\0\0"
            | b"ico\0\0\0\0\0"
            | b"cur\0\0\0\0\0"
            | b"msi\0\0\0\0\0"
            | b"scr\0\0\0\0\0"
            | b"cpl\0\0\0\0\0"
            | b"url\0\0\0\0\0"
    )
}

enum IconReq {
    Ext([u8; 8]),
    Path { path: PathBuf, fallback: [u8; 8] },
}

enum IconRes {
    Ext { key: [u8; 8], hicon: isize },
    Path { path: PathBuf, hicon: isize },
}

pub struct IconCache {
    map: HashMap<[u8; 8], Option<isize>>,
    path_map: HashMap<PathBuf, Option<isize>>,
    path_order: VecDeque<PathBuf>,
    req_tx: mpsc::Sender<IconReq>,
    res_rx: mpsc::Receiver<IconRes>,
    resolved_count: usize,
}

impl IconCache {
    pub fn new(hwnd: HWND) -> Self {
        let hwnd_raw = hwnd.0 as isize;
        let (req_tx, req_rx) = mpsc::channel::<IconReq>();
        let (res_tx, res_rx) = mpsc::channel::<IconRes>();

        std::thread::Builder::new()
            .name("fastfm-icons".into())
            .spawn(move || {
                let mut com_ready = false;
                while let Ok(first) = req_rx.recv() {
                    if !com_ready {
                        unsafe {
                            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                        }
                        com_ready = true;
                    }
                    let mut batch = Vec::with_capacity(24);
                    batch.push(first);
                    while batch.len() < 24 {
                        match req_rx.try_recv() {
                            Ok(more) => batch.push(more),
                            Err(_) => break,
                        }
                    }

                    let mut any = false;
                    for req in batch {
                        match req {
                            IconReq::Ext(key) => {
                                let hicon = fetch_shell_icon(key);
                                let _ = res_tx.send(IconRes::Ext { key, hicon });
                                any = true;
                            }
                            IconReq::Path { path, fallback } => {
                                let hicon = fetch_path_icon(&path, fallback);
                                let _ = res_tx.send(IconRes::Path { path, hicon });
                                any = true;
                            }
                        }
                    }
                    if any {
                        unsafe {
                            PostMessageW(hwnd_raw as *mut c_void, WM_APP_ICON_READY, 0, 0);
                        }
                    }
                }
            })
            .expect("failed to spawn icon worker");

        Self {
            map: HashMap::with_capacity(64),
            path_map: HashMap::with_capacity(128),
            path_order: VecDeque::with_capacity(MAX_PATH_ICONS + 16),
            req_tx,
            res_rx,
            resolved_count: 0,
        }
    }

    #[inline]
    pub fn get_or_request(&mut self, key: [u8; 8]) -> Option<*mut c_void> {
        if let Some(slot) = self.map.get(&key) {
            return slot.and_then(|raw| {
                if raw != 0 {
                    Some(raw as *mut c_void)
                } else {
                    None
                }
            });
        }
        self.map.insert(key, None);
        let _ = self.req_tx.send(IconReq::Ext(key));
        None
    }

    pub fn get_or_request_path(&mut self, path: &Path, fallback: [u8; 8]) -> Option<*mut c_void> {
        if let Some(slot) = self.path_map.get(path) {
            if let Some(raw) = *slot {
                if raw != 0 {
                    return Some(raw as *mut c_void);
                }
            }
            return self.get_or_request(fallback);
        }

        let owned = path.to_path_buf();
        self.path_map.insert(owned.clone(), None);
        self.path_order.push_back(owned.clone());
        let _ = self.req_tx.send(IconReq::Path {
            path: owned,
            fallback,
        });
        self.evict_old_path_icons();
        self.get_or_request(fallback)
    }

    fn evict_old_path_icons(&mut self) {
        while self.path_order.len() > MAX_PATH_ICONS {
            if let Some(old) = self.path_order.pop_front() {
                if let Some(Some(raw)) = self.path_map.remove(&old) {
                    if raw != 0 {
                        unsafe {
                            DestroyIcon(raw as *mut c_void);
                        }
                    }
                }
            }
        }
    }

    pub fn drain_ready(&mut self) -> usize {
        let mut added = 0usize;
        while let Ok(res) = self.res_rx.try_recv() {
            match res {
                IconRes::Ext { key, hicon } => {
                    if let Some(Some(prev)) = self.map.insert(key, Some(hicon)) {
                        if prev != 0 && prev != hicon {
                            unsafe { DestroyIcon(prev as *mut c_void); }
                        }
                    }
                    added += 1;
                    self.resolved_count += 1;
                }
                IconRes::Path { path, hicon } => {
                    if let Some(slot) = self.path_map.get_mut(&path) {
                        if let Some(prev) = *slot {
                            if prev != 0 && prev != hicon {
                                unsafe { DestroyIcon(prev as *mut c_void); }
                            }
                        }
                        *slot = Some(hicon);
                        added += 1;
                        self.resolved_count += 1;
                    } else if hicon != 0 {
                        unsafe { DestroyIcon(hicon as *mut c_void); }
                    }
                }
            }
        }
        added
    }

    pub fn cached_count(&self) -> usize {
        self.resolved_count
    }

    #[inline]
    pub unsafe fn draw(dc: *mut c_void, x: i32, y: i32, size: i32, hicon: *mut c_void) {
        DrawIconEx(dc, x, y, hicon, size, size, 0, std::ptr::null_mut(), DI_NORMAL);
    }
}

impl Drop for IconCache {
    fn drop(&mut self) {
        for slot in self.map.values() {
            if let Some(raw) = *slot {
                if raw != 0 {
                    unsafe { DestroyIcon(raw as *mut c_void); }
                }
            }
        }
        for slot in self.path_map.values() {
            if let Some(raw) = *slot {
                if raw != 0 {
                    unsafe { DestroyIcon(raw as *mut c_void); }
                }
            }
        }
    }
}

fn fetch_path_icon(path: &Path, fallback: [u8; 8]) -> isize {
    use std::os::windows::ffi::OsStrExt;
    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut info = ShFileInfoW {
        h_icon: std::ptr::null_mut(),
        i_icon: 0,
        dw_attributes: 0,
        sz_display_name: [0; 260],
        sz_type_name: [0; 80],
    };
    let hicon = unsafe {
        let ok = SHGetFileInfoW(
            wide.as_ptr(),
            0,
            &mut info,
            std::mem::size_of::<ShFileInfoW>() as u32,
            SHGFI_ICON | SHGFI_SMALLICON,
        );
        if ok != 0 {
            info.h_icon as isize
        } else {
            0
        }
    };
    if hicon != 0 {
        hicon
    } else {
        fetch_shell_icon(fallback)
    }
}

fn fetch_shell_icon(key: [u8; 8]) -> isize {
    let mut wide = [0u16; 16];
    let attrs = if key == DIR_ICON_KEY {
        let s = b"folder";
        for (i, &b) in s.iter().enumerate() {
            wide[i] = b as u16;
        }
        FILE_ATTRIBUTE_DIRECTORY
    } else if key == GENERIC_FILE_KEY {
        let s = b"file";
        for (i, &b) in s.iter().enumerate() {
            wide[i] = b as u16;
        }
        FILE_ATTRIBUTE_NORMAL
    } else {
        wide[0] = b'a' as u16;
        wide[1] = b'.' as u16;
        let mut len = 2usize;
        for &b in &key {
            if b == 0 {
                break;
            }
            wide[len] = b as u16;
            len += 1;
        }
        wide[len] = 0;
        FILE_ATTRIBUTE_NORMAL
    };

    let mut info = ShFileInfoW {
        h_icon: std::ptr::null_mut(),
        i_icon: 0,
        dw_attributes: 0,
        sz_display_name: [0; 260],
        sz_type_name: [0; 80],
    };

    unsafe {
        let ok = SHGetFileInfoW(
            wide.as_ptr(),
            attrs,
            &mut info,
            std::mem::size_of::<ShFileInfoW>() as u32,
            SHGFI_ICON | SHGFI_SMALLICON | SHGFI_USEFILEATTRIBUTES,
        );
        if ok != 0 {
            info.h_icon as isize
        } else {
            0
        }
    }
}
