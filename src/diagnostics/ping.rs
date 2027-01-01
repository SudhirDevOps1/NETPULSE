use crate::error::{NetPulseError, Result};
use serde::{Deserialize, Serialize};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PingResult {
    pub target: String,
    pub resolved_ip: Option<String>,
    pub reachable: bool,
    pub latency_ms: Option<f64>,
    pub ttl: Option<u32>,
    pub method: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PingSummary {
    pub target: String,
    pub resolved_ip: Option<String>,
    pub sent: usize,
    pub received: usize,
    pub packet_loss_pct: f64,
    pub min_ms: Option<f64>,
    pub avg_ms: Option<f64>,
    pub max_ms: Option<f64>,
    pub jitter_ms: Option<f64>,
    pub samples: Vec<PingResult>,
}

pub fn resolve_ipv4(target: &str) -> Result<Ipv4Addr> {
    if let Ok(ip) = target.parse::<Ipv4Addr>() {
        return Ok(ip);
    }
    let addrs = (target, 80).to_socket_addrs().map_err(|e| {
        NetPulseError::Diagnostics(format!("DNS resolution failed for {target}: {e}"))
    })?;
    for sa in addrs {
        if let IpAddr::V4(v4) = sa.ip() {
            return Ok(v4);
        }
    }
    Err(NetPulseError::Diagnostics(format!(
        "No IPv4 address found for {target}"
    )))
}

/// Real Windows ICMP echo request using `IcmpCreateFile` + `IcmpSendEcho` (works without admin rights).
#[cfg(windows)]
pub fn ping_once(target: &str, timeout_ms: u32) -> Result<PingResult> {
    use windows::Win32::NetworkManagement::IpHelper::{
        IcmpCloseHandle, IcmpCreateFile, IcmpSendEcho, ICMP_ECHO_REPLY,
    };

    let ipv4 = match resolve_ipv4(target) {
        Ok(ip) => ip,
        Err(e) => {
            return Ok(PingResult {
                target: target.to_string(),
                resolved_ip: None,
                reachable: false,
                latency_ms: None,
                ttl: None,
                method: "ICMP (IcmpSendEcho)".into(),
                error: Some(e.to_string()),
            });
        }
    };

    unsafe {
        let handle = IcmpCreateFile()
            .map_err(|e| NetPulseError::WindowsApi(format!("IcmpCreateFile failed: {e}")))?;

        let payload = b"NetPulsePingPayload0123456789abc";
        let reply_size = std::mem::size_of::<ICMP_ECHO_REPLY>() + payload.len() + 16;
        let mut reply_buf = vec![0u8; reply_size];
        let dest_addr = u32::from_ne_bytes(ipv4.octets());

        let t0 = Instant::now();
        let count = IcmpSendEcho(
            handle,
            dest_addr,
            payload.as_ptr() as *const _,
            payload.len() as u16,
            None,
            reply_buf.as_mut_ptr() as *mut _,
            reply_size as u32,
            timeout_ms,
        );
        let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
        let _ = IcmpCloseHandle(handle);

        if count > 0 {
            let reply = &*(reply_buf.as_ptr() as *const ICMP_ECHO_REPLY);
            if reply.Status == 0 {
                let rtt = if reply.RoundTripTime > 0 {
                    reply.RoundTripTime as f64
                } else {
                    elapsed_ms
                };
                return Ok(PingResult {
                    target: target.to_string(),
                    resolved_ip: Some(ipv4.to_string()),
                    reachable: true,
                    latency_ms: Some((rtt * 100.0).round() / 100.0),
                    ttl: Some(reply.Options.Ttl as u32),
                    method: "ICMP (IcmpSendEcho)".into(),
                    error: None,
                });
            }
            return Ok(PingResult {
                target: target.to_string(),
                resolved_ip: Some(ipv4.to_string()),
                reachable: false,
                latency_ms: None,
                ttl: None,
                method: "ICMP (IcmpSendEcho)".into(),
                error: Some(format!("ICMP status code {}", reply.Status)),
            });
        }
    }

    // Fallback: TCP connect timing to port 443 in case corporate firewall drops ICMP.
    tcp_probe(target, ipv4, timeout_ms)
}

#[cfg(not(windows))]
pub fn ping_once(target: &str, timeout_ms: u32) -> Result<PingResult> {
    let ipv4 = match resolve_ipv4(target) {
        Ok(ip) => ip,
        Err(e) => {
            return Ok(PingResult {
                target: target.to_string(),
                resolved_ip: None,
                reachable: false,
                latency_ms: None,
                ttl: None,
                method: "TCP-443 probe".into(),
                error: Some(e.to_string()),
            });
        }
    };
    tcp_probe(target, ipv4, timeout_ms)
}

fn tcp_probe(target: &str, ipv4: Ipv4Addr, timeout_ms: u32) -> Result<PingResult> {
    let addr = SocketAddr::new(IpAddr::V4(ipv4), 443);
    let t0 = Instant::now();
    match TcpStream::connect_timeout(&addr, Duration::from_millis(timeout_ms as u64)) {
        Ok(_) => {
            let ms = (t0.elapsed().as_secs_f64() * 1000.0 * 100.0).round() / 100.0;
            Ok(PingResult {
                target: target.to_string(),
                resolved_ip: Some(ipv4.to_string()),
                reachable: true,
                latency_ms: Some(ms),
                ttl: None,
                method: "TCP-443 fallback".into(),
                error: None,
            })
        }
        Err(e) => Ok(PingResult {
            target: target.to_string(),
            resolved_ip: Some(ipv4.to_string()),
            reachable: false,
            latency_ms: None,
            ttl: None,
            method: "TCP-443 fallback".into(),
            error: Some(e.to_string()),
        }),
    }
}

pub fn run_ping_series(target: &str, count: usize, timeout_ms: u32) -> Result<PingSummary> {
    let count = count.clamp(1, 20);
    let mut samples = Vec::with_capacity(count);
    let mut rtts = Vec::new();
    let mut resolved_ip = None;

    for i in 0..count {
        let res = match ping_once(target, timeout_ms) {
            Ok(r) => r,
            Err(e) => PingResult {
                target: target.to_string(),
                resolved_ip: None,
                reachable: false,
                latency_ms: None,
                ttl: None,
                method: "ICMP/TCP".into(),
                error: Some(e.to_string()),
            },
        };
        if resolved_ip.is_none() {
            resolved_ip = res.resolved_ip.clone();
        }
        if let Some(ms) = res.latency_ms {
            rtts.push(ms);
        }
        samples.push(res);
        if i + 1 < count {
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    let received = rtts.len();
    let packet_loss_pct = ((count - received) as f64 / count as f64) * 100.0;
    let min_ms = rtts.iter().copied().reduce(f64::min);
    let max_ms = rtts.iter().copied().reduce(f64::max);
    let avg_ms = if !rtts.is_empty() {
        Some(rtts.iter().sum::<f64>() / rtts.len() as f64)
    } else {
        None
    };

    // RFC 3550-style mean absolute difference jitter across consecutive RTTs
    let jitter_ms = if rtts.len() >= 2 {
        let diffs: f64 = rtts.windows(2).map(|w| (w[1] - w[0]).abs()).sum();
        Some(diffs / (rtts.len() - 1) as f64)
    } else {
        None
    };

    Ok(PingSummary {
        target: target.to_string(),
        resolved_ip,
        sent: count,
        received,
        packet_loss_pct,
        min_ms,
        avg_ms,
        max_ms,
        jitter_ms,
        samples,
    })
}
