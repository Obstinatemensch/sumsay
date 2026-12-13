CREATE INDEX sessions_updated_at_idx ON sessions(updated_at_ms DESC);
CREATE INDEX notebooks_session_updated_idx ON notebooks(session_id, updated_at_ms DESC);
CREATE INDEX notebook_revisions_notebook_created_idx
    ON notebook_revisions(notebook_id, revision DESC);
CREATE INDEX executions_notebook_revision_created_idx
    ON executions(notebook_id, revision DESC, created_at_ms DESC);
