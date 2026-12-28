use std::path::{Path, PathBuf};

const INVALID_FILE_ATTRIBUTES: u32 = u32::MAX;
const DRIVE_REMOVABLE: u32 = 2;
const DRIVE_FIXED: u32 = 3;
const DRIVE_REMOTE: u32 = 4;

const HKEY_CURRENT_USER: isize = -2_147_483_647; // 0x80000001
const KEY_READ: u32 = 0x0002_0019;
const REG_SZ: u32 = 1;
const REG_EXPAND_SZ: u32 = 2;

#[link(name = "kernel32")]
#[allow(non_snake_case)]
extern "system" {
    fn GetLogicalDrives() -> u32;
    fn GetDriveTypeW(lpRootPathName: *const u16) -> u32;
    fn GetVolumeInformationW(
        lpRootPathName: *const u16,
        lpVolumeNameBuffer: *mut u16,
        nVolumeNameSize: u32,
        lpVolumeSerialNumber: *mut u32,
        lpMaximumComponentLength: *mut u32,
        lpFileSystemFlags: *mut u32,
        lpFileSystemNameBuffer: *mut u16,
        nFileSystemNameSize: u32,
    ) -> i32;
    fn GetDiskFreeSpaceExW(
        lpDirectoryName: *const u16,
        lpFreeBytesAvailableToCaller: *mut u64,
        lpTotalNumberOfBytes: *mut u64,
        lpTotalNumberOfFreeBytes: *mut u64,
    ) -> i32;
    fn GetFileAttributesW(lpFileName: *const u16) -> u32;
    fn ExpandEnvironmentStringsW(lpSrc: *const u16, lpDst: *mut u16, nSize: u32) -> u32;
}

#[link(name = "advapi32")]
#[allow(non_snake_case)]
extern "system" {
    fn RegOpenKeyExW(
        hKey: isize,
        lpSubKey: *const u16,
        ulOptions: u32,
        samDesired: u32,
        phkResult: *mut isize,
    ) -> i32;
    fn RegQueryValueExW(
        hKey: isize,
        lpValueName: *const u16,
        lpReserved: *const u32,
        lpType: *mut u32,
        lpData: *mut u8,
        lpcbData: *mut u32,
    ) -> i32;
    fn RegCloseKey(hKey: isize) -> i32;
}

pub struct QuickItem {
    pub label_utf16: Vec<u16>,
    pub path: PathBuf,
    pub path_norm: String,
    pub is_pinned: bool,
}

pub struct DriveItem {
    pub label_utf16: Vec<u16>,
    pub free_utf16: Vec<u16>,
    pub path: PathBuf,
    pub path_norm: String,
    pub used_ratio: f32,
}

pub struct SidebarData {
    pub quick: Vec<QuickItem>,
    pub drives: Vec<DriveItem>,
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn dir_exists(p: &Path) -> bool {
    let w = to_wide_null(&p.to_string_lossy());
    let a = unsafe { GetFileAttributesW(w.as_ptr()) };
    a != INVALID_FILE_ATTRIBUTES && (a & 0x10) != 0
}

pub fn norm_path(p: &Path) -> String {
    let mut s = p.to_string_lossy().to_ascii_lowercase();
    while s.len() > 3 && s.ends_with('\\') {
        s.pop();
    }
    s
}

fn fmt_gb(bytes: u64) -> String {
    const TB: f64 = 1024.0 * 1024.0 * 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= TB {
        format!("{:.1} TB", b / TB)
    } else if b >= GB {
        format!("{:.0} GB", b / GB)
    } else {
        format!("{:.0} MB", b / MB)
    }
}

fn read_user_shell_folder(hkey: isize, value_name: &str) -> Option<PathBuf> {
    let name_w = to_wide_null(value_name);
    let mut reg_type: u32 = 0;
    let mut buf = [0u16; 512];
    let mut cb = (buf.len() * 2) as u32;
    let rc = unsafe {
        RegQueryValueExW(
            hkey,
            name_w.as_ptr(),
            std::ptr::null(),
            &mut reg_type,
            buf.as_mut_ptr() as *mut u8,
            &mut cb,
        )
    };
    if rc != 0 || (reg_type != REG_SZ && reg_type != REG_EXPAND_SZ) || cb < 2 {
        return None;
    }
    let u16_len = (cb as usize / 2).min(buf.len());
    let raw_slice = &buf[..u16_len];
    let raw_trimmed = raw_slice
        .iter()
        .position(|&c| c == 0)
        .map_or(raw_slice, |pos| &raw_slice[..pos]);
    if raw_trimmed.is_empty() {
        return None;
    }

    let mut exp_in = Vec::with_capacity(raw_trimmed.len() + 1);
    exp_in.extend_from_slice(raw_trimmed);
    exp_in.push(0);

    let mut exp_out = [0u16; 512];
    let n = unsafe {
        ExpandEnvironmentStringsW(exp_in.as_ptr(), exp_out.as_mut_ptr(), exp_out.len() as u32)
    };
    let final_str = if n > 1 && (n as usize) <= exp_out.len() {
        String::from_utf16_lossy(&exp_out[..(n as usize - 1)])
    } else {
        String::from_utf16_lossy(raw_trimmed)
    };

    let p = PathBuf::from(final_str.trim());
    if dir_exists(&p) {
        Some(p)
    } else {
        None
    }
}

impl SidebarData {
    pub fn load() -> Self {
        Self::load_with_pins(&[])
    }

    pub fn load_with_pins(pinned_folders: &[String]) -> Self {
        let mut quick = Vec::new();
        let home = std::env::var_os("USERPROFILE").map(PathBuf::from);

        if let Some(ref h) = home {
            if dir_exists(h) {
                quick.push(QuickItem {
                    label_utf16: "Home".encode_utf16().collect(),
                    path_norm: norm_path(h),
                    path: h.clone(),
                    is_pinned: false,
                });
            }
        }

        let mut hkey: isize = 0;
        let sub_w = to_wide_null(r"Software\Microsoft\Windows\CurrentVersion\Explorer\User Shell Folders");
        let has_reg = unsafe {
            RegOpenKeyExW(HKEY_CURRENT_USER, sub_w.as_ptr(), 0, KEY_READ, &mut hkey) == 0
        };

        let known_folders: &[(&str, &[&str], &str)] = &[
            ("Desktop", &["Desktop"], "Desktop"),
            (
                "Downloads",
                &["{374DE290-123F-4565-9164-39C4925E467B}", "{7D83EE9B-2244-4E70-B1F5-5393042AF1E4}"],
                "Downloads",
            ),
            ("Documents", &["Personal", "{F42EE2D3-909F-4907-8871-4C22FC0BF756}"], "Documents"),
            ("Pictures", &["My Pictures", "{0DDD015D-B06C-45D5-8C4C-F59713854639}"], "Pictures"),
            ("Music", &["My Music", "{A0C69A99-21C8-4671-8703-7934162FCF1D}"], "Music"),
            ("Videos", &["My Video", "{35286A68-3C57-41A1-BBB1-0EAE73D76C95}"], "Videos"),
        ];

        for &(label, reg_keys, fallback_sub) in known_folders {
            let mut resolved = None;
            if has_reg {
                for &rk in reg_keys {
                    if let Some(p) = read_user_shell_folder(hkey, rk) {
                        resolved = Some(p);
                        break;
                    }
                }
            }
            if resolved.is_none() {
                if let Some(ref h) = home {
                    let cand = h.join(fallback_sub);
                    if dir_exists(&cand) {
                        resolved = Some(cand);
                    }
                }
            }
            if let Some(p) = resolved {
                quick.push(QuickItem {
                    label_utf16: label.encode_utf16().collect(),
                    path_norm: norm_path(&p),
                    path: p,
                    is_pinned: false,
                });
            }
        }

        if has_reg {
            unsafe {
                RegCloseKey(hkey);
            }
        }

        for raw_pin in pinned_folders {
            let trimmed = raw_pin.trim();
            if trimmed.is_empty() {
                continue;
            }
            let p = PathBuf::from(trimmed);
            if crate::recycle::is_recycle_bin_path(&p) {
                continue;
            }
            let pn = norm_path(&p);
            if quick.iter().any(|q| q.path_norm == pn) {
                continue;
            }
            let label = p
                .file_name()
                .and_then(|s| s.to_str())
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string())
                .unwrap_or_else(|| trimmed.to_string());
            quick.push(QuickItem {
                label_utf16: label.encode_utf16().collect(),
                path_norm: pn,
                path: p,
                is_pinned: true,
            });
        }

        let rb_path = PathBuf::from(crate::recycle::RECYCLE_BIN_PATH);
        quick.push(QuickItem {
            label_utf16: "Recycle Bin".encode_utf16().collect(),
            path_norm: norm_path(&rb_path),
            path: rb_path,
            is_pinned: false,
        });

        let mut drives = Vec::new();
        let mask = unsafe { GetLogicalDrives() };
        for i in 0..26u32 {
            if (mask & (1 << i)) == 0 {
                continue;
            }
            let letter = (b'A' + i as u8) as char;
            let root = format!("{letter}:\\");
            let root_w = to_wide_null(&root);
            let dtype = unsafe { GetDriveTypeW(root_w.as_ptr()) };
            if dtype != DRIVE_FIXED && dtype != DRIVE_REMOVABLE && dtype != DRIVE_REMOTE {
                continue;
            }

            let mut vol_buf = [0u16; 64];
            let ok_vol = unsafe {
                GetVolumeInformationW(
                    root_w.as_ptr(),
                    vol_buf.as_mut_ptr(),
                    vol_buf.len() as u32,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    0,
                ) != 0
            };
            let vol_name = if ok_vol {
                let len = vol_buf.iter().position(|&c| c == 0).unwrap_or(0);
                String::from_utf16_lossy(&vol_buf[..len])
            } else {
                String::new()
            };

            let label = if vol_name.is_empty() {
                format!("Local Disk ({letter}:)")
            } else {
                format!("{vol_name} ({letter}:)")
            };

            let mut free_avail = 0u64;
            let mut total_bytes = 0u64;
            let mut total_free = 0u64;
            let ok_sp = unsafe {
                GetDiskFreeSpaceExW(
                    root_w.as_ptr(),
                    &mut free_avail,
                    &mut total_bytes,
                    &mut total_free,
                ) != 0
            };

            let (free_str, used_ratio) = if ok_sp && total_bytes > 0 {
                let used = total_bytes.saturating_sub(total_free);
                let ratio = (used as f64 / total_bytes as f64).clamp(0.0, 1.0) as f32;
                (
                    format!("{} free of {}", fmt_gb(total_free), fmt_gb(total_bytes)),
                    ratio,
                )
            } else {
                (String::new(), 0.0)
            };

            let path = PathBuf::from(&root);
            drives.push(DriveItem {
                label_utf16: label.encode_utf16().collect(),
                free_utf16: free_str.encode_utf16().collect(),
                path_norm: norm_path(&path),
                path,
                used_ratio,
            });
        }

        Self { quick, drives }
    }
}


