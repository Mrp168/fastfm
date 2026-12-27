# fastfm

A fast, native file manager for Windows, written in Rust directly on Win32 + GDI — no UI framework, no Electron, no webview.

## Why

Most modern file managers carry a heavy UI stack. fastfm talks to Windows directly:
directory listing through batched `NtQueryDirectoryFile` calls, live updates through
the NTFS USN journal, folder sizes from an MFT index, and a hand-rolled copy engine
tuned by measurement rather than guesswork.

The result is a ~1.3 MB binary that idles at 7–11 MB of RAM.

## Benchmarks

Measured on the author's machine: Ryzen 7 9700X, RTX 5070, 32 GB RAM, Gen4 SSD, Windows, elevated. Your numbers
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
| Binary size (zipped) | ~1.3 MB |

Notes from tuning, for the curious:

- Small-file copy is bound by file creation (NTFS metadata + antivirus), not by
  data transfer: 0 B and 4 KB files copy at nearly the same speed.
- More threads hurt: 2 copy threads beat 16 on both drives tested, and 32
  collapsed throughput. fastfm caps small-file copy parallelism accordingly.
- `CopyFileExW` was not faster than the manual NtCreateFile loop, so the manual
  loop stayed.

## How it compares

Opening a folder with 100,000 files. fastfm figures are measured above on a
Ryzen 7 9700X. Competitor figures are from each project's own published
benchmarks on different hardware and with different methodology — they are
shown for orientation, not as a same-machine head-to-head. A controlled
same-machine comparison is planned.

| File manager | 100,000-file folder | RAM | Source |
| --- | --- | --- | --- |
| **fastfm** | **49 ms warm / 71 ms cold** | 7–11 MB at startup | this repo, `--diag` |
| [rustyfiles](https://github.com/gelenmedya/rustyfiles) | 101 ms warm / 237 ms cold | — | their README, Ryzen 7 9800X3D |
| [Arke](https://github.com/Koimsurai/Arke) | ~700 ms | 128 MB | their README |
| Windows File Explorer | 1.15 s (rustyfiles' measurement) to 2–3 s (Arke's measurement) | — | as reported by the projects above |

Copying 10,000 small files: fastfm 0.80 s median to a secondary Gen4 SSD
(2 threads); rustyfiles publishes 1.0 s on its test machine. Small-file copy
is bound by file creation and antivirus, so drive and system matter as much
as code — reproduce on your own machine with `fastfm.exe --bench-threads`.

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
.\target\release\fastfm.exe --diag
```

## License

MIT — see [LICENSE](LICENSE).
