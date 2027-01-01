pub mod dns;
pub mod ipinfo;
pub mod ping;

use crate::monitor::types::AdapterSnapshot;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TroubleshootingReport {
    pub adapter_up: bool,
    pub gateway_reachable: bool,
    pub dns_working: bool,
    pub internet_reachable: bool,
    pub summary: String,
    pub recommendations: Vec<String>,
}

pub fn run_troubleshooting(active: Option<&AdapterSnapshot>) -> TroubleshootingReport {
    let Some(adapter) = active else {
        return TroubleshootingReport {
            adapter_up: false,
            gateway_reachable: false,
            dns_working: false,
            internet_reachable: false,
            summary: "No active network adapter detected.".into(),
            recommendations: vec![
                "Verify Wi-Fi is enabled or Ethernet cable is connected.".into(),
                "Check Windows Network Connections for disabled adapters.".into(),
            ],
        };
    };

    let gateway_reachable = if !adapter.gateway_address.is_empty() {
        ping::ping_once(&adapter.gateway_address, 1500)
            .map(|r| r.reachable)
            .unwrap_or(false)
    } else {
        false
    };

    let dns_working = dns::lookup_dns("cloudflare.com")
        .map(|r| r.success)
        .unwrap_or(false);

    let internet_reachable = ping::ping_once("1.1.1.1", 2000)
        .map(|r| r.reachable)
        .unwrap_or(false);

    let mut recommendations = Vec::new();
    let summary = if !adapter.is_up {
        recommendations.push(
            "The active adapter is down. Re-enable Wi-Fi or reconnect the Ethernet cable.".into(),
        );
        "Active adapter is down.".to_string()
    } else if !gateway_reachable {
        recommendations.push(
            "Local router/gateway is unreachable. Restart your router or reconnect Wi-Fi.".into(),
        );
        "Local gateway unreachable.".to_string()
    } else if !internet_reachable {
        recommendations.push(
            "Router is reachable, but external IP 1.1.1.1 timed out. Check ISP modem status."
                .into(),
        );
        "ISP uplink issue detected.".to_string()
    } else if !dns_working {
        recommendations.push("External IP is reachable, but DNS lookup failed. Try switching DNS to 1.1.1.1 or 8.8.8.8.".into());
        "DNS resolution failure detected.".to_string()
    } else {
        "All network checks passed (Adapter, Gateway, DNS, and Internet).".to_string()
    };

    TroubleshootingReport {
        adapter_up: adapter.is_up,
        gateway_reachable,
        dns_working,
        internet_reachable,
        summary,
        recommendations,
    }
}
