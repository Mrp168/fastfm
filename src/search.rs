use crate::icons::ext_key_from_name_str;
use crate::model::{DirListing, FILE_ATTRIBUTE_DIRECTORY};
use crate::scanner::{ScanOutcome, Scanner};
use std::collections::{HashMap, VecDeque};
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::HWND;

pub const WM_APP_SEARCH_UPDATE: u32 = 0x8000 + 5;

const INVALID_HANDLE_VALUE: *mut c_void = -1isize as *mut c_void;
const GENERIC_READ: u32 = 0x8000_0000;
const FILE_SHARE_RW: u32 = 0x0000_0001 | 0x0000_0002;
const FILE_SHARE_ALL: u32 = 0x0000_0007;
const OPEN_EXISTING: u32 = 3;
const PAGE_READONLY: u32 = 0x02;
const FILE_MAP_READ: u32 = 0x0004;
const MMAP_MAGIC: &[u8; 8] = b"FFMMFT01";
const FILE_FLAG_OVERLAPPED: u32 = 0x4000_0000;
const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
const DRIVE_FIXED: u32 = 3;
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;

const FSCTL_ENUM_USN_DATA: u32 = 0x0009_00B3;
const FSCTL_READ_USN_JOURNAL: u32 = 0x0009_00BB;
const FSCTL_QUERY_USN_JOURNAL: u32 = 0x0009_00F4;

const USN_REASON_FILE_CREATE: u32 = 0x0000_0100;
const USN_REASON_FILE_DELETE: u32 = 0x0000_0200;
const USN_REASON_RENAME_NEW_NAME: u32 = 0x0000_2000;
const USN_WATCH_MASK: u32 =
    USN_REASON_FILE_CREATE | USN_REASON_FILE_DELETE | USN_REASON_RENAME_NEW_NAME;

const ERROR_ACCESS_DENIED: u32 = 5;
const ERROR_HANDLE_EOF: u32 = 38;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_OPERATION_ABORTED: u32 = 995;
const ERROR_IO_PENDING: u32 = 997;
const ERROR_JOURNAL_DELETE_IN_PROGRESS: u32 = 1178;
const ERROR_JOURNAL_NOT_ACTIVE: u32 = 1179;
const ERROR_JOURNAL_ENTRY_DELETED: u32 = 1181;
const WAIT_OBJECT_0: u32 = 0;
const INFINITE: u32 = 0xFFFF_FFFF;

const ROOT_PARENT: u32 = u32::MAX;
const DEAD_PARENT: u32 = u32::MAX - 1;
const EMPTY_SLOT: u32 = u32::MAX;
const FRN_MASK: u64 = 0x0000_FFFF_FFFF_FFFF;
const NTFS_ROOT_FRN: u64 = 5;
const MAX_HITS: usize = 300;
const MAX_DENSE_FRN: usize = 4_000_000;

#[repr(C)]
struct MftEnumDataV0 {
    start_file_reference_number: u64,
    low_usn: i64,
    high_usn: i64,
}

#[repr(C)]
#[derive(Default)]
struct UsnJournalDataV0 {
    usn_journal_id: u64,
    first_usn: i64,
    next_usn: i64,
    lowest_valid_usn: i64,
    max_usn: i64,
    maximum_size: u64,
    allocation_delta: u64,
}

#[repr(C)]
struct ReadUsnJournalDataV0 {
    start_usn: i64,
    reason_mask: u32,
    return_only_on_close: u32,
    timeout: u64,
    bytes_to_wait_for: u64,
    usn_journal_id: u64,
}

#[repr(C)]
struct Overlapped {
    internal: usize,
    internal_high: usize,
    offset: u32,
    offset_high: u32,
    h_event: *mut c_void,
}

#[repr(C)]
#[derive(Default)]
struct ByHandleFileInformation {
    dw_file_attributes: u32,
    ft_creation_time: [u32; 2],
    ft_last_access_time: [u32; 2],
    ft_last_write_time: [u32; 2],
    dw_volume_serial_number: u32,
    n_file_size_high: u32,
    n_file_size_low: u32,
    n_number_of_links: u32,
    n_file_index_high: u32,
    n_file_index_low: u32,
}

#[repr(C)]
struct UsnRecordV2 {
    record_length: u32,
    major_version: u16,
    minor_version: u16,
    file_reference_number: u64,
    parent_file_reference_number: u64,
    usn: i64,
    time_stamp: i64,
    reason: u32,
    source_info: u32,
    security_id: u32,
    file_attributes: u32,
    file_name_length: u16,
    file_name_offset: u16,
}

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
    fn CreateFileW(
        lpFileName: *const u16,
        dwDesiredAccess: u32,
        dwShareMode: u32,
        lpSecurityAttributes: *const c_void,
        dwCreationDisposition: u32,
        dwFlagsAndAttributes: u32,
        hTemplateFile: *mut c_void,
    ) -> *mut c_void;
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
    fn GetOverlappedResult(
        hFile: *mut c_void,
        lpOverlapped: *mut crate::watcher::Overlapped,
        lpNumberOfBytesTransferred: *mut u32,
        bWait: i32,
    ) -> i32;
    fn CancelIoEx(hFile: *mut c_void, lpOverlapped: *const crate::watcher::Overlapped) -> i32;
    fn GetFileInformationByHandle(
        hFile: *mut c_void,
        lpFileInformation: *mut ByHandleFileInformation,
    ) -> i32;
    fn CreateFileMappingW(
        hFile: *mut c_void,
        lpFileMappingAttributes: *const c_void,
        flProtect: u32,
        dwMaximumSizeHigh: u32,
        dwMaximumSizeLow: u32,
        lpName: *const u16,
    ) -> *mut c_void;
    fn MapViewOfFile(
        hFileMappingObject: *mut c_void,
        dwDesiredAccess: u32,
        dwFileOffsetHigh: u32,
        dwFileOffsetLow: u32,
        dwNumberOfBytesToMap: usize,
    ) -> *mut c_void;
    fn UnmapViewOfFile(lpBaseAddress: *const c_void) -> i32;
    fn CloseHandle(hObject: *mut c_void) -> i32;
    fn GetLastError() -> u32;
}

#[link(name = "user32")]
#[allow(non_snake_case)]
extern "system" {
    fn PostMessageW(hwnd: *mut c_void, msg: u32, wparam: usize, lparam: isize) -> i32;
}

#[derive(Clone)]
pub struct SearchHit {
    pub name: String,
    pub name_utf16: Vec<u16>,
    pub dir: PathBuf,
    pub dir_utf16: Vec<u16>,
    pub full_path: PathBuf,
    pub is_dir: bool,
    pub ext_key: [u8; 8],
}

#[derive(Default)]
pub struct SearchUpdate {
    pub indexing: bool,
    pub index_ready: bool,
    #[allow(dead_code)]
    pub is_mft: bool,
    pub total_indexed: usize,
    pub index_ms: f64,
    pub mode_label: String,
    pub query_gen: u64,
    pub query_ms: f64,
    pub total_matches: usize,
    pub hits: Vec<SearchHit>,
}

// Compact 12-byte entry: bit 0 of is_dir = directory flag, bits 1..=2 = path tier (0..=3)
#[repr(C)]
#[derive(Clone, Copy)]
struct IndexEntry {
    parent_idx: u32,
    name_off: u32,
    name_len: u16,
    vol_idx: u8,
    is_dir: u8,
}

impl IndexEntry {
    #[inline(always)]
    fn is_directory(self) -> bool {
        (self.is_dir & 1) != 0
    }
    #[inline(always)]
    fn path_tier(self) -> u8 {
        (self.is_dir >> 1) & 3
    }
    #[inline(always)]
    fn set_path_tier(&mut self, tier: u8) {
        self.is_dir = (self.is_dir & 1) | ((tier & 3) << 1);
    }
}

struct MmapBacking {
    file: *mut c_void,
    mapping: *mut c_void,
    base: *const u8,
    entries_off: usize,
    entries_len: usize,
    masks_off: usize,
    names_off: usize,
    names_len: usize,
}

unsafe impl Send for MmapBacking {}
unsafe impl Sync for MmapBacking {}

impl Drop for MmapBacking {
    fn drop(&mut self) {
        unsafe {
            if !self.base.is_null() {
                UnmapViewOfFile(self.base as *const c_void);
            }
            if !self.mapping.is_null() {
                CloseHandle(self.mapping);
            }
            if !self.file.is_null() && self.file != INVALID_HANDLE_VALUE {
                CloseHandle(self.file);
            }
        }
    }
}

impl MmapBacking {
    #[inline(always)]
    fn entries(&self) -> &[IndexEntry] {
        unsafe {
            std::slice::from_raw_parts(
                self.base.add(self.entries_off) as *const IndexEntry,
                self.entries_len,
            )
        }
    }
    #[inline(always)]
    fn masks(&self) -> &[u32] {
        unsafe {
            std::slice::from_raw_parts(
                self.base.add(self.masks_off) as *const u32,
                self.entries_len,
            )
        }
    }
    #[inline(always)]
    fn names(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.base.add(self.names_off), self.names_len) }
    }

    fn write_and_map(
        entries: &[IndexEntry],
        masks: &[u32],
        names: &[u8],
    ) -> Option<Self> {
        use std::io::Write;
        let dir = if crate::config::AppConfig::is_portable() {
            std::env::temp_dir()
        } else {
            std::env::var_os("LOCALAPPDATA")
                .map(PathBuf::from)
                .unwrap_or_else(std::env::temp_dir)
                .join("fastfm")
        };
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join(format!("mft_v1_{}.idx", std::process::id()));

        let align8 = |x: usize| (x + 7) & !7;
        let entries_bytes = entries.len() * std::mem::size_of::<IndexEntry>();
        let masks_bytes = masks.len() * std::mem::size_of::<u32>();
        let names_bytes = names.len();

        let entries_off = 40usize;
        let masks_off = align8(entries_off + entries_bytes);
        let names_off = align8(masks_off + masks_bytes);
        let total_size = align8(names_off + names_bytes);
        if total_size == 0 {
            return None;
        }

        {
            let f = std::fs::File::create(&path).ok()?;
            let mut w = std::io::BufWriter::with_capacity(512 * 1024, f);
            w.write_all(MMAP_MAGIC).ok()?;
            w.write_all(&(entries.len() as u32).to_le_bytes()).ok()?;
            w.write_all(&(names.len() as u32).to_le_bytes()).ok()?;
            w.write_all(&(entries_off as u64).to_le_bytes()).ok()?;
            w.write_all(&(masks_off as u64).to_le_bytes()).ok()?;
            w.write_all(&(names_off as u64).to_le_bytes()).ok()?;
            let e_raw = unsafe {
                std::slice::from_raw_parts(entries.as_ptr() as *const u8, entries_bytes)
            };
            w.write_all(e_raw).ok()?;
            let pad1 = masks_off - (entries_off + entries_bytes);
            if pad1 > 0 {
                w.write_all(&[0u8; 8][..pad1]).ok()?;
            }
            let m_raw = unsafe {
                std::slice::from_raw_parts(masks.as_ptr() as *const u8, masks_bytes)
            };
            w.write_all(m_raw).ok()?;
            let pad2 = names_off - (masks_off + masks_bytes);
            if pad2 > 0 {
                w.write_all(&[0u8; 8][..pad2]).ok()?;
            }
            w.write_all(names).ok()?;
            let pad3 = total_size - (names_off + names_bytes);
            if pad3 > 0 {
                w.write_all(&[0u8; 8][..pad3]).ok()?;
            }
            w.flush().ok()?;
        }

        let wide: Vec<u16> = path
            .to_string_lossy()
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        unsafe {
            // FILE_FLAG_DELETE_ON_CLOSE = 0x0400_0000 cleans up automatically when dropped/exited
            let file = CreateFileW(
                wide.as_ptr(),
                GENERIC_READ,
                FILE_SHARE_ALL,
                std::ptr::null(),
                OPEN_EXISTING,
                0x0400_0000,
                std::ptr::null_mut(),
            );
            if file == INVALID_HANDLE_VALUE {
                let _ = std::fs::remove_file(&path);
                return None;
            }
            let mapping = CreateFileMappingW(
                file,
                std::ptr::null(),
                PAGE_READONLY,
                0,
                0,
                std::ptr::null(),
            );
            if mapping.is_null() {
                CloseHandle(file);
                return None;
            }
            let base = MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, 0) as *const u8;
            if base.is_null() {
                CloseHandle(mapping);
                CloseHandle(file);
                return None;
            }
            Some(Self {
                file,
                mapping,
                base,
                entries_off,
                entries_len: entries.len(),
                masks_off,
                names_off,
                names_len: names.len(),
            })
        }
    }
}

fn classify_segment_tier(seg: &[u8]) -> Option<u8> {
    if seg.eq_ignore_ascii_case(b"windows")
        || seg.eq_ignore_ascii_case(b"windowsapps")
        || seg.eq_ignore_ascii_case(b"winsxs")
        || seg.eq_ignore_ascii_case(b"node_modules")
        || seg.eq_ignore_ascii_case(b".git")
        || seg.eq_ignore_ascii_case(b"servicing")
        || seg.eq_ignore_ascii_case(b"$recycle.bin")
        || seg.eq_ignore_ascii_case(b"system volume information")
        || seg.eq_ignore_ascii_case(b"assembly")
        || seg.eq_ignore_ascii_case(b"installer")
        || seg.eq_ignore_ascii_case(b"package cache")
        || seg.eq_ignore_ascii_case(b"prefetch")
        || seg.eq_ignore_ascii_case(b"temp")
        || seg.eq_ignore_ascii_case(b"tmp")
        || seg.eq_ignore_ascii_case(b"cache")
        || seg.eq_ignore_ascii_case(b"code cache")
        || seg.eq_ignore_ascii_case(b"gpucache")
        || seg.eq_ignore_ascii_case(b"dxcache")
    {
        return Some(3);
    }
    if seg.eq_ignore_ascii_case(b"appdata")
        || seg.eq_ignore_ascii_case(b"programdata")
        || seg.eq_ignore_ascii_case(b"program files")
        || seg.eq_ignore_ascii_case(b"program files (x86)")
        || seg.eq_ignore_ascii_case(b".cargo")
        || seg.eq_ignore_ascii_case(b".rustup")
        || seg.eq_ignore_ascii_case(b".npm")
        || seg.eq_ignore_ascii_case(b".nuget")
    {
        return Some(2);
    }
    if seg.eq_ignore_ascii_case(b"users") {
        return Some(0);
    }
    None
}

fn assign_path_tiers(entries: &mut [IndexEntry], names: &[u8], vols: &[String]) {
    let n = entries.len();
    let mut tiers = vec![u8::MAX; n];
    let mut chain: Vec<usize> = Vec::with_capacity(32);
    for i in 0..n {
        if tiers[i] != u8::MAX {
            continue;
        }
        chain.clear();
        let mut cur = i;
        let base_tier;
        loop {
            if tiers[cur] != u8::MAX {
                base_tier = tiers[cur];
                break;
            }
            if chain.len() >= 64 {
                base_tier = 2;
                break;
            }
            chain.push(cur);
            let p = entries[cur].parent_idx;
            if p == ROOT_PARENT {
                let is_c = vols
                    .get(entries[cur].vol_idx as usize)
                    .map(|v| v.as_bytes().first().copied().map(|b| b.to_ascii_uppercase()) == Some(b'C'))
                    .unwrap_or(false);
                base_tier = if is_c { 1 } else { 0 };
                break;
            }
            if p == DEAD_PARENT || (p as usize) >= n {
                base_tier = 3;
                break;
            }
            cur = p as usize;
        }
        let mut t = base_tier;
        for &node in chain.iter().rev() {
            let e = entries[node];
            let s = e.name_off as usize;
            let nb = &names[s..s + e.name_len as usize];
            if let Some(seg_t) = classify_segment_tier(nb) {
                if seg_t >= 2 {
                    t = t.max(seg_t);
                } else if t < 2 {
                    t = seg_t;
                }
            }
            tiers[node] = t;
            entries[node].set_path_tier(t);
        }
    }
}

// Paged O(1) FRN -> entry_idx map: 256-slot (1 KB) demand-allocated pages skip MFT holes
const FRN_PAGE_SHIFT: usize = 8;
const FRN_PAGE_SIZE: usize = 1 << FRN_PAGE_SHIFT;
const FRN_PAGE_MASK: usize = FRN_PAGE_SIZE - 1;

#[derive(Default)]
struct FrnTable {
    pages: Vec<Option<Box<[u32; FRN_PAGE_SIZE]>>>,
    overflow: HashMap<u64, u32>,
    max_dense: usize,
}

impl FrnTable {
    fn build(entry_frns: &[u64], max_frn: u64) -> Self {
        if entry_frns.is_empty() {
            return Self::default();
        }
        // Page-aligned ceiling so f < max_dense maps cleanly to pages without straddling overflow
        let raw_cap = (max_frn as usize)
            .saturating_add(65_536)
            .min(MAX_DENSE_FRN);
        let cap = (raw_cap & !FRN_PAGE_MASK).max(FRN_PAGE_SIZE);
        let init_pages = (((max_frn as usize).min(cap - 1)) >> FRN_PAGE_SHIFT) + 1;
        let mut t = Self {
            pages: (0..init_pages).map(|_| None).collect(),
            overflow: HashMap::new(),
            max_dense: cap,
        };
        for (i, &frn) in entry_frns.iter().enumerate() {
            t.insert(frn, i as u32);
        }
        if !t.overflow.is_empty() {
            t.overflow.shrink_to_fit();
        }
        t
    }

    #[inline(always)]
    fn get(&self, frn: u64) -> Option<u32> {
        let f = frn as usize;
        if f < self.max_dense {
            let pi = f >> FRN_PAGE_SHIFT;
            if pi < self.pages.len() {
                if let Some(ref page) = unsafe { self.pages.get_unchecked(pi) } {
                    let v = unsafe { *page.get_unchecked(f & FRN_PAGE_MASK) };
                    if v != EMPTY_SLOT {
                        return Some(v);
                    }
                }
            }
            None
        } else {
            self.overflow.get(&frn).copied()
        }
    }

    fn insert(&mut self, frn: u64, idx: u32) {
        let f = frn as usize;
        if f < self.max_dense {
            let pi = f >> FRN_PAGE_SHIFT;
            if pi >= self.pages.len() {
                self.pages.resize_with(pi + 1, || None);
            }
            let page = self.pages[pi]
                .get_or_insert_with(|| Box::new([EMPTY_SLOT; FRN_PAGE_SIZE]));
            page[f & FRN_PAGE_MASK] = idx;
        } else {
            self.overflow.insert(frn, idx);
        }
    }

    fn remove(&mut self, frn: u64) -> Option<u32> {
        let f = frn as usize;
        if f < self.max_dense {
            let pi = f >> FRN_PAGE_SHIFT;
            if pi < self.pages.len() {
                if let Some(ref mut page) = self.pages[pi] {
                    let slot = &mut page[f & FRN_PAGE_MASK];
                    if *slot != EMPTY_SLOT {
                        let prev = *slot;
                        *slot = EMPTY_SLOT;
                        return Some(prev);
                    }
                }
            }
            None
        } else {
            self.overflow.remove(&frn)
        }
    }

    fn offset_indices(&mut self, delta: u32) {
        if delta == 0 {
            return;
        }
        for page in self.pages.iter_mut().flatten() {
            for slot in page.iter_mut() {
                if *slot != EMPTY_SLOT {
                    *slot += delta;
                }
            }
        }
        for v in self.overflow.values_mut() {
            *v += delta;
        }
    }

    fn mem_bytes(&self) -> usize {
        let dir_b = self.pages.capacity() * std::mem::size_of::<Option<Box<[u32; FRN_PAGE_SIZE]>>>();
        let active_pages = self.pages.iter().filter(|p| p.is_some()).count();
        let page_b = active_pages * FRN_PAGE_SIZE * std::mem::size_of::<u32>();
        let ov_b = self.overflow.capacity() * 16;
        dir_b + page_b + ov_b
    }
}

#[derive(Clone, Copy)]
struct UsnVolumeSeed {
    vol_idx: u8,
    letter: char,
    journal_id: u64,
    next_usn: i64,
}

enum UsnEvent {
    Upsert {
        frn: u64,
        parent_frn: u64,
        name: String,
        is_dir: bool,
    },
    Delete {
        frn: u64,
    },
}

struct StopSignal {
    event: usize,
    stopped: AtomicBool,
}

impl StopSignal {
    fn new() -> Option<Arc<Self>> {
        let ev = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
        if ev.is_null() {
            return None;
        }
        Some(Arc::new(Self {
            event: ev as usize,
            stopped: AtomicBool::new(false),
        }))
    }

    fn trigger(&self) {
        self.stopped.store(true, Ordering::Release);
        unsafe {
            SetEvent(self.event as *mut c_void);
        }
    }

    #[inline]
    fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::Acquire)
    }

    #[inline]
    fn handle(&self) -> *mut c_void {
        self.event as *mut c_void
    }
}

impl Drop for StopSignal {
    fn drop(&mut self) {
        if self.event != 0 {
            unsafe {
                CloseHandle(self.event as *mut c_void);
            }
        }
    }
}

struct UsnWatchGuard {
    signal: Arc<StopSignal>,
}

impl Drop for UsnWatchGuard {
    fn drop(&mut self) {
        self.signal.trigger();
    }
}

struct SearchIndex {
    volumes: Vec<String>,
    mmap: Option<MmapBacking>,
    base_dead: Vec<u64>,
    names: Vec<u8>,
    entries: Vec<IndexEntry>,
    name_masks: Vec<u32>,
    frn_tables: Vec<FrnTable>,
    live_count: usize,
    usn_seeds: Vec<UsnVolumeSeed>,
    usn_applied: u64,
    is_mft: bool,
    mode_label: String,
    index_ms: f64,
}

impl SearchIndex {
    #[inline(always)]
    fn base_len(&self) -> usize {
        self.mmap.as_ref().map(|m| m.entries_len).unwrap_or(0)
    }

    #[inline(always)]
    fn total_len(&self) -> usize {
        self.base_len() + self.entries.len()
    }

    #[inline(always)]
    fn is_base_dead(&self, i: usize) -> bool {
        let w = i >> 6;
        w < self.base_dead.len() && ((unsafe { *self.base_dead.get_unchecked(w) } >> (i & 63)) & 1) != 0
    }

    #[inline(always)]
    fn mark_base_dead(&mut self, i: usize) {
        let w = i >> 6;
        if w < self.base_dead.len() {
            self.base_dead[w] |= 1u64 << (i & 63);
        }
    }

    #[inline(always)]
    fn entry_and_name(&self, idx: usize) -> Option<(IndexEntry, &[u8])> {
        let bl = self.base_len();
        if idx < bl {
            if self.is_base_dead(idx) {
                return None;
            }
            let m = self.mmap.as_ref()?;
            let e = unsafe { *m.entries().get_unchecked(idx) };
            let s = e.name_off as usize;
            let nb = unsafe { m.names().get_unchecked(s..s + e.name_len as usize) };
            Some((e, nb))
        } else {
            let di = idx - bl;
            if di >= self.entries.len() {
                return None;
            }
            let e = unsafe { *self.entries.get_unchecked(di) };
            let s = e.name_off as usize;
            let nb = unsafe { self.names.get_unchecked(s..s + e.name_len as usize) };
            Some((e, nb))
        }
    }

    fn mem_bytes(&self) -> usize {
        self.base_dead.capacity() * std::mem::size_of::<u64>()
            + self.names.capacity()
            + self.entries.capacity() * std::mem::size_of::<IndexEntry>()
            + self.name_masks.capacity() * std::mem::size_of::<u32>()
            + self.frn_tables.iter().map(|t| t.mem_bytes()).sum::<usize>()
    }

    fn reconstruct_dir(&self, mut parent_idx: u32, vol_idx: u8) -> Option<PathBuf> {
        let mut parts: Vec<&str> = Vec::with_capacity(8);
        let mut depth = 0usize;
        let total = self.total_len();
        while parent_idx != ROOT_PARENT {
            if parent_idx == DEAD_PARENT || (parent_idx as usize) >= total || depth > 64 {
                return None;
            }
            let (pe, nb) = self.entry_and_name(parent_idx as usize)?;
            parts.push(unsafe { std::str::from_utf8_unchecked(nb) });
            parent_idx = pe.parent_idx;
            depth += 1;
        }
        let vol = self.volumes.get(vol_idx as usize)?;
        let mut out = String::with_capacity(vol.len() + parts.len() * 16);
        out.push_str(vol);
        for (i, part) in parts.iter().rev().enumerate() {
            if i > 0 {
                out.push('\\');
            }
            out.push_str(part);
        }
        Some(PathBuf::from(out))
    }

    fn apply_usn_events(&mut self, vol_idx: u8, events: &[UsnEvent]) -> usize {
        let vi = vol_idx as usize;
        if vi >= self.frn_tables.len() {
            return 0;
        }
        let bl = self.base_len();
        let mut mutated = 0usize;

        for ev in events {
            match ev {
                UsnEvent::Delete { frn } => {
                    if let Some(idx) = self.frn_tables[vi].remove(*frn) {
                        let i = idx as usize;
                        if i < bl {
                            if !self.is_base_dead(i) {
                                self.mark_base_dead(i);
                                self.live_count = self.live_count.saturating_sub(1);
                                mutated += 1;
                            }
                        } else {
                            let di = i - bl;
                            if di < self.entries.len() && self.entries[di].parent_idx != DEAD_PARENT {
                                self.entries[di].parent_idx = DEAD_PARENT;
                                self.live_count = self.live_count.saturating_sub(1);
                                mutated += 1;
                            }
                        }
                    }
                }
                UsnEvent::Upsert {
                    frn,
                    parent_frn,
                    name,
                    is_dir,
                } => {
                    let nb = name.as_bytes();
                    if nb.is_empty()
                        || nb.len() > u16::MAX as usize
                        || self.names.len() + nb.len() >= u32::MAX as usize
                    {
                        continue;
                    }
                    let parent_idx = if *parent_frn == NTFS_ROOT_FRN {
                        ROOT_PARENT
                    } else {
                        self.frn_tables[vi].get(*parent_frn).unwrap_or(DEAD_PARENT)
                    };

                    if let Some(idx) = self.frn_tables[vi].get(*frn) {
                        let i = idx as usize;
                        if i < bl {
                            let Some((old_e, old_nb)) = self.entry_and_name(i) else {
                                continue;
                            };
                            if old_nb == nb
                                && old_e.parent_idx == parent_idx
                                && old_e.is_directory() == *is_dir
                            {
                                continue;
                            }
                            let was_live = old_e.parent_idx != DEAD_PARENT;
                            let now_live = parent_idx != DEAD_PARENT;
                            self.mark_base_dead(i);
                            let new_idx = (bl + self.entries.len()) as u32;
                            let off = self.names.len() as u32;
                            self.names.extend_from_slice(nb);
                            let mut ne = IndexEntry {
                                parent_idx,
                                name_off: off,
                                name_len: nb.len() as u16,
                                vol_idx,
                                is_dir: u8::from(*is_dir),
                            };
                            ne.set_path_tier(old_e.path_tier());
                            self.entries.push(ne);
                            self.name_masks.push(ascii_mask(nb));
                            self.frn_tables[vi].insert(*frn, new_idx);
                            if !was_live && now_live {
                                self.live_count += 1;
                            } else if was_live && !now_live {
                                self.live_count = self.live_count.saturating_sub(1);
                            }
                            mutated += 1;
                        } else {
                            let di = i - bl;
                            if di < self.entries.len() {
                                let old_e = self.entries[di];
                                let was_live = old_e.parent_idx != DEAD_PARENT;
                                let now_live = parent_idx != DEAD_PARENT;
                                let s = old_e.name_off as usize;
                                let old_nb = &self.names[s..s + old_e.name_len as usize];
                                let name_changed = old_nb != nb;

                                if !name_changed
                                    && old_e.parent_idx == parent_idx
                                    && old_e.is_directory() == *is_dir
                                {
                                    continue;
                                }

                                if name_changed {
                                    let new_off = self.names.len() as u32;
                                    self.names.extend_from_slice(nb);
                                    self.entries[di].name_off = new_off;
                                    self.entries[di].name_len = nb.len() as u16;
                                    self.name_masks[di] = ascii_mask(nb);
                                }
                                self.entries[di].parent_idx = parent_idx;
                                let tier = old_e.path_tier();
                                self.entries[di].is_dir = u8::from(*is_dir);
                                self.entries[di].set_path_tier(tier);

                                if !was_live && now_live {
                                    self.live_count += 1;
                                } else if was_live && !now_live {
                                    self.live_count = self.live_count.saturating_sub(1);
                                }
                                mutated += 1;
                            }
                        }
                    } else {
                        let idx = (bl + self.entries.len()) as u32;
                        let off = self.names.len() as u32;
                        self.names.extend_from_slice(nb);
                        self.entries.push(IndexEntry {
                            parent_idx,
                            name_off: off,
                            name_len: nb.len() as u16,
                            vol_idx,
                            is_dir: u8::from(*is_dir),
                        });
                        self.name_masks.push(ascii_mask(nb));
                        self.frn_tables[vi].insert(*frn, idx);
                        if parent_idx != DEAD_PARENT {
                            self.live_count += 1;
                        }
                        mutated += 1;
                    }
                }
            }
        }

        self.usn_applied += mutated as u64;
        mutated
    }

    fn query(
        &self,
        raw_query: &str,
        latest_gen: &AtomicU64,
        my_gen: u64,
    ) -> (Vec<SearchHit>, usize, f64) {
        let t0 = Instant::now();
        let trimmed = raw_query.trim();
        let n = self.total_len();
        if trimmed.is_empty() || n == 0 {
            return (Vec::new(), 0, 0.0);
        }

        let terms: Vec<Vec<u8>> = trimmed
            .split_whitespace()
            .map(|t| t.bytes().map(|b| b.to_ascii_lowercase()).collect())
            .filter(|v: &Vec<u8>| !v.is_empty())
            .collect();
        if terms.is_empty() {
            return (Vec::new(), 0, 0.0);
        }

        let path_mode = terms.iter().any(|t| t.contains(&b'\\') || t.contains(&b'/'));
        let threads = std::thread::available_parallelism()
            .map(|x| x.get())
            .unwrap_or(4)
            .min(8);
        let chunk_size = (n + threads - 1) / threads;

        let total_matches = AtomicUsize::new(0);
        let per_thread_hits: Mutex<Vec<(u8, u8, u16, u32)>> =
            Mutex::new(Vec::with_capacity(MAX_HITS * 2));

        let term_masks: Vec<u32> = terms.iter().map(|t| ascii_mask(t)).collect();
        let base_len = self.base_len();
        let (base_entries, base_masks, base_names): (&[IndexEntry], &[u32], &[u8]) =
            if let Some(ref m) = self.mmap {
                (m.entries(), m.masks(), m.names())
            } else {
                (&[], &[], &[])
            };
        let base_dead_ref = self.base_dead.as_slice();
        let delta_entries = self.entries.as_slice();
        let delta_masks = self.name_masks.as_slice();
        let delta_names = self.names.as_slice();
        let terms_ref = terms.as_slice();
        let tmasks_ref = term_masks.as_slice();
        let total_ref = &total_matches;
        let out_ref = &per_thread_hits;

        std::thread::scope(|s| {
            for t in 0..threads {
                let start = t * chunk_size;
                let end = ((t + 1) * chunk_size).min(n);
                if start >= end {
                    continue;
                }
                s.spawn(move || {
                    let mut local: Vec<(u8, u8, u16, u32)> = Vec::with_capacity(MAX_HITS + 64);
                    let mut worst_key: (u8, u8, u16) = (u8::MAX, u8::MAX, u16::MAX);
                    let mut local_count = 0usize;
                    let first_term = &terms_ref[0];
                    let f0 = first_term[0];
                    let fmask = tmasks_ref[0];

                    for i in start..end {
                        if (i & 4095) == 0 && latest_gen.load(Ordering::Relaxed) != my_gen {
                            return;
                        }
                        let (e, emask, name_bytes) = if i < base_len {
                            let w = i >> 6;
                            if w < base_dead_ref.len()
                                && ((unsafe { *base_dead_ref.get_unchecked(w) } >> (i & 63)) & 1)
                                    != 0
                            {
                                continue;
                            }
                            let e = unsafe { *base_entries.get_unchecked(i) };
                            if e.parent_idx == DEAD_PARENT {
                                continue;
                            }
                            let emask = unsafe { *base_masks.get_unchecked(i) };
                            if !path_mode && terms_ref.len() == 1 && (emask & fmask) != fmask {
                                continue;
                            }
                            let s0 = e.name_off as usize;
                            let nb =
                                unsafe { base_names.get_unchecked(s0..s0 + e.name_len as usize) };
                            (e, emask, nb)
                        } else {
                            let di = i - base_len;
                            let e = unsafe { *delta_entries.get_unchecked(di) };
                            if e.parent_idx == DEAD_PARENT {
                                continue;
                            }
                            let emask = unsafe { *delta_masks.get_unchecked(di) };
                            if !path_mode && terms_ref.len() == 1 && (emask & fmask) != fmask {
                                continue;
                            }
                            let s0 = e.name_off as usize;
                            let nb =
                                unsafe { delta_names.get_unchecked(s0..s0 + e.name_len as usize) };
                            (e, emask, nb)
                        };

                        if !path_mode && terms_ref.len() > 1 {
                            let mut any_pass = false;
                            for &tm in tmasks_ref.iter().take(32) {
                                if (emask & tm) == tm {
                                    any_pass = true;
                                    break;
                                }
                            }
                            if !any_pass {
                                continue;
                            }
                        }

                        let (matched, in_name_only) = if !path_mode {
                            if terms_ref.len() == 1 {
                                (contains_ascii_ci(name_bytes, f0, first_term), true)
                            } else {
                                let mut rem: u32 = 0;
                                let mut matched_any_in_name = false;
                                for (ti, term) in terms_ref.iter().take(32).enumerate() {
                                    let tm = unsafe { *tmasks_ref.get_unchecked(ti) };
                                    if (emask & tm) == tm
                                        && contains_ascii_ci(name_bytes, term[0], term)
                                    {
                                        matched_any_in_name = true;
                                    } else {
                                        rem |= 1u32 << ti;
                                    }
                                }
                                if rem == 0 {
                                    (true, true)
                                } else if !matched_any_in_name {
                                    (false, false)
                                } else {
                                    let mut p = e.parent_idx;
                                    let mut depth = 0u8;
                                    while rem != 0
                                        && p != ROOT_PARENT
                                        && p != DEAD_PARENT
                                        && (p as usize) < n
                                        && depth < 64
                                    {
                                        let pi = p as usize;
                                        let (pe, pmask, pbytes) = if pi < base_len {
                                            let pe = unsafe { *base_entries.get_unchecked(pi) };
                                            let pm = unsafe { *base_masks.get_unchecked(pi) };
                                            let ps = pe.name_off as usize;
                                            let pb = unsafe {
                                                base_names.get_unchecked(ps..ps + pe.name_len as usize)
                                            };
                                            (pe, pm, pb)
                                        } else {
                                            let di = pi - base_len;
                                            let pe = unsafe { *delta_entries.get_unchecked(di) };
                                            let pm = unsafe { *delta_masks.get_unchecked(di) };
                                            let ps = pe.name_off as usize;
                                            let pb = unsafe {
                                                delta_names.get_unchecked(ps..ps + pe.name_len as usize)
                                            };
                                            (pe, pm, pb)
                                        };
                                        let mut m = rem;
                                        while m != 0 {
                                            let ti = m.trailing_zeros() as usize;
                                            let tm = unsafe { *tmasks_ref.get_unchecked(ti) };
                                            if (pmask & tm) == tm {
                                                let term = &terms_ref[ti];
                                                if contains_ascii_ci(pbytes, term[0], term) {
                                                    rem &= !(1u32 << ti);
                                                }
                                            }
                                            m &= m - 1;
                                        }
                                        p = pe.parent_idx;
                                        depth += 1;
                                    }
                                    if rem != 0 {
                                        if let Some(vol) = self.volumes.get(e.vol_idx as usize) {
                                            let vb = vol.as_bytes();
                                            let mut m = rem;
                                            while m != 0 {
                                                let ti = m.trailing_zeros() as usize;
                                                let term = &terms_ref[ti];
                                                if contains_ascii_ci(vb, term[0], term) {
                                                    rem &= !(1u32 << ti);
                                                }
                                                m &= m - 1;
                                            }
                                        }
                                    }
                                    (rem == 0, false)
                                }
                            }
                        } else if let Some(dir) = self.reconstruct_dir(e.parent_idx, e.vol_idx) {
                            let name_s = unsafe { std::str::from_utf8_unchecked(name_bytes) };
                            let full = dir.join(name_s);
                            let full_s = full.to_string_lossy().to_ascii_lowercase();
                            let fb = full_s.as_bytes();
                            let ok = terms_ref.iter().all(|term| {
                                let norm: Vec<u8> = term
                                    .iter()
                                    .map(|&b| if b == b'/' { b'\\' } else { b })
                                    .collect();
                                contains_ascii_ci(fb, norm[0], &norm)
                            });
                            (ok, false)
                        } else {
                            (false, false)
                        };

                        if matched {
                            local_count += 1;
                            let tier = e.path_tier();
                            let rank = if in_name_only
                                && name_bytes.len() == first_term.len()
                                && starts_with_ascii_ci(name_bytes, first_term)
                            {
                                0u8
                            } else if in_name_only && starts_with_ascii_ci(name_bytes, first_term) {
                                1u8
                            } else if in_name_only {
                                2u8
                            } else {
                                3u8
                            };
                            let key = (tier, rank, e.name_len);
                            if local.len() < MAX_HITS || key < worst_key {
                                local.push((tier, rank, e.name_len, i as u32));
                                if local.len() >= MAX_HITS * 2 {
                                    local.sort_unstable();
                                    local.truncate(MAX_HITS);
                                    let last = local[MAX_HITS - 1];
                                    worst_key = (last.0, last.1, last.2);
                                }
                            }
                        }
                    }

                    if local.len() > MAX_HITS {
                        local.sort_unstable();
                        local.truncate(MAX_HITS);
                    }
                    total_ref.fetch_add(local_count, Ordering::Relaxed);
                    if !local.is_empty() {
                        out_ref.lock().unwrap().extend_from_slice(&local);
                    }
                });
            }
        });

        let mut scored = per_thread_hits.into_inner().unwrap();
        scored.sort_unstable();
        scored.truncate(MAX_HITS);

        let mut hits = Vec::with_capacity(scored.len());
        for (_, _, _, idx) in scored {
            let Some((e, nb)) = self.entry_and_name(idx as usize) else {
                continue;
            };
            let Some(dir) = self.reconstruct_dir(e.parent_idx, e.vol_idx) else {
                continue;
            };
            let name = unsafe { std::str::from_utf8_unchecked(nb) }.to_string();
            let full_path = dir.join(&name);
            let is_dir = e.is_directory();
            let ext_key = ext_key_from_name_str(&name, is_dir);
            let name_utf16: Vec<u16> = name.encode_utf16().collect();
            let dir_utf16: Vec<u16> = dir.to_string_lossy().encode_utf16().collect();
            hits.push(SearchHit {
                name,
                name_utf16,
                dir,
                dir_utf16,
                full_path,
                is_dir,
                ext_key,
            });
        }

        (
            hits,
            total_matches.load(Ordering::Acquire),
            t0.elapsed().as_secs_f64() * 1000.0,
        )
    }
}

#[inline(always)]
fn fold_b(b: u8) -> u8 {
    if b.is_ascii_uppercase() {
        b + 32
    } else {
        b
    }
}

#[inline(always)]
fn ascii_mask_byte(b: u8) -> u32 {
    let f = fold_b(b);
    let bit = if f >= b'a' && f <= b'z' {
        (f - b'a') as u32
    } else if f >= b'0' && f <= b'9' {
        26 + ((f - b'0') % 5) as u32
    } else {
        31
    };
    1u32 << bit
}

fn ascii_mask(bytes: &[u8]) -> u32 {
    let mut m = 0u32;
    for &b in bytes {
        m |= ascii_mask_byte(b);
    }
    m
}

mod heap_trim {
    use std::ffi::c_void;
    #[link(name = "kernel32")]
    extern "system" {
        pub fn GetCurrentProcess() -> *mut c_void;
        pub fn GetProcessHeap() -> *mut c_void;
        pub fn HeapCompact(h_heap: *mut c_void, dw_flags: u32) -> usize;
        pub fn SetProcessWorkingSetSize(
            h_process: *mut c_void,
            dw_min: usize,
            dw_max: usize,
        ) -> i32;
    }
}

#[inline(always)]
fn starts_with_ascii_ci(hay: &[u8], needle_lc: &[u8]) -> bool {
    if needle_lc.len() > hay.len() {
        return false;
    }
    for i in 0..needle_lc.len() {
        if fold_b(unsafe { *hay.get_unchecked(i) }) != unsafe { *needle_lc.get_unchecked(i) } {
            return false;
        }
    }
    true
}

#[inline(always)]
fn contains_ascii_ci(hay: &[u8], first: u8, needle_lc: &[u8]) -> bool {
    let nlen = needle_lc.len();
    if nlen > hay.len() {
        return false;
    }
    let limit = hay.len() - nlen;
    let mut i = 0usize;
    while i <= limit {
        if fold_b(unsafe { *hay.get_unchecked(i) }) == first {
            let mut ok = true;
            let mut j = 1usize;
            while j < nlen {
                if fold_b(unsafe { *hay.get_unchecked(i + j) })
                    != unsafe { *needle_lc.get_unchecked(j) }
                {
                    ok = false;
                    break;
                }
                j += 1;
            }
            if ok {
                return true;
            }
        }
        i += 1;
    }
    false
}

// --- Volume Discovery & MFT / Fallback Index Builders ---

struct FixedVolume {
    letter: char,
    root: String,
    is_ntfs: bool,
}

fn fixed_volumes() -> Vec<FixedVolume> {
    let mut vols = Vec::new();
    let mask = unsafe { GetLogicalDrives() };
    for i in 2..26u32 {
        if (mask & (1 << i)) == 0 {
            continue;
        }
        let letter = (b'A' + i as u8) as char;
        let root = format!("{letter}:\\");
        let wide: Vec<u16> = root.encode_utf16().chain(std::iter::once(0)).collect();
        let dtype = unsafe { GetDriveTypeW(wide.as_ptr()) };
        if dtype != DRIVE_FIXED {
            continue;
        }
        let mut fs_buf = [0u16; 32];
        let ok = unsafe {
            GetVolumeInformationW(
                wide.as_ptr(),
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                fs_buf.as_mut_ptr(),
                fs_buf.len() as u32,
            ) != 0
        };
        let is_ntfs = if ok {
            let len = fs_buf.iter().position(|&c| c == 0).unwrap_or(fs_buf.len());
            String::from_utf16_lossy(&fs_buf[..len]).eq_ignore_ascii_case("NTFS")
        } else {
            false
        };
        vols.push(FixedVolume {
            letter,
            root,
            is_ntfs,
        });
    }
    vols
}

struct VolRawIndex {
    names: Vec<u8>,
    entries: Vec<IndexEntry>,
    name_masks: Vec<u32>,
    frn_table: FrnTable,
    journal_seed: Option<(u64, i64)>,
}

fn scan_volume_mft(letter: char, vol_idx: u8) -> Result<VolRawIndex, u32> {
    let dev = format!("\\\\.\\{letter}:");
    let wide: Vec<u16> = dev.encode_utf16().chain(std::iter::once(0)).collect();

    unsafe {
        let h = CreateFileW(
            wide.as_ptr(),
            GENERIC_READ,
            FILE_SHARE_RW,
            std::ptr::null(),
            OPEN_EXISTING,
            0,
            std::ptr::null_mut(),
        );
        if h == INVALID_HANDLE_VALUE {
            return Err(GetLastError());
        }

        let mut jdata = UsnJournalDataV0::default();
        let mut jbytes = 0u32;
        let journal_seed = if DeviceIoControl(
            h,
            FSCTL_QUERY_USN_JOURNAL,
            std::ptr::null(),
            0,
            &mut jdata as *mut UsnJournalDataV0 as *mut c_void,
            std::mem::size_of::<UsnJournalDataV0>() as u32,
            &mut jbytes,
            std::ptr::null_mut(),
        ) != 0
        {
            Some((jdata.usn_journal_id, jdata.next_usn))
        } else {
            None
        };
        let high_usn = journal_seed.map(|(_, next)| next).unwrap_or(i64::MAX);

        let mut med = MftEnumDataV0 {
            start_file_reference_number: 0,
            low_usn: 0,
            high_usn,
        };
        let mut buf = vec![0u64; 65_536]; // 512 KB 8-byte aligned (8x fewer DeviceIoControl syscalls)
        let buf_bytes = (buf.len() * 8) as u32;

        let mut names: Vec<u8> = Vec::with_capacity(256 * 1024);
        let mut entries: Vec<IndexEntry> = Vec::with_capacity(16_384);
        let mut name_masks: Vec<u32> = Vec::with_capacity(16_384);
        let mut entry_frns: Vec<u64> = Vec::with_capacity(16_384);
        let mut parent_frns: Vec<u64> = Vec::with_capacity(16_384);
        let mut max_frn: u64 = 0;
        let mut utf8_tmp = String::with_capacity(260);

        loop {
            let mut bytes_ret = 0u32;
            let ok = DeviceIoControl(
                h,
                FSCTL_ENUM_USN_DATA,
                &med as *const MftEnumDataV0 as *const c_void,
                std::mem::size_of::<MftEnumDataV0>() as u32,
                buf.as_mut_ptr() as *mut c_void,
                buf_bytes,
                &mut bytes_ret,
                std::ptr::null_mut(),
            );
            if ok == 0 {
                let err = GetLastError();
                CloseHandle(h);
                if err == ERROR_HANDLE_EOF {
                    break;
                }
                return Err(err);
            }
            if (bytes_ret as usize) <= 8 {
                CloseHandle(h);
                break;
            }

            med.start_file_reference_number = buf[0];
            let base = buf.as_ptr() as *const u8;
            let mut offset = 8usize;
            let limit = bytes_ret as usize;

            while offset + 60 <= limit {
                let rec = &*(base.add(offset) as *const UsnRecordV2);
                let rec_len = rec.record_length as usize;
                if rec_len < 60 || offset + rec_len > limit {
                    break;
                }
                if rec.major_version == 2 {
                    let frn = rec.file_reference_number & FRN_MASK;
                    let pfrn = rec.parent_file_reference_number & FRN_MASK;
                    let name_off_rel = rec.file_name_offset as usize;
                    let name_u16_len = (rec.file_name_length as usize) / 2;

                    if frn >= 16
                        && name_u16_len > 0
                        && offset + name_off_rel + name_u16_len * 2 <= limit
                    {
                        let name_slice = std::slice::from_raw_parts(
                            base.add(offset + name_off_rel) as *const u16,
                            name_u16_len,
                        );
                        let skip_meta = pfrn == NTFS_ROOT_FRN && name_slice[0] == b'$' as u16;
                        if !skip_meta {
                            let off = names.len();
                            if name_u16_len <= u16::MAX as usize
                                && off + name_u16_len < u32::MAX as usize
                            {
                                names.reserve(name_u16_len);
                                let dst = names.as_mut_ptr().add(off);
                                let mut all_ascii = true;
                                let mut mask = 0u32;
                                for (k, &u) in name_slice.iter().enumerate() {
                                    if u < 0x80 {
                                        let b = u as u8;
                                        *dst.add(k) = b;
                                        mask |= ascii_mask_byte(b);
                                    } else {
                                        all_ascii = false;
                                        break;
                                    }
                                }
                                let added_len = if all_ascii {
                                    names.set_len(off + name_u16_len);
                                    name_u16_len
                                } else {
                                    utf8_tmp.clear();
                                    for c in std::char::decode_utf16(name_slice.iter().copied()) {
                                        utf8_tmp.push(c.unwrap_or('\u{FFFD}'));
                                    }
                                    let nb = utf8_tmp.as_bytes();
                                    if nb.len() <= u16::MAX as usize
                                        && off + nb.len() < u32::MAX as usize
                                    {
                                        names.extend_from_slice(nb);
                                        mask = ascii_mask(nb);
                                        nb.len()
                                    } else {
                                        0
                                    }
                                };
                                if added_len > 0 {
                                    let is_dir = (rec.file_attributes & FILE_ATTRIBUTE_DIRECTORY) != 0;
                                    entries.push(IndexEntry {
                                        parent_idx: DEAD_PARENT,
                                        name_off: off as u32,
                                        name_len: added_len as u16,
                                        vol_idx,
                                        is_dir: u8::from(is_dir),
                                    });
                                    name_masks.push(mask);
                                    entry_frns.push(frn);
                                    parent_frns.push(pfrn);
                                    if frn > max_frn {
                                        max_frn = frn;
                                    }
                                }
                            }
                        }
                    }
                }
                offset += rec_len;
            }
        }

        // Build paged O(1) FrnTable, resolve parent chains, and prune unreachable/dead subtrees
        let frn_table = FrnTable::build(&entry_frns, max_frn);
        for (i, &pfrn) in parent_frns.iter().enumerate() {
            entries[i].parent_idx = if pfrn == NTFS_ROOT_FRN {
                ROOT_PARENT
            } else {
                frn_table.get(pfrn).unwrap_or(DEAD_PARENT)
            };
        }
        drop(parent_frns);

        let n = entries.len();
        let mut reach = vec![0u8; n];
        let mut chain: Vec<usize> = Vec::with_capacity(32);
        let mut live_n = 0usize;
        let mut live_name_bytes = 0usize;
        for i in 0..n {
            if reach[i] != 0 {
                continue;
            }
            chain.clear();
            let mut cur = i;
            let res = loop {
                if reach[cur] == 1 {
                    break 1u8;
                }
                if reach[cur] == 2 || reach[cur] == 3 {
                    break 2u8;
                }
                reach[cur] = 3;
                chain.push(cur);
                let p = entries[cur].parent_idx;
                if p == ROOT_PARENT {
                    break 1u8;
                }
                if p == DEAD_PARENT || (p as usize) >= n {
                    break 2u8;
                }
                cur = p as usize;
            };
            for &node in &chain {
                reach[node] = res;
                if res == 1 {
                    live_n += 1;
                    live_name_bytes += entries[node].name_len as usize;
                }
            }
        }

        if live_n < n {
            let mut new_names: Vec<u8> = Vec::with_capacity(live_name_bytes);
            let mut new_entries: Vec<IndexEntry> = Vec::with_capacity(live_n);
            let mut new_masks: Vec<u32> = Vec::with_capacity(live_n);
            let mut new_frns: Vec<u64> = Vec::with_capacity(live_n);
            let mut new_max_frn: u64 = 0;
            let mut remap = vec![DEAD_PARENT; n];

            for i in 0..n {
                if reach[i] == 1 {
                    let new_idx = new_entries.len() as u32;
                    remap[i] = new_idx;
                    let e = entries[i];
                    let s = e.name_off as usize;
                    let len = e.name_len as usize;
                    let new_off = new_names.len() as u32;
                    new_names.extend_from_slice(&names[s..s + len]);
                    new_entries.push(IndexEntry {
                        parent_idx: e.parent_idx,
                        name_off: new_off,
                        name_len: e.name_len,
                        vol_idx: e.vol_idx,
                        is_dir: e.is_dir,
                    });
                    new_masks.push(name_masks[i]);
                    let frn = entry_frns[i];
                    new_frns.push(frn);
                    if frn > new_max_frn {
                        new_max_frn = frn;
                    }
                }
            }
            for e in &mut new_entries {
                if e.parent_idx != ROOT_PARENT {
                    e.parent_idx = remap[e.parent_idx as usize];
                }
            }
            drop(names);
            drop(entries);
            drop(name_masks);
            drop(entry_frns);
            drop(frn_table);
            drop(remap);
            drop(reach);
            let new_frn_table = FrnTable::build(&new_frns, new_max_frn);
            Ok(VolRawIndex {
                names: new_names,
                entries: new_entries,
                name_masks: new_masks,
                frn_table: new_frn_table,
                journal_seed,
            })
        } else {
            Ok(VolRawIndex {
                names,
                entries,
                name_masks,
                frn_table,
                journal_seed,
            })
        }
    }
}

// Fast non-admin fallback: 8-thread work-stealing NtQueryDirectoryFileEx crawl
fn scan_volumes_ntquery_fallback(vols: &[FixedVolume]) -> SearchIndex {
    let t0 = Instant::now();
    let vol_roots: Vec<String> = vols.iter().map(|v| v.root.clone()).collect();
    let queue: Mutex<VecDeque<(PathBuf, u32, u8)>> = Mutex::new(VecDeque::with_capacity(4096));
    {
        let mut q = queue.lock().unwrap();
        for (vi, v) in vols.iter().enumerate() {
            q.push_back((PathBuf::from(&v.root), ROOT_PARENT, vi as u8));
        }
    }

    struct SharedBuild {
        names: Vec<u8>,
        entries: Vec<IndexEntry>,
        name_masks: Vec<u32>,
    }
    let out = Mutex::new(SharedBuild {
        names: Vec::with_capacity(8 * 1024 * 1024),
        entries: Vec::with_capacity(262_144),
        name_masks: Vec::with_capacity(262_144),
    });
    let active_workers = AtomicUsize::new(0);
    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .min(8);

    let q_ref = &queue;
    let out_ref = &out;
    let act_ref = &active_workers;

    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(move || {
                let Ok(mut scanner) = Scanner::new() else {
                    return;
                };
                let mut listing = DirListing::with_capacity(512);
                let dummy_gen = AtomicU64::new(0);
                let mut local_dirs: Vec<(PathBuf, u32, u8)> = Vec::new();
                let mut utf8_tmp = String::with_capacity(260);

                loop {
                    let task = {
                        let mut q = q_ref.lock().unwrap();
                        if let Some(item) = q.pop_front() {
                            act_ref.fetch_add(1, Ordering::AcqRel);
                            Some(item)
                        } else {
                            None
                        }
                    };

                    let Some((dir_path, parent_idx, vol_idx)) = task else {
                        if act_ref.load(Ordering::Acquire) == 0 {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(1));
                        continue;
                    };

                    let dir_str = dir_path.to_string_lossy();
                    if let Ok(ScanOutcome::Completed(_)) =
                        scanner.scan_into_cancellable(&dir_str, &mut listing, &dummy_gen, 0)
                    {
                        if listing.len() > 0 {
                            local_dirs.clear();
                            let mut g = out_ref.lock().unwrap();
                            for i in 0..listing.len() as u32 {
                                let attrs = listing.attrs[i as usize];
                                let is_dir = (attrs & FILE_ATTRIBUTE_DIRECTORY) != 0;
                                let is_reparse = (attrs & FILE_ATTRIBUTE_REPARSE_POINT) != 0;
                                let name_u16 = listing.name_of(i);
                                utf8_tmp.clear();
                                for c in std::char::decode_utf16(name_u16.iter().copied()) {
                                    utf8_tmp.push(c.unwrap_or('\u{FFFD}'));
                                }
                                let nb = utf8_tmp.as_bytes();
                                if nb.len() > u16::MAX as usize
                                    || g.names.len() + nb.len() >= u32::MAX as usize
                                {
                                    continue;
                                }
                                let idx = g.entries.len() as u32;
                                let off = g.names.len() as u32;
                                g.names.extend_from_slice(nb);
                                g.entries.push(IndexEntry {
                                    parent_idx,
                                    name_off: off,
                                    name_len: nb.len() as u16,
                                    vol_idx,
                                    is_dir: u8::from(is_dir),
                                });
                                g.name_masks.push(ascii_mask(nb));
                                if is_dir && !is_reparse {
                                    local_dirs.push((dir_path.join(&utf8_tmp), idx, vol_idx));
                                }
                            }
                            drop(g);
                            if !local_dirs.is_empty() {
                                let mut q = q_ref.lock().unwrap();
                                for d in local_dirs.drain(..) {
                                    q.push_back(d);
                                }
                            }
                        }
                    }

                    act_ref.fetch_sub(1, Ordering::AcqRel);
                }
            });
        }
    });

    let built = out.into_inner().unwrap();
    let mut built = built;
    built.names.shrink_to_fit();
    built.entries.shrink_to_fit();
    built.name_masks.shrink_to_fit();
    let live_count = built.entries.len();
    let letters: String = vols
        .iter()
        .map(|v| format!("{}:", v.letter))
        .collect::<Vec<_>>()
        .join(", ");
    SearchIndex {
        volumes: vol_roots,
        mmap: None,
        base_dead: Vec::new(),
        names: built.names,
        entries: built.entries,
        name_masks: built.name_masks,
        frn_tables: Vec::new(),
        live_count,
        usn_seeds: Vec::new(),
        usn_applied: 0,
        is_mft: false,
        mode_label: format!("NtQuery ({letters}) - Ctrl+Shift+A for Admin MFT"),
        index_ms: t0.elapsed().as_secs_f64() * 1000.0,
    }
}

fn build_whole_pc_index(mft_only: bool) -> Option<SearchIndex> {
    let t0 = Instant::now();
    let vols = fixed_volumes();
    if vols.is_empty() {
        if mft_only {
            return None;
        }
        return Some(SearchIndex {
            volumes: Vec::new(),
            mmap: None,
            base_dead: Vec::new(),
            names: Vec::new(),
            entries: Vec::new(),
            name_masks: Vec::new(),
            frn_tables: Vec::new(),
            live_count: 0,
            usn_seeds: Vec::new(),
            usn_applied: 0,
            is_mft: false,
            mode_label: "No fixed drives found".into(),
            index_ms: 0.0,
        });
    }

    let has_ntfs = vols.iter().any(|v| v.is_ntfs);
    if has_ntfs {
        let results: Mutex<Vec<(usize, Result<VolRawIndex, u32>)>> = Mutex::new(Vec::new());
        let res_ref = &results;
        std::thread::scope(|s| {
            for (vi, v) in vols.iter().enumerate() {
                if !v.is_ntfs {
                    continue;
                }
                let letter = v.letter;
                s.spawn(move || {
                    let r = scan_volume_mft(letter, vi as u8);
                    res_ref.lock().unwrap().push((vi, r));
                });
            }
        });

        let mut list = results.into_inner().unwrap();
        list.sort_by_key(|(vi, _)| *vi);

        let any_ok = list.iter().any(|(_, r)| r.is_ok());
        let all_denied = list.iter().all(|(_, r)| matches!(r, Err(ERROR_ACCESS_DENIED)));

        if any_ok {
            let mut total_names = 0usize;
            let mut total_entries = 0usize;
            let mut best_pos = 0usize;
            let mut best_len = 0usize;
            let mut mft_letters = Vec::new();
            for (pos, (vi, r)) in list.iter().enumerate() {
                if let Ok(raw) = r {
                    mft_letters.push(format!("{}:", vols[*vi].letter));
                    total_names += raw.names.len();
                    total_entries += raw.entries.len();
                    if raw.entries.len() >= best_len {
                        best_len = raw.entries.len();
                        best_pos = pos;
                    }
                }
            }

            let mut frn_tables: Vec<FrnTable> = (0..vols.len()).map(|_| FrnTable::default()).collect();
            let mut usn_seeds = Vec::new();

            // Steal the largest volume's buffers directly (zero-copy for ~80% of entries)
            let (best_vi, best_res) = list.remove(best_pos);
            let (mut names, mut entries, mut name_masks, mut live_count) = match best_res {
                Ok(raw) => {
                    let live = raw.entries.iter().filter(|e| e.parent_idx != DEAD_PARENT).count();
                    frn_tables[best_vi] = raw.frn_table;
                    if let Some((journal_id, next_usn)) = raw.journal_seed {
                        usn_seeds.push(UsnVolumeSeed {
                            vol_idx: best_vi as u8,
                            letter: vols[best_vi].letter,
                            journal_id,
                            next_usn,
                        });
                    }
                    (raw.names, raw.entries, raw.name_masks, live)
                }
                Err(_) => (Vec::new(), Vec::new(), Vec::new(), 0),
            };

            let extra_names = total_names.saturating_sub(names.len());
            let extra_entries = total_entries.saturating_sub(entries.len());
            if extra_names > 0 {
                names.reserve_exact(extra_names);
            }
            if extra_entries > 0 {
                entries.reserve_exact(extra_entries);
                name_masks.reserve_exact(extra_entries);
            }

            for (vi, r) in list {
                if let Ok(mut raw) = r {
                    let name_base = names.len() as u32;
                    let entry_base = entries.len() as u32;
                    names.extend_from_slice(&raw.names);
                    name_masks.extend_from_slice(&raw.name_masks);
                    for mut e in raw.entries {
                        e.name_off += name_base;
                        if e.parent_idx != ROOT_PARENT && e.parent_idx != DEAD_PARENT {
                            e.parent_idx += entry_base;
                            live_count += 1;
                        } else if e.parent_idx == ROOT_PARENT {
                            live_count += 1;
                        }
                        entries.push(e);
                    }
                    raw.frn_table.offset_indices(entry_base);
                    frn_tables[vi] = raw.frn_table;
                    if let Some((journal_id, next_usn)) = raw.journal_seed {
                        usn_seeds.push(UsnVolumeSeed {
                            vol_idx: vi as u8,
                            letter: vols[vi].letter,
                            journal_id,
                            next_usn,
                        });
                    }
                }
            }

            let vol_roots: Vec<String> = vols.iter().map(|v| v.root.clone()).collect();
            assign_path_tiers(&mut entries, &names, &vol_roots);
            usn_seeds.sort_by_key(|s| s.vol_idx);

            let (mmap, base_dead, names, entries, name_masks) =
                if let Some(mm) = MmapBacking::write_and_map(&entries, &name_masks, &names) {
                    let words = (mm.entries_len + 63) / 64;
                    drop(names);
                    drop(entries);
                    drop(name_masks);
                    unsafe {
                        let _ = heap_trim::HeapCompact(heap_trim::GetProcessHeap(), 0);
                        let _ = heap_trim::SetProcessWorkingSetSize(
                            heap_trim::GetCurrentProcess(),
                            usize::MAX,
                            usize::MAX,
                        );
                    }
                    (Some(mm), vec![0u64; words], Vec::new(), Vec::new(), Vec::new())
                } else {
                    names.shrink_to_fit();
                    entries.shrink_to_fit();
                    name_masks.shrink_to_fit();
                    unsafe {
                        let _ = heap_trim::HeapCompact(heap_trim::GetProcessHeap(), 0);
                    }
                    (None, Vec::new(), names, entries, name_masks)
                };

            let index_ms = t0.elapsed().as_secs_f64() * 1000.0;
            let mode_label = if usn_seeds.is_empty() {
                format!("NTFS MFT ({})", mft_letters.join(", "))
            } else {
                format!("NTFS MFT \u{00B7} Live USN ({})", mft_letters.join(", "))
            };
            return Some(SearchIndex {
                volumes: vol_roots,
                mmap,
                base_dead,
                names,
                entries,
                name_masks,
                frn_tables,
                live_count,
                usn_seeds,
                usn_applied: 0,
                is_mft: true,
                mode_label,
                index_ms,
            });
        }

        if all_denied {
            if mft_only {
                return None;
            }
            return Some(scan_volumes_ntquery_fallback(&vols));
        }
    }

    if mft_only {
        None
    } else {
        Some(scan_volumes_ntquery_fallback(&vols))
    }
}

// --- Overlapped Per-Volume Live USN Watcher ---

fn parse_usn_buffer(buf: &[u64], bytes_ret: usize, out: &mut Vec<UsnEvent>) {
    if bytes_ret <= 8 {
        return;
    }
    let base = buf.as_ptr() as *const u8;
    let mut offset = 8usize;
    let mut utf8_tmp = String::with_capacity(260);

    unsafe {
        while offset + 60 <= bytes_ret {
            let rec = &*(base.add(offset) as *const UsnRecordV2);
            let rec_len = rec.record_length as usize;
            if rec_len < 60 || offset + rec_len > bytes_ret {
                break;
            }
            if rec.major_version == 2 {
                let frn = rec.file_reference_number & FRN_MASK;
                let pfrn = rec.parent_file_reference_number & FRN_MASK;
                let reason = rec.reason;

                if frn >= 16 {
                    if (reason & USN_REASON_FILE_DELETE) != 0 {
                        out.push(UsnEvent::Delete { frn });
                    } else if (reason & (USN_REASON_FILE_CREATE | USN_REASON_RENAME_NEW_NAME)) != 0
                    {
                        let name_off_rel = rec.file_name_offset as usize;
                        let name_u16_len = (rec.file_name_length as usize) / 2;
                        if name_u16_len > 0 && offset + name_off_rel + name_u16_len * 2 <= bytes_ret
                        {
                            let name_slice = std::slice::from_raw_parts(
                                base.add(offset + name_off_rel) as *const u16,
                                name_u16_len,
                            );
                            let skip_meta = pfrn == NTFS_ROOT_FRN && name_slice[0] == b'$' as u16;
                            if !skip_meta {
                                utf8_tmp.clear();
                                for c in std::char::decode_utf16(name_slice.iter().copied()) {
                                    utf8_tmp.push(c.unwrap_or('\u{FFFD}'));
                                }
                                let is_dir = (rec.file_attributes & FILE_ATTRIBUTE_DIRECTORY) != 0;
                                out.push(UsnEvent::Upsert {
                                    frn,
                                    parent_frn: pfrn,
                                    name: utf8_tmp.clone(),
                                    is_dir,
                                });
                            }
                        }
                    }
                }
            }
            offset += rec_len;
        }
    }
}

fn usn_watcher_loop(
    seed: UsnVolumeSeed,
    stop: Arc<StopSignal>,
    tx: mpsc::Sender<SearchCmd>,
) {
    let dev = format!("\\\\.\\{}:", seed.letter);
    let wide: Vec<u16> = dev.encode_utf16().chain(std::iter::once(0)).collect();

    unsafe {
        let h = CreateFileW(
            wide.as_ptr(),
            GENERIC_READ,
            FILE_SHARE_RW,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_OVERLAPPED,
            std::ptr::null_mut(),
        );
        if h == INVALID_HANDLE_VALUE {
            return;
        }
        let io_event = CreateEventW(std::ptr::null(), 1, 0, std::ptr::null());
        if io_event.is_null() {
            CloseHandle(h);
            return;
        }

        let mut rujd = ReadUsnJournalDataV0 {
            start_usn: seed.next_usn,
            reason_mask: USN_WATCH_MASK,
            return_only_on_close: 0,
            timeout: 0,
            bytes_to_wait_for: 1,
            usn_journal_id: seed.journal_id,
        };
        let mut buf = vec![0u64; 8192]; // 64 KB 8-byte aligned
        let buf_bytes = (buf.len() * 8) as u32;

        while !stop.is_stopped() {
            ResetEvent(io_event);
            let mut ov = Overlapped {
                internal: 0,
                internal_high: 0,
                offset: 0,
                offset_high: 0,
                h_event: io_event,
            };
            let mut bytes_ret = 0u32;
            let ok = DeviceIoControl(
                h,
                FSCTL_READ_USN_JOURNAL,
                &rujd as *const ReadUsnJournalDataV0 as *const c_void,
                std::mem::size_of::<ReadUsnJournalDataV0>() as u32,
                buf.as_mut_ptr() as *mut c_void,
                buf_bytes,
                &mut bytes_ret,
                &mut ov as *mut Overlapped as *mut c_void,
            );

            let mut io_err = 0u32;
            if ok == 0 {
                let err = GetLastError();
                if err == ERROR_IO_PENDING {
                    let handles = [stop.handle(), io_event];
                    let wait = WaitForMultipleObjects(2, handles.as_ptr(), 0, INFINITE);
                    if wait == WAIT_OBJECT_0 {
                        CancelIoEx(h, &ov as *const Overlapped as *const crate::watcher::Overlapped);
                        let mut dummy = 0u32;
                        GetOverlappedResult(
                            h,
                            &mut ov as *mut Overlapped as *mut crate::watcher::Overlapped,
                            &mut dummy,
                            1,
                        );
                        break;
                    } else if wait == WAIT_OBJECT_0 + 1 {
                        if GetOverlappedResult(
                            h,
                            &mut ov as *mut Overlapped as *mut crate::watcher::Overlapped,
                            &mut bytes_ret,
                            0,
                        ) == 0
                        {
                            io_err = GetLastError();
                        }
                    } else {
                        break;
                    }
                } else {
                    io_err = err;
                }
            }

            if io_err != 0 {
                if io_err == ERROR_OPERATION_ABORTED || stop.is_stopped() {
                    break;
                }
                if matches!(
                    io_err,
                    ERROR_JOURNAL_DELETE_IN_PROGRESS
                        | ERROR_JOURNAL_NOT_ACTIVE
                        | ERROR_JOURNAL_ENTRY_DELETED
                        | ERROR_INVALID_PARAMETER
                ) {
                    let _ = tx.send(SearchCmd::UsnRescanNeeded {
                        letter: seed.letter,
                        err: io_err,
                    });
                    break;
                }
                std::thread::sleep(Duration::from_millis(250));
                continue;
            }

            if (bytes_ret as usize) >= 8 {
                rujd.start_usn = buf[0] as i64;
                let mut events = Vec::new();
                parse_usn_buffer(&buf, bytes_ret as usize, &mut events);
                if !events.is_empty()
                    && tx
                        .send(SearchCmd::UsnBatch {
                            vol_idx: seed.vol_idx,
                            events,
                        })
                        .is_err()
                {
                    break;
                }
            }
        }

        CloseHandle(io_event);
        CloseHandle(h);
    }
}

fn spawn_usn_watchers(
    seeds: &[UsnVolumeSeed],
    tx: &mpsc::Sender<SearchCmd>,
) -> Option<UsnWatchGuard> {
    if seeds.is_empty() {
        return None;
    }
    let signal = StopSignal::new()?;
    for &seed in seeds {
        let s = Arc::clone(&signal);
        let t = tx.clone();
        let _ = std::thread::Builder::new()
            .name(format!("fastfm-usn-{}", seed.letter))
            .spawn(move || usn_watcher_loop(seed, s, t));
    }
    Some(UsnWatchGuard { signal })
}

// --- Background Search Engine Thread ---

enum SearchCmd {
    BuildIndex,
    #[allow(dead_code)]
    PrewarmMft,
    EvictIndex,
    Query { gen: u64, text: String },
    UsnBatch { vol_idx: u8, events: Vec<UsnEvent> },
    UsnRescanNeeded { letter: char, err: u32 },
}

pub struct SearchEngine {
    req_tx: mpsc::Sender<SearchCmd>,
    res_rx: mpsc::Receiver<SearchUpdate>,
    latest_gen: Arc<AtomicU64>,
}

impl SearchEngine {
    pub fn spawn(hwnd: HWND) -> Self {
        let hwnd_raw = hwnd.0 as isize;
        let (req_tx, req_rx) = mpsc::channel::<SearchCmd>();
        let worker_tx = req_tx.clone();
        let (res_tx, res_rx) = mpsc::channel::<SearchUpdate>();
        let latest_gen = Arc::new(AtomicU64::new(0));
        let worker_gen = Arc::clone(&latest_gen);

        std::thread::Builder::new()
            .name("fastfm-search".into())
            .spawn(move || {
                let mut index: Option<SearchIndex> = None;
                let mut _watch_guard: Option<UsnWatchGuard> = None;
                let mut last_query = String::new();
                let mut last_query_gen = 0u64;
                let mut last_idle_notify = Instant::now();

                let notify = |upd: SearchUpdate| {
                    let _ = res_tx.send(upd);
                    unsafe {
                        PostMessageW(hwnd_raw as *mut c_void, WM_APP_SEARCH_UPDATE, 0, 0);
                    }
                };

                while let Ok(cmd) = req_rx.recv() {
                    let mut need_build = false;
                    let mut build_mft_only = false;
                    let mut need_evict = false;
                    let mut pending_q: Option<(u64, String)> = None;
                    let mut usn_batches: Vec<(u8, Vec<UsnEvent>)> = Vec::new();

                    let mut ingest = |c: SearchCmd| match c {
                        SearchCmd::BuildIndex => {
                            need_build = true;
                            build_mft_only = false;
                            need_evict = false;
                        }
                        SearchCmd::PrewarmMft => {
                            if index.is_none() && !need_build {
                                need_build = true;
                                build_mft_only = true;
                                need_evict = false;
                            }
                        }
                        SearchCmd::EvictIndex => {
                            need_evict = true;
                            need_build = false;
                        }
                        SearchCmd::Query { gen, text } => {
                            pending_q = Some((gen, text));
                            need_evict = false;
                        }
                        SearchCmd::UsnBatch { vol_idx, events } => {
                            usn_batches.push((vol_idx, events));
                        }
                        SearchCmd::UsnRescanNeeded { letter, err } => {
                            println!(
                                "[usn  ] Volume {}: journal reset (err {}) -> scheduling rescan",
                                letter, err
                            );
                            need_build = true;
                            build_mft_only = false;
                            need_evict = false;
                        }
                    };

                    ingest(cmd);
                    while let Ok(more) = req_rx.try_recv() {
                        ingest(more);
                    }

                    if need_evict && !need_build {
                        if index.is_some() || _watch_guard.is_some() {
                            _watch_guard = None;
                            index = None;
                            last_query.clear();
                            unsafe {
                                let _ = heap_trim::HeapCompact(heap_trim::GetProcessHeap(), 0);
                                let _ = heap_trim::SetProcessWorkingSetSize(
                                    heap_trim::GetCurrentProcess(),
                                    usize::MAX,
                                    usize::MAX,
                                );
                            }
                            println!("[mft  ] Idle search timeout -> index evicted, RAM reclaimed");
                        }
                        continue;
                    }

                    let query_changed = if let Some((g, t)) = pending_q.take() {
                        last_query_gen = g;
                        last_query = t;
                        true
                    } else {
                        false
                    };

                    if need_build {
                        _watch_guard = None;
                        usn_batches.clear();
                        notify(SearchUpdate {
                            indexing: true,
                            index_ready: index.is_some(),
                            is_mft: index.as_ref().map(|i| i.is_mft).unwrap_or(false),
                            total_indexed: index.as_ref().map(|i| i.live_count).unwrap_or(0),
                            index_ms: 0.0,
                            mode_label: "Indexing fixed drives...".into(),
                            query_gen: last_query_gen,
                            query_ms: 0.0,
                            total_matches: 0,
                            hits: Vec::new(),
                        });

                        let Some(built) = build_whole_pc_index(build_mft_only) else {
                            notify(SearchUpdate::default());
                            continue;
                        };
                        let tag = if build_mft_only { "prewm" } else { "mft  " };
                        println!(
                            "[{tag}] {} | {} entries ({:.1} MB) in {:.1} ms ({:.0}k entries/s)",
                            built.mode_label,
                            built.live_count,
                            built.mem_bytes() as f64 / (1024.0 * 1024.0),
                            built.index_ms,
                            built.live_count as f64 / built.index_ms.max(0.1)
                        );
                        _watch_guard = spawn_usn_watchers(&built.usn_seeds, &worker_tx);
                        if !built.usn_seeds.is_empty() {
                            let vols_s: String = built
                                .usn_seeds
                                .iter()
                                .map(|s| format!("{}:", s.letter))
                                .collect::<Vec<_>>()
                                .join(", ");
                            println!("[usn  ] Live USN journal watchers active on {}", vols_s);
                        }
                        index = Some(built);

                        while let Ok(more) = req_rx.try_recv() {
                            match more {
                                SearchCmd::Query { gen, text } => {
                                    last_query_gen = gen;
                                    last_query = text;
                                }
                                SearchCmd::UsnBatch { vol_idx, events } => {
                                    if let Some(idx) = &mut index {
                                        idx.apply_usn_events(vol_idx, &events);
                                    }
                                }
                                _ => {}
                            }
                        }
                    }

                    let mut usn_mutated = 0usize;
                    if !usn_batches.is_empty() {
                        if let Some(idx) = &mut index {
                            for (vol_idx, events) in &usn_batches {
                                usn_mutated += idx.apply_usn_events(*vol_idx, events);
                            }
                        }
                    }

                    let should_notify = need_build
                        || query_changed
                        || (usn_mutated > 0
                            && (!last_query.trim().is_empty()
                                || last_idle_notify.elapsed() >= Duration::from_millis(500)));

                    if !should_notify {
                        continue;
                    }

                    if let Some(idx) = &index {
                        let (hits, total_matches, query_ms) = if last_query.trim().is_empty() {
                            last_idle_notify = Instant::now();
                            (Vec::new(), 0, 0.0)
                        } else {
                            let res = idx.query(&last_query, &worker_gen, last_query_gen);
                            if worker_gen.load(Ordering::Acquire) != last_query_gen {
                                continue;
                            }
                            if query_changed {
                                println!(
                                    "[find ] {:<20} -> {:>6} matches in {:>5.2} ms (showing {})",
                                    last_query,
                                    res.1,
                                    res.2,
                                    res.0.len()
                                );
                            }
                            res
                        };

                        notify(SearchUpdate {
                            indexing: false,
                            index_ready: true,
                            is_mft: idx.is_mft,
                            total_indexed: idx.live_count,
                            index_ms: idx.index_ms,
                            mode_label: idx.mode_label.clone(),
                            query_gen: last_query_gen,
                            query_ms,
                            total_matches,
                            hits,
                        });
                    }
                }
            })
            .expect("failed to spawn search worker");

        Self {
            req_tx,
            res_rx,
            latest_gen,
        }
    }

    pub fn build_index(&self) {
        let _ = self.req_tx.send(SearchCmd::BuildIndex);
    }

    #[allow(dead_code)]
    pub fn prewarm_mft(&self) {
        let _ = self.req_tx.send(SearchCmd::PrewarmMft);
    }

    pub fn evict_index(&self) {
        let _ = self.req_tx.send(SearchCmd::EvictIndex);
    }

    pub fn query(&self, text: String) -> u64 {
        let gen = self.latest_gen.fetch_add(1, Ordering::AcqRel) + 1;
        let _ = self.req_tx.send(SearchCmd::Query { gen, text });
        gen
    }

    pub fn try_recv(&self) -> Option<SearchUpdate> {
        self.res_rx.try_recv().ok()
    }
}

pub struct SearchBenchReport {
    pub mode_label: String,
    pub live_entries: usize,
    pub index_ms: f64,
    pub heap_mb: f64,
    pub query_broad_ms: f64,
    pub query_broad_hits: usize,
    pub query_narrow_ms: f64,
    pub query_narrow_hits: usize,
}

pub fn run_search_bench() -> Option<SearchBenchReport> {
    let idx = build_whole_pc_index(false)?;
    let gen = AtomicU64::new(1);
    let (_, broad_hits, broad_ms) = idx.query("test", &gen, 1);
    let (_, narrow_hits, narrow_ms) = idx.query("beamng", &gen, 1);
    Some(SearchBenchReport {
        mode_label: idx.mode_label.clone(),
        live_entries: idx.live_count,
        index_ms: idx.index_ms,
        heap_mb: idx.mem_bytes() as f64 / (1024.0 * 1024.0),
        query_broad_ms: broad_ms,
        query_broad_hits: broad_hits,
        query_narrow_ms: narrow_ms,
        query_narrow_hits: narrow_hits,
    })
}

// --- Live USN Self-Test for --diag ---

pub struct UsnDiagReport {
    pub available: bool,
    pub skipped_reason: Option<String>,
    pub create_ok: bool,
    pub rename_ok: bool,
    pub delete_ok: bool,
    pub create_ms: f64,
    pub rename_ms: f64,
    pub delete_ms: f64,
    pub events_seen: usize,
}

fn dir_frn_of(path: &std::path::Path) -> Option<u64> {
    let wide: Vec<u16> = path
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        let h = CreateFileW(
            wide.as_ptr(),
            0,
            FILE_SHARE_ALL,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            std::ptr::null_mut(),
        );
        if h == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut info = ByHandleFileInformation::default();
        let ok = GetFileInformationByHandle(h, &mut info) != 0;
        CloseHandle(h);
        if !ok {
            return None;
        }
        let frn = (((info.n_file_index_high as u64) << 32) | (info.n_file_index_low as u64))
            & FRN_MASK;
        Some(frn)
    }
}

pub fn run_usn_self_test() -> UsnDiagReport {
    let mut rep = UsnDiagReport {
        available: false,
        skipped_reason: None,
        create_ok: false,
        rename_ok: false,
        delete_ok: false,
        create_ms: 0.0,
        rename_ms: 0.0,
        delete_ms: 0.0,
        events_seen: 0,
    };

    let pid = std::process::id();
    let test_dir = std::env::temp_dir().join(format!("fastfm_usn_test_{pid}"));
    let _ = std::fs::remove_dir_all(&test_dir);
    if std::fs::create_dir_all(&test_dir).is_err() {
        rep.skipped_reason = Some("Cannot create temp dir".into());
        return rep;
    }

    let dir_str = test_dir.to_string_lossy();
    let letter = dir_str
        .chars()
        .next()
        .filter(|c| c.is_ascii_alphabetic())
        .map(|c| c.to_ascii_uppercase())
        .unwrap_or('C');

    let Some(dir_frn) = dir_frn_of(&test_dir) else {
        let _ = std::fs::remove_dir_all(&test_dir);
        rep.skipped_reason = Some("Cannot query temp dir FRN".into());
        return rep;
    };

    let dev = format!("\\\\.\\{letter}:");
    let wide: Vec<u16> = dev.encode_utf16().chain(std::iter::once(0)).collect();
    let journal = unsafe {
        let h = CreateFileW(
            wide.as_ptr(),
            GENERIC_READ,
            FILE_SHARE_RW,
            std::ptr::null(),
            OPEN_EXISTING,
            0,
            std::ptr::null_mut(),
        );
        if h == INVALID_HANDLE_VALUE {
            Err(GetLastError())
        } else {
            let mut jdata = UsnJournalDataV0::default();
            let mut jb = 0u32;
            let ok = DeviceIoControl(
                h,
                FSCTL_QUERY_USN_JOURNAL,
                std::ptr::null(),
                0,
                &mut jdata as *mut UsnJournalDataV0 as *mut c_void,
                std::mem::size_of::<UsnJournalDataV0>() as u32,
                &mut jb,
                std::ptr::null_mut(),
            ) != 0;
            let err = if ok { 0 } else { GetLastError() };
            CloseHandle(h);
            if ok {
                Ok((jdata.usn_journal_id, jdata.next_usn))
            } else {
                Err(err)
            }
        }
    };

    let (journal_id, next_usn) = match journal {
        Ok(v) => v,
        Err(err) => {
            let _ = std::fs::remove_dir_all(&test_dir);
            rep.skipped_reason = Some(if err == ERROR_ACCESS_DENIED {
                "Requires Admin (elevated)".into()
            } else {
                format!("USN journal unavailable (err {err})")
            });
            return rep;
        }
    };

    rep.available = true;
    let mut frn_table = FrnTable::build(&[dir_frn], dir_frn);
    frn_table.insert(dir_frn, 0);
    let dir_name = test_dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "temp".into());
    let mut idx = SearchIndex {
        volumes: vec![format!("{letter}:\\")],
        mmap: None,
        base_dead: Vec::new(),
        names: dir_name.as_bytes().to_vec(),
        entries: vec![IndexEntry {
            parent_idx: ROOT_PARENT,
            name_off: 0,
            name_len: dir_name.len() as u16,
            vol_idx: 0,
            is_dir: 1,
        }],
        name_masks: vec![ascii_mask(dir_name.as_bytes())],
        frn_tables: vec![frn_table],
        live_count: 1,
        usn_seeds: Vec::new(),
        usn_applied: 0,
        is_mft: true,
        mode_label: "USN Self-Test".into(),
        index_ms: 0.0,
    };

    let Some(stop) = StopSignal::new() else {
        let _ = std::fs::remove_dir_all(&test_dir);
        rep.skipped_reason = Some("CreateEventW failed".into());
        return rep;
    };
    let (tx, rx) = mpsc::channel::<SearchCmd>();
    let seed = UsnVolumeSeed {
        vol_idx: 0,
        letter,
        journal_id,
        next_usn,
    };
    let stop_clone = Arc::clone(&stop);
    let handle = std::thread::spawn(move || usn_watcher_loop(seed, stop_clone, tx));
    let dummy_gen = AtomicU64::new(1);

    let wait_for = |idx: &mut SearchIndex,
                    events_seen: &mut usize,
                    pred: &dyn Fn(&SearchIndex) -> bool|
     -> Option<f64> {
        let t0 = Instant::now();
        let deadline = t0 + Duration::from_millis(2000);
        while Instant::now() < deadline {
            if pred(idx) {
                return Some(t0.elapsed().as_secs_f64() * 1000.0);
            }
            match rx.recv_timeout(Duration::from_millis(25)) {
                Ok(SearchCmd::UsnBatch { vol_idx, events }) => {
                    *events_seen += events.len();
                    idx.apply_usn_events(vol_idx, &events);
                    while let Ok(SearchCmd::UsnBatch { vol_idx: v2, events: e2 }) = rx.try_recv() {
                        *events_seen += e2.len();
                        idx.apply_usn_events(v2, &e2);
                    }
                    if pred(idx) {
                        return Some(t0.elapsed().as_secs_f64() * 1000.0);
                    }
                }
                Ok(_) => {}
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        None
    };

    let name_a = format!("fastfm_usn_probe_{pid}.tmp");
    let name_b = format!("fastfm_usn_renamed_{pid}.tmp");
    let path_a = test_dir.join(&name_a);
    let path_b = test_dir.join(&name_b);

    // 1. Live CREATE
    if std::fs::write(&path_a, b"usn_probe").is_ok() {
        if let Some(ms) = wait_for(&mut idx, &mut rep.events_seen, &|ix| {
            ix.query(&name_a, &dummy_gen, 1).1 == 1
        }) {
            rep.create_ok = true;
            rep.create_ms = ms;
        }
    }

    // 2. Live RENAME
    if rep.create_ok && std::fs::rename(&path_a, &path_b).is_ok() {
        if let Some(ms) = wait_for(&mut idx, &mut rep.events_seen, &|ix| {
            ix.query(&name_a, &dummy_gen, 1).1 == 0 && ix.query(&name_b, &dummy_gen, 1).1 == 1
        }) {
            rep.rename_ok = true;
            rep.rename_ms = ms;
        }
    }

    // 3. Live DELETE
    if rep.rename_ok && std::fs::remove_file(&path_b).is_ok() {
        if let Some(ms) = wait_for(&mut idx, &mut rep.events_seen, &|ix| {
            ix.query(&name_b, &dummy_gen, 1).1 == 0
        }) {
            rep.delete_ok = true;
            rep.delete_ms = ms;
        }
    }

    // Prove instant CancelIoEx shutdown
    stop.trigger();
    let _ = handle.join();
    let _ = std::fs::remove_dir_all(&test_dir);
    rep
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_frn_table_and_incremental_usn() {
        let mut t = FrnTable::build(&[100, 200], 200);
        assert_eq!(t.get(100), Some(0));
        assert_eq!(t.get(200), Some(1));
        t.offset_indices(10);
        assert_eq!(t.get(100), Some(10));
        assert_eq!(t.get(200), Some(11));

        // High sparse FRN uses overflow cleanly
        t.insert(9_999_999, 42);
        assert_eq!(t.get(9_999_999), Some(42));
        assert_eq!(t.remove(9_999_999), Some(42));
        assert_eq!(t.get(9_999_999), None);

        // Incremental create -> rename -> delete on SearchIndex
        let mut idx = SearchIndex {
            volumes: vec!["C:\\".into()],
            mmap: None,
            base_dead: Vec::new(),
            names: b"work".to_vec(),
            entries: vec![IndexEntry {
                parent_idx: ROOT_PARENT,
                name_off: 0,
                name_len: 4,
                vol_idx: 0,
                is_dir: 1,
            }],
            name_masks: vec![ascii_mask(b"work")],
            frn_tables: vec![FrnTable::build(&[50], 50)],
            live_count: 1,
            usn_seeds: Vec::new(),
            usn_applied: 0,
            is_mft: true,
            mode_label: "test".into(),
            index_ms: 0.0,
        };
        let gen = AtomicU64::new(1);

        idx.apply_usn_events(
            0,
            &[UsnEvent::Upsert {
                frn: 51,
                parent_frn: 50,
                name: "alpha.rs".into(),
                is_dir: false,
            }],
        );
        assert_eq!(idx.live_count, 2);
        assert_eq!(idx.query("alpha.rs", &gen, 1).1, 1);

        idx.apply_usn_events(
            0,
            &[UsnEvent::Upsert {
                frn: 51,
                parent_frn: 50,
                name: "beta.rs".into(),
                is_dir: false,
            }],
        );
        assert_eq!(idx.live_count, 2);
        assert_eq!(idx.query("alpha.rs", &gen, 1).1, 0);
        assert_eq!(idx.query("beta.rs", &gen, 1).1, 1);

        idx.apply_usn_events(0, &[UsnEvent::Delete { frn: 51 }]);
        assert_eq!(idx.live_count, 1);
        assert_eq!(idx.query("beta.rs", &gen, 1).1, 0);
    }
}












