use crate::db::Database;
use crate::error::{NetPulseError, Result};
use chrono::{Datelike, Duration, Local, NaiveDate};
use rusqlite::params;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnalyticsPeriod {
    Today,
    Yesterday,
    Last7Days,
    Last30Days,
    CurrentMonth,
    PreviousMonth,
    CurrentYear,
    PreviousYear,
    Custom { start: NaiveDate, end: NaiveDate },
}

impl AnalyticsPeriod {
    /// Resolves exact inclusive local-timezone `(start_date, end_date)` boundaries.
    pub fn resolve_bounds(self, today: NaiveDate) -> Result<(NaiveDate, NaiveDate)> {
        let bounds = match self {
            AnalyticsPeriod::Today => (today, today),
            AnalyticsPeriod::Yesterday => {
                let y = today - Duration::days(1);
                (y, y)
            }
            AnalyticsPeriod::Last7Days => (today - Duration::days(6), today),
            AnalyticsPeriod::Last30Days => (today - Duration::days(29), today),
            AnalyticsPeriod::CurrentMonth => {
                let start = NaiveDate::from_ymd_opt(today.year(), today.month(), 1)
                    .ok_or_else(|| NetPulseError::Validation("Invalid month boundary".into()))?;
                (start, today)
            }
            AnalyticsPeriod::PreviousMonth => {
                let (py, pm) = if today.month() == 1 {
                    (today.year() - 1, 12)
                } else {
                    (today.year(), today.month() - 1)
                };
                let start = NaiveDate::from_ymd_opt(py, pm, 1).ok_or_else(|| {
                    NetPulseError::Validation("Invalid previous month boundary".into())
                })?;
                let next_month_first = NaiveDate::from_ymd_opt(today.year(), today.month(), 1)
                    .ok_or_else(|| {
                        NetPulseError::Validation("Invalid current month boundary".into())
                    })?;
                let end = next_month_first - Duration::days(1);
                (start, end)
            }
            AnalyticsPeriod::CurrentYear => {
                let start = NaiveDate::from_ymd_opt(today.year(), 1, 1)
                    .ok_or_else(|| NetPulseError::Validation("Invalid year boundary".into()))?;
                (start, today)
            }
            AnalyticsPeriod::PreviousYear => {
                let py = today.year() - 1;
                let start = NaiveDate::from_ymd_opt(py, 1, 1).ok_or_else(|| {
                    NetPulseError::Validation("Invalid previous year start boundary".into())
                })?;
                let end = NaiveDate::from_ymd_opt(py, 12, 31).ok_or_else(|| {
                    NetPulseError::Validation("Invalid previous year end boundary".into())
                })?;
                (start, end)
            }
            AnalyticsPeriod::Custom { start, end } => {
                if start > end {
                    return Err(NetPulseError::Validation(
                        "Custom range start date must be on or before end date".into(),
                    ));
                }
                (start, end)
            }
        };
        Ok(bounds)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PeriodAnalytics {
    pub start_date: String,
    pub end_date: String,
    pub rx_bytes: u64,
    pub tx_bytes: u64,
    pub total_bytes: u64,
    pub avg_download_bps: f64,
    pub avg_upload_bps: f64,
    pub max_download_bps: f64,
    pub max_upload_bps: f64,
    pub avg_latency_ms: Option<f64>,
    pub packet_loss_pct: f64,
    pub peak_hour: Option<u32>,
    pub peak_hour_bytes: u64,
    pub daily_breakdown: Vec<DailyRow>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DailyRow {
    pub local_date: String,
    pub rx_bytes: u64,
    pub tx_bytes: u64,
    pub total_bytes: u64,
    pub avg_download_bps: f64,
    pub avg_upload_bps: f64,
    pub max_download_bps: f64,
    pub max_upload_bps: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetworkEventRow {
    pub id: i64,
    pub timestamp_ms: i64,
    pub event_type: String,
    pub severity: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpeedTestRow {
    pub id: i64,
    pub timestamp_ms: i64,
    pub server_name: String,
    pub method: String,
    pub download_mbps: f64,
    pub upload_mbps: f64,
    pub latency_ms: f64,
    pub jitter_ms: f64,
}

impl Database {
    pub fn query_today_totals(&self) -> Result<(u64, u64)> {
        let today = Local::now().format("%Y-%m-%d").to_string();
        let conn = self.connect()?;
        let (rx, tx): (i64, i64) = conn.query_row(
            "SELECT COALESCE(SUM(rx_bytes), 0), COALESCE(SUM(tx_bytes), 0)
             FROM daily_statistics WHERE local_date = ?1",
            [today],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        Ok((rx.max(0) as u64, tx.max(0) as u64))
    }

    pub fn query_analytics(&self, period: AnalyticsPeriod) -> Result<PeriodAnalytics> {
        let today = Local::now().date_naive();
        self.query_analytics_anchored(period, today)
    }

    pub fn query_analytics_anchored(
        &self,
        period: AnalyticsPeriod,
        anchor_today: NaiveDate,
    ) -> Result<PeriodAnalytics> {
        let (start, end) = period.resolve_bounds(anchor_today)?;
        let start_s = start.format("%Y-%m-%d").to_string();
        let end_s = end.format("%Y-%m-%d").to_string();

        let conn = self.connect()?;

        let (rx_bytes, tx_bytes, sample_count, sum_dl, sum_ul, max_dl, max_ul): (
            i64,
            i64,
            i64,
            f64,
            f64,
            f64,
            f64,
        ) = conn.query_row(
            "SELECT
                COALESCE(SUM(rx_bytes), 0),
                COALESCE(SUM(tx_bytes), 0),
                COALESCE(SUM(sample_count), 0),
                COALESCE(SUM(sum_download_bps), 0.0),
                COALESCE(SUM(sum_upload_bps), 0.0),
                COALESCE(MAX(max_download_bps), 0.0),
                COALESCE(MAX(max_upload_bps), 0.0)
             FROM daily_statistics
             WHERE local_date BETWEEN ?1 AND ?2",
            params![&start_s, &end_s],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                ))
            },
        )?;

        let (avg_latency_ms, total_pings, lost_pings): (Option<f64>, i64, i64) = conn.query_row(
            "SELECT
                AVG(CASE WHEN packet_lost = 0 THEN latency_ms END),
                COUNT(*),
                COALESCE(SUM(packet_lost), 0)
             FROM ping_samples
             WHERE local_date BETWEEN ?1 AND ?2",
            params![&start_s, &end_s],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;

        let packet_loss_pct = if total_pings > 0 {
            (lost_pings as f64 / total_pings as f64) * 100.0
        } else {
            0.0
        };

        // Peak usage hour across the requested window
        let peak_row: Option<(i64, i64)> = conn
            .query_row(
                "SELECT local_hour, SUM(rx_bytes_delta + tx_bytes_delta) AS total_b
                 FROM traffic_samples
                 WHERE local_date BETWEEN ?1 AND ?2
                 GROUP BY local_hour
                 ORDER BY total_b DESC
                 LIMIT 1",
                params![&start_s, &end_s],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .ok();

        let (peak_hour, peak_hour_bytes) = match peak_row {
            Some((h, b)) => (Some(h.clamp(0, 23) as u32), b.max(0) as u64),
            None => (None, 0),
        };

        let mut stmt = conn.prepare(
            "SELECT
                local_date,
                COALESCE(SUM(rx_bytes), 0),
                COALESCE(SUM(tx_bytes), 0),
                COALESCE(SUM(sample_count), 0),
                COALESCE(SUM(sum_download_bps), 0.0),
                COALESCE(SUM(sum_upload_bps), 0.0),
                COALESCE(MAX(max_download_bps), 0.0),
                COALESCE(MAX(max_upload_bps), 0.0)
             FROM daily_statistics
             WHERE local_date BETWEEN ?1 AND ?2
             GROUP BY local_date
             ORDER BY local_date ASC",
        )?;

        let daily_breakdown = stmt
            .query_map(params![&start_s, &end_s], |r| {
                let d: String = r.get(0)?;
                let rx: i64 = r.get(1)?;
                let tx: i64 = r.get(2)?;
                let cnt: i64 = r.get(3)?;
                let s_dl: f64 = r.get(4)?;
                let s_ul: f64 = r.get(5)?;
                let m_dl: f64 = r.get(6)?;
                let m_ul: f64 = r.get(7)?;
                let denom = cnt.max(1) as f64;
                Ok(DailyRow {
                    local_date: d,
                    rx_bytes: rx.max(0) as u64,
                    tx_bytes: tx.max(0) as u64,
                    total_bytes: (rx.max(0) + tx.max(0)) as u64,
                    avg_download_bps: s_dl / denom,
                    avg_upload_bps: s_ul / denom,
                    max_download_bps: m_dl,
                    max_upload_bps: m_ul,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;

        let rx_u = rx_bytes.max(0) as u64;
        let tx_u = tx_bytes.max(0) as u64;
        let denom = sample_count.max(1) as f64;

        Ok(PeriodAnalytics {
            start_date: start_s,
            end_date: end_s,
            rx_bytes: rx_u,
            tx_bytes: tx_u,
            total_bytes: rx_u.saturating_add(tx_u),
            avg_download_bps: if sample_count > 0 {
                sum_dl / denom
            } else {
                0.0
            },
            avg_upload_bps: if sample_count > 0 {
                sum_ul / denom
            } else {
                0.0
            },
            max_download_bps: max_dl,
            max_upload_bps: max_ul,
            avg_latency_ms,
            packet_loss_pct,
            peak_hour,
            peak_hour_bytes,
            daily_breakdown,
        })
    }

    pub fn query_recent_events(&self, limit: usize) -> Result<Vec<NetworkEventRow>> {
        let conn = self.connect()?;
        let mut stmt = conn.prepare(
            "SELECT id, timestamp_ms, event_type, severity, message
             FROM network_events
             ORDER BY timestamp_ms DESC
             LIMIT ?1",
        )?;
        let rows = stmt
            .query_map([limit as i64], |r| {
                Ok(NetworkEventRow {
                    id: r.get(0)?,
                    timestamp_ms: r.get(1)?,
                    event_type: r.get(2)?,
                    severity: r.get(3)?,
                    message: r.get(4)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn insert_speed_test(&self, row: &crate::speedtest::SpeedTestResult) -> Result<()> {
        let conn = self.connect()?;
        conn.execute(
            "INSERT INTO speed_tests
             (timestamp_ms, server_name, server_url, method, download_mbps, upload_mbps, latency_ms, jitter_ms, bytes_downloaded, bytes_uploaded, interface_name)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                row.timestamp_ms,
                row.server_name,
                row.server_url,
                row.method,
                row.download_mbps,
                row.upload_mbps,
                row.latency_ms,
                row.jitter_ms,
                row.bytes_downloaded as i64,
                row.bytes_uploaded as i64,
                row.interface_name,
            ],
        )?;
        Ok(())
    }

    pub fn query_speed_tests(&self, limit: usize) -> Result<Vec<SpeedTestRow>> {
        let conn = self.connect()?;
        let mut stmt = conn.prepare(
            "SELECT id, timestamp_ms, server_name, method, download_mbps, upload_mbps, latency_ms, jitter_ms
             FROM speed_tests
             ORDER BY timestamp_ms DESC
             LIMIT ?1",
        )?;
        let rows = stmt
            .query_map([limit as i64], |r| {
                Ok(SpeedTestRow {
                    id: r.get(0)?,
                    timestamp_ms: r.get(1)?,
                    server_name: r.get(2)?,
                    method: r.get(3)?,
                    download_mbps: r.get(4)?,
                    upload_mbps: r.get(5)?,
                    latency_ms: r.get(6)?,
                    jitter_ms: r.get(7)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }
}
