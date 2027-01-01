# Changelog

All notable changes to NetPulse are documented in this file.

This file is owned and updated automatically by
[Release Please](https://github.com/googleapis/release-please) — do not edit by hand.

## [1.1.1](https://github.com/SudhirDevOps1/NETPULSE/compare/v1.1.0...v1.1.1) (2027-01-01)


### 🐛 Bug Fixes

* **ui:** 🐛 make layout responsive and add dashboard scroll ([#10](https://github.com/SudhirDevOps1/NETPULSE/issues/10)) ([8e378c6](https://github.com/SudhirDevOps1/NETPULSE/commit/8e378c6712b9d78b5ae13967245ab2858216a140))

## [1.1.0](https://github.com/SudhirDevOps1/NETPULSE/compare/v1.0.0...v1.1.0) (2027-01-01)


### ✨ Features

* **ui:** ✨ pixel-perfect dashboard UI and reliability fixes ([#4](https://github.com/SudhirDevOps1/NETPULSE/issues/4)) ([2bc1889](https://github.com/SudhirDevOps1/NETPULSE/commit/2bc18898237b57f2349fbb04374b518bea45fb49))
* **updater:** ✨ one-click updater, tray and draggable widget ([#6](https://github.com/SudhirDevOps1/NETPULSE/issues/6)) ([3a56af7](https://github.com/SudhirDevOps1/NETPULSE/commit/3a56af7e282cfe38e24777bd5487a1c55691ef88))


### 🐛 Bug Fixes

* **tests:** 🐛 use CARGO_PKG_VERSION in export JSON test ([#8](https://github.com/SudhirDevOps1/NETPULSE/issues/8)) ([a9f1b6f](https://github.com/SudhirDevOps1/NETPULSE/commit/a9f1b6f8d37f9bc5d32588c6cb153515207db756))


### 📚 Documentation

* **showcase:** 📝 overhaul README, docs, banner and GitHub Pages ([#7](https://github.com/SudhirDevOps1/NETPULSE/issues/7)) ([790eaa9](https://github.com/SudhirDevOps1/NETPULSE/commit/790eaa98dd72d2cda23a53b7a37595e17d98018a))


### 🔧 Build System

* **deps:** bump the actions group across 1 directory with 6 updates ([#3](https://github.com/SudhirDevOps1/NETPULSE/issues/3)) ([3ef530d](https://github.com/SudhirDevOps1/NETPULSE/commit/3ef530d20983328a83b3e6d37683c57f0328c7c6))

## [1.0.0](https://github.com/SudhirDevOps1/NETPULSE/releases/tag/v1.0.0) (2026-12-30)

Initial release.

### ✨ Features

- Real Windows network monitoring via `GetIfTable2` / `GetAdaptersAddresses` / native WLAN API
- Premium dashboard: live KPI cards with sparklines and real trend deltas, real-time graph,
  Wi-Fi connection card (SSID / band / signal), donut usage overview, period-backed statistics
- Floating always-on-top desktop widget with compact/expanded modes, opacity, lock, click-through
- Local SQLite (WAL) historical analytics with batched writes and full period queries
- Diagnostics: ICMP ping, DNS lookup, IP lookup, connectivity audit
- Manual on-demand speed test (never runs in background)
- CSV/JSON exports, database backup & restore
- Configurable toast notifications and privacy-first dark/light themes
