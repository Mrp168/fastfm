use crate::archive::{scan_archive_dir, split_archive_path};
use crate::model::{DirListing, SortKey};
use crate::scanner::{ScanOutcome, Scanner};
use std::collections::{HashMap, VecDeque};
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::atomic::{AtomicIsize, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Instant;
use windows::Win32::Foundation::HWND;

pub const WM_APP_SCAN_DONE: u32 = 0x8000 + 1;

#[link(name = "user32")]
#[allow(non_snake_case)]
extern "system" {
    fn PostMessageW(hwnd: *mut c_void, msg: u32, wparam: usize, lparam: isize) -> i32;
}

struct ScanRequest {
    tab_id: u64,
    gen: u64,
    tab_gen: Arc<AtomicU64>,
    dir: PathBuf,
    sort_key: SortKey,
    sort_asc: bool,
    preserve_view: bool,
}

pub struct ScanResult {
    pub tab_id: u64,
    pub gen: u64,
    pub dir: PathBuf,
    pub preserve_view: bool,
    pub outcome: Result<ScanPayload, String>,
}

pub struct ScanPayload {
    pub listing: DirListing,
    pub syscalls: u64,
    pub scan_ms: f64,
    pub sort_ms: f64,
    pub is_zip: bool,
    pub is_recycle: bool,
    pub recycle_meta: Vec<crate::recycle::RecycleItemMeta>,
}

pub struct IoWorker {
    hwnd_raw: Arc<AtomicIsize>,
    tab_gens: Arc<Mutex<HashMap<u64, Arc<AtomicU64>>>>,
    req_tx: mpsc::Sender<ScanRequest>,
    res_rx: mpsc::Receiver<ScanResult>,
    recycle_tx: mpsc::Sender<DirListing>,
}

impl IoWorker {
    pub fn spawn_early() -> Self {
        let hwnd_raw = Arc::new(AtomicIsize::new(0));
        let worker_hwnd = Arc::clone(&hwnd_raw);
        let tab_gens = Arc::new(Mutex::new(HashMap::new()));

        let (req_tx, req_rx) = mpsc::channel::<ScanRequest>();
        let (res_tx, res_rx) = mpsc::channel::<ScanResult>();
        let (recycle_tx, recycle_rx) = mpsc::channel::<DirListing>();

        std::thread::Builder::new()
            .name("fastfm-io".into())
            .spawn(move || {
                let mut scanner = Scanner::new().expect("failed to init NtQueryDirectoryFileEx");
                let mut spare: Option<DirListing> = Some(DirListing::with_capacity(1024));
                let mut pending: VecDeque<ScanRequest> = VecDeque::new();

                loop {
                    if pending.is_empty() {
                        let Ok(first) = req_rx.recv() else { break };
                        pending.push_back(first);
                    }
                    // Coalesce burst requests per tab_id without dropping another pane's scan
                    while let Ok(more) = req_rx.try_recv() {
                        if let Some(pos) = pending.iter().position(|r| r.tab_id == more.tab_id) {
                            pending[pos] = more;
                        } else {
                            pending.push_back(more);
                        }
                    }

                    let Some(req) = pending.pop_front() else {
                        continue;
                    };
                    if req.tab_gen.load(Ordering::Acquire) != req.gen {
                        continue;
                    }

                    while let Ok(buf) = recycle_rx.try_recv() {
                        spare = Some(buf);
                    }
                    let mut listing = spare
                        .take()
                        .unwrap_or_else(|| DirListing::with_capacity(1024));

                    let t_scan = Instant::now();
                    let outcome = if crate::recycle::is_recycle_bin_path(&req.dir) {
                        match crate::recycle::scan_recycle_bin(&mut listing) {
                            Ok((recycle_meta, scanned)) => {
                                let scan_ms = t_scan.elapsed().as_secs_f64() * 1000.0;
                                let t_sort = Instant::now();
                                listing.sort_view_parallel(req.sort_key, req.sort_asc);
                                let sort_ms = t_sort.elapsed().as_secs_f64() * 1000.0;
                                Ok(ScanPayload {
                                    listing,
                                    syscalls: scanned,
                                    scan_ms,
                                    sort_ms,
                                    is_zip: false,
                                    is_recycle: true,
                                    recycle_meta,
                                })
                            }
                            Err(err) => {
                                spare = Some(listing);
                                Err(err)
                            }
                        }
                    } else if let Some((zip_file, inner_dir)) = split_archive_path(&req.dir) {
                        match scan_archive_dir(&zip_file, &inner_dir, &mut listing) {
                            Ok(cd_entries) => {
                                let scan_ms = t_scan.elapsed().as_secs_f64() * 1000.0;
                                let t_sort = Instant::now();
                                listing.sort_view_parallel(req.sort_key, req.sort_asc);
                                let sort_ms = t_sort.elapsed().as_secs_f64() * 1000.0;
                                Ok(ScanPayload {
                                    listing,
                                    syscalls: cd_entries,
                                    scan_ms,
                                    sort_ms,
                                    is_zip: true,
                                    is_recycle: false,
                                    recycle_meta: Vec::new(),
                                })
                            }
                            Err(err) => {
                                spare = Some(listing);
                                Err(err)
                            }
                        }
                    } else {
                        let dir_str = req.dir.to_string_lossy();
                        match scanner.scan_into_cancellable(
                            &dir_str,
                            &mut listing,
                            &req.tab_gen,
                            req.gen,
                        ) {
                            Ok(ScanOutcome::Cancelled) => {
                                spare = Some(listing);
                                continue;
                            }
                            Ok(ScanOutcome::Completed(syscalls)) => {
                                let scan_ms = t_scan.elapsed().as_secs_f64() * 1000.0;
                                if req.tab_gen.load(Ordering::Acquire) != req.gen {
                                    spare = Some(listing);
                                    continue;
                                }
                                let t_sort = Instant::now();
                                listing.sort_view_parallel(req.sort_key, req.sort_asc);
                                let sort_ms = t_sort.elapsed().as_secs_f64() * 1000.0;
                                if req.tab_gen.load(Ordering::Acquire) != req.gen {
                                    spare = Some(listing);
                                    continue;
                                }
                                Ok(ScanPayload {
                                    listing,
                                    syscalls,
                                    scan_ms,
                                    sort_ms,
                                    is_zip: false,
                                    is_recycle: false,
                                    recycle_meta: Vec::new(),
                                })
                            }
                            Err(err) => {
                                spare = Some(listing);
                                Err(err)
                            }
                        }
                    };

                    let _ = res_tx.send(ScanResult {
                        tab_id: req.tab_id,
                        gen: req.gen,
                        dir: req.dir,
                        preserve_view: req.preserve_view,
                        outcome,
                    });

                    let h = worker_hwnd.load(Ordering::Acquire);
                    if h != 0 {
                        unsafe {
                            PostMessageW(h as *mut c_void, WM_APP_SCAN_DONE, 0, 0);
                        }
                    }
                }
            })
            .expect("failed to spawn io worker");

        Self {
            hwnd_raw,
            tab_gens,
            req_tx,
            res_rx,
            recycle_tx,
        }
    }

    pub fn set_hwnd(&self, hwnd: HWND) {
        self.hwnd_raw.store(hwnd.0 as isize, Ordering::Release);
    }

    pub fn request_scan(
        &self,
        tab_id: u64,
        dir: PathBuf,
        sort_key: SortKey,
        sort_asc: bool,
        preserve_view: bool,
    ) -> u64 {
        let tab_gen = {
            let mut map = self.tab_gens.lock().unwrap();
            Arc::clone(map.entry(tab_id).or_insert_with(|| Arc::new(AtomicU64::new(0))))
        };
        let gen = tab_gen.fetch_add(1, Ordering::AcqRel) + 1;
        let _ = self.req_tx.send(ScanRequest {
            tab_id,
            gen,
            tab_gen,
            dir,
            sort_key,
            sort_asc,
            preserve_view,
        });
        gen
    }

    pub fn try_recv(&self) -> Option<ScanResult> {
        self.res_rx.try_recv().ok()
    }

    pub fn recycle(&self, listing: DirListing) {
        let _ = self.recycle_tx.send(listing);
    }
}


