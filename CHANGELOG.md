# Changelog

All notable changes to fastfm are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/spec/v2.0.0.html) once 1.0 ships.

## [0.1.0-beta.1] — 2026-12-27

First public beta.

### Added
- Native Win32 + GDI file manager in Rust — no UI framework, no Electron, no webview
- Batched `NtQueryDirectoryFile` directory listing (100,000 entries in ~23 ms, 172 syscalls)
- Live directory sync via the NTFS USN journal
- Instant folder sizes from a lazy, per-drive MFT index with scoped cache
- Hand-rolled parallel copy engine, tuned by measurement (2 threads beat 16 for small files)
- Tabs with session restore, split view, breadcrumbs, draggable columns, per-folder sort
- Archives as folders (zip and multipart), Quick Look-style preview
- Undo/redo, batch rename, Drop Shelf
- Explorer context-menu integration (`--install-shell` / `--uninstall-shell`)
- Built-in diagnostics and benchmarks: `--diag` (16 self-checks), `--bench`, `--bench-threads`
- Portable 1.33 MB ZIP (3.2 MB exe), MIT licensed, no telemetry, no networking code

### Known limitations
- Windows x64 only; unsigned binary (SmartScreen warning on first run)
- Benchmarks measured on one machine; Recycle Bin speed not yet benchmarked
