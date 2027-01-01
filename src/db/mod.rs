pub mod batch_writer;
pub mod queries;

use crate::error::{NetPulseError, Result};
use chrono::{Duration, Local, Utc};
use rusqlite::{backup::Backup, Connection, OpenFlags};
use std::path::{Path, PathBuf};
use tracing::info;

const MIGRATIONS: &[(i64, &str, &str)] = &[
    (
        1,
        "001_initial_schema",
        include_str!("../../migrations/001_initial_schema.sql"),
    ),
    (
        2,
        "002_analytics_indexes",
        include_str!("../../migrations/002_analytics_indexes.sql"),
    ),
];

#[derive(Debug, Clone)]
pub struct Database {
    path: PathBuf,
}

impl Database {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref().to_path_buf();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let db = Self { path };
        let conn = db.connect()?;
        Self::run_migrations(&conn)?;
        Ok(db)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn connect(&self) -> Result<Connection> {
        let conn = Connection::open_with_flags(
            &self.path,
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_CREATE
                | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "busy_timeout", 5_000i64)?;
        conn.pragma_update(None, "cache_size", -8_192i64)?; // 8 MB page cache cap
        Ok(conn)
    }

    pub fn run_migrations(conn: &Connection) -> Result<()> {
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS schema_migrations (
                version INTEGER PRIMARY KEY,
                name TEXT NOT NULL,
                applied_at TEXT NOT NULL
            );",
        )?;

        for &(version, name, sql) in MIGRATIONS {
            let already_applied: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM schema_migrations WHERE version = ?1)",
                [version],
                |row| row.get(0),
            )?;
            if already_applied {
                continue;
            }
            let tx = conn.unchecked_transaction()?;
            tx.execute_batch(sql)
                .map_err(|e| NetPulseError::Migration {
                    version,
                    message: e.to_string(),
                })?;
            tx.execute(
                "INSERT INTO schema_migrations (version, name, applied_at) VALUES (?1, ?2, ?3)",
                rusqlite::params![version, name, Utc::now().to_rfc3339()],
            )?;
            tx.commit()?;
            info!("Applied SQLite migration {version}: {name}");
        }
        Ok(())
    }

    pub fn schema_version(&self) -> Result<i64> {
        let conn = self.connect()?;
        let v: i64 = conn.query_row(
            "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
            [],
            |row| row.get(0),
        )?;
        Ok(v)
    }

    /// Runs SQLite `PRAGMA integrity_check` and returns Ok(true) if intact.
    pub fn check_integrity(&self) -> Result<bool> {
        let conn = self.connect()?;
        let result: String = conn.query_row("PRAGMA integrity_check;", [], |row| row.get(0))?;
        Ok(result.eq_ignore_ascii_case("ok"))
    }

    /// Online atomic SQLite backup using the SQLite Backup API. Writes to a temporary
    /// sibling file, verifies its integrity, then atomically renames it into place so a
    /// crash or full disk never leaves a half-written backup at the destination path.
    pub fn backup_to(&self, dest: impl AsRef<Path>) -> Result<()> {
        let dest = dest.as_ref();
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = dest.with_extension("sqlite.tmp");
        let _ = std::fs::remove_file(&tmp);
        let src = self.connect()?;
        {
            let mut dst = Connection::open(&tmp)?;
            {
                let backup = Backup::new(&src, &mut dst)?;
                backup.run_to_completion(100, std::time::Duration::from_millis(10), None)?;
            }
            let integrity: String =
                dst.query_row("PRAGMA integrity_check;", [], |row| row.get(0))?;
            if !integrity.eq_ignore_ascii_case("ok") {
                drop(dst);
                let _ = std::fs::remove_file(&tmp);
                return Err(NetPulseError::Validation(format!(
                    "Backup failed integrity check: {integrity}"
                )));
            }
        }
        if dest.exists() {
            std::fs::remove_file(dest)?;
        }
        std::fs::rename(&tmp, dest)?;
        Ok(())
    }

    /// Validates a backup SQLite file before restoring it over the active database.
    /// Checks integrity and required schema tables, then copies via the SQLite Backup
    /// API into the live database inside a single write transaction.
    pub fn restore_from(&self, src_backup: impl AsRef<Path>) -> Result<()> {
        let src_backup = src_backup.as_ref();
        if !src_backup.exists() {
            return Err(NetPulseError::Validation(format!(
                "Backup file does not exist: {}",
                src_backup.display()
            )));
        }
        let check_conn = Connection::open_with_flags(src_backup, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let integrity: String =
            check_conn.query_row("PRAGMA integrity_check;", [], |row| row.get(0))?;
        if !integrity.eq_ignore_ascii_case("ok") {
            return Err(NetPulseError::Validation(format!(
                "Backup failed integrity check: {integrity}"
            )));
        }
        let has_migrations: i64 = check_conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='schema_migrations'",
            [],
            |row| row.get(0),
        )?;
        if has_migrations == 0 {
            return Err(NetPulseError::Validation(
                "Backup is not a NetPulse database (missing schema_migrations)".into(),
            ));
        }

        let mut dst = self.connect()?;
        {
            let backup = Backup::new(&check_conn, &mut dst)?;
            backup.run_to_completion(100, std::time::Duration::from_millis(10), None)?;
        }
        Self::run_migrations(&dst)?;
        Ok(())
    }

    /// Prunes high-frequency raw samples older than `retention_days` while preserving daily rollups
    /// up to 5 years for multi-year reporting.
    pub fn prune_old_records(&self, retention_days: u32) -> Result<usize> {
        let cutoff_ms = (Utc::now() - Duration::days(retention_days as i64)).timestamp_millis();
        let cutoff_date = (Local::now() - Duration::days(retention_days as i64))
            .format("%Y-%m-%d")
            .to_string();

        let conn = self.connect()?;
        let mut total = 0usize;
        total += conn.execute(
            "DELETE FROM traffic_samples WHERE timestamp_ms < ?1",
            [cutoff_ms],
        )?;
        total += conn.execute(
            "DELETE FROM ping_samples WHERE timestamp_ms < ?1",
            [cutoff_ms],
        )?;
        total += conn.execute(
            "DELETE FROM network_events WHERE timestamp_ms < ?1",
            [cutoff_ms],
        )?;
        total += conn.execute(
            "DELETE FROM notification_history WHERE timestamp_ms < ?1",
            [cutoff_ms],
        )?;
        // Keep daily_statistics for at least 730 days so Previous Year reports always work
        if retention_days > 730 {
            total += conn.execute(
                "DELETE FROM daily_statistics WHERE local_date < ?1",
                [cutoff_date],
            )?;
        }
        Ok(total)
    }
}
