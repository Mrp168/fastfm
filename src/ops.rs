use crate::model::{DirListing, FILE_ATTRIBUTE_DIRECTORY};
use crate::scanner::{ScanOutcome, Scanner};
use std::collections::VecDeque;
use std::ffi::{c_void, OsString};
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Instant;
use windows::Win32::Foundation::HWND;

pub const WM_APP_OP_DONE: u32 = 0x8000 + 2;

const INVALID_HANDLE_VALUE: *mut c_void = -1isize as *mut c_void;
const INVALID_FILE_ATTRIBUTES: u32 = u32::MAX;
const FILE_ATTRIBUTE_READONLY: u32 = 0x0000_0001;
const FILE_ATTRIBUTE_NORMAL: u32 = 0x0000_0080;

const GENERIC_READ: u32 = 0x8000_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;
const FILE_SHARE_ALL: u32 = 0x0000_0001 | 0x0000_0002 | 0x0000_0004;
const CREATE_NEW: u32 = 1;
const CREATE_ALWAYS: u32 = 2;
const OPEN_EXISTING: u32 = 3;
const FILE_FLAG_SEQUENTIAL_SCAN: u32 = 0x0800_0000;

const ERROR_ACCESS_DENIED: u32 = 5;
const ERROR_NOT_SAME_DEVICE: u32 = 17;
const ERROR_FILE_EXISTS: u32 = 80;
const ERROR_ALREADY_EXISTS: u32 = 183;

const CF_UNICODETEXT: u32 = 13;
const CF_HDROP: u32 = 15;
const GMEM_MOVEABLE: u32 = 0x0002;
const GMEM_ZEROINIT: u32 = 0x0040;
const DROPEFFECT_COPY: u32 = 1;
const DROPEFFECT_MOVE: u32 = 2;

const FO_DELETE: u32 = 3;
const FOF_SILENT: u16 = 0x0004;
const FOF_NOCONFIRMATION: u16 = 0x0010;
const FOF_ALLOWUNDO: u16 = 0x0040;
const FOF_NOERRORUI: u16 = 0x0400;

const COPY_BUF_BYTES: usize = 256 * 1024;

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct FileTime {
    low: u32,
    high: u32,
}

#[repr(C)]
struct DropFiles {
    p_files: u32,
    pt_x: i32,
    pt_y: i32,
    f_nc: i32,
    f_wide: i32,
}

#[repr(C)]
struct ShFileOpStructW {
    hwnd: *mut c_void,
    w_func: u32,
    p_from: *const u16,
    p_to: *const u16,
    f_flags: u16,
    f_any_operations_aborted: i32,
    h_name_mappings: *mut c_void,
    lpsz_progress_title: *const u16,
}

#[link(name = "kernel32")]
#[allow(non_snake_case)]
extern "system" {
    fn CreateFileW(
        lpFileName: *const u16,
        dwDesiredAccess: u32,
        dwShareMode: u32,
        lpSecurityAttributes: *const c_void,
        dwCreationDisposition: u32,
        dwFlagsAndAttributes: u32,
        hTemplateFile: *mut c_void,
    ) -> *mut c_void;
    fn ReadFile(
        hFile: *mut c_void,
        lpBuffer: *mut c_void,
        nNumberOfBytesToRead: u32,
        lpNumberOfBytesRead: *mut u32,
        lpOverlapped: *mut c_void,
    ) -> i32;
    fn WriteFile(
        hFile: *mut c_void,
        lpBuffer: *const c_void,
        nNumberOfBytesToWrite: u32,
        lpNumberOfBytesWritten: *mut u32,
        lpOverlapped: *mut c_void,
    ) -> i32;
    fn CloseHandle(hObject: *mut c_void) -> i32;
    fn GetFileTime(
        hFile: *mut c_void,
        lpCreationTime: *mut FileTime,
        lpLastAccessTime: *mut FileTime,
        lpLastWriteTime: *mut FileTime,
    ) -> i32;
    fn SetFileTime(
        hFile: *mut c_void,
        lpCreationTime: *const FileTime,
        lpLastAccessTime: *const FileTime,
        lpLastWriteTime: *const FileTime,
    ) -> i32;
    fn GetFileAttributesW(lpFileName: *const u16) -> u32;
    fn SetFileAttributesW(lpFileName: *const u16, dwFileAttributes: u32) -> i32;
    fn CreateDirectoryW(lpPathName: *const u16, lpSecurityAttributes: *const c_void) -> i32;
    fn RemoveDirectoryW(lpPathName: *const u16) -> i32;
    fn DeleteFileW(lpFileName: *const u16) -> i32;
    fn MoveFileExW(lpExistingFileName: *const u16, lpNewFileName: *const u16, dwFlags: u32)
        -> i32;
    fn GetLastError() -> u32;
    fn GlobalAlloc(uFlags: u32, dwBytes: usize) -> *mut c_void;
    fn GlobalFree(hMem: *mut c_void) -> *mut c_void;
    fn GlobalLock(hMem: *mut c_void) -> *mut c_void;
    fn GlobalUnlock(hMem: *mut c_void) -> i32;
    fn GlobalSize(hMem: *mut c_void) -> usize;
}

#[link(name = "user32")]
#[allow(non_snake_case)]
extern "system" {
    fn OpenClipboard(hWndNewOwner: *mut c_void) -> i32;
    fn EmptyClipboard() -> i32;
    fn SetClipboardData(uFormat: u32, hMem: *mut c_void) -> *mut c_void;
    fn GetClipboardData(uFormat: u32) -> *mut c_void;
    fn CloseClipboard() -> i32;
    fn IsClipboardFormatAvailable(format: u32) -> i32;
    fn RegisterClipboardFormatW(lpszFormat: *const u16) -> u32;
    fn PostMessageW(hwnd: *mut c_void, msg: u32, wparam: usize, lparam: isize) -> i32;
}

#[link(name = "shell32")]
#[allow(non_snake_case)]
extern "system" {
    fn SHFileOperationW(lpFileOp: *mut ShFileOpStructW) -> i32;
}

fn path_to_wide_null(p: &Path) -> Vec<u16> {
    p.to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect()
}

fn path_attrs(p: &Path) -> Option<u32> {
    let w = path_to_wide_null(p);
    let a = unsafe { GetFileAttributesW(w.as_ptr()) };
    if a == INVALID_FILE_ATTRIBUTES {
        None
    } else {
        Some(a)
    }
}

fn is_subpath(parent: &Path, candidate: &Path) -> bool {
    let p = parent
        .to_string_lossy()
        .trim_end_matches('\\')
        .to_ascii_lowercase();
    let c = candidate
        .to_string_lossy()
        .trim_end_matches('\\')
        .to_ascii_lowercase();
    c == p || (c.starts_with(&p) && c.as_bytes().get(p.len()) == Some(&b'\\'))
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

fn unique_dest_dir_path(dest_dir: &Path, src: &Path) -> PathBuf {
    let file_name = src
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "folder".to_string());
    let first = dest_dir.join(&file_name);
    if path_attrs(&first).is_none() {
        return first;
    }
    let copy1 = dest_dir.join(format!("{file_name} - Copy"));
    if path_attrs(&copy1).is_none() {
        return copy1;
    }
    for n in 2..=9999 {
        let c = dest_dir.join(format!("{file_name} - Copy ({n})"));
        if path_attrs(&c).is_none() {
            return c;
        }
    }
    first
}

fn create_unique_new_file(dest_dir: &Path, file_name: &str) -> Result<(*mut c_void, String), String> {
    let try_create = |name: &str| -> Result<*mut c_void, u32> {
        let p = dest_dir.join(name);
        let w = path_to_wide_null(&p);
        let h = unsafe {
            CreateFileW(
                w.as_ptr(),
                GENERIC_WRITE,
                0,
                std::ptr::null(),
                CREATE_NEW,
                FILE_ATTRIBUTE_NORMAL,
                std::ptr::null_mut(),
            )
        };
        if h != INVALID_HANDLE_VALUE {
            Ok(h)
        } else {
            Err(unsafe { GetLastError() })
        }
    };

    match try_create(file_name) {
        Ok(h) => return Ok((h, file_name.to_string())),
        Err(e) if e != ERROR_FILE_EXISTS && e != ERROR_ALREADY_EXISTS => {
            return Err(format!("Create {file_name} failed (Win32 {e})"));
        }
        Err(_) => {}
    }

    let (stem, ext) = split_stem_ext(file_name, false);
    let c1 = format!("{stem} - Copy{ext}");
    match try_create(&c1) {
        Ok(h) => return Ok((h, c1)),
        Err(e) if e != ERROR_FILE_EXISTS && e != ERROR_ALREADY_EXISTS => {
            return Err(format!("Create {c1} failed (Win32 {e})"));
        }
        Err(_) => {}
    }

    for n in 2..=9999 {
        let cn = format!("{stem} - Copy ({n}){ext}");
        match try_create(&cn) {
            Ok(h) => return Ok((h, cn)),
            Err(e) if e != ERROR_FILE_EXISTS && e != ERROR_ALREADY_EXISTS => {
                return Err(format!("Create {cn} failed (Win32 {e})"));
            }
            Err(_) => {}
        }
    }
    Err(format!("Too many duplicate copies of {file_name}"))
}

fn drop_effect_format() -> u32 {
    let name: Vec<u16> = "Preferred DropEffect\0".encode_utf16().collect();
    unsafe { RegisterClipboardFormatW(name.as_ptr()) }
}

// --- Zero-Allocation CF_HDROP Writer + O(N) Direct CF_HDROP Reader ---

pub enum RawDropData {
    Wide(Vec<u16>),
    Ansi(Vec<u8>),
}

pub struct RawDropPayload {
    pub data: RawDropData,
    pub is_move: bool,
}

fn parse_raw_drop(raw: &RawDropPayload) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    match &raw.data {
        RawDropData::Wide(buf) => {
            for part in buf.split(|&c| c == 0) {
                if part.is_empty() {
                    break;
                }
                paths.push(PathBuf::from(OsString::from_wide(part)));
            }
        }
        RawDropData::Ansi(buf) => {
            for part in buf.split(|&c| c == 0) {
                if part.is_empty() {
                    break;
                }
                paths.push(PathBuf::from(String::from_utf8_lossy(part).into_owned()));
            }
        }
    }
    paths
}

// Writes UTF-16 dir + arena filenames directly into GlobalAlloc (0 per-file heap allocs!)
pub fn clipboard_set_dir_items(
    hwnd: HWND,
    dir_utf16: &[u16],
    listing: &DirListing,
    indices: &[u32],
    is_cut: bool,
) -> Result<(), String> {
    if indices.is_empty() {
        return Err("Nothing selected".into());
    }

    let need_sep = !dir_utf16.ends_with(&[b'\\' as u16]) && !dir_utf16.ends_with(&[b'/' as u16]);
    let prefix_len = dir_utf16.len() + if need_sep { 1 } else { 0 };

    let mut total_u16: usize = 1; // final double-null terminator
    for &idx in indices {
        total_u16 += prefix_len + listing.spans[idx as usize].len as usize + 1;
    }

    let header_bytes = std::mem::size_of::<DropFiles>();
    let total_bytes = header_bytes + total_u16 * 2;
    let fmt_eff = drop_effect_format();

    unsafe {
        let h_drop = GlobalAlloc(GMEM_MOVEABLE, total_bytes);
        if h_drop.is_null() {
            return Err("GlobalAlloc failed for clipboard".into());
        }
        let ptr = GlobalLock(h_drop) as *mut u8;
        if ptr.is_null() {
            GlobalFree(h_drop);
            return Err("GlobalLock failed for clipboard".into());
        }
        *(ptr as *mut DropFiles) = DropFiles {
            p_files: header_bytes as u32,
            pt_x: 0,
            pt_y: 0,
            f_nc: 0,
            f_wide: 1,
        };

        let mut dst = ptr.add(header_bytes) as *mut u16;
        for &idx in indices {
            std::ptr::copy_nonoverlapping(dir_utf16.as_ptr(), dst, dir_utf16.len());
            dst = dst.add(dir_utf16.len());
            if need_sep {
                *dst = b'\\' as u16;
                dst = dst.add(1);
            }
            let name = listing.name_of(idx);
            std::ptr::copy_nonoverlapping(name.as_ptr(), dst, name.len());
            dst = dst.add(name.len());
            *dst = 0;
            dst = dst.add(1);
        }
        *dst = 0;
        GlobalUnlock(h_drop);

        let h_eff = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, 4);
        if !h_eff.is_null() {
            let eptr = GlobalLock(h_eff) as *mut u32;
            if !eptr.is_null() {
                *eptr = if is_cut { DROPEFFECT_MOVE } else { DROPEFFECT_COPY };
                GlobalUnlock(h_eff);
            }
        }

        if OpenClipboard(hwnd.0) == 0 {
            GlobalFree(h_drop);
            if !h_eff.is_null() {
                GlobalFree(h_eff);
            }
            return Err("Could not open Windows clipboard".into());
        }

        EmptyClipboard();
        if SetClipboardData(CF_HDROP, h_drop).is_null() {
            GlobalFree(h_drop);
            if !h_eff.is_null() {
                GlobalFree(h_eff);
            }
            CloseClipboard();
            return Err("SetClipboardData(CF_HDROP) failed".into());
        }
        if !h_eff.is_null() && fmt_eff != 0
            && SetClipboardData(fmt_eff, h_eff).is_null() {
                GlobalFree(h_eff);
            }
        CloseClipboard();
    }
    Ok(())
}

// Single O(1) memcpy off the clipboard (~1 ms for 100k files); parsing happens on worker thread
pub fn clipboard_read_raw_drop(hwnd: HWND) -> Option<RawDropPayload> {
    let fmt_eff = drop_effect_format();
    unsafe {
        if OpenClipboard(hwnd.0) == 0 {
            return None;
        }
        let h_drop = GetClipboardData(CF_HDROP);
        if h_drop.is_null() {
            CloseClipboard();
            return None;
        }

        let total_size = GlobalSize(h_drop);
        let header_size = std::mem::size_of::<DropFiles>();
        if total_size <= header_size {
            CloseClipboard();
            return None;
        }

        let ptr = GlobalLock(h_drop) as *const u8;
        if ptr.is_null() {
            CloseClipboard();
            return None;
        }

        let header = std::ptr::read_unaligned(ptr as *const DropFiles);
        let offset = header.p_files as usize;
        let data = if offset < total_size {
            let payload_bytes = total_size - offset;
            if header.f_wide != 0 {
                let u16_len = payload_bytes / 2;
                let mut wide = vec![0u16; u16_len];
                std::ptr::copy_nonoverlapping(
                    ptr.add(offset),
                    wide.as_mut_ptr() as *mut u8,
                    u16_len * 2,
                );
                Some(RawDropData::Wide(wide))
            } else {
                let mut ansi = vec![0u8; payload_bytes];
                std::ptr::copy_nonoverlapping(ptr.add(offset), ansi.as_mut_ptr(), payload_bytes);
                Some(RawDropData::Ansi(ansi))
            }
        } else {
            None
        };
        GlobalUnlock(h_drop);

        let mut is_move = false;
        if fmt_eff != 0 {
            let h_eff = GetClipboardData(fmt_eff);
            if !h_eff.is_null() {
                let eptr = GlobalLock(h_eff) as *const u32;
                if !eptr.is_null() {
                    let effect = *eptr;
                    is_move = (effect & DROPEFFECT_MOVE) != 0 && (effect & DROPEFFECT_COPY) == 0;
                    GlobalUnlock(h_eff);
                }
            }
        }

        CloseClipboard();
        data.map(|d| RawDropPayload { data: d, is_move })
    }
}

pub fn clipboard_has_files() -> bool {
    unsafe { IsClipboardFormatAvailable(CF_HDROP) != 0 }
}

pub fn clipboard_set_text(hwnd: HWND, text: &str) -> Result<(), String> {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = wide.len() * 2;
    unsafe {
        let h_mem = GlobalAlloc(GMEM_MOVEABLE, bytes);
        if h_mem.is_null() {
            return Err("GlobalAlloc failed".into());
        }
        let ptr = GlobalLock(h_mem) as *mut u16;
        if ptr.is_null() {
            GlobalFree(h_mem);
            return Err("GlobalLock failed".into());
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
        GlobalUnlock(h_mem);
        if OpenClipboard(hwnd.0) == 0 {
            GlobalFree(h_mem);
            return Err("Could not open clipboard".into());
        }
        EmptyClipboard();
        if SetClipboardData(CF_UNICODETEXT, h_mem).is_null() {
            GlobalFree(h_mem);
            CloseClipboard();
            return Err("SetClipboardData failed".into());
        }
        CloseClipboard();
    }
    Ok(())
}

pub fn clipboard_clear(hwnd: HWND) {
    unsafe {
        if OpenClipboard(hwnd.0) != 0 {
            EmptyClipboard();
            CloseClipboard();
        }
    }
}

// --- Direct Rename & New Folder ---

pub fn rename_item(dir: &Path, orig_name: &str, new_name: &str) -> Result<String, String> {
    let trimmed = new_name.trim();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        return Err("Invalid name".into());
    }
    if trimmed.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|']) {
        return Err("Name contains illegal Windows character".into());
    }
    if trimmed == orig_name {
        return Ok(orig_name.to_string());
    }
    let src = dir.join(orig_name);
    let dst = dir.join(trimmed);
    let w_src = path_to_wide_null(&src);
    let w_dst = path_to_wide_null(&dst);
    let ok = unsafe { MoveFileExW(w_src.as_ptr(), w_dst.as_ptr(), 0) };
    if ok != 0 {
        Ok(trimmed.to_string())
    } else {
        Err(format!("Rename failed (Win32 error {})", unsafe {
            GetLastError()
        }))
    }
}

pub fn create_new_folder(dir: &Path, name: &str) -> Result<String, String> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        return Err("Invalid folder name".into());
    }
    if trimmed.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|']) {
        return Err("Folder name contains illegal Windows character".into());
    }
    let full = dir.join(trimmed);
    let w = path_to_wide_null(&full);
    let ok = unsafe { CreateDirectoryW(w.as_ptr(), std::ptr::null()) };
    if ok != 0 {
        Ok(trimmed.to_string())
    } else {
        Err(format!("Create folder failed (Win32 error {})", unsafe {
            GetLastError()
        }))
    }
}

// --- Async Multi-Threaded File Operations Engine ---

pub struct OpProgress {
    pub active: AtomicBool,
    pub cancel: AtomicBool,
    pub kind: AtomicU8, // 1=Copy, 2=Move, 3=Recycle, 4=PermDelete
    pub files_done: AtomicU64,
    pub files_total: AtomicU64,
    pub bytes_done: AtomicU64,
    pub bytes_total: AtomicU64,
}

impl OpProgress {
    fn new() -> Self {
        Self {
            active: AtomicBool::new(false),
            cancel: AtomicBool::new(false),
            kind: AtomicU8::new(0),
            files_done: AtomicU64::new(0),
            files_total: AtomicU64::new(0),
            bytes_done: AtomicU64::new(0),
            bytes_total: AtomicU64::new(0),
        }
    }

    fn reset(&self, kind: u8) {
        self.cancel.store(false, Ordering::Release);
        self.kind.store(kind, Ordering::Release);
        self.files_done.store(0, Ordering::Release);
        self.files_total.store(0, Ordering::Release);
        self.bytes_done.store(0, Ordering::Release);
        self.bytes_total.store(0, Ordering::Release);
        self.active.store(true, Ordering::Release);
    }

    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }

    pub fn kind_label(&self) -> &'static str {
        match self.kind.load(Ordering::Acquire) {
            1 => "Copying",
            2 => "Moving",
            3 => "Recycling",
            4 => "Deleting",
            _ => "Working",
        }
    }
}

pub struct OpSummary {
    pub label: &'static str,
    pub files: u64,
    pub bytes: u64,
    pub elapsed_ms: f64,
    pub threads: usize,
    pub cancelled: bool,
    pub errors: usize,
    pub first_error: Option<String>,
    pub was_move: bool,
    pub select_after: Option<String>,
    pub moved_pairs: Vec<(PathBuf, PathBuf)>,
    pub recycled_paths: Vec<PathBuf>,
}

enum OpRequest {
    Paste {
        raw: RawDropPayload,
        dest_dir: PathBuf,
    },
    Recycle {
        targets: Vec<PathBuf>,
    },
    ExtractZip { zip_path: PathBuf, dest_dir: PathBuf },
    CompressZip { sources: Vec<PathBuf>, dest_zip: PathBuf, store_only: bool },
    CopyPaths {
        sources: Vec<PathBuf>,
        dest_dir: PathBuf,
    },
    MovePaths {
        sources: Vec<PathBuf>,
        dest_dir: PathBuf,
    },
    PermDelete {
        targets: Vec<PathBuf>,
    },
}

#[allow(dead_code)]
struct CopyTask {
    src: PathBuf,
    dst: PathBuf,
}

const NT_OBJ_CASE_INSENSITIVE: u32 = 0x0000_0040;
const NT_SYNCHRONIZE: u32 = 0x0010_0000;
const NT_FILE_READ_DATA: u32 = 0x0001;
const NT_FILE_WRITE_DATA: u32 = 0x0002;
const NT_FILE_WRITE_ATTRIBUTES: u32 = 0x0100;
const NT_FILE_DIR_ACCESS: u32 = 0x0021; // FILE_LIST_DIRECTORY | FILE_TRAVERSE
const NT_FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
const NT_FILE_OPEN: u32 = 1;
const NT_FILE_OVERWRITE_IF: u32 = 5;
const NT_OPEN_SRC_OPTS: u32 = 0x0000_0064; // SYNCHRONOUS_IO_NONALERT | NON_DIRECTORY_FILE | SEQUENTIAL_ONLY
const NT_OPEN_DST_OPTS: u32 = 0x0000_0064; // SYNCHRONOUS_IO_NONALERT | NON_DIRECTORY_FILE | SEQUENTIAL_ONLY
const NT_STATUS_END_OF_FILE: i32 = 0xC000_0011u32 as i32;
const NT_FILE_BASIC_INFORMATION_CLASS: u32 = 4;
const MAX_CACHED_DIR_HANDLES: usize = 512;

#[repr(C)]
struct NtUnicodeString {
    length: u16,
    maximum_length: u16,
    buffer: *const u16,
}

#[repr(C)]
struct NtObjectAttributes {
    length: u32,
    root_directory: *mut c_void,
    object_name: *const NtUnicodeString,
    attributes: u32,
    security_descriptor: *const c_void,
    security_quality_of_service: *const c_void,
}

#[repr(C)]
struct NtIoStatusBlock {
    status: isize,
    information: usize,
}

#[repr(C)]
struct NtFileBasicInformation {
    creation_time: i64,
    last_access_time: i64,
    last_write_time: i64,
    change_time: i64,
    file_attributes: u32,
    _pad: u32,
}

#[link(name = "ntdll")]
#[allow(non_snake_case)]
extern "system" {
    fn NtCreateFile(
        FileHandle: *mut *mut c_void,
        DesiredAccess: u32,
        ObjectAttributes: *const NtObjectAttributes,
        IoStatusBlock: *mut NtIoStatusBlock,
        AllocationSize: *const i64,
        FileAttributes: u32,
        ShareAccess: u32,
        CreateDisposition: u32,
        CreateOptions: u32,
        EaBuffer: *const c_void,
        EaLength: u32,
    ) -> i32;
    fn NtReadFile(
        FileHandle: *mut c_void,
        Event: *mut c_void,
        ApcRoutine: *const c_void,
        ApcContext: *const c_void,
        IoStatusBlock: *mut NtIoStatusBlock,
        Buffer: *mut c_void,
        Length: u32,
        ByteOffset: *const i64,
        Key: *const u32,
    ) -> i32;
    fn NtWriteFile(
        FileHandle: *mut c_void,
        Event: *mut c_void,
        ApcRoutine: *const c_void,
        ApcContext: *const c_void,
        IoStatusBlock: *mut NtIoStatusBlock,
        Buffer: *const c_void,
        Length: u32,
        ByteOffset: *const i64,
        Key: *const u32,
    ) -> i32;
    fn NtSetInformationFile(
        FileHandle: *mut c_void,
        IoStatusBlock: *mut NtIoStatusBlock,
        FileInformation: *const c_void,
        Length: u32,
        FileInformationClass: u32,
    ) -> i32;
    fn NtClose(Handle: *mut c_void) -> i32;
}

struct DirHandlePair {
    src: *mut c_void,
    dst: *mut c_void,
}

unsafe impl Send for DirHandlePair {}
unsafe impl Sync for DirHandlePair {}

impl DirHandlePair {
    fn open(src_prefix: &[u16], dst_prefix: &[u16]) -> Self {
        let mut ws = Vec::with_capacity(src_prefix.len() + 1);
        ws.extend_from_slice(src_prefix);
        ws.push(0);
        let mut wd = Vec::with_capacity(dst_prefix.len() + 1);
        wd.extend_from_slice(dst_prefix);
        wd.push(0);
        unsafe {
            let src = CreateFileW(
                ws.as_ptr(),
                NT_FILE_DIR_ACCESS,
                FILE_SHARE_ALL,
                std::ptr::null(),
                OPEN_EXISTING,
                NT_FILE_FLAG_BACKUP_SEMANTICS,
                std::ptr::null_mut(),
            );
            let dst = CreateFileW(
                wd.as_ptr(),
                NT_FILE_DIR_ACCESS,
                FILE_SHARE_ALL,
                std::ptr::null(),
                OPEN_EXISTING,
                NT_FILE_FLAG_BACKUP_SEMANTICS,
                std::ptr::null_mut(),
            );
            Self { src, dst }
        }
    }

    #[inline]
    fn valid(&self) -> bool {
        !self.src.is_null()
            && self.src != INVALID_HANDLE_VALUE
            && !self.dst.is_null()
            && self.dst != INVALID_HANDLE_VALUE
    }
}

impl Drop for DirHandlePair {
    fn drop(&mut self) {
        unsafe {
            if !self.src.is_null() && self.src != INVALID_HANDLE_VALUE {
                CloseHandle(self.src);
            }
            if !self.dst.is_null() && self.dst != INVALID_HANDLE_VALUE {
                CloseHandle(self.dst);
            }
        }
    }
}

struct FastCopyTask {
    dir_idx: u32,
    name_off: u32,
    name_len: u16,
    size: u64,
    mtime: i64,
}

fn path_to_extended_wide_prefix(p: &Path) -> Vec<u16> {
    let s = p.to_string_lossy();
    let mut out = Vec::with_capacity(s.len() + 10);
    if s.starts_with(r"\\?\") {
        out.extend(s.encode_utf16());
    } else if let Some(rest) = s.strip_prefix(r"\\") {
        out.extend(r"\\?\UNC\".encode_utf16());
        out.extend(rest.encode_utf16());
    } else if s.len() >= 2 && s.as_bytes()[1] == b':' {
        out.extend(r"\\?\".encode_utf16());
        out.extend(s.encode_utf16());
    } else {
        out.extend(s.encode_utf16());
    }
    if out.last().copied() != Some(b'\\' as u16) {
        out.push(b'\\' as u16);
    }
    out
}

pub struct FileOpsWorker {
    req_tx: mpsc::Sender<OpRequest>,
    res_rx: mpsc::Receiver<OpSummary>,
    progress: Arc<OpProgress>,
}

impl FileOpsWorker {
    pub fn spawn(hwnd: HWND) -> Self {
        let hwnd_raw = hwnd.0 as isize;
        let (req_tx, req_rx) = mpsc::channel::<OpRequest>();
        let (res_tx, res_rx) = mpsc::channel::<OpSummary>();
        let progress = Arc::new(OpProgress::new());
        let p_worker = Arc::clone(&progress);

        std::thread::Builder::new()
            .name("fastfm-ops".into())
            .spawn(move || {
                let mut scanner = Scanner::new().expect("failed to init ops scanner");
                let mut dir_buf = DirListing::with_capacity(1024);

                while let Ok(req) = req_rx.recv() {
                    let summary = match req {
                        OpRequest::Paste { raw, dest_dir } => {
                            p_worker.reset(if raw.is_move { 2 } else { 1 });
                            let sources = parse_raw_drop(&raw);
                            if raw.is_move {
                                run_parallel_move_with_owner(
                                    &mut scanner,
                                    &mut dir_buf,
                                    &sources,
                                    &dest_dir,
                                    &p_worker,
                                    Some(hwnd_raw as *mut c_void),
                                )
                            } else {
                                run_parallel_copy_with_owner(
                                    &mut scanner,
                                    &mut dir_buf,
                                    &sources,
                                    &dest_dir,
                                    &p_worker,
                                    Some(hwnd_raw as *mut c_void),
                                )
                            }
                        }
                        OpRequest::Recycle { targets } => {
                            p_worker.reset(3);
                            run_recycle(&targets, &p_worker)
                        }
                        OpRequest::ExtractZip { zip_path, dest_dir } => {
                            p_worker.reset(5);
                            crate::archive::extract_archive_parallel(&zip_path, &dest_dir, &p_worker)
                        }
                        OpRequest::CompressZip { sources, dest_zip, store_only } => {
                            p_worker.reset(6);
                            crate::archive::compress_to_zip_parallel(&sources, &dest_zip, store_only, &p_worker)
                        }
                        OpRequest::CopyPaths { sources, dest_dir } => {
                            p_worker.reset(1);
                            run_parallel_copy_with_owner(
                                &mut scanner,
                                &mut dir_buf,
                                &sources,
                                &dest_dir,
                                &p_worker,
                                Some(hwnd_raw as *mut c_void),
                            )
                        }
                        OpRequest::MovePaths { sources, dest_dir } => {
                            p_worker.reset(2);
                            run_parallel_move_with_owner(
                                &mut scanner,
                                &mut dir_buf,
                                &sources,
                                &dest_dir,
                                &p_worker,
                                Some(hwnd_raw as *mut c_void),
                            )
                        }
                        OpRequest::PermDelete { targets } => {
                            p_worker.reset(4);
                            run_perm_delete(&mut scanner, &mut dir_buf, &targets, &p_worker)
                        }
                    };

                    p_worker.active.store(false, Ordering::Release);
                    let _ = res_tx.send(summary);
                    unsafe {
                        PostMessageW(hwnd_raw as *mut c_void, WM_APP_OP_DONE, 0, 0);
                    }
                }
            })
            .expect("failed to spawn file ops worker");

        Self {
            req_tx,
            res_rx,
            progress,
        }
    }

    pub fn progress(&self) -> &Arc<OpProgress> {
        &self.progress
    }

    pub fn cancel(&self) {
        self.progress.cancel.store(true, Ordering::Release);
    }

    pub fn start_paste(&self, raw: RawDropPayload, dest_dir: PathBuf) -> bool {
        if self.progress.is_active() {
            return false;
        }
        let _ = self.req_tx.send(OpRequest::Paste { raw, dest_dir });
        true
    }

    pub fn start_recycle(&self, targets: Vec<PathBuf>) -> bool {
        if self.progress.is_active() {
            return false;
        }
        let _ = self.req_tx.send(OpRequest::Recycle { targets });
        true
    }

    pub fn start_compress_zip(&self, sources: Vec<PathBuf>, dest_zip: PathBuf, store_only: bool) -> bool {
        if self.progress.is_active() {
            return false;
        }
        let _ = self.req_tx.send(OpRequest::CompressZip { sources, dest_zip, store_only });
        true
    }

    pub fn start_extract_zip(&self, zip_path: PathBuf, dest_dir: PathBuf) -> bool {
        if self.progress.is_active() {
            return false;
        }
        let _ = self.req_tx.send(OpRequest::ExtractZip { zip_path, dest_dir });
        true
    }

    pub fn start_copy_paths(&self, sources: Vec<PathBuf>, dest_dir: PathBuf) -> bool {
        if self.progress.is_active() {
            return false;
        }
        let _ = self.req_tx.send(OpRequest::CopyPaths { sources, dest_dir });
        true
    }

    pub fn start_move_paths(&self, sources: Vec<PathBuf>, dest_dir: PathBuf) -> bool {
        if self.progress.is_active() {
            return false;
        }
        let _ = self.req_tx.send(OpRequest::MovePaths { sources, dest_dir });
        true
    }

    pub fn start_perm_delete(&self, targets: Vec<PathBuf>) -> bool {
        if self.progress.is_active() {
            return false;
        }
        let _ = self.req_tx.send(OpRequest::PermDelete { targets });
        true
    }

    pub fn try_recv(&self) -> Option<OpSummary> {
        self.res_rx.try_recv().ok()
    }
}

fn worker_thread_count(work_items: usize) -> usize {
    if work_items == 0 {
        1
    } else {
        std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4)
            .min(16)
            .min(work_items)
    }
}

fn copy_worker_thread_count(file_count: usize, dir_count: usize, avg_bytes: u64) -> usize {
    if file_count <= 1 {
        return 1;
    }
    let hw = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    let cap = if avg_bytes < 64 * 1024 {
        if dir_count <= 2 { 4 } else { 6 }
    } else if avg_bytes < 4 * 1024 * 1024 {
        8
    } else {
        16
    };
    hw.min(cap).min(file_count).max(1)
}

pub fn bench_progress() -> Arc<OpProgress> {
    Arc::new(OpProgress::new())
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum CopyBenchMode {
    NtFull = 0,
    NtSkipZero = 1,
    NtNoTime = 2,
    CopyFileEx = 3,
}

impl CopyBenchMode {
    #[inline]
    fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::NtSkipZero,
            2 => Self::NtNoTime,
            3 => Self::CopyFileEx,
            _ => Self::NtFull,
        }
    }
}

static BENCH_COPY_MODE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
static BENCH_COPY_THREADS: AtomicUsize = AtomicUsize::new(0);
static CONFIG_COPY_THREADS: AtomicUsize = AtomicUsize::new(0);

pub fn set_configured_copy_threads(threads: usize) {
    CONFIG_COPY_THREADS.store(threads.min(16), Ordering::Relaxed);
}

struct BenchModeGuard;
impl Drop for BenchModeGuard {
    fn drop(&mut self) {
        BENCH_COPY_MODE.store(CopyBenchMode::NtFull as u8, Ordering::Relaxed);
        BENCH_COPY_THREADS.store(0, Ordering::Relaxed);
    }
}

pub fn bench_parallel_copy(sources: &[PathBuf], dest_dir: &Path) -> OpSummary {
    bench_parallel_copy_threads(sources, dest_dir, CopyBenchMode::NtFull, 0)
}

pub fn bench_parallel_copy_mode(
    sources: &[PathBuf],
    dest_dir: &Path,
    mode: CopyBenchMode,
) -> OpSummary {
    bench_parallel_copy_threads(sources, dest_dir, mode, 0)
}

pub fn bench_parallel_copy_threads(
    sources: &[PathBuf],
    dest_dir: &Path,
    mode: CopyBenchMode,
    threads: usize,
) -> OpSummary {
    BENCH_COPY_MODE.store(mode as u8, Ordering::Relaxed);
    BENCH_COPY_THREADS.store(threads, Ordering::Relaxed);
    let _guard = BenchModeGuard;
    let mut scanner = Scanner::new().expect("failed to init bench scanner");
    let mut dir_buf = DirListing::with_capacity(16_384);
    let progress = Arc::new(OpProgress::new());
    run_parallel_copy(&mut scanner, &mut dir_buf, sources, dest_dir, &progress)
}

fn run_parallel_copy(
    scanner: &mut Scanner,
    dir_buf: &mut DirListing,
    sources: &[PathBuf],
    dest_dir: &Path,
    progress: &Arc<OpProgress>,
) -> OpSummary {
    run_parallel_copy_with_owner(scanner, dir_buf, sources, dest_dir, progress, None)
}

fn run_parallel_copy_with_owner(
    scanner: &mut Scanner,
    dir_buf: &mut DirListing,
    sources: &[PathBuf],
    dest_dir: &Path,
    progress: &Arc<OpProgress>,
    owner_hwnd: Option<*mut c_void>,
) -> OpSummary {
    let planned = if let Some(hwnd) = owner_hwnd {
        match crate::conflict::plan_conflicts_with(sources, dest_dir, false, |s, d, idx, tot| {
            crate::conflict::prompt_conflict(hwnd, s, d, false, idx, tot)
        }) {
            Some(p) => p,
            None => {
                return OpSummary {
                    label: "Copy",
                    files: 0,
                    bytes: 0,
                    elapsed_ms: 0.0,
                    threads: 1,
                    cancelled: true,
                    errors: 0,
                    first_error: None,
                    was_move: false,
                    select_after: None,
                    moved_pairs: Vec::new(),
                    recycled_paths: Vec::new(),
                };
            }
        }
    } else {
        sources
            .iter()
            .map(|s| crate::conflict::PlannedTransfer {
                src: s.clone(),
                replace: false,
            })
            .collect()
    };
    run_parallel_copy_planned(scanner, dir_buf, &planned, dest_dir, progress)
}

fn run_parallel_copy_planned(
    scanner: &mut Scanner,
    dir_buf: &mut DirListing,
    planned: &[crate::conflict::PlannedTransfer],
    dest_dir: &Path,
    progress: &Arc<OpProgress>,
) -> OpSummary {
    let t0 = Instant::now();
    progress
        .files_total
        .store(planned.len() as u64, Ordering::Release);

    let threads = worker_thread_count(planned.len());
    let err_count = AtomicUsize::new(0);
    let first_err = Mutex::new(None::<String>);
    let select_after = Mutex::new(None::<String>);
    let dirs_found = Mutex::new(Vec::<(usize, PathBuf, bool)>::new());
    let copied_pairs = Mutex::new(Vec::<(PathBuf, PathBuf)>::new());

    if !planned.is_empty() && !progress.cancel.load(Ordering::Acquire) {
        let next_idx = AtomicUsize::new(0);
        let next_ref = &next_idx;
        let prog_ref = progress.as_ref();
        let err_ref = &err_count;
        let first_err_ref = &first_err;
        let sel_ref = &select_after;
        let dirs_ref = &dirs_found;
        let pairs_ref = &copied_pairs;

        std::thread::scope(|s| {
            for _ in 0..threads {
                s.spawn(move || {
                    let mut buf = vec![0u8; COPY_BUF_BYTES];
                    loop {
                        if prog_ref.cancel.load(Ordering::Acquire) {
                            break;
                        }
                        let idx = next_ref.fetch_add(1, Ordering::Relaxed);
                        if idx >= planned.len() {
                            break;
                        }
                        let item = &planned[idx];
                        let src = &item.src;
                        match try_copy_top_level_file(src, dest_dir, item.replace, &mut buf, prog_ref) {
                            Ok(Some(created_name)) => {
                                if !item.replace {
                                    pairs_ref
                                        .lock()
                                        .unwrap()
                                        .push((src.clone(), dest_dir.join(&created_name)));
                                }
                                if idx == 0 {
                                    *sel_ref.lock().unwrap() = Some(created_name);
                                }
                                prog_ref.files_done.fetch_add(1, Ordering::Relaxed);
                            }
                            Ok(None) => {
                                dirs_ref.lock().unwrap().push((idx, src.clone(), item.replace));
                            }
                            Err(e) => {
                                err_ref.fetch_add(1, Ordering::Relaxed);
                                let mut g = first_err_ref.lock().unwrap();
                                if g.is_none() {
                                    *g = Some(e);
                                }
                                prog_ref.files_done.fetch_add(1, Ordering::Relaxed);
                            }
                        }
                    }
                });
            }
        });
    }

    let mut dirs_to_walk = dirs_found.into_inner().unwrap();
    let mut max_threads = threads;

    if !dirs_to_walk.is_empty() && !progress.cancel.load(Ordering::Acquire) {
        dirs_to_walk.sort_by_key(|(idx, _, _)| *idx);
        let mut dirs_to_create: Vec<PathBuf> = Vec::new();
        let mut dir_prefixes: Vec<(Vec<u16>, Vec<u16>)> = Vec::new();
        let mut name_arena: Vec<u16> = Vec::new();
        let mut nested_tasks: Vec<FastCopyTask> = Vec::new();
        let dummy_gen = AtomicU64::new(0);

        progress
            .files_total
            .fetch_sub(dirs_to_walk.len() as u64, Ordering::Relaxed);

        for (orig_idx, src_dir, replace_existing) in dirs_to_walk {
            if progress.cancel.load(Ordering::Acquire) {
                break;
            }
            let dst_root = if replace_existing {
                let fname = src_dir
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "folder".to_string());
                dest_dir.join(fname)
            } else {
                unique_dest_dir_path(dest_dir, &src_dir)
            };
            if !replace_existing {
                copied_pairs
                    .lock()
                    .unwrap()
                    .push((src_dir.clone(), dst_root.clone()));
            }
            if is_subpath(&src_dir, &dst_root) {
                err_count.fetch_add(1, Ordering::Relaxed);
                let mut g = first_err.lock().unwrap();
                if g.is_none() {
                    *g = Some("Cannot copy a folder into itself".into());
                }
                continue;
            }
            if orig_idx == 0 {
                let mut sg = select_after.lock().unwrap();
                if sg.is_none() {
                    *sg = dst_root
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned());
                }
            }

            dirs_to_create.push(dst_root.clone());
            let mut queue: VecDeque<(PathBuf, PathBuf)> = VecDeque::new();
            queue.push_back((src_dir, dst_root));

            while let Some((s_dir, d_dir)) = queue.pop_front() {
                if progress.cancel.load(Ordering::Acquire) {
                    break;
                }
                let s_str = s_dir.to_string_lossy();
                match scanner.scan_into_cancellable(&s_str, dir_buf, &dummy_gen, 0) {
                    Ok(ScanOutcome::Completed(_)) => {
                        let mut cur_dir_idx: Option<u32> = None;
                        let count = dir_buf.len() as u32;
                        nested_tasks.reserve(count as usize);
                        for i in 0..count {
                            let name_u16 = dir_buf.name_of(i);
                            if dir_buf.is_dir(i) {
                                let name = String::from_utf16_lossy(name_u16);
                                let cs = s_dir.join(&name);
                                let cd = d_dir.join(&name);
                                dirs_to_create.push(cd.clone());
                                queue.push_back((cs, cd));
                            } else {
                                let dir_idx = *cur_dir_idx.get_or_insert_with(|| {
                                    let id = dir_prefixes.len() as u32;
                                    dir_prefixes.push((
                                        path_to_extended_wide_prefix(&s_dir),
                                        path_to_extended_wide_prefix(&d_dir),
                                    ));
                                    id
                                });
                                let name_off = name_arena.len() as u32;
                                name_arena.extend_from_slice(name_u16);
                                nested_tasks.push(FastCopyTask {
                                    dir_idx,
                                    name_off,
                                    name_len: name_u16.len() as u16,
                                    size: dir_buf.sizes[i as usize],
                                    mtime: dir_buf.modified[i as usize],
                                });
                            }
                        }
                    }
                    Ok(ScanOutcome::Cancelled) => break,
                    Err(e) => {
                        err_count.fetch_add(1, Ordering::Relaxed);
                        let mut g = first_err.lock().unwrap();
                        if g.is_none() {
                            *g = Some(format!("Scan {}: {e}", s_dir.display()));
                        }
                    }
                }
            }
        }

        progress
            .files_total
            .fetch_add(nested_tasks.len() as u64, Ordering::Relaxed);

        for d in &dirs_to_create {
            if progress.cancel.load(Ordering::Acquire) {
                break;
            }
            let w = path_to_wide_null(d);
            unsafe {
                CreateDirectoryW(w.as_ptr(), std::ptr::null());
            }
        }

        if !nested_tasks.is_empty() && !progress.cancel.load(Ordering::Acquire) {
            let copy_mode = CopyBenchMode::from_u8(BENCH_COPY_MODE.load(Ordering::Relaxed));
            let dir_handles: Vec<DirHandlePair> =
                if copy_mode != CopyBenchMode::CopyFileEx && dir_prefixes.len() <= MAX_CACHED_DIR_HANDLES {
                    dir_prefixes
                        .iter()
                        .map(|(sp, dp)| DirHandlePair::open(sp, dp))
                        .collect()
                } else {
                    Vec::new()
                };
            let mut max_file_size = 0u64;
            let mut total_file_bytes = 0u64;
            for t in &nested_tasks {
                max_file_size = max_file_size.max(t.size);
                total_file_bytes = total_file_bytes.saturating_add(t.size);
            }
            let avg_file_bytes = total_file_bytes / (nested_tasks.len() as u64).max(1);
            let worker_buf_len = if copy_mode == CopyBenchMode::CopyFileEx {
                0
            } else {
                (max_file_size.saturating_add(4096) as usize).clamp(64 * 1024, COPY_BUF_BYTES)
            };

            let forced_t = BENCH_COPY_THREADS.load(Ordering::Relaxed);
            let cfg_t = CONFIG_COPY_THREADS.load(Ordering::Relaxed);
            let p2_threads = if forced_t > 0 {
                forced_t.min(nested_tasks.len())
            } else if cfg_t > 0 {
                cfg_t.min(nested_tasks.len())
            } else {
                copy_worker_thread_count(nested_tasks.len(), dir_prefixes.len(), avg_file_bytes)
            };
            max_threads = max_threads.max(p2_threads);
            let batch_size: usize = if nested_tasks.len() >= 512 { 32 } else { 1 };
            let next_idx = AtomicUsize::new(0);
            let next_ref = &next_idx;
            let tasks_ref = nested_tasks.as_slice();
            let prefixes_ref = dir_prefixes.as_slice();
            let handles_ref = dir_handles.as_slice();
            let arena_ref = name_arena.as_slice();
            let prog_ref = progress.as_ref();
            let err_ref = &err_count;
            let first_err_ref = &first_err;

            std::thread::scope(|s| {
                for _ in 0..p2_threads {
                    s.spawn(move || {
                        let mut buf = vec![0u8; worker_buf_len];
                        let mut w_src: Vec<u16> = Vec::with_capacity(260);
                        let mut w_dst: Vec<u16> = Vec::with_capacity(260);
                        loop {
                            if prog_ref.cancel.load(Ordering::Acquire) {
                                break;
                            }
                            let start = next_ref.fetch_add(batch_size, Ordering::Relaxed);
                            if start >= tasks_ref.len() {
                                break;
                            }
                            let end = (start + batch_size).min(tasks_ref.len());
                            let mut local_files = 0u64;
                            let mut local_bytes = 0u64;
                            for t in &tasks_ref[start..end] {
                                if prog_ref.cancel.load(Ordering::Acquire) {
                                    break;
                                }
                                let off = t.name_off as usize;
                                let name = &arena_ref[off..off + t.name_len as usize];
                                let d_idx = t.dir_idx as usize;

                                let res = if copy_mode == CopyBenchMode::CopyFileEx {
                                    let (ref sp, ref dp) = prefixes_ref[d_idx];
                                    w_src.clear();
                                    w_src.extend_from_slice(sp);
                                    w_src.extend_from_slice(name);
                                    w_src.push(0);
                                    w_dst.clear();
                                    w_dst.extend_from_slice(dp);
                                    w_dst.extend_from_slice(name);
                                    w_dst.push(0);
                                    copy_file_ex_wide(&w_src, &w_dst, t.size, &mut local_bytes)
                                } else if let Some(pair) = handles_ref.get(d_idx).filter(|p| p.valid()) {
                                    copy_file_relative_nt(
                                        pair.src,
                                        pair.dst,
                                        name,
                                        t.size,
                                        t.mtime,
                                        copy_mode,
                                        &mut buf,
                                        prog_ref,
                                        &mut local_bytes,
                                    )
                                } else {
                                    let (ref sp, ref dp) = prefixes_ref[d_idx];
                                    w_src.clear();
                                    w_src.extend_from_slice(sp);
                                    w_src.extend_from_slice(name);
                                    w_src.push(0);
                                    w_dst.clear();
                                    w_dst.extend_from_slice(dp);
                                    w_dst.extend_from_slice(name);
                                    w_dst.push(0);
                                    copy_file_direct_wide(
                                        &w_src,
                                        &w_dst,
                                        &mut buf,
                                        prog_ref,
                                        &mut local_bytes,
                                    )
                                };

                                if let Err(e) = res {
                                    err_ref.fetch_add(1, Ordering::Relaxed);
                                    let mut g = first_err_ref.lock().unwrap();
                                    if g.is_none() {
                                        *g = Some(e);
                                    }
                                }
                                local_files += 1;
                            }
                            if local_files > 0 {
                                prog_ref.files_done.fetch_add(local_files, Ordering::Relaxed);
                            }
                            if local_bytes > 0 {
                                prog_ref.bytes_done.fetch_add(local_bytes, Ordering::Relaxed);
                            }
                        }
                    });
                }
            });
        }
    }

    OpSummary {
        label: "Copy",
        files: progress.files_done.load(Ordering::Acquire),
        bytes: progress.bytes_done.load(Ordering::Acquire),
        elapsed_ms: t0.elapsed().as_secs_f64() * 1000.0,
        threads: max_threads,
        cancelled: progress.cancel.load(Ordering::Acquire),
        errors: err_count.load(Ordering::Acquire),
        first_error: first_err.into_inner().unwrap(),
        was_move: false,
        select_after: select_after.into_inner().unwrap(),
        moved_pairs: copied_pairs.into_inner().unwrap(),
        recycled_paths: Vec::new(),
    }
}

fn run_parallel_move_with_owner(
    scanner: &mut Scanner,
    dir_buf: &mut DirListing,
    sources: &[PathBuf],
    dest_dir: &Path,
    progress: &Arc<OpProgress>,
    owner_hwnd: Option<*mut c_void>,
) -> OpSummary {
    let planned = if let Some(hwnd) = owner_hwnd {
        match crate::conflict::plan_conflicts_with(sources, dest_dir, true, |s, d, idx, tot| {
            crate::conflict::prompt_conflict(hwnd, s, d, true, idx, tot)
        }) {
            Some(p) => p,
            None => {
                return OpSummary {
                    label: "Move",
                    files: 0,
                    bytes: 0,
                    elapsed_ms: 0.0,
                    threads: 1,
                    cancelled: true,
                    errors: 0,
                    first_error: None,
                    was_move: true,
                    select_after: None,
                    moved_pairs: Vec::new(),
                    recycled_paths: Vec::new(),
                };
            }
        }
    } else {
        sources
            .iter()
            .map(|s| crate::conflict::PlannedTransfer {
                src: s.clone(),
                replace: false,
            })
            .collect()
    };
    run_parallel_move_planned(scanner, dir_buf, &planned, dest_dir, progress)
}

fn run_parallel_move_planned(
    scanner: &mut Scanner,
    dir_buf: &mut DirListing,
    planned: &[crate::conflict::PlannedTransfer],
    dest_dir: &Path,
    progress: &Arc<OpProgress>,
) -> OpSummary {
    let t0 = Instant::now();
    progress
        .files_total
        .store(planned.len() as u64, Ordering::Release);

    let dest_norm = dest_dir
        .to_string_lossy()
        .trim_end_matches('\\')
        .to_ascii_lowercase();
    let threads = worker_thread_count(planned.len());
    let err_count = AtomicUsize::new(0);
    let first_err = Mutex::new(None::<String>);
    let select_after = Mutex::new(None::<String>);
    let cross_vol = Mutex::new(Vec::<crate::conflict::PlannedTransfer>::new());
    let moved_pairs = Mutex::new(Vec::<(PathBuf, PathBuf)>::new());

    if !planned.is_empty() && !progress.cancel.load(Ordering::Acquire) {
        let next_idx = AtomicUsize::new(0);
        let next_ref = &next_idx;
        let prog_ref = progress.as_ref();
        let err_ref = &err_count;
        let first_err_ref = &first_err;
        let sel_ref = &select_after;
        let cv_ref = &cross_vol;
        let pairs_ref = &moved_pairs;
        let dest_norm_ref = dest_norm.as_str();

        std::thread::scope(|s| {
            for _ in 0..threads {
                s.spawn(move || loop {
                    if prog_ref.cancel.load(Ordering::Acquire) {
                        break;
                    }
                    let idx = next_ref.fetch_add(1, Ordering::Relaxed);
                    if idx >= planned.len() {
                        break;
                    }
                    let item = &planned[idx];
                    let src = &item.src;

                    if let Some(p) = src.parent() {
                        if p.to_string_lossy()
                            .trim_end_matches('\\')
                            .eq_ignore_ascii_case(dest_norm_ref)
                        {
                            continue;
                        }
                    }

                    let file_name = src
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "item".to_string());
                    let dst = dest_dir.join(&file_name);

                    if is_subpath(src, &dst) {
                        err_ref.fetch_add(1, Ordering::Relaxed);
                        let mut g = first_err_ref.lock().unwrap();
                        if g.is_none() {
                            *g = Some("Cannot move a folder into itself".into());
                        }
                        continue;
                    }

                    let attempt = if item.replace {
                        move_replace_same_volume(src, dest_dir, &file_name)
                    } else {
                        move_unique_same_volume(src, dest_dir, &file_name)
                    };

                    match attempt {
                        MoveAttempt::Moved(final_name) => {
                            if !item.replace {
                                pairs_ref
                                    .lock()
                                    .unwrap()
                                    .push((src.clone(), dest_dir.join(&final_name)));
                            }
                            if idx == 0 {
                                *sel_ref.lock().unwrap() = Some(final_name);
                            }
                            prog_ref.files_done.fetch_add(1, Ordering::Relaxed);
                        }
                        MoveAttempt::CrossVolume => {
                            cv_ref.lock().unwrap().push(item.clone());
                        }
                        MoveAttempt::Error(e) => {
                            err_ref.fetch_add(1, Ordering::Relaxed);
                            let mut g = first_err_ref.lock().unwrap();
                            if g.is_none() {
                                *g = Some(e);
                            }
                        }
                    }
                });
            }
        });
    }

    let cv_items = cross_vol.into_inner().unwrap();
    if !cv_items.is_empty() && !progress.cancel.load(Ordering::Acquire) {
        let copy_res = run_parallel_copy_planned(scanner, dir_buf, &cv_items, dest_dir, progress);
        if copy_res.errors == 0 && !copy_res.cancelled {
            let cv_sources: Vec<PathBuf> = cv_items.iter().map(|i| i.src.clone()).collect();
            let _ = run_perm_delete(scanner, dir_buf, &cv_sources, progress);
            moved_pairs.lock().unwrap().extend(copy_res.moved_pairs);
        } else {
            err_count.fetch_add(copy_res.errors, Ordering::Relaxed);
            if let Some(e) = copy_res.first_error {
                let mut g = first_err.lock().unwrap();
                if g.is_none() {
                    *g = Some(e);
                }
            }
        }
    }

    OpSummary {
        label: "Move",
        files: progress.files_done.load(Ordering::Acquire),
        bytes: progress.bytes_done.load(Ordering::Acquire),
        elapsed_ms: t0.elapsed().as_secs_f64() * 1000.0,
        threads,
        cancelled: progress.cancel.load(Ordering::Acquire),
        errors: err_count.load(Ordering::Acquire),
        first_error: first_err.into_inner().unwrap(),
        was_move: true,
        select_after: select_after.into_inner().unwrap(),
        moved_pairs: moved_pairs.into_inner().unwrap(),
        recycled_paths: Vec::new(),
    }
}

fn clear_readonly_attr(path: &Path) {
    #[link(name = "kernel32")]
    #[allow(non_snake_case)]
    extern "system" {
        fn SetFileAttributesW(lpFileName: *const u16, dwFileAttributes: u32) -> i32;
    }
    if let Some(attrs) = path_attrs(path) {
        if (attrs & FILE_ATTRIBUTE_READONLY) != 0 {
            let w = path_to_wide_null(path);
            unsafe {
                let _ = SetFileAttributesW(w.as_ptr(), attrs & !FILE_ATTRIBUTE_READONLY);
            }
        }
    }
}

fn move_replace_same_volume(src: &Path, dest_dir: &Path, file_name: &str) -> MoveAttempt {
    const MOVEFILE_REPLACE_EXISTING: u32 = 0x1;
    let dst = dest_dir.join(file_name);
    let dst_is_dir = path_attrs(&dst)
        .map(|a| (a & FILE_ATTRIBUTE_DIRECTORY) != 0)
        .unwrap_or(false);
    if dst_is_dir {
        // Merge/replace directories via copy+delete fallback
        return MoveAttempt::CrossVolume;
    }
    clear_readonly_attr(&dst);
    let w_src = path_to_wide_null(src);
    let w_dst = path_to_wide_null(&dst);
    let ok = unsafe { MoveFileExW(w_src.as_ptr(), w_dst.as_ptr(), MOVEFILE_REPLACE_EXISTING) };
    if ok != 0 {
        MoveAttempt::Moved(file_name.to_string())
    } else {
        match unsafe { GetLastError() } {
            ERROR_NOT_SAME_DEVICE => MoveAttempt::CrossVolume,
            e => MoveAttempt::Error(format!("Replace move {file_name} failed (Win32 {e})")),
        }
    }
}

enum MoveAttempt {
    Moved(String),
    CrossVolume,
    Error(String),
}

fn move_unique_same_volume(src: &Path, dest_dir: &Path, file_name: &str) -> MoveAttempt {
    let w_src = path_to_wide_null(src);
    let try_move = |name: &str| -> Result<(), u32> {
        let w_dst = path_to_wide_null(&dest_dir.join(name));
        let ok = unsafe { MoveFileExW(w_src.as_ptr(), w_dst.as_ptr(), 0) };
        if ok != 0 {
            Ok(())
        } else {
            Err(unsafe { GetLastError() })
        }
    };

    match try_move(file_name) {
        Ok(()) => return MoveAttempt::Moved(file_name.to_string()),
        Err(ERROR_NOT_SAME_DEVICE) => return MoveAttempt::CrossVolume,
        Err(e) if e != ERROR_FILE_EXISTS && e != ERROR_ALREADY_EXISTS => {
            return MoveAttempt::Error(format!("Move {file_name} failed (Win32 {e})"));
        }
        Err(_) => {}
    }

    let is_dir = path_attrs(src)
        .map(|a| (a & FILE_ATTRIBUTE_DIRECTORY) != 0)
        .unwrap_or(false);
    let (stem, ext) = split_stem_ext(file_name, is_dir);

    let c1 = format!("{stem} - Copy{ext}");
    match try_move(&c1) {
        Ok(()) => return MoveAttempt::Moved(c1),
        Err(ERROR_NOT_SAME_DEVICE) => return MoveAttempt::CrossVolume,
        Err(e) if e != ERROR_FILE_EXISTS && e != ERROR_ALREADY_EXISTS => {
            return MoveAttempt::Error(format!("Move {file_name} failed (Win32 {e})"));
        }
        Err(_) => {}
    }

    for n in 2..=9999 {
        let cn = format!("{stem} - Copy ({n}){ext}");
        match try_move(&cn) {
            Ok(()) => return MoveAttempt::Moved(cn),
            Err(ERROR_NOT_SAME_DEVICE) => return MoveAttempt::CrossVolume,
            Err(e) if e != ERROR_FILE_EXISTS && e != ERROR_ALREADY_EXISTS => {
                return MoveAttempt::Error(format!("Move {file_name} failed (Win32 {e})"));
            }
            Err(_) => {}
        }
    }
    MoveAttempt::Error(format!("Too many duplicate names for {file_name}"))
}

fn try_copy_top_level_file(
    src: &Path,
    dest_dir: &Path,
    replace_existing: bool,
    buf: &mut [u8],
    progress: &OpProgress,
) -> Result<Option<String>, String> {
    let w_src = path_to_wide_null(src);
    unsafe {
        let h_src = CreateFileW(
            w_src.as_ptr(),
            GENERIC_READ,
            FILE_SHARE_ALL,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_SEQUENTIAL_SCAN,
            std::ptr::null_mut(),
        );
        if h_src == INVALID_HANDLE_VALUE {
            let err = GetLastError();
            if err == ERROR_ACCESS_DENIED {
                if let Some(a) = path_attrs(src) {
                    if (a & FILE_ATTRIBUTE_DIRECTORY) != 0 {
                        return Ok(None);
                    }
                }
            }
            return Err(format!("Open {} failed (Win32 {err})", src.display()));
        }

        let file_name = src
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "file".to_string());

        let (h_dst, final_name) = if replace_existing {
            let dst_path = dest_dir.join(&file_name);
            clear_readonly_attr(&dst_path);
            let w_dst = path_to_wide_null(&dst_path);
            let h = CreateFileW(
                w_dst.as_ptr(),
                GENERIC_WRITE,
                0,
                std::ptr::null(),
                CREATE_ALWAYS,
                FILE_ATTRIBUTE_NORMAL,
                std::ptr::null_mut(),
            );
            if h == INVALID_HANDLE_VALUE {
                let err = GetLastError();
                CloseHandle(h_src);
                return Err(format!("Overwrite {file_name} failed (Win32 {err})"));
            }
            (h, file_name)
        } else {
            match create_unique_new_file(dest_dir, &file_name) {
                Ok(pair) => pair,
                Err(e) => {
                    CloseHandle(h_src);
                    return Err(e);
                }
            }
        };

        let res = stream_handles(h_src, h_dst, buf, progress);
        CloseHandle(h_dst);
        CloseHandle(h_src);
        res.map(|()| Some(final_name))
    }
}

#[allow(dead_code)]
fn copy_file_direct(
    src: &Path,
    dst: &Path,
    buf: &mut [u8],
    progress: &OpProgress,
) -> Result<(), String> {
    let w_src = path_to_wide_null(src);
    let w_dst = path_to_wide_null(dst);
    let mut local_bytes = 0u64;
    let res = copy_file_direct_wide(&w_src, &w_dst, buf, progress, &mut local_bytes);
    if local_bytes > 0 {
        progress.bytes_done.fetch_add(local_bytes, Ordering::Relaxed);
    }
    res
}

fn copy_file_direct_wide(
    w_src: &[u16],
    w_dst: &[u16],
    buf: &mut [u8],
    progress: &OpProgress,
    local_bytes: &mut u64,
) -> Result<(), String> {
    unsafe {
        let h_src = CreateFileW(
            w_src.as_ptr(),
            GENERIC_READ,
            FILE_SHARE_ALL,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_SEQUENTIAL_SCAN,
            std::ptr::null_mut(),
        );
        if h_src == INVALID_HANDLE_VALUE {
            let err = GetLastError();
            let s = String::from_utf16_lossy(&w_src[..w_src.len().saturating_sub(1)]);
            return Err(format!("Open {s} failed (Win32 {err})"));
        }
        let h_dst = CreateFileW(
            w_dst.as_ptr(),
            GENERIC_WRITE,
            0,
            std::ptr::null(),
            CREATE_ALWAYS,
            FILE_ATTRIBUTE_NORMAL,
            std::ptr::null_mut(),
        );
        if h_dst == INVALID_HANDLE_VALUE {
            let err = GetLastError();
            CloseHandle(h_src);
            let d = String::from_utf16_lossy(&w_dst[..w_dst.len().saturating_sub(1)]);
            return Err(format!("Create {d} failed (Win32 {err})"));
        }
        let res = stream_handles_batched(h_src, h_dst, buf, progress, local_bytes);
        CloseHandle(h_dst);
        CloseHandle(h_src);
        res
    }
}

unsafe fn stream_handles(
    h_src: *mut c_void,
    h_dst: *mut c_void,
    buf: &mut [u8],
    progress: &OpProgress,
) -> Result<(), String> {
    let mut local_bytes = 0u64;
    let res = stream_handles_batched(h_src, h_dst, buf, progress, &mut local_bytes);
    if local_bytes > 0 {
        progress.bytes_done.fetch_add(local_bytes, Ordering::Relaxed);
    }
    res
}

unsafe fn stream_handles_batched(
    h_src: *mut c_void,
    h_dst: *mut c_void,
    buf: &mut [u8],
    progress: &OpProgress,
    local_bytes: &mut u64,
) -> Result<(), String> {
    let mut ctime = FileTime::default();
    let mut atime = FileTime::default();
    let mut mtime = FileTime::default();
    let has_time = GetFileTime(h_src, &mut ctime, &mut atime, &mut mtime) != 0;

    let mut result = Ok(());
    loop {
        if progress.cancel.load(Ordering::Acquire) {
            break;
        }
        let mut n_read: u32 = 0;
        let ok = ReadFile(
            h_src,
            buf.as_mut_ptr() as *mut c_void,
            buf.len() as u32,
            &mut n_read,
            std::ptr::null_mut(),
        );
        if ok == 0 {
            result = Err(format!("Read error (Win32 {})", GetLastError()));
            break;
        }
        if n_read == 0 {
            break;
        }

        let mut written_total: usize = 0;
        while written_total < n_read as usize {
            let mut n_written: u32 = 0;
            let w_ok = WriteFile(
                h_dst,
                buf.as_ptr().add(written_total) as *const c_void,
                n_read - written_total as u32,
                &mut n_written,
                std::ptr::null_mut(),
            );
            if w_ok == 0 || n_written == 0 {
                result = Err(format!("Write error (Win32 {})", GetLastError()));
                break;
            }
            written_total += n_written as usize;
        }
        if result.is_err() {
            break;
        }

        if (n_read as usize) < buf.len() {
            *local_bytes += n_read as u64;
            break;
        } else {
            progress
                .bytes_done
                .fetch_add(n_read as u64, Ordering::Relaxed);
        }
    }

    if result.is_ok() && has_time {
        SetFileTime(h_dst, &ctime, &atime, &mtime);
    }
    result
}

#[link(name = "kernel32")]
#[allow(non_snake_case)]
extern "system" {
    fn CopyFileExW(
        lpExistingFileName: *const u16,
        lpNewFileName: *const u16,
        lpProgressRoutine: *const c_void,
        lpData: *mut c_void,
        pbCancel: *mut i32,
        dwCopyFlags: u32,
    ) -> i32;
}

fn copy_file_ex_wide(
    w_src: &[u16],
    w_dst: &[u16],
    expected_size: u64,
    local_bytes: &mut u64,
) -> Result<(), String> {
    let ok = unsafe {
        CopyFileExW(
            w_src.as_ptr(),
            w_dst.as_ptr(),
            std::ptr::null(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            0,
        )
    };
    if ok == 0 {
        let err = unsafe { GetLastError() };
        let s = String::from_utf16_lossy(&w_src[..w_src.len().saturating_sub(1)]);
        Err(format!("CopyFileExW {s} failed (Win32 {err})"))
    } else {
        *local_bytes += expected_size;
        Ok(())
    }
}

#[allow(clippy::too_many_arguments)]
fn copy_file_relative_nt(
    src_dir: *mut c_void,
    dst_dir: *mut c_void,
    name: &[u16],
    expected_size: u64,
    mtime_i64: i64,
    mode: CopyBenchMode,
    buf: &mut [u8],
    progress: &OpProgress,
    local_bytes: &mut u64,
) -> Result<(), String> {
    if name.len() > 16_384 {
        return Err("Filename too long".into());
    }
    let byte_len = (name.len() * 2) as u16;
    let uname = NtUnicodeString {
        length: byte_len,
        maximum_length: byte_len,
        buffer: name.as_ptr(),
    };
    let oa_src = NtObjectAttributes {
        length: std::mem::size_of::<NtObjectAttributes>() as u32,
        root_directory: src_dir,
        object_name: &uname,
        attributes: NT_OBJ_CASE_INSENSITIVE,
        security_descriptor: std::ptr::null(),
        security_quality_of_service: std::ptr::null(),
    };
    let oa_dst = NtObjectAttributes {
        length: std::mem::size_of::<NtObjectAttributes>() as u32,
        root_directory: dst_dir,
        object_name: &uname,
        attributes: NT_OBJ_CASE_INSENSITIVE,
        security_descriptor: std::ptr::null(),
        security_quality_of_service: std::ptr::null(),
    };

    unsafe {
        let mut iosb = NtIoStatusBlock { status: 0, information: 0 };

        // Mode: NtSkipZero ? skip opening/reading source for 0-byte files
        if expected_size == 0 {
            let mut h_dst: *mut c_void = std::ptr::null_mut();
            let st_dst = NtCreateFile(
                &mut h_dst,
                NT_FILE_WRITE_DATA | NT_FILE_WRITE_ATTRIBUTES | NT_SYNCHRONIZE,
                &oa_dst,
                &mut iosb,
                std::ptr::null(),
                FILE_ATTRIBUTE_NORMAL,
                0,
                NT_FILE_OVERWRITE_IF,
                NT_OPEN_DST_OPTS,
                std::ptr::null(),
                0,
            );
            if st_dst < 0 || h_dst.is_null() {
                let n = String::from_utf16_lossy(name);
                return Err(format!("Create {n} failed (NTSTATUS 0x{:08X})", st_dst as u32));
            }
            if mode != CopyBenchMode::NtNoTime && mtime_i64 > 0 {
                let fbi = NtFileBasicInformation {
                    creation_time: mtime_i64,
                    last_access_time: mtime_i64,
                    last_write_time: mtime_i64,
                    change_time: 0,
                    file_attributes: 0,
                    _pad: 0,
                };
                let _ = NtSetInformationFile(
                    h_dst,
                    &mut iosb,
                    &fbi as *const NtFileBasicInformation as *const c_void,
                    std::mem::size_of::<NtFileBasicInformation>() as u32,
                    NT_FILE_BASIC_INFORMATION_CLASS,
                );
            }
            NtClose(h_dst);
            return Ok(());
        }

        let mut h_src: *mut c_void = std::ptr::null_mut();
        let st_src = NtCreateFile(
            &mut h_src,
            NT_FILE_READ_DATA | NT_SYNCHRONIZE,
            &oa_src,
            &mut iosb,
            std::ptr::null(),
            0,
            FILE_SHARE_ALL,
            NT_FILE_OPEN,
            NT_OPEN_SRC_OPTS,
            std::ptr::null(),
            0,
        );
        if st_src < 0 || h_src.is_null() {
            let n = String::from_utf16_lossy(name);
            return Err(format!("Open {n} failed (NTSTATUS 0x{:08X})", st_src as u32));
        }

        let mut h_dst: *mut c_void = std::ptr::null_mut();
        // Skip pre-allocation hint for small files (<= 64 KB) to avoid extra MFT extent work
        let alloc = if expected_size > 65536 {
            expected_size.min(i64::MAX as u64) as i64
        } else {
            0
        };
        let alloc_ptr = if alloc > 0 { &alloc as *const i64 } else { std::ptr::null() };
        let st_dst = NtCreateFile(
            &mut h_dst,
            NT_FILE_WRITE_DATA | NT_FILE_WRITE_ATTRIBUTES | NT_SYNCHRONIZE,
            &oa_dst,
            &mut iosb,
            alloc_ptr,
            FILE_ATTRIBUTE_NORMAL,
            0,
            NT_FILE_OVERWRITE_IF,
            NT_OPEN_DST_OPTS,
            std::ptr::null(),
            0,
        );
        if st_dst < 0 || h_dst.is_null() {
            NtClose(h_src);
            let n = String::from_utf16_lossy(name);
            return Err(format!("Create {n} failed (NTSTATUS 0x{:08X})", st_dst as u32));
        }

        let mut result = Ok(());
        loop {
            if progress.cancel.load(Ordering::Acquire) {
                break;
            }
            let st_r = NtReadFile(
                h_src,
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null(),
                &mut iosb,
                buf.as_mut_ptr() as *mut c_void,
                buf.len() as u32,
                std::ptr::null(),
                std::ptr::null(),
            );
            if st_r == NT_STATUS_END_OF_FILE {
                break;
            }
            if st_r < 0 {
                result = Err(format!("Read error (NTSTATUS 0x{:08X})", st_r as u32));
                break;
            }
            let n_read = iosb.information;
            if n_read == 0 {
                break;
            }

            let mut written_total: usize = 0;
            while written_total < n_read {
                let st_w = NtWriteFile(
                    h_dst,
                    std::ptr::null_mut(),
                    std::ptr::null(),
                    std::ptr::null(),
                    &mut iosb,
                    buf.as_ptr().add(written_total) as *const c_void,
                    (n_read - written_total) as u32,
                    std::ptr::null(),
                    std::ptr::null(),
                );
                if st_w < 0 || iosb.information == 0 {
                    result = Err(format!("Write error (NTSTATUS 0x{:08X})", st_w as u32));
                    break;
                }
                written_total += iosb.information;
            }
            if result.is_err() {
                break;
            }

            if n_read < buf.len() {
                *local_bytes += n_read as u64;
                break;
            } else {
                progress.bytes_done.fetch_add(n_read as u64, Ordering::Relaxed);
            }
        }

        if result.is_ok() && mode != CopyBenchMode::NtNoTime && mtime_i64 > 0 {
            let fbi = NtFileBasicInformation {
                creation_time: mtime_i64,
                last_access_time: mtime_i64,
                last_write_time: mtime_i64,
                change_time: 0,
                file_attributes: 0,
                _pad: 0,
            };
            let _ = NtSetInformationFile(
                h_dst,
                &mut iosb,
                &fbi as *const NtFileBasicInformation as *const c_void,
                std::mem::size_of::<NtFileBasicInformation>() as u32,
                NT_FILE_BASIC_INFORMATION_CLASS,
            );
        }
        NtClose(h_dst);
        NtClose(h_src);
        result
    }
}

fn run_recycle(targets: &[PathBuf], progress: &Arc<OpProgress>) -> OpSummary {
    let t0 = Instant::now();
    progress
        .files_total
        .store(targets.len() as u64, Ordering::Release);

    let mut wide_list: Vec<u16> = Vec::with_capacity(targets.len() * 48);
    for p in targets {
        wide_list.extend(p.to_string_lossy().encode_utf16());
        wide_list.push(0);
    }
    wide_list.push(0);

    let mut op = ShFileOpStructW {
        hwnd: std::ptr::null_mut(),
        w_func: FO_DELETE,
        p_from: wide_list.as_ptr(),
        p_to: std::ptr::null(),
        f_flags: FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI,
        f_any_operations_aborted: 0,
        h_name_mappings: std::ptr::null_mut(),
        lpsz_progress_title: std::ptr::null(),
    };

    let code = unsafe { SHFileOperationW(&mut op) };
    let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let ok = code == 0 && op.f_any_operations_aborted == 0;
    if ok {
        progress
            .files_done
            .store(targets.len() as u64, Ordering::Release);
    }

    OpSummary {
        label: "Recycle",
        files: if ok { targets.len() as u64 } else { 0 },
        bytes: 0,
        elapsed_ms,
        threads: 1,
        cancelled: op.f_any_operations_aborted != 0,
        errors: if code == 0 { 0 } else { 1 },
        first_error: if code == 0 {
            None
        } else {
            Some(format!("Recycle Bin error 0x{:X}", code))
        },
        was_move: false,
        select_after: None,
        moved_pairs: Vec::new(),
        recycled_paths: if ok { targets.to_vec() } else { Vec::new() },
    }
}

pub fn recycle_paths_sync(targets: &[PathBuf]) -> Result<(), String> {
    let progress = Arc::new(OpProgress::new());
    let sum = run_recycle(targets, &progress);
    if sum.errors == 0 && !sum.cancelled {
        Ok(())
    } else {
        Err(sum.first_error.unwrap_or_else(|| "Recycle failed".to_string()))
    }
}

fn run_perm_delete(
    scanner: &mut Scanner,
    dir_buf: &mut DirListing,
    targets: &[PathBuf],
    progress: &Arc<OpProgress>,
) -> OpSummary {
    let t0 = Instant::now();
    let mut files: Vec<PathBuf> = Vec::new();
    let mut dirs: Vec<PathBuf> = Vec::new();
    let dummy_gen = AtomicU64::new(0);

    for t in targets {
        let Some(attrs) = path_attrs(t) else { continue };
        if (attrs & FILE_ATTRIBUTE_DIRECTORY) == 0 {
            files.push(t.clone());
        } else {
            let mut queue: VecDeque<PathBuf> = VecDeque::new();
            queue.push_back(t.clone());
            dirs.push(t.clone());
            while let Some(d) = queue.pop_front() {
                if progress.cancel.load(Ordering::Acquire) {
                    break;
                }
                let s = d.to_string_lossy();
                if let Ok(ScanOutcome::Completed(_)) =
                    scanner.scan_into_cancellable(&s, dir_buf, &dummy_gen, 0)
                {
                    for i in 0..dir_buf.len() as u32 {
                        let name = String::from_utf16_lossy(dir_buf.name_of(i));
                        let child = d.join(name);
                        if dir_buf.is_dir(i) {
                            dirs.push(child.clone());
                            queue.push_back(child);
                        } else {
                            files.push(child);
                        }
                    }
                }
            }
        }
    }

    let total = (files.len() + dirs.len()) as u64;
    progress.files_total.store(total, Ordering::Release);

    let threads = worker_thread_count(files.len());
    let err_count = AtomicUsize::new(0);
    let first_err = Mutex::new(None::<String>);

    if !files.is_empty() && !progress.cancel.load(Ordering::Acquire) {
        let next_idx = AtomicUsize::new(0);
        let next_ref = &next_idx;
        let files_ref = files.as_slice();
        let prog_ref = progress.as_ref();
        let err_ref = &err_count;
        let first_err_ref = &first_err;

        std::thread::scope(|s| {
            for _ in 0..threads {
                s.spawn(move || loop {
                    if prog_ref.cancel.load(Ordering::Acquire) {
                        break;
                    }
                    let idx = next_ref.fetch_add(1, Ordering::Relaxed);
                    if idx >= files_ref.len() {
                        break;
                    }
                    let w = path_to_wide_null(&files_ref[idx]);
                    unsafe {
                        if DeleteFileW(w.as_ptr()) == 0 {
                            let err = GetLastError();
                            if err == ERROR_ACCESS_DENIED {
                                let a = GetFileAttributesW(w.as_ptr());
                                if a != INVALID_FILE_ATTRIBUTES
                                    && (a & FILE_ATTRIBUTE_READONLY) != 0
                                {
                                    SetFileAttributesW(w.as_ptr(), a & !FILE_ATTRIBUTE_READONLY);
                                }
                            }
                            if DeleteFileW(w.as_ptr()) == 0 {
                                err_ref.fetch_add(1, Ordering::Relaxed);
                                let mut g = first_err_ref.lock().unwrap();
                                if g.is_none() {
                                    *g = Some(format!(
                                        "Delete {} failed (Win32 {})",
                                        files_ref[idx].display(),
                                        GetLastError()
                                    ));
                                }
                            }
                        }
                    }
                    prog_ref.files_done.fetch_add(1, Ordering::Relaxed);
                });
            }
        });
    }

    for d in dirs.iter().rev() {
        if progress.cancel.load(Ordering::Acquire) {
            break;
        }
        let w = path_to_wide_null(d);
        unsafe {
            if RemoveDirectoryW(w.as_ptr()) == 0 {
                err_count.fetch_add(1, Ordering::Relaxed);
                let mut g = first_err.lock().unwrap();
                if g.is_none() {
                    *g = Some(format!(
                        "Remove dir {} failed (Win32 {})",
                        d.display(),
                        GetLastError()
                    ));
                }
            }
        }
        progress.files_done.fetch_add(1, Ordering::Relaxed);
    }

    OpSummary {
        label: "Delete",
        files: progress.files_done.load(Ordering::Acquire),
        bytes: 0,
        elapsed_ms: t0.elapsed().as_secs_f64() * 1000.0,
        threads,
        cancelled: progress.cancel.load(Ordering::Acquire),
        errors: err_count.load(Ordering::Acquire),
        first_error: first_err.into_inner().unwrap(),
        was_move: false,
        select_after: None,
        moved_pairs: Vec::new(),
        recycled_paths: Vec::new(),
    }
}

#[cfg(test)]
mod phase2_ops_tests {
    use super::*;
    use crate::conflict::PlannedTransfer;

    #[test]
    fn test_copy_and_move_replace_and_undo_pairs() {
        let base = std::env::temp_dir().join(format!("fastfm_p2_ops_{}", std::process::id()));
        let src_dir = base.join("src");
        let dst_dir = base.join("dst");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&src_dir).unwrap();
        std::fs::create_dir_all(&dst_dir).unwrap();

        let f_rep = src_dir.join("rep.txt");
        let f_keep = src_dir.join("keep.txt");
        std::fs::write(&f_rep, b"NEW_CONTENT").unwrap();
        std::fs::write(&f_keep, b"KEEP_SRC").unwrap();
        std::fs::write(dst_dir.join("rep.txt"), b"OLD").unwrap();
        std::fs::write(dst_dir.join("keep.txt"), b"KEEP_OLD").unwrap();

        let mut scanner = Scanner::new().unwrap();
        let mut dir_buf = DirListing::with_capacity(64);
        let prog = Arc::new(OpProgress::new());

        // Copy with Replace on rep.txt and KeepBoth on keep.txt
        let sum = run_parallel_copy_planned(
            &mut scanner,
            &mut dir_buf,
            &[
                PlannedTransfer { src: f_rep.clone(), replace: true },
                PlannedTransfer { src: f_keep.clone(), replace: false },
            ],
            &dst_dir,
            &prog,
        );
        assert_eq!(sum.errors, 0);
        assert_eq!(std::fs::read(dst_dir.join("rep.txt")).unwrap(), b"NEW_CONTENT");
        assert_eq!(std::fs::read(dst_dir.join("keep.txt")).unwrap(), b"KEEP_OLD");
        assert_eq!(std::fs::read(dst_dir.join("keep - Copy.txt")).unwrap(), b"KEEP_SRC");

        // Move non-conflicting item records moved_pairs and Ctrl+Z moves it back
        let f_mov = src_dir.join("mov.txt");
        std::fs::write(&f_mov, b"MOVE_ME").unwrap();
        let prog2 = Arc::new(OpProgress::new());
        let msum = run_parallel_move_planned(
            &mut scanner,
            &mut dir_buf,
            &[PlannedTransfer { src: f_mov.clone(), replace: false }],
            &dst_dir,
            &prog2,
        );
        assert_eq!(msum.errors, 0);
        assert_eq!(msum.moved_pairs.len(), 1);
        assert!(!f_mov.exists());
        assert!(dst_dir.join("mov.txt").exists());

        let mut hist = crate::history::UndoHistory::default();
        hist.push(crate::history::UndoAction::Move { pairs: msum.moved_pairs });
        assert!(hist.undo().unwrap().is_some());
        assert!(f_mov.exists());
        assert!(!dst_dir.join("mov.txt").exists());
        assert!(hist.redo().unwrap().is_some());
        assert!(!f_mov.exists());
        assert!(dst_dir.join("mov.txt").exists());

        let _ = std::fs::remove_dir_all(&base);
    }
}












