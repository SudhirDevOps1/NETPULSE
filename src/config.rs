use crate::error::{NetPulseError, Result};
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpeedUnit {
    Mbps,
    MBps,
    Kbps,
    Auto,
}

impl SpeedUnit {
    pub fn format_bytes_per_sec(self, bytes_per_sec: f64) -> (String, &'static str) {
        let bps = bytes_per_sec.max(0.0);
        match self {
            SpeedUnit::Mbps => (format!("{:.1}", (bps * 8.0) / 1_000_000.0), "Mbps"),
            SpeedUnit::MBps => (format!("{:.2}", bps / 1_000_000.0), "MB/s"),
            SpeedUnit::Kbps => (format!("{:.0}", (bps * 8.0) / 1_000.0), "Kbps"),
            SpeedUnit::Auto => {
                let bits = bps * 8.0;
                if bits >= 1_000_000_000.0 {
                    (format!("{:.2}", bits / 1_000_000_000.0), "Gbps")
                } else if bits >= 1_000_000.0 {
                    (format!("{:.1}", bits / 1_000_000.0), "Mbps")
                } else if bits >= 1_000.0 {
                    (format!("{:.0}", bits / 1_000.0), "Kbps")
                } else {
                    (format!("{:.0}", bits), "bps")
                }
            }
        }
    }

    pub fn from_index(idx: i32) -> Self {
        match idx {
            0 => SpeedUnit::Mbps,
            1 => SpeedUnit::MBps,
            2 => SpeedUnit::Kbps,
            _ => SpeedUnit::Auto,
        }
    }

    pub fn to_index(self) -> i32 {
        match self {
            SpeedUnit::Mbps => 0,
            SpeedUnit::MBps => 1,
            SpeedUnit::Kbps => 2,
            SpeedUnit::Auto => 3,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WidgetMode {
    Compact,
    Expanded,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WidgetSizePreset {
    Small,
    Medium,
    Large,
}

impl WidgetSizePreset {
    pub fn dimensions(self, mode: WidgetMode) -> (u32, u32) {
        match (self, mode) {
            (WidgetSizePreset::Small, WidgetMode::Compact) => (220, 68),
            (WidgetSizePreset::Medium, WidgetMode::Compact) => (264, 78),
            (WidgetSizePreset::Large, WidgetMode::Compact) => (310, 92),
            (WidgetSizePreset::Small, WidgetMode::Expanded) => (260, 168),
            (WidgetSizePreset::Medium, WidgetMode::Expanded) => (312, 196),
            (WidgetSizePreset::Large, WidgetMode::Expanded) => (368, 228),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WidgetSettings {
    pub enabled: bool,
    pub always_on_top: bool,
    pub mode: WidgetMode,
    pub size_preset: WidgetSizePreset,
    pub opacity: f32, // 0.35 ..= 1.0 (matches settings UI slider)
    pub locked: bool,
    pub click_through: bool,
    pub pos_x: i32,
    pub pos_y: i32,
    pub monitor_index: usize,
    pub toggle_shortcut: String,
}

impl Default for WidgetSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            always_on_top: true,
            mode: WidgetMode::Compact,
            size_preset: WidgetSizePreset::Medium,
            opacity: 0.92,
            locked: false,
            click_through: false,
            pos_x: 48,
            pos_y: 48,
            monitor_index: 0,
            toggle_shortcut: "Ctrl+Shift+N".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct NotificationSettings {
    pub enabled: bool,
    pub on_disconnect: bool,
    pub on_reconnect: bool,
    pub on_low_speed: bool,
    pub low_speed_threshold_mbps: f64,
    pub on_high_latency: bool,
    pub high_latency_threshold_ms: f64,
    pub on_unusual_data: bool,
    pub unusual_data_daily_gb: f64,
    pub on_adapter_change: bool,
    pub cooldown_seconds: u64,
}

impl Default for NotificationSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            on_disconnect: true,
            on_reconnect: true,
            on_low_speed: false,
            low_speed_threshold_mbps: 5.0,
            on_high_latency: true,
            high_latency_threshold_ms: 150.0,
            on_unusual_data: true,
            unusual_data_daily_gb: 25.0,
            on_adapter_change: true,
            cooldown_seconds: 120,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AppSettings {
    pub theme: String,        // "navy_dark", "daylight_light"
    pub accent_color: String, // "neon_blue", "electric_purple", "emerald"
    pub speed_unit: SpeedUnit,
    pub sampling_interval_ms: u64, // 500..=5000
    pub ping_interval_secs: u64,   // 5..=300
    pub ping_target: String,
    pub start_with_windows: bool,
    pub start_minimized_to_tray: bool,
    pub minimize_to_tray_on_close: bool,
    pub retention_days: u32, // 7..=3650
    pub preferred_adapter_luid: Option<u64>,
    pub default_export_dir: String,
    pub widget: WidgetSettings,
    pub notifications: NotificationSettings,
}

impl Default for AppSettings {
    fn default() -> Self {
        let export_dir = directories::UserDirs::new()
            .and_then(|u| u.document_dir().map(|d| d.join("NetPulse Exports")))
            .unwrap_or_else(|| PathBuf::from("exports"));

        Self {
            theme: "navy_dark".to_string(),
            accent_color: "neon_blue".to_string(),
            speed_unit: SpeedUnit::Mbps,
            sampling_interval_ms: 1000,
            ping_interval_secs: 10,
            ping_target: "1.1.1.1".to_string(),
            start_with_windows: false,
            start_minimized_to_tray: false,
            minimize_to_tray_on_close: true,
            retention_days: 365,
            preferred_adapter_luid: None,
            default_export_dir: export_dir.to_string_lossy().into_owned(),
            widget: WidgetSettings::default(),
            notifications: NotificationSettings::default(),
        }
    }
}

impl AppSettings {
    pub fn validate(&self) -> Result<()> {
        if !(500..=5000).contains(&self.sampling_interval_ms) {
            return Err(NetPulseError::Validation(
                "sampling_interval_ms must be between 500 and 5000 ms".into(),
            ));
        }
        if !(5..=300).contains(&self.ping_interval_secs) {
            return Err(NetPulseError::Validation(
                "ping_interval_secs must be between 5 and 300 seconds".into(),
            ));
        }
        if !(0.35..=1.0).contains(&self.widget.opacity) {
            return Err(NetPulseError::Validation(
                "widget.opacity must be between 0.35 and 1.00".into(),
            ));
        }
        if !(7..=3650).contains(&self.retention_days) {
            return Err(NetPulseError::Validation(
                "retention_days must be between 7 and 3650 days".into(),
            ));
        }
        if self.ping_target.trim().is_empty() || self.ping_target.len() > 253 {
            return Err(NetPulseError::Validation(
                "ping_target must be a valid hostname or IP address".into(),
            ));
        }
        Ok(())
    }

    pub fn data_dir() -> Result<PathBuf> {
        let proj = ProjectDirs::from("io", "NetPulse", "NetPulse").ok_or_else(|| {
            NetPulseError::Validation("Could not determine OS application data directory".into())
        })?;
        let dir = proj.data_local_dir().to_path_buf();
        fs::create_dir_all(&dir)?;
        Ok(dir)
    }

    pub fn load_from_path(path: &Path) -> Result<Self> {
        if !path.exists() {
            let defaults = Self::default();
            defaults.save_to_path(path)?;
            return Ok(defaults);
        }
        let raw = fs::read_to_string(path)?;
        let loaded = match serde_json::from_str::<Self>(&raw) {
            Ok(parsed) => match parsed.validate() {
                Ok(()) => Ok(parsed),
                Err(e) => Err(e.to_string()),
            },
            Err(e) => Err(e.to_string()),
        };
        match loaded {
            Ok(parsed) => Ok(parsed),
            Err(e) => {
                // Never brick startup on a corrupt or outdated settings file: keep the
                // damaged file for inspection and fall back to validated defaults.
                let stamp = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                let backup = path.with_extension(format!("json.corrupt-{stamp}"));
                let _ = fs::rename(path, &backup);
                tracing::warn!(
                    "Settings file was invalid ({e}); backed up to {} and restored defaults",
                    backup.display()
                );
                let defaults = Self::default();
                defaults.save_to_path(path)?;
                Ok(defaults)
            }
        }
    }

    pub fn save_to_path(&self, path: &Path) -> Result<()> {
        self.validate()?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension("json.tmp");
        let serialized = serde_json::to_string_pretty(self)?;
        fs::write(&tmp, serialized)?;
        fs::rename(&tmp, path)?;
        Ok(())
    }
}

pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    const TB: f64 = GB * 1024.0;
    let b = bytes as f64;
    if b >= TB {
        format!("{:.2} TB", b / TB)
    } else if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.1} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}
