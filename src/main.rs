#![cfg_attr(all(not(debug_assertions), not(test)), windows_subsystem = "windows")]

mod archive;
mod bench;
mod config;
mod conflict;
mod ctxmenu;
mod dirsize;
mod dnd;
mod history;
mod icons;
mod menu;
mod model;
mod ops;
mod preview;
mod recycle;
mod scanner;
mod search;
mod session;
mod settings_ui;
mod shell_int;
mod sidebar;
mod ui;
mod watcher;
mod win_e_hook;
mod worker;

fn attach_parent_console_if_needed() {
    #[cfg(windows)]
    {
        const ATTACH_PARENT_PROCESS: u32 = 0xFFFF_FFFF;
        const STD_OUTPUT_HANDLE: u32 = (-11i32) as u32;
        const FILE_TYPE_UNKNOWN: u32 = 0;

        #[link(name = "kernel32")]
        #[allow(non_snake_case)]
        extern "system" {
            fn GetStdHandle(nStdHandle: u32) -> *mut std::ffi::c_void;
            fn GetFileType(hFile: *mut std::ffi::c_void) -> u32;
            fn AttachConsole(dwProcessId: u32) -> i32;
        }

        unsafe {
            let h_out = GetStdHandle(STD_OUTPUT_HANDLE);
            let redirected = !h_out.is_null()
                && (h_out as isize) != -1
                && GetFileType(h_out) != FILE_TYPE_UNKNOWN;
            if !redirected {
                let _ = AttachConsole(ATTACH_PARENT_PROCESS);
            }
        }
    }
}

fn exit_cli(code: i32) -> ! {
    use std::io::Write;
    let _ = std::io::stdout().flush();
    let _ = std::io::stderr().flush();
    std::process::exit(code);
}

#[cfg(windows)]
#[repr(C)]
struct ProcessEntry32W {
    dw_size: u32,
    cnt_usage: u32,
    th32_process_id: u32,
    th32_default_heap_id: usize,
    th32_module_id: u32,
    cnt_threads: u32,
    th32_parent_process_id: u32,
    pc_pri_class_base: i32,
    dw_flags: u32,
    sz_exe_file: [u16; 260],
}

#[cfg(windows)]
fn normalize_exe_cmp(path: &str) -> String {
    path.strip_prefix(r"\\?\").unwrap_or(path).to_lowercase()
}

/// Gracefully closes all other running fastfm.exe processes launched from the
/// same executable path (excluding this process), falling back to termination
/// if any window fails to exit within 1.5s so MSI never hits file locks.
#[cfg(windows)]
fn stop_sibling_fastfm_processes() {
    use std::ffi::c_void;

    const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
    const PROCESS_TERMINATE: u32 = 0x0001;
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const WAIT_OBJECT_0: u32 = 0;
    const WM_CLOSE: u32 = 0x0010;
    const INVALID_HANDLE: *mut c_void = (-1isize) as *mut c_void;

    #[link(name = "kernel32")]
    #[allow(non_snake_case)]
    extern "system" {
        fn GetCurrentProcessId() -> u32;
        fn CreateToolhelp32Snapshot(dwFlags: u32, th32ProcessID: u32) -> *mut c_void;
        fn Process32FirstW(hSnapshot: *mut c_void, lppe: *mut ProcessEntry32W) -> i32;
        fn Process32NextW(hSnapshot: *mut c_void, lppe: *mut ProcessEntry32W) -> i32;
        fn OpenProcess(dwDesiredAccess: u32, bInheritHandle: i32, dwProcessId: u32) -> *mut c_void;
        fn QueryFullProcessImageNameW(
            hProcess: *mut c_void,
            dwFlags: u32,
            lpExeName: *mut u16,
            lpdwSize: *mut u32,
        ) -> i32;
        fn WaitForSingleObject(hHandle: *mut c_void, dwMilliseconds: u32) -> u32;
        fn TerminateProcess(hProcess: *mut c_void, uExitCode: u32) -> i32;
        fn CloseHandle(hObject: *mut c_void) -> i32;
    }

    #[link(name = "user32")]
    #[allow(non_snake_case)]
    extern "system" {
        fn EnumWindows(
            lpEnumFunc: unsafe extern "system" fn(*mut c_void, isize) -> i32,
            lParam: isize,
        ) -> i32;
        fn GetWindowThreadProcessId(hWnd: *mut c_void, lpdwProcessId: *mut u32) -> u32;
        fn PostMessageW(hWnd: *mut c_void, Msg: u32, wParam: usize, lParam: isize) -> i32;
    }

    unsafe extern "system" fn close_matching_window(hwnd: *mut c_void, lparam: isize) -> i32 {
        let pids = &*(lparam as *const Vec<u32>);
        let mut wpid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut wpid);
        if pids.contains(&wpid) {
            let _ = PostMessageW(hwnd, WM_CLOSE, 0, 0);
        }
        1
    }

    let Ok(cur_exe) = std::env::current_exe() else {
        return;
    };
    let target_norm = normalize_exe_cmp(&cur_exe.to_string_lossy());

    unsafe {
        let my_pid = GetCurrentProcessId();
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap.is_null() || snap == INVALID_HANDLE {
            return;
        }

        let mut matched: Vec<(u32, *mut c_void)> = Vec::new();
        let mut pe = ProcessEntry32W {
            dw_size: std::mem::size_of::<ProcessEntry32W>() as u32,
            cnt_usage: 0,
            th32_process_id: 0,
            th32_default_heap_id: 0,
            th32_module_id: 0,
            cnt_threads: 0,
            th32_parent_process_id: 0,
            pc_pri_class_base: 0,
            dw_flags: 0,
            sz_exe_file: [0u16; 260],
        };

        if Process32FirstW(snap, &mut pe) != 0 {
            loop {
                let pid = pe.th32_process_id;
                if pid != 0 && pid != my_pid {
                    let h = OpenProcess(
                        PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE | SYNCHRONIZE,
                        0,
                        pid,
                    );
                    if !h.is_null() {
                        let mut buf = [0u16; 1024];
                        let mut len = buf.len() as u32;
                        let is_match = if QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len) != 0 {
                            let p = String::from_utf16_lossy(&buf[..len as usize]);
                            normalize_exe_cmp(&p) == target_norm
                        } else {
                            false
                        };
                        if is_match {
                            matched.push((pid, h));
                        } else {
                            CloseHandle(h);
                        }
                    }
                }
                if Process32NextW(snap, &mut pe) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);

        if matched.is_empty() {
            return;
        }

        let pids: Vec<u32> = matched.iter().map(|(pid, _)| *pid).collect();
        let _ = EnumWindows(close_matching_window, (&pids as *const Vec<u32>) as isize);

        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(1500);
        let mut alive: Vec<*mut c_void> = matched.into_iter().map(|(_, h)| h).collect();

        while !alive.is_empty() && std::time::Instant::now() < deadline {
            alive.retain(|&h| {
                if WaitForSingleObject(h, 0) == WAIT_OBJECT_0 {
                    CloseHandle(h);
                    false
                } else {
                    true
                }
            });
            if !alive.is_empty() {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }

        for h in alive {
            let _ = TerminateProcess(h, 0);
            let _ = WaitForSingleObject(h, 1000);
            CloseHandle(h);
        }
    }
}

#[cfg(all(test, windows, target_pointer_width = "64"))]
#[test]
fn process_entry_32w_abi_size() {
    assert_eq!(std::mem::size_of::<ProcessEntry32W>(), 568);
}

fn main() {
    let args: Vec<String> = std::env::args().collect();

    if args.iter().any(|a| a == "--win-e-hook") {
        win_e_hook::run_hook_loop();
    }

    if args.iter().any(|a| a == "--msi-uninstall") {
        win_e_hook::stop_hook_daemon();
        #[cfg(windows)]
        stop_sibling_fastfm_processes();
        let _ = shell_int::uninstall_default_file_manager();
        let _ = shell_int::uninstall_shell_menu();
        let _ = std::fs::remove_dir_all(std::env::temp_dir().join("fastfm_recycle_preview"));
        exit_cli(0);
    }

    if args.iter().any(|a| a == "--msi-stop") {
        win_e_hook::stop_hook_daemon();
        #[cfg(windows)]
        stop_sibling_fastfm_processes();
        exit_cli(0);
    }

    if args.iter().any(|a| a == "--msi-post-install") {
        let exe = std::env::current_exe().unwrap_or_else(|_| std::path::PathBuf::from("fastfm.exe"));
        if !args.iter().any(|a| a == "--diag") && shell_int::is_default_file_manager() {
            win_e_hook::restart_hook_daemon(&exe);
        }
        exit_cli(0);
    }

    if args.iter().skip(1).any(|a| a.starts_with("--") || a == "-h" || a == "-V") {
        attach_parent_console_if_needed();
    }

    if args.iter().any(|a| a == "--install-shell" || a == "--install-menu") {
        let exe = std::env::current_exe().unwrap_or_else(|_| std::path::PathBuf::from("fastfm.exe"));
        match shell_int::install_shell_menu(&exe) {
            Ok(()) => println!("Installed Explorer context menu: 'Open in fastfm' ({})", exe.display()),
            Err(e) => {
                eprintln!("fastfm --install-shell error: {e}");
                exit_cli(1);
            }
        }
        exit_cli(0);
    }

    if args.iter().any(|a| a == "--uninstall-shell" || a == "--uninstall-menu") {
        match shell_int::uninstall_shell_menu() {
            Ok(()) => println!("Removed Explorer context menu: 'Open in fastfm'"),
            Err(e) => {
                eprintln!("fastfm --uninstall-shell error: {e}");
                exit_cli(1);
            }
        }
        exit_cli(0);
    }

    if args.iter().any(|a| a == "--set-default-fm") {
        let exe = std::env::current_exe().unwrap_or_else(|_| std::path::PathBuf::from("fastfm.exe"));
        match shell_int::install_default_file_manager(&exe) {
            Ok(()) => println!(
                "Registered fastfm as default Windows file manager (Folder, Drive, Win+E): {}",
                exe.display()
            ),
            Err(e) => {
                eprintln!("fastfm --set-default-fm error: {e}");
                exit_cli(1);
            }
        }
        exit_cli(0);
    }

    if args.iter().any(|a| a == "--unset-default-fm") {
        match shell_int::uninstall_default_file_manager() {
            Ok(()) => println!("Restored Windows File Explorer as default file manager."),
            Err(e) => {
                eprintln!("fastfm --unset-default-fm error: {e}");
                exit_cli(1);
            }
        }
        exit_cli(0);
    }

    if args.iter().any(|a| a == "--default-fm-status") {
        println!(
            "Default file manager: {} | Context menu: {}",
            shell_int::is_default_file_manager(),
            shell_int::is_shell_menu_installed()
        );
        exit_cli(0);
    }

    if args.iter().any(|a| a == "--bench") {
        exit_cli(bench::run_speed_benchmark());
    }

    if let Some(pos) = args.iter().position(|a| a == "--bench-copy10k") {
        let custom_dir = args.get(pos + 1).filter(|a| !a.starts_with("--")).map(String::as_str);
        exit_cli(run_bench_copy_10k(custom_dir));
    }

    if let Some(pos) = args.iter().position(|a| a == "--bench-threads") {
        let custom_dir = args.get(pos + 1).filter(|a| !a.starts_with("--")).map(String::as_str);
        exit_cli(run_bench_thread_sweep(custom_dir));
    }

    let (mut dir, select_item) = shell_int::parse_cli_target(&args);

    // Handle browsable Windows shell namespaces (This PC, User's Files, Home) natively
    if !dir.is_empty() && !select_item {
        if let Some(mapped) = shell_int::resolve_shell_namespace(&dir) {
            dir = mapped;
        }
    }

    // Safety net: pass Windows virtual namespaces (Control Panel, Recycle Bin, etc.) back to Explorer
    if !dir.is_empty() && !select_item && shell_int::is_windows_virtual_path(&dir) {
        shell_int::forward_to_explorer(&dir);
        return;
    }

    // If a folder or file-to-select was passed and fastfm is already open, forward via WM_COPYDATA
    if !dir.is_empty() && shell_int::try_forward_to_existing_ex(&dir, select_item) {
        return;
    }

    let launch_arg = if select_item && !dir.is_empty() {
        format!("select:{dir}")
    } else {
        dir
    };

    if !args.iter().any(|a| a == "--diag") && shell_int::is_default_file_manager() {
        let exe = std::env::current_exe().unwrap_or_else(|_| std::path::PathBuf::from("fastfm.exe"));
        win_e_hook::start_hook_daemon(&exe);
    }

    if let Err(e) = ui::run(&launch_arg) {
        eprintln!("fastfm error: {e}");
    }
}





fn run_bench_copy_10k(custom_root: Option<&str>) -> i32 {
    use std::fs::{self, File};
    use std::io::Write;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let base = custom_root
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("fastfm_bench_copy10k");
    let _ = fs::remove_dir_all(&base);
    if let Err(e) = fs::create_dir_all(&base) {
        eprintln!("Failed to create bench dir: {e}");
        return 1;
    }

    let exts = [".txt", ".rs", ".json", ".png", ".log", ".zip", ".md", ".ini"];
    let payload_4k = vec![b'A'; 4096];
    let modes = [
        ("NtCreateFile (full)", ops::CopyBenchMode::NtFull, "dst_nt_full"),
        ("NtCreateFile (0B skip)", ops::CopyBenchMode::NtSkipZero, "dst_nt_skip0"),
        ("NtCreateFile (no time)", ops::CopyBenchMode::NtNoTime, "dst_nt_notime"),
        ("CopyFileExW (Win32)", ops::CopyBenchMode::CopyFileEx, "dst_copyfileex"),
    ];

    // Tiny warmup so thread/page-fault startup does not skew Mode 1
    {
        let w_src = base.join("_warm_src");
        let w_dst = base.join("_warm_dst");
        let _ = fs::create_dir_all(&w_src);
        let _ = fs::create_dir_all(&w_dst);
        for i in 0..100usize {
            let _ = File::create(w_src.join(format!("w_{i:03}.txt")));
        }
        let _ = ops::bench_parallel_copy_mode(std::slice::from_ref(&w_src), &w_dst, ops::CopyBenchMode::NtFull);
        let _ = fs::remove_dir_all(&w_src);
        let _ = fs::remove_dir_all(&w_dst);
    }

    println!("=== fastfm 4-Way Copy Engine A/B Benchmark ===");
    println!("Target root: {}", base.display());

    for (workload, file_bytes) in [("10,000 x 0 B", 0usize), ("10,000 x 4 KB", 4096usize)] {
        let src_dir = base.join(if file_bytes == 0 { "src_0b" } else { "src_4k" });
        let _ = fs::create_dir_all(&src_dir);

        let next = AtomicUsize::new(0);
        let threads = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(8)
            .min(16);
        std::thread::scope(|s| {
            for _ in 0..threads {
                s.spawn(|| loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= 10_000 {
                        break;
                    }
                    let p = src_dir.join(format!("file_{i:05}{}", exts[i & 7]));
                    if let Ok(mut f) = File::create(&p) {
                        if file_bytes > 0 {
                            let _ = f.write_all(&payload_4k);
                        }
                    }
                });
            }
        });

        println!("\n--- Workload: {} ---", workload);
        let mut baseline_ms = 0.0f64;

        for (label, mode, dst_name) in modes {
            let dst_parent = base.join(format!("{}_{}", dst_name, file_bytes));
            let _ = fs::remove_dir_all(&dst_parent);
            let _ = fs::create_dir_all(&dst_parent);

            let sum = ops::bench_parallel_copy_mode(std::slice::from_ref(&src_dir), &dst_parent, mode);
            let secs = (sum.elapsed_ms / 1000.0).max(0.000_001);
            let fps = sum.files as f64 / secs;
            let mb = sum.bytes as f64 / (1024.0 * 1024.0);
            let mbps = mb / secs;

            let delta_str = if mode == ops::CopyBenchMode::NtFull {
                baseline_ms = sum.elapsed_ms;
                "baseline".to_string()
            } else if baseline_ms > 0.0 {
                let pct = ((sum.elapsed_ms - baseline_ms) / baseline_ms) * 100.0;
                format!("{:+.1}%", pct)
            } else {
                "-".to_string()
            };

            println!(
                "{:<23} | {:>7.1} ms ({:.2} s) | {:>8.0} files/s | {:>5.1} MB/s | {:>8} | {}T | err: {}",
                label, sum.elapsed_ms, secs, fps, mbps, delta_str, sum.threads, sum.errors
            );
            let _ = fs::remove_dir_all(&dst_parent);
        }

        let _ = fs::remove_dir_all(&src_dir);
    }

    let _ = fs::remove_dir_all(&base);
    0
}

fn run_bench_thread_sweep(custom_root: Option<&str>) -> i32 {
    use std::fs::{self, File};
    use std::io::Write;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    const RUNS: usize = 5;
    let base = custom_root
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("fastfm_bench_threads");
    let _ = fs::remove_dir_all(&base);
    if let Err(e) = fs::create_dir_all(&base) {
        eprintln!("Failed to create bench dir: {e}");
        return 1;
    }

    let exts = [".txt", ".rs", ".json", ".png", ".log", ".zip", ".md", ".ini"];
    let payload_4k = vec![b'A'; 4096];
    let src_dir = base.join("src_4k");
    let _ = fs::create_dir_all(&src_dir);

    let next = AtomicUsize::new(0);
    let gen_threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(8)
        .min(16);
    std::thread::scope(|s| {
        for _ in 0..gen_threads {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                if i >= 10_000 {
                    break;
                }
                let p = src_dir.join(format!("file_{i:05}{}", exts[i & 7]));
                if let Ok(mut f) = File::create(&p) {
                    let _ = f.write_all(&payload_4k);
                }
            });
        }
    });

    // Warm up allocator & NTFS cache
    {
        let w_dst = base.join("_warm");
        let _ = fs::create_dir_all(&w_dst);
        let _ = ops::bench_parallel_copy_threads(
            std::slice::from_ref(&src_dir),
            &w_dst,
            ops::CopyBenchMode::NtFull,
            0,
        );
        let _ = fs::remove_dir_all(&w_dst);
        std::thread::sleep(Duration::from_millis(250));
    }

    println!("=== fastfm Copy Thread Sweep (10,000 x 4 KB | {}x runs, median) ===", RUNS);
    println!("Target root: {}", base.display());

    let cases: [(&str, usize); 6] = [
        ("auto", 0),
        ("1T", 1),
        ("2T", 2),
        ("4T", 4),
        ("8T", 8),
        ("16T", 16),
    ];

    for (label, forced_t) in cases {
        let mut times: Vec<f64> = Vec::with_capacity(RUNS);
        let mut used_t = forced_t;
        let mut total_errs = 0usize;
        let mut total_bytes = 0u64;
        let mut total_files = 0u64;

        for r in 0..RUNS {
            let dst_parent = base.join(format!("dst_{label}_{r}"));
            let _ = fs::remove_dir_all(&dst_parent);
            let _ = fs::create_dir_all(&dst_parent);

            let sum = ops::bench_parallel_copy_threads(
                std::slice::from_ref(&src_dir),
                &dst_parent,
                ops::CopyBenchMode::NtFull,
                forced_t,
            );
            times.push(sum.elapsed_ms);
            used_t = sum.threads;
            total_errs += sum.errors;
            total_bytes = sum.bytes;
            total_files = sum.files;

            let _ = fs::remove_dir_all(&dst_parent);
            std::thread::sleep(Duration::from_millis(200));
        }

        times.sort_by(|a, b| a.total_cmp(b));
        let min_ms = times[0];
        let med_ms = times[RUNS / 2];
        let max_ms = times[RUNS - 1];
        let med_s = (med_ms / 1000.0).max(0.000_001);
        let fps = total_files as f64 / med_s;
        let mbps = (total_bytes as f64 / (1024.0 * 1024.0)) / med_s;

        println!(
            "{:<4} ({:>2}T) | med: {:>6.1} ms ({:.2} s) | min: {:>6.1} | max: {:>6.1} | {:>7.0} files/s | {:>5.1} MB/s | err: {}",
            label, used_t, med_ms, med_s, min_ms, max_ms, fps, mbps, total_errs
        );
    }

    let _ = fs::remove_dir_all(&base);
    0
}









