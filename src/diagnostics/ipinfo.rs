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
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(8))
        .build()?;
    let resp: serde_json::Value = client
        .get("https://ipinfo.io/json")
        .header("User-Agent", "NetPulse/1.0 (local network monitor)")
        .send()
        .await?
        .json()
        .await?;

    Ok(IpInfo {
        ip: resp["ip"].as_str().unwrap_or_default().to_string(),
        org: resp["org"].as_str().unwrap_or_default().to_string(),
        city: resp["city"].as_str().unwrap_or_default().to_string(),
        region: resp["region"].as_str().unwrap_or_default().to_string(),
        country: resp["country"].as_str().unwrap_or_default().to_string(),
    })
}
