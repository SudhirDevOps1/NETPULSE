# NetPulse Performance & Profiling Report

## 1. Environment Transparency Note
All Windows builds, tests, Clippy checks, and installer packaging run continuously on **GitHub Actions Windows x64 runners** (`.github/workflows/windows-ci.yml`). Because CI runners are shared virtual machines with variable load, **deterministic idle CPU/RAM numbers are intentionally not fabricated here**. Instead, this report records:
1. The **verified architectural optimizations** implemented in the codebase.
2. The **reproducible Windows 10/11 profiling protocol** for capturing real `netpulse.exe` metrics locally.

## 2. Implemented Performance Optimizations
- **Bounded Memory Ring Buffer**: `SharedMonitorState::ring_buffer` is hard-capped at `86,400` samples (24 hours at 1 Hz, ~4.8 MB steady-state), preventing unbounded memory growth over weeks of uptime.
- **Downsampled Graph Rendering**: `graph_series(window_secs, 90)` bucket-averages any time window (`1m` to `24h`) to at most 90 SVG path vertices so Slint never tessellates thousands of points per frame.
- **Batched SQLite Disk Writes**: `BatchWriterHandle` coalesces up to 32 commands or 5 seconds of 1 Hz samples into a single SQLite WAL transaction, reducing disk `fsync` frequency by ~5–32×.
- **Lean Runtime Footprint**: Tokio is explicitly configured with `.worker_threads(2)`, `rusqlite` caps SQLite cache at 8 MB (`PRAGMA cache_size = -8192`), and release builds enable `opt-level = "s"`, `lto = "thin"`, and symbol stripping.
- **On-Demand Updater, Zero Background Cost**: Release checks and downloads run only after explicit clicks; no update polling timer exists. The download streams in small chunks and never buffers the installer in memory.
- **Widget Position Watcher**: A single sleeping thread polls the widget HWND every 650 ms and performs registry/file work only after a debounced position change (two stable samples), so idle cost is one `GetWindowRect` every ~0.65 s. The tray icon is rendered by the OS shell, not the Slint scene graph.

## 3. How to Profile on Windows 10/11
Run the release binary and capture reproducible metrics with PowerShell or Windows Performance Recorder (WPR):
```powershell
# Measure startup working set (RAM), CPU, and thread count
$p = Start-Process .\target\release\netpulse.exe -PassThru
Start-Sleep -Seconds 10
Get-Process -Id $p.Id | Select-Object ProcessName, @{N='RAM_MB';E={[math]::Round($_.WorkingSet64/1MB,2)}}, CPU, Threads
```

### Target Budgets (Windows 11 x64)
| Metric | Target |
| :--- | :---: |
| Cold startup to first paint | `< 500 ms` |
| Idle background working set (tray + widget) | `< 35 MB` |
| Steady-state 1 Hz polling CPU | `< 0.5%` |
