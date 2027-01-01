<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset=".github/assets/banner.svg">
    <img src=".github/assets/banner.svg" alt="NetPulse — Monitor. Analyze. Understand." width="720">
  </picture>
</p>

[![Release](https://img.shields.io/github/v/release/SudhirDevOps1/NETPULSE?style=flat-square)](https://github.com/SudhirDevOps1/NETPULSE/releases/latest)
[![CI](https://github.com/SudhirDevOps1/NETPULSE/actions/workflows/windows-ci.yml/badge.svg?branch=main)](https://github.com/SudhirDevOps1/NETPULSE/actions)
[![Release Please](https://github.com/SudhirDevOps1/NETPULSE/actions/workflows/release-please.yml/badge.svg)](https://github.com/SudhirDevOps1/NETPULSE/actions/workflows/release-please.yml)
[![CodeQL](https://github.com/SudhirDevOps1/NETPULSE/actions/workflows/codeql.yml/badge.svg)](https://github.com/SudhirDevOps1/NETPULSE/actions/workflows/codeql.yml)
[![Security](https://github.com/SudhirDevOps1/NETPULSE/actions/workflows/security.yml/badge.svg)](https://github.com/SudhirDevOps1/NETPULSE/actions/workflows/security.yml)
[![License](https://img.shields.io/github/license/SudhirDevOps1/NETPULSE?style=flat-square)](LICENSE)
[![Downloads](https://img.shields.io/github/downloads/SudhirDevOps1/NETPULSE/total?style=flat-square)](https://github.com/SudhirDevOps1/NETPULSE/releases)
[![Last Commit](https://img.shields.io/github/last-commit/SudhirDevOps1/NETPULSE?style=flat-square)](https://github.com/SudhirDevOps1/NETPULSE/commits/main)

# NetPulse — Monitor. Analyze. Understand.

**NetPulse** is a native Windows 10/11 desktop internet speed and network monitoring application built with **Rust**, **Slint**, **Windows IP Helper APIs (`windows` crate)**, and **local SQLite**.

![NetPulse Dashboard](docs/screenshots/dashboard.png)

## Key Features

- **Real Windows Network Monitoring**: Reads 64-bit `MIB_IF_ROW2` byte counters via `GetIfTable2` and IP/gateway metadata via `GetAdaptersAddresses`. Handles counter resets, adapter switching, and sleep/resume without fake spikes.
- **Interface Throughput vs. Internet Connectivity**: Separates local adapter RX/TX byte counters from external internet reachability verified via native `IcmpSendEcho` (with TCP-443 fallback).
- **Premium Neon Dashboard UI**: Dashboard (4 live KPI cards with real sparklines & trend deltas, real-time graph with 1m/5m/1h/1d/1w range chips and true Mbps axis labels, Wi-Fi connection card with SSID/band/signal strength, donut usage overview, period-backed statistics card, Quick Tools), Statistics, History, Network, Tools hub, Diagnostics, Manual Speed Test, Desktop Widget Controls, Reports, Settings, and About pages. Dark navy ⇄ light theme toggle, both persisted.
- **Native Wi-Fi Enrichment**: Real SSID, band (2.4/5/6 GHz) and signal strength from the Windows WLAN API (`wlanapi`), plus cached on-demand ISP/public-IP lookup via ipinfo.io (single request, never polled).
- **Floating Always-On-Top Desktop Widget**: Lightweight secondary Slint window sharing the single background monitoring engine. **Drag it anywhere** (native threshold-based `WindowMoveArea`, position persisted and clamped to the virtual desktop), with compact/expanded modes, configurable opacity (`WS_EX_LAYERED`), position lock, click-through (`WS_EX_TRANSPARENT`), and multi-monitor coordinate clamping. Double-click restores the dashboard.
- **System Tray Icon & Menu**: A native notification-area icon (Slint `SystemTrayIcon`) with Open Dashboard, Show/Hide Widget, Check for Updates, Install Update, and Exit. Closing the window hides it to the tray instead of quitting; the tray Exit performs the full graceful shutdown (monitor stop + SQLite drain).
- **One-Click, User-Gated Self-Updater**: Checks the official GitHub Releases API **only when you click “Check for Updates”** (12s timeout, no telemetry), compares SemVer tags, and offers a non-intrusive **“Update Available (vX.Y.Z)”** badge plus Settings/About update cards. Download is a separate explicit click: the asset is strictly pinned to `https://github.com/SudhirDevOps1/NETPULSE/releases/download/` `*Setup*.exe`, streamed to `%TEMP%\NetPulse-Setup-Update.exe.part` with a live progress bar, validated (`> 1 MiB` + `MZ` PE header), atomically renamed, and only then launched with `/SILENT /CLOSEAPPLICATIONS /RESTARTAPPLICATIONS`. Nothing is ever downloaded or installed automatically.
- **Local Historical Analytics (SQLite WAL)**: Batched writes (flushed every 5s or 32 samples) with indexed queries for Today, Yesterday, Last 7 Days, Last 30 Days, Current/Previous Month, Current/Previous Year, and Custom Date Ranges.
- **Diagnostics & Manual Speed Test**: Real ICMP ping with packet loss & RFC-3550 jitter, DNS lookup timing, full connectivity audit, and on-demand HTTPS speed tests (never run in the background).
- **Privacy-First & No Admin Required**: Uses an `asInvoker` Windows manifest, stores all data locally in `%LOCALAPPDATA%\NetPulse`, and manages the single `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` value `NetPulse` (`"<exe>" --minimized`) for optional auto-start — created/verified/deleted cleanly with no administrator rights. `--minimized` starts tray/widget-only.

## Build & Installation (Windows 10/11 x64)

### Prerequisites
- Rust `1.80+` (`rustup` with `x86_64-pc-windows-msvc` toolchain)
- Visual Studio Build Tools (C++ workload for MSVC linker)

### Install setup.exe (recommended)
1. Grab **`NetPulse-Setup-<version>-x64.exe`** from [Releases](https://github.com/SudhirDevOps1/NETPULSE/releases/latest), or download the `netpulse-windows-x64-setup` artifact from **Actions → NetPulse Windows CI → test-and-build**. A portable **`NetPulse-Portable-<version>-x64.exe`** is also published on every version tag.
2. Run the installer — it installs per-user into `%LOCALAPPDATA%\Programs\NetPulse` (no admin/UAC). Optionally enable the desktop shortcut and the auto-start task; both are unchecked by default.
3. Future updates arrive through the in-app updater (Settings → Updates or the top-bar badge): **Check → Download → Install**, all explicit. The silent installer closes running NetPulse processes (`CloseApplications=force` + taskkill hooks) and relaunches the app.

> The installer script lives at [`installer/netpulse.iss`](installer/netpulse.iss) (Inno Setup 6). The old root-level `installer.iss` was relocated there.

### Build & Run from source
```powershell
git clone <your-repo-url>
cd netpulse
cargo test --all-targets
cargo build --release
.\target\release\netpulse.exe
```

### Build setup.exe locally
```powershell
cargo build --release
# Install Inno Setup 6, then (paths in the script are relative to installer\):
& "C:\Program Files (x86)\Inno Setup 6\ISCC.exe" installer\netpulse.iss
# outputs dist\NetPulse-Setup-<version>-x64.exe
```

### Continuous Integration
GitHub Actions workflow (`.github/workflows/windows-ci.yml`) runs on pushes to `main`/`develop`, version tags (`v*`), and pull requests targeting `main`: `cargo fmt --all -- --check`, `cargo clippy --all-targets --all-features -- -D warnings`, `cargo test --all-targets`, a release build of `netpulse.exe`, and Inno Setup packaging via `installer/netpulse.iss`. The portable exe and setup exe are uploaded as workflow artifacts; on `v*` tags both `NetPulse-Setup-<version>-x64.exe` and a versioned `NetPulse-Portable-<version>-x64.exe` are published to the GitHub Release (Release Please opens/updates the release PR and tag from `main`). CodeQL, security scans (gitleaks, Trivy, OSV), version checks, and PR-title convention checks run in companion workflows.

## Documentation
- [Architecture & Design Decisions](docs/ARCHITECTURE.md)
- [Performance & Profiling Report](docs/PERFORMANCE_REPORT.md)
- [Testing & Verification Report](docs/TESTING_REPORT.md)

## Contributing & Community

- Contributing guide: [CONTRIBUTING.md](CONTRIBUTING.md) — commit style in [COMMIT_CONVENTION.md](COMMIT_CONVENTION.md)
- Security policy: [SECURITY.md](SECURITY.md) · Changelog: [CHANGELOG.md](CHANGELOG.md)
- Releases are automated by **Release Please**; for every `v*` tag CI publishes both the Inno Setup installer and the portable `netpulse.exe` to [Releases](https://github.com/SudhirDevOps1/NETPULSE/releases). The in-app updater consumes exactly those release assets.
