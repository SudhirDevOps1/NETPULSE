use crate::db::Database;
use crate::monitor::types::{AdapterSnapshot, TrafficSample};
use chrono::Utc;
use rusqlite::params;
use std::time::Duration;
use tokio::sync::mpsc;
use tracing::{debug, error};

/// Commands sent from the 1Hz monitoring engine to the batched SQLite writer.
/// High-frequency samples are buffered in memory and flushed in a single transaction
/// every 5 seconds or 32 items to minimize disk I/O and SSD wear.
#[derive(Debug, Clone)]
pub enum BatchWriteCommand {
    UpsertInterface(AdapterSnapshot),
    TrafficSample(TrafficSample),
    PingSample {
        timestamp_ms: i64,
        local_date: String,
        target_host: String,
        latency_ms: Option<f64>,
        packet_lost: bool,
        ttl: Option<u32>,
    },
    NetworkEvent {
        timestamp_ms: i64,
        event_type: String,
        interface_luid: Option<u64>,
        severity: String,
        message: String,
    },
    NotificationRecord {
        timestamp_ms: i64,
        category: String,
        title: String,
        body: String,
        delivered: bool,
    },
    FlushAndShutdown,
}

#[derive(Clone)]
pub struct BatchWriterHandle {
    tx: mpsc::Sender<BatchWriteCommand>,
}

impl BatchWriterHandle {
    #[allow(clippy::result_large_err)]
    pub fn send(
        &self,
        cmd: BatchWriteCommand,
    ) -> Result<(), mpsc::error::TrySendError<BatchWriteCommand>> {
        self.tx.try_send(cmd)
    }

    pub async fn shutdown(&self) {
        let _ = self.tx.send(BatchWriteCommand::FlushAndShutdown).await;
    }
}

pub fn spawn_batch_writer(db: Database) -> BatchWriterHandle {
    let (tx, mut rx) = mpsc::channel::<BatchWriteCommand>(1_024);

    tokio::task::spawn_blocking(move || {
        let conn = match db.connect() {
            Ok(c) => c,
            Err(e) => {
                error!("Batch writer failed to open SQLite connection: {e}");
                return;
            }
        };

        let mut pending: Vec<BatchWriteCommand> = Vec::with_capacity(64);
        let mut last_flush = std::time::Instant::now();
        let flush_interval = Duration::from_secs(5);

        loop {
            match rx.blocking_recv() {
                Some(BatchWriteCommand::FlushAndShutdown) => {
                    if !pending.is_empty() {
                        flush_batch(&conn, &mut pending);
                    }
                    debug!("Batch writer flushed pending records and exited cleanly");
                    break;
                }
                Some(cmd) => {
                    pending.push(cmd);
                    // Drain any immediately queued items without blocking
                    while pending.len() < 64 {
                        match rx.try_recv() {
                            Ok(BatchWriteCommand::FlushAndShutdown) => {
                                flush_batch(&conn, &mut pending);
                                return;
                            }
                            Ok(next) => pending.push(next),
                            Err(_) => break,
                        }
                    }

                    if pending.len() >= 32 || last_flush.elapsed() >= flush_interval {
                        flush_batch(&conn, &mut pending);
                        last_flush = std::time::Instant::now();
                    }
                }
                None => {
                    if !pending.is_empty() {
                        flush_batch(&conn, &mut pending);
                    }
                    break;
                }
            }
        }
    });

    BatchWriterHandle { tx }
}

fn flush_batch(conn: &rusqlite::Connection, pending: &mut Vec<BatchWriteCommand>) {
    if pending.is_empty() {
        return;
    }
    let tx = match conn.unchecked_transaction() {
        Ok(t) => t,
        Err(e) => {
            error!("Failed to begin SQLite batch transaction: {e}");
            pending.clear();
            return;
        }
    };

    let now_rfc3339 = Utc::now().to_rfc3339();
    for cmd in pending.drain(..) {
        let res = match cmd {
            BatchWriteCommand::UpsertInterface(a) => tx.execute(
                "INSERT INTO network_interfaces
                 (luid, name, description, adapter_type, mac_address, ipv4_address, ipv6_address, gateway_address, link_speed_bps, is_active, first_seen_utc, last_seen_utc)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?11)
                 ON CONFLICT(luid) DO UPDATE SET
                   name = excluded.name,
                   description = excluded.description,
                   adapter_type = excluded.adapter_type,
                   mac_address = excluded.mac_address,
                   ipv4_address = excluded.ipv4_address,
                   ipv6_address = excluded.ipv6_address,
                   gateway_address = excluded.gateway_address,
                   link_speed_bps = excluded.link_speed_bps,
                   is_active = excluded.is_active,
                   last_seen_utc = excluded.last_seen_utc",
                params![
                    a.luid as i64,
                    a.name,
                    a.description,
                    a.kind.as_str(),
                    a.mac_address,
                    a.ipv4_address,
                    a.ipv6_address,
                    a.gateway_address,
                    a.link_speed_bps as i64,
                    if a.is_up { 1 } else { 0 },
                    now_rfc3339,
                ],
            ),
            BatchWriteCommand::TrafficSample(s) => {
                let r1 = tx.execute(
                    "INSERT INTO traffic_samples
                     (timestamp_ms, local_date, local_hour, interface_luid, download_bps, upload_bps, rx_bytes_delta, tx_bytes_delta, internet_reachable)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                    params![
                        s.timestamp_ms,
                        s.local_date,
                        s.local_hour as i64,
                        s.interface_luid as i64,
                        s.download_bps,
                        s.upload_bps,
                        s.rx_bytes_delta as i64,
                        s.tx_bytes_delta as i64,
                        if s.internet_reachable { 1 } else { 0 },
                    ],
                );
                let r2 = tx.execute(
                    "INSERT INTO daily_statistics
                     (local_date, interface_luid, rx_bytes, tx_bytes, sample_count, sum_download_bps, sum_upload_bps, max_download_bps, max_upload_bps, updated_at_utc)
                     VALUES (?1, ?2, ?3, ?4, 1, ?5, ?6, ?5, ?6, ?7)
                     ON CONFLICT(local_date, interface_luid) DO UPDATE SET
                       rx_bytes = daily_statistics.rx_bytes + excluded.rx_bytes,
                       tx_bytes = daily_statistics.tx_bytes + excluded.tx_bytes,
                       sample_count = daily_statistics.sample_count + 1,
                       sum_download_bps = daily_statistics.sum_download_bps + excluded.sum_download_bps,
                       sum_upload_bps = daily_statistics.sum_upload_bps + excluded.sum_upload_bps,
                       max_download_bps = MAX(daily_statistics.max_download_bps, excluded.max_download_bps),
                       max_upload_bps = MAX(daily_statistics.max_upload_bps, excluded.max_upload_bps),
                       updated_at_utc = excluded.updated_at_utc",
                    params![
                        s.local_date,
                        s.interface_luid as i64,
                        s.rx_bytes_delta as i64,
                        s.tx_bytes_delta as i64,
                        s.download_bps,
                        s.upload_bps,
                        now_rfc3339,
                    ],
                );
                r1.and(r2)
            }
            BatchWriteCommand::PingSample {
                timestamp_ms,
                local_date,
                target_host,
                latency_ms,
                packet_lost,
                ttl,
            } => tx.execute(
                "INSERT INTO ping_samples (timestamp_ms, local_date, target_host, latency_ms, packet_lost, ttl)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    timestamp_ms,
                    local_date,
                    target_host,
                    latency_ms,
                    if packet_lost { 1 } else { 0 },
                    ttl.map(|v| v as i64),
                ],
            ),
            BatchWriteCommand::NetworkEvent {
                timestamp_ms,
                event_type,
                interface_luid,
                severity,
                message,
            } => tx.execute(
                "INSERT INTO network_events (timestamp_ms, event_type, interface_luid, severity, message)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    timestamp_ms,
                    event_type,
                    interface_luid.map(|v| v as i64),
                    severity,
                    message,
                ],
            ),
            BatchWriteCommand::NotificationRecord {
                timestamp_ms,
                category,
                title,
                body,
                delivered,
            } => tx.execute(
                "INSERT INTO notification_history (timestamp_ms, category, title, body, delivered)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    timestamp_ms,
                    category,
                    title,
                    body,
                    if delivered { 1 } else { 0 },
                ],
            ),
            BatchWriteCommand::FlushAndShutdown => Ok(0),
        };
        if let Err(e) = res {
            error!("SQLite batch item write error: {e}");
        }
    }

    if let Err(e) = tx.commit() {
        error!("SQLite batch commit failed: {e}");
    }
}
