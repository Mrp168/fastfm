use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::HWND;

pub const WM_APP_DIR_CHANGED: u32 = 0x8000 + 3;

const INVALID_HANDLE_VALUE: *mut c_void = -1isize as *mut c_void;
const FILE_LIST_DIRECTORY: u32 = 0x0001;
const FILE_SHARE_ALL: u32 = 0x0000_0001 | 0x0000_0002 | 0x0000_0004;
const OPEN_EXISTING: u32 = 3;
const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
const FILE_FLAG_OVERLAPPED: u32 = 0x4000_0000;

const FILE_NOTIFY_CHANGE_FILE_NAME: u32 = 0x0000_0001;
const FILE_NOTIFY_CHANGE_DIR_NAME: u32 = 0x0000_0002;
const FILE_NOTIFY_CHANGE_SIZE: u32 = 0x0000_0008;
const FILE_NOTIFY_CHANGE_LAST_WRITE: u32 = 0x0000_0010;
const WATCH_FILTER: u32 = FILE_NOTIFY_CHANGE_FILE_NAME
    | FILE_NOTIFY_CHANGE_DIR_NAME
    | FILE_NOTIFY_CHANGE_SIZE
    | FILE_NOTIFY_CHANGE_LAST_WRITE;

const WAIT_OBJECT_0: u32 = 0x0000_0000;
const WAIT_TIMEOUT: u32 = 0x0000_0102;
const INFINITE: u32 = 0xFFFF_FFFF;
const DEBOUNCE_MS: u64 = 120;

#[repr(C)]
pub(crate) struct Overlapped {
    internal: usize,
    internal_high: usize,
    offset: u32,
    offset_high: u32,
    h_event: *mut c_void,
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
    fn CloseHandle(hObject: *mut c_void) -> i32;
    fn CreateEventW(
        lpEventAttributes: *const c_void,
        bManualReset: i32,
        bInitialState: i32,
        lpName: *const u16,
    ) -> *mut c_void;
    fn SetEvent(hEvent: *mut c_void) -> i32;
    fn ResetEvent(hEvent: *mut c_void) -> i32;
    fn WaitForMultipleObjects(
        nCount: u32,
        lpHandles: *const *mut c_void,
        bWaitAll: i32,
        dwMilliseconds: u32,
    ) -> u32;
    fn ReadDirectoryChangesW(
        hDirectory: *mut c_void,
        lpBuffer: *mut c_void,
        nBufferLength: u32,
        bWatchSubtree: i32,
        dwNotifyFilter: u32,
        lpBytesReturned: *mut u32,
        lpOverlapped: *mut Overlapped,
        lpCompletionRoutine: *const c_void,
    ) -> i32;
    fn GetOverlappedResult(
        hFile: *mut c_void,
        lpOverlapped: *mut Overlapped,
        lpNumberOfBytesTransferred: *mut u32,
        bWait: i32,
    ) -> i32;
    fn CancelIoEx(hFile: *mut c_void, lpOverlapped: *const Overlapped) -> i32;
}

#[link(name = "user32")]
#[allow(non_snake_case)]
extern "system" {
    fn PostMessageW(hwnd: *mut c_void, msg: u32, wparam: usize, lparam: isize) -> i32;
}

struct SharedWatch {
    target: Option<PathBuf>,
    dirty_target: bool,
    shutdown: bool,
}

pub struct DirWatcher {
    shared: Arc<Mutex<SharedWatch>>,
    wake_event: isize,
    hwnd_raw: Arc<AtomicIsize>,
}

impl DirWatcher {
    pub fn spawn(hwnd: HWND) -> Self {
        let wake_raw = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
        let wake_event = wake_raw as isize;
        let hwnd_raw = Arc::new(AtomicIsize::new(hwnd.0 as isize));
        let shared = Arc::new(Mutex::new(SharedWatch {
            target: None,
            dirty_target: false,
            shutdown: false,
        }));

        let s_thread = Arc::clone(&shared);
        let h_thread = Arc::clone(&hwnd_raw);

        std::thread::Builder::new()
            .name("fastfm-watch".into())
            .spawn(move || unsafe {
                let wake_h = wake_event as *mut c_void;
                let io_h = CreateEventW(std::ptr::null(), 1, 0, std::ptr::null());
                let mut buf = vec![0u32; 4096]; // 16 KB 4-byte aligned buffer
                let mut dir_handle: *mut c_void = INVALID_HANDLE_VALUE;
                let mut io_pending = false;
                let mut dirty_since: Option<Instant> = None;
                let mut ov = Overlapped {
                    internal: 0,
                    internal_high: 0,
                    offset: 0,
                    offset_high: 0,
                    h_event: io_h,
                };

                loop {
                    // Flush debounced notification once 120 ms has elapsed
                    if let Some(t0) = dirty_since {
                        if t0.elapsed() >= Duration::from_millis(DEBOUNCE_MS) {
                            dirty_since = None;
                            let target_hwnd = h_thread.load(Ordering::Acquire);
                            if target_hwnd != 0 {
                                PostMessageW(
                                    target_hwnd as *mut c_void,
                                    WM_APP_DIR_CHANGED,
                                    0,
                                    0,
                                );
                            }
                        }
                    }

                    // Arm overlapped ReadDirectoryChangesW if we have an open handle
                    if dir_handle != INVALID_HANDLE_VALUE && !io_pending {
                        ResetEvent(io_h);
                        ov = Overlapped {
                            internal: 0,
                            internal_high: 0,
                            offset: 0,
                            offset_high: 0,
                            h_event: io_h,
                        };
                        let ok = ReadDirectoryChangesW(
                            dir_handle,
                            buf.as_mut_ptr() as *mut c_void,
                            (buf.len() * 4) as u32,
                            0,
                            WATCH_FILTER,
                            std::ptr::null_mut(),
                            &mut ov,
                            std::ptr::null(),
                        );
                        if ok != 0 {
                            io_pending = true;
                        } else {
                            CloseHandle(dir_handle);
                            dir_handle = INVALID_HANDLE_VALUE;
                        }
                    }

                    let timeout = match dirty_since {
                        Some(t0) => {
                            let elapsed = t0.elapsed().as_millis() as u64;
                            DEBOUNCE_MS.saturating_sub(elapsed).max(1) as u32
                        }
                        None => INFINITE,
                    };

                    let handles = [wake_h, io_h];
                    let count = if io_pending { 2 } else { 1 };
                    let wait = WaitForMultipleObjects(count, handles.as_ptr(), 0, timeout);

                    if wait == WAIT_OBJECT_0 {
                        ResetEvent(wake_h);
                        let (shutdown, new_target) = {
                            let mut g = s_thread.lock().unwrap();
                            let sd = g.shutdown;
                            let nt = if g.dirty_target {
                                g.dirty_target = false;
                                Some(g.target.clone())
                            } else {
                                None
                            };
                            (sd, nt)
                        };

                        if shutdown || new_target.is_some() {
                            if dir_handle != INVALID_HANDLE_VALUE {
                                if io_pending {
                                    let _ = CancelIoEx(dir_handle, std::ptr::null());
                                    let mut transferred = 0u32;
                                    let _ = GetOverlappedResult(
                                        dir_handle,
                                        &mut ov,
                                        &mut transferred,
                                        1,
                                    );
                                    io_pending = false;
                                }
                                CloseHandle(dir_handle);
                                dir_handle = INVALID_HANDLE_VALUE;
                            }
                            dirty_since = None;
                        }

                        if shutdown {
                            break;
                        }

                        if let Some(Some(path)) = new_target {
                            let w: Vec<u16> = path
                                .to_string_lossy()
                                .encode_utf16()
                                .chain(std::iter::once(0))
                                .collect();
                            dir_handle = CreateFileW(
                                w.as_ptr(),
                                FILE_LIST_DIRECTORY,
                                FILE_SHARE_ALL,
                                std::ptr::null(),
                                OPEN_EXISTING,
                                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
                                std::ptr::null_mut(),
                            );
                        }
                    } else if wait == WAIT_OBJECT_0 + 1 {
                        let mut bytes = 0u32;
                        let ok = GetOverlappedResult(dir_handle, &mut ov, &mut bytes, 0);
                        io_pending = false;
                        if ok != 0 {
                            if dirty_since.is_none() {
                                dirty_since = Some(Instant::now());
                            }
                        } else {
                            CloseHandle(dir_handle);
                            dir_handle = INVALID_HANDLE_VALUE;
                        }
                    } else if wait == WAIT_TIMEOUT {
                        // Top of loop flushes dirty_since cleanly
                    }
                }

                CloseHandle(io_h);
                CloseHandle(wake_h);
            })
            .expect("failed to spawn dir watcher");

        Self {
            shared,
            wake_event,
            hwnd_raw,
        }
    }

    pub fn watch(&self, dir: PathBuf) {
        {
            let mut g = self.shared.lock().unwrap();
            if g.target.as_ref() == Some(&dir) {
                return;
            }
            g.target = Some(dir);
            g.dirty_target = true;
        }
        unsafe {
            SetEvent(self.wake_event as *mut c_void);
        }
    }
}

impl Drop for DirWatcher {
    fn drop(&mut self) {
        self.hwnd_raw.store(0, Ordering::Release);
        {
            let mut g = self.shared.lock().unwrap();
            g.shutdown = true;
        }
        unsafe {
            SetEvent(self.wake_event as *mut c_void);
        }
    }
}

