CREATE TABLE IF NOT EXISTS virtual_entity_state (
    entity_id TEXT NOT NULL,
    trait_kind TEXT NOT NULL,
    value_json TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    PRIMARY KEY (entity_id, trait_kind)
);

DROP TABLE IF EXISTS input_overrides;
DELETE FROM events WHERE event_type = 'input_changed';
