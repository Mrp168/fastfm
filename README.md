# fastfm

A fast, native file manager for Windows, written in Rust directly on Win32 + GDI — no UI framework, no Electron, no webview.

## Why

Most modern file managers carry a heavy UI stack. fastfm talks to Windows directly:
directory listing through batched `NtQueryDirectoryFile` calls, live updates through
the NTFS USN journal, folder sizes from an MFT index, and a hand-rolled copy engine
tuned by measurement rather than guesswork.

The result is a 3.2 MB exe (1.33 MB portable zip) that idles at 7–11 MB of RAM.

![fastfm showing a home folder with instant folder sizes](docs/screenshot.png)

## Download

**[Download fastfm v0.1.0-beta.1 (portable ZIP, 1.33 MB)](https://github.com/Mrp168/fastfm/releases/tag/v0.1.0-beta.1)** — no installer, just unzip and run `fastfm.exe`. Windows x64.

This is an early beta. The exe is not code-signed yet, so Windows SmartScreen will warn on first run ("More info" → "Run anyway"). Verify your download against `SHA256SUMS.txt` on the release page.

fastfm runs normally as a standard user. Running it elevated (as administrator) is optional and unlocks raw $MFT access for instant folder sizes; everything else works without it.

## Benchmarks

Measured on the author's machine: Ryzen 7 9700X, RTX 5070, 32 GB RAM, Gen4 SSD, Windows, elevated. Benchmarks were run elevated for $MFT access; normal use does not require administrator rights. Your numbers
will differ — run `fastfm.exe --diag` and `fastfm.exe --bench-threads` to measure
on your own system. Copy tests are 5-run medians; small-file copy speed depends
heavily on the destination drive and antivirus, so both a system drive (C:) and a
secondary drive (D:) are shown.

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
| Binary size | 3.2 MB exe (1.33 MB portable zip) |

Notes from tuning, for the curious:

- Small-file copy is bound by file creation (NTFS metadata + antivirus), not by
  data transfer: 0 B and 4 KB files copy at nearly the same speed.
- More threads hurt: 2 copy threads beat 16 on both drives tested, and 32
  collapsed throughput. fastfm caps small-file copy parallelism accordingly.
- `CopyFileExW` was not faster than the manual NtCreateFile loop, so the manual
  loop stayed.

## How it compares

Every competitor figure below is taken from that project's own published
benchmarks, checked on 2026-12-27, with its test machine and methodology
noted. They were **not** measured on the same machine as fastfm, so treat
this as orientation, not a controlled head-to-head — that is planned.
Where two sources disagree, both are shown and the difference explained.

### Opening a folder with 100,000 files

| File manager | Already running (warm) | Cold start | RAM with 100k listed | Measured on |
| --- | --- | --- | --- | --- |
| **fastfm** | **49 ms** | **71 ms** | 26 MB at first frame, ~94 MB peak in that session (drives are indexed lazily on demand, so typical RAM stays lower) | Ryzen 7 9700X, 32 GB, Gen4 SSD (this repo) |
| [rustyfiles](https://github.com/gelenmedya/rustyfiles) 1.1.5 | 101 ms | 237 ms | 52 MB warm / 63 MB cold | Ryzen 7 9800X3D, 32 GB, NVMe, Win11 (their README, 2026-12-08) |
| [Arke](https://github.com/Koimsurai/Arke) 0.12 | 111 ms | 362 ms | 73 MB warm / 66 MB cold | same machine, measured by rustyfiles (their README) |
| Arke (own measurement) | — | ~700 ms | 128 MB | Intel i9-13900, 64 GB, Samsung 990 PRO, Win11 (Arke README) |
| Windows File Explorer | — | 1,148 ms | 87 MB | Ryzen 7 9800X3D (rustyfiles' measurement) |
| Windows File Explorer | — | 2–3 s | — | i9-13900 (Arke's measurement) |

Why Arke has two numbers: Arke times a cold start "until the window stopped
changing" (median of three after warm-up), which includes icon/thumbnail
settling; rustyfiles times to a settled list with its own speed test. Both
are published by their authors; neither is wrong, they measure different
endpoints. fastfm times cold start to first data frame, with icons loading
asynchronously afterwards.

### File operations

| Operation | fastfm | rustyfiles | Arke | Windows Explorer |
| --- | --- | --- | --- | --- |
| Copy 10,000 small files | 0.80 s median → secondary Gen4 SSD, 2 threads (1.72 s → system drive) | 1.0 s, NVMe to NVMe | not published | 17.0 s (rustyfiles' measurement) |
| Send 20,000 files to Recycle Bin | not yet benchmarked | 0.02 s | 0.2 s (2.48 GB) | 2.3 s (rustyfiles) / 47.3 s (Arke) |
| Whole-disk index build | MFT size index: 1.44M files in ~1.3–1.6 s (background) | name index, incremental via NTFS journal | ~4M files in ~10 s, ~130 MB after | — |

Small-file copy is bound by file creation (NTFS metadata + antivirus), not
data transfer: on the fastfm test machine the same copy took 0.80 s to a
secondary drive and 1.72 s to the system drive, and 2 copy threads beat 16
on both. Reproduce with `fastfm.exe --bench-threads`.

### Design

| | fastfm | rustyfiles | Arke |
| --- | --- | --- | --- |
| Language / UI | Rust, raw Win32 + GDI, no UI framework | Rust, GPUI | Rust, GPUI |
| Platforms | Windows x64 | Windows, macOS | Windows |
| Download size | 1.33 MB portable zip (3.2 MB exe) | ~50 MB installer | single exe (see their releases) |
| RAM at startup | 7–11 MB | ~32 MB (1 tab) | — |
| License | MIT | MIT | AGPL-3.0 |
| Live updates | NTFS USN journal | NTFS change journal | NTFS change journal |
| Folder sizes | MFT index | name index | MFT index service |
| Archives as folders | zip, multipart | yes, own engine | yes |
| Preview | Quick Look style | Space preview | previews |

Sources: [rustyfiles README](https://github.com/gelenmedya/rustyfiles#how-fast)
(measurements 2026-12-02 and 2026-12-08, Ryzen 7 9800X3D, 32 GB, NVMe,
Windows 11; memory is private working set),
[Arke README](https://github.com/Koimsurai/Arke#performance)
(Intel i9-13900, 64 GB, Samsung 990 PRO, Windows 11, real-time antivirus on).
fastfm figures: this repo, Ryzen 7 9700X, RTX 5070, 32 GB, Gen4 SSD,
elevated; reproduce with `--diag` and `--bench-threads`.

## Features

- Tabs with session restore
- Breadcrumb navigation, draggable columns, per-folder sort
- Live directory sync via USN journal
- Instant folder sizes via MFT index (with scoped cache)
- Archives as folders (zip and multipart), preview engine (Quick Look style)
- Undo/redo, batch rename
- Explorer context-menu integration (`--install-shell` / `--uninstall-shell`)
- Drag & drop (OLE), shell associations, themes with DPI-aware rebuilds
- Built-in diagnostics and benchmarks: `--diag`, `--bench`, `--bench-threads`

## Build

Requires Rust (stable) and the Windows SDK / MSVC build tools.

```powershell
cargo build --release
.\target\release\fastfm.exe --diag | Out-Host
```

## License

MIT — see [LICENSE](LICENSE).
