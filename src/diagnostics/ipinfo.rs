use crate::error::Result;
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// Public IP metadata fetched on demand from ipinfo.io.
/// NetPulse performs at most one cached request per session plus explicit user lookups;
/// there is no continuous background polling (privacy-first design).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct IpInfo {
    pub ip: String,
    pub org: String,
    pub city: String,
    pub region: String,
    pub country: String,
}

pub async fn fetch_public_ip_info() -> Result<IpInfo> {
    static CLIENT: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    let client = CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .timeout(Duration::from_secs(8))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new())
    });
    let resp: serde_json::Value = client
        .get("https://ipinfo.io/json")
        .header(
            "User-Agent",
            concat!(
                "NetPulse/",
                env!("CARGO_PKG_VERSION"),
                " (local network monitor)"
            ),
        )
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;

    let info = IpInfo {
        ip: resp["ip"].as_str().unwrap_or_default().trim().to_string(),
        org: resp["org"].as_str().unwrap_or_default().trim().to_string(),
        city: resp["city"].as_str().unwrap_or_default().trim().to_string(),
        region: resp["region"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_string(),
        country: resp["country"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_string(),
    };
    if info.ip.is_empty() {
        return Err(crate::error::NetPulseError::Diagnostics(
            "ipinfo.io returned no public IP address".into(),
        ));
    }
    Ok(info)
}
