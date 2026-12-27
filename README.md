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

![Cold-start time to open a 100,000-file folder: fastfm 71 ms, rustyfiles 237 ms, Arke 362 ms, File Explorer 1,148 ms — different machines, see sources below](docs/benchmark-100k.png)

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

Every competitor figure below is taken from that project's own published benchmarks, checked on 2026-12-27, with its test machine and methodology noted. They were **not** measured on the same machine as fastfm, so treat this as orientation, not a controlled head-to-head — that is planned. Where two sources disagree, both are shown and the difference explained.

### Opening a folder with 100,000 files

| File manager | Already running (warm) | Cold start | RAM with 100k listed | Measured on |
| --- | --- | --- | --- | --- |
| **fastfm** | **49 ms** | **71 ms** | 26 MB at first frame, ~94 MB peak in that session (drives are indexed lazily on demand, so typical RAM stays lower) | Ryzen 7 9700X, 32 GB, Gen4 SSD (this repo) |
| [rustyfiles](https://github.com/gelenmedya/rustyfiles) 1.1.5 | 101 ms | 237 ms | 52 MB warm / 63 MB cold | Ryzen 7 9800X3D, 32 GB, NVMe, Win11 (their README, 2026-12-08) |
| [Arke](https://github.com/Koimsurai/Arke) 0.12 | 111 ms | 362 ms | 73 MB warm / 66 MB cold | same machine, measured by rustyfiles (their README) |
| Arke (own measurement) | — | ~700 ms | 128 MB | Intel i9-13900, 64 GB, Samsung 990 PRO, Win11 (Arke README) |
| Windows File Explorer | — | 1,148 ms | 87 MB | Ryzen 7 9800X3D (rustyfiles' measurement) |
| Windows File Explorer | — | 2–3 s | — | i9-13900 (Arke's measurement) |

Why Arke has two numbers: Arke times a cold start "until the window stopped changing" (median of three after warm-up), which includes icon/thumbnail settling; rustyfiles times to a settled list with its own speed test. Both are published by their authors; neither is wrong, they measure different endpoints. fastfm times cold start to first data frame, with icons loading asynchronously afterwards.

### File operations

| Operation | fastfm | rustyfiles | Arke | Windows Explorer |
| --- | --- | --- | --- | --- |
| Copy 10,000 small files | 0.80 s median → secondary Gen4 SSD, 2 threads (1.72 s → system drive) | 1.0 s, NVMe to NVMe | not published | 17.0 s (rustyfiles' measurement) |
| Send 20,000 files to Recycle Bin | not yet benchmarked | 0.02 s | 0.2 s (2.48 GB) | 2.3 s (rustyfiles) / 47.3 s (Arke) |
| Whole-disk index build | MFT size index: 1.44M files in ~1.3–1.6 s (background) | name index, incremental via NTFS journal | ~4M files in ~10 s, ~130 MB after | — |

Small-file copy is bound by file creation (NTFS metadata + antivirus), not data transfer: on the fastfm test machine the same copy took 0.80 s to a secondary drive and 1.72 s to the system drive, and 2 copy threads beat 16 on both. Reproduce with `fastfm.exe --bench-threads`.

### Design

| | fastfm | rustyfiles | Arke |
| --- | --- | --- | --- |
| Language / UI | Rust, raw Win32 + GDI, no UI framework | Rust, GPUI | Rust, GPUI |
| Platforms | Windows x64 + ARM64 | Windows, macOS | Windows |
| Download size | 1.44 MB x64 portable zip / 3.04 MB x64 installer; 1.36 MB ARM64 portable zip / 2.95 MB ARM64 installer (3.2 MB exe) | ~50 MB installer | single exe (see their releases) |
| RAM at startup | 7–11 MB | ~32 MB (1 tab) | — |
| License | MIT | MIT | AGPL-3.0 |
| Live updates | NTFS USN journal | NTFS change journal | NTFS change journal |
| Folder sizes | MFT index | name index | MFT index service |
| Archives as folders | zip, multipart | yes, own engine | yes |
| Preview | Quick Look style | Space preview | previews |

Sources: [rustyfiles README](https://github.com/gelenmedya/rustyfiles#how-fast) (measurements 2026-12-02 and 2026-12-08, Ryzen 7 9800X3D, 32 GB, NVMe, Windows 11; memory is private working set), [Arke README](https://github.com/Koimsurai/Arke#performance) (Intel i9-13900, 64 GB, Samsung 990 PRO, Windows 11, real-time antivirus on). fastfm figures: this repo, Ryzen 7 9700X, RTX 5070, 32 GB, Gen4 SSD, elevated; reproduce with `--diag` and `--bench-threads`.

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
- Recycle Bin speed not yet benchmarked; same-machine head-to-head vs rustyfiles/Arke planned, not done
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
