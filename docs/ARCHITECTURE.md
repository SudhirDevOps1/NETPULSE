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
