# NetPulse Architecture

## 1. Process & Threading Model
NetPulse runs as a single native Windows process with a lean thread footprint:
1. **Main UI Thread (Slint `winit` + `femtovg`)**: Hosts both `MainWindow` and the lightweight floating `WidgetWindow`.
2. **Tokio Async Runtime (2 worker threads)**: Runs the single `NetworkMonitorEngine` polling loop, periodic ICMP/TCP reachability probes, and user-initiated manual speed tests.
3. **Dedicated SQLite Batch Writer Thread (`spawn_blocking`)**: Owns a single WAL-mode SQLite write connection fed by a bounded `tokio::sync::mpsc::channel(1024)`. Flushes batches every 5 seconds or 32 queued commands inside a single transaction.

## 2. Single Shared Monitoring Engine
Both the Main Dashboard and the Floating Desktop Widget subscribe to the same `broadcast::Sender<LiveTelemetry>`. Closing or hiding the main dashboard does not spawn a second engine or interrupt background recording; the widget continues receiving live updates directly from the shared broadcast stream.

## 3. Windows API Integration
- **Adapter Counters**: `GetIfTable2` (`MIB_IF_ROW2.InOctets` / `OutOctets`), filtering out `IF_TYPE_SOFTWARE_LOOPBACK`, `IF_TYPE_TUNNEL`, and NDIS filter pseudo-adapters to prevent double-counting.
- **IP & Gateway Discovery**: `GetAdaptersAddresses(AF_UNSPEC, GAA_FLAG_INCLUDE_GATEWAYS)` keyed by `InterfaceLuid`.
- **ICMP Ping**: `IcmpCreateFile` + `IcmpSendEcho` (works under standard `asInvoker` user permissions without raw sockets or admin elevation).
- **Floating Widget**: Native Win32 extended styles (`WS_EX_TOPMOST`, `WS_EX_LAYERED` + `SetLayeredWindowAttributes`, `WS_EX_TRANSPARENT`, `WS_EX_TOOLWINDOW`) and virtual-screen clamping via `GetSystemMetrics`.
- **Auto-Start**: Per-user `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`.

## 4. Database Architecture
- **WAL Mode + `synchronous=NORMAL`** with an 8 MB page cache cap (`PRAGMA cache_size = -8192`).
- **Versioned Migrations**: `migrations/001_initial_schema.sql` and `migrations/002_analytics_indexes.sql` tracked in `schema_migrations`.
- **Dual Granularity**: `traffic_samples` stores per-interval samples for recent graphs & peak-hour analysis (pruned by `retention_days`), while `daily_statistics` maintains incrementally upserted daily rollups for instant monthly and yearly reports.

## 5. System Tray, Window Lifecycle & Widget Dragging
- The tray is a Slint **`SystemTrayIcon`** root component (`ui/tray.slint`), not a child of a window. Its native menu (Open Dashboard, Show/Hide Widget, Check/Install Updates, Exit) is rendered by the OS; the visible tray icon keeps the Slint event loop alive when all windows are hidden.
- The custom title-bar close button and the OS close request (`Window::on_close_requested`, covering Alt+F4 and Restart Manager) share one policy: when *Minimize to Tray* is enabled the main window is **hidden** (`Window::hide()`), otherwise `slint::quit_event_loop()` starts graceful shutdown.
- `--minimized` (also written by the HKCU Run value) starts tray/widget-only: the dashboard `Window` is never shown, while the tray and enabled widget keep the process alive.
- Widget dragging uses Slint's threshold-based **`WindowMoveArea`** (the windowing system performs the move, so clicks and double-click still work). A lightweight background watcher (`src/main.rs`) polls the widget HWND rectangle via `GetWindowRect`, debounces it, clamps it to the virtual desktop (`clamp_widget_position`), and persists `widget.pos_x/pos_y`.
- Window/taskbar icons are assigned at runtime from a committed raw 32×32 RGBA buffer (`assets/netpulse-tray-32.rgba`) through `WM_SETICON` on every visible top-level window of the process; the same buffer feeds the Slint tray image. `build.rs` embeds `assets/netpulse.ico` as the executable resource icon.

## 6. Self-Updater (`src/updater.rs`)
The updater is deliberately split into pure, unit-tested decision functions and thin async I/O:
1. **Check** — `GET https://api.github.com/repos/SudhirDevOps1/NETPULSE/releases/latest` with a 12 s total timeout, a descriptive `User-Agent`, and no auth/telemetry. Drafts and prereleases are ignored; the tag is parsed as SemVer (`vX.Y.Z`, pre-release/build suffixes tolerated) and compared to the running version.
2. **Select** — the release asset must match `*Setup*.exe` and its `browser_download_url` must pass `is_trusted_download_url`: exact prefix `https://github.com/SudhirDevOps1/NETPULSE/releases/download/`, exact `.exe` suffix, exactly `<tag>/<asset>` path segments, no traversal/whitespace/quotes.
3. **Download** — only after a second explicit click. The stream is written to `%TEMP%\NetPulse-Setup-Update.exe.part` with a `0.0..=1.0` progress callback, capped at 256 MiB.
4. **Verify & finalize** — the part must be a regular file strictly larger than 1 MiB with an `MZ` header, then it is atomically renamed to `%TEMP%\NetPulse-Setup-Update.exe`.
5. **Install** — after the user clicks *Install & Restart*, the UI hides, the event loop exits, the monitor is stopped and the SQLite batch writer is drained, and only then is the installer launched detached via `cmd /c start "" <exe> /SILENT /CLOSEAPPLICATIONS /RESTARTAPPLICATIONS`. Detaching through a short-lived `cmd` reparents the installer so the installer's own `taskkill /F /T /IM netpulse.exe` hook cannot kill its process tree.

The UI state machine (`update_checking / available / downloading / ready / progress / status`) is rendered by one reusable `UpdatePanel` on both Settings and About pages, plus a non-intrusive Top Bar badge.

## 7. Windows Auto-Start (`src/platform/mod.rs`)
- Exactly one value is owned: `HKCU\Software\Microsoft\Windows\CurrentVersion\Run!NetPulse`, REG_SZ `"<current_exe>" --minimized` (built by the pure `startup_command_line`).
- Enabling uses `RegCreateKeyExW` + `RegSetValueExW`; disabling uses `RegDeleteValueW` and treats `ERROR_FILE_NOT_FOUND` as success. `is_start_with_windows_enabled` reads the value back at startup and reconciles both the Settings checkbox and `settings.json` if the OS state changed externally. A failed registry write reverts the persisted preference and checkbox.

## 8. Installer & Release Pipeline
- The Inno Setup 6 script lives at **`installer/netpulse.iss`** (paths are relative to `installer/`). It is per-user (`PrivilegesRequired=lowest`, `{localappdata}\Programs\NetPulse`), keeps the fixed upgrade `AppId`, forces `CloseApplications`, and runs hidden `taskkill /F /T /IM netpulse.exe` + `Sleep(400)` in both `PrepareToInstall` and `InitializeUninstall`. The `[Run]` entry uses `nowait postinstall` **without** `skipifsilent`, so silent updates relaunch NetPulse.
- `.github/workflows/windows-ci.yml` runs format/clippy/tests/build/ISCC on every PR and, for `v*` tags, publishes both `dist/NetPulse-Setup-<ver>-x64.exe` and a versioned portable `NetPulse-Portable-<ver>-x64.exe` to the GitHub Release. `scripts/version.py` keeps `installer/netpulse.iss`'s `MyAppVersion` in sync with the Cargo.toml SSOT for Release Please PRs.
