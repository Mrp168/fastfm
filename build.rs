use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=Cargo.toml");
    println!("cargo:rerun-if-env-changed=CARGO_PKG_VERSION");
    println!("cargo:rerun-if-changed=assets/fastfm.rc");
    println!("cargo:rerun-if-changed=assets/fastfm.ico");
    println!("cargo:rerun-if-changed=assets/fastfm.manifest");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let assets_dir = manifest_dir.join("assets");
    let rc_file = assets_dir.join("fastfm.rc");
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());

    let pkg_ver = env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.0.0".into());
    let maj = env::var("CARGO_PKG_VERSION_MAJOR").unwrap_or_else(|_| "0".into());
    let min = env::var("CARGO_PKG_VERSION_MINOR").unwrap_or_else(|_| "0".into());
    let pat = env::var("CARGO_PKG_VERSION_PATCH").unwrap_or_else(|_| "0".into());
    let pre = env::var("CARGO_PKG_VERSION_PRE").unwrap_or_default();
    let ver_comma = format!("{maj},{min},{pat},0");
    let file_flags = if pre.is_empty() { "0x0L" } else { "0x2L" };

    let rc_template = std::fs::read_to_string(&rc_file)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", rc_file.display()));
    let rc_rendered = rc_template
        .replace("@FASTFM_VER_COMMA@", &ver_comma)
        .replace("@FASTFM_VER_STR@", &pkg_ver)
        .replace("@FASTFM_FILEFLAGS@", file_flags);
    let gen_rc = out_dir.join("fastfm.rc");
    std::fs::write(&gen_rc, rc_rendered)
        .unwrap_or_else(|e| panic!("failed to write {}: {e}", gen_rc.display()));

    if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        let rc_exe = find_windows_rc().expect(
            "Windows SDK rc.exe not found; install Windows 10/11 SDK via Visual Studio Build Tools",
        );
        let res_out = out_dir.join("fastfm.res");
        let status = Command::new(&rc_exe)
            .arg("/nologo")
            .arg("/I")
            .arg(&assets_dir)
            .arg("/fo")
            .arg(&res_out)
            .arg(&gen_rc)
            .status()
            .unwrap_or_else(|e| panic!("failed to run {}: {e}", rc_exe.display()));
        assert!(status.success(), "rc.exe failed with status {status}");
        println!("cargo:rustc-link-arg-bins={}", res_out.display());
    } else {
        let obj_out = out_dir.join("fastfm_res.o");
        let status = Command::new("windres")
            .arg("-I")
            .arg(&assets_dir)
            .arg(&gen_rc)
            .arg("-O")
            .arg("coff")
            .arg("-o")
            .arg(&obj_out)
            .status()
            .expect("failed to run windres");
        assert!(status.success(), "windres failed with status {status}");
        println!("cargo:rustc-link-arg-bins={}", obj_out.display());
    }
}

fn find_windows_rc() -> Option<PathBuf> {
    if Command::new("rc.exe").arg("/?").output().is_ok() {
        return Some(PathBuf::from("rc.exe"));
    }

    // rc.exe executes on the HOST and emits arch-neutral .res files.
    let host_arches: &[&str] = match std::env::consts::ARCH {
        "aarch64" => &["arm64", "x64", "x86"],
        "x86_64" => &["x64", "x86"],
        "x86" => &["x86"],
        _ => &["x64", "x86"],
    };

    let mut roots: Vec<PathBuf> = Vec::new();
    if let Ok(sdk) = env::var("WindowsSdkDir") {
        roots.push(PathBuf::from(sdk).join("bin"));
    }
    for key in ["ProgramFiles(x86)", "ProgramFiles"] {
        if let Ok(pf) = env::var(key) {
            roots.push(PathBuf::from(pf).join("Windows Kits").join("10").join("bin"));
        }
    }

    type SdkCandidate = ((u32, u32, u32, u32), usize, PathBuf);
    let mut candidates: Vec<SdkCandidate> = Vec::new();
    for root in roots {
        if !root.is_dir() {
            continue;
        }
        for (prio, arch) in host_arches.iter().enumerate() {
            let direct = root.join(arch).join("rc.exe");
            if direct.is_file() {
                candidates.push(((0, 0, 0, 0), prio, direct));
            }
            if let Ok(entries) = std::fs::read_dir(&root) {
                for entry in entries.flatten() {
                    let p = entry.path();
                    if !p.is_dir() {
                        continue;
                    }
                    let rc = p.join(arch).join("rc.exe");
                    if rc.is_file() {
                        let ver = parse_sdk_ver(p.file_name().and_then(|n| n.to_str()).unwrap_or(""));
                        candidates.push((ver, prio, rc));
                    }
                }
            }
        }
    }

    candidates.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    candidates.into_iter().next().map(|(_, _, p)| p)
}

fn parse_sdk_ver(s: &str) -> (u32, u32, u32, u32) {
    let mut parts = s.split('.').map(|p| p.parse::<u32>().unwrap_or(0));
    (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    )
}


