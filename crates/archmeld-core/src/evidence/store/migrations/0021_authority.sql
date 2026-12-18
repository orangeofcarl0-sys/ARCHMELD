-- 0021: caller identity, access audit and stored execution grants.
--
-- The HTTP API derives the principal from the bearer secret; clients cannot
-- send a principal_id. Older approvals predate identity, so they are recorded
-- as `legacy:<actor>` and only separate by actor string.

CREATE TABLE access_audit (
    sequence       INTEGER PRIMARY KEY AUTOINCREMENT,
    at             INTEGER NOT NULL,
    principal_id   TEXT NOT NULL,
    principal_name TEXT NOT NULL,
    method         TEXT NOT NULL,
    path           TEXT NOT NULL,
    project_id     TEXT,
    status         INTEGER NOT NULL,
    duration_ms    INTEGER NOT NULL
);
CREATE INDEX access_audit_project ON access_audit(project_id, sequence);

CREATE TABLE execution_grants (
    project_id       TEXT NOT NULL,
    grant_id         TEXT NOT NULL,
    kind             TEXT NOT NULL CHECK (kind IN ('scenario','verification')),
    workspace_handle TEXT NOT NULL,
    snapshot_id      TEXT,
    issued_by        TEXT NOT NULL,
    reason           TEXT NOT NULL,
    scope_json       TEXT NOT NULL,
    created_at       INTEGER NOT NULL,
    expires_at       INTEGER,
    revoked_at       INTEGER,
    PRIMARY KEY (project_id, grant_id)
);
CREATE INDEX execution_grants_expiry ON execution_grants(expires_at);

ALTER TABLE approvals ADD COLUMN principal_id TEXT;
UPDATE approvals SET principal_id = 'legacy:' || actor WHERE principal_id IS NULL;
