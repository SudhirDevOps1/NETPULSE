pub mod types;
pub mod windows_api;

use crate::config::AppSettings;
use crate::db::batch_writer::{BatchWriteCommand, BatchWriterHandle};
use crate::diagnostics::ping::ping_once;
use crate::monitor::types::{LiveTelemetry, SampleAnomaly, ThroughputCalculator, TrafficSample};
use crate::monitor::windows_api::{enumerate_adapters, select_active_adapter};
use chrono::{Local, Timelike, Utc};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;
use tokio::sync::broadcast;
use tracing::{debug, info, warn};

/// Bounded ring buffer holding up to 24 hours of 1-second samples (86,400 entries ~ 4.8 MB).
/// Prevents unbounded heap growth during multi-week continuous operation.
pub const MAX_RING_BUFFER_SAMPLES: usize = 86_400;

#[derive(Debug)]
pub struct SharedMonitorState {
    pub latest: RwLock<LiveTelemetry>,
    pub ring_buffer: RwLock<VecDeque<TrafficSample>>,
}

impl SharedMonitorState {
    pub fn new(initial_today_rx: u64, initial_today_tx: u64) -> Self {
        let initial = LiveTelemetry {
            timestamp_utc: Utc::now(),
            active_adapter: None,
            all_adapters: Vec::new(),
            download_bps: 0.0,
            upload_bps: 0.0,
            latency_ms: None,
            internet_reachable: false,
            connection_duration_secs: 0,
            session_rx_bytes: 0,
            session_tx_bytes: 0,
            today_rx_bytes: initial_today_rx,
            today_tx_bytes: initial_today_tx,
            wifi_signal_pct: None,
            wifi_band_ghz: None,
            wifi_ssid: None,
        };
        Self {
            latest: RwLock::new(initial),
            ring_buffer: RwLock::new(VecDeque::with_capacity(3_600)),
        }
    }

    pub fn push_sample(&self, sample: TrafficSample) {
        if let Ok(mut buf) = self.ring_buffer.write() {
            if buf.len() >= MAX_RING_BUFFER_SAMPLES {
                buf.pop_front();
            }
            buf.push_back(sample);
        }
    }

    /// Returns downsampled (download_bps, upload_bps) series for the requested time window in seconds
    /// (60s = 1m, 300s = 5m, 900s = 15m, 3600s = 1h, 21600s = 6h, 86400s = 24h)
    /// capped to `max_points` buckets for smooth, low-CPU Slint graph rendering.
    pub fn graph_series(&self, window_secs: i64, max_points: usize) -> Vec<(f64, f64)> {
        let Ok(buf) = self.ring_buffer.read() else {
            return Vec::new();
        };
        if buf.is_empty() || max_points == 0 {
            return Vec::new();
        }
        let cutoff_ms = Utc::now().timestamp_millis() - (window_secs * 1000);
        let filtered: Vec<&TrafficSample> =
            buf.iter().filter(|s| s.timestamp_ms >= cutoff_ms).collect();

        if filtered.len() <= max_points {
            return filtered
                .into_iter()
                .map(|s| (s.download_bps, s.upload_bps))
                .collect();
        }

        // Bucket average to keep UI SVG path point count strictly bounded.
        let bucket_size = (filtered.len() as f64 / max_points as f64).ceil() as usize;
        filtered
            .chunks(bucket_size.max(1))
            .map(|chunk| {
                let n = chunk.len() as f64;
                let dl = chunk.iter().map(|s| s.download_bps).sum::<f64>() / n;
                let ul = chunk.iter().map(|s| s.upload_bps).sum::<f64>() / n;
                (dl, ul)
            })
            .collect()
    }

    /// Downsampled latency series (ms) for the requested window; lost/missing pings map to 0.
    pub fn latency_series(&self, window_secs: i64, max_points: usize) -> Vec<f64> {
        let Ok(buf) = self.ring_buffer.read() else {
            return Vec::new();
        };
        if buf.is_empty() || max_points == 0 {
            return Vec::new();
        }
        let cutoff_ms = Utc::now().timestamp_millis() - (window_secs * 1000);
        let filtered: Vec<&TrafficSample> =
            buf.iter().filter(|s| s.timestamp_ms >= cutoff_ms).collect();

        if filtered.len() <= max_points {
            return filtered
                .into_iter()
                .map(|s| s.latency_ms.unwrap_or(0.0))
                .collect();
        }

        let bucket_size = (filtered.len() as f64 / max_points as f64).ceil() as usize;
        filtered
            .chunks(bucket_size.max(1))
            .map(|chunk| {
                let measured: Vec<f64> = chunk.iter().filter_map(|s| s.latency_ms).collect();
                if measured.is_empty() {
                    0.0
                } else {
                    measured.iter().sum::<f64>() / measured.len() as f64
                }
            })
            .collect()
    }
}

/// Single shared background monitoring engine. Both the main Dashboard window and the
/// floating Desktop Widget subscribe to the same `broadcast::Sender<LiveTelemetry>` channel.
pub struct NetworkMonitorEngine {
    state: Arc<SharedMonitorState>,
    tx: broadcast::Sender<LiveTelemetry>,
    shutdown: Arc<AtomicBool>,
}

impl NetworkMonitorEngine {
    pub fn new(initial_today_rx: u64, initial_today_tx: u64) -> Self {
        let (tx, _) = broadcast::channel(32);
        Self {
            state: Arc::new(SharedMonitorState::new(initial_today_rx, initial_today_tx)),
            tx,
            shutdown: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn state(&self) -> Arc<SharedMonitorState> {
        Arc::clone(&self.state)
    }

    pub fn subscribe(&self) -> broadcast::Receiver<LiveTelemetry> {
        self.tx.subscribe()
    }

    pub fn shutdown_handle(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.shutdown)
    }

    pub fn spawn(
        &self,
        settings: Arc<RwLock<AppSettings>>,
        db_writer: BatchWriterHandle,
        notifier: Arc<crate::notifications::NotificationEngine>,
    ) -> tokio::task::JoinHandle<()> {
        let state = Arc::clone(&self.state);
        let tx = self.tx.clone();
        let shutdown = Arc::clone(&self.shutdown);

        tokio::spawn(async move {
            info!("NetPulse background monitoring engine started");
            let mut calc = ThroughputCalculator::new(15_000);
            let mut last_ping_ms: i64 = 0;
            let mut last_latency: Option<f64> = None;
            let mut internet_reachable = false;
            let mut was_connected: Option<bool> = None;
            let mut connected_since_ms: Option<i64> = None;
            let mut last_adapter_luid: Option<u64> = None;
            let mut current_local_date = Local::now().format("%Y-%m-%d").to_string();

            while !shutdown.load(Ordering::Relaxed) {
                let cfg = settings.read().map(|g| g.clone()).unwrap_or_default();

                let now_utc = Utc::now();
                let now_ms = now_utc.timestamp_millis();
                let now_local = Local::now();
                let local_date = now_local.format("%Y-%m-%d").to_string();
                let local_hour = now_local.hour();

                // Reset daily counters cleanly on local midnight rollover (handles DST/timezone shifts).
                if local_date != current_local_date {
                    current_local_date = local_date.clone();
                    if let Ok(mut latest) = state.latest.write() {
                        latest.today_rx_bytes = 0;
                        latest.today_tx_bytes = 0;
                    }
                }

                // 1. Poll real Windows network adapter counters.
                let adapters = match enumerate_adapters() {
                    Ok(list) => list,
                    Err(e) => {
                        warn!("Adapter enumeration error: {e}");
                        Vec::new()
                    }
                };

                let active = select_active_adapter(&adapters, cfg.preferred_adapter_luid).cloned();

                // 2. Periodically verify actual internet reachability (separate from LAN interface link).
                if now_ms - last_ping_ms >= (cfg.ping_interval_secs as i64 * 1000) {
                    last_ping_ms = now_ms;
                    let target = cfg.ping_target.clone();
                    let ping_res = tokio::task::spawn_blocking(move || ping_once(&target, 2_000))
                        .await
                        .ok()
                        .and_then(|r| r.ok());

                    match ping_res {
                        Some(res) if res.reachable => {
                            internet_reachable = true;
                            last_latency = res.latency_ms;
                            let _ = db_writer.send(BatchWriteCommand::PingSample {
                                timestamp_ms: now_ms,
                                local_date: local_date.clone(),
                                target_host: cfg.ping_target.clone(),
                                latency_ms: res.latency_ms,
                                packet_lost: false,
                                ttl: res.ttl,
                            });
                            if let Some(ms) = res.latency_ms {
                                notifier.evaluate_high_latency(ms, &cfg.notifications);
                            }
                        }
                        _ => {
                            internet_reachable = false;
                            last_latency = None;
                            let _ = db_writer.send(BatchWriteCommand::PingSample {
                                timestamp_ms: now_ms,
                                local_date: local_date.clone(),
                                target_host: cfg.ping_target.clone(),
                                latency_ms: None,
                                packet_lost: true,
                                ttl: None,
                            });
                        }
                    }

                    // Connectivity transition detection
                    if let Some(prev_conn) = was_connected {
                        if prev_conn && !internet_reachable {
                            connected_since_ms = None;
                            notifier.notify_disconnected(&cfg.notifications);
                            let _ = db_writer.send(BatchWriteCommand::NetworkEvent {
                                timestamp_ms: now_ms,
                                event_type: "disconnected".into(),
                                interface_luid: active.as_ref().map(|a| a.luid),
                                severity: "warning".into(),
                                message: "Internet connectivity lost".into(),
                            });
                        } else if !prev_conn && internet_reachable {
                            connected_since_ms = Some(now_ms);
                            notifier.notify_reconnected(&cfg.notifications);
                            let _ = db_writer.send(BatchWriteCommand::NetworkEvent {
                                timestamp_ms: now_ms,
                                event_type: "reconnected".into(),
                                interface_luid: active.as_ref().map(|a| a.luid),
                                severity: "info".into(),
                                message: "Internet connectivity restored".into(),
                            });
                        }
                    } else if internet_reachable {
                        connected_since_ms = Some(now_ms);
                    }
                    was_connected = Some(internet_reachable);
                }

                // 2b. Wi-Fi enrichment: SSID, band and signal strength from the native WLAN API
                //     (queried only while a Wi-Fi adapter is active; skipped on wired links).
                let wifi_info: Option<types::WifiDetails> = if let Some(wifi_adapter) = active
                    .as_ref()
                    .filter(|a| a.kind == types::AdapterKind::Wifi)
                {
                    let description = wifi_adapter.description.clone();
                    tokio::task::spawn_blocking(move || {
                        crate::monitor::windows_api::query_wifi_details_for(&description)
                    })
                    .await
                    .ok()
                    .flatten()
                } else {
                    None
                };

                // 3. Calculate real throughput from counter deltas.
                let (dl_bps, ul_bps, rx_delta, tx_delta) = if let Some(ref iface) = active {
                    if last_adapter_luid.is_some_and(|prev| prev != iface.luid) {
                        notifier.notify_adapter_changed(&iface.name, &cfg.notifications);
                        let _ = db_writer.send(BatchWriteCommand::NetworkEvent {
                            timestamp_ms: now_ms,
                            event_type: "adapter_changed".into(),
                            interface_luid: Some(iface.luid),
                            severity: "info".into(),
                            message: format!("Switched active adapter to {}", iface.name),
                        });
                    }
                    last_adapter_luid = Some(iface.luid);

                    let _ = db_writer.send(BatchWriteCommand::UpsertInterface(iface.clone()));

                    let (dl, ul, rx_d, tx_d, anomaly) =
                        calc.compute(iface.luid, iface.in_octets, iface.out_octets, now_ms);

                    if let Some(a) = anomaly {
                        debug!("Throughput anomaly handled cleanly: {a:?}");
                        if matches!(
                            a,
                            SampleAnomaly::CounterReset | SampleAnomaly::SleepOrResumeGap
                        ) {
                            let _ = db_writer.send(BatchWriteCommand::NetworkEvent {
                                timestamp_ms: now_ms,
                                event_type: format!("{a:?}").to_ascii_lowercase(),
                                interface_luid: Some(iface.luid),
                                severity: "info".into(),
                                message: format!("Handled {a:?} on {}", iface.name),
                            });
                        }
                    }

                    let sample = TrafficSample {
                        timestamp_ms: now_ms,
                        local_date: local_date.clone(),
                        local_hour,
                        interface_luid: iface.luid,
                        download_bps: dl,
                        upload_bps: ul,
                        rx_bytes_delta: rx_d,
                        tx_bytes_delta: tx_d,
                        internet_reachable,
                        latency_ms: last_latency,
                    };
                    state.push_sample(sample.clone());
                    let _ = db_writer.send(BatchWriteCommand::TrafficSample(sample));

                    if internet_reachable && dl > 0.0 {
                        notifier.evaluate_low_speed((dl * 8.0) / 1_000_000.0, &cfg.notifications);
                    }

                    (dl, ul, rx_d, tx_d)
                } else {
                    // Keep the live graph honest when no adapter is up: push a zero sample so
                    // the chart drops to zero instead of freezing on the last measured value.
                    // It is kept out of SQLite (luid 0 has no network_interfaces row / FK).
                    state.push_sample(TrafficSample {
                        timestamp_ms: now_ms,
                        local_date: local_date.clone(),
                        local_hour,
                        interface_luid: 0,
                        download_bps: 0.0,
                        upload_bps: 0.0,
                        rx_bytes_delta: 0,
                        tx_bytes_delta: 0,
                        internet_reachable,
                        latency_ms: last_latency,
                    });
                    (0.0, 0.0, 0, 0)
                };

                // 4. Update shared snapshot & notify subscribers (main dashboard + desktop widget).
                let snapshot = {
                    let mut latest = match state.latest.write() {
                        Ok(guard) => guard,
                        Err(poisoned) => {
                            warn!("Monitor snapshot lock was poisoned; recovering state");
                            poisoned.into_inner()
                        }
                    };
                    latest.timestamp_utc = now_utc;
                    latest.active_adapter = active;
                    latest.all_adapters = adapters;
                    latest.download_bps = dl_bps;
                    latest.upload_bps = ul_bps;
                    latest.latency_ms = last_latency;
                    latest.internet_reachable = internet_reachable;
                    latest.connection_duration_secs = connected_since_ms
                        .map(|s| ((now_ms - s).max(0) / 1000) as u64)
                        .unwrap_or(0);
                    latest.session_rx_bytes = latest.session_rx_bytes.saturating_add(rx_delta);
                    latest.session_tx_bytes = latest.session_tx_bytes.saturating_add(tx_delta);
                    latest.today_rx_bytes = latest.today_rx_bytes.saturating_add(rx_delta);
                    latest.today_tx_bytes = latest.today_tx_bytes.saturating_add(tx_delta);
                    latest.wifi_signal_pct = wifi_info.as_ref().map(|w| w.signal_pct);
                    latest.wifi_band_ghz = wifi_info
                        .as_ref()
                        .map(|w| w.band_ghz)
                        .filter(|band| *band > 0.0);
                    latest.wifi_ssid = wifi_info
                        .as_ref()
                        .map(|w| w.ssid.clone())
                        .filter(|ssid| !ssid.is_empty());

                    let total_today_gb =
                        (latest.today_rx_bytes + latest.today_tx_bytes) as f64 / 1_073_741_824.0;
                    notifier.evaluate_unusual_data(total_today_gb, &cfg.notifications);

                    latest.clone()
                };

                let _ = tx.send(snapshot);

                tokio::time::sleep(Duration::from_millis(cfg.sampling_interval_ms)).await;
            }

            info!("NetPulse background monitoring engine stopped cleanly");
        })
    }
}
