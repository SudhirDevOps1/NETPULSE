#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use chrono::{Local, NaiveDate};
use netpulse::config::{format_bytes, AppSettings, SpeedUnit, WidgetMode};
use netpulse::db::batch_writer::spawn_batch_writer;
use netpulse::db::queries::AnalyticsPeriod;
use netpulse::db::Database;
use netpulse::diagnostics::dns::lookup_dns;
use netpulse::diagnostics::ipinfo::{fetch_public_ip_info, IpInfo};
use netpulse::diagnostics::ping::run_ping_series;
use netpulse::diagnostics::run_troubleshooting;
use netpulse::export::{export_period_csv, export_period_json};
use netpulse::monitor::NetworkMonitorEngine;
use netpulse::notifications::NotificationEngine;
use netpulse::platform::{
    apply_app_icons_to_process_windows, clamp_widget_position, is_start_with_windows_enabled,
    schedule_widget_styles, set_start_with_windows, window_rect_by_title, windows_display_name,
};
use netpulse::speedtest::{available_servers, run_manual_speed_test};
use netpulse::updater::{self, UpdateInfo};
use netpulse::{
    axis_labels, build_svg_fill_path, build_svg_line_path, donut_arc_paths, donut_arc_slices,
    format_duration, nice_axis_ceiling, trend_delta,
};
use slint::{ComponentHandle, PhysicalPosition, PhysicalSize, SharedString};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;
use tracing::{error, info, warn};

slint::include_modules!();

/// 32x32 RGBA tray/window icon (committed raw pixels, no runtime decoder).
const TRAY_ICON_RGBA: &[u8] = include_bytes!("../assets/netpulse-tray-32.rgba");

/// Builds the Slint image used by the native `SystemTrayIcon`.
fn build_tray_icon() -> slint::Image {
    let mut buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(32, 32);
    let bytes = buffer.make_mut_bytes();
    let n = bytes.len().min(TRAY_ICON_RGBA.len());
    bytes[..n].copy_from_slice(&TRAY_ICON_RGBA[..n]);
    slint::Image::from_rgba8(buffer)
}

/// Shared handle to the update selected by the last successful check.
type SharedUpdateInfo = Arc<Mutex<Option<UpdateInfo>>>;

/// Runs the read-only GitHub release check and reflects every state transition
/// in both the dashboard and the tray menu. Never downloads anything.
fn spawn_update_check(
    rt: &tokio::runtime::Runtime,
    main_weak: slint::Weak<MainWindow>,
    tray_weak: Option<slint::Weak<TrayIcon>>,
    info_store: SharedUpdateInfo,
) {
    if let Some(w) = main_weak.upgrade() {
        w.set_update_checking(true);
        w.set_update_status(SharedString::from(
            "Contacting the official GitHub release service…",
        ));
    }
    rt.spawn(async move {
        let result = updater::fetch_latest_update(env!("CARGO_PKG_VERSION")).await;
        let _ = slint::invoke_from_event_loop(move || {
            let main = main_weak.upgrade();
            let tray = tray_weak.as_ref().and_then(|w| w.upgrade());
            match result {
                Ok(Some(info)) => {
                    let version = info.version.clone();
                    if let Ok(mut guard) = info_store.lock() {
                        *guard = Some(info);
                    }
                    if let Some(w) = main {
                        w.set_update_checking(false);
                        w.set_update_available(true);
                        w.set_update_ready(false);
                        w.set_update_version(SharedString::from(version.as_str()));
                        w.set_update_status(SharedString::from(format!(
                            "{version} is available. Download only when you choose — the installer is size- and PE-verified before launch."
                        )));
                    }
                    if let Some(t) = tray {
                        t.set_update_version(SharedString::from(version));
                    }
                }
                Ok(None) => {
                    if let Ok(mut guard) = info_store.lock() {
                        *guard = None;
                    }
                    if let Some(w) = main {
                        w.set_update_checking(false);
                        w.set_update_available(false);
                        w.set_update_ready(false);
                        w.set_update_progress(0.0);
                        w.set_update_version(SharedString::from(""));
                        w.set_update_status(SharedString::from(format!(
                            "You're running the latest version (v{}).",
                            env!("CARGO_PKG_VERSION")
                        )));
                    }
                    if let Some(t) = tray {
                        t.set_update_version(SharedString::from(""));
                        t.set_update_ready(false);
                    }
                }
                Err(e) => {
                    if let Some(w) = main {
                        w.set_update_checking(false);
                        w.set_update_status(SharedString::from(format!(
                            "Update check failed: {e}. Check your connection and try again."
                        )));
                    }
                }
            }
        });
    });
}

/// Streams the selected installer with progress, then validates and atomically
/// renames it. Triggered only by an explicit "Download" click.
fn spawn_update_download(
    rt: &tokio::runtime::Runtime,
    main_weak: slint::Weak<MainWindow>,
    info_store: SharedUpdateInfo,
) {
    let info = match info_store.lock() {
        Ok(guard) => guard.clone(),
        Err(_) => None,
    };
    let Some(info) = info else {
        if let Some(w) = main_weak.upgrade() {
            w.set_update_status(SharedString::from(
                "Please check for updates before downloading.",
            ));
        }
        return;
    };

    if let Some(w) = main_weak.upgrade() {
        w.set_update_downloading(true);
        w.set_update_ready(false);
        w.set_update_progress(0.0);
        w.set_update_status(SharedString::from("Downloading update… 0%"));
    }

    rt.spawn(async move {
        let progress_weak = main_weak.clone();
        let download = updater::download_update(&info, move |fraction| {
            let weak = progress_weak.clone();
            let pct = (fraction * 100.0).round() as i32;
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(w) = weak.upgrade() {
                    w.set_update_progress(fraction);
                    w.set_update_status(SharedString::from(format!(
                        "Downloading update… {pct}%"
                    )));
                }
            });
        })
        .await;

        let _ = slint::invoke_from_event_loop(move || {
            if let Some(w) = main_weak.upgrade() {
                match download {
                    Ok(path) => {
                        let name = path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("NetPulse-Setup-Update.exe")
                            .to_string();
                        w.set_update_downloading(false);
                        w.set_update_progress(1.0);
                        w.set_update_ready(true);
                        w.set_update_status(SharedString::from(format!(
                            "Verified {name}. Click “Install & Restart” — NetPulse closes cleanly and the silent installer takes over."
                        )));
                    }
                    Err(e) => {
                        w.set_update_downloading(false);
                        w.set_update_progress(0.0);
                        w.set_update_status(SharedString::from(format!("Download failed: {e}")));
                    }
                }
            }
        });
    });
}

/// Shared "Install & Restart" path: marks the pending install, hides UI
/// immediately (tray icon removed), and asks the event loop to exit so the
/// normal graceful shutdown + installer launch can run after cleanup.
fn begin_install_flow(
    pending_install: &AtomicBool,
    main_weak: &slint::Weak<MainWindow>,
    tray_weak: &Option<slint::Weak<TrayIcon>>,
) {
    if !updater::installer_path().exists() {
        if let Some(w) = main_weak.upgrade() {
            w.set_update_status(SharedString::from(
                "No verified installer is ready. Download an update first.",
            ));
        }
        return;
    }
    pending_install.store(true, Ordering::SeqCst);
    if let Some(w) = main_weak.upgrade() {
        let _ = w.hide();
    }
    if let Some(t) = tray_weak.as_ref().and_then(|tw| tw.upgrade()) {
        let _ = t.hide();
    }
    let _ = slint::quit_event_loop();
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // 1. Initialize local rolling file + stdout structured logging (privacy-first, local only).
    let data_dir = AppSettings::data_dir()?;
    let log_dir = data_dir.join("logs");
    std::fs::create_dir_all(&log_dir)?;
    let file_appender = tracing_appender::rolling::daily(&log_dir, "netpulse.log");
    let (non_blocking, _log_guard) = tracing_appender::non_blocking(file_appender);
    tracing_subscriber::fmt()
        .with_writer(non_blocking)
        .with_ansi(false)
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "netpulse=info".into()),
        )
        .init();

    info!(
        "Starting NetPulse v{} — Monitor. Analyze. Understand.",
        env!("CARGO_PKG_VERSION")
    );

    // 2. Load validated settings & open SQLite database with versioned migrations.
    let settings_path = data_dir.join("settings.json");
    let settings = Arc::new(RwLock::new(AppSettings::load_from_path(&settings_path)?));
    let db_path = data_dir.join("netpulse.db");
    let db = Database::open(&db_path)?;
    match db.check_integrity() {
        Ok(ok) => info!(
            "SQLite integrity check: {}",
            if ok { "OK" } else { "FAILED" }
        ),
        Err(e) => warn!("SQLite integrity check could not be completed: {e}"),
    }
    let retention_days = read_settings(&settings).retention_days;
    if let Err(e) = db.prune_old_records(retention_days) {
        warn!("Failed to prune expired local records: {e}");
    }

    let (today_rx, today_tx) = match db.query_today_totals() {
        Ok(totals) => totals,
        Err(e) => {
            warn!("Failed to load today's usage totals: {e}");
            (0, 0)
        }
    };
    // Baseline for the honest "Data Today vs Yesterday" trend indicator.
    let initial_yesterday_total = match db.query_analytics(AnalyticsPeriod::Yesterday) {
        Ok(stats) => stats.total_bytes as f64,
        Err(e) => {
            warn!("Failed to load yesterday's usage baseline: {e}");
            0.0
        }
    };
    let yesterday_total = Arc::new(RwLock::new(initial_yesterday_total));

    // 3. Start Tokio runtime, batched DB writer, notification engine, and single shared Monitor Engine.
    let rt = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2) // Lean thread footprint
            .enable_all()
            .build()?,
    );

    let _rt_guard = rt.enter();
    let db_writer = spawn_batch_writer(db.clone());
    let notifier = Arc::new(NotificationEngine::new(db_writer.clone()));
    let monitor = NetworkMonitorEngine::new(today_rx, today_tx);
    let monitor_state = monitor.state();
    let shutdown_flag = monitor.shutdown_handle();
    let monitor_handle = monitor.spawn(
        Arc::clone(&settings),
        db_writer.clone(),
        Arc::clone(&notifier),
    );

    // Cached public IP / ISP metadata. Fetched at most once per session on first
    // connectivity plus on explicit user request — never polled continuously.
    let isp_info: Arc<RwLock<Option<IpInfo>>> = Arc::new(RwLock::new(None));
    let isp_fetched = Arc::new(AtomicBool::new(false));

    // 4. Create Main Dashboard Window and Lightweight Floating Desktop Widget Window.
    let main_window = MainWindow::new()?;
    let widget_window = WidgetWindow::new()?;

    // Native system tray (Windows notification area). A failure here must never
    // block the dashboard, so the app keeps running without a tray icon.
    let tray = TrayIcon::new().ok();
    if let Some(tray_icon) = tray.as_ref() {
        tray_icon.set_tray_icon(build_tray_icon());
        let _ = tray_icon.show();
        info!("System tray icon initialized");
    } else {
        warn!("System tray icon unavailable; close-to-tray will minimize instead");
    }
    let tray_present = tray.is_some();
    let tray_weak: Option<slint::Weak<TrayIcon>> = tray.as_ref().map(|t| t.as_weak());

    main_window.set_os_label(SharedString::from(windows_display_name()));
    main_window.set_app_version(SharedString::from(format!(
        "v{}",
        env!("CARGO_PKG_VERSION")
    )));

    // Apply initial settings to UI controls.
    {
        let cfg = read_settings(&settings);
        main_window.set_speed_unit_index(cfg.speed_unit.to_index());
        main_window.set_sampling_interval_ms(cfg.sampling_interval_ms as i32);
        main_window.set_retention_days(cfg.retention_days as i32);
        main_window.set_start_with_windows(cfg.start_with_windows);
        main_window.set_minimize_to_tray(cfg.minimize_to_tray_on_close);
        main_window.set_widget_enabled(cfg.widget.enabled);
        main_window.set_widget_always_on_top(cfg.widget.always_on_top);
        main_window.set_widget_compact(cfg.widget.mode == WidgetMode::Compact);
        main_window.set_widget_opacity(cfg.widget.opacity.clamp(0.35, 1.0));
        main_window.set_widget_locked(cfg.widget.locked);
        main_window.set_widget_click_through(cfg.widget.click_through);
        main_window.set_notify_enabled(cfg.notifications.enabled);
        main_window.set_notify_disconnect(cfg.notifications.on_disconnect);
        main_window.set_notify_high_latency(cfg.notifications.on_high_latency);
        main_window.set_high_latency_ms(cfg.notifications.high_latency_threshold_ms as i32);
        main_window.set_db_path_text(SharedString::from(db_path.to_string_lossy().as_ref()));
        main_window.set_custom_start_date(SharedString::from(
            (Local::now().date_naive() - chrono::Duration::days(7))
                .format("%Y-%m-%d")
                .to_string(),
        ));
        main_window.set_custom_end_date(SharedString::from(
            Local::now().date_naive().format("%Y-%m-%d").to_string(),
        ));
        main_window
            .global::<Palette>()
            .set_dark(cfg.theme.as_str() != "daylight_light");

        let (w, h) = cfg.widget.size_preset.dimensions(cfg.widget.mode);
        let (cx, cy) =
            clamp_widget_position(cfg.widget.pos_x, cfg.widget.pos_y, w as i32, h as i32);
        widget_window.window().set_size(PhysicalSize::new(w, h));
        widget_window
            .window()
            .set_position(PhysicalPosition::new(cx, cy));
        widget_window.set_compact_mode(cfg.widget.mode == WidgetMode::Compact);
        widget_window.set_opacity_level(cfg.widget.opacity.clamp(0.35, 1.0));
        widget_window.set_locked(cfg.widget.locked);
        widget_window.set_keep_on_top(cfg.widget.always_on_top);
        if cfg.widget.enabled {
            let _ = widget_window.show();
            schedule_widget_styles(
                cfg.widget.always_on_top,
                cfg.widget.opacity.clamp(0.35, 1.0),
                cfg.widget.click_through,
            );
        }

        // Reconcile the auto-start toggle with the real HKCU Run value, which
        // can be removed externally or by the installer's task cleanup.
        let registry_startup = is_start_with_windows_enabled();
        if registry_startup != cfg.start_with_windows {
            info!(
                "Auto-start config ({}) differs from registry ({registry_startup}); reconciling UI/config",
                cfg.start_with_windows
            );
            main_window.set_start_with_windows(registry_startup);
            if let Ok(mut guard) = settings.write() {
                guard.start_with_windows = registry_startup;
                if let Err(e) = guard.save_to_path(&settings_path) {
                    warn!("Could not persist reconciled auto-start state: {e}");
                }
            }
        }
        if let Some(tray_icon) = tray.as_ref() {
            tray_icon.set_widget_visible(cfg.widget.enabled);
        }
    }

    // 5. Wire live telemetry broadcast -> MainWindow + WidgetWindow (single monitoring engine).
    let refresh_notify = Arc::new(tokio::sync::Notify::new());
    {
        let notify = Arc::clone(&refresh_notify);
        main_window.on_refresh_graph(move || {
            notify.notify_one();
        });
    }
    let refresh_kick = Arc::clone(&refresh_notify);

    let main_weak = main_window.as_weak();
    let widget_weak = widget_window.as_weak();
    let state_for_ui = Arc::clone(&monitor_state);
    let settings_for_ui = Arc::clone(&settings);
    let isp_for_ui = Arc::clone(&isp_info);
    let yesterday_for_ui = Arc::clone(&yesterday_total);
    let mut telemetry_rx = monitor.subscribe();

    rt.spawn(async move {
        let mut deltas_warmed = false;

        loop {
            let snap = tokio::select! {
                res = telemetry_rx.recv() => match res {
                    Ok(snap) => snap,
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
                        warn!("UI telemetry stream lagged; skipped {skipped} updates");
                        continue;
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                },
                _ = refresh_notify.notified() => {
                    match state_for_ui.latest.read() {
                        Ok(guard) => guard.clone(),
                        Err(poisoned) => poisoned.into_inner().clone(),
                    }
                }
            };

            let cfg = read_settings(&settings_for_ui);
            let (dl_val, dl_unit) = cfg.speed_unit.format_bytes_per_sec(snap.download_bps);
            let (ul_val, ul_unit) = cfg.speed_unit.format_bytes_per_sec(snap.upload_bps);
            let latency_str = snap
                .latency_ms
                .map(|m| format!("{m:.0}"))
                .unwrap_or_else(|| "--".into());
            let total_today = snap.today_rx_bytes.saturating_add(snap.today_tx_bytes);
            let dl_pct = if total_today > 0 {
                ((snap.today_rx_bytes as f64 / total_today as f64) * 100.0).round() as i32
            } else {
                0
            };
            let ul_pct = if total_today > 0 { 100 - dl_pct } else { 0 };

            let adapter_name = snap
                .active_adapter
                .as_ref()
                .map(|a| a.name.clone())
                .unwrap_or_else(|| "No Active Adapter".into());
            let adapter_type = snap
                .active_adapter
                .as_ref()
                .map(|a| a.kind.display_label().to_string())
                .unwrap_or_else(|| "Disconnected".into());
            let ipv4 = snap
                .active_adapter
                .as_ref()
                .map(|a| a.ipv4_address.clone())
                .unwrap_or_default();
            let gateway = snap
                .active_adapter
                .as_ref()
                .map(|a| a.gateway_address.clone())
                .unwrap_or_default();
            let mac = snap
                .active_adapter
                .as_ref()
                .map(|a| a.mac_address.clone())
                .unwrap_or_default();
            let link_mbps = snap
                .active_adapter
                .as_ref()
                .map(|a| format!("{} Mbps", a.link_speed_bps / 1_000_000))
                .unwrap_or_else(|| "--".into());

            // Wi-Fi enrichment: SSID, band and signal strength from the native WLAN API.
            let is_wifi = snap
                .active_adapter
                .as_ref()
                .map(|a| a.kind == netpulse::monitor::types::AdapterKind::Wifi)
                .unwrap_or(false);
            let connection_label = if is_wifi {
                match snap.wifi_band_ghz {
                    Some(band) if band > 0.0 => format!("{adapter_type} • {band:.0} GHz"),
                    _ => adapter_type.clone(),
                }
            } else {
                adapter_type.clone()
            };
            let network_name = if is_wifi {
                snap.wifi_ssid
                    .clone()
                    .unwrap_or_else(|| adapter_name.clone())
            } else {
                adapter_name.clone()
            };
            let signal_pct = if is_wifi {
                snap.wifi_signal_pct.unwrap_or(0)
            } else if snap.active_adapter.is_some() {
                100 // Wired link: full negotiated link speed is the honest analog
            } else {
                0
            };

            let isp = match isp_for_ui.read() {
                Ok(guard) => guard.as_ref().map(format_isp_label),
                Err(poisoned) => poisoned.into_inner().as_ref().map(format_isp_label),
            }
            .unwrap_or_else(|| "Detecting...".into());

            // Real trend deltas: compare the newest measured half-window with the previous one.
            let series_120 = state_for_ui.graph_series(120, 60);
            let half = series_120.len() / 2;
            let (cur_dl_avg, prev_dl) = avg_halves(&series_120, half, 0);
            let (cur_ul_avg, prev_ul) = avg_halves(&series_120, half, 1);
            let (dl_delta, dl_up) = trend_delta(cur_dl_avg, prev_dl);
            let (ul_delta, ul_up) = trend_delta(cur_ul_avg, prev_ul);
            // Latency: compare the two most recent valid ping samples (zeros mean missing).
            let lat_series = state_for_ui.latency_series(600, 60);
            let mut valid_latency = lat_series.iter().copied().filter(|v| *v > 0.0).rev();
            let (lat_delta, lat_up, lat_good) = match (valid_latency.next(), valid_latency.next()) {
                (Some(cur), Some(prev)) => {
                    let (d, up) = trend_delta(cur, prev);
                    (d, up, !up) // For latency, down is good
                }
                _ => (0, true, true),
            };
            // Data Today vs yesterday's real SQLite total (refreshed on date rollover).
            let yesterday_bytes = match yesterday_for_ui.read() {
                Ok(guard) => *guard,
                Err(poisoned) => *poisoned.into_inner(),
            };
            let (data_delta, data_up) = if yesterday_bytes > 0.0 {
                trend_delta(total_today as f64, yesterday_bytes)
            } else {
                (0, true)
            };

            let dl_good = dl_delta >= 0;
            let ul_good = ul_delta >= 0;
            let deltas_ready = deltas_warmed;
            let dl_delta_text = if deltas_ready && dl_delta != 0 {
                format!("{dl_delta:+}%")
            } else {
                String::new()
            };
            let ul_delta_text = if deltas_ready && ul_delta != 0 {
                format!("{ul_delta:+}%")
            } else {
                String::new()
            };
            let lat_delta_text = if deltas_ready && lat_delta != 0 {
                format!("{lat_delta:+}%")
            } else {
                String::new()
            };
            let data_delta_text = if deltas_ready && data_delta != 0 {
                format!("{data_delta:+}%")
            } else {
                String::new()
            };
            deltas_warmed = true;

            let state_clone = Arc::clone(&state_for_ui);
            let main_w = main_weak.clone();
            let widget_w = widget_weak.clone();
            let last_updated = Local::now().format("%H:%M:%S").to_string();
            let conn_dur = format_duration(snap.connection_duration_secs);
            let data_today_text = format_bytes(total_today);
            let today_download_text = format_bytes(snap.today_rx_bytes);
            let today_upload_text = format_bytes(snap.today_tx_bytes);
            let slices = donut_arc_slices(dl_pct as f64 / 100.0);
            let (donut_dl, donut_ul) = donut_arc_paths(dl_pct as f64 / 100.0);
            let usage_dl_today = today_download_text.clone();
            let usage_ul_today = today_upload_text.clone();
            let usage_total_today = data_today_text.clone();
            let widget_dl_text = format!("{dl_val} {dl_unit}");
            let widget_ul_text = format!("{ul_val} {ul_unit}");
            let widget_latency_text = format!("{latency_str} ms");
            let widget_today_text = data_today_text.clone();
            let widget_adapter = adapter_name.clone();
            let internet_connected = snap.internet_reachable;
            let speed_unit = cfg.speed_unit;

            let _ = slint::invoke_from_event_loop(move || {
                if let Some(mw) = main_w.upgrade() {
                    let window_secs = match mw.get_graph_range_index() {
                        0 => 60,
                        1 => 300,
                        2 => 3_600,
                        3 => 86_400,
                        _ => 604_800,
                    };
                    let series = state_clone.graph_series(window_secs, 90);
                    let dl_pts: Vec<f64> = series.iter().map(|(d, _)| *d).collect();
                    let ul_pts: Vec<f64> = series.iter().map(|(_, u)| *u).collect();
                    let peak = dl_pts
                        .iter()
                        .chain(ul_pts.iter())
                        .copied()
                        .fold(0.0_f64, f64::max);
                    let ceiling = nice_axis_ceiling(peak);
                    let labels = axis_labels(ceiling);

                    // Smooth glowing sparklines from real measurement series (per-card true scale).
                    let spark = |pts: &[f64]| -> (String, String) {
                        let p = pts.iter().copied().fold(0.0_f64, f64::max).max(1.0);
                        (
                            build_svg_line_path(pts, p, 320.0, 60.0),
                            build_svg_fill_path(pts, p, 320.0, 60.0),
                        )
                    };
                    let spark_series = state_clone.graph_series(300, 40);
                    let dl_spark_pts: Vec<f64> = spark_series.iter().map(|(d, _)| *d).collect();
                    let ul_spark_pts: Vec<f64> = spark_series.iter().map(|(_, u)| *u).collect();
                    // Data Today sparkline: cumulative transferred bytes across the window (real).
                    let mut cum = Vec::with_capacity(spark_series.len());
                    let mut acc = 0.0_f64;
                    for (d, u) in &spark_series {
                        acc += d + u;
                        cum.push(acc);
                    }
                    let lat_spark_pts = state_clone.latency_series(600, 40);
                    let conn_spark_pts = state_clone.latency_series(600, 64);

                    let (dl_spark, dl_spark_fill) = spark(&dl_spark_pts);
                    let (ul_spark, ul_spark_fill) = spark(&ul_spark_pts);
                    let (lat_spark, lat_spark_fill) = spark(&lat_spark_pts);
                    let (data_spark, data_spark_fill) = spark(&cum);
                    let conn_peak = conn_spark_pts
                        .iter()
                        .copied()
                        .fold(0.0_f64, f64::max)
                        .max(1.0);
                    let conn_spark = build_svg_line_path(&conn_spark_pts, conn_peak, 240.0, 44.0);
                    let conn_spark_fill =
                        build_svg_fill_path(&conn_spark_pts, conn_peak, 240.0, 44.0);

                    mw.set_download_speed(SharedString::from(dl_val.as_str()));
                    mw.set_download_unit(SharedString::from(dl_unit));
                    mw.set_upload_speed(SharedString::from(ul_val.as_str()));
                    mw.set_upload_unit(SharedString::from(ul_unit));
                    mw.set_latency_text(SharedString::from(latency_str.as_str()));
                    mw.set_data_today_text(SharedString::from(data_today_text.as_str()));
                    mw.set_today_download_text(SharedString::from(today_download_text.as_str()));
                    mw.set_today_upload_text(SharedString::from(today_upload_text.as_str()));
                    mw.set_download_share_pct(dl_pct);
                    mw.set_upload_share_pct(ul_pct);
                    mw.set_internet_connected(internet_connected);
                    mw.set_adapter_name(SharedString::from(adapter_name.as_str()));
                    mw.set_adapter_type(SharedString::from(adapter_type.as_str()));
                    mw.set_ip_address(SharedString::from(ipv4.as_str()));
                    mw.set_gateway_address(SharedString::from(gateway.as_str()));
                    mw.set_mac_address(SharedString::from(mac.as_str()));
                    mw.set_link_speed_text(SharedString::from(link_mbps.as_str()));
                    mw.set_connection_label(SharedString::from(connection_label.as_str()));
                    mw.set_network_name(SharedString::from(network_name.as_str()));
                    mw.set_signal_pct(signal_pct as i32);
                    mw.set_isp_name(SharedString::from(isp.as_str()));
                    mw.set_connection_duration(SharedString::from(conn_dur.as_str()));
                    mw.set_last_updated_text(SharedString::from(last_updated.as_str()));
                    mw.set_dl_delta_text(SharedString::from(dl_delta_text.as_str()));
                    mw.set_dl_delta_up(dl_up);
                    mw.set_dl_delta_good(dl_good);
                    mw.set_ul_delta_text(SharedString::from(ul_delta_text.as_str()));
                    mw.set_ul_delta_up(ul_up);
                    mw.set_ul_delta_good(ul_good);
                    mw.set_lat_delta_text(SharedString::from(lat_delta_text.as_str()));
                    mw.set_lat_delta_up(lat_up);
                    mw.set_lat_delta_good(lat_good);
                    mw.set_data_delta_text(SharedString::from(data_delta_text.as_str()));
                    mw.set_data_delta_up(data_up);
                    mw.set_data_delta_good(data_delta >= 0);
                    mw.set_dl_spark_path(SharedString::from(dl_spark.as_str()));
                    mw.set_dl_spark_fill_path(SharedString::from(dl_spark_fill.as_str()));
                    mw.set_ul_spark_path(SharedString::from(ul_spark.as_str()));
                    mw.set_ul_spark_fill_path(SharedString::from(ul_spark_fill.as_str()));
                    mw.set_lat_spark_path(SharedString::from(lat_spark.as_str()));
                    mw.set_lat_spark_fill_path(SharedString::from(lat_spark_fill.as_str()));
                    mw.set_data_spark_path(SharedString::from(data_spark.as_str()));
                    mw.set_data_spark_fill_path(SharedString::from(data_spark_fill.as_str()));
                    mw.set_conn_spark_path(SharedString::from(conn_spark.as_str()));
                    mw.set_conn_spark_fill_path(SharedString::from(conn_spark_fill.as_str()));
                    mw.set_dl_graph_path(SharedString::from(build_svg_line_path(
                        &dl_pts, ceiling, 640.0, 200.0,
                    )));
                    mw.set_dl_fill_path(SharedString::from(build_svg_fill_path(
                        &dl_pts, ceiling, 640.0, 200.0,
                    )));
                    mw.set_ul_graph_path(SharedString::from(build_svg_line_path(
                        &ul_pts, ceiling, 640.0, 200.0,
                    )));
                    mw.set_ul_fill_path(SharedString::from(build_svg_fill_path(
                        &ul_pts, ceiling, 640.0, 200.0,
                    )));
                    mw.set_label_max(SharedString::from(labels[0].as_str()));
                    mw.set_label_75(SharedString::from(labels[1].as_str()));
                    mw.set_label_50(SharedString::from(labels[2].as_str()));
                    mw.set_label_25(SharedString::from(labels[3].as_str()));
                    mw.set_donut_dl_path(SharedString::from(donut_dl.as_str()));
                    mw.set_donut_ul_path(SharedString::from(donut_ul.as_str()));
                    mw.set_donut_slice_0(SharedString::from(slices[0].as_str()));
                    mw.set_donut_slice_1(SharedString::from(slices[1].as_str()));
                    mw.set_donut_slice_2(SharedString::from(slices[2].as_str()));
                    mw.set_donut_slice_3(SharedString::from(slices[3].as_str()));
                    mw.set_donut_slice_4(SharedString::from(slices[4].as_str()));
                    mw.set_donut_total_text(SharedString::from(data_today_text.as_str()));
                    mw.set_donut_dl_text(SharedString::from(today_download_text.as_str()));
                    mw.set_donut_ul_text(SharedString::from(today_upload_text.as_str()));

                    if mw.get_usage_tab() == 0 {
                        mw.set_usage_dl_text(SharedString::from(usage_dl_today.as_str()));
                        mw.set_usage_ul_text(SharedString::from(usage_ul_today.as_str()));
                        mw.set_usage_total_text(SharedString::from(usage_total_today.as_str()));
                    }

                    // Status bar averages: real means over the last measured minute,
                    // formatted in the user's configured speed unit.
                    let series_60 = state_clone.graph_series(60, 60);
                    let avg_dl = if series_60.is_empty() {
                        0.0
                    } else {
                        series_60.iter().map(|(d, _)| d).sum::<f64>() / series_60.len() as f64
                    };
                    let avg_ul = if series_60.is_empty() {
                        0.0
                    } else {
                        series_60.iter().map(|(_, u)| u).sum::<f64>() / series_60.len() as f64
                    };
                    let (avg_dl_val, avg_dl_unit) = speed_unit.format_bytes_per_sec(avg_dl);
                    let (avg_ul_val, avg_ul_unit) = speed_unit.format_bytes_per_sec(avg_ul);
                    mw.set_avg_download_text(SharedString::from(format!(
                        "{avg_dl_val} {avg_dl_unit}"
                    )));
                    mw.set_avg_upload_text(SharedString::from(format!(
                        "{avg_ul_val} {avg_ul_unit}"
                    )));
                }

                if let Some(ww) = widget_w.upgrade() {
                    ww.set_download_text(SharedString::from(widget_dl_text.as_str()));
                    ww.set_upload_text(SharedString::from(widget_ul_text.as_str()));
                    ww.set_latency_text(SharedString::from(widget_latency_text.as_str()));
                    ww.set_today_total_text(SharedString::from(widget_today_text.as_str()));
                    ww.set_connected(internet_connected);
                    ww.set_adapter_label(SharedString::from(widget_adapter.as_str()));
                }
            });
        }
    });
    // Draw the first frame from the real snapshot immediately instead of waiting for the next tick.
    refresh_kick.notify_one();

    // Refresh yesterday's baseline whenever the local calendar date rolls over.
    {
        let yesterday_c = Arc::clone(&yesterday_total);
        let db_c = db.clone();
        let shutdown_c = Arc::clone(&shutdown_flag);
        rt.spawn(async move {
            let mut last_date = Local::now().date_naive();
            loop {
                tokio::time::sleep(Duration::from_secs(30)).await;
                if shutdown_c.load(Ordering::Relaxed) {
                    break;
                }
                let today = Local::now().date_naive();
                if today == last_date {
                    continue;
                }
                last_date = today;
                let db_inner = db_c.clone();
                let result = tokio::task::spawn_blocking(move || {
                    db_inner
                        .query_analytics(AnalyticsPeriod::Yesterday)
                        .map(|s| s.total_bytes as f64)
                })
                .await;
                match result {
                    Ok(Ok(total)) => match yesterday_c.write() {
                        Ok(mut guard) => *guard = total,
                        Err(poisoned) => *poisoned.into_inner() = total,
                    },
                    Ok(Err(e)) => warn!("Failed to refresh yesterday's usage baseline: {e}"),
                    Err(e) => warn!("Yesterday baseline refresh task failed: {e}"),
                }
            }
        });
    }

    // Auto-fetch ISP metadata once per session when internet first becomes reachable.
    // The fetched flag is only set after a successful response; failures retry politely.
    {
        let isp_c = Arc::clone(&isp_info);
        let fetched_c = Arc::clone(&isp_fetched);
        let mw_weak = main_window.as_weak();
        let state_c = Arc::clone(&monitor_state);
        rt.spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(15)).await;
                if fetched_c.load(Ordering::Relaxed) {
                    break;
                }
                let reachable = match state_c.latest.read() {
                    Ok(guard) => guard.internet_reachable,
                    Err(poisoned) => poisoned.into_inner().internet_reachable,
                };
                if !reachable {
                    continue;
                }
                match fetch_public_ip_info().await {
                    Ok(info) => {
                        let label = format_isp_label(&info);
                        match isp_c.write() {
                            Ok(mut guard) => *guard = Some(info),
                            Err(poisoned) => *poisoned.into_inner() = Some(info),
                        }
                        fetched_c.store(true, Ordering::Relaxed);
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(w) = mw_weak.upgrade() {
                                w.set_isp_name(SharedString::from(label));
                            }
                        });
                        break;
                    }
                    Err(e) => {
                        warn!("Automatic ISP lookup failed; will retry later: {e}");
                        tokio::time::sleep(Duration::from_secs(45)).await;
                    }
                }
            }
        });
    }

    // 6. Window controls (custom frameless title bar).
    {
        let mw_weak = main_window.as_weak();
        main_window.on_minimize_window(move || {
            if let Some(w) = mw_weak.upgrade() {
                w.window().set_minimized(true);
            }
        });
    }
    {
        let mw_weak = main_window.as_weak();
        main_window.on_maximize_window(move || {
            if let Some(w) = mw_weak.upgrade() {
                let next = !w.get_window_maximized();
                w.set_window_maximized(next);
                w.window().set_maximized(next);
            }
        });
    }
    {
        let mw_weak = main_window.as_weak();
        let settings_c = Arc::clone(&settings);
        main_window.on_close_window(move || {
            let minimize_to_tray = read_settings(&settings_c).minimize_to_tray_on_close;
            if minimize_to_tray {
                if let Some(w) = mw_weak.upgrade() {
                    if tray_present {
                        // Hide completely so the app lives in the tray + widget.
                        let _ = w.hide();
                    } else {
                        w.window().set_minimized(true);
                    }
                }
            } else {
                let _ = slint::quit_event_loop();
            }
        });
    }
    // OS-level close (Alt+F4, taskbar context menu, Restart Manager used by
    // the installer's CloseApplications) must follow the same preference as
    // the custom title-bar close button.
    {
        let mw_weak = main_window.as_weak();
        let settings_c = Arc::clone(&settings);
        main_window.window().on_close_requested(move || {
            let minimize_to_tray = read_settings(&settings_c).minimize_to_tray_on_close;
            if minimize_to_tray {
                // We fully handle the gesture (hide to tray or minimize), so
                // tell Slint not to perform its default close/hide itself.
                if let Some(w) = mw_weak.upgrade() {
                    if tray_present {
                        let _ = w.hide();
                    } else {
                        w.window().set_minimized(true);
                    }
                }
                slint::CloseRequestResponse::KeepWindowShown
            } else {
                let _ = slint::quit_event_loop();
                slint::CloseRequestResponse::HideWindow
            }
        });
    }

    // 7. Wire Diagnostics callbacks (Real Ping, DNS, IP Lookup, Troubleshooting).
    {
        let mw_weak = main_window.as_weak();
        let rt_c = Arc::clone(&rt);
        main_window.on_run_ping_test(move |target| {
            let target_s = target.trim().to_string();
            if target_s.is_empty() {
                if let Some(w) = mw_weak.upgrade() {
                    w.set_diagnostics_output(SharedString::from(
                        "Enter a hostname or IP address to ping.",
                    ));
                }
                return;
            }
            if let Some(w) = mw_weak.upgrade() {
                w.set_diagnostics_output(SharedString::from(format!(
                    "Running 4 ICMP probes to {target_s}..."
                )));
            }
            let mw = mw_weak.clone();
            rt_c.spawn(async move {
                let res =
                    tokio::task::spawn_blocking(move || run_ping_series(&target_s, 4, 2000)).await;
                let output = match res {
                    Ok(Ok(s)) => format!(
                        "Ping {} ({}) — Sent: {}, Received: {}, Loss: {:.1}%\nMin: {:.1} ms | Avg: {:.1} ms | Max: {:.1} ms | Jitter: {:.1} ms",
                        s.target,
                        s.resolved_ip.unwrap_or_else(|| "unresolved".into()),
                        s.sent,
                        s.received,
                        s.packet_loss_pct,
                        s.min_ms.unwrap_or(0.0),
                        s.avg_ms.unwrap_or(0.0),
                        s.max_ms.unwrap_or(0.0),
                        s.jitter_ms.unwrap_or(0.0),
                    ),
                    Ok(Err(e)) => format!("Ping error: {e}"),
                    Err(e) => format!("Task error: {e}"),
                };
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = mw.upgrade() {
                        w.set_diagnostics_output(SharedString::from(output));
                    }
                });
            });
        });
    }

    {
        let mw_weak = main_window.as_weak();
        let rt_c = Arc::clone(&rt);
        main_window.on_run_dns_lookup(move |host| {
            let host_s = host.trim().to_string();
            if host_s.is_empty() {
                if let Some(w) = mw_weak.upgrade() {
                    w.set_diagnostics_output(SharedString::from(
                        "Enter a hostname for DNS lookup.",
                    ));
                }
                return;
            }
            if let Some(w) = mw_weak.upgrade() {
                w.set_diagnostics_output(SharedString::from(format!("Resolving {host_s} ...")));
            }
            let mw = mw_weak.clone();
            rt_c.spawn(async move {
                let res = tokio::task::spawn_blocking(move || lookup_dns(&host_s)).await;
                let output = match res {
                    Ok(Ok(d)) if d.success => format!(
                        "DNS Lookup for {} succeeded in {:.1} ms\nResolved IPs: {}",
                        d.hostname,
                        d.response_time_ms,
                        d.resolved_addresses.join(", ")
                    ),
                    Ok(Ok(d)) => format!(
                        "DNS Lookup for {} failed ({:.1} ms): {}",
                        d.hostname,
                        d.response_time_ms,
                        d.error.unwrap_or_else(|| "Unknown error".into())
                    ),
                    Ok(Err(e)) => format!("DNS error: {e}"),
                    Err(e) => format!("Task error: {e}"),
                };
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = mw.upgrade() {
                        w.set_diagnostics_output(SharedString::from(output));
                    }
                });
            });
        });
    }

    {
        let mw_weak = main_window.as_weak();
        let rt_c = Arc::clone(&rt);
        let isp_c = Arc::clone(&isp_info);
        let fetched_c = Arc::clone(&isp_fetched);
        main_window.on_run_ip_lookup(move || {
            let mw = mw_weak.clone();
            let isp_inner = Arc::clone(&isp_c);
            let fetched_inner = Arc::clone(&fetched_c);
            if let Some(w) = mw_weak.upgrade() {
                w.set_diagnostics_output(SharedString::from(
                    "IP Lookup running against ipinfo.io (single on-demand request)...",
                ));
            }
            rt_c.spawn(async move {
                let res = fetch_public_ip_info().await;
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = mw.upgrade() {
                        match res {
                            Ok(info) => {
                                let label = format_isp_label(&info);
                                match isp_inner.write() {
                                    Ok(mut guard) => *guard = Some(info.clone()),
                                    Err(poisoned) => *poisoned.into_inner() = Some(info.clone()),
                                }
                                fetched_inner.store(true, Ordering::Relaxed);
                                w.set_isp_name(SharedString::from(label.as_str()));
                                w.set_diagnostics_output(SharedString::from(format!(
                                    "IP Lookup result (ipinfo.io):\nPublic IP: {}\nISP/Org: {}\nLocation: {}, {}, {}",
                                    info.ip, info.org, info.city, info.region, info.country
                                )));
                            }
                            Err(e) => {
                                w.set_diagnostics_output(SharedString::from(format!(
                                    "IP Lookup failed: {e}"
                                )));
                            }
                        }
                    }
                });
            });
        });
    }

    {
        let mw_weak = main_window.as_weak();
        let state_c = Arc::clone(&monitor_state);
        let rt_c = Arc::clone(&rt);
        main_window.on_run_troubleshooter(move || {
            let mw = mw_weak.clone();
            let active = match state_c.latest.read() {
                Ok(guard) => guard.active_adapter.clone(),
                Err(poisoned) => poisoned.into_inner().active_adapter.clone(),
            };
            if let Some(w) = mw_weak.upgrade() {
                w.set_diagnostics_output(SharedString::from(
                    "Running connectivity audit (adapter, gateway, internet, DNS)...",
                ));
            }
            rt_c.spawn(async move {
                let report =
                    tokio::task::spawn_blocking(move || run_troubleshooting(active.as_ref()))
                        .await;
                let text = match report {
                    Ok(r) => {
                        let recommendations = if r.recommendations.is_empty() {
                            "No corrective action required.".to_string()
                        } else {
                            r.recommendations.join("\n")
                        };
                        format!(
                            "Connectivity Audit: {}\nAdapter Up: {} | Gateway: {} | DNS: {} | Internet: {}\n{}",
                            r.summary,
                            r.adapter_up,
                            r.gateway_reachable,
                            r.dns_working,
                            r.internet_reachable,
                            recommendations
                        )
                    }
                    Err(e) => format!("Troubleshooter error: {e}"),
                };
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = mw.upgrade() {
                        w.set_diagnostics_output(SharedString::from(text));
                    }
                });
            });
        });
    }

    // 8. Wire Manual Speed Test callback (explicitly triggered by user only).
    {
        let mw_weak = main_window.as_weak();
        let rt_c = Arc::clone(&rt);
        let db_c = db.clone();
        let state_c = Arc::clone(&monitor_state);
        main_window.on_start_speed_test(move |server_idx| {
            let mw = mw_weak.clone();
            let db_inner = db_c.clone();
            let iface = match state_c.latest.read() {
                Ok(guard) => guard
                    .active_adapter
                    .as_ref()
                    .map(|a| a.name.clone())
                    .unwrap_or_else(|| "Unknown".into()),
                Err(poisoned) => poisoned
                    .into_inner()
                    .active_adapter
                    .as_ref()
                    .map(|a| a.name.clone())
                    .unwrap_or_else(|| "Unknown".into()),
            };
            let servers = available_servers();
            let server = usize::try_from(server_idx)
                .ok()
                .and_then(|idx| servers.get(idx).cloned())
                .or_else(|| servers.first().cloned());
            let Some(server) = server else {
                if let Some(w) = mw_weak.upgrade() {
                    w.set_speed_test_status(SharedString::from(
                        "No speed test servers are configured.",
                    ));
                }
                return;
            };

            if let Some(w) = mw_weak.upgrade() {
                w.set_speed_test_running(true);
                w.set_speed_test_status(SharedString::from(format!(
                    "Testing against {} ({})...",
                    server.name, server.location
                )));
            }

            rt_c.spawn(async move {
                let res = run_manual_speed_test(&server, iface).await;
                let insert_error: Option<String> = match &res {
                    Ok(result) => {
                        let row = result.clone();
                        let db_task = db_inner.clone();
                        match tokio::task::spawn_blocking(move || db_task.insert_speed_test(&row))
                            .await
                        {
                            Ok(Ok(())) => None,
                            Ok(Err(e)) => Some(e.to_string()),
                            Err(e) => Some(e.to_string()),
                        }
                    }
                    Err(_) => None,
                };
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = mw.upgrade() {
                        w.set_speed_test_running(false);
                        match res {
                            Ok(r) => {
                                w.set_speed_test_dl(SharedString::from(format!(
                                    "{:.2} Mbps",
                                    r.download_mbps
                                )));
                                w.set_speed_test_ul(SharedString::from(format!(
                                    "{:.2} Mbps",
                                    r.upload_mbps
                                )));
                                w.set_speed_test_ping(SharedString::from(format!(
                                    "{:.1} ms",
                                    r.latency_ms
                                )));
                                w.set_speed_test_jitter(SharedString::from(format!(
                                    "{:.1} ms",
                                    r.jitter_ms
                                )));
                                let status = if let Some(err) = insert_error {
                                    format!(
                                        "Completed via {}. Method: {} (history save failed: {err})",
                                        r.server_name, r.method
                                    )
                                } else {
                                    format!("Completed via {}. Method: {}", r.server_name, r.method)
                                };
                                w.set_speed_test_status(SharedString::from(status));
                            }
                            Err(e) => {
                                w.set_speed_test_status(SharedString::from(format!(
                                    "Speed test failed: {e}"
                                )));
                            }
                        }
                    }
                });
            });
        });
    }

    // 9. Wire Historical Analytics queries (Today, Yesterday, 7d, 30d, Current/Prev Month, Current/Prev Year, Custom).
    let analytics_seq = Arc::new(AtomicU64::new(0));
    {
        let mw_weak = main_window.as_weak();
        let db_c = db.clone();
        let settings_c = Arc::clone(&settings);
        let rt_c = Arc::clone(&rt);
        let seq_c = Arc::clone(&analytics_seq);
        main_window.on_select_analytics_period(move |period_idx, custom_start, custom_end| {
            let period = match period_idx {
                0 => AnalyticsPeriod::Today,
                1 => AnalyticsPeriod::Yesterday,
                2 => AnalyticsPeriod::Last7Days,
                3 => AnalyticsPeriod::Last30Days,
                4 => AnalyticsPeriod::CurrentMonth,
                5 => AnalyticsPeriod::PreviousMonth,
                6 => AnalyticsPeriod::CurrentYear,
                7 => AnalyticsPeriod::PreviousYear,
                _ => {
                    let start = match NaiveDate::parse_from_str(custom_start.trim(), "%Y-%m-%d") {
                        Ok(d) => d,
                        Err(_) => {
                            if let Some(w) = mw_weak.upgrade() {
                                w.set_stat_range_label(SharedString::from(
                                    "Invalid custom start date (expected YYYY-MM-DD)",
                                ));
                            }
                            return;
                        }
                    };
                    let end = match NaiveDate::parse_from_str(custom_end.trim(), "%Y-%m-%d") {
                        Ok(d) => d,
                        Err(_) => {
                            if let Some(w) = mw_weak.upgrade() {
                                w.set_stat_range_label(SharedString::from(
                                    "Invalid custom end date (expected YYYY-MM-DD)",
                                ));
                            }
                            return;
                        }
                    };
                    if start > end {
                        if let Some(w) = mw_weak.upgrade() {
                            w.set_stat_range_label(SharedString::from(
                                "Invalid range: start date must be on or before end date",
                            ));
                        }
                        return;
                    }
                    AnalyticsPeriod::Custom { start, end }
                }
            };
            let request_id = seq_c.fetch_add(1, Ordering::SeqCst) + 1;
            let speed_unit = read_settings(&settings_c).speed_unit;
            let mw = mw_weak.clone();
            let db_inner = db_c.clone();
            let seq_inner = Arc::clone(&seq_c);
            rt_c.spawn(async move {
                let result =
                    tokio::task::spawn_blocking(move || db_inner.query_analytics(period)).await;
                let _ = slint::invoke_from_event_loop(move || {
                    if seq_inner.load(Ordering::SeqCst) != request_id {
                        return;
                    }
                    let Some(w) = mw.upgrade() else {
                        return;
                    };
                    match result {
                        Ok(Ok(stats)) => {
                            w.set_stat_range_label(SharedString::from(format!(
                                "{} to {}",
                                stats.start_date, stats.end_date
                            )));
                            w.set_stat_rx_text(SharedString::from(format_bytes(stats.rx_bytes)));
                            w.set_stat_tx_text(SharedString::from(format_bytes(stats.tx_bytes)));
                            w.set_stat_total_text(SharedString::from(format_bytes(
                                stats.total_bytes,
                            )));
                            w.set_stat_avg_dl_text(SharedString::from(format_speed(
                                speed_unit,
                                stats.avg_download_bps,
                            )));
                            w.set_stat_max_dl_text(SharedString::from(format_speed(
                                speed_unit,
                                stats.max_download_bps,
                            )));
                            w.set_stat_avg_ping_text(SharedString::from(
                                stats
                                    .avg_latency_ms
                                    .map(|m| format!("{m:.1} ms"))
                                    .unwrap_or_else(|| "--".into()),
                            ));
                            w.set_stat_peak_hour_text(SharedString::from(
                                stats
                                    .peak_hour
                                    .map(|h| {
                                        format!(
                                            "{h:02}:00 ({})",
                                            format_bytes(stats.peak_hour_bytes)
                                        )
                                    })
                                    .unwrap_or_else(|| "No data".into()),
                            ));
                        }
                        Ok(Err(e)) => {
                            w.set_stat_range_label(SharedString::from(format!(
                                "Query failed: {e}"
                            )));
                        }
                        Err(e) => {
                            w.set_stat_range_label(SharedString::from(format!(
                                "Query task failed: {e}"
                            )));
                        }
                    }
                });
            });
        });
    }

    // Dashboard statistics card: Today / This Week / This Month backed by real SQLite rows.
    {
        let mw_weak = main_window.as_weak();
        let db_c = db.clone();
        let state_c = Arc::clone(&monitor_state);
        let rt_c = Arc::clone(&rt);
        main_window.on_select_usage_tab(move |tab| {
            if tab == 0 {
                let snap = match state_c.latest.read() {
                    Ok(guard) => guard.clone(),
                    Err(poisoned) => poisoned.into_inner().clone(),
                };
                let rx = snap.today_rx_bytes;
                let tx = snap.today_tx_bytes;
                if let Some(w) = mw_weak.upgrade() {
                    w.set_usage_dl_text(SharedString::from(format_bytes(rx)));
                    w.set_usage_ul_text(SharedString::from(format_bytes(tx)));
                    w.set_usage_total_text(SharedString::from(format_bytes(rx.saturating_add(tx))));
                }
                return;
            }
            let period = if tab == 1 {
                AnalyticsPeriod::Last7Days
            } else {
                AnalyticsPeriod::CurrentMonth
            };
            let mw = mw_weak.clone();
            let db_inner = db_c.clone();
            rt_c.spawn(async move {
                let result =
                    tokio::task::spawn_blocking(move || db_inner.query_analytics(period)).await;
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(w) = mw.upgrade() else {
                        return;
                    };
                    if w.get_usage_tab() != tab {
                        return;
                    }
                    match result {
                        Ok(Ok(stats)) => {
                            w.set_usage_dl_text(SharedString::from(format_bytes(stats.rx_bytes)));
                            w.set_usage_ul_text(SharedString::from(format_bytes(stats.tx_bytes)));
                            w.set_usage_total_text(SharedString::from(format_bytes(
                                stats.total_bytes,
                            )));
                        }
                        Ok(Err(e)) => {
                            w.set_usage_total_text(SharedString::from(format!("Error: {e}")));
                        }
                        Err(e) => {
                            w.set_usage_total_text(SharedString::from(format!("Task error: {e}")));
                        }
                    }
                });
            });
        });
    }

    // 10. Wire Export & Backup callbacks (backed strictly by SQLite, off the UI thread).
    {
        let mw_weak = main_window.as_weak();
        let db_c = db.clone();
        let settings_c = Arc::clone(&settings);
        let rt_c = Arc::clone(&rt);
        main_window.on_export_report(move |format_kind, period_idx| {
            let period = match period_idx {
                0 => AnalyticsPeriod::Today,
                1 => AnalyticsPeriod::CurrentMonth,
                _ => AnalyticsPeriod::CurrentYear,
            };
            let label = match period_idx {
                0 => "daily",
                1 => "monthly",
                _ => "yearly",
            };
            let is_csv = format_kind.as_str() == "csv";
            let dir = PathBuf::from(read_settings(&settings_c).default_export_dir);
            if let Some(w) = mw_weak.upgrade() {
                w.set_export_status(SharedString::from("Generating report from SQLite..."));
            }
            let mw = mw_weak.clone();
            let db_inner = db_c.clone();
            rt_c.spawn(async move {
                let result = tokio::task::spawn_blocking(move || {
                    let stamp = Local::now().format("%Y%m%d_%H%M%S").to_string();
                    if is_csv {
                        let path = dir.join(format!("netpulse_{label}_{stamp}.csv"));
                        export_period_csv(&db_inner, period, path).map(|p| p.display().to_string())
                    } else {
                        let path = dir.join(format!("netpulse_{label}_{stamp}.json"));
                        export_period_json(&db_inner, period, label, path)
                            .map(|p| p.display().to_string())
                    }
                })
                .await;
                let status = match result {
                    Ok(Ok(path)) => format!("Exported report to {path}"),
                    Ok(Err(e)) => format!("Export failed: {e}"),
                    Err(e) => format!("Export task failed: {e}"),
                };
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = mw.upgrade() {
                        w.set_export_status(SharedString::from(status));
                    }
                });
            });
        });
    }

    {
        let mw_weak = main_window.as_weak();
        let db_c = db.clone();
        let settings_c = Arc::clone(&settings);
        let rt_c = Arc::clone(&rt);
        main_window.on_backup_database(move || {
            let dir = PathBuf::from(read_settings(&settings_c).default_export_dir);
            if let Some(w) = mw_weak.upgrade() {
                w.set_export_status(SharedString::from("Creating consistent SQLite backup..."));
            }
            let mw = mw_weak.clone();
            let db_inner = db_c.clone();
            rt_c.spawn(async move {
                let result = tokio::task::spawn_blocking(move || {
                    let stamp = Local::now().format("%Y%m%d_%H%M%S").to_string();
                    let dest = dir.join(format!("netpulse_backup_{stamp}.sqlite"));
                    match db_inner.backup_to(&dest) {
                        Ok(()) => Ok(dest.display().to_string()),
                        Err(e) => Err(e.to_string()),
                    }
                })
                .await;
                let status = match result {
                    Ok(Ok(path)) => format!("Database backed up to {path}"),
                    Ok(Err(e)) => format!("Backup failed: {e}"),
                    Err(e) => format!("Backup task failed: {e}"),
                };
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = mw.upgrade() {
                        w.set_export_status(SharedString::from(status));
                    }
                });
            });
        });
    }

    // 11. Wire Floating Widget Controls & Settings Persistence.
    {
        let widget_w = widget_window.as_weak();
        let settings_c = Arc::clone(&settings);
        let sp = settings_path.clone();
        main_window.on_apply_widget_settings(
            move |enabled, top, compact, opacity, locked, click_through| {
                let opacity = opacity.clamp(0.35, 1.0);
                let mode = if compact {
                    WidgetMode::Compact
                } else {
                    WidgetMode::Expanded
                };
                let size_preset = {
                    let mut cfg = match settings_c.write() {
                        Ok(guard) => guard,
                        Err(poisoned) => poisoned.into_inner(),
                    };
                    cfg.widget.enabled = enabled;
                    cfg.widget.always_on_top = top;
                    cfg.widget.mode = mode;
                    cfg.widget.opacity = opacity;
                    cfg.widget.locked = locked;
                    cfg.widget.click_through = click_through;
                    let preset = cfg.widget.size_preset;
                    if let Err(e) = cfg.save_to_path(&sp) {
                        error!("Failed to save widget settings: {e}");
                    }
                    preset
                };
                if let Some(ww) = widget_w.upgrade() {
                    let (w, h) = size_preset.dimensions(mode);
                    ww.window().set_size(PhysicalSize::new(w, h));
                    ww.set_compact_mode(compact);
                    ww.set_opacity_level(opacity);
                    ww.set_locked(locked);
                    ww.set_keep_on_top(top);
                    if enabled {
                        let _ = ww.show();
                        schedule_widget_styles(top, opacity, click_through);
                    } else {
                        let _ = ww.hide();
                    }
                }
            },
        );
    }

    {
        let settings_c = Arc::clone(&settings);
        let sp = settings_path.clone();
        let mw_weak = main_window.as_weak();
        main_window.on_save_settings(
            move |unit_idx,
                  interval_ms,
                  retention_days,
                  startup,
                  tray_close,
                  notify_en,
                  notify_disc,
                  notify_lat,
                  lat_ms| {
                {
                    let mut cfg = match settings_c.write() {
                        Ok(guard) => guard,
                        Err(poisoned) => poisoned.into_inner(),
                    };
                    cfg.speed_unit = SpeedUnit::from_index(unit_idx);
                    cfg.sampling_interval_ms = (interval_ms as u64).clamp(500, 5000);
                    cfg.retention_days = (retention_days as u32).clamp(7, 3650);
                    cfg.start_with_windows = startup;
                    cfg.minimize_to_tray_on_close = tray_close;
                    cfg.notifications.enabled = notify_en;
                    cfg.notifications.on_disconnect = notify_disc;
                    cfg.notifications.on_high_latency = notify_lat;
                    cfg.notifications.high_latency_threshold_ms =
                        (lat_ms as f64).clamp(20.0, 2000.0);
                    if let Err(e) = cfg.save_to_path(&sp) {
                        error!("Failed to save settings: {e}");
                    }
                }
                // Registry is the source of truth for auto-start; if the HKCU
                // write fails, revert both the persisted flag and the checkbox
                // so the UI never claims a state the OS does not have.
                match set_start_with_windows(startup) {
                    Ok(()) => info!("Windows startup registration updated: enabled={startup}"),
                    Err(e) => {
                        error!("Failed to update Windows startup registration: {e}");
                        if let Ok(mut cfg) = settings_c.write() {
                            cfg.start_with_windows = !startup;
                            if let Err(save_err) = cfg.save_to_path(&sp) {
                                error!("Failed to revert startup preference: {save_err}");
                            }
                        }
                        if let Some(w) = mw_weak.upgrade() {
                            w.set_start_with_windows(!startup);
                        }
                    }
                }
            },
        );
    }

    // Top-bar quick toggles: notifications & theme (both persisted).
    {
        let mw_weak = main_window.as_weak();
        let settings_c = Arc::clone(&settings);
        let sp = settings_path.clone();
        main_window.on_toggle_notifications(move || {
            let now_enabled = {
                let mut cfg = match settings_c.write() {
                    Ok(guard) => guard,
                    Err(poisoned) => poisoned.into_inner(),
                };
                cfg.notifications.enabled = !cfg.notifications.enabled;
                let enabled = cfg.notifications.enabled;
                if let Err(e) = cfg.save_to_path(&sp) {
                    error!("Failed to save notification preference: {e}");
                }
                enabled
            };
            if let Some(w) = mw_weak.upgrade() {
                w.set_notify_enabled(now_enabled);
            }
        });
    }
    {
        let mw_weak = main_window.as_weak();
        let settings_c = Arc::clone(&settings);
        let sp = settings_path.clone();
        main_window.on_toggle_theme(move || {
            let now_dark = {
                let mut cfg = match settings_c.write() {
                    Ok(guard) => guard,
                    Err(poisoned) => poisoned.into_inner(),
                };
                cfg.theme = if cfg.theme.as_str() == "daylight_light" {
                    "navy_dark".to_string()
                } else {
                    "daylight_light".to_string()
                };
                let dark = cfg.theme.as_str() != "daylight_light";
                if let Err(e) = cfg.save_to_path(&sp) {
                    error!("Failed to save theme preference: {e}");
                }
                dark
            };
            if let Some(w) = mw_weak.upgrade() {
                w.global::<Palette>().set_dark(now_dark);
            }
        });
    }

    // Widget "Open Dashboard" action brings main window back to front.
    {
        let mw_weak = main_window.as_weak();
        widget_window.on_open_dashboard(move || {
            if let Some(mw) = mw_weak.upgrade() {
                let _ = mw.show();
                mw.window().set_minimized(false);
            }
        });
    }

    // 11b. Self-updater state + wiring. Every network/install action is gated
    // behind an explicit user click in the dashboard or the tray menu.
    let update_info: SharedUpdateInfo = Arc::new(Mutex::new(None));
    let pending_install = Arc::new(AtomicBool::new(false));

    {
        let rt_c = Arc::clone(&rt);
        let mw_weak = main_window.as_weak();
        let tray_w = tray_weak.clone();
        let info = Arc::clone(&update_info);
        main_window.on_check_for_updates(move || {
            spawn_update_check(&rt_c, mw_weak.clone(), tray_w.clone(), info.clone());
        });
    }
    {
        let rt_c = Arc::clone(&rt);
        let mw_weak = main_window.as_weak();
        let info = Arc::clone(&update_info);
        main_window.on_download_update(move || {
            spawn_update_download(&rt_c, mw_weak.clone(), info.clone());
        });
    }
    {
        let mw_weak = main_window.as_weak();
        let tray_w = tray_weak.clone();
        let pending = Arc::clone(&pending_install);
        main_window.on_install_update(move || {
            begin_install_flow(&pending, &mw_weak, &tray_w);
        });
    }

    // Native tray menu actions.
    if let Some(tray_icon) = tray.as_ref() {
        // Left-click the tray icon itself restores the dashboard (Windows
        // fires the built-in `clicked` callback on left-click).
        let mw_weak = main_window.as_weak();
        tray_icon.on_clicked({
            let mw_weak = mw_weak.clone();
            move || {
                if let Some(mw) = mw_weak.upgrade() {
                    let _ = mw.show();
                    mw.window().set_minimized(false);
                }
            }
        });
        // Menu "Open Dashboard": same restore action.
        tray_icon.on_open_dashboard(move || {
            if let Some(mw) = mw_weak.upgrade() {
                let _ = mw.show();
                mw.window().set_minimized(false);
            }
        });

        // Show/hide the floating widget and persist the preference.
        let ww_weak = widget_window.as_weak();
        let mw_weak = main_window.as_weak();
        let tray_w = tray_weak.clone();
        let settings_c = Arc::clone(&settings);
        let sp = settings_path.clone();
        tray_icon.on_toggle_widget(move || {
            let now_visible = if let Some(ww) = ww_weak.upgrade() {
                if ww.window().is_visible() {
                    let _ = ww.hide();
                    false
                } else {
                    let _ = ww.show();
                    true
                }
            } else {
                false
            };
            if let Some(mw) = mw_weak.upgrade() {
                mw.set_widget_enabled(now_visible);
            }
            if let Some(t) = tray_w.as_ref().and_then(|tw| tw.upgrade()) {
                t.set_widget_visible(now_visible);
            }
            if let Ok(mut cfg) = settings_c.write() {
                cfg.widget.enabled = now_visible;
                if let Err(e) = cfg.save_to_path(&sp) {
                    error!("Failed to persist tray widget toggle: {e}");
                }
            }
        });

        // Check for updates from the tray menu.
        let rt_c = Arc::clone(&rt);
        let mw_weak = main_window.as_weak();
        let tray_w = tray_weak.clone();
        let info = Arc::clone(&update_info);
        tray_icon.on_check_updates(move || {
            spawn_update_check(&rt_c, mw_weak.clone(), tray_w.clone(), info.clone());
        });

        // Install a previously downloaded, verified update.
        let mw_weak = main_window.as_weak();
        let tray_w = tray_weak.clone();
        let pending = Arc::clone(&pending_install);
        tray_icon.on_install_update(move || {
            begin_install_flow(&pending, &mw_weak, &tray_w);
        });

        // Full exit (the event-loop return runs graceful DB/monitor shutdown).
        tray_icon.on_exit_app(move || {
            let _ = slint::quit_event_loop();
        });
    }

    // Persist widget position after native WindowMoveArea drags. The OS move
    // is performed by Slint/winit; this debounced watcher records the result.
    {
        let settings_c = Arc::clone(&settings);
        let sp = settings_path.clone();
        std::thread::spawn(move || {
            let mut last_saved: Option<(i32, i32)> = None;
            let mut candidate: Option<(i32, i32)> = None;
            let mut stable = 0u32;
            loop {
                std::thread::sleep(Duration::from_millis(650));
                let Some((x, y, w, h)) = window_rect_by_title("NetPulse Widget") else {
                    continue;
                };
                let (cx, cy) = clamp_widget_position(x, y, w, h);
                if candidate != Some((cx, cy)) {
                    candidate = Some((cx, cy));
                    stable = 0;
                } else {
                    stable = stable.saturating_add(1);
                }
                if stable >= 2 && last_saved != Some((cx, cy)) {
                    if let Ok(mut cfg) = settings_c.write() {
                        cfg.widget.pos_x = cx;
                        cfg.widget.pos_y = cy;
                        if let Err(e) = cfg.save_to_path(&sp) {
                            error!("Failed to persist widget position: {e}");
                        }
                    }
                    last_saved = Some((cx, cy));
                }
            }
        });
    }

    // Assign the real NetPulse icon to the frameless windows once their HWNDs
    // exist (taskbar / Alt-Tab). The helper caches one HICON and is idempotent,
    // so re-applying on a short schedule also catches the late-shown dashboard.
    std::thread::spawn(|| {
        for delay_ms in [700u64, 700, 900, 1200] {
            std::thread::sleep(Duration::from_millis(delay_ms));
            apply_app_icons_to_process_windows();
        }
    });

    // Initialize dashboard usage card and statistics page with real SQLite rows.
    main_window.invoke_select_usage_tab(main_window.get_usage_tab());
    main_window.invoke_select_analytics_period(
        main_window.get_analytics_period_index(),
        SharedString::from(""),
        SharedString::from(""),
    );

    // 12. Run main Slint UI event loop; perform graceful shutdown on exit.
    let start_minimized = std::env::args().any(|a| a == "--minimized")
        || read_settings(&settings).start_minimized_to_tray;
    // With a tray icon available, `--minimized` starts tray/widget-only (no
    // taskbar window). The visible tray icon keeps the event loop alive.
    if start_minimized && tray_present {
        info!("Starting minimized to system tray (--minimized)");
    } else {
        main_window.show()?;
        if start_minimized {
            main_window.window().set_minimized(true);
        }
    }

    slint::run_event_loop()?;

    // Graceful shutdown: stop monitor loop, wait for it to exit, then drain + flush
    // every pending SQLite write before the process exits.
    info!("Shutting down NetPulse gracefully...");
    shutdown_flag.store(true, Ordering::SeqCst);
    rt.block_on(async {
        let _ = tokio::time::timeout(Duration::from_secs(7), monitor_handle).await;
        db_writer.shutdown().await;
    });

    // A user-confirmed update installs only after the database is fully
    // flushed. The detached installer then runs its silent upgrade and its
    // own taskkill cleanup; our process exits immediately after launch.
    if pending_install.load(Ordering::SeqCst) {
        let installer = updater::installer_path();
        match updater::launch_installer_detached(&installer) {
            Ok(()) => info!("Launched silent installer: {}", installer.display()),
            Err(e) => error!("Failed to launch downloaded installer: {e}"),
        }
    }

    info!("NetPulse exited cleanly.");
    Ok(())
}

fn read_settings(settings: &Arc<RwLock<AppSettings>>) -> AppSettings {
    match settings.read() {
        Ok(guard) => guard.clone(),
        Err(poisoned) => poisoned.into_inner().clone(),
    }
}

fn format_speed(unit: SpeedUnit, bytes_per_sec: f64) -> String {
    let (value, label) = unit.format_bytes_per_sec(bytes_per_sec);
    format!("{value} {label}")
}

fn format_isp_label(info: &IpInfo) -> String {
    let org = info.org.trim();
    let city = info.city.trim();
    match (org.is_empty(), city.is_empty()) {
        (true, true) => {
            if info.ip.trim().is_empty() {
                "Unknown ISP".to_string()
            } else {
                info.ip.trim().to_string()
            }
        }
        (false, true) => org.to_string(),
        (true, false) => city.to_string(),
        (false, false) => format!("{org} ({city})"),
    }
}

/// Splits a measurement series into the newest half and previous half averages
/// for honest trend computation (no fabricated baselines). `component` selects
/// 0 for download or 1 for upload.
fn avg_halves(series: &[(f64, f64)], half: usize, component: usize) -> (f64, f64) {
    if series.is_empty() {
        return (0.0, 0.0);
    }
    let half = half.clamp(1, series.len());
    let (older, newer) = series.split_at(series.len() - half);
    let avg = |chunk: &[(f64, f64)]| {
        if chunk.is_empty() {
            0.0
        } else {
            chunk
                .iter()
                .map(|s| if component == 0 { s.0 } else { s.1 })
                .sum::<f64>()
                / chunk.len() as f64
        }
    };
    (avg(newer), avg(older))
}
