#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use chrono::{Local, NaiveDate};
use netpulse::config::{format_bytes, AppSettings, SpeedUnit, WidgetMode, WidgetSizePreset};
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
use netpulse::platform::{clamp_widget_position, set_start_with_windows, windows_display_name};
use netpulse::speedtest::{available_servers, run_manual_speed_test};
use netpulse::{
    axis_labels, build_svg_fill_path, build_svg_line_path, donut_arc_paths, format_duration,
    nice_axis_ceiling, trend_delta,
};
use slint::{ComponentHandle, PhysicalPosition, PhysicalSize, SharedString};
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use tracing::{error, info};

slint::include_modules!();

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // 1. Initialize local rolling file + stdout structured logging (privacy-first, local only).
    let data_dir = AppSettings::data_dir()?;
    let log_dir = data_dir.join("logs");
    std::fs::create_dir_all(&log_dir)?;
    let file_appender = tracing_appender::rolling::daily(&log_dir, "netpulse.log");
    let (non_blocking, _guard) = tracing_appender::non_blocking(file_appender);
    tracing_subscriber::fmt()
        .with_writer(non_blocking)
        .with_ansi(false)
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "netpulse=info".into()),
        )
        .init();

    info!("Starting NetPulse v1.0.0 — Monitor. Analyze. Understand.");

    // 2. Load validated settings & open SQLite database with versioned migrations.
    let settings_path = data_dir.join("settings.json");
    let settings = Arc::new(RwLock::new(AppSettings::load_from_path(&settings_path)?));
    let db_path = data_dir.join("netpulse.db");
    let db = Database::open(&db_path)?;
    if let Ok(ok) = db.check_integrity() {
        info!(
            "SQLite integrity check: {}",
            if ok { "OK" } else { "FAILED" }
        );
    }
    let retention_days = settings.read().unwrap().retention_days;
    let _ = db.prune_old_records(retention_days);

    let (today_rx, today_tx) = db.query_today_totals().unwrap_or((0, 0));
    // Baseline for the honest "Data Today vs Yesterday" trend indicator.
    let yesterday_total = db
        .query_analytics(AnalyticsPeriod::Yesterday)
        .map(|s| s.total_bytes)
        .unwrap_or(0);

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
    monitor.spawn(
        Arc::clone(&settings),
        db_writer.clone(),
        Arc::clone(&notifier),
    );
    let shared_state = monitor.state();
    let shutdown_flag = monitor.shutdown_handle();

    // Cached public IP / ISP metadata. Fetched at most once per session (on first connectivity)
    // plus on explicit user request — never polled continuously, honoring privacy-first design.
    let isp_info: Arc<RwLock<Option<IpInfo>>> = Arc::new(RwLock::new(None));
    let isp_fetched = Arc::new(std::sync::atomic::AtomicBool::new(false));

    // 4. Create Main Dashboard Window and Lightweight Floating Desktop Widget Window.
    let main_window = MainWindow::new()?;
    let widget_window = WidgetWindow::new()?;

    // Real Windows edition detection (registry CurrentBuild, HKLM read is unprivileged).
    main_window.set_os_label(SharedString::from(windows_display_name()));

    // Apply initial settings to UI controls.
    {
        let cfg = settings.read().unwrap();
        main_window.set_speed_unit_index(cfg.speed_unit.to_index());
        main_window.set_sampling_interval_ms(cfg.sampling_interval_ms as i32);
        main_window.set_retention_days(cfg.retention_days as i32);
        main_window.set_start_with_windows(cfg.start_with_windows);
        main_window.set_minimize_to_tray(cfg.minimize_to_tray_on_close);
        main_window.set_widget_enabled(cfg.widget.enabled);
        main_window.set_widget_always_on_top(cfg.widget.always_on_top);
        main_window.set_widget_compact(cfg.widget.mode == WidgetMode::Compact);
        main_window.set_widget_opacity(cfg.widget.opacity);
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
        widget_window.set_opacity_level(cfg.widget.opacity);
        widget_window.set_locked(cfg.widget.locked);
        if cfg.widget.enabled {
            let _ = widget_window.show();
        }
    }

    // 5. Wire live telemetry broadcast -> MainWindow + WidgetWindow (single monitoring engine).
    let main_weak = main_window.as_weak();
    let widget_weak = widget_window.as_weak();
    let state_for_ui = Arc::clone(&shared_state);
    let settings_for_ui = Arc::clone(&settings);
    let isp_for_ui = Arc::clone(&isp_info);
    let yesterday_for_ui = yesterday_total;
    let mut rx = monitor.subscribe();

    rt.spawn(async move {
        let mut prev_dl_avg: f64 = 0.0;
        let mut prev_ul_avg: f64 = 0.0;
        let mut deltas_warmed = false;

        while let Ok(snap) = rx.recv().await {
            let cfg = settings_for_ui
                .read()
                .map(|g| g.clone())
                .unwrap_or_default();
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
                match (snap.wifi_band_ghz, snap.wifi_ssid.as_ref()) {
                    (Some(band), Some(ssid)) if !ssid.is_empty() => {
                        format!("{adapter_type} • {band:.0} GHz — {ssid}")
                    }
                    (Some(band), _) => format!("{adapter_type} • {band:.0} GHz"),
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

            let isp = isp_for_ui
                .read()
                .ok()
                .and_then(|g| g.clone())
                .map(|info| {
                    if info.city.is_empty() {
                        info.org
                    } else {
                        format!("{} ({})", info.org, info.city)
                    }
                })
                .unwrap_or_else(|| "Detecting...".into());

            // Real trend deltas: compare the newest measured half-window with the previous one.
            let series_120 = state_for_ui.graph_series(120, 60);
            let half = series_120.len() / 2;
            let (cur_dl_avg, prev_dl) = avg_halves(&series_120, half, 0);
            let (cur_ul_avg, prev_ul) = avg_halves(&series_120, half, 1);
            let (dl_delta, dl_up) = trend_delta(cur_dl_avg, prev_dl);
            let (ul_delta, ul_up) = trend_delta(cur_ul_avg, prev_ul);
            // Latency: compare newest vs previous ping sample (lower is better).
            let lat_series = state_for_ui.latency_series(600, 60);
            let (lat_delta, lat_up, lat_good) = match (
                lat_series.iter().rev().find(|v| **v > 0.0),
                lat_series
                    .iter()
                    .rev()
                    .nth(1)
                    .and_then(|v| if *v > 0.0 { Some(*v) } else { None }),
            ) {
                (Some(cur), Some(prev)) => {
                    let (d, up) = trend_delta(*cur, prev);
                    (d, up, !up) // For latency, down is good
                }
                _ => (0, true, true),
            };
            // Data Today vs the same metric yesterday (real DB value).
            let (data_delta, data_up) = if yesterday_total > 0 {
                trend_delta(total_today as f64, yesterday_total as f64)
            } else {
                (0, true)
            };

            let dl_good = dl_delta >= 0;
            let ul_good = ul_delta >= 0;
            let dl_delta_text = if deltas_warmed {
                format!("{dl_delta:+}%")
            } else {
                String::new()
            };
            let ul_delta_text = if deltas_warmed {
                format!("{ul_delta:+}%")
            } else {
                String::new()
            };
            let lat_delta_text = if deltas_warmed {
                format!("{lat_delta:+}%")
            } else {
                String::new()
            };
            let data_delta_text = if deltas_warmed {
                format!("{data_delta:+}%")
            } else {
                String::new()
            };
            deltas_warmed = true;
            prev_dl_avg = cur_dl_avg;
            prev_ul_avg = cur_ul_avg;
            let _ = (prev_dl_avg, prev_ul_avg);

            let state_clone = Arc::clone(&state_for_ui);
            let main_w = main_weak.clone();
            let widget_w = widget_weak.clone();
            let last_updated = Local::now().format("%H:%M:%S").to_string();
            let conn_dur = format_duration(snap.connection_duration_secs);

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

                    // Sparklines from real measurement series (per-card true scale).
                    let spark = |pts: &[f64]| -> String {
                        let p = pts.iter().copied().fold(0.0_f64, f64::max).max(1.0);
                        build_svg_line_path(pts, p, 150.0, 34.0)
                    };
                    let spark_series = state_clone.graph_series(300, 40);
                    let dl_spark: Vec<f64> = spark_series.iter().map(|(d, _)| *d).collect();
                    let ul_spark: Vec<f64> = spark_series.iter().map(|(_, u)| *u).collect();
                    // Data Today sparkline: cumulative transferred bytes across the window (real).
                    let mut cum = Vec::with_capacity(spark_series.len());
                    let mut acc = 0.0_f64;
                    for (d, u) in &spark_series {
                        acc += d + u;
                        cum.push(acc);
                    }
                    let lat_spark: Vec<f64> = state_clone.latency_series(600, 40);
                    let conn_spark: Vec<f64> = state_clone.latency_series(600, 64);

                    let (donut_dl, donut_ul) = donut_arc_paths(dl_pct as f64 / 100.0);

                    mw.set_download_speed(SharedString::from(dl_val.as_str()));
                    mw.set_download_unit(SharedString::from(dl_unit));
                    mw.set_upload_speed(SharedString::from(ul_val.as_str()));
                    mw.set_upload_unit(SharedString::from(ul_unit));
                    mw.set_latency_text(SharedString::from(latency_str.as_str()));
                    mw.set_data_today_text(SharedString::from(format_bytes(total_today)));
                    mw.set_today_download_text(SharedString::from(format_bytes(
                        snap.today_rx_bytes,
                    )));
                    mw.set_today_upload_text(SharedString::from(format_bytes(snap.today_tx_bytes)));
                    mw.set_download_share_pct(dl_pct);
                    mw.set_upload_share_pct(ul_pct);
                    mw.set_internet_connected(snap.internet_reachable);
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
                    mw.set_dl_spark_path(SharedString::from(spark(&dl_spark)));
                    mw.set_ul_spark_path(SharedString::from(spark(&ul_spark)));
                    mw.set_lat_spark_path(SharedString::from(spark(&lat_spark)));
                    mw.set_data_spark_path(SharedString::from(spark(&cum)));
                    mw.set_conn_spark_path(SharedString::from(build_svg_line_path(
                        &conn_spark,
                        conn_spark.iter().copied().fold(1.0_f64, f64::max).max(1.0),
                        240.0,
                        44.0,
                    )));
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
                    mw.set_donut_total_text(SharedString::from(format_bytes(total_today)));
                    mw.set_donut_dl_text(SharedString::from(format_bytes(snap.today_rx_bytes)));
                    mw.set_donut_ul_text(SharedString::from(format_bytes(snap.today_tx_bytes)));

                    // Status bar averages: real means over the last measured minute.
                    let series_60 = state_clone.graph_series(60, 60);
                    let avg_dl = series_60.iter().map(|(d, _)| d).sum::<f64>()
                        / series_60.len().max(1) as f64;
                    let avg_ul = series_60.iter().map(|(_, u)| u).sum::<f64>()
                        / series_60.len().max(1) as f64;
                    let (_, unit) = SpeedUnit::Mbps.format_bytes_per_sec(0.0);
                    mw.set_avg_download_text(SharedString::from(format!(
                        "{:.1} {unit}",
                        (avg_dl * 8.0) / 1_000_000.0
                    )));
                    mw.set_avg_upload_text(SharedString::from(format!(
                        "{:.1} {unit}",
                        (avg_ul * 8.0) / 1_000_000.0
                    )));
                }

                if let Some(ww) = widget_w.upgrade() {
                    ww.set_download_text(SharedString::from(format!("{dl_val} {dl_unit}")));
                    ww.set_upload_text(SharedString::from(format!("{ul_val} {ul_unit}")));
                    ww.set_latency_text(SharedString::from(format!("{latency_str} ms")));
                    ww.set_today_total_text(SharedString::from(format_bytes(total_today)));
                    ww.set_connected(snap.internet_reachable);
                    ww.set_adapter_label(SharedString::from(adapter_name));
                }
            });
        }
    });

    // Auto-fetch ISP metadata once per session when internet first becomes reachable
    // (single request, cached; never polled — see About page privacy note).
    {
        let isp_c = Arc::clone(&isp_info);
        let fetched_c = Arc::clone(&isp_fetched);
        let mw_weak = main_window.as_weak();
        let state_c = Arc::clone(&shared_state);
        rt.spawn(async move {
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(15)).await;
                if fetched_c.load(std::sync::atomic::Ordering::Relaxed) {
                    break;
                }
                let reachable = state_c
                    .latest
                    .read()
                    .map(|g| g.internet_reachable)
                    .unwrap_or(false);
                if reachable {
                    fetched_c.store(true, std::sync::atomic::Ordering::Relaxed);
                    if let Ok(info) = fetch_public_ip_info().await {
                        let org = info.org.clone();
                        *isp_c.write().unwrap() = Some(info);
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(w) = mw_weak.upgrade() {
                                w.set_isp_name(SharedString::from(org.as_str()));
                            }
                        });
                    }
                    break;
                }
            }
        });
    }

    // 6. Wire Diagnostics callbacks (Real Ping, DNS, IP Lookup, Troubleshooting).
    {
        let mw_weak = main_window.as_weak();
        let rt_c = Arc::clone(&rt);
        main_window.on_run_ping_test(move |target| {
            let target_s = target.to_string();
            let mw = mw_weak.clone();
            rt_c.spawn(async move {
                let res = tokio::task::spawn_blocking(move || run_ping_series(&target_s, 4, 2000)).await;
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
            let host_s = host.to_string();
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
        main_window.on_run_ip_lookup(move || {
            let mw = mw_weak.clone();
            let isp_inner = Arc::clone(&isp_c);
            if let Some(w) = mw.upgrade() {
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
                                *isp_inner.write().unwrap() = Some(info.clone());
                                w.set_isp_name(SharedString::from(info.org.as_str()));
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
        let state_c = Arc::clone(&shared_state);
        let rt_c = Arc::clone(&rt);
        main_window.on_run_troubleshooter(move || {
            let mw = mw_weak.clone();
            let active = state_c.latest.read().ok().and_then(|g| g.active_adapter.clone());
            rt_c.spawn(async move {
                let report = tokio::task::spawn_blocking(move || run_troubleshooting(active.as_ref())).await;
                let text = match report {
                    Ok(r) => format!(
                        "Connectivity Audit: {}\nAdapter Up: {} | Gateway: {} | DNS: {} | Internet: {}\n{}",
                        r.summary,
                        r.adapter_up,
                        r.gateway_reachable,
                        r.dns_working,
                        r.internet_reachable,
                        r.recommendations.join("\n")
                    ),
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

    // 7. Wire Manual Speed Test callback (explicitly triggered by user only).
    {
        let mw_weak = main_window.as_weak();
        let rt_c = Arc::clone(&rt);
        let db_c = db.clone();
        let state_c = Arc::clone(&shared_state);
        main_window.on_start_speed_test(move |server_idx| {
            let mw = mw_weak.clone();
            let db_inner = db_c.clone();
            let iface = state_c
                .latest
                .read()
                .ok()
                .and_then(|g| g.active_adapter.as_ref().map(|a| a.name.clone()))
                .unwrap_or_else(|| "Unknown".into());
            let servers = available_servers();
            let server = servers
                .get(server_idx as usize)
                .cloned()
                .unwrap_or_else(|| servers[0].clone());

            if let Some(w) = mw.upgrade() {
                w.set_speed_test_running(true);
                w.set_speed_test_status(SharedString::from(format!(
                    "Testing against {} ({})...",
                    server.name, server.location
                )));
            }

            rt_c.spawn(async move {
                let res = run_manual_speed_test(&server, iface).await;
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = mw.upgrade() {
                        w.set_speed_test_running(false);
                        match res {
                            Ok(r) => {
                                let _ = db_inner.insert_speed_test(&r);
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
                                w.set_speed_test_status(SharedString::from(format!(
                                    "Completed via {}. Method: {}",
                                    r.server_name, r.method
                                )));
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

    // 8. Wire Historical Analytics queries (Today, Yesterday, 7d, 30d, Current/Prev Month, Current/Prev Year, Custom).
    {
        let mw_weak = main_window.as_weak();
        let db_c = db.clone();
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
                    let s = NaiveDate::parse_from_str(custom_start.as_str(), "%Y-%m-%d")
                        .unwrap_or_else(|_| Local::now().date_naive());
                    let e = NaiveDate::parse_from_str(custom_end.as_str(), "%Y-%m-%d")
                        .unwrap_or_else(|_| Local::now().date_naive());
                    AnalyticsPeriod::Custom { start: s, end: e }
                }
            };
            if let Ok(stats) = db_c.query_analytics(period) {
                if let Some(w) = mw_weak.upgrade() {
                    w.set_stat_range_label(SharedString::from(format!(
                        "{} to {}",
                        stats.start_date, stats.end_date
                    )));
                    w.set_stat_rx_text(SharedString::from(format_bytes(stats.rx_bytes)));
                    w.set_stat_tx_text(SharedString::from(format_bytes(stats.tx_bytes)));
                    w.set_stat_total_text(SharedString::from(format_bytes(stats.total_bytes)));
                    w.set_stat_avg_dl_text(SharedString::from(format!(
                        "{:.1} Mbps",
                        (stats.avg_download_bps * 8.0) / 1_000_000.0
                    )));
                    w.set_stat_max_dl_text(SharedString::from(format!(
                        "{:.1} Mbps",
                        (stats.max_download_bps * 8.0) / 1_000_000.0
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
                            .map(|h| format!("{h:02}:00 ({})", format_bytes(stats.peak_hour_bytes)))
                            .unwrap_or_else(|| "No data".into()),
                    ));
                }
            }
        });
    }

    // Dashboard mini statistics card: Today / This Week / This Month backed by real SQLite rows.
    {
        let mw_weak = main_window.as_weak();
        let db_c = db.clone();
        main_window.on_select_usage_tab(move |tab| {
            let period = match tab {
                0 => AnalyticsPeriod::Today,
                1 => AnalyticsPeriod::Last7Days,
                _ => AnalyticsPeriod::CurrentMonth,
            };
            if let Ok(stats) = db_c.query_analytics(period) {
                if let Some(w) = mw_weak.upgrade() {
                    w.set_usage_dl_text(SharedString::from(format_bytes(stats.rx_bytes)));
                    w.set_usage_ul_text(SharedString::from(format_bytes(stats.tx_bytes)));
                    w.set_usage_total_text(SharedString::from(format_bytes(stats.total_bytes)));
                }
            }
        });
    }

    // 9. Wire Export & Backup/Restore callbacks (backed strictly by SQLite).
    {
        let mw_weak = main_window.as_weak();
        let db_c = db.clone();
        let settings_c = Arc::clone(&settings);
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
            let dir = PathBuf::from(&settings_c.read().unwrap().default_export_dir);
            let stamp = Local::now().format("%Y%m%d_%H%M%S");
            let res = if format_kind.as_str() == "csv" {
                export_period_csv(
                    &db_c,
                    period,
                    dir.join(format!("netpulse_{label}_{stamp}.csv")),
                )
            } else {
                export_period_json(
                    &db_c,
                    period,
                    label,
                    dir.join(format!("netpulse_{label}_{stamp}.json")),
                )
            };
            if let Some(w) = mw_weak.upgrade() {
                match res {
                    Ok(p) => w.set_export_status(SharedString::from(format!(
                        "Exported report to {}",
                        p.display()
                    ))),
                    Err(e) => {
                        w.set_export_status(SharedString::from(format!("Export failed: {e}")))
                    }
                }
            }
        });
    }

    {
        let mw_weak = main_window.as_weak();
        let db_c = db.clone();
        let settings_c = Arc::clone(&settings);
        main_window.on_backup_database(move || {
            let dir = PathBuf::from(&settings_c.read().unwrap().default_export_dir);
            let stamp = Local::now().format("%Y%m%d_%H%M%S");
            let dest = dir.join(format!("netpulse_backup_{stamp}.sqlite"));
            if let Some(w) = mw_weak.upgrade() {
                match db_c.backup_to(&dest) {
                    Ok(_) => w.set_export_status(SharedString::from(format!(
                        "Database backed up to {}",
                        dest.display()
                    ))),
                    Err(e) => {
                        w.set_export_status(SharedString::from(format!("Backup failed: {e}")))
                    }
                }
            }
        });
    }

    // 10. Wire Floating Widget Controls & Settings Persistence.
    {
        let widget_w = widget_window.as_weak();
        let settings_c = Arc::clone(&settings);
        let sp = settings_path.clone();
        main_window.on_apply_widget_settings(
            move |enabled, top, compact, opacity, locked, click_through| {
                {
                    let mut cfg = settings_c.write().unwrap();
                    cfg.widget.enabled = enabled;
                    cfg.widget.always_on_top = top;
                    cfg.widget.mode = if compact {
                        WidgetMode::Compact
                    } else {
                        WidgetMode::Expanded
                    };
                    cfg.widget.opacity = opacity.clamp(0.35, 1.0);
                    cfg.widget.locked = locked;
                    cfg.widget.click_through = click_through;
                    let _ = cfg.save_to_path(&sp);
                }
                if let Some(ww) = widget_w.upgrade() {
                    let mode = if compact {
                        WidgetMode::Compact
                    } else {
                        WidgetMode::Expanded
                    };
                    let (w, h) = WidgetSizePreset::Medium.dimensions(mode);
                    ww.window().set_size(PhysicalSize::new(w, h));
                    ww.set_compact_mode(compact);
                    ww.set_opacity_level(opacity.clamp(0.35, 1.0));
                    ww.set_locked(locked);
                    if enabled {
                        let _ = ww.show();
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
                let mut cfg = settings_c.write().unwrap();
                cfg.speed_unit = SpeedUnit::from_index(unit_idx);
                cfg.sampling_interval_ms = (interval_ms as u64).clamp(500, 5000);
                cfg.retention_days = (retention_days as u32).clamp(7, 3650);
                cfg.start_with_windows = startup;
                cfg.minimize_to_tray_on_close = tray_close;
                cfg.notifications.enabled = notify_en;
                cfg.notifications.on_disconnect = notify_disc;
                cfg.notifications.on_high_latency = notify_lat;
                cfg.notifications.high_latency_threshold_ms = (lat_ms as f64).clamp(20.0, 2000.0);
                let _ = set_start_with_windows(startup);
                if let Err(e) = cfg.save_to_path(&sp) {
                    error!("Failed to save settings: {e}");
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
                let mut cfg = settings_c.write().unwrap();
                cfg.notifications.enabled = !cfg.notifications.enabled;
                cfg.notifications.enabled
            };
            let _ = settings_c.read().unwrap().save_to_path(&sp);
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
                let mut cfg = settings_c.write().unwrap();
                cfg.theme = if cfg.theme.as_str() == "daylight_light" {
                    "navy_dark".to_string()
                } else {
                    "daylight_light".to_string()
                };
                cfg.theme.as_str() != "daylight_light"
            };
            let _ = settings_c.read().unwrap().save_to_path(&sp);
            if let Some(w) = mw_weak.upgrade() {
                w.global::<Palette>().set_dark(now_dark);
            }
        });
    }

    // Widget "Open Dashboard" button brings main window back to front
    {
        let mw_weak = main_window.as_weak();
        widget_window.on_open_dashboard(move || {
            if let Some(mw) = mw_weak.upgrade() {
                let _ = mw.show();
            }
        });
    }

    // Initialize dashboard usage card with real Today rows from SQLite.
    main_window.invoke_select_usage_tab(0);
    main_window.invoke_select_analytics_period(0, SharedString::from(""), SharedString::from(""));

    // 11. Run main Slint UI event loop; perform graceful shutdown on exit.
    let start_minimized = std::env::args().any(|a| a == "--minimized")
        || settings.read().unwrap().start_minimized_to_tray;
    if !start_minimized {
        main_window.show()?;
    }

    slint::run_event_loop()?;

    // Graceful shutdown: stop monitor loop & flush pending SQLite batch writes cleanly.
    info!("Shutting down NetPulse gracefully...");
    shutdown_flag.store(true, std::sync::atomic::Ordering::SeqCst);
    rt.block_on(async {
        db_writer.shutdown().await;
    });
    info!("NetPulse exited cleanly.");
    Ok(())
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
