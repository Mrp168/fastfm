# Changelog

All notable changes to fastfm are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/spec/v2.0.0.html) once 1.0 ships.

## [Unreleased]

## [0.1.4] - 2027-01-01

### Added
- **Copper** signature theme preset (10th built-in preset: matte volcanic charcoal with brushed copper accents) and first-class **Custom Theme** support in Settings (Ctrl+,) using native Win32 ChooseColorW color pickers (Main, Surface, Accent, Text, Folders) with automatic surface shading and light/dark titlebar detection
- Native Win32 file-conflict dialog (conflict.rs) with Apply-to-All support and expanded Ctrl+Z undo/redo coverage for file moves and Recycle Bin operations
- Native Explorer escape hatch, address bar Tab path autocomplete, and breadcrumb dropdown menus

### Changed
- Enabled fat LTO (lto = "fat") and panic = "abort" in release builds, cutting the x64 release executable by ~25% (3.57 MB -> 2.67 MB / 2,734 KB)
- Made the dirsize worker pool lazy-initialized, switched list-row text drawing to direct ExtTextOutW, and skipped NTFS pre-allocation hints for small files (<= 64 KB)
- Added .gitattributes to enforce consistent LF/CRLF line endings across Rust, TOML, Markdown, and PowerShell scripts

### Fixed
- Fixed config.toml parse_kv truncating quoted #RRGGBB hex colors (and paths containing #) at the first #; AppConfig::save() now preserves custom and overridden hex colors instead of discarding them
- Fixed a potential LTO optimization hazard in the modal conflict dialog loop by reading state.done via std::ptr::read_volatile
- Resolved all 69 Clippy warnings across all targets (cargo clippy --all-targets -- -D warnings passes cleanly with 0 warnings)

## [0.1.3] - 2026-12-30

### Added
- Unified 3-row command bar (`Ctrl+Shift+B` to toggle) with filter funnel, crisp sort arrows, GDI 2-pane split icon, and Delete button (`Shift+Click` for permanent delete)
- Tab strip right-click context menu: Duplicate Tab, Reopen Closed Tab, Close Tab, Close Other Tabs, and Close Tabs to the Right
- Carbon theme (neutral graphite, copper accent) in the `Ctrl+Shift+P` theme cycle, with a dynamic 3x3 theme swatch grid
- Dimmed file extensions, mono metadata columns, and inline size micro-bars
- 10-segment drive meters, inset accent rails, hover-only tab close, and mono telemetry

### Fixed
- Drag-and-drop and marquee selection visuals no longer stay stuck after cancelling via desktop right-click or losing mouse capture (`WM_CAPTURECHANGED`)
- Hardened Windows 11 default file manager interception: resolves shell PIDLs (`IPersistFolder2`) for Taskbar/Start/Home/This PC/Gallery/Libraries/Recycle Bin, increases cold-start wait for Win11 XAML Explorer, hooks foregrounded windows and Explorer tabs, adds `opennewtab` registry verbs, and keeps Control Panel/Network/MTP devices passing through

##  [0.1.2] - 2026-12-30

### Added
- Pinned Quick Access folders (persisted, reorderable)
- Open in Terminal (`Alt+T`) — open a terminal in the current folder
- Tab restore (`Ctrl+Shift+T`), drag-to-reorder tabs, and theme cycling (`Ctrl+Shift+P`)
- Recycle Bin Original Location column (sortable and resizable), live multi-drive watcher, and scrollable sidebar

### Changed
- MSI installer: desktop shortcut, same-version reinstall support, and auto-launch after installation
- Faster large-folder scan (128KB chunk-reserved storage) and sorted-listing fast-path
- Faster archive browsing (512KB name arena, cached format names, zero-allocation entry open)

### Fixed
- Default-file-manager registration now sets the default open verb on Directory/Drive/CLSID shell keys so Windows actually routes folders to fastfm
- Windows PE version info now syncs from the crate version; --diagnostics crash log is flushed

## [0.1.1] - 2026-12-29

### Added
- Built-in Recycle Bin: browse, restore selected/all from the top action bar, empty with live total size, delete permanently, copy original path, safe double-click preview/open for recycled files and folders
- MSI installers (per-user, no admin, Start Menu shortcut) replacing Inno Setup
- Broader default-file-manager integration: Home, Quick Access, User Files, libraries and Recycle Bin open in fastfm; Explorer-window interception

### Changed
- Faster folder-size indexing (larger cache, depth-aware scheduling) and icon loading (4 workers, direct exe/ico extraction)

### Fixed
- Sorting tie-breaks by name; legacy shell registry overrides cleaned up

## [0.1.0] - 2026-12-28

First stable release.

### Added
- Inno Setup installer alongside the portable ZIP
- Windows ARM64 builds — native, not emulated
- Automated release CI: releases are built publicly by GitHub Actions from the tagged source
- Settings UI
- Win+E hook
- `--diag` per-component RAM breakdown

### Fixed
- Session diag test on CI (save/restore no longer needs the session lock)
- Shell and icon fixes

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

