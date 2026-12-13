CREATE TABLE managed_session_owners (
    session_id TEXT PRIMARY KEY NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    user_subject TEXT NOT NULL,
    device_id TEXT NOT NULL,
    agent_instance_id TEXT NOT NULL,
    task_id TEXT NOT NULL,
    created_at_ms INTEGER NOT NULL
);

CREATE INDEX managed_session_owners_identity_idx
    ON managed_session_owners(user_subject, device_id, agent_instance_id, task_id);
