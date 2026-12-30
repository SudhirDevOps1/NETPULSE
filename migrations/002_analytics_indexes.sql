-- Migration 002: Performance indexes for time-range analytics, live graphs, and retention pruning.

CREATE INDEX IF NOT EXISTS idx_traffic_samples_ts
    ON traffic_samples(timestamp_ms DESC);

CREATE INDEX IF NOT EXISTS idx_traffic_samples_date_hour
    ON traffic_samples(local_date, local_hour);

CREATE INDEX IF NOT EXISTS idx_traffic_samples_luid_ts
    ON traffic_samples(interface_luid, timestamp_ms DESC);

CREATE INDEX IF NOT EXISTS idx_daily_stats_date
    ON daily_statistics(local_date DESC);

CREATE INDEX IF NOT EXISTS idx_ping_samples_ts
    ON ping_samples(timestamp_ms DESC);

CREATE INDEX IF NOT EXISTS idx_ping_samples_date
    ON ping_samples(local_date);

CREATE INDEX IF NOT EXISTS idx_network_events_ts
    ON network_events(timestamp_ms DESC);

CREATE INDEX IF NOT EXISTS idx_notification_history_ts
    ON notification_history(timestamp_ms DESC);

CREATE INDEX IF NOT EXISTS idx_speed_tests_ts
    ON speed_tests(timestamp_ms DESC);
