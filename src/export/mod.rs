use crate::db::queries::{AnalyticsPeriod, PeriodAnalytics};
use crate::db::Database;
use crate::error::Result;
use chrono::Local;
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Serialize)]
struct ReportEnvelope {
    application: &'static str,
    generated_at_local: String,
    report_type: String,
    analytics: PeriodAnalytics,
}

pub fn export_period_csv(
    db: &Database,
    period: AnalyticsPeriod,
    dest_path: impl AsRef<Path>,
) -> Result<PathBuf> {
    let dest = dest_path.as_ref().to_path_buf();
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    let stats = db.query_analytics(period)?;
    let tmp = dest.with_extension("csv.tmp");
    let _ = fs::remove_file(&tmp);
    let mut writer = csv::Writer::from_path(&tmp)?;
    writer.write_record([
        "date",
        "rx_bytes",
        "tx_bytes",
        "total_bytes",
        "avg_download_mbps",
        "avg_upload_mbps",
        "max_download_mbps",
        "max_upload_mbps",
    ])?;

    for row in &stats.daily_breakdown {
        writer.write_record([
            row.local_date.clone(),
            row.rx_bytes.to_string(),
            row.tx_bytes.to_string(),
            row.total_bytes.to_string(),
            format!("{:.3}", (row.avg_download_bps * 8.0) / 1_000_000.0),
            format!("{:.3}", (row.avg_upload_bps * 8.0) / 1_000_000.0),
            format!("{:.3}", (row.max_download_bps * 8.0) / 1_000_000.0),
            format!("{:.3}", (row.max_upload_bps * 8.0) / 1_000_000.0),
        ])?;
    }
    writer.flush()?;
    drop(writer);
    if dest.exists() {
        fs::remove_file(&dest)?;
    }
    fs::rename(&tmp, &dest)?;
    Ok(dest)
}

pub fn export_period_json(
    db: &Database,
    period: AnalyticsPeriod,
    report_label: &str,
    dest_path: impl AsRef<Path>,
) -> Result<PathBuf> {
    let dest = dest_path.as_ref().to_path_buf();
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    let stats = db.query_analytics(period)?;
    let envelope = ReportEnvelope {
        application: concat!("NetPulse ", env!("CARGO_PKG_VERSION")),
        generated_at_local: Local::now().to_rfc3339(),
        report_type: report_label.to_string(),
        analytics: stats,
    };
    let json = serde_json::to_string_pretty(&envelope)?;
    let tmp = dest.with_extension("json.tmp");
    let _ = fs::remove_file(&tmp);
    fs::write(&tmp, json)?;
    if dest.exists() {
        fs::remove_file(&dest)?;
    }
    fs::rename(&tmp, &dest)?;
    Ok(dest)
}
