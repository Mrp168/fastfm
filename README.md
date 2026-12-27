<div align="center">

![fastfm — The folder is already there.](docs/cover.jpg)

A native Windows file manager in Rust, drawn directly with Win32 + GDI.
No UI framework. No Electron. No webview. A 3.2 MB exe that idles at 7–11 MB of RAM.

[![Version](https://img.shields.io/badge/version-v0.1.0-2ea44f.svg)](https://github.com/Mrp168/fastfm/releases)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

[![Platform](https://img.shields.io/badge/platform-Windows%20x64%20%2B%20ARM64-lightgrey.svg)](#download)
[![Build](https://github.com/Mrp168/fastfm/actions/workflows/build.yml/badge.svg)](https://github.com/Mrp168/fastfm/actions/workflows/build.yml)

[![Download fastfm for Windows](https://img.shields.io/badge/Download_for_Windows-1.44_MB_portable_ZIP-2ea44f?style=for-the-badge&logo=windows&logoColor=white)](https://github.com/Mrp168/fastfm/releases/tag/v0.1.0)

</div>

| **49 ms** | **7–11 MB** | **0.80 s** | **172 syscalls** |
| :---: | :---: | :---: | :---: |
| to open a folder of 100,000 files (warm) | RAM at startup | to copy 10,000 small files (median, secondary SSD) | to scan 100,000 directory entries |

![fastfm showing a home folder with instant folder sizes](docs/screenshot.png)

> [!IMPORTANT]
> **Download fastfm only from this repository's [Releases](https://github.com/Mrp168/fastfm/releases).**
> Copies hosted anywhere else are not ours. Every release ships a `SHA256SUMS.txt` — verify your download against it.

## Why another file manager?

Most modern file managers carry a heavy UI stack between you and your files. fastfm removes the stack:

- Directory listing through batched `NtQueryDirectoryFile` calls — 100,000 entries in ~23 ms
- Live updates through the NTFS USN journal — changes appear in under half a millisecond
- Folder sizes from an MFT index, built lazily per drive in the background
- A hand-rolled parallel copy engine, tuned by measurement: 2 threads beat 16, and the manual loop beat `CopyFileExW`
- No account, no ads, no telemetry — the source contains no networking code at all

| **Never waits** | **Sizes without waiting** | **Yours to inspect** |
| --- | --- | --- |
| Listing, sorting and copying run off the window's thread. A folder of 100,000 files opens in 49 ms warm, 71 ms cold. | Every folder shows its real size, from an MFT index — no right-click, Properties, wait. | ~24,000 lines of Rust, 5 dependencies, MIT licensed. Build it yourself in one command. |

![fastfm footprint: 3.2 MB exe, 7–11 MB RAM, 5 dependencies, zero telemetry](docs/footprint.png)

![How fastfm touches your files: Recycle Bin delete, undo, lazy indexing, opt-in shell integration, no network](docs/safety.png)

## Download

**[fastfm v0.1.0](https://github.com/Mrp168/fastfm/releases/tag/v0.1.0)** — first stable release, for Windows x64 and ARM64:

| | Installer | Portable |
| --- | --- | --- |
| Windows x64 | [fastfm-v0.1.0-windows-x64-setup.exe](https://github.com/Mrp168/fastfm/releases/download/v0.1.0/fastfm-v0.1.0-windows-x64-setup.exe) (3.04 MB) | [fastfm-v0.1.0-windows-x64-portable.zip](https://github.com/Mrp168/fastfm/releases/download/v0.1.0/fastfm-v0.1.0-windows-x64-portable.zip) (1.44 MB) |
| Windows ARM64 | [fastfm-v0.1.0-windows-arm64-setup.exe](https://github.com/Mrp168/fastfm/releases/download/v0.1.0/fastfm-v0.1.0-windows-arm64-setup.exe) (2.95 MB) | [fastfm-v0.1.0-windows-arm64-portable.zip](https://github.com/Mrp168/fastfm/releases/download/v0.1.0/fastfm-v0.1.0-windows-arm64-portable.zip) (1.36 MB) |

The portable ZIP needs no installation — unzip and run `fastfm.exe`.

The binaries are not code-signed yet, so Windows SmartScreen may warn on first run ("More info" → "Run anyway"). Verify your download against `SHA256SUMS.txt` on the release page.

fastfm runs normally as a standard user. Running it elevated (as administrator) is optional and unlocks raw $MFT access for instant folder sizes; everything else works without it.

Optional shell integration (Explorer context menu):

```powershell
.\fastfm.exe --install-shell     # add
.\fastfm.exe --uninstall-shell   # remove
```

## Benchmarks

Measured on the author's machine: Ryzen 7 9700X, RTX 5070, 32 GB RAM, Gen4 SSD, Windows, elevated for $MFT access (normal use does not require administrator rights). Your numbers will differ — run `fastfm.exe --diag` and `fastfm.exe --bench-threads` to measure on your own system. Copy tests are 5-run medians; small-file copy depends heavily on the destination drive and antivirus, so both a system drive (C:) and a secondary drive (D:) are shown.

| Test | Result |
| --- | --- |
| Open folder with 100,000 files (cold start → data) | 70.8 ms |
| Open folder with 100,000 files (warm) | 49.0 ms |
| Directory scan of 100,000 entries | ~23 ms (172 syscalls) |
| Sort 100,000 entries | ~1.6 ms |
| Copy 10,000 × 4 KB files → D: (2 threads, median) | 0.80 s |
| Copy 10,000 × 4 KB files → C: (2 threads, median) | 1.72 s |
| MFT size index, 1.44M files | ~1.3–1.6 s (background) |
| RAM at startup | 7–11 MB |
| Binary size | 3.2 MB exe (1.44 MB x64 portable zip, 3.04 MB x64 installer) |

Notes from tuning, for the curious:

- Small-file copy is bound by file creation (NTFS metadata + antivirus), not by data transfer: 0 B and 4 KB files copy at nearly the same speed.
- More threads hurt: 2 copy threads beat 16 on both drives tested, and 32 collapsed throughput. fastfm caps small-file copy parallelism accordingly.
- `CopyFileExW` was not faster than the manual NtCreateFile loop, so the manual loop stayed.

## How it compares

fastfm's real peer group is not framework file managers — it is the other
**native, no-framework** ones. This section compares fastfm only against
projects built the same way: raw Win32 (or a custom native renderer), no
Electron, no WebView, no UI framework.

**Read this first:** these are **not head-to-head results**. Every number
below is each project's own published measurement, on its own hardware, with
its own methodology and endpoint (time-to-data, time-to-window, enumeration
only, and so on). They are shown side by side to give a sense of scale, not
to declare a winner. "—" means the project does not publish that figure; we
do not estimate other people's numbers. fastfm rows only include benchmarks
we have actually run and published above.

### Measured performance (each project's own published numbers)

| Project | Large-folder result (as published) | Memory (as published) | Small-file copy (as published) | Idle CPU |
| --- | --- | --- | --- | --- |
| **fastfm** | 100,000 files: **49 ms warm / 71 ms cold** to data | **7–11 MB** at startup | 10,000 × 4 KB: **0.80 s** (D:) / 1.72 s (C:), median, 2 threads | 0% |
| [WinRust](https://github.com/HuhDept/WinRust) (rust-explorer) | Folder window opens in 60 ms (not a 100k folder) | 46 MB for the whole shell (4 processes), not the file manager alone | 5,000 small files (~160 MB): 2.3 s, single run | ~0% |
| [Flux](https://github.com/nikgeneburn/Flux) | Enumerate 200,000 items: 53–98 ms; sort 11–14 ms | 53 MB (System32) / 92 MB (200k folder), working set | — | ~0% |
| [RustCommander](https://github.com/StasEdward/RustCommander) | Full listing of 100,000 files: 43.7–53.8 ms (core benchmark, warm cache, not time-to-paint) | ~25–27 MB working set after start | 2,000 × 4 KiB: 160 ms (C:→D:) / 522 ms (C:→C:), median of 3 | 0 ms over 5 s |
| [Stillfeather](https://github.com/Pity0125/Stillfeather) | Read 100,000 files: 160 ms; sort 100,000 by name: 60 ms | 28 MB at launch (6 MB private); 41 MB after big folders | — | 0% over 30 s |
| [FolioTrail](https://github.com/ayanamilmy/foliotrail) | Responsive window on a 100,000-file fixture: ~676 ms | ~151 MB RSS on that fixture | — | 0.0% |
| [File Pilot](https://filepilot.tech) | — | — | — | — |

Hardware and dates, as published: fastfm — Ryzen 7 9700X, 32 GB, Gen4 SSD,
2026-12-27. WinRust — Windows 11 IoT Enterprise, RTX 4060 Laptop, NTFS,
one-off measurements. Flux — busy desktop, 16 threads, release build.
RustCommander — dev PC, 32 logical CPUs, NVMe, warm cache, 2026-12-07/08.
Stillfeather — Intel Core Ultra 5 245KF, 32 GB, NVMe, Windows 11,
2026-12-23/25. FolioTrail — i5-14500HX, Windows 11 diagnostic probe.
File Pilot is closed source and does not publish comparable benchmarks.

What this does and does not show: fastfm publishes the lowest startup memory
in this group and a 100k-folder time in the same class as the fastest
listings here — but endpoints differ (our number is cold/warm start to data;
RustCommander's is a warm core listing; Flux enumerates twice the items), so
treat all of it as scale, not ranking. A same-machine head-to-head is on our
roadmap; until then, reproduce our numbers with `--diag` and `--bench`.

### Design and footprint

|  | fastfm | WinRust | Flux | RustCommander | Stillfeather | FolioTrail | File Pilot |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Stack | Rust, Win32 + GDI | Rust, Win32 | Rust, Win32 + Direct2D | Rust, Win32 | Rust, Win32 | Rust core, Win32 + Direct2D / AppKit | C, custom GPU renderer |
| Download / binary size | 1.44 MB portable ZIP, 3.04 MB installer (x64) | File-manager binary 1,284 KB (inside one shell installer) | ~2 MB exe + bundled `7z.dll` | ~4.6 MB exe (2026-12-08 metrics; grows with archive codecs) | 3.4 MB main program | — | ~2.6 MB exe (v0.8.5, third-party inspection) |
| Platforms | Windows x64 + ARM64 | Windows x64 (ARM64 CI artifacts) | Windows x64 | Windows x64 | Windows 11 x64 | Windows x64, macOS ARM64, Linux CLI | Windows x64 |
| Installer + portable | Both | Installer (whole shell) | Install script / portable mode | Release ZIP | Installer | ZIP / package managers | Installer / standalone |
| Archives as folders | ZIP, multipart | ZIP, 7z | ZIP, 7z, RAR, TAR, TAR.GZ | ZIP, 7z, TAR family, RAR (writable ZIP/7z/TAR) | — | ZIP, TAR, TGZ, 7z, ISO | — |
| Folder sizes | NTFS MFT index, lazy per drive | Separate disk-analysis tool | Background, cached, hash-verified | On demand | Yes | — | — |
| Live folder sync | NTFS USN journal | — | Change watcher | Watcher | — | — | Change notifications |
| Undo / redo | Yes | — | Yes | Multi-rename undo | Yes | File-history restore | — |
| Network behaviour | **None — no network code at all** | Auto-update checks | Optional update check | SSH browsing (by design) | Update check (can disable) | — | — |
| License | MIT | MIT / Apache-2.0 | Not stated | MIT | GPL-3.0 | MIT | Proprietary |

Where the others are ahead, honestly: WinRust is a whole shell ecosystem
with a large community; Flux and RustCommander support far more archive
formats; FolioTrail also runs on macOS; Stillfeather has deeper Explorer
takeover (including Open/Save dialogs); File Pilot's GPU renderer is more
polished. Where fastfm stands out in this group: lowest published startup
memory, native ARM64 installer + portable from day one, MFT folder sizes
with USN live sync, and zero network code — nothing to disable because
nothing phones home.
## Features

- Tabs with session restore, split view
- Breadcrumb navigation, draggable columns, per-folder sort, filter and search
- Live directory sync via USN journal
- Instant folder sizes via MFT index (lazy per drive, scoped cache)
- Archives as folders (zip and multipart), Quick Look-style preview
- Undo/redo, batch rename
- Explorer context-menu integration (`--install-shell` / `--uninstall-shell`)
- OLE drag & drop, shell associations, themes with DPI-aware rebuilds
- Built-in diagnostics and benchmarks: `--diag`, `--bench`, `--bench-threads`

More: [How fastfm works](docs/architecture.md) · [Keyboard shortcuts](docs/keyboard-shortcuts.md) · [Changelog](CHANGELOG.md)

## FAQ

**Windows says the app is unrecognized. Is it safe?**
The exe is not code-signed yet, so SmartScreen warns about any new unsigned program. Download only from this repo's Releases, verify the SHA-256 against `SHA256SUMS.txt`, or build from source yourself — the whole program is here.

**Does fastfm need administrator rights?**
No. It runs as a standard user. Elevation only unlocks raw $MFT access for instant folder sizes.

**Does it phone home?**
No. There is no account, no telemetry, and no networking code in the source. Check for yourself: search `src/` for socket or HTTP APIs.

**How do I remove the shell integration?**
Run `fastfm.exe --uninstall-shell` first. If you used the installer, uninstall fastfm from Windows Settings; if you used the portable ZIP, just delete the folder.

**Something is slow or broken. What helps most?**
Open an issue and paste the output of `fastfm.exe --diag | Out-Host`. It runs 16 self-checks and prints timings from your machine.

## Status

fastfm v0.1.0 is the first stable release, developed in the open. Known gaps, stated plainly:

- Windows x64 and ARM64 builds, as installer or portable ZIP
- Unsigned binary (SmartScreen warning) until a signing certificate is in place
- Recycle Bin speed not yet benchmarked; same-machine head-to-head against other native file managers planned, not done
- Benchmarks so far are from one machine — reports from HDD and low-end systems are especially welcome

## Build

Requires Rust (stable) and the Windows SDK / MSVC build tools.

```powershell
cargo build --release
.\target\release\fastfm.exe --diag | Out-Host
```

## Contributing

Bug reports with `--diag` output, benchmark results from other hardware, and pull requests are welcome. See [CONTRIBUTING.md](CONTRIBUTING.md).

## License

MIT — see [LICENSE](LICENSE).
