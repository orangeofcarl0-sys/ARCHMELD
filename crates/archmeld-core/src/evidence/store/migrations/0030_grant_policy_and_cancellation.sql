-- 0030: execution grant lifetime policy metadata, grant-to-run binding and
-- persistent cancellation requests. Existing rows keep legacy expiry semantics.

ALTER TABLE execution_grants ADD COLUMN expires_source TEXT NOT NULL DEFAULT 'legacy';
ALTER TABLE execution_grants ADD COLUMN policy_exception TEXT;
ALTER TABLE execution_grants ADD COLUMN renewed_from TEXT;

ALTER TABLE scenario_runs ADD COLUMN grant_id TEXT;
ALTER TABLE scenario_runs ADD COLUMN state TEXT NOT NULL DEFAULT 'completed';
ALTER TABLE scenario_runs ADD COLUMN cancel_requested_at INTEGER;

ALTER TABLE verification_runs ADD COLUMN grant_id TEXT;
ALTER TABLE verification_runs ADD COLUMN cancel_requested_at INTEGER;

CREATE INDEX IF NOT EXISTS scenario_runs_grant ON scenario_runs(project_id, grant_id);
CREATE INDEX IF NOT EXISTS verification_runs_grant ON verification_runs(project_id, grant_id);
