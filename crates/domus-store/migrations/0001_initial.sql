CREATE TABLE IF NOT EXISTS events (
    id TEXT PRIMARY KEY NOT NULL,
    trace_id TEXT NOT NULL,
    timestamp TEXT NOT NULL,
    event_type TEXT NOT NULL,
    entity_id TEXT,
    payload_json TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_events_timestamp ON events (timestamp DESC);
CREATE INDEX IF NOT EXISTS idx_events_trace_id ON events (trace_id);
CREATE INDEX IF NOT EXISTS idx_events_entity_id ON events (entity_id, timestamp DESC);

CREATE TABLE IF NOT EXISTS leases (
    id TEXT PRIMARY KEY NOT NULL,
    entity_id TEXT NOT NULL,
    trait_kind TEXT NOT NULL,
    owner TEXT NOT NULL,
    priority TEXT NOT NULL,
    desired_json TEXT NOT NULL,
    reason TEXT NOT NULL,
    acquired_at TEXT NOT NULL,
    expires_at TEXT,
    trace_id TEXT,
    UNIQUE (entity_id, trait_kind, owner)
);

CREATE INDEX IF NOT EXISTS idx_leases_entity ON leases (entity_id);

CREATE TABLE IF NOT EXISTS traces (
    span_id TEXT PRIMARY KEY NOT NULL,
    trace_id TEXT NOT NULL,
    parent_span_id TEXT,
    name TEXT NOT NULL,
    entity_id TEXT,
    started_at TEXT NOT NULL,
    duration_us INTEGER NOT NULL,
    status TEXT NOT NULL,
    attributes_json TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_traces_started ON traces (started_at DESC);
CREATE INDEX IF NOT EXISTS idx_traces_trace_id ON traces (trace_id);
CREATE INDEX IF NOT EXISTS idx_traces_entity ON traces (entity_id, started_at DESC);

CREATE TABLE IF NOT EXISTS metrics (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    entity_id TEXT NOT NULL,
    metric_name TEXT NOT NULL,
    timestamp TEXT NOT NULL,
    value REAL NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_metrics_lookup
    ON metrics (entity_id, metric_name, timestamp DESC);

CREATE TABLE IF NOT EXISTS driver_health (
    driver TEXT PRIMARY KEY NOT NULL,
    status TEXT NOT NULL,
    message TEXT,
    last_seen TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS discovery_inbox (
    driver TEXT NOT NULL,
    external_id TEXT NOT NULL,
    name TEXT NOT NULL,
    manufacturer TEXT,
    model TEXT,
    suggested_traits_json TEXT NOT NULL,
    first_seen TEXT NOT NULL,
    last_seen TEXT NOT NULL,
    PRIMARY KEY (driver, external_id)
);
