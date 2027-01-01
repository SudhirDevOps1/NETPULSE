use crate::config::NotificationSettings;
use crate::db::batch_writer::{BatchWriteCommand, BatchWriterHandle};
use chrono::Utc;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tracing::{info, warn};

pub struct NotificationEngine {
    cooldowns: Mutex<HashMap<String, Instant>>,
    db_writer: BatchWriterHandle,
}

impl NotificationEngine {
    pub fn new(db_writer: BatchWriterHandle) -> Self {
        Self {
            cooldowns: Mutex::new(HashMap::new()),
            db_writer,
        }
    }

    pub fn notify_disconnected(&self, cfg: &NotificationSettings) {
        if cfg.enabled && cfg.on_disconnect {
            self.dispatch(
                "disconnected",
                "Internet Disconnected",
                "NetPulse detected that external internet connectivity was lost.",
                cfg.cooldown_seconds,
            );
        }
    }

    pub fn notify_reconnected(&self, cfg: &NotificationSettings) {
        if cfg.enabled && cfg.on_reconnect {
            self.dispatch(
                "reconnected",
                "Internet Reconnected",
                "Internet connectivity has been restored.",
                cfg.cooldown_seconds,
            );
        }
    }

    pub fn notify_adapter_changed(&self, adapter_name: &str, cfg: &NotificationSettings) {
        if cfg.enabled && cfg.on_adapter_change {
            self.dispatch(
                "adapter_changed",
                "Active Network Adapter Changed",
                &format!("NetPulse is now monitoring: {adapter_name}"),
                cfg.cooldown_seconds,
            );
        }
    }

    pub fn evaluate_low_speed(&self, current_mbps: f64, cfg: &NotificationSettings) {
        if cfg.enabled && cfg.on_low_speed && current_mbps < cfg.low_speed_threshold_mbps {
            self.dispatch(
                "low_speed",
                "Low Download Speed Alert",
                &format!(
                    "Current download speed ({current_mbps:.1} Mbps) dropped below your {:.1} Mbps threshold.",
                    cfg.low_speed_threshold_mbps
                ),
                cfg.cooldown_seconds,
            );
        }
    }

    pub fn evaluate_high_latency(&self, latency_ms: f64, cfg: &NotificationSettings) {
        if cfg.enabled && cfg.on_high_latency && latency_ms > cfg.high_latency_threshold_ms {
            self.dispatch(
                "high_latency",
                "High Network Latency",
                &format!(
                    "Ping latency reached {latency_ms:.0} ms (threshold: {:.0} ms).",
                    cfg.high_latency_threshold_ms
                ),
                cfg.cooldown_seconds,
            );
        }
    }

    pub fn evaluate_unusual_data(&self, today_total_gb: f64, cfg: &NotificationSettings) {
        if cfg.enabled && cfg.on_unusual_data && today_total_gb >= cfg.unusual_data_daily_gb {
            self.dispatch(
                "unusual_usage",
                "Daily Data Threshold Reached",
                &format!(
                    "Today's data usage reached {today_total_gb:.2} GB (limit: {:.1} GB).",
                    cfg.unusual_data_daily_gb
                ),
                3_600,
            );
        }
    }

    fn dispatch(&self, category: &str, title: &str, body: &str, cooldown_secs: u64) {
        let cooldown = Duration::from_secs(cooldown_secs);
        let now = Instant::now();
        // Check the cooldown without arming it first: it is only recorded after a
        // successful toast delivery, so a transient OS notification failure does not
        // suppress every retry for the whole cooldown window.
        let should_send = match self.cooldowns.lock() {
            Ok(map) => map
                .get(category)
                .map(|last| now.duration_since(*last) >= cooldown)
                .unwrap_or(true),
            Err(e) => {
                warn!("Notification cooldown state was poisoned: {e}");
                true
            }
        };

        if !should_send {
            return;
        }

        let delivered = send_os_toast(title, body);
        if delivered {
            if let Ok(mut map) = self.cooldowns.lock() {
                map.insert(category.to_string(), Instant::now());
            }
        }
        let _ = self.db_writer.send(BatchWriteCommand::NotificationRecord {
            timestamp_ms: Utc::now().timestamp_millis(),
            category: category.to_string(),
            title: title.to_string(),
            body: body.to_string(),
            delivered,
        });
    }
}

#[cfg(windows)]
fn send_os_toast(title: &str, body: &str) -> bool {
    use tauri_winrt_notification::{Duration, Sound, Toast};
    match Toast::new(Toast::POWERSHELL_APP_ID)
        .title(title)
        .text1(body)
        .sound(Some(Sound::Default))
        .duration(Duration::Short)
        .show()
    {
        Ok(_) => {
            info!("Windows Toast delivered: {title}");
            true
        }
        Err(e) => {
            warn!("Failed to display Windows Toast notification: {e}");
            false
        }
    }
}

#[cfg(not(windows))]
fn send_os_toast(title: &str, body: &str) -> bool {
    info!("[Notification] {title}: {body}");
    true
}
