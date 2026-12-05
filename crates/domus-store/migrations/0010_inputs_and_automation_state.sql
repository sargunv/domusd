CREATE TABLE IF NOT EXISTS input_overrides (
    key TEXT PRIMARY KEY NOT NULL,
    value_json TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    updated_by TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS automation_state (
    name TEXT PRIMARY KEY NOT NULL,
    enabled INTEGER NOT NULL,
    updated_at TEXT NOT NULL,
    updated_by TEXT NOT NULL
);

-- Remove legacy shadow-mode intent rows so historical event reads stay clean.
DELETE FROM events WHERE event_type = 'shadow_intent';
