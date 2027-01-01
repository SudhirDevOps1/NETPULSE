<div align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset=".github/assets/banner.svg">
    <img src=".github/assets/banner.svg" alt="NetPulse — Monitor. Analyze. Understand." width="100%">
  </picture>

  <br/>

  <h3>Native Windows 10/11 Network Speed Monitor, Analytics Dashboard &amp; Floating Widget</h3>
  <p>Built with <b>Rust</b>, <b>Slint</b>, <b>Windows IP Helper APIs</b>, and <b>local SQLite (WAL)</b> — zero telemetry, zero admin rights.</p>

  <p>
    <a href="https://github.com/SudhirDevOps1/NETPULSE/releases/latest"><img src="https://img.shields.io/github/v/release/SudhirDevOps1/NETPULSE?style=for-the-badge&color=3b82f6" alt="Latest Release"></a>
    <a href="https://github.com/SudhirDevOps1/NETPULSE/actions/workflows/windows-ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/SudhirDevOps1/NETPULSE/windows-ci.yml?branch=main&style=for-the-badge&label=Windows%20CI" alt="Windows CI"></a>
    <a href="https://github.com/SudhirDevOps1/NETPULSE/actions/workflows/codeql.yml"><img src="https://img.shields.io/github/actions/workflow/status/SudhirDevOps1/NETPULSE/codeql.yml?branch=main&style=for-the-badge&label=CodeQL" alt="CodeQL"></a>
    <a href="https://github.com/SudhirDevOps1/NETPULSE/actions/workflows/security.yml"><img src="https://img.shields.io/github/actions/workflow/status/SudhirDevOps1/NETPULSE/security.yml?branch=main&style=for-the-badge&label=Security" alt="Security"></a>
    <a href="https://github.com/SudhirDevOps1/NETPULSE/releases"><img src="https://img.shields.io/github/downloads/SudhirDevOps1/NETPULSE/total?style=for-the-badge&color=10b981" alt="Downloads"></a>
    <a href="LICENSE"><img src="https://img.shields.io/github/license/SudhirDevOps1/NETPULSE?style=for-the-badge&color=a855f7" alt="License"></a>
  </p>

  <p>
    <a href="https://sudhirdevops1.github.io/NETPULSE/"><b>🌐 Live Showcase</b></a> •
    <a href="#-quick-install"><b>⬇️ Download</b></a> •
    <a href="#-features"><b>✨ Features</b></a> •
    <a href="#-self-updater--privacy"><b>🔄 Updater</b></a> •
    <a href="#-build-from-source"><b>🛠️ Build</b></a> •
    <a href="#-documentation"><b>📚 Docs</b></a>
  </p>
</div>

---

## 🖥️ Showcase

<p align="center">
  <img src="docs/screenshots/dashboard.png" alt="NetPulse Live Dashboard — Neon Dark Theme" width="100%">
</p>

> Explore the full interactive product showcase on **[GitHub Pages →](https://sudhirdevops1.github.io/NETPULSE/)**

---

## ✨ Features

| Feature | What it delivers |
| :--- | :--- |
| **📡 Real Windows Monitoring** | Reads 64-bit `MIB_IF_ROW2` counters via `GetIfTable2` and IP/gateway info via `GetAdaptersAddresses`. Handles counter resets, adapter switching, and sleep/resume with **zero fake spikes**. |
| **🌐 Connectivity Separation** | Separates local adapter RX/TX throughput from real internet reachability verified via native `IcmpSendEcho` (with TCP-443 fallback). |
| **🎨 Neon Dashboard UI** | 4 live KPI cards with sparklines & trend deltas, real-time graph (`1m / 5m / 1h / 1d / 1w`), Wi-Fi card, usage donut, Statistics, History, Network, Tools, Diagnostics, Manual Speed Test, Reports, Settings & About. Dark navy ⇄ Light theme toggle. |
| **📶 Native Wi-Fi Enrichment** | Real SSID, band (`2.4 / 5 / 6 GHz`), and signal strength from Windows WLAN API (`wlanapi`), plus single-request on-demand ISP/public-IP lookup (`ipinfo.io`, never polled). |
| **🪟 Floating Desktop Widget** | Always-on-top secondary window sharing the single monitor engine. **Drag anywhere** (`WindowMoveArea`), position persisted & clamped across monitors, opacity (`WS_EX_LAYERED`), position lock, click-through (`WS_EX_TRANSPARENT`), double-click to restore. |
| **🧭 System Tray & `--minimized`** | Native notification-area icon (`ui/tray.slint`) with Open Dashboard, Show/Hide Widget, Check/Install Updates & Exit. Closing hides to tray; Exit drains SQLite gracefully. |
| **🔄 One-Click Self-Updater** | Strictly **user-gated** GitHub Releases updater: Check → URL pin verification → streamed `.part` download → `> 1 MiB` + `MZ` PE check → atomic rename → detached `/SILENT /CLOSEAPPLICATIONS /RESTARTAPPLICATIONS`. |
| **📊 Local SQLite Analytics (WAL)** | Batched writes (5s or 32 samples) with indexed queries for Today, Yesterday, 7d, 30d, Month, Year & Custom Ranges, plus CSV/JSON export & online backups. |
| **🧪 Diagnostics & Speed Test** | Real ICMP ping with packet loss & RFC-3550 jitter, DNS timing, connectivity audit, and manual HTTPS speed tests (never run in the background). |
| **🛡️ Privacy-First & No Admin** | `asInvoker` manifest, data stored locally in `%LOCALAPPDATA%\NetPulse`, optional per-user `HKCU\...\Run!NetPulse` auto-start (`"<exe>" --minimized`). |

---

## ⬇️ Quick Install

> **System Requirements:** Windows 10 / 11 (x64) · No administrator privileges required.

### Option 1: Installer (Recommended)
1. Download **`NetPulse-Setup-<version>-x64.exe`** from **[Latest Release](https://github.com/SudhirDevOps1/NETPULSE/releases/latest)**.
2. Run it — installs per-user into `%LOCALAPPDATA%\Programs\NetPulse` (no UAC prompt).
3. Optional desktop shortcut and auto-start are **unchecked by default**.

### Option 2: Portable Executable
- Download **`NetPulse-Portable-<version>-x64.exe`** from the same release page and run it anywhere — no installation required.

### Option 3: Latest CI Artifact
- Grab `netpulse-windows-x64-setup` from **Actions → NetPulse Windows CI → latest `main` run**.

---

## 🔄 Self-Updater & Privacy

NetPulse **never** phones home, **never** sends telemetry, and **never** downloads or installs updates automatically.

```
[Click: Check for Updates]
        │
        ▼
  GET api.github.com/repos/SudhirDevOps1/NETPULSE/releases/latest  (12s timeout)
        │
        ▼
  Strict SemVer compare + URL pin check
  (https://github.com/SudhirDevOps1/NETPULSE/releases/download/<tag>/*Setup*.exe)
        │
        ▼
[Click: Download Update]  →  streams to %TEMP%\NetPulse-Setup-Update.exe.part (max 256 MiB)
        │
        ▼
  Validate (> 1 MiB + MZ PE header)  →  atomic rename
        │
        ▼
[Click: Install & Restart]  →  flush SQLite  →  detached /SILENT /CLOSEAPPLICATIONS /RESTARTAPPLICATIONS
```

| Outbound Request | Trigger | Purpose |
| :--- | :--- | :--- |
| Ping target (default `1.1.1.1`) | Background | ICMP/TCP internet reachability |
| Cloudflare speed test | Manual click only | HTTPS download/upload test |
| `ipinfo.io` | On-demand (cached) | ISP & public IP card |
| `api.github.com` / `github.com` | Manual click only | Self-updater release check & download |

---

## 🛠️ Build from Source

### Prerequisites
- Rust `1.80+` (`x86_64-pc-windows-msvc`)
- Visual Studio Build Tools (C++ workload)
- *(Optional)* Inno Setup 6 for `Setup.exe`

```powershell
git clone https://github.com/SudhirDevOps1/NETPULSE.git
cd NETPULSE

# Verify & run
cargo test --all-targets
cargo build --release
.\target\release\netpulse.exe

# Package installer (outputs dist\NetPulse-Setup-<version>-x64.exe)
& "C:\Program Files (x86)\Inno Setup 6\ISCC.exe" installer\netpulse.iss
```

---

## ⚙️ CI/CD & Quality Gates

Every pull request and push to `main` is verified automatically:

| Workflow | Purpose |
| :--- | :--- |
| [`windows-ci.yml`](.github/workflows/windows-ci.yml) | `cargo fmt`, `clippy -D warnings`, `cargo test`, release build, Inno Setup & tag release upload |
| [`codeql.yml`](.github/workflows/codeql.yml) | Static security analysis for **Rust** and **GitHub Actions** |
| [`security.yml`](.github/workflows/security.yml) | Secrets scan (`gitleaks`), FS scan (`trivy`), dependency vulnerabilities (`OSV`) |
| [`release-please.yml`](.github/workflows/release-please.yml) | Automated semantic versioning, changelog & GitHub Releases |
| [`version-check.yml`](.github/workflows/version-check.yml) | Ensures `Cargo.toml` and `installer/netpulse.iss` versions stay in sync |
| [`commit-convention.yml`](.github/workflows/commit-convention.yml) | Enforces conventional PR titles with emoji |
| [`pages.yml`](.github/workflows/pages.yml) | Deploys the showcase website to GitHub Pages |

---

## 📚 Documentation

| Document | Description |
| :--- | :--- |
| [🏗️ Architecture](docs/ARCHITECTURE.md) | Threading model, Windows APIs, SQLite WAL, tray, widget drag & updater design |
| [⚡ Performance Report](docs/PERFORMANCE_REPORT.md) | Memory ring buffer, downsampling, batch writer & Windows profiling guide |
| [🧪 Testing Report](docs/TESTING_REPORT.md) | Unit & integration test matrix, updater/tray/auto-start verification |
| [📝 Changelog](CHANGELOG.md) | Release history maintained by Release Please |
| [🤝 Contributing](CONTRIBUTING.md) | Setup, PR workflow & ground rules |
| [🔤 Commit Convention](COMMIT_CONVENTION.md) | `<type>(<scope>): <emoji> <subject>` rules |
| [🔒 Security Policy](SECURITY.md) | Supported versions, disclosure process & outbound network scope |
| [📜 Code of Conduct](CODE_OF_CONDUCT.md) | Community standards |

---

<div align="center">
  <sub>Made with ❤️ in Rust &amp; Slint by <a href="https://github.com/SudhirDevOps1">SudhirDevOps1</a> • <a href="LICENSE">MIT License</a></sub>
</div>
