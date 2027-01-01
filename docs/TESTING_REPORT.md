# NetPulse Testing & Verification Report

## 1. Automated Verification Executed in Build Sandbox
The following checks were executed directly against the packaged repository files:

- PASS: Migrations 001 & 002 applied cleanly (10 tables, 9 indexes).
- PASS: Foreign keys, daily_statistics upsert, monthly sum, and peak-hour queries verified.
- PASS: PRAGMA integrity_check and SQLite online backup verified.
- PASS: Static audit confirmed zero TODO / todo!() / unimplemented!() placeholders across all .rs and .slint files.

## 2. Rust Integration & Unit Test Suite — EXECUTED, ALL GREEN (2026-12-30)
`cargo test --all-targets` was executed on Rust stable (Linux sandbox) against the real codebase:
**8/8 tests passed** — 5 integration tests + 3 new unit tests (`test_donut_arcs_cover_full_circle`, `test_axis_labels_and_ceiling`, `test_trend_delta`). `cargo clippy --all-targets` is warning-free and `cargo fmt --all -- --check` passes. The full Windows MSVC build + test + Inno Setup packaging runs in GitHub Actions on every push to `main`.

The following real automated tests are implemented in `tests/integration_tests.rs` and wired into `.github/workflows/windows-ci.yml`:

| Test Name | Covered Requirement |
| :--- | :--- |
| `test_throughput_calculation_accuracy` | Exact 64-bit counter delta / elapsed-time throughput math |
| `test_counter_reset_and_sleep_resume_handling` | Zero-spike recovery on driver counter resets and >15s sleep/resume gaps |
| `test_adapter_switching_and_selection_priority` | Physical Ethernet vs Wi-Fi priority and explicit user adapter preference |
| `test_database_migrations_and_aggregations_and_exports` | SQLite migrations v1–v2, `PRAGMA integrity_check`, Today/Yesterday/Month/Previous Year/Custom queries, reversed-date validation, CSV & JSON exports, and online backup/restore |
| `test_settings_persistence_and_validation` | Atomic JSON settings save/load and input bounds validation |

## 3. Running Full Verification on Windows
```powershell
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-targets -- --nocapture
```

## 4. Self-Updater, Auto-Start & Tray Addendum (2027-01-01)

New automated coverage (runs in the same `cargo test --all-targets` job):

| Test | Covered Requirement |
| :--- | :--- |
| `updater::tests::semver_parses_and_compares` | `vX.Y.Z` parsing, pre-release/build suffix tolerance, strict three-component rejection, newer-than ordering |
| `updater::tests::trusted_url_validation_is_strict` | Exact GitHub download prefix + `.exe` suffix, rejection of wrong host/scheme, path traversal, extra path segments, whitespace |
| `updater::tests::selects_newer_setup_asset_only` | End-to-end release JSON selection: newer tag + trusted `*Setup*.exe`; same/older version and prerelease ignored |
| `updater::tests::rejects_release_with_only_untrusted_asset` | A release whose setup asset points off-domain yields no update |
| `updater::tests::validates_pe_size_and_header` | Rejects tiny files, wrong `MZ` header, missing files; accepts `> 1 MiB` + `MZ` |
| `updater::tests::finalize_replaces_destination_atomically` | `.part` validation → atomic rename, stale destination replacement, part cleanup |
| `suite::test_startup_command_line_quotes_path_and_appends_flag` | Exact HKCU Run command quoting and `--minimized` flag |
| `suite::test_widget_position_clamp_recovers_offscreen_coordinates` | Off-screen and beyond-desktop widget coordinates are clamped |
| `suite::test_updater_module_is_wired_and_version_surfaces_exist` | Updater endpoints/constants and relocated `installer/netpulse.iss` are present |

Manual/CI verification matrix for this change:

- **Format/lint/test/build/installer**: the `NetPulse Windows CI` workflow is the authoritative build environment (no local builds are run by policy). It executes `cargo fmt --check`, `cargo clippy -D warnings`, the full test suite (with runner-AV retries), release build, and ISCC packaging.
- **Release assets**: on a `v*` tag the release job uploads `NetPulse-Setup-<ver>-x64.exe` **and** `NetPulse-Portable-<ver>-x64.exe`.
- **Updater happy path** (manual on a tagged release): Settings → Check shows the badge/card → Download shows 0–100% progress → Install hides the window/tray, flushes SQLite, launches `/SILENT /CLOSEAPPLICATIONS /RESTARTAPPLICATIONS`, and the Inno `PrepareToInstall` taskkill hook closes the old binary before upgrade.
- **Offline/error path**: with networking disabled, Check reports a friendly failure and never offers Download; a tampered/short download fails the size/`MZ` validation and is deleted.
- **Auto-start**: toggling Settings writes/deletes the single HKCU `NetPulse` value; `--minimized` starts tray/widget-only; deleting the value externally and reopening reconciles the checkbox.
- **Widget drag**: dragging the widget moves it; the position persists across restart and is clamped after monitor disconnect; locking disables dragging while preserving double-click-to-open.
- **Tray**: left-click/Open restores the window; Hide/Show Widget toggles and persists; Exit drains the database before process exit.
