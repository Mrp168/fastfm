use std::collections::{HashMap, VecDeque};
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex, OnceLock};
use std::thread;
use std::time::Instant;
use windows::Win32::Foundation::HWND;

pub const WM_APP_DIR_SIZE: u32 = 0x8000 + 42;

const GENERIC_READ: u32 = 0x8000_0000;
const FILE_LIST_DIRECTORY: u32 = 0x0001;
const SYNCHRONIZE: u32 = 0x0010_0000;
const FILE_SHARE_ALL: u32 = 0x0000_0007;
const OPEN_EXISTING: u32 = 3;
const FILE_BEGIN: u32 = 0;
const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
const FILE_FLAG_SEQUENTIAL_SCAN: u32 = 0x0800_0000;
const DRIVE_FIXED: u32 = 3;
const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x0010;
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
const INVALID_FILE_ATTRIBUTES: u32 = u32::MAX;
const FILE_DIRECTORY_INFORMATION_CLASS: u32 = 1;
const STATUS_NO_MORE_FILES: i32 = 0x8000_0006u32 as i32;
const FSCTL_GET_NTFS_VOLUME_DATA: u32 = 0x0009_0064;
const MAX_CACHE_ENTRIES: usize = 65_536;
const FAST_PASS_BUDGET: usize = 48;
const SUB_TOP_YIELD_BUDGET: usize = 16;
const CACHE_CHECK_MAX_DEPTH: u16 = 3;
const SUBDIR_CACHE_MIN_DIRS: usize = 16;
const SUBDIR_CACHE_MIN_FILES: usize = 64;
const MAX_MFT_RECORDS: usize = 20_000_000;
const LIVE_EMIT_INTERVAL_MS: u64 = 75;
const NO_PARENT: u32 = u32::MAX;
const NTFS_ROOT_FRN: usize = 5;

#[repr(C)]
struct IoStatusBlock {
    status: isize,
    information: usize,
}

#[repr(C)]
#[derive(Default)]
struct NtfsVolumeDataBuffer {
    volume_serial_number: i64,
    number_sectors: i64,
    total_clusters: i64,
    free_clusters: i64,
    total_reserved: i64,
    bytes_per_sector: u32,
    bytes_per_cluster: u32,
    bytes_per_file_record_segment: u32,
    clusters_per_file_record_segment: u32,
    mft_valid_data_length: i64,
    mft_start_lcn: i64,
    mft2_start_lcn: i64,
    mft_zone_start: i64,
    mft_zone_end: i64,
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
    fn GetFileAttributesW(lpFileName: *const u16) -> u32;
    fn DeviceIoControl(
        hDevice: *mut c_void,
        dwIoControlCode: u32,
        lpInBuffer: *const c_void,
        nInBufferSize: u32,
        lpOutBuffer: *mut c_void,
        nOutBufferSize: u32,
        lpBytesReturned: *mut u32,
        lpOverlapped: *mut c_void,
    ) -> i32;
    fn SetFilePointerEx(
        hFile: *mut c_void,
        liDistanceToMove: i64,
        lpNewFilePointer: *mut i64,
        dwMoveMethod: u32,
    ) -> i32;
    fn ReadFile(
        hFile: *mut c_void,
        lpBuffer: *mut c_void,
        nNumberOfBytesToRead: u32,
        lpNumberOfBytesRead: *mut u32,
        lpOverlapped: *mut c_void,
    ) -> i32;
    fn GetLogicalDrives() -> u32;
    fn GetDriveTypeW(lpRootPathName: *const u16) -> u32;
    fn GetCurrentProcess() -> *mut c_void;
    fn SetProcessWorkingSetSize(
        hProcess: *mut c_void,
        dwMinimumWorkingSetSize: usize,
        dwMaximumWorkingSetSize: usize,
    ) -> i32;
}

#[link(name = "ntdll")]
#[allow(non_snake_case)]
extern "system" {
    fn NtQueryDirectoryFile(
        FileHandle: *mut c_void,
        Event: *mut c_void,
        ApcRoutine: *mut c_void,
        ApcContext: *mut c_void,
        IoStatusBlock: *mut IoStatusBlock,
        FileInformation: *mut c_void,
        Length: u32,
        FileInformationClass: u32,
        ReturnSingleEntry: u8,
        FileName: *const c_void,
        RestartScan: u8,
    ) -> i32;
}

#[link(name = "user32")]
#[allow(non_snake_case)]
extern "system" {
    fn PostMessageW(hwnd: *mut c_void, msg: u32, wparam: usize, lparam: isize) -> i32;
}

fn elapsed_ms_since_start() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

pub struct DirSizeResult {
    pub tab_id: u64,
    pub gen: u64,
    pub entry_idx: u32,
    pub bytes: u64,
    pub accessible: bool,
    pub is_final: bool,
}

struct FolderAcc {
    tab_id: u64,
    gen: u64,
    entry_idx: u32,
    cache_key: String,
    cancel: Arc<AtomicBool>,
    finished: AtomicBool,
    bytes: AtomicU64,
    pending: AtomicUsize,
    accessible: AtomicBool,
    last_emit_ms: AtomicU64,
}

struct DirTask {
    path_u16: Vec<u16>,
    acc: Arc<FolderAcc>,
    is_root: bool,
    depth: u16,
}

struct MftWaiter {
    path: PathBuf,
    acc: Arc<FolderAcc>,
}

#[derive(Default)]
struct WorkQueue {
    top: VecDeque<DirTask>,
    sub: VecDeque<DirTask>,
}

// --- Compact WizTree-Style NTFS Volume Directory Size Index ---

struct DirNode {
    name_off: u32,
    name_len: u16,
    bytes: u64,
}

struct VolumeDirTree {
    names: Vec<u8>,
    nodes: Vec<DirNode>,
    children: Vec<(u32, u32)>, // sorted by (parent_idx, child_name_bytes)
}

impl VolumeDirTree {
    fn lookup(&self, path: &Path) -> Option<u64> {
        let raw = path.to_string_lossy();
        let s = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
        let bytes = s.as_bytes();
        if bytes.len() < 2 || bytes[1] != b':' {
            return None;
        }
        let rest = &s[2..];
        let mut cur = 0u32;
        let mut lower_buf = String::new();

        for seg in rest.split(['\\', '/']) {
            if seg.is_empty() {
                continue;
            }
            lower_buf.clear();
            if seg.is_ascii() {
                for b in seg.bytes() {
                    lower_buf.push(b.to_ascii_lowercase() as char);
                }
            } else {
                for ch in seg.chars() {
                    for lc in ch.to_lowercase() {
                        lower_buf.push(lc);
                    }
                }
            }
            let needle = lower_buf.as_bytes();
            let pos = self.children.binary_search_by(|&(p_idx, c_idx)| {
                p_idx.cmp(&cur).then_with(|| {
                    let n = &self.nodes[c_idx as usize];
                    let off = n.name_off as usize;
                    let len = n.name_len as usize;
                    self.names[off..off + len].cmp(needle)
                })
            });
            match pos {
                Ok(idx) => cur = self.children[idx].1,
                Err(_) => return None,
            }
        }
        self.nodes.get(cur as usize).map(|n| n.bytes)
    }

    fn resident_bytes(&self) -> usize {
        self.names.capacity()
            + self.nodes.capacity() * std::mem::size_of::<DirNode>()
            + self.children.capacity() * std::mem::size_of::<(u32, u32)>()
    }
}

enum MftVolState {
    Building,
    Ready(Arc<VolumeDirTree>),
    Unavailable,
}

#[derive(Default)]
struct MftStore {
    vols: HashMap<char, MftVolState>,
    dirty_scopes: HashMap<char, Vec<String>>,
    waiters: HashMap<char, Vec<MftWaiter>>,
}

struct Shared {
    hwnd_raw: usize,
    queue: Mutex<WorkQueue>,
    cvar: Condvar,
    idle_workers: AtomicUsize,
    top_len: AtomicUsize,
    results: Mutex<Vec<DirSizeResult>>,
    notify_pending: AtomicBool,
    cache: std::sync::RwLock<HashMap<String, (u64, bool)>>,
    cache_non_empty: AtomicBool,
    mft: Mutex<MftStore>,
    workers_started: AtomicBool,
}

pub struct DirSizeWorker {
    shared: Arc<Shared>,
    tab_cancels: HashMap<u64, Arc<AtomicBool>>,
}

impl DirSizeWorker {
    pub fn spawn(hwnd: HWND) -> Self {
        let shared = Arc::new(Shared {
            hwnd_raw: hwnd.0 as usize,
            queue: Mutex::new(WorkQueue::default()),
            cvar: Condvar::new(),
            idle_workers: AtomicUsize::new(0),
            top_len: AtomicUsize::new(0),
            results: Mutex::new(Vec::with_capacity(64)),
            notify_pending: AtomicBool::new(false),
            cache: std::sync::RwLock::new(HashMap::with_capacity(256)),
            cache_non_empty: AtomicBool::new(false),
            mft: Mutex::new(MftStore::default()),
            workers_started: AtomicBool::new(false),
        });

        Self {
            shared,
            tab_cancels: HashMap::new(),
        }
    }

    pub fn cancel_tab(&mut self, tab_id: u64) {
        if let Some(flag) = self.tab_cancels.remove(&tab_id) {
            flag.store(true, Ordering::Release);
        }
    }

    pub fn clear_cache(&self) {
        if let Ok(mut c) = self.shared.cache.write() {
            c.clear();
            self.shared.cache_non_empty.store(false, Ordering::Release);
        }
        if let Ok(mut m) = self.shared.mft.lock() {
            m.vols.retain(|_, v| matches!(v, MftVolState::Building));
            m.dirty_scopes.clear();
        }
    }

    pub fn invalidate_scope(&self, dir: &Path) -> usize {
        let scope = norm_key(dir);
        mark_mft_dirty(&self.shared, dir, &scope);
        if let Ok(mut c) = self.shared.cache.write() {
            let before = c.len();
            c.retain(|k, _| !key_affected_by_scope(k, &scope));
            if c.is_empty() {
                self.shared.cache_non_empty.store(false, Ordering::Release);
            }
            return before - c.len();
        }
        0
    }

    pub fn invalidate_self_and_ancestors(&self, dir: &Path) -> usize {
        let target = norm_key(dir);
        mark_mft_dirty(&self.shared, dir, &target);
        if let Ok(mut c) = self.shared.cache.write() {
            let before = c.len();
            c.retain(|k, _| !is_same_or_under(&target, k));
            if c.is_empty() {
                self.shared.cache_non_empty.store(false, Ordering::Release);
            }
            return before - c.len();
        }
        0
    }

    pub fn request_sizes(&mut self, tab_id: u64, gen: u64, dirs: Vec<(u32, PathBuf)>) {
        if let Some(old) = self.tab_cancels.remove(&tab_id) {
            old.store(true, Ordering::Release);
        }
        if dirs.is_empty() {
            return;
        }

        let cancel = Arc::new(AtomicBool::new(false));
        self.tab_cancels.insert(tab_id, Arc::clone(&cancel));

        let mut immediate_hits = Vec::new();
        let mut after_cache = Vec::new();

        {
            let cache = self.shared.cache.read().unwrap();
            for (entry_idx, path) in dirs {
                let key = norm_key(&path);
                if let Some(&(bytes, accessible)) = cache.get(&key) {
                    immediate_hits.push(DirSizeResult {
                        tab_id,
                        gen,
                        entry_idx,
                        bytes,
                        accessible,
                        is_final: true,
                    });
                } else {
                    after_cache.push((entry_idx, path, key));
                }
            }
        }

        let mut to_scan: Vec<(u32, PathBuf, String, Option<char>)> = Vec::new();
        let mut drives_to_build: Vec<char> = Vec::new();

        if !after_cache.is_empty() {
            let mut mft = self.shared.mft.lock().unwrap();
            for (entry_idx, path, key) in after_cache {
                let Some(drive) = drive_letter_of(&path) else {
                    to_scan.push((entry_idx, path, key, None));
                    continue;
                };
                let is_dirty = mft
                    .dirty_scopes
                    .get(&drive)
                    .map(|list| list.iter().any(|sc| key_affected_by_scope(&key, sc)))
                    .unwrap_or(false);
                if is_dirty {
                    to_scan.push((entry_idx, path, key, None));
                    continue;
                }
                match mft.vols.get(&drive) {
                    Some(MftVolState::Ready(tree)) => {
                        if let Some(bytes) = tree.lookup(&path) {
                            immediate_hits.push(DirSizeResult {
                                tab_id,
                                gen,
                                entry_idx,
                                bytes,
                                accessible: true,
                                is_final: true,
                            });
                        } else {
                            to_scan.push((entry_idx, path, key, None));
                        }
                    }
                    Some(MftVolState::Building) => {
                        to_scan.push((entry_idx, path, key, Some(drive)));
                    }
                    Some(MftVolState::Unavailable) => {
                        to_scan.push((entry_idx, path, key, None));
                    }
                    None => {
                        mft.vols.insert(drive, MftVolState::Building);
                        drives_to_build.push(drive);
                        to_scan.push((entry_idx, path, key, Some(drive)));
                    }
                }
            }
        }

        if !immediate_hits.is_empty() {
            {
                let mut res = self.shared.results.lock().unwrap();
                res.extend(immediate_hits);
            }
            notify_ui(&self.shared);
        }

        if !to_scan.is_empty() {
            let now_ms = elapsed_ms_since_start();
            let mut new_waiters: Vec<(char, MftWaiter)> = Vec::new();
            let mut fallback_tasks: Vec<DirTask> = Vec::new();

            for (entry_idx, path, cache_key, wait_drive) in to_scan {
                let acc = Arc::new(FolderAcc {
                    tab_id,
                    gen,
                    entry_idx,
                    cache_key,
                    cancel: Arc::clone(&cancel),
                    finished: AtomicBool::new(false),
                    bytes: AtomicU64::new(0),
                    pending: AtomicUsize::new(1),
                    accessible: AtomicBool::new(true),
                    last_emit_ms: AtomicU64::new(now_ms),
                });
                if let Some(d) = wait_drive {
                    new_waiters.push((d, MftWaiter { path, acc }));
                } else {
                    fallback_tasks.push(DirTask {
                        path_u16: build_extended_u16(&path),
                        acc,
                        is_root: true,
                        depth: 0,
                    });
                }
            }

            if !new_waiters.is_empty() {
                let mut resolved = Vec::new();
                {
                    let mut mft = self.shared.mft.lock().unwrap();
                    for (d, w) in new_waiters {
                        match mft.vols.get(&d) {
                            Some(MftVolState::Building) => {
                                mft.waiters.entry(d).or_default().push(w);
                            }
                            Some(MftVolState::Ready(tree)) => {
                                if let Some(bytes) = tree.lookup(&w.path) {
                                    if !w.acc.finished.swap(true, Ordering::AcqRel) {
                                        resolved.push(DirSizeResult {
                                            tab_id: w.acc.tab_id,
                                            gen: w.acc.gen,
                                            entry_idx: w.acc.entry_idx,
                                            bytes,
                                            accessible: true,
                                            is_final: true,
                                        });
                                    }
                                } else {
                                    fallback_tasks.push(DirTask {
                                        path_u16: build_extended_u16(&w.path),
                                        acc: w.acc,
                                        is_root: true,
                                        depth: 0,
                                    });
                                }
                            }
                            _ => {
                                fallback_tasks.push(DirTask {
                                    path_u16: build_extended_u16(&w.path),
                                    acc: w.acc,
                                    is_root: true,
                                    depth: 0,
                                });
                            }
                        }
                    }
                }
                if !resolved.is_empty() {
                    {
                        let mut res = self.shared.results.lock().unwrap();
                        res.extend(resolved);
                    }
                    notify_ui(&self.shared);
                }
            }

            if !fallback_tasks.is_empty() {
                ensure_workers(&self.shared);
                {
                    let mut q = self.shared.queue.lock().unwrap();
                    q.top.retain(|t| !t.acc.cancel.load(Ordering::Relaxed));
                    q.sub.retain(|t| !t.acc.cancel.load(Ordering::Relaxed));
                    for task in fallback_tasks {
                        q.top.push_back(task);
                    }
                    self.shared.top_len.store(q.top.len(), Ordering::Release);
                }
                self.shared.cvar.notify_all();
            }
        }

        for drive in drives_to_build {
            spawn_mft_builder(Arc::clone(&self.shared), drive);
        }
    }

    pub fn prewarm_fixed_drives(&self, priority_path: Option<&Path>) {
        let mask = unsafe { GetLogicalDrives() };
        let mut drives: Vec<char> = Vec::new();
        for i in 0..26u32 {
            if (mask & (1 << i)) != 0 {
                let letter = (b'A' + i as u8) as char;
                let root = [letter as u16, b':' as u16, b'\\' as u16, 0u16];
                if unsafe { GetDriveTypeW(root.as_ptr()) } == DRIVE_FIXED {
                    drives.push(letter);
                }
            }
        }
        if let Some(pri) = priority_path.and_then(drive_letter_of) {
            if drives.contains(&pri) {
                drives.clear();
                drives.push(pri);
            }
        } else if drives.len() > 1 {
            drives.truncate(1);
        }
        if drives.is_empty() {
            return;
        }
        let shared = Arc::clone(&self.shared);
        let _ = thread::Builder::new()
            .name("fastfm-mft-prewarm".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                for drive in drives {
                    let should_build = {
                        let mut mft = shared.mft.lock().unwrap();
                        if let std::collections::hash_map::Entry::Vacant(e) = mft.vols.entry(drive) {
                            e.insert(MftVolState::Building);
                            true
                        } else {
                            false
                        }
                    };
                    if should_build {
                        finish_mft_build(&shared, drive);
                    }
                }
            });
    }

    pub fn drain_ready(&self) -> Vec<DirSizeResult> {
        self.shared.notify_pending.store(false, Ordering::Release);
        let mut res = self.shared.results.lock().unwrap();
        std::mem::take(&mut *res)
    }
}

fn mark_mft_dirty(shared: &Shared, dir: &Path, scope: &str) {
    let Some(drive) = drive_letter_of(dir) else {
        return;
    };
    if let Ok(mut mft) = shared.mft.lock() {
        let list = mft.dirty_scopes.entry(drive).or_default();
        if !list.iter().any(|s| s == scope) {
            list.push(scope.to_string());
        }
        if list.len() > 64 {
            list.clear();
            if matches!(mft.vols.get(&drive), Some(MftVolState::Ready(_))) {
                mft.vols.remove(&drive);
            }
        }
    }
}

fn finish_mft_build(shared: &Arc<Shared>, drive: char) {
    let built = build_volume_mft_tree(drive).map(Arc::new);
    let waiters = {
        let mut mft = shared.mft.lock().unwrap();
        match &built {
            Some(tree) => {
                mft.vols.insert(drive, MftVolState::Ready(Arc::clone(tree)));
            }
            None => {
                mft.vols.insert(drive, MftVolState::Unavailable);
            }
        }
        mft.waiters.remove(&drive).unwrap_or_default()
    };

    let mut resolved = Vec::new();
    let mut fallback = Vec::new();
    for w in waiters {
        if w.acc.cancel.load(Ordering::Relaxed) || w.acc.finished.load(Ordering::Relaxed) {
            continue;
        }
        if let Some(bytes) = built.as_ref().and_then(|tree| tree.lookup(&w.path)) {
            if !w.acc.finished.swap(true, Ordering::AcqRel) {
                resolved.push(DirSizeResult {
                    tab_id: w.acc.tab_id,
                    gen: w.acc.gen,
                    entry_idx: w.acc.entry_idx,
                    bytes,
                    accessible: true,
                    is_final: true,
                });
            }
        } else {
            fallback.push(DirTask {
                path_u16: build_extended_u16(&w.path),
                acc: w.acc,
                is_root: true,
                depth: 0,
            });
        }
    }

    if !resolved.is_empty() {
        {
            let mut res = shared.results.lock().unwrap();
            res.extend(resolved);
        }
        notify_ui(shared);
    }

    if !fallback.is_empty() {
        ensure_workers(shared);
        {
            let mut q = shared.queue.lock().unwrap();
            for task in fallback {
                q.top.push_back(task);
            }
            shared.top_len.store(q.top.len(), Ordering::Release);
        }
        shared.cvar.notify_all();
    }
}

fn ensure_workers(shared: &Arc<Shared>) {
    if shared.workers_started.swap(true, Ordering::AcqRel) {
        return;
    }
    let threads = thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .clamp(4, 12);
    for _ in 0..threads {
        let s = Arc::clone(shared);
        let _ = thread::Builder::new()
            .name("fastfm-dirsize".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                worker_loop(s);
            });
    }
}

fn spawn_mft_builder(shared: Arc<Shared>, drive: char) {
    let _ = thread::Builder::new()
        .name(format!("fastfm-mft-{drive}"))
        .stack_size(256 * 1024)
        .spawn(move || {
            finish_mft_build(&shared, drive);
        });
}

fn notify_ui(shared: &Shared) {
    if !shared.notify_pending.swap(true, Ordering::AcqRel) {
        unsafe {
            PostMessageW(shared.hwnd_raw as *mut c_void, WM_APP_DIR_SIZE, 0, 0);
        }
    }
}

struct LocalFrame {
    path_u16: Vec<u16>,
    depth: u16,
    subtotal: u64,
    sub_dirs: usize,
    sub_files: usize,
    accessible: bool,
    spilled: bool,
    children: Vec<Vec<u16>>,
}

fn norm_key_from_extended_u16(path_u16: &[u16]) -> String {
    let slice = match path_u16.last() {
        Some(&0) => &path_u16[..path_u16.len() - 1],
        _ => path_u16,
    };
    let s = String::from_utf16_lossy(slice);
    let stripped = if let Some(unc) = s.strip_prefix(r"\\?\UNC\") {
        let mut out = String::with_capacity(unc.len() + 2);
        out.push_str(r"\\");
        out.push_str(unc);
        out
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        s
    };
    stripped
        .trim_end_matches(['\\', '/'])
        .to_ascii_lowercase()
}

#[inline]
fn flush_live_bytes(shared: &Shared, acc: &FolderAcc, delta: &mut u64, force_add: bool) {
    if *delta == 0 {
        return;
    }
    let now_ms = elapsed_ms_since_start();
    let prev = acc.last_emit_ms.load(Ordering::Relaxed);
    let due = now_ms.saturating_sub(prev) >= LIVE_EMIT_INTERVAL_MS;
    if !force_add && !due {
        return;
    }
    let add = std::mem::take(delta);
    let running = acc.bytes.fetch_add(add, Ordering::AcqRel) + add;
    if due
        && acc
            .last_emit_ms
            .compare_exchange(prev, now_ms, Ordering::Relaxed, Ordering::Relaxed)
            .is_ok()
        && !acc.finished.load(Ordering::Relaxed)
        && !acc.cancel.load(Ordering::Relaxed)
    {
        {
            let mut res = shared.results.lock().unwrap();
            res.push(DirSizeResult {
                tab_id: acc.tab_id,
                gen: acc.gen,
                entry_idx: acc.entry_idx,
                bytes: running,
                accessible: true,
                is_final: false,
            });
        }
        notify_ui(shared);
    }
}

#[inline]
fn flush_subdir_cache(shared: &Shared, entries: &mut Vec<(String, u64)>) {
    if entries.is_empty() {
        return;
    }
    if let Ok(mut cache) = shared.cache.write() {
        if cache.len() + entries.len() >= MAX_CACHE_ENTRIES {
            cache.clear();
        }
        for (k, bytes) in entries.drain(..) {
            cache.insert(k, (bytes, true));
        }
        if !cache.is_empty() {
            shared.cache_non_empty.store(true, Ordering::Release);
        }
    } else {
        entries.clear();
    }
}

#[inline]
fn lookup_cached_u16(shared: &Shared, path_u16: &[u16]) -> Option<u64> {
    if !shared.cache_non_empty.load(Ordering::Acquire) {
        return None;
    }
    let key = norm_key_from_extended_u16(path_u16);
    let cache = shared.cache.read().ok()?;
    cache
        .get(&key)
        .and_then(|&(bytes, ok)| if ok { Some(bytes) } else { None })
}

fn worker_loop(shared: Arc<Shared>) {
    let mut buf = vec![0u64; 8192]; // 64 KB, 8-byte aligned
    let mut frames: Vec<LocalFrame> = Vec::with_capacity(64);
    let mut pending_cache: Vec<(String, u64)> = Vec::with_capacity(64);

    loop {
        let task = {
            let mut q = shared.queue.lock().unwrap();
            loop {
                if let Some(t) = q.top.pop_front() {
                    shared.top_len.store(q.top.len(), Ordering::Release);
                    break t;
                }
                if let Some(t) = q.sub.pop_front() {
                    break t;
                }
                shared.idle_workers.fetch_add(1, Ordering::AcqRel);
                q = shared.cvar.wait(q).unwrap();
                shared.idle_workers.fetch_sub(1, Ordering::AcqRel);
            }
        };

        let acc = task.acc;
        let is_root = task.is_root;
        let active = !acc.cancel.load(Ordering::Relaxed) && !acc.finished.load(Ordering::Relaxed);
        if active {
            frames.clear();
            pending_cache.clear();
            let mut acc_delta = 0u64;
            let mut scanned_dirs = 0usize;

            let skip_scan = if is_root {
                let attrs = unsafe { GetFileAttributesW(task.path_u16.as_ptr()) };
                if attrs == INVALID_FILE_ATTRIBUTES {
                    acc.accessible.store(false, Ordering::Relaxed);
                    true
                } else {
                    (attrs & FILE_ATTRIBUTE_REPARSE_POINT) != 0
                }
            } else {
                false
            };

            if !skip_scan {
                let mut hit_cached = false;
                if !is_root && task.depth <= CACHE_CHECK_MAX_DEPTH {
                    if let Some(cached_bytes) = lookup_cached_u16(&shared, &task.path_u16) {
                        acc_delta = acc_delta.saturating_add(cached_bytes);
                        hit_cached = true;
                    }
                }

                if !hit_cached {
                    let mut lb = 0u64;
                    let mut lf = 0usize;
                    let mut children = Vec::new();
                    let opened = scan_dir_nt(
                        &task.path_u16,
                        &mut buf,
                        &mut lb,
                        &mut lf,
                        &mut children,
                    );
                    if !opened && is_root {
                        acc.accessible.store(false, Ordering::Relaxed);
                    }
                    acc_delta = acc_delta.saturating_add(lb);
                    scanned_dirs += 1;

                    if children.is_empty() {
                        if !is_root
                            && opened
                            && (task.depth <= 2 || lf >= SUBDIR_CACHE_MIN_FILES)
                        {
                            pending_cache.push((norm_key_from_extended_u16(&task.path_u16), lb));
                        }
                    } else {
                        children.reverse();
                        frames.push(LocalFrame {
                            path_u16: task.path_u16,
                            depth: task.depth,
                            subtotal: lb,
                            sub_dirs: 0,
                            sub_files: lf,
                            accessible: opened,
                            spilled: false,
                            children,
                        });
                    }
                }
            }

            while !frames.is_empty() {
                if acc.cancel.load(Ordering::Relaxed) || acc.finished.load(Ordering::Relaxed) {
                    frames.clear();
                    pending_cache.clear();
                    break;
                }

                if (scanned_dirs & 15) == 0 {
                    flush_live_bytes(&shared, &acc, &mut acc_delta, false);
                }

                // Fast-pass yield: let remaining visible root folders get their quick scan first
                let has_top = shared.top_len.load(Ordering::Relaxed) > 0;
                let should_yield = has_top
                    && ((is_root && scanned_dirs >= FAST_PASS_BUDGET)
                        || (!is_root && scanned_dirs >= SUB_TOP_YIELD_BUDGET));

                if should_yield {
                    let mut spilled: Vec<DirTask> = Vec::new();
                    for frame in frames.drain(..) {
                        let child_depth = frame.depth.saturating_add(1);
                        for child_u16 in frame.children.into_iter().rev() {
                            spilled.push(DirTask {
                                path_u16: child_u16,
                                acc: Arc::clone(&acc),
                                is_root: false,
                                depth: child_depth,
                            });
                        }
                    }
                    if !spilled.is_empty() {
                        acc.pending.fetch_add(spilled.len(), Ordering::AcqRel);
                        {
                            let mut q = shared.queue.lock().unwrap();
                            if is_root {
                                for t in spilled {
                                    q.sub.push_back(t);
                                }
                            } else {
                                for t in spilled.into_iter().rev() {
                                    q.sub.push_front(t);
                                }
                            }
                        }
                        if shared.idle_workers.load(Ordering::Relaxed) > 0 {
                            shared.cvar.notify_all();
                        }
                    }
                    break;
                }

                // Opportunistic work-sharing: split shallowest frame only when other workers are idle
                if shared.idle_workers.load(Ordering::Relaxed) > 0 {
                    let flen = frames.len();
                    let donor_idx = frames.iter().enumerate().position(|(idx, f)| {
                        let min_keep = usize::from(idx + 1 == flen);
                        f.children.len() > min_keep
                    });
                    if let Some(idx) = donor_idx {
                        let min_keep = usize::from(idx + 1 == flen);
                        let avail = frames[idx].children.len() - min_keep;
                        let take = avail.div_ceil(2).min(64);
                        if take > 0 {
                            let child_depth = frames[idx].depth.saturating_add(1);
                            let split_at = frames[idx].children.len() - take;
                            let mut spilled: Vec<DirTask> = Vec::with_capacity(take);
                            for child_u16 in frames[idx].children.drain(split_at..) {
                                spilled.push(DirTask {
                                    path_u16: child_u16,
                                    acc: Arc::clone(&acc),
                                    is_root: false,
                                    depth: child_depth,
                                });
                            }
                            for f in &mut frames[..=idx] {
                                f.spilled = true;
                            }
                            acc.pending.fetch_add(spilled.len(), Ordering::AcqRel);
                            {
                                let mut q = shared.queue.lock().unwrap();
                                for t in spilled.into_iter().rev() {
                                    q.sub.push_front(t);
                                }
                            }
                            shared.cvar.notify_all();
                        }
                    }
                }

                let next_child = {
                    let top = frames.last_mut().unwrap();
                    top.children
                        .pop()
                        .map(|c| (c, top.depth.saturating_add(1)))
                };

                if let Some((child_u16, child_depth)) = next_child {
                    if child_depth <= CACHE_CHECK_MAX_DEPTH {
                        if let Some(cached_bytes) = lookup_cached_u16(&shared, &child_u16) {
                            acc_delta = acc_delta.saturating_add(cached_bytes);
                            let top = frames.last_mut().unwrap();
                            top.subtotal = top.subtotal.saturating_add(cached_bytes);
                            top.sub_dirs += 1;
                            continue;
                        }
                    }

                    let mut lb = 0u64;
                    let mut lf = 0usize;
                    let mut grand = Vec::new();
                    let opened = scan_dir_nt(&child_u16, &mut buf, &mut lb, &mut lf, &mut grand);
                    acc_delta = acc_delta.saturating_add(lb);
                    scanned_dirs += 1;

                    if grand.is_empty() {
                        let top = frames.last_mut().unwrap();
                        top.subtotal = top.subtotal.saturating_add(lb);
                        top.sub_dirs += 1;
                        top.sub_files += lf;
                        top.accessible &= opened;
                        if opened && (child_depth <= 2 || lf >= SUBDIR_CACHE_MIN_FILES) {
                            pending_cache.push((norm_key_from_extended_u16(&child_u16), lb));
                            if pending_cache.len() >= 128 {
                                flush_subdir_cache(&shared, &mut pending_cache);
                            }
                        }
                    } else {
                        grand.reverse();
                        frames.push(LocalFrame {
                            path_u16: child_u16,
                            depth: child_depth,
                            subtotal: lb,
                            sub_dirs: 0,
                            sub_files: lf,
                            accessible: opened,
                            spilled: false,
                            children: grand,
                        });
                    }
                } else {
                    let done = frames.pop().unwrap();
                    if let Some(parent) = frames.last_mut() {
                        if done.spilled {
                            parent.spilled = true;
                        } else {
                            parent.subtotal = parent.subtotal.saturating_add(done.subtotal);
                            parent.sub_dirs += 1 + done.sub_dirs;
                            parent.sub_files += done.sub_files;
                            parent.accessible &= done.accessible;
                        }
                    }
                    if !done.spilled
                        && done.accessible
                        && done.depth > 0
                        && (done.depth <= 2
                            || done.sub_dirs >= SUBDIR_CACHE_MIN_DIRS
                            || done.sub_files >= SUBDIR_CACHE_MIN_FILES)
                    {
                        pending_cache
                            .push((norm_key_from_extended_u16(&done.path_u16), done.subtotal));
                        if pending_cache.len() >= 128 {
                            flush_subdir_cache(&shared, &mut pending_cache);
                        }
                    }
                }
            }

            flush_live_bytes(&shared, &acc, &mut acc_delta, true);
            if !acc.cancel.load(Ordering::Relaxed) {
                flush_subdir_cache(&shared, &mut pending_cache);
            }
        }

        if acc.pending.fetch_sub(1, Ordering::AcqRel) == 1
            && !acc.cancel.load(Ordering::Relaxed)
            && !acc.finished.swap(true, Ordering::AcqRel)
        {
            let total = acc.bytes.load(Ordering::Acquire);
            let accessible = acc.accessible.load(Ordering::Acquire);

            if accessible {
                if let Ok(mut cache) = shared.cache.write() {
                    if cache.len() >= MAX_CACHE_ENTRIES {
                        cache.clear();
                    }
                    cache.insert(acc.cache_key.clone(), (total, accessible));
                    shared.cache_non_empty.store(true, Ordering::Release);
                }
            }

            {
                let mut res = shared.results.lock().unwrap();
                res.push(DirSizeResult {
                    tab_id: acc.tab_id,
                    gen: acc.gen,
                    entry_idx: acc.entry_idx,
                    bytes: total,
                    accessible,
                    is_final: true,
                });
            }
            notify_ui(&shared);
        }
    }
}

// --- Raw NTFS $MFT Sequential Extent Reader & Bottom-Up Size Rollup ---

#[inline]
fn rd_u16(b: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([b[off], b[off + 1]])
}

#[inline]
fn rd_u32(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

#[inline]
fn rd_u64(b: &[u8], off: usize) -> u64 {
    u64::from_le_bytes([
        b[off],
        b[off + 1],
        b[off + 2],
        b[off + 3],
        b[off + 4],
        b[off + 5],
        b[off + 6],
        b[off + 7],
    ])
}

fn apply_usa_fixup(rec: &mut [u8], sector_size: usize) -> bool {
    if rec.len() < 48 || &rec[0..4] != b"FILE" {
        return false;
    }
    let usa_off = rd_u16(rec, 4) as usize;
    let usa_cnt = rd_u16(rec, 6) as usize;
    if usa_cnt < 2 || usa_off + usa_cnt * 2 > rec.len() {
        return false;
    }
    let usn = rd_u16(rec, usa_off);
    for i in 1..usa_cnt {
        let sec_end = i * sector_size;
        if sec_end < 2 || sec_end > rec.len() {
            return false;
        }
        let pos = sec_end - 2;
        if rd_u16(rec, pos) != usn {
            return false;
        }
        let fix_pos = usa_off + i * 2;
        rec[pos] = rec[fix_pos];
        rec[pos + 1] = rec[fix_pos + 1];
    }
    true
}

fn decode_data_runs(
    attr: &[u8],
    run_off: usize,
    bytes_per_cluster: u64,
    max_bytes: u64,
) -> Option<Vec<(u64, u64)>> {
    let mut runs = Vec::new();
    let mut p = run_off;
    let mut cur_lcn: i64 = 0;
    let mut total_bytes: u64 = 0;

    while p < attr.len() {
        let hdr = attr[p];
        if hdr == 0 {
            break;
        }
        p += 1;
        let len_sz = (hdr & 0x0F) as usize;
        let off_sz = (hdr >> 4) as usize;
        if len_sz == 0 || len_sz > 8 || off_sz == 0 || off_sz > 8 || p + len_sz + off_sz > attr.len()
        {
            return None;
        }

        let mut cluster_len: u64 = 0;
        for i in 0..len_sz {
            cluster_len |= (attr[p + i] as u64) << (i * 8);
        }
        p += len_sz;

        let mut raw: u64 = 0;
        for i in 0..off_sz {
            raw |= (attr[p + i] as u64) << (i * 8);
        }
        p += off_sz;
        let shift = (8 - off_sz) * 8;
        let lcn_delta = ((raw << shift) as i64) >> shift;
        cur_lcn = cur_lcn.checked_add(lcn_delta)?;
        if cur_lcn < 0 {
            return None;
        }

        let run_bytes = cluster_len.checked_mul(bytes_per_cluster)?;
        let disk_off = (cur_lcn as u64).checked_mul(bytes_per_cluster)?;
        runs.push((disk_off, run_bytes));
        total_bytes = total_bytes.saturating_add(run_bytes);
        if total_bytes >= max_bytes {
            break;
        }
    }

    if total_bytes < max_bytes || runs.is_empty() {
        return None;
    }
    Some(runs)
}

fn read_exact_at(handle: *mut c_void, offset: u64, buf: &mut [u8]) -> bool {
    unsafe {
        if SetFilePointerEx(handle, offset as i64, std::ptr::null_mut(), FILE_BEGIN) == 0 {
            return false;
        }
        let mut done = 0usize;
        while done < buf.len() {
            let chunk = (buf.len() - done).min(64 * 1024 * 1024) as u32;
            let mut got = 0u32;
            let ok = ReadFile(
                handle,
                buf.as_mut_ptr().add(done) as *mut c_void,
                chunk,
                &mut got,
                std::ptr::null_mut(),
            );
            if ok == 0 || got == 0 {
                return false;
            }
            done += got as usize;
        }
    }
    true
}

fn parse_mft_record0_runs(
    rec0: &[u8],
    bytes_per_cluster: u64,
    mft_valid_len: u64,
) -> Option<Vec<(u64, u64)>> {
    let mut off = rd_u16(rec0, 20) as usize;
    while off + 16 <= rec0.len() {
        let attr_type = rd_u32(rec0, off);
        if attr_type == 0xFFFF_FFFF {
            break;
        }
        let attr_len = rd_u32(rec0, off + 4) as usize;
        if attr_len < 16 || off + attr_len > rec0.len() {
            break;
        }
        if attr_type == 0x20 {
            // Fragmented $MFT with $ATTRIBUTE_LIST -> safely fall back to live walker
            return None;
        }
        if attr_type == 0x80 && rec0[off + 9] == 0 && rec0[off + 8] == 1 && attr_len >= 40 {
            let run_off = rd_u16(rec0, off + 32) as usize;
            return decode_data_runs(&rec0[off..off + attr_len], run_off, bytes_per_cluster, mft_valid_len);
        }
        off += attr_len;
    }
    None
}

fn build_volume_mft_tree(letter: char) -> Option<VolumeDirTree> {
    let t0 = Instant::now();
    let dev = format!("\\\\.\\{letter}:");
    let wide: Vec<u16> = dev.encode_utf16().chain(std::iter::once(0)).collect();
    let invalid = -1isize as *mut c_void;

    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            GENERIC_READ,
            FILE_SHARE_ALL,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_SEQUENTIAL_SCAN,
            std::ptr::null_mut(),
        )
    };
    if handle.is_null() || handle == invalid {
        return None;
    }

    let mut vdata = NtfsVolumeDataBuffer::default();
    let mut bytes_ret = 0u32;
    let ok = unsafe {
        DeviceIoControl(
            handle,
            FSCTL_GET_NTFS_VOLUME_DATA,
            std::ptr::null(),
            0,
            &mut vdata as *mut NtfsVolumeDataBuffer as *mut c_void,
            std::mem::size_of::<NtfsVolumeDataBuffer>() as u32,
            &mut bytes_ret,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        unsafe { CloseHandle(handle) };
        return None;
    }

    let sector_size = vdata.bytes_per_sector as usize;
    let cluster_size = vdata.bytes_per_cluster as u64;
    let rec_size = vdata.bytes_per_file_record_segment as usize;
    if sector_size < 512
        || !sector_size.is_power_of_two()
        || cluster_size < sector_size as u64
        || !(512..=65536).contains(&rec_size)
        || !rec_size.is_power_of_two()
        || vdata.mft_valid_data_length <= 0
        || vdata.mft_start_lcn <= 0
    {
        unsafe { CloseHandle(handle) };
        return None;
    }

    let mft_valid_len = vdata.mft_valid_data_length as u64;
    let total_records = (mft_valid_len / rec_size as u64) as usize;
    if total_records <= NTFS_ROOT_FRN || total_records > MAX_MFT_RECORDS {
        unsafe { CloseHandle(handle) };
        return None;
    }

    let rec0_read_len = rec_size.max(sector_size);
    let mut rec0_buf = vec![0u8; rec0_read_len];
    let rec0_off = (vdata.mft_start_lcn as u64).checked_mul(cluster_size)?;
    if !read_exact_at(handle, rec0_off, &mut rec0_buf) {
        unsafe { CloseHandle(handle) };
        return None;
    }
    if !apply_usa_fixup(&mut rec0_buf[..rec_size], sector_size) {
        unsafe { CloseHandle(handle) };
        return None;
    }

    let Some(runs) = parse_mft_record0_runs(&rec0_buf[..rec_size], cluster_size, mft_valid_len)
    else {
        unsafe { CloseHandle(handle) };
        return None;
    };

    // Per-FRN temporary arrays (dropped immediately after rollup)
    let mut file_sizes: Vec<u64> = vec![0; total_records];
    let mut primary_parent: Vec<u32> = vec![NO_PARENT; total_records];
    let mut frn_flags: Vec<u8> = vec![0; total_records]; // bit0=in_use, bit1=dir, bit2=reparse, bit3=dos_name, bit4=win32_name
    let mut dir_name_entries: Vec<(u32, u32, u16)> = Vec::with_capacity((total_records / 10).max(256));
    let mut raw_dir_names: Vec<u8> = Vec::with_capacity((total_records / 8).max(4096) * 14);
    let mut extra_file_parents: Vec<(u32, u32)> = Vec::new();
    let mut utf8_tmp = String::with_capacity(260);
    let mut utf16_tmp: Vec<u16> = Vec::with_capacity(260);

    struct SendHandle(*mut c_void);
    unsafe impl Send for SendHandle {}

    let chunk_align = rec_size.max(sector_size);
    let chunk_cap = ((4 * 1024 * 1024) / chunk_align).max(1) * chunk_align;
    let (data_tx, data_rx) = mpsc::sync_channel::<(Vec<u8>, usize, usize)>(1);
    let (free_tx, free_rx) = mpsc::sync_channel::<Vec<u8>>(2);
    for _ in 0..2 {
        let _ = free_tx.send(vec![0u8; chunk_cap]);
    }

    let read_ok = Arc::new(AtomicBool::new(true));
    let read_ok_r = Arc::clone(&read_ok);
    let sh = SendHandle(handle);
    let reader_handle = thread::Builder::new()
        .name(format!("fastfm-mft-io-{letter}"))
        .spawn(move || {
            let sh = sh;
            let mut cur_frn: usize = 0;
            'runs: for (run_off, run_bytes) in runs {
                let mut run_pos: u64 = 0;
                while run_pos < run_bytes && cur_frn < total_records {
                    let Ok(mut buf) = free_rx.recv() else {
                        break 'runs;
                    };
                    let rem_run = run_bytes - run_pos;
                    let rem_mft = ((total_records - cur_frn) as u64) * rec_size as u64;
                    let want = rem_run.min(rem_mft).min(chunk_cap as u64) as usize;
                    let read_len = want.div_ceil(sector_size) * sector_size;
                    let read_len = read_len.min(rem_run as usize).min(chunk_cap);
                    if read_len < rec_size {
                        break;
                    }
                    if !read_exact_at(sh.0, run_off + run_pos, &mut buf[..read_len]) {
                        read_ok_r.store(false, Ordering::Release);
                        break 'runs;
                    }
                    let recs_in_chunk = (want / rec_size).min(total_records - cur_frn);
                    let start_frn = cur_frn;
                    cur_frn += recs_in_chunk;
                    run_pos += read_len as u64;
                    if data_tx.send((buf, recs_in_chunk, start_frn)).is_err() {
                        break 'runs;
                    }
                    if cur_frn >= total_records {
                        break 'runs;
                    }
                }
            }
            unsafe { CloseHandle(sh.0) };
        })
        .ok()?;

    let mut file_count: usize = 0;

    while let Ok((mut io_buf, recs_in_chunk, start_frn)) = data_rx.recv() {
        for r in 0..recs_in_chunk {
            let frn = start_frn + r;
            let rec = &mut io_buf[r * rec_size..(r + 1) * rec_size];
                if &rec[0..4] != b"FILE" {
                    continue;
                }
                let hdr_flags = rd_u16(rec, 22);
                if (hdr_flags & 0x0001) == 0 {
                    continue;
                }
                if !apply_usa_fixup(rec, sector_size) {
                    continue;
                }

                let base_ref = (rd_u64(rec, 32) & 0x0000_FFFF_FFFF_FFFF) as usize;
                let target = if base_ref != 0 { base_ref } else { frn };
                if target >= total_records {
                    continue;
                }

                let is_base = base_ref == 0;
                if is_base {
                    frn_flags[target] |= 1;
                    if (hdr_flags & 0x0002) != 0 {
                        frn_flags[target] |= 2;
                    } else {
                        file_count += 1;
                    }
                }

                let mut off = rd_u16(rec, 20) as usize;
                while off + 16 <= rec_size {
                    let attr_type = rd_u32(rec, off);
                    if attr_type == 0xFFFF_FFFF {
                        break;
                    }
                    let attr_len = rd_u32(rec, off + 4) as usize;
                    if attr_len < 16 || off + attr_len > rec_size {
                        break;
                    }
                    let non_resident = rec[off + 8];
                    let attr_name_len = rec[off + 9];

                    if attr_type == 0x10 && non_resident == 0 && attr_len >= 24 {
                        let clen = rd_u32(rec, off + 16) as usize;
                        let coff = rd_u16(rec, off + 20) as usize;
                        if clen >= 36 && off + coff + 36 <= off + attr_len {
                            let std_attrs = rd_u32(rec, off + coff + 32);
                            if (std_attrs & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
                                frn_flags[target] |= 4;
                            }
                        }
                    } else if attr_type == 0x30 && non_resident == 0 && attr_len >= 24 {
                        let clen = rd_u32(rec, off + 16) as usize;
                        let coff = rd_u16(rec, off + 20) as usize;
                        if clen >= 66 && off + coff + clen <= off + attr_len {
                            let c = &rec[off + coff..off + coff + clen];
                            let parent_frn = (rd_u64(c, 0) & 0x0000_FFFF_FFFF_FFFF) as usize;
                            let fn_flags = rd_u32(c, 56);
                            let nchars = c[64] as usize;
                            let ns = c[65];

                            if (fn_flags & 0x1000_0000) != 0 {
                                frn_flags[target] |= 2;
                            }
                            if (fn_flags & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
                                frn_flags[target] |= 4;
                            }

                            if parent_frn < total_records {
                                let p32 = parent_frn as u32;
                                if (frn_flags[target] & 2) != 0 {
                                    // Directory: prefer Win32/POSIX (ns != 2) over DOS 8.3 (ns == 2)
                                    let has_win32 = (frn_flags[target] & 16) != 0;
                                    let accept = if ns != 2 {
                                        true
                                    } else {
                                        !has_win32 && (frn_flags[target] & 8) == 0
                                    };
                                    if accept && 66 + nchars * 2 <= clen {
                                        primary_parent[target] = p32;
                                        utf16_tmp.clear();
                                        for k in 0..nchars {
                                            utf16_tmp.push(rd_u16(c, 66 + k * 2));
                                        }
                                        utf8_tmp.clear();
                                        for ch_res in std::char::decode_utf16(utf16_tmp.iter().copied())
                                        {
                                            let ch = ch_res.unwrap_or('\u{FFFD}');
                                            for lc in ch.to_lowercase() {
                                                utf8_tmp.push(lc);
                                            }
                                        }
                                        let nb = utf8_tmp.as_bytes();
                                        if nb.len() <= u16::MAX as usize {
                                            let span_off = raw_dir_names.len() as u32;
                                            raw_dir_names.extend_from_slice(nb);
                                            dir_name_entries.push((target as u32, span_off, nb.len() as u16));
                                            if ns != 2 {
                                                frn_flags[target] |= 16;
                                            } else {
                                                frn_flags[target] |= 8;
                                            }
                                        }
                                    }
                                } else {
                                    // Regular file: track primary parent + any distinct hard-link parents
                                    if primary_parent[target] == NO_PARENT {
                                        primary_parent[target] = p32;
                                    } else if primary_parent[target] != p32 {
                                        extra_file_parents.push((target as u32, p32));
                                    }
                                }
                            }
                        }
                    } else if attr_type == 0x80 && attr_name_len == 0 {
                        if non_resident == 0 && attr_len >= 24 {
                            let sz = rd_u32(rec, off + 16) as u64;
                            if sz > file_sizes[target] {
                                file_sizes[target] = sz;
                            }
                        } else if non_resident == 1 && attr_len >= 56 {
                            let lowest_vcn = rd_u64(rec, off + 16);
                            if lowest_vcn == 0 {
                                let sz = rd_u64(rec, off + 48);
                                if sz > file_sizes[target] {
                                    file_sizes[target] = sz;
                                }
                            }
                        }
                    }

                    off += attr_len;
                }
            }

        let _ = free_tx.send(io_buf);
    }

    drop(free_tx);
    let _ = reader_handle.join();
    if !read_ok.load(Ordering::Acquire) {
        return None;
    }

    // Build dense directory table (dir_idx 0 = NTFS root FRN 5)
    let mut frn_to_dir: Vec<u32> = vec![NO_PARENT; total_records];
    let mut dir_frns: Vec<u32> = Vec::with_capacity(dir_name_entries.len().max(256));
    let mut dir_spans: Vec<(u32, u16)> = Vec::with_capacity(dir_name_entries.len().max(256));
    frn_to_dir[NTFS_ROOT_FRN] = 0;
    dir_frns.push(NTFS_ROOT_FRN as u32);
    dir_spans.push((0, 0));

    for (frn_u32, span_off, span_len) in dir_name_entries {
        let frn = frn_u32 as usize;
        if frn == NTFS_ROOT_FRN || span_len == 0 || (frn_flags[frn] & 3) != 3 {
            continue;
        }
        let existing = frn_to_dir[frn];
        if existing != NO_PARENT {
            dir_spans[existing as usize] = (span_off, span_len);
        } else {
            let idx = dir_frns.len() as u32;
            frn_to_dir[frn] = idx;
            dir_frns.push(frn_u32);
            dir_spans.push((span_off, span_len));
        }
    }

    let dir_count = dir_frns.len();
    let mut dir_bytes: Vec<u64> = vec![0; dir_count];
    let mut dir_parent: Vec<u32> = vec![NO_PARENT; dir_count];
    let mut in_degree: Vec<u32> = vec![0; dir_count];

    for (d_idx, &frn) in dir_frns.iter().enumerate().skip(1) {
        let p_frn = primary_parent[frn as usize];
        if p_frn != NO_PARENT && (p_frn as usize) < total_records {
            let p_idx = frn_to_dir[p_frn as usize];
            if p_idx != NO_PARENT && p_idx != d_idx as u32 {
                dir_parent[d_idx] = p_idx;
                in_degree[p_idx as usize] += 1;
            }
        }
    }

    // Add direct file sizes to their parent directories
    for frn in 0..total_records {
        if (frn_flags[frn] & 3) == 1 {
            let sz = file_sizes[frn];
            if sz > 0 {
                let p_frn = primary_parent[frn];
                if p_frn != NO_PARENT && (p_frn as usize) < total_records {
                    let p_idx = frn_to_dir[p_frn as usize];
                    if p_idx != NO_PARENT {
                        dir_bytes[p_idx as usize] = dir_bytes[p_idx as usize].saturating_add(sz);
                    }
                }
            }
        }
    }

    if !extra_file_parents.is_empty() {
        extra_file_parents.sort_unstable();
        extra_file_parents.dedup();
        for (f_u32, p_u32) in extra_file_parents {
            let f = f_u32 as usize;
            let p = p_u32 as usize;
            if f < total_records && p < total_records && (frn_flags[f] & 3) == 1 {
                let sz = file_sizes[f];
                if sz > 0 {
                    let p_idx = frn_to_dir[p];
                    if p_idx != NO_PARENT {
                        dir_bytes[p_idx as usize] = dir_bytes[p_idx as usize].saturating_add(sz);
                    }
                }
            }
        }
    }

    // Free per-FRN temporary arrays early to minimize peak RAM
    drop(file_sizes);
    drop(primary_parent);
    drop(frn_to_dir);

    // Zero reparse-point directories to match dirsize.rs / Explorer junction behavior
    for (d_idx, &frn) in dir_frns.iter().enumerate().skip(1) {
        if (frn_flags[frn as usize] & 4) != 0 {
            dir_bytes[d_idx] = 0;
        }
    }

    // Bottom-up topological rollup (Kahn's algorithm)
    let mut queue: VecDeque<u32> = VecDeque::with_capacity(dir_count / 2 + 16);
    for (d, &deg) in in_degree.iter().take(dir_count).enumerate() {
        if deg == 0 {
            queue.push_back(d as u32);
        }
    }
    while let Some(d) = queue.pop_front() {
        let du = d as usize;
        let p = dir_parent[du];
        if p != NO_PARENT {
            let pu = p as usize;
            if (frn_flags[dir_frns[du] as usize] & 4) == 0 {
                dir_bytes[pu] = dir_bytes[pu].saturating_add(dir_bytes[du]);
            }
            if in_degree[pu] > 0 {
                in_degree[pu] -= 1;
                if in_degree[pu] == 0 {
                    queue.push_back(p);
                }
            }
        }
    }

    drop(dir_frns);
    drop(frn_flags);
    drop(in_degree);

    // Compact into minimal resident VolumeDirTree
    let mut names: Vec<u8> = Vec::with_capacity(raw_dir_names.len().min(dir_count * 16));
    let mut nodes: Vec<DirNode> = Vec::with_capacity(dir_count);
    let mut children: Vec<(u32, u32)> = Vec::with_capacity(dir_count);

    for d_idx in 0..dir_count {
        let (raw_off, raw_len) = dir_spans[d_idx];
        let name_off = names.len() as u32;
        if d_idx > 0 && raw_len > 0 {
            let s = raw_off as usize;
            let e = s + raw_len as usize;
            names.extend_from_slice(&raw_dir_names[s..e]);
        }
        nodes.push(DirNode {
            name_off,
            name_len: if d_idx == 0 { 0 } else { raw_len },
            bytes: dir_bytes[d_idx],
        });
        let p = dir_parent[d_idx];
        if d_idx > 0 && p != NO_PARENT {
            children.push((p, d_idx as u32));
        }
    }

    children.sort_unstable_by(|&(pa, ca), &(pb, cb)| {
        pa.cmp(&pb).then_with(|| {
            let na = &nodes[ca as usize];
            let nb = &nodes[cb as usize];
            let sa = &names[na.name_off as usize..na.name_off as usize + na.name_len as usize];
            let sb = &names[nb.name_off as usize..nb.name_off as usize + nb.name_len as usize];
            sa.cmp(sb)
        })
    });
    names.shrink_to_fit();
    nodes.shrink_to_fit();
    children.shrink_to_fit();

    let tree = VolumeDirTree {
        names,
        nodes,
        children,
    };
    drop(dir_spans);
    drop(raw_dir_names);
    drop(dir_bytes);
    drop(dir_parent);
    if dir_count >= 10_000 {
        unsafe {
            let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
        }
    }
    println!(
        "[mft  ] {}:\\ size index | {:>7} dirs ({:>7} files) in {:>6.1} ms | {:.1} MB",
        letter,
        dir_count,
        file_count,
        t0.elapsed().as_secs_f64() * 1000.0,
        tree.resident_bytes() as f64 / (1024.0 * 1024.0),
    );
    Some(tree)
}

fn scan_dir_nt(
    path_u16: &[u16],
    buf: &mut [u64],
    local_bytes: &mut u64,
    local_files: &mut usize,
    children: &mut Vec<Vec<u16>>,
) -> bool {
    let invalid = -1isize as *mut c_void;
    let handle = unsafe {
        CreateFileW(
            path_u16.as_ptr(),
            FILE_LIST_DIRECTORY | SYNCHRONIZE,
            FILE_SHARE_ALL,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            std::ptr::null_mut(),
        )
    };
    if handle.is_null() || handle == invalid {
        return false;
    }

    let buf_bytes = std::mem::size_of_val(buf);
    let base_ptr = buf.as_mut_ptr() as *const u8;
    let mut iosb = IoStatusBlock {
        status: 0,
        information: 0,
    };

    loop {
        let status = unsafe {
            NtQueryDirectoryFile(
                handle,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut iosb,
                buf.as_mut_ptr() as *mut c_void,
                buf_bytes as u32,
                FILE_DIRECTORY_INFORMATION_CLASS,
                0,
                std::ptr::null(),
                0,
            )
        };

        if status == STATUS_NO_MORE_FILES || status < 0 {
            break;
        }
        let valid_bytes = iosb.information.min(buf_bytes);
        if valid_bytes < 64 {
            break;
        }

        let mut offset = 0usize;
        while offset + 64 <= valid_bytes {
            unsafe {
                let p = base_ptr.add(offset);
                let next_offset = *(p as *const u32) as usize;
                let end_of_file = *(p.add(40) as *const i64);
                let attrs = *(p.add(56) as *const u32);
                let name_bytes = *(p.add(60) as *const u32) as usize;

                if offset + 64 + name_bytes <= valid_bytes {
                    let name = std::slice::from_raw_parts(p.add(64) as *const u16, name_bytes / 2);
                    let is_dot = (name.len() == 1 && name[0] == b'.' as u16)
                        || (name.len() == 2 && name[0] == b'.' as u16 && name[1] == b'.' as u16);

                    if !is_dot {
                        if (attrs & FILE_ATTRIBUTE_DIRECTORY) != 0 {
                            if (attrs & FILE_ATTRIBUTE_REPARSE_POINT) == 0 {
                                children.push(join_child_u16(path_u16, name));
                            }
                        } else {
                            *local_files += 1;
                            if end_of_file > 0 {
                                *local_bytes = local_bytes.saturating_add(end_of_file as u64);
                            }
                        }
                    }
                }

                if next_offset == 0 || offset + next_offset > valid_bytes {
                    break;
                }
                offset += next_offset;
            }
        }
    }

    unsafe {
        CloseHandle(handle);
    }
    true
}

fn drive_letter_of(path: &Path) -> Option<char> {
    let raw = path.to_string_lossy();
    let s = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    let b = s.as_bytes();
    if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
        Some((b[0] as char).to_ascii_uppercase())
    } else {
        None
    }
}

fn norm_key(path: &Path) -> String {
    path.to_string_lossy()
        .trim_end_matches(['\\', '/'])
        .to_ascii_lowercase()
}

fn build_extended_u16(path: &Path) -> Vec<u16> {
    let s = path.to_string_lossy();
    let trimmed = if s.len() > 3 && (s.ends_with('\\') || s.ends_with('/')) {
        s.trim_end_matches(['\\', '/'])
    } else {
        s.as_ref()
    };
    let prefixed = if trimmed.starts_with(r"\\?\") || trimmed.starts_with(r"\\.\") {
        trimmed.to_string()
    } else if let Some(rest) = trimmed.strip_prefix(r"\\") {
        format!(r"\\?\UNC\{rest}")
    } else {
        format!(r"\\?\{trimmed}")
    };
    prefixed.encode_utf16().chain(std::iter::once(0)).collect()
}

fn join_child_u16(parent_z: &[u16], child: &[u16]) -> Vec<u16> {
    let base_len = parent_z.len().saturating_sub(1);
    let base = &parent_z[..base_len];
    let needs_sep = base.last().copied() != Some(b'\\' as u16);
    let mut out = Vec::with_capacity(base_len + usize::from(needs_sep) + child.len() + 1);
    out.extend_from_slice(base);
    if needs_sep {
        out.push(b'\\' as u16);
    }
    out.extend_from_slice(child);
    out.push(0);
    out
}

pub fn measure_dir_sync(root: &Path) -> (u64, usize, usize, bool) {
    let mut buf = vec![0u64; 8192];
    let mut stack = vec![build_extended_u16(root)];
    let mut total_bytes = 0u64;
    let mut total_files = 0usize;
    let mut total_dirs = 0usize;
    let mut root_ok = false;
    let mut first = true;

    while let Some(dir) = stack.pop() {
        let mut children = Vec::new();
        let ok = scan_dir_nt(&dir, &mut buf, &mut total_bytes, &mut total_files, &mut children);
        if first {
            root_ok = ok;
            first = false;
        }
        total_dirs += children.len();
        stack.extend(children);
    }
    (total_bytes, total_files, total_dirs, root_ok)
}

pub fn measure_dir_parallel(root: &Path) -> (u64, usize, usize, usize) {
    let threads = thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .clamp(4, 8);

    let queue = Arc::new((Mutex::new(vec![build_extended_u16(root)]), Condvar::new()));
    let pending = Arc::new(AtomicUsize::new(1));
    let bytes = Arc::new(AtomicU64::new(0));
    let files = Arc::new(AtomicUsize::new(0));
    let dirs = Arc::new(AtomicUsize::new(0));

    let mut handles = Vec::with_capacity(threads);
    for _ in 0..threads {
        let q = Arc::clone(&queue);
        let p = Arc::clone(&pending);
        let b = Arc::clone(&bytes);
        let f = Arc::clone(&files);
        let d = Arc::clone(&dirs);
        handles.push(thread::spawn(move || {
            let mut buf = vec![0u64; 8192];
            loop {
                let task = {
                    let (lock, cvar) = &*q;
                    let mut guard = lock.lock().unwrap();
                    loop {
                        if let Some(item) = guard.pop() {
                            break Some(item);
                        }
                        if p.load(Ordering::Acquire) == 0 {
                            break None;
                        }
                        guard = cvar.wait(guard).unwrap();
                    }
                };
                let Some(path) = task else { break };

                let mut lb = 0u64;
                let mut lf = 0usize;
                let mut children = Vec::new();
                scan_dir_nt(&path, &mut buf, &mut lb, &mut lf, &mut children);
                if lb > 0 {
                    b.fetch_add(lb, Ordering::Relaxed);
                }
                if lf > 0 {
                    f.fetch_add(lf, Ordering::Relaxed);
                }
                if !children.is_empty() {
                    d.fetch_add(children.len(), Ordering::Relaxed);
                    p.fetch_add(children.len(), Ordering::AcqRel);
                    let (lock, cvar) = &*q;
                    lock.lock().unwrap().extend(children);
                    cvar.notify_all();
                }
                if p.fetch_sub(1, Ordering::AcqRel) == 1 {
                    let (_, cvar) = &*q;
                    cvar.notify_all();
                }
            }
        }));
    }

    for h in handles {
        let _ = h.join();
    }

    (
        bytes.load(Ordering::Acquire),
        files.load(Ordering::Acquire),
        dirs.load(Ordering::Acquire),
        threads,
    )
}

#[inline]
fn is_same_or_under(child: &str, parent: &str) -> bool {
    if child == parent {
        return true;
    }
    child.len() > parent.len()
        && child.starts_with(parent)
        && child.as_bytes()[parent.len()] == b'\\'
}

fn key_affected_by_scope(key: &str, scope: &str) -> bool {
    is_same_or_under(key, scope) || is_same_or_under(scope, key)
}

pub fn run_scoped_cache_self_test() -> (bool, String) {
    let mut cache: HashMap<String, (u64, bool)> = HashMap::new();
    for p in [
        r"C:\",
        r"C:\Users",
        r"C:\Windows",
        r"D:\",
        r"D:\Games",
        r"D:\Games\MW4",
        r"D:\Games\MW4\pak",
        r"D:\GamesBackup",
        r"D:\Zomboid",
        r"E:\Steam",
        r"G:\RimWorld",
    ] {
        cache.insert(norm_key(Path::new(p)), (1024, true));
    }

    let scope_mw4 = norm_key(Path::new(r"D:\Games\MW4"));
    let before1 = cache.len();
    cache.retain(|k, _| !key_affected_by_scope(k, &scope_mw4));
    let ev1 = before1 - cache.len();

    let scope_ok = ev1 == 4
        && !cache.contains_key("d:\\games\\mw4")
        && !cache.contains_key("d:\\games\\mw4\\pak")
        && !cache.contains_key("d:\\games")
        && !cache.contains_key("d:")
        && cache.contains_key("d:\\gamesbackup")
        && cache.contains_key("d:\\zomboid")
        && cache.contains_key("c:\\users");

    let target_root = norm_key(Path::new(r"C:\"));
    let before2 = cache.len();
    cache.retain(|k, _| !is_same_or_under(&target_root, k));
    let ev2 = before2 - cache.len();
    let root_ok = ev2 == 1 && !cache.contains_key("c:") && cache.contains_key("c:\\users");

    let detail = format!(
        "scope_evicted={ev1}/4 (ok={scope_ok}) | root_evicted={ev2}/1 (ok={root_ok}) | kept={}",
        cache.len()
    );
    (scope_ok && root_ok, detail)
}

#[cfg(test)]
mod dirsize_key_tests {
    use super::*;

    #[test]
    fn test_norm_key_matches_extended_u16() {
        for sample in [r"C:\", r"C:\Users\mahan\fastfm", r"\\server\share\folder"] {
            let p = Path::new(sample);
            let ext = build_extended_u16(p);
            assert_eq!(norm_key_from_extended_u16(&ext), norm_key(p));
        }
    }
}

