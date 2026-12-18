-- Artifact lifecycle registry: working copies and policy configuration.
-- Legacy rows keep their original formats; new writers opt into manifest
-- formats through the format columns added below.
CREATE TABLE IF NOT EXISTS working_copies (
    working_id TEXT PRIMARY KEY,
    kind        TEXT NOT NULL,
    project_id  TEXT,
    owner_type  TEXT NOT NULL,
    owner_id    TEXT NOT NULL,
    path        TEXT NOT NULL,
    state       TEXT NOT NULL CHECK (state IN ('active', 'retained', 'orphaned', 'released')),
    bytes       INTEGER NOT NULL DEFAULT 0 CHECK (bytes >= 0),
    created_at  INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL,
    expires_at  INTEGER,
    reason      TEXT
);
CREATE INDEX IF NOT EXISTS working_copies_state_expiry ON working_copies(state, expires_at);
CREATE INDEX IF NOT EXISTS working_copies_project_state ON working_copies(project_id, state);

CREATE TABLE IF NOT EXISTS storage_policy (
    scope      TEXT NOT NULL,
    key        TEXT NOT NULL,
    value_json TEXT NOT NULL,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (scope, key)
);

ALTER TABLE artifacts ADD COLUMN artifact_kind TEXT;
ALTER TABLE snapshots ADD COLUMN payload_format TEXT NOT NULL DEFAULT 'legacy-v1';
ALTER TABLE runtime_runs ADD COLUMN artifact_format TEXT NOT NULL DEFAULT 'legacy-v1';

-- Allow lifecycle maintenance runs in the existing storage audit table.
CREATE TABLE storage_runs_new (
    run_id        TEXT PRIMARY KEY,
    kind          TEXT NOT NULL CHECK (kind IN ('compact', 'gc', 'prune', 'maintain')),
    project_id    TEXT,
    dry_run       INTEGER NOT NULL CHECK (dry_run IN (0, 1)),
    deleted_count INTEGER NOT NULL CHECK (deleted_count >= 0),
    freed_bytes   INTEGER NOT NULL CHECK (freed_bytes >= 0),
    details_json  TEXT NOT NULL,
    created_at    INTEGER NOT NULL
);
INSERT INTO storage_runs_new
    (run_id, kind, project_id, dry_run, deleted_count, freed_bytes, details_json, created_at)
SELECT run_id, kind, project_id, dry_run, deleted_count, freed_bytes, details_json, created_at
FROM storage_runs;
DROP TABLE storage_runs;
ALTER TABLE storage_runs_new RENAME TO storage_runs;
CREATE INDEX storage_runs_created ON storage_runs(created_at);
