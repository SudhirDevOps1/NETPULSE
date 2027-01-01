use crate::error::Result;
use serde::{Deserialize, Serialize};
use std::net::ToSocketAddrs;
use std::time::Instant;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DnsLookupResult {
    pub hostname: String,
    pub resolved_addresses: Vec<String>,
    pub response_time_ms: f64,
    pub success: bool,
    pub error: Option<String>,
}

pub fn lookup_dns(hostname: &str) -> Result<DnsLookupResult> {
    let trimmed = hostname.trim();
    if trimmed.is_empty() || trimmed.len() > 253 {
        return Ok(DnsLookupResult {
            hostname: trimmed.to_string(),
            resolved_addresses: Vec::new(),
            response_time_ms: 0.0,
            success: false,
            error: Some("Hostname must be non-empty and under 254 characters".into()),
        });
    }

    let t0 = Instant::now();
    match (trimmed, 443).to_socket_addrs() {
        Ok(iter) => {
            let elapsed_ms = (t0.elapsed().as_secs_f64() * 1000.0 * 100.0).round() / 100.0;
            let mut ips: Vec<String> = iter.map(|sa| sa.ip().to_string()).collect();
            ips.sort();
            ips.dedup();
            let success = !ips.is_empty();
            Ok(DnsLookupResult {
                hostname: trimmed.to_string(),
                resolved_addresses: ips,
                response_time_ms: elapsed_ms,
                success,
                error: if success {
                    None
                } else {
                    Some("No addresses returned for hostname".into())
                },
            })
        }
        Err(e) => {
            let elapsed_ms = (t0.elapsed().as_secs_f64() * 1000.0 * 100.0).round() / 100.0;
            Ok(DnsLookupResult {
                hostname: trimmed.to_string(),
                resolved_addresses: Vec::new(),
                response_time_ms: elapsed_ms,
                success: false,
                error: Some(e.to_string()),
            })
        }
    }
}
