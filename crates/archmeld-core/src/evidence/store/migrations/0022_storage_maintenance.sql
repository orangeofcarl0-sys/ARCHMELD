-- 0022: storage maintenance retention, access-audit watermark and run audit.
--
-- Retention is opt-in through `archmeld storage prune`; this migration only
-- adds the age indexes and the bookkeeping tables needed to make that command
-- auditable. No existing row is deleted or rewritten.

CREATE TABLE access_audit_retention (
    id              INTEGER PRIMARY KEY CHECK (id = 1),
    oldest_sequence INTEGER NOT NULL CHECK (oldest_sequence >= 0),
    updated_at      INTEGER NOT NULL
);

CREATE TABLE storage_runs (
    run_id        TEXT PRIMARY KEY,
    kind          TEXT NOT NULL CHECK (kind IN ('compact', 'gc', 'prune')),
    project_id    TEXT,
    dry_run       INTEGER NOT NULL CHECK (dry_run IN (0, 1)),
    deleted_count INTEGER NOT NULL CHECK (deleted_count >= 0),
    freed_bytes   INTEGER NOT NULL CHECK (freed_bytes >= 0),
    details_json  TEXT NOT NULL,
    created_at    INTEGER NOT NULL
);
CREATE INDEX storage_runs_created ON storage_runs(created_at);

CREATE INDEX access_audit_at ON access_audit(at, sequence);
CREATE INDEX access_audit_project_at ON access_audit(project_id, at);
CREATE INDEX runtime_runs_project_created ON runtime_runs(project_id, created_at);
CREATE INDEX runtime_runs_project_snapshot ON runtime_runs(project_id, snapshot_id);
CREATE INDEX index_runs_project_created ON index_runs(project_id, created_at);
CREATE INDEX jobs_project_updated ON jobs(project_id, updated_at);
CREATE INDEX idempotency_project_created ON idempotency(project_id, created_at);
CREATE INDEX retention_pins_kind_target ON retention_pins(kind, target);
