mod archive;
mod bench;
mod config;
mod ctxmenu;
mod dirsize;
mod dnd;
mod history;
mod icons;
mod menu;
mod model;
mod ops;
mod preview;
mod scanner;
mod search;
mod session;
mod shell_int;
mod sidebar;
mod ui;
mod watcher;
mod worker;

fn main() {
    let args: Vec<String> = std::env::args().collect();

    if args.iter().any(|a| a == "--install-shell") {
        let exe = std::env::current_exe().unwrap_or_else(|_| std::path::PathBuf::from("fastfm.exe"));
        match shell_int::install_shell_menu(&exe) {
            Ok(()) => println!("Installed Explorer context menu: 'Open in fastfm' ({})", exe.display()),
            Err(e) => {
                eprintln!("fastfm --install-shell error: {e}");
                std::process::exit(1);
            }
        }
        return;
    }

    if args.iter().any(|a| a == "--uninstall-shell") {
        match shell_int::uninstall_shell_menu() {
            Ok(()) => println!("Removed Explorer context menu: 'Open in fastfm'"),
            Err(e) => {
                eprintln!("fastfm --uninstall-shell error: {e}");
                std::process::exit(1);
            }
        }
        return;
    }

    if args.iter().any(|a| a == "--bench") {
        std::process::exit(bench::run_speed_benchmark());
    }

    let dir = args
        .get(1)
        .filter(|a| !a.starts_with("--"))
        .cloned()
        .unwrap_or_default();

    // If a folder was passed and fastfm is already open, open it as a new tab in the existing window
    if !dir.is_empty() && shell_int::try_forward_to_existing(&dir) {
        return;
    }

    if let Err(e) = ui::run(&dir) {
        eprintln!("fastfm error: {e}");
    }
}




