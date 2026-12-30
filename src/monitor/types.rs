use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdapterKind {
    Wifi,
    Ethernet,
    Cellular,
    Other,
}

impl AdapterKind {
    pub fn as_str(self) -> &'static str {
        match self {
            AdapterKind::Wifi => "wifi",
            AdapterKind::Ethernet => "ethernet",
            AdapterKind::Cellular => "cellular",
            AdapterKind::Other => "other",
        }
    }

    pub fn display_label(self) -> &'static str {
        match self {
            AdapterKind::Wifi => "Wi-Fi",
            AdapterKind::Ethernet => "Ethernet",
            AdapterKind::Cellular => "Cellular",
            AdapterKind::Other => "Network",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdapterSnapshot {
    pub luid: u64,
    pub name: String,
    pub description: String,
    pub kind: AdapterKind,
    pub is_up: bool,
    pub is_physical: bool,
    pub mac_address: String,
    pub ipv4_address: String,
    pub ipv6_address: String,
    pub gateway_address: String,
    pub link_speed_bps: u64,
    pub in_octets: u64,
    pub out_octets: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrafficSample {
    pub timestamp_ms: i64,
    pub local_date: String,
    pub local_hour: u32,
    pub interface_luid: u64,
    pub download_bps: f64,
    pub upload_bps: f64,
    pub rx_bytes_delta: u64,
    pub tx_bytes_delta: u64,
    pub internet_reachable: bool,
    /// Most recent real ping RTT at sample time (None = not yet measured / lost).
    #[serde(default)]
    pub latency_ms: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LiveTelemetry {
    pub timestamp_utc: DateTime<Utc>,
    pub active_adapter: Option<AdapterSnapshot>,
    pub all_adapters: Vec<AdapterSnapshot>,
    pub download_bps: f64,
    pub upload_bps: f64,
    pub latency_ms: Option<f64>,
    pub internet_reachable: bool,
    pub connection_duration_secs: u64,
    pub session_rx_bytes: u64,
    pub session_tx_bytes: u64,
    pub today_rx_bytes: u64,
    pub today_tx_bytes: u64,
    /// Wi-Fi enrichment from the native WLAN API (None on wired links / non-Windows).
    pub wifi_signal_pct: Option<u8>,
    pub wifi_band_ghz: Option<f64>,
    pub wifi_ssid: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SampleAnomaly {
    InitialBaseline,
    CounterReset,
    SleepOrResumeGap,
    AdapterSwitched,
}

/// Native WLAN connection details for the active Wi-Fi adapter.
#[derive(Debug, Clone, PartialEq)]
pub struct WifiDetails {
    pub signal_pct: u8,
    pub band_ghz: f64,
    pub ssid: String,
}

#[derive(Debug, Clone, Copy)]
struct CounterState {
    in_octets: u64,
    out_octets: u64,
    timestamp_ms: i64,
}

/// Deterministic, stateless-free throughput calculator that handles:
/// - 64-bit byte counter deltas divided by exact elapsed time
/// - Counter resets (driver reload, adapter disable/enable, counter wrap)
/// - Sleep/resume gaps (elapsed time > max_gap_ms discards stale burst and re-baselines)
/// - Adapter switching without bleeding counters between interfaces
#[derive(Debug, Default)]
pub struct ThroughputCalculator {
    previous: HashMap<u64, CounterState>,
    last_active_luid: Option<u64>,
    /// Intervals longer than this are treated as sleep/resume gaps (default 15_000 ms).
    pub max_gap_ms: i64,
}

impl ThroughputCalculator {
    pub fn new(max_gap_ms: i64) -> Self {
        Self {
            previous: HashMap::new(),
            last_active_luid: None,
            max_gap_ms: max_gap_ms.max(2_000),
        }
    }

    pub fn compute(
        &mut self,
        luid: u64,
        in_octets: u64,
        out_octets: u64,
        now_ms: i64,
    ) -> (f64, f64, u64, u64, Option<SampleAnomaly>) {
        let switched = self.last_active_luid.is_some_and(|prev| prev != luid);
        self.last_active_luid = Some(luid);

        let Some(prev) = self.previous.get(&luid).copied() else {
            self.previous.insert(
                luid,
                CounterState {
                    in_octets,
                    out_octets,
                    timestamp_ms: now_ms,
                },
            );
            let anomaly = if switched {
                Some(SampleAnomaly::AdapterSwitched)
            } else {
                Some(SampleAnomaly::InitialBaseline)
            };
            return (0.0, 0.0, 0, 0, anomaly);
        };

        let elapsed_ms = now_ms - prev.timestamp_ms;
        // Update stored counter state immediately so next tick has a fresh baseline.
        self.previous.insert(
            luid,
            CounterState {
                in_octets,
                out_octets,
                timestamp_ms: now_ms,
            },
        );

        if elapsed_ms <= 0 {
            return (0.0, 0.0, 0, 0, Some(SampleAnomaly::CounterReset));
        }

        if elapsed_ms > self.max_gap_ms {
            return (0.0, 0.0, 0, 0, Some(SampleAnomaly::SleepOrResumeGap));
        }

        if in_octets < prev.in_octets || out_octets < prev.out_octets {
            return (0.0, 0.0, 0, 0, Some(SampleAnomaly::CounterReset));
        }

        let rx_delta = in_octets - prev.in_octets;
        let tx_delta = out_octets - prev.out_octets;
        let elapsed_secs = elapsed_ms as f64 / 1000.0;
        let dl_bps = rx_delta as f64 / elapsed_secs;
        let ul_bps = tx_delta as f64 / elapsed_secs;

        let anomaly = if switched {
            Some(SampleAnomaly::AdapterSwitched)
        } else {
            None
        };
        (dl_bps, ul_bps, rx_delta, tx_delta, anomaly)
    }

    pub fn remove_adapter(&mut self, luid: u64) {
        self.previous.remove(&luid);
    }
}
