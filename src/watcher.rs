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
const MAX_WATCH_DIRS: usize = 63; // MAXIMUM_WAIT_OBJECTS (64) minus wake_event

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

struct WatchSlot {
    dir_handle: *mut c_void,
    io_event: *mut c_void,
    io_pending: bool,
    buf: Vec<u32>,
    ov: Box<Overlapped>,
}

unsafe fn close_all_slots(slots: &mut Vec<WatchSlot>) {
    for slot in slots.iter_mut() {
        if slot.dir_handle != INVALID_HANDLE_VALUE && !slot.dir_handle.is_null() {
            if slot.io_pending {
                let _ = CancelIoEx(slot.dir_handle, std::ptr::null());
                let mut transferred = 0u32;
                let _ = GetOverlappedResult(
                    slot.dir_handle,
                    &mut *slot.ov,
                    &mut transferred,
                    1,
                );
                slot.io_pending = false;
            }
            CloseHandle(slot.dir_handle);
            slot.dir_handle = INVALID_HANDLE_VALUE;
        }
        if !slot.io_event.is_null() {
            CloseHandle(slot.io_event);
            slot.io_event = std::ptr::null_mut();
        }
    }
    slots.clear();
}

struct SharedWatch {
    targets: Vec<PathBuf>,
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
            targets: Vec::new(),
            dirty_target: false,
            shutdown: false,
        }));

        let s_thread = Arc::clone(&shared);
        let h_thread = Arc::clone(&hwnd_raw);

        std::thread::Builder::new()
            .name("fastfm-watch".into())
            .spawn(move || unsafe {
                let wake_h = wake_event as *mut c_void;
                let mut slots: Vec<WatchSlot> = Vec::new();
                let mut wait_handles: Vec<*mut c_void> = Vec::with_capacity(64);
                let mut wait_slot_idx: Vec<usize> = Vec::with_capacity(64);
                let mut dirty_since: Option<Instant> = None;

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

                    // Arm overlapped ReadDirectoryChangesW for all open slots
                    wait_handles.clear();
                    wait_slot_idx.clear();
                    wait_handles.push(wake_h);

                    for (idx, slot) in slots.iter_mut().enumerate() {
                        if slot.dir_handle != INVALID_HANDLE_VALUE
                            && !slot.dir_handle.is_null()
                            && !slot.io_pending
                        {
                            ResetEvent(slot.io_event);
                            *slot.ov = Overlapped {
                                internal: 0,
                                internal_high: 0,
                                offset: 0,
                                offset_high: 0,
                                h_event: slot.io_event,
                            };
                            let ok = ReadDirectoryChangesW(
                                slot.dir_handle,
                                slot.buf.as_mut_ptr() as *mut c_void,
                                (slot.buf.len() * 4) as u32,
                                0,
                                WATCH_FILTER,
                                std::ptr::null_mut(),
                                &mut *slot.ov,
                                std::ptr::null(),
                            );
                            if ok != 0 {
                                slot.io_pending = true;
                            } else {
                                CloseHandle(slot.dir_handle);
                                slot.dir_handle = INVALID_HANDLE_VALUE;
                            }
                        }
                        if slot.io_pending {
                            wait_handles.push(slot.io_event);
                            wait_slot_idx.push(idx);
                        }
                    }

                    let timeout = match dirty_since {
                        Some(t0) => {
                            let elapsed = t0.elapsed().as_millis() as u64;
                            DEBOUNCE_MS.saturating_sub(elapsed).max(1) as u32
                        }
                        None => INFINITE,
                    };

                    let wait = WaitForMultipleObjects(
                        wait_handles.len() as u32,
                        wait_handles.as_ptr(),
                        0,
                        timeout,
                    );

                    if wait == WAIT_OBJECT_0 {
                        ResetEvent(wake_h);
                        let (shutdown, new_targets) = {
                            let mut g = s_thread.lock().unwrap();
                            let sd = g.shutdown;
                            let nt = if g.dirty_target {
                                g.dirty_target = false;
                                Some(g.targets.clone())
                            } else {
                                None
                            };
                            (sd, nt)
                        };

                        if shutdown || new_targets.is_some() {
                            close_all_slots(&mut slots);
                            dirty_since = None;
                        }

                        if shutdown {
                            break;
                        }

                        if let Some(paths) = new_targets {
                            for path in paths.into_iter().take(MAX_WATCH_DIRS) {
                                let w: Vec<u16> = path
                                    .to_string_lossy()
                                    .encode_utf16()
                                    .chain(std::iter::once(0))
                                    .collect();
                                let dh = CreateFileW(
                                    w.as_ptr(),
                                    FILE_LIST_DIRECTORY,
                                    FILE_SHARE_ALL,
                                    std::ptr::null(),
                                    OPEN_EXISTING,
                                    FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
                                    std::ptr::null_mut(),
                                );
                                if dh != INVALID_HANDLE_VALUE && !dh.is_null() {
                                    let ev = CreateEventW(
                                        std::ptr::null(),
                                        1,
                                        0,
                                        std::ptr::null(),
                                    );
                                    if !ev.is_null() {
                                        slots.push(WatchSlot {
                                            dir_handle: dh,
                                            io_event: ev,
                                            io_pending: false,
                                            buf: vec![0u32; 4096],
                                            ov: Box::new(Overlapped {
                                                internal: 0,
                                                internal_high: 0,
                                                offset: 0,
                                                offset_high: 0,
                                                h_event: ev,
                                            }),
                                        });
                                    } else {
                                        CloseHandle(dh);
                                    }
                                }
                            }
                        }
                    } else if wait > WAIT_OBJECT_0
                        && wait < WAIT_OBJECT_0 + wait_handles.len() as u32
                    {
                        let slot_i = wait_slot_idx[(wait - WAIT_OBJECT_0 - 1) as usize];
                        let slot = &mut slots[slot_i];
                        let mut bytes = 0u32;
                        let ok = GetOverlappedResult(slot.dir_handle, &mut *slot.ov, &mut bytes, 0);
                        slot.io_pending = false;
                        if ok != 0 {
                            if dirty_since.is_none() {
                                dirty_since = Some(Instant::now());
                            }
                        } else {
                            CloseHandle(slot.dir_handle);
                            slot.dir_handle = INVALID_HANDLE_VALUE;
                        }
                    } else if wait == WAIT_TIMEOUT {
                        // Top of loop flushes dirty_since cleanly
                    }
                }

                close_all_slots(&mut slots);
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
        self.watch_many(vec![dir]);
    }

    pub fn watch_many(&self, dirs: Vec<PathBuf>) {
        {
            let mut g = self.shared.lock().unwrap();
            if g.targets == dirs {
                return;
            }
            g.targets = dirs;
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
