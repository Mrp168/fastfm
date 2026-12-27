# Contributing to fastfm

Thanks for helping. fastfm is a small, focused codebase (~24k lines of Rust, Win32 + GDI, no UI framework) — contributions that keep it fast and dependency-light are the most valuable.

## Reporting bugs

Open an issue with:
- What you did, what happened, what you expected
- Windows version and whether fastfm ran elevated
- The output of `fastfm.exe --diag | Out-Host` (16 self-checks + timings from your machine)

## Benchmark reports

Results from hardware we don't have — HDDs, low-end CPUs, ARM64, network shares — are especially welcome. Use `--diag` and `--bench-threads`, run each test at least 5 times, and report medians with your CPU, drive, and antivirus noted.

## Pull requests

- `cargo build --release` must succeed; run `--diag` before and after your change
- Performance claims need measurements: before/after medians, same machine, same workload
- New dependencies need a strong justification — the current count is 5
- Keep the UI thread off the disk: listing, icons, and file operations stay asynchronous
