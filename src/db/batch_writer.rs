use crate::db::Database;
use crate::monitor::types::{AdapterSnapshot, TrafficSample};
use chrono::Utc;
use rusqlite::params;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, Notify};
use tracing::{debug, error, warn};

/// Maximum buffered commands before the writer starts shedding the oldest pending
/// samples (disk/database stall protection). Generous enough for normal 1 Hz operation.
const MAX_PENDING: usize = 4_096;
/// Flush when this many items are queued, or when the idle interval elapses.
const BATCH_LIMIT: usize = 32;
const FLUSH_INTERVAL: Duration = Duration::from_secs(5);

/// Commands sent from the 1Hz monitoring engine to the batched SQLite writer.
/// High-frequency samples are buffered in memory and flushed in a single transaction
/// every 5 seconds, every 32 items, or immediately on graceful shutdown.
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
    done: Arc<Notify>,
}

impl BatchWriterHandle {
    #[allow(clippy::result_large_err)]
    pub fn send(
        &self,
        cmd: BatchWriteCommand,
    ) -> Result<(), mpsc::error::TrySendError<BatchWriteCommand>> {
        self.tx.try_send(cmd)
    }

    /// Sends a command, waiting for queue capacity instead of silently dropping it.
    /// Used by the monitor loop so graceful shutdown can never lose closed commands.
    pub async fn send_wait(&self, cmd: BatchWriteCommand) {
        if let Err(e) = self.tx.send(cmd).await {
            error!("Batch writer queue closed; dropped command: {e}");
        }
    }

    /// Requests a final drain + flush and waits until the writer task has completely
    /// finished so the process never exits before pending SQLite records hit disk.
    pub async fn shutdown(&self) {
        let _ = self.tx.send(BatchWriteCommand::FlushAndShutdown).await;
        self.done.notified().await;
    }
}

pub fn spawn_batch_writer(db: Database) -> BatchWriterHandle {
    let (tx, mut rx) = mpsc::channel::<BatchWriteCommand>(4_096);
    let done = Arc::new(Notify::new());
    let done_task = Arc::clone(&done);

    tokio::spawn(async move {
        let conn = match tokio::task::spawn_blocking(move || db.connect()).await {
            Ok(Ok(c)) => Some(Arc::new(Mutex::new(c))),
            Ok(Err(e)) => {
                error!("Batch writer failed to open SQLite connection: {e}");
                None
            }
            Err(e) => {
                error!("Batch writer connection task failed: {e}");
                None
            }
        };

        let Some(conn) = conn else {
            done_task.notify_one();
            return;
        };

        let mut pending: Vec<BatchWriteCommand> = Vec::with_capacity(BATCH_LIMIT + 16);
        let mut last_flush = Instant::now();
        let mut shutting_down = false;

        loop {
            let wait = FLUSH_INTERVAL.saturating_sub(last_flush.elapsed());
            let sleep = tokio::time::sleep(wait);
            tokio::pin!(sleep);

            let next = if shutting_down {
                // Drain everything still in the channel before the final flush.
                match rx.try_recv() {
                    Ok(cmd) => Some(cmd),
                    Err(_) => None,
                }
            } else {
                tokio::select! {
                    msg = rx.recv() => msg,
                    _ = &mut sleep => {
                        if !pending.is_empty() {
                            flush_pending(&conn, &mut pending).await;
                            last_flush = Instant::now();
                        } else {
                            last_flush = Instant::now();
                        }
                        continue;
                    }
                }
            };

            match next {
                Some(BatchWriteCommand::FlushAndShutdown) => {
                    shutting_down = true;
                    // Keep draining to catch anything queued right before shutdown.
                    while let Ok(cmd) = rx.try_recv() {
                        if !matches!(cmd, BatchWriteCommand::FlushAndShutdown) {
                            push_pending(&mut pending, cmd);
                        }
                    }
                }
                Some(cmd) => {
                    if shutting_down {
                        push_pending(&mut pending, cmd);
                        continue;
                    }
                    push_pending(&mut pending, cmd);
                    while pending.len() < BATCH_LIMIT {
                        match rx.try_recv() {
                            Ok(BatchWriteCommand::FlushAndShutdown) => {
                                shutting_down = true;
                                break;
                            }
                            Ok(other) => push_pending(&mut pending, other),
                            Err(_) => break,
                        }
                    }
                    if pending.len() >= BATCH_LIMIT {
                        flush_pending(&conn, &mut pending).await;
                        last_flush = Instant::now();
                    }
                }
                None => {
                    if !pending.is_empty() {
                        flush_pending(&conn, &mut pending).await;
                    }
                    debug!("Batch writer channel closed; flushed pending records and exited");
                    break;
                }
            }

            if shutting_down && rx.is_empty() {
                if !pending.is_empty() {
                    flush_pending(&conn, &mut pending).await;
                }
                debug!("Batch writer flushed pending records and exited cleanly");
                break;
            }
            if shutting_down {
                // Give in-flight shutdown senders a moment to enqueue their last command,
                // then continue the loop until the channel is observed empty.
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }
        done_task.notify_one();
    });

    BatchWriterHandle { tx, done }
}

fn push_pending(pending: &mut Vec<BatchWriteCommand>, cmd: BatchWriteCommand) {
    if pending.len() >= MAX_PENDING {
        // Prefer keeping fresh measurements over stale queued data while the disk is stuck.
        warn!("Batch writer buffer full; shedding oldest pending write command");
        pending.remove(0);
    }
    pending.push(cmd);
}

async fn flush_pending(
    conn: &Arc<Mutex<rusqlite::Connection>>,
    pending: &mut Vec<BatchWriteCommand>,
) {
    if pending.is_empty() {
        return;
    }
    let batch = std::mem::take(pending);
    let conn = Arc::clone(conn);
    let result = tokio::task::spawn_blocking(move || {
        let batch_len = batch.len();
        match conn.lock() {
            Ok(conn) => {
                flush_batch(&conn, batch);
                batch_len
            }
            Err(e) => {
                error!("SQLite connection mutex poisoned: {e}");
                0
            }
        }
    })
    .await;
    if let Err(e) = result {
        error!("SQLite batch flush task failed: {e}");
    }
}

/// Writes one batch inside a single transaction. Individual statement failures are
/// logged and skipped; transaction begin/commit failures are surfaced via logs and
/// leave the database consistent thanks to SQLite's rollback semantics.
fn flush_batch(conn: &rusqlite::Connection, batch: Vec<BatchWriteCommand>) -> bool {
    if batch.is_empty() {
        return true;
    }
    let tx = match conn.unchecked_transaction() {
        Ok(t) => t,
        Err(e) => {
            error!("Failed to begin SQLite batch transaction: {e}");
            return false;
        }
    };

    let now_rfc3339 = Utc::now().to_rfc3339();
    for cmd in batch {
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

    match tx.commit() {
        Ok(_) => true,
        Err(e) => {
            error!("SQLite batch commit failed; batch rolled back: {e}");
            false
        }
    }
}
