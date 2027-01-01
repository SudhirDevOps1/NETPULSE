use crate::diagnostics::ping::run_ping_series;
use crate::error::{NetPulseError, Result};
use chrono::Utc;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpeedTestServer {
    pub id: String,
    pub name: String,
    pub location: String,
    pub download_url: String,
    pub upload_url: String,
    pub ping_host: String,
    pub methodology: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpeedTestResult {
    pub timestamp_ms: i64,
    pub server_name: String,
    pub server_url: String,
    pub method: String,
    pub download_mbps: f64,
    pub upload_mbps: f64,
    pub latency_ms: f64,
    pub jitter_ms: f64,
    pub bytes_downloaded: u64,
    pub bytes_uploaded: u64,
    pub interface_name: String,
}

pub fn available_servers() -> Vec<SpeedTestServer> {
    vec![
        SpeedTestServer {
            id: "cloudflare".into(),
            name: "Cloudflare Edge (Anycast)".into(),
            location: "Nearest Global PoP".into(),
            download_url: "https://speed.cloudflare.com/__down?bytes=25000000".into(),
            upload_url: "https://speed.cloudflare.com/__up".into(),
            ping_host: "1.1.1.1".into(),
            methodology: "HTTPS TLS 1.3 single-stream 25 MB download + 8 MB POST upload to Cloudflare Anycast edge, plus 5x ICMP/TCP RTT jitter probes.".into(),
        },
        SpeedTestServer {
            id: "cloudflare_small".into(),
            name: "Cloudflare Edge (Light 10 MB)".into(),
            location: "Nearest Global PoP (Low Data)".into(),
            download_url: "https://speed.cloudflare.com/__down?bytes=10000000".into(),
            upload_url: "https://speed.cloudflare.com/__up".into(),
            ping_host: "1.1.1.1".into(),
            methodology: "HTTPS TLS 1.3 10 MB download + 4 MB POST upload for metered connections.".into(),
        },
    ]
}

/// Executes an explicit, user-initiated speed test. Never scheduled automatically in the background.
pub async fn run_manual_speed_test(
    server: &SpeedTestServer,
    interface_name: String,
) -> Result<SpeedTestResult> {
    // 1. Measure baseline latency & jitter
    let ping_host = server.ping_host.clone();
    let ping_summary = tokio::task::spawn_blocking(move || run_ping_series(&ping_host, 5, 2000))
        .await
        .map_err(|e| NetPulseError::Diagnostics(e.to_string()))??;

    let latency_ms = ping_summary.avg_ms.ok_or_else(|| {
        NetPulseError::Diagnostics(format!(
            "Latency probe failed for {} (no reply received)",
            server.ping_host
        ))
    })?;
    let jitter_ms = ping_summary.jitter_ms.unwrap_or(0.0);

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .user_agent(concat!(
            "NetPulse/",
            env!("CARGO_PKG_VERSION"),
            " (Windows; ManualSpeedTest)"
        ))
        .build()?;

    // 2. Measure HTTPS Download throughput
    let dl_start = Instant::now();
    let resp = client
        .get(&server.download_url)
        .send()
        .await?
        .error_for_status()?;
    let mut stream = resp.bytes_stream();
    let mut bytes_downloaded: u64 = 0;
    while let Some(chunk) = stream.next().await {
        let data = chunk?;
        bytes_downloaded += data.len() as u64;
    }
    let dl_secs = dl_start.elapsed().as_secs_f64().max(0.001);
    let download_mbps = (bytes_downloaded as f64 * 8.0) / (dl_secs * 1_000_000.0);

    // 3. Measure HTTPS Upload throughput (4 MB or 8 MB payload)
    let upload_size = if server.id.contains("small") {
        4 * 1024 * 1024
    } else {
        8 * 1024 * 1024
    };
    let payload = vec![0x5Au8; upload_size];
    let ul_start = Instant::now();
    let ul_resp = client.post(&server.upload_url).body(payload).send().await?;
    let ul_status = ul_resp.status();
    if !ul_status.is_success() {
        return Err(NetPulseError::Diagnostics(format!(
            "Upload endpoint returned HTTP {}",
            ul_status.as_u16()
        )));
    }
    let bytes_uploaded = upload_size as u64;
    let ul_secs = ul_start.elapsed().as_secs_f64().max(0.001);
    let upload_mbps = (bytes_uploaded as f64 * 8.0) / (ul_secs * 1_000_000.0);

    Ok(SpeedTestResult {
        timestamp_ms: Utc::now().timestamp_millis(),
        server_name: server.name.clone(),
        server_url: server.download_url.clone(),
        method: server.methodology.clone(),
        download_mbps: (download_mbps * 100.0).round() / 100.0,
        upload_mbps: (upload_mbps * 100.0).round() / 100.0,
        latency_ms: (latency_ms * 100.0).round() / 100.0,
        jitter_ms: (jitter_ms * 100.0).round() / 100.0,
        bytes_downloaded,
        bytes_uploaded,
        interface_name,
    })
}
