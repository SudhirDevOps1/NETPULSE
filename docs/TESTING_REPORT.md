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
