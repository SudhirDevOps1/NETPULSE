//! NetPulse test suite: throughput math, counter anomalies, adapter selection,
//! database migrations/aggregations/exports, settings persistence, UI helpers.
//!
//! Lives inside the lib crate (unit-test harness) because the standalone integration
//! test binary crashed at startup on Windows runners (0xc0000005) regardless of test.

use crate::config::{AppSettings, SpeedUnit};
use crate::db::queries::AnalyticsPeriod;
use crate::db::Database;
use crate::export::{export_period_csv, export_period_json};
use crate::monitor::types::{AdapterKind, AdapterSnapshot, SampleAnomaly, ThroughputCalculator};
use crate::monitor::windows_api::select_active_adapter;
use chrono::NaiveDate;
use rusqlite::params;
use tempfile::tempdir;

#[test]
fn test_throughput_calculation_accuracy() {
    let mut calc = ThroughputCalculator::new(15_000);
    // Initial baseline returns 0 and marks InitialBaseline
    let (dl0, ul0, rx0, tx0, anom0) = calc.compute(101, 1_000_000, 500_000, 1_000);
    assert_eq!((dl0, ul0, rx0, tx0), (0.0, 0.0, 0, 0));
    assert_eq!(anom0, Some(SampleAnomaly::InitialBaseline));

    // +10 MB rx and +2.5 MB tx over exactly 2.0 seconds -> 5 MB/s DL, 1.25 MB/s UL
    let (dl1, ul1, rx1, tx1, anom1) = calc.compute(101, 11_000_000, 3_000_000, 3_000);
    assert_eq!(anom1, None);
    assert_eq!(rx1, 10_000_000);
    assert_eq!(tx1, 2_500_000);
    assert!((dl1 - 5_000_000.0).abs() < 1e-6);
    assert!((ul1 - 1_250_000.0).abs() < 1e-6);
}

#[test]
fn test_counter_reset_and_sleep_resume_handling() {
    let mut calc = ThroughputCalculator::new(15_000);
    calc.compute(202, 50_000_000, 20_000_000, 10_000);

    // Counter drops below previous (driver reset) -> zero spike, re-baselines cleanly
    let (dl, ul, rx, tx, anom) = calc.compute(202, 100_000, 50_000, 11_000);
    assert_eq!((dl, ul, rx, tx), (0.0, 0.0, 0, 0));
    assert_eq!(anom, Some(SampleAnomaly::CounterReset));

    // Next normal tick after reset calculates accurately from new baseline
    let (dl2, _, rx2, _, anom2) = calc.compute(202, 1_100_000, 150_000, 12_000);
    assert_eq!(anom2, None);
    assert_eq!(rx2, 1_000_000);
    assert!((dl2 - 1_000_000.0).abs() < 1e-6);

    // Sleep/resume gap (60 seconds > 15s max_gap) -> zero spike, re-baselines cleanly
    let (dl3, ul3, _, _, anom3) = calc.compute(202, 99_000_000, 99_000_000, 72_000);
    assert_eq!((dl3, ul3), (0.0, 0.0));
    assert_eq!(anom3, Some(SampleAnomaly::SleepOrResumeGap));
}

#[test]
fn test_adapter_switching_and_selection_priority() {
    let wifi = AdapterSnapshot {
        luid: 1,
        name: "Wi-Fi".into(),
        description: "Intel Wi-Fi 6E".into(),
        kind: AdapterKind::Wifi,
        is_up: true,
        is_physical: true,
        mac_address: "AA:BB:CC:DD:EE:01".into(),
        ipv4_address: "192.168.1.105".into(),
        ipv6_address: String::new(),
        gateway_address: "192.168.1.1".into(),
        link_speed_bps: 1_200_000_000,
        in_octets: 0,
        out_octets: 0,
    };
    let ethernet = AdapterSnapshot {
        luid: 2,
        name: "Ethernet".into(),
        description: "Realtek PCIe GbE".into(),
        kind: AdapterKind::Ethernet,
        is_up: true,
        is_physical: true,
        mac_address: "AA:BB:CC:DD:EE:02".into(),
        ipv4_address: "192.168.1.106".into(),
        ipv6_address: String::new(),
        gateway_address: "192.168.1.1".into(),
        link_speed_bps: 1_000_000_000,
        in_octets: 0,
        out_octets: 0,
    };

    // Ethernet preferred over Wi-Fi when both are physical + up + have gateway
    let both = [wifi.clone(), ethernet.clone()];
    let chosen = select_active_adapter(&both, None).unwrap();
    assert_eq!(chosen.luid, 2);

    // Explicit user preference overrides default priority
    let pair = [wifi, ethernet];
    let chosen_pref = select_active_adapter(&pair, Some(1)).unwrap();
    assert_eq!(chosen_pref.luid, 1);
}

#[test]
fn test_database_migrations_and_aggregations_and_exports() {
    let dir = tempdir().unwrap();
    let db_path = dir.path().join("test_netpulse.db");
    let db = Database::open(&db_path).unwrap();

    assert_eq!(db.schema_version().unwrap(), 2);
    assert!(db.check_integrity().unwrap());

    // Seed verified deterministic daily_statistics rows across 2025 and 2026
    let conn = db.connect().unwrap();
    let rows = [
        (
            "2025-06-15",
            10i64,
            5_000_000_000i64,
            1_000_000_000i64,
            100i64,
            2_000_000.0,
            500_000.0,
            12_000_000.0,
            4_000_000.0,
        ),
        (
            "2026-11-20",
            10,
            2_000_000_000,
            500_000_000,
            50,
            1_000_000.0,
            250_000.0,
            8_000_000.0,
            2_000_000.0,
        ),
        (
            "2026-12-29",
            10,
            3_000_000_000,
            1_000_000_000,
            60,
            1_500_000.0,
            300_000.0,
            10_000_000.0,
            3_000_000.0,
        ),
        (
            "2026-12-30",
            10,
            4_000_000_000,
            1_500_000_000,
            80,
            2_400_000.0,
            600_000.0,
            15_000_000.0,
            5_000_000.0,
        ),
    ];
    for r in rows {
        conn.execute(
            "INSERT INTO daily_statistics
             (local_date, interface_luid, rx_bytes, tx_bytes, sample_count, sum_download_bps, sum_upload_bps, max_download_bps, max_upload_bps, updated_at_utc)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, '2026-12-30T12:00:00Z')",
            params![r.0, r.1, r.2, r.3, r.4, r.5, r.6, r.7, r.8],
        )
        .unwrap();
    }

    let anchor = NaiveDate::from_ymd_opt(2026, 12, 30).unwrap();

    // Today
    let today = db
        .query_analytics_anchored(AnalyticsPeriod::Today, anchor)
        .unwrap();
    assert_eq!(today.rx_bytes, 4_000_000_000);
    assert_eq!(today.tx_bytes, 1_500_000_000);
    assert_eq!(today.total_bytes, 5_500_000_000);

    // Yesterday
    let yest = db
        .query_analytics_anchored(AnalyticsPeriod::Yesterday, anchor)
        .unwrap();
    assert_eq!(yest.rx_bytes, 3_000_000_000);

    // Current Month (Dec 2026 = Dec 29 + Dec 30)
    let cm = db
        .query_analytics_anchored(AnalyticsPeriod::CurrentMonth, anchor)
        .unwrap();
    assert_eq!(cm.rx_bytes, 7_000_000_000);
    assert_eq!(cm.daily_breakdown.len(), 2);

    // Previous Month (Nov 2026)
    let pm = db
        .query_analytics_anchored(AnalyticsPeriod::PreviousMonth, anchor)
        .unwrap();
    assert_eq!(pm.rx_bytes, 2_000_000_000);

    // Previous Year (2025)
    let py = db
        .query_analytics_anchored(AnalyticsPeriod::PreviousYear, anchor)
        .unwrap();
    assert_eq!(py.rx_bytes, 5_000_000_000);

    // Custom range validation (invalid reversed dates must return error)
    let invalid = db.query_analytics_anchored(
        AnalyticsPeriod::Custom {
            start: anchor,
            end: NaiveDate::from_ymd_opt(2026, 12, 1).unwrap(),
        },
        anchor,
    );
    assert!(invalid.is_err());

    // CSV & JSON export verification
    let csv_path = dir.path().join("export.csv");
    export_period_csv(
        &db,
        AnalyticsPeriod::Custom {
            start: NaiveDate::from_ymd_opt(2026, 12, 1).unwrap(),
            end: anchor,
        },
        &csv_path,
    )
    .unwrap();
    let csv_text = std::fs::read_to_string(&csv_path).unwrap();
    assert!(csv_text.contains("2026-12-29"));
    assert!(csv_text.contains("2026-12-30"));

    let json_path = dir.path().join("export.json");
    export_period_json(
        &db,
        AnalyticsPeriod::Custom {
            start: NaiveDate::from_ymd_opt(2026, 12, 1).unwrap(),
            end: anchor,
        },
        "custom",
        &json_path,
    )
    .unwrap();
    let json_text = std::fs::read_to_string(&json_path).unwrap();
    assert!(json_text.contains(concat!("NetPulse ", env!("CARGO_PKG_VERSION"))));
    assert!(json_text.contains("7000000000"));

    // Backup & restore verification
    let backup_path = dir.path().join("backup.sqlite");
    db.backup_to(&backup_path).unwrap();
    assert!(backup_path.exists());
    db.restore_from(&backup_path).unwrap();
}

#[test]
fn test_settings_persistence_and_validation() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("settings.json");

    let mut cfg = AppSettings {
        speed_unit: SpeedUnit::MBps,
        sampling_interval_ms: 2000,
        ..AppSettings::default()
    };
    cfg.widget.opacity = 0.85;
    cfg.save_to_path(&path).unwrap();

    let loaded = AppSettings::load_from_path(&path).unwrap();
    assert_eq!(loaded, cfg);

    // Invalid polling interval rejected
    cfg.sampling_interval_ms = 10;
    assert!(cfg.validate().is_err());
}

#[test]
fn test_startup_command_line_quotes_path_and_appends_flag() {
    use crate::platform::startup_command_line;
    use std::path::Path;

    let with_flag =
        startup_command_line(Path::new(r"C:\Program Files\NetPulse\netpulse.exe"), true);
    assert_eq!(
        with_flag,
        r#""C:\Program Files\NetPulse\netpulse.exe" --minimized"#
    );

    let without_flag = startup_command_line(Path::new(r"C:\Apps\NetPulse\netpulse.exe"), false);
    assert_eq!(without_flag, r#""C:\Apps\NetPulse\netpulse.exe""#);
    // Paths without spaces are still quoted for safety.
    assert!(without_flag.starts_with('"') && without_flag.ends_with('"'));
}

#[test]
fn test_widget_position_clamp_recovers_offscreen_coordinates() {
    use crate::platform::clamp_widget_position;

    // Far off the top-left edge -> brought back to the virtual desktop origin.
    let (x, y) = clamp_widget_position(-9_999, -9_999, 264, 78);
    assert!(x > -9_999 && y > -9_999);

    // Far beyond the bottom-right -> clamped inside the desktop.
    let (x2, y2) = clamp_widget_position(99_999, 99_999, 264, 78);
    assert!(x2 < 99_999 && y2 < 99_999);
}

#[test]
fn test_updater_module_is_wired_and_version_surfaces_exist() {
    // The updater module must be reachable from the library root and the
    // installer script must live at the relocated installer/ path.
    assert!(crate::updater::LATEST_RELEASE_URL.starts_with("https://"));
    assert!(crate::updater::TRUSTED_DOWNLOAD_PREFIX
        .starts_with("https://github.com/SudhirDevOps1/NETPULSE/releases/download/"));

    let installer = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("installer")
        .join("netpulse.iss");
    assert!(installer.exists(), "installer/netpulse.iss must exist");
}
