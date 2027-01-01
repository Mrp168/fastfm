use crate::archive;
use crate::model::{DirListing, SortKey};
use crate::ops;
use crate::scanner::Scanner;
use crate::search;
use std::ffi::c_void;
use std::fmt::Write as _;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Instant;

#[repr(C)]
#[derive(Default)]
struct ProcessMemoryCountersEx2 {
    cb: u32,
    page_fault_count: u32,
    peak_working_set_size: usize,
    working_set_size: usize,
    quota_peak_paged_pool_usage: usize,
    quota_paged_pool_usage: usize,
    quota_peak_non_paged_pool_usage: usize,
    quota_non_paged_pool_usage: usize,
    pagefile_usage: usize,
    peak_pagefile_usage: usize,
    private_usage: usize,
    private_working_set_size: usize,
    shared_commit_usage: u64,
}

#[link(name = "kernel32")]
#[allow(non_snake_case)]
extern "system" {
    fn GetCurrentProcess() -> *mut c_void;
    fn K32GetProcessMemoryInfo(
        process: *mut c_void,
        ppsmem_counters: *mut c_void,
        cb: u32,
    ) -> i32;
}

/// Returns (private_working_set_mb, total_working_set_mb, private_commit_mb)
fn memory_snapshot_mb() -> (f64, f64, f64) {
    const MB: f64 = 1024.0 * 1024.0;
    let mut ex2 = ProcessMemoryCountersEx2 {
        cb: std::mem::size_of::<ProcessMemoryCountersEx2>() as u32,
        ..Default::default()
    };
    let ok = unsafe {
        K32GetProcessMemoryInfo(
            GetCurrentProcess(),
            &mut ex2 as *mut ProcessMemoryCountersEx2 as *mut c_void,
            ex2.cb,
        ) != 0
    };
    if ok && ex2.private_working_set_size > 0 {
        return (
            ex2.private_working_set_size as f64 / MB,
            ex2.working_set_size as f64 / MB,
            ex2.private_usage as f64 / MB,
        );
    }
    // Fallback to PROCESS_MEMORY_COUNTERS_EX (80 bytes on x64)
    ex2.cb = 80;
    unsafe {
        let _ = K32GetProcessMemoryInfo(
            GetCurrentProcess(),
            &mut ex2 as *mut ProcessMemoryCountersEx2 as *mut c_void,
            ex2.cb,
        );
    }
    (
        ex2.private_usage as f64 / MB,
        ex2.working_set_size as f64 / MB,
        ex2.private_usage as f64 / MB,
    )
}

fn create_files_parallel(dir: &Path, count: usize, payload: &[u8]) -> f64 {
    let t0 = Instant::now();
    let _ = fs::create_dir_all(dir);
    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .min(8);
    let next = AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..threads {
            let next_ref = &next;
            s.spawn(move || loop {
                let i = next_ref.fetch_add(1, Ordering::Relaxed);
                if i >= count {
                    break;
                }
                let p = dir.join(format!("bench_file_{i:06}.dat"));
                if let Ok(mut f) = fs::File::create(&p) {
                    if !payload.is_empty() {
                        let _ = f.write_all(payload);
                    }
                }
            });
        }
    });
    t0.elapsed().as_secs_f64() * 1000.0
}

fn remove_flat_dir_parallel(dir: &Path) {
    let Ok(rd) = fs::read_dir(dir) else {
        let _ = fs::remove_dir_all(dir);
        return;
    };
    let mut files = Vec::new();
    let mut subdirs = Vec::new();
    for entry in rd.flatten() {
        let p = entry.path();
        if entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
            subdirs.push(p);
        } else {
            files.push(p);
        }
    }
    for sub in subdirs {
        remove_flat_dir_parallel(&sub);
    }
    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .min(8);
    let next = AtomicUsize::new(0);
    let files_ref = &files;
    std::thread::scope(|s| {
        for _ in 0..threads {
            let next_ref = &next;
            s.spawn(move || loop {
                let i = next_ref.fetch_add(1, Ordering::Relaxed);
                if i >= files_ref.len() {
                    break;
                }
                let _ = fs::remove_file(&files_ref[i]);
            });
        }
    });
    let _ = fs::remove_dir_all(dir);
}

fn median(mut v: Vec<f64>) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    v[v.len() / 2]
}

pub fn run_speed_benchmark() -> i32 {
    let mut rpt = String::with_capacity(4096);
    let pid = std::process::id();
    let root = std::env::temp_dir().join(format!("fastfm_bench_{pid}"));
    let _ = fs::remove_dir_all(&root);
    if let Err(e) = fs::create_dir_all(&root) {
        eprintln!("Failed to create benchmark dir {}: {e}", root.display());
        return 1;
    }

    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    let (init_priv, init_ws, _) = memory_snapshot_mb();

    let _ = writeln!(rpt, "=== fastfm vs. RustyFiles / Arke / Explorer Speed Suite ===");
    let _ = writeln!(rpt, "CPU Threads  : {threads}");
    let _ = writeln!(rpt, "Work Dir     : {}", root.display());
    let _ = writeln!(
        rpt,
        "Initial RAM  : {:.2} MB Private WS ({:.2} MB Total WS)",
        init_priv, init_ws
    );
    let _ = writeln!(rpt);
    print!("{rpt}");

    let mut scanner = match Scanner::new() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("Scanner::new failed: {e}");
            let _ = fs::remove_dir_all(&root);
            return 1;
        }
    };
    let dummy_gen = AtomicU64::new(0);

    // ------------------------------------------------------------------
    // B1: Open empty folder (5x median)
    // ------------------------------------------------------------------
    let empty_dir = root.join("empty");
    let _ = fs::create_dir_all(&empty_dir);
    let empty_str = empty_dir.to_string_lossy().into_owned();
    let mut b1_times = Vec::with_capacity(5);
    let mut listing = DirListing::with_capacity(1024);
    for _ in 0..5 {
        let t0 = Instant::now();
        let _ = scanner.scan_into_cancellable(&empty_str, &mut listing, &dummy_gen, 0);
        listing.reset_view();
        listing.sort_view_parallel(SortKey::Name, true);
        b1_times.push(t0.elapsed().as_secs_f64() * 1000.0);
    }
    let b1_med = median(b1_times);
    let line = format!(
        "[B1] Open Empty Folder (5x med)  | fastfm: {:7.2} ms  (RustyFiles: 52 ms | Arke: 74 ms | Explorer: 972 ms)",
        b1_med
    );
    println!("{line}");
    let _ = writeln!(rpt, "{line}");

    // ------------------------------------------------------------------
    // B2: Open 100,000-file folder (3x median) + Private Working Set
    // ------------------------------------------------------------------
    let dir_100k = root.join("folder_100k");
    println!("     Setting up 100,000 files...");
    let setup_100k_ms = create_files_parallel(&dir_100k, 100_000, &[]);
    let dir_100k_str = dir_100k.to_string_lossy().into_owned();
    let mut b2_scan = Vec::with_capacity(3);
    let mut b2_sort = Vec::with_capacity(3);
    let mut b2_total = Vec::with_capacity(3);
    let mut listing_100k = DirListing::with_capacity(100_000);
    for _ in 0..3 {
        let t0 = Instant::now();
        let _ = scanner.scan_into_cancellable(&dir_100k_str, &mut listing_100k, &dummy_gen, 0);
        let t_scan = t0.elapsed().as_secs_f64() * 1000.0;
        let ts = Instant::now();
        listing_100k.reset_view();
        listing_100k.sort_view_parallel(SortKey::Name, true);
        let t_sort = ts.elapsed().as_secs_f64() * 1000.0;
        b2_scan.push(t_scan);
        b2_sort.push(t_sort);
        b2_total.push(t_scan + t_sort);
    }
    let tf = Instant::now();
    listing_100k.filter_view("05000");
    let filter_100k_ms = tf.elapsed().as_secs_f64() * 1000.0;
    let filter_100k_hits = listing_100k.view.len();
    let (ram_100k_priv, ram_100k_ws, _) = memory_snapshot_mb();
    let count_100k = listing_100k.len();
    drop(listing_100k);

    let b2_scan_med = median(b2_scan);
    let b2_sort_med = median(b2_sort);
    let b2_tot_med = median(b2_total);
    let line = format!(
        "[B2] Open 100k Files (3x med)    | fastfm: {:7.2} ms  (scan {:.2} ms + sort {:.2} ms | {} files | setup {:.0} ms)",
        b2_tot_med, b2_scan_med, b2_sort_med, count_100k, setup_100k_ms
    );
    println!("{line}");
    let _ = writeln!(rpt, "{line}");
    let line = format!(
        "     100k Private RAM & Filter   | RAM: {:.2} MB PrivWS ({:.2} MB TotalWS) | filter '05000': {:.2} ms ({} hits)",
        ram_100k_priv, ram_100k_ws, filter_100k_ms, filter_100k_hits
    );
    println!("{line}");
    let _ = writeln!(rpt, "{line}");
    remove_flat_dir_parallel(&dir_100k);

    // ------------------------------------------------------------------
    // B3: Copy 10,000 small files (4 KB each = ~40 MB)
    // ------------------------------------------------------------------
    let copy_src = root.join("copy_10k_src");
    let copy_dst = root.join("copy_10k_dst");
    let _ = fs::create_dir_all(&copy_dst);
    let payload_4k = vec![0x5Au8; 4096];
    println!("     Setting up 10,000 small files (4 KB each)...");
    let _ = create_files_parallel(&copy_src, 10_000, &payload_4k);
    let copy_sum = ops::bench_parallel_copy(std::slice::from_ref(&copy_src), &copy_dst);
    let copy_sec = copy_sum.elapsed_ms / 1000.0;
    let line = format!(
        "[B3] Copy 10k Small Files (4KB)  | fastfm: {:7.2} s   ({:.0} ms | {} files | {}T | err {}) (RustyFiles: 1.0 s | Explorer: 17.0 s)",
        copy_sec, copy_sum.elapsed_ms, copy_sum.files, copy_sum.threads, copy_sum.errors
    );
    println!("{line}");
    let _ = writeln!(rpt, "{line}");
    remove_flat_dir_parallel(&copy_dst);

    // ------------------------------------------------------------------
    // B4: Compress & Extract 10,000-file ZIP
    // ------------------------------------------------------------------
    let zip_path = root.join("bench_10k.zip");
    let zip_out = root.join("zip_10k_out");
    let _ = fs::create_dir_all(&zip_out);
    let prog_zip = ops::bench_progress();
    let comp_sum =
        archive::compress_to_zip_parallel(std::slice::from_ref(&copy_src), &zip_path, false, &prog_zip);
    let prog_ext = ops::bench_progress();
    let ext_sum = archive::extract_archive_parallel(&zip_path, &zip_out, &prog_ext);
    let ext_sec = ext_sum.elapsed_ms / 1000.0;
    let line = format!(
        "[B4] Extract 10k-File ZIP        | fastfm: {:7.2} s   ({:.0} ms | {} files | {}T | err {}) (RustyFiles: 3.2 s | Explorer: 26.2 s)",
        ext_sec, ext_sum.elapsed_ms, ext_sum.files, ext_sum.threads, ext_sum.errors
    );
    println!("{line}");
    let _ = writeln!(rpt, "{line}");
    let line = format!(
        "     Compress 10k-File ZIP       | fastfm: {:7.2} s   ({:.0} ms | {} files | {}T | err {})",
        comp_sum.elapsed_ms / 1000.0,
        comp_sum.elapsed_ms,
        comp_sum.files,
        comp_sum.threads,
        comp_sum.errors
    );
    println!("{line}");
    let _ = writeln!(rpt, "{line}");
    remove_flat_dir_parallel(&copy_src);
    remove_flat_dir_parallel(&zip_out);
    let _ = fs::remove_file(&zip_path);

    // ------------------------------------------------------------------
    // B5: Whole-PC MFT + Mmap Search Benchmark
    // ------------------------------------------------------------------
    println!("     Running Whole-PC MFT + Mmap Search benchmark...");
    if let Some(sb) = search::run_search_bench() {
        let (ram_mft_priv, ram_mft_ws, _) = memory_snapshot_mb();
        let line = format!(
            "[B5] Whole-PC Search ({}) | build: {:.1} ms ({} entries, {:.1} MB heap) | query 'test': {:.2} ms ({} hits) | 'beamng': {:.2} ms ({} hits)",
            sb.mode_label,
            sb.index_ms,
            sb.live_entries,
            sb.heap_mb,
            sb.query_broad_ms,
            sb.query_broad_hits,
            sb.query_narrow_ms,
            sb.query_narrow_hits
        );
        println!("{line}");
        let _ = writeln!(rpt, "{line}");
        let line = format!(
            "     Post-Search RAM             | {:.2} MB PrivWS ({:.2} MB TotalWS) (RustyFiles: 53 ms on 123k files)",
            ram_mft_priv, ram_mft_ws
        );
        println!("{line}");
        let _ = writeln!(rpt, "{line}");
    } else {
        println!("[B5] Whole-PC Search             | skipped (index build returned None)");
    }

    // Final cleanup
    remove_flat_dir_parallel(&root);
    let (end_priv, end_ws, _) = memory_snapshot_mb();
    let line = format!(
        "\nDone. Final RAM: {:.2} MB PrivWS ({:.2} MB TotalWS) | Saved bench_report.txt",
        end_priv, end_ws
    );
    println!("{line}");
    let _ = writeln!(rpt, "{line}");
    let _ = fs::write("bench_report.txt", &rpt);
    0
}

