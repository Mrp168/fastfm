use crate::model::{show_hidden_enabled, DirListing, FILE_ATTRIBUTE_HIDDEN};
use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, Ordering};

const INVALID_HANDLE_VALUE: *mut c_void = -1isize as *mut c_void;
const FILE_LIST_DIRECTORY: u32 = 0x0001;
const SYNCHRONIZE: u32 = 0x0010_0000;
const FILE_SHARE_ALL: u32 = 0x0000_0001 | 0x0000_0002 | 0x0000_0004;
const OPEN_EXISTING: u32 = 3;
const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;

const FILE_DIRECTORY_INFORMATION_CLASS: u32 = 1;
const SL_RESTART_SCAN: u32 = 0x0000_0001;
const STATUS_SUCCESS: i32 = 0;
const STATUS_NO_MORE_FILES: i32 = 0x8000_0006u32 as i32;

// 128 KB stays hot in L2 cache alongside DirListing while halving syscalls vs 64 KB
const SCAN_BUFFER_BYTES: usize = 128 * 1024;

#[repr(C)]
#[allow(dead_code)]
struct IoStatusBlock {
    status_or_pointer: usize,
    information: usize,
}

#[repr(C)]
#[allow(dead_code)]
struct FileDirectoryInformation {
    next_entry_offset: u32,
    file_index: u32,
    creation_time: i64,
    last_access_time: i64,
    last_write_time: i64,
    change_time: i64,
    end_of_file: i64,
    allocation_size: i64,
    file_attributes: u32,
    file_name_length: u32,
    file_name: [u16; 1],
}

type NtQueryDirectoryFileExFn = unsafe extern "system" fn(
    file_handle: *mut c_void,
    event: *mut c_void,
    apc_routine: *const c_void,
    apc_context: *const c_void,
    io_status_block: *mut IoStatusBlock,
    file_information: *mut c_void,
    length: u32,
    file_information_class: u32,
    query_flags: u32,
    file_name: *const c_void,
) -> i32;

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
    fn CloseHandle(hObject: *mut c_void) -> i32;
    fn GetLastError() -> u32;
    fn GetModuleHandleW(lpModuleName: *const u16) -> *mut c_void;
    fn GetProcAddress(hModule: *mut c_void, lpProcName: *const u8) -> *const c_void;
}

pub enum ScanOutcome {
    Completed(u64),
    Cancelled,
}

pub struct Scanner {
    nt_query: NtQueryDirectoryFileExFn,
    buf: Vec<u64>,
}

unsafe impl Send for Scanner {}

impl Scanner {
    pub fn new() -> Result<Self, String> {
        let ntdll: Vec<u16> = "ntdll.dll\0".encode_utf16().collect();
        unsafe {
            let hmod = GetModuleHandleW(ntdll.as_ptr());
            if hmod.is_null() {
                return Err("Failed to load ntdll.dll".into());
            }
            let proc = GetProcAddress(hmod, c"NtQueryDirectoryFileEx".as_ptr().cast::<u8>());
            if proc.is_null() {
                return Err("NtQueryDirectoryFileEx not found".into());
            }
            Ok(Self {
                nt_query: std::mem::transmute::<*const c_void, NtQueryDirectoryFileExFn>(proc),
                buf: vec![0u64; SCAN_BUFFER_BYTES / std::mem::size_of::<u64>()],
            })
        }
    }

    pub fn scan_into_cancellable(
        &mut self,
        dir: &str,
        out: &mut DirListing,
        latest_gen: &AtomicU64,
        my_gen: u64,
    ) -> Result<ScanOutcome, String> {
        out.clear();
        let show_hidden = show_hidden_enabled();
        let wide_dir: Vec<u16> = dir.encode_utf16().chain(std::iter::once(0)).collect();
        let mut syscalls = 0u64;

        unsafe {
            let handle = CreateFileW(
                wide_dir.as_ptr(),
                FILE_LIST_DIRECTORY | SYNCHRONIZE,
                FILE_SHARE_ALL,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS,
                std::ptr::null_mut(),
            );
            if handle == INVALID_HANDLE_VALUE {
                return Err(format!("Win32 error {}", GetLastError()));
            }

            let buf_bytes = (self.buf.len() * std::mem::size_of::<u64>()) as u32;
            let mut flags = SL_RESTART_SCAN;

            loop {
                if latest_gen.load(Ordering::Relaxed) != my_gen {
                    CloseHandle(handle);
                    return Ok(ScanOutcome::Cancelled);
                }

                let mut iosb = IoStatusBlock {
                    status_or_pointer: 0,
                    information: 0,
                };
                let status = (self.nt_query)(
                    handle,
                    std::ptr::null_mut(),
                    std::ptr::null(),
                    std::ptr::null(),
                    &mut iosb,
                    self.buf.as_mut_ptr() as *mut c_void,
                    buf_bytes,
                    FILE_DIRECTORY_INFORMATION_CLASS,
                    flags,
                    std::ptr::null(),
                );
                flags = 0;
                syscalls += 1;

                if status == STATUS_NO_MORE_FILES {
                    break;
                }
                if status != STATUS_SUCCESS {
                    CloseHandle(handle);
                    return Err(format!("NTSTATUS 0x{:08X}", status as u32));
                }
                let info_bytes = iosb.information;
                if info_bytes == 0 {
                    break;
                }

                // Exact mathematical upper bounds for a FileDirectoryInformation chunk:
                // every record header is >= 64 bytes, and total UTF-16 name units <= info_bytes / 2.
                let max_entries = (info_bytes >> 6) + 1;
                let max_u16 = (info_bytes >> 1) + 1;
                out.reserve_chunk(max_entries, max_u16);

                let base = self.buf.as_ptr() as *const u8;
                let mut offset = 0usize;
                loop {
                    let entry = base.add(offset) as *const FileDirectoryInformation;
                    let name_len = ((*entry).file_name_length as usize) >> 1;
                    let name_ptr = std::ptr::addr_of!((*entry).file_name) as *const u16;
                    let name = std::slice::from_raw_parts(name_ptr, name_len);

                    let is_dot = name_len > 0
                        && *name.get_unchecked(0) == b'.' as u16
                        && (name_len == 1
                            || (name_len == 2 && *name.get_unchecked(1) == b'.' as u16));

                    if !is_dot {
                        let attrs = (*entry).file_attributes;
                        // Hide protected OS super-hidden items (HIDDEN | SYSTEM), and respect show_hidden
                        if (attrs & 0x06) != 0x06
                            && (show_hidden || (attrs & FILE_ATTRIBUTE_HIDDEN) == 0)
                        {
                            out.push_unchecked(
                                name,
                                (*entry).end_of_file as u64,
                                (*entry).last_write_time,
                                attrs,
                            );
                        }
                    }

                    let next = (*entry).next_entry_offset as usize;
                    if next == 0 {
                        break;
                    }
                    offset += next;
                }
            }

            CloseHandle(handle);
        }

        Ok(ScanOutcome::Completed(syscalls))
    }
}
