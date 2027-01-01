**English** · [فارسی](README.fa.md)

<div align="center">

![fastfm — The folder is already there.](docs/cover.jpg)

A native Windows file manager in Rust, drawn directly with Win32 + GDI.
No UI framework. No Electron. No webview. A 3.57 MB exe (current main) that idles at 7–12 MB of RAM and opens a 100,000-file folder in ~27 ms.

[![Version](https://img.shields.io/badge/version-v0.1.3-2ea44f.svg)](https://github.com/Mrp168/fastfm/releases)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

[![Platform](https://img.shields.io/badge/platform-Windows%20x64%20%2B%20ARM64-lightgrey.svg)](#download)
[![Build](https://github.com/Mrp168/fastfm/actions/workflows/build.yml/badge.svg)](https://github.com/Mrp168/fastfm/actions/workflows/build.yml)

[![Download fastfm for Windows](https://img.shields.io/badge/Download_for_Windows-MSI_Installer_%7C_Portable_ZIP-2ea44f?style=for-the-badge&logo=windows&logoColor=white)](https://github.com/Mrp168/fastfm/releases/tag/v0.1.3)

</div>

| **~27 ms** | **7–12 MB** | **0.80 s** | **0.31 ms** |
| :---: | :---: | :---: | :---: |
| to open a folder of 100,000 files (26.63 ms, median of 3) | RAM at startup | to copy 10,000 small files (earlier median, C: → D:) | to sort 100,000 entries |

![fastfm showing a home folder with instant folder sizes](docs/screenshot.png)

> [!IMPORTANT]
> **Download fastfm only from this repository's [Releases](https://github.com/Mrp168/fastfm/releases).**
> Copies hosted anywhere else are not ours. Every release ships a `SHA256SUMS.txt` — verify your download against it.

## Why another file manager?

Most modern file managers carry a heavy UI stack between you and your files. fastfm removes the stack:

- Directory listing through batched `NtQueryDirectoryFile` calls — 100,000 entries scanned in 26.32 ms
- Live updates through the NTFS USN journal — changes appear in under half a millisecond
- Folder sizes from an MFT index, built lazily per drive in the background
- A hand-rolled parallel copy engine, tuned by measurement: 2 threads beat 16, and the manual loop beat `CopyFileExW`
- No account, no ads, no telemetry — the source contains no networking code at all

| **Never waits** | **Sizes without waiting** | **Yours to inspect** |
| --- | --- | --- |
| Listing, sorting and copying run off the window's thread. A folder of 100,000 files opens in ~27 ms warm, 71 ms cold. | Every folder shows its real size, from an MFT index — no right-click, Properties, wait. | ~24,000 lines of Rust, 5 dependencies, MIT licensed. Build it yourself in one command. |

![fastfm footprint: 3.57 MB exe (current main), 7–12 MB RAM, 5 dependencies, zero telemetry](docs/footprint.png)

![How fastfm touches your files: Recycle Bin delete, undo, lazy indexing, opt-in shell integration, no network](docs/safety.png)

## Download

**[fastfm v0.1.3](https://github.com/Mrp168/fastfm/releases/tag/v0.1.3)** — for Windows x64 and ARM64:

| | Installer | Portable |
| --- | --- | --- |
| Windows x64 | [fastfm-v0.1.3-windows-x64.msi](https://github.com/Mrp168/fastfm/releases/download/v0.1.3/fastfm-v0.1.3-windows-x64.msi) (1.58 MB) | [fastfm-v0.1.3-windows-x64-portable.zip](https://github.com/Mrp168/fastfm/releases/download/v0.1.3/fastfm-v0.1.3-windows-x64-portable.zip) (1.54 MB) |
| Windows ARM64 | [fastfm-v0.1.3-windows-arm64.msi](https://github.com/Mrp168/fastfm/releases/download/v0.1.3/fastfm-v0.1.3-windows-arm64.msi) (1.48 MB) | [fastfm-v0.1.3-windows-arm64-portable.zip](https://github.com/Mrp168/fastfm/releases/download/v0.1.3/fastfm-v0.1.3-windows-arm64-portable.zip) (1.45 MB) |

The portable ZIP needs no installation — unzip and run `fastfm.exe`.<br><br>The binaries are not code-signed yet, so Windows SmartScreen may warn on first run ("More info" → "Run anyway"). Verify downloads against `SHA256SUMS.txt` on the release page.<br><br>![VirusTotal: all four v0.1.3 files scan clean](docs/virustotal-v013.jpg)<br><br>VirusTotal reports: [x64 MSI](https://www.virustotal.com/gui/file/a781ed37c1a787076d969af105460d5152cbb74b699ba9a2d2406dc85c935487) (0/63) · [x64 portable](https://www.virustotal.com/gui/file/faf4856a7c948f11351704f48c0c9b7e659c1df230f6f9aa9ff30786b1951432) (0/68) · [ARM64 MSI](https://www.virustotal.com/gui/file/dca84c8b8d52bf854d9e4fbcc3ddc4efa7cc6b5fd6fa60ef2c2beb91330a83e7) (0/62) · [ARM64 portable](https://www.virustotal.com/gui/file/6beda698dd172ab6ac8b98b617262c9ff91112a98200af38a96a0b60acb986ab) (0/67)





fastfm runs normally as a standard user. Running it elevated (as administrator) is optional and unlocks raw $MFT access for instant folder sizes; everything else works without it.

Optional shell integration (Explorer context menu):

```powershell
.\fastfm.exe --install-shell     # add
.\fastfm.exe --uninstall-shell   # remove
```

## Benchmarks

Measured on the author's machine: Ryzen 7 9700X, 32 GB RAM, Gen4 SSD, Windows, elevated for $MFT access (normal use does not require administrator rights). Your numbers will differ — run `fastfm.exe --diag` and `fastfm.exe --bench-threads` to measure on your own system. Updated 2027-01-01 on `v0.1.4`, elevated (admin): `--diag` 17/17 passed (0 Clippy warnings); bench medians as noted per row (empty folder median of 5, 100k open median of 3). Earlier copy medians are kept and labeled as earlier; small-file copy depends heavily on the destination drive and antivirus.

| Test | Result |
| --- | --- |
| Open empty folder (median of 5) | 0.02 ms |
| Open folder with 100,000 files (median of 3) | 26.63 ms |
| Directory scan of 100,000 entries | 26.32 ms |
| Sort 100,000 entries | 0.31 ms |
| Copy 10,000 × 4 KB files → D: (earlier, 2 threads, median) | 0.80 s |
| Copy 10,000 × 4 KB files → C: (earlier, 2 threads, median) | 1.72 s |
| Copy 10,000 × 4 KB files, C: Temp (4 threads, 2027-01-01) | 2.10 s |
| Extract 10,000-file ZIP | 1.86 s |
| Compress 10,000 files (16 threads) | 0.21 s |
| Whole-PC MFT search index build (admin) | 1,689.9 ms, 1,552,390 entries |
| MFT search query "test" / "beamng" | 7.05 ms (21,771 hits) / 1.65 ms (20 hits) |
| Filter 100,000 entries | 0.82 ms |
| NtQueryDirectoryFile, 5,000 entries (sync / parallel 8 threads) | 1.70 ms / 0.73 ms (6.87M entries/s) |
| Sidebar render | 0.26 ms |
| RAM, 100,000-file folder open | 8.80 MB private working set / 15.60 MB total |
| RAM at startup (initial / final / peak, --diag) | 7.32 MB / 11.81 MB / 12.43 MB |
| Binary size | 2.67 MB exe (2,734 KB on v0.1.4 with fat LTO + abort; v0.1.3 downloads: 1.54 MB x64 portable zip / 1.58 MB x64 MSI installer) |

Notes from tuning, for the curious:

- Small-file copy is bound by file creation (NTFS metadata + antivirus), not by data transfer: 0 B and 4 KB files copy at nearly the same speed.
- More threads hurt: 2 copy threads beat 16 on both drives tested, and 32 collapsed throughput. fastfm caps small-file copy parallelism accordingly.
- `CopyFileExW` was not faster than the manual NtCreateFile loop, so the manual loop stayed.

## How it compares

fastfm against Windows File Explorer and the other native, no-framework
file managers. Every number is each project's own published measurement on
its own hardware — sources and methodology are linked per project.

### Measured performance

| Project | Large folder | Memory | Small-file copy | Idle CPU |
| --- | --- | --- | --- | --- |
| **fastfm** | 100,000 files: **26.63 ms (median of 3)** | **7–12 MB** at startup; 8.80 MB private with 100k folder open | 10,000 × 4 KB: **0.80 s** earlier C: → D: / 2.17 s C: Temp 4T (D:) / 1.72 s (C:), median | 0% |
| Windows File Explorer | Folder window: 420 ms ([WinRust's measurement](https://github.com/HuhDept/WinRust#benchmark)) | 366 MB (explorer.exe, same measurement) | 5,000 small files via Explorer's engine: 16.3 s (same measurement) | ~0% |
| [WinRust](https://github.com/HuhDept/WinRust) | Folder window: 60 ms | 46 MB for the whole shell (4 processes) | 5,000 small files (~160 MB): 2.3 s | ~0% |
| [Flux](https://github.com/nikgeneburn/Flux) | Enumerate 200,000 items: 53–98 ms | 53 MB (System32) / 92 MB (200k folder) | — | ~0% |
| [RustCommander](https://github.com/StasEdward/RustCommander) | List 100,000 files: 43.7–53.8 ms (warm core benchmark) | ~25–27 MB after start | 2,000 × 4 KiB: 160 ms (C:→D:) / 522 ms (C:→C:) | 0% |
| [Stillfeather](https://github.com/Pity0125/Stillfeather) | Read 100,000 files: 160 ms | 28 MB at launch | — | 0% |

Hardware, as published: fastfm — Ryzen 7 9700X, 32 GB, Gen4 SSD.
WinRust/Explorer — Windows 11 IoT Enterprise, NTFS.
Flux — 16-thread desktop, release build. RustCommander — 32 logical CPUs,
NVMe, warm cache. Stillfeather — Intel Core Ultra 5 245KF, 32 GB, NVMe.

### Design and footprint

|  | fastfm | File Explorer | WinRust | Flux | RustCommander | Stillfeather |
| --- | --- | --- | --- | --- | --- | --- |
| Stack | Rust, Win32 + GDI | Native Windows shell | Rust, Win32 | Rust, Win32 + Direct2D | Rust, Win32 | Rust, Win32 |
| Size | 1.54 MB portable ZIP / 1.58 MB MSI installer | Built into Windows (3,280 KB binary) | 1,284 KB file-manager binary | ~2 MB exe + `7z.dll` | ~4.6 MB exe | 3.4 MB program |
| Platforms | Windows x64 + ARM64 | Windows x64 + ARM64 | Windows x64 | Windows x64 | Windows x64 | Windows 11 x64 |
| Installer + portable | Both | Built in | Installer (whole shell) | Install script / portable | Release ZIP | Installer |
| Archives as folders | ZIP, multipart | ZIP | ZIP, 7z, RAR, TAR | ZIP, 7z, RAR, TAR, TAR.GZ | ZIP, 7z, TAR, RAR | — |
| Folder sizes | NTFS MFT index | No | Separate tool | Background, cached | On demand | Yes |
| Live sync | NTFS USN journal | Yes | — | Watcher | Watcher | — |
| Undo / redo | Yes | Yes | — | Yes | Multi-rename undo | Yes |
| Network | **None — no network code** | Windows services | Auto-update | Optional update check | SSH browsing | Update check |
| License | MIT | Proprietary | MIT / Apache-2.0 | Not stated | MIT | GPL-3.0 |

Comment: in this group fastfm has the lowest published startup memory, a
native ARM64 build, MFT folder sizes with USN live sync, and zero network
code. The others lead on archive formats (Flux, RustCommander), ecosystem
(WinRust), and Explorer takeover depth (Stillfeather). Reproduce our
numbers yourself with `--diag` and `--bench`.
## Features

- Tabs with session restore, split view, tab right-click menu (Duplicate / Reopen Closed / Close / Close Others / Close to the Right)
- Breadcrumb navigation, draggable columns, per-folder sort, filter and search
- Live directory sync via USN journal
- Instant folder sizes via MFT index (lazy per drive, scoped cache)
- Archives as folders (zip and multipart), Quick Look-style preview
- Pinned Quick Access folders (persisted, reorderable) and Open in Terminal (`Alt+T`)
- New in v0.1.4: **Copper** preset (10 built-in themes) + native Win32 **Custom Theme** color pickers (ChooseColorW), native conflict dialog, expanded Ctrl+Z undo for moves & recycle, Explorer escape hatch, address bar Tab autocomplete, breadcrumb menus, fat LTO + abort (~25% smaller binary at 2.67 MB), lazy dirsize pool, ExtTextOutW row rendering, and 0 Clippy warnings
- New in v0.1.2: faster large-folder and archive browsing, MSI desktop shortcut with same-version upgrade and optional auto-launch, the default-open-verb shell fix, PE version sync, Recycle Bin Original Location column (sortable/resizable), live multi-drive watcher, and scrollable sidebar
- Built-in Recycle Bin: browse, restore selected/all, empty with live total size, delete permanently, safe double-click preview/open for recycled files and folders
- Undo/redo, batch rename
- Explorer context-menu integration (`--install-shell` / `--uninstall-shell`)
- OLE drag & drop, shell associations, themes with DPI-aware rebuilds, incl. Carbon theme with dynamic 3x3 sidebar swatch, dimmed extensions, mono metadata, inline size micro-bars, 10-segment drive meters, inset accent rails, hover-only tab close, and mono telemetry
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
Open an issue and paste the output of `fastfm.exe --diag | Out-Host`. It runs 17 self-checks and prints timings from your machine.

## Status

fastfm is developed in the open. Known gaps, stated plainly:

- Windows x64 and ARM64 builds, as installer or portable ZIP
- Unsigned binary (SmartScreen warning) until a signing certificate is in place
- Same-machine head-to-head against other native file managers planned, not done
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
