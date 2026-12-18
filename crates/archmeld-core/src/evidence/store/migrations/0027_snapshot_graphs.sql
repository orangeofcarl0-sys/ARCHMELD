-- Content-addressed snapshot graph segments: a snapshot's base graph lives in
-- gzip JSON chunks in the CAS (deduplicated by chunk digest); later imports
-- and runtime traces store only delta rows in the ordinary tables.
CREATE TABLE IF NOT EXISTS snapshot_graphs (
    project_id               TEXT NOT NULL,
    snapshot_id              TEXT NOT NULL,
    manifest_digest          TEXT NOT NULL,
    entity_count             INTEGER NOT NULL CHECK (entity_count >= 0),
    relation_count           INTEGER NOT NULL CHECK (relation_count >= 0),
    evidence_count           INTEGER NOT NULL CHECK (evidence_count >= 0),
    diagnostic_count         INTEGER NOT NULL CHECK (diagnostic_count >= 0),
    relation_evidence_count  INTEGER NOT NULL CHECK (relation_evidence_count >= 0),
    backend_mapping_count    INTEGER NOT NULL CHECK (backend_mapping_count >= 0),
    created_at               INTEGER NOT NULL,
    PRIMARY KEY (project_id, snapshot_id),
    FOREIGN KEY (project_id, snapshot_id) REFERENCES snapshots(project_id, snapshot_id)
);
