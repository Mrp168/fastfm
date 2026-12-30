# How fastfm works

fastfm is ~24,000 lines of Rust talking directly to Win32. There is no UI
framework between the window and the disk, which is most of the point.

## The four engines

**Listing.** Directory entries come from batched `NtQueryDirectoryFile` calls
into a large buffer — a 100,000-entry folder opens in 26.63 ms (median of 3, 2026-12-30; scan 26.32 ms) across 172
syscalls, then sorts in 0.31 ms. Icons and thumbnails load asynchronously
after the first frame, so the list is usable before it is pretty.

**Live sync.** A USN journal watcher (`watcher.rs`) applies creates, renames
and deletes to the open folder as they happen — measured at 0.2–0.4 ms per
change in `--diag`. The folder on screen is never stale and never re-scanned
wholesale.

**Folder sizes.** Sizes come from an MFT index (`dirsize.rs`), built lazily
per drive in the background (whole-PC index: 1,552,390 entries in 1,689.9 ms on the test machine, 2026-12-30)
and evicted when idle, with a scoped cache for the folders you actually open.
Raw $MFT access needs elevation; without it fastfm still runs normally.

**Copying.** A hand-rolled parallel engine (`ops.rs`) with a manual
NtCreateFile loop. Measurement drove the design: small-file copy is bound by
file creation (NTFS metadata + antivirus), not data transfer, so parallelism
is capped low — 2 threads beat 16 on both drives tested, and `CopyFileExW`
was not faster than the manual loop.

## Layout of the code

| Module | Lines | What it does |
| --- | ---: | --- |
| `ui.rs` | 9,072 | Window, painting (GDI), input, tabs (incl. right-click tab menu), split view |
| `search.rs` | 2,840 | Search and indexing UI |
| `archive.rs` | 2,371 | Archives as folders |
| `dirsize.rs` | 1,688 | MFT folder-size index |
| `ops.rs` | 1,666 | Copy/move/delete engine, undo |
| `zipfs.rs` | 710 | Zip filesystem layer |
| `preview.rs` | 707 | Quick Look-style preview |
| everything else | ~5,000 | Config, themes, shell integration, drag & drop, session, watcher, benchmarks |

Five dependencies total: `windows`, `crc32fast`, `flate2`, `rarchive`,
`zune-inflate`. No networking code anywhere in `src/`.

Beyond the core modules: `recycle.rs` implements the built-in Recycle Bin (browse, restore, empty, permanent delete), pinned Quick Access folders and Open Terminal (Alt+T, Windows Terminal / PowerShell / cmd in the current folder) sit in the sidebar/session layer, and `shell_int.rs` handles Explorer/default-file-manager registration, including setting the default open verb on Directory/Drive/CLSID shell keys. The scanner reserves storage in 128KB chunks, sorted listings take a fast-path, and archive browsing uses a 512KB name arena.

## Verify it yourself

```powershell
.\fastfm.exe --diag | Out-Host          # 17 self-checks + timings
.\fastfm.exe --bench-threads | Out-Host # copy thread sweep on your drives
```
