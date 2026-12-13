CREATE TABLE sessions (
    id TEXT PRIMARY KEY NOT NULL,
    active_notebook_id TEXT,
    profile TEXT NOT NULL,
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL
);

CREATE TABLE notebooks (
    id TEXT PRIMARY KEY NOT NULL,
    session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    title TEXT NOT NULL,
    profile TEXT NOT NULL,
    current_revision INTEGER NOT NULL CHECK (current_revision >= 1),
    document_json TEXT NOT NULL,
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL
);

CREATE TABLE notebook_cells (
    notebook_id TEXT NOT NULL REFERENCES notebooks(id) ON DELETE CASCADE,
    cell_id TEXT NOT NULL,
    position INTEGER NOT NULL CHECK (position >= 0),
    kind TEXT NOT NULL CHECK (kind IN ('calculation', 'text', 'separator')),
    source TEXT NOT NULL,
    PRIMARY KEY (notebook_id, cell_id),
    UNIQUE (notebook_id, position)
);

CREATE TABLE notebook_revisions (
    notebook_id TEXT NOT NULL REFERENCES notebooks(id) ON DELETE CASCADE,
    revision INTEGER NOT NULL CHECK (revision >= 1),
    document_json TEXT NOT NULL,
    content_hash TEXT NOT NULL,
    created_at_ms INTEGER NOT NULL,
    PRIMARY KEY (notebook_id, revision)
);

CREATE TABLE executions (
    id TEXT PRIMARY KEY NOT NULL,
    notebook_id TEXT NOT NULL REFERENCES notebooks(id) ON DELETE CASCADE,
    revision INTEGER NOT NULL,
    engine_version TEXT NOT NULL,
    catalog_version TEXT NOT NULL,
    profile TEXT NOT NULL,
    result_json TEXT NOT NULL,
    diagnostics_json TEXT NOT NULL,
    created_at_ms INTEGER NOT NULL,
    FOREIGN KEY (notebook_id, revision)
        REFERENCES notebook_revisions(notebook_id, revision)
        ON DELETE CASCADE
);
