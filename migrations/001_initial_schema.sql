-- Migration 001: Initial NetPulse Schema
-- All timestamps stored as RFC3339 UTC strings or Unix epoch milliseconds for unambiguous timezone conversions.

CREATE TABLE IF NOT EXISTS schema_migrations (
    version INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    applied_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS network_interfaces (
    luid INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    description TEXT NOT NULL,
    adapter_type TEXT NOT NULL, -- 'wifi', 'ethernet', 'cellular', 'other'
    mac_address TEXT NOT NULL DEFAULT '',
    ipv4_address TEXT NOT NULL DEFAULT '',
    ipv6_address TEXT NOT NULL DEFAULT '',
    gateway_address TEXT NOT NULL DEFAULT '',
    link_speed_bps INTEGER NOT NULL DEFAULT 0,
    is_active INTEGER NOT NULL DEFAULT 0,
    first_seen_utc TEXT NOT NULL,
    last_seen_utc TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS traffic_samples (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    timestamp_ms INTEGER NOT NULL,
    local_date TEXT NOT NULL,        -- YYYY-MM-DD in local timezone at sample time
    local_hour INTEGER NOT NULL,     -- 0..23 in local timezone
    interface_luid INTEGER NOT NULL,
    download_bps REAL NOT NULL,      -- bytes per second
    upload_bps REAL NOT NULL,        -- bytes per second
    rx_bytes_delta INTEGER NOT NULL, -- bytes received in interval
    tx_bytes_delta INTEGER NOT NULL, -- bytes transmitted in interval
    internet_reachable INTEGER NOT NULL DEFAULT 1,
    FOREIGN KEY (interface_luid) REFERENCES network_interfaces(luid) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS daily_statistics (
    local_date TEXT NOT NULL,        -- YYYY-MM-DD in local timezone
    interface_luid INTEGER NOT NULL,
    rx_bytes INTEGER NOT NULL DEFAULT 0,
    tx_bytes INTEGER NOT NULL DEFAULT 0,
    sample_count INTEGER NOT NULL DEFAULT 0,
    sum_download_bps REAL NOT NULL DEFAULT 0.0,
    sum_upload_bps REAL NOT NULL DEFAULT 0.0,
    max_download_bps REAL NOT NULL DEFAULT 0.0,
    max_upload_bps REAL NOT NULL DEFAULT 0.0,
    avg_latency_ms REAL,
    peak_hour INTEGER,
    updated_at_utc TEXT NOT NULL,
    PRIMARY KEY (local_date, interface_luid)
);

CREATE TABLE IF NOT EXISTS network_events (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    timestamp_ms INTEGER NOT NULL,
    event_type TEXT NOT NULL, -- 'connected', 'disconnected', 'adapter_changed', 'counter_reset', 'sleep_resume', 'high_latency', 'low_speed'
    interface_luid INTEGER,
    severity TEXT NOT NULL DEFAULT 'info', -- 'info', 'warning', 'error'
    message TEXT NOT NULL,
    metadata_json TEXT NOT NULL DEFAULT '{}'
);

CREATE TABLE IF NOT EXISTS ping_samples (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    timestamp_ms INTEGER NOT NULL,
    local_date TEXT NOT NULL,
    target_host TEXT NOT NULL,
    latency_ms REAL,            -- NULL if packet timed out / lost
    packet_lost INTEGER NOT NULL DEFAULT 0,
    ttl INTEGER
);

CREATE TABLE IF NOT EXISTS speed_tests (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    timestamp_ms INTEGER NOT NULL,
    server_name TEXT NOT NULL,
    server_url TEXT NOT NULL,
    method TEXT NOT NULL,
    download_mbps REAL NOT NULL,
    upload_mbps REAL NOT NULL,
    latency_ms REAL NOT NULL,
    jitter_ms REAL NOT NULL,
    bytes_downloaded INTEGER NOT NULL,
    bytes_uploaded INTEGER NOT NULL,
    interface_name TEXT NOT NULL DEFAULT ''
);

CREATE TABLE IF NOT EXISTS application_settings (
    key TEXT PRIMARY KEY,
    value_json TEXT NOT NULL,
    updated_at_utc TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS notification_history (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    timestamp_ms INTEGER NOT NULL,
    category TEXT NOT NULL, -- 'disconnected', 'reconnected', 'low_speed', 'high_latency', 'unusual_usage', 'adapter_changed'
    title TEXT NOT NULL,
    body TEXT NOT NULL,
    delivered INTEGER NOT NULL DEFAULT 1
);
