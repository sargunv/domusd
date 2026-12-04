CREATE TABLE IF NOT EXISTS agent_proposals (
    id TEXT PRIMARY KEY NOT NULL,
    path TEXT NOT NULL,
    commit_message TEXT NOT NULL,
    old_content TEXT NOT NULL,
    new_content TEXT NOT NULL,
    base_sha256 TEXT NOT NULL,
    simulation_actions INTEGER NOT NULL DEFAULT 0,
    status TEXT NOT NULL DEFAULT 'pending',
    commit_hash TEXT,
    created_at TEXT NOT NULL,
    resolved_at TEXT
);

CREATE INDEX IF NOT EXISTS idx_agent_proposals_created_at
    ON agent_proposals (created_at DESC);
