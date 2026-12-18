-- Segment-backed snapshots keep their base graph in CAS, so later imports and
-- runtime traces write only delta rows into the relational overlay tables.
-- Those overlay rows may reference entities/evidence that live in the segment
-- rather than in the relational parent table, so the graph child tables drop
-- their FK clauses. Triggers keep the exact FK check for legacy snapshots
-- that have no snapshot_graphs row. Import/runtime validation checks references
-- for segment snapshots before any row is written (and the snapshot delete
-- path removes base and overlay together).
CREATE TABLE relations_new (
    project_id     TEXT NOT NULL,
    snapshot_id    TEXT NOT NULL,
    relation_id    TEXT NOT NULL,
    config_digest  TEXT NOT NULL,
    source_id      TEXT NOT NULL,
    target_id      TEXT NOT NULL,
    kind           TEXT NOT NULL,
    basis          TEXT NOT NULL,
    resolution     TEXT NOT NULL,
    payload_json   TEXT NOT NULL,
    call_site_line INTEGER,
    producer_resolution TEXT,
    occurrence_count INTEGER NOT NULL DEFAULT 1,
    PRIMARY KEY (project_id, snapshot_id, relation_id)
);
INSERT INTO relations_new
    (project_id, snapshot_id, relation_id, config_digest, source_id, target_id, kind, basis,
     resolution, payload_json, call_site_line, producer_resolution, occurrence_count)
SELECT project_id, snapshot_id, relation_id, config_digest, source_id, target_id, kind, basis,
       resolution, payload_json, call_site_line, producer_resolution, occurrence_count
FROM relations;
DROP TABLE relations;
ALTER TABLE relations_new RENAME TO relations;
CREATE INDEX relations_by_source ON relations(project_id, snapshot_id, source_id);
CREATE INDEX relations_by_target ON relations(project_id, snapshot_id, target_id);

CREATE TABLE relation_evidence_new (
    project_id  TEXT NOT NULL,
    snapshot_id TEXT NOT NULL,
    relation_id TEXT NOT NULL,
    evidence_id TEXT NOT NULL,
    PRIMARY KEY (project_id, snapshot_id, relation_id, evidence_id)
);
INSERT INTO relation_evidence_new (project_id, snapshot_id, relation_id, evidence_id)
SELECT project_id, snapshot_id, relation_id, evidence_id FROM relation_evidence;
DROP TABLE relation_evidence;
ALTER TABLE relation_evidence_new RENAME TO relation_evidence;

CREATE TABLE backend_mappings_new (
    project_id  TEXT NOT NULL,
    snapshot_id TEXT NOT NULL,
    adapter_id  TEXT NOT NULL,
    run_id      TEXT NOT NULL,
    backend_id  TEXT NOT NULL,
    entity_id   TEXT NOT NULL,
    PRIMARY KEY (project_id, snapshot_id, adapter_id, run_id, backend_id)
);
INSERT INTO backend_mappings_new
    (project_id, snapshot_id, adapter_id, run_id, backend_id, entity_id)
SELECT project_id, snapshot_id, adapter_id, run_id, backend_id, entity_id FROM backend_mappings;
DROP TABLE backend_mappings;
ALTER TABLE backend_mappings_new RENAME TO backend_mappings;

CREATE TRIGGER relations_entity_guard
BEFORE INSERT ON relations
WHEN NOT EXISTS (
    SELECT 1 FROM snapshot_graphs
    WHERE project_id=NEW.project_id AND snapshot_id=NEW.snapshot_id
)
BEGIN
    SELECT RAISE(ABORT, 'FOREIGN KEY constraint failed')
    WHERE NOT EXISTS (
        SELECT 1 FROM entities
        WHERE project_id=NEW.project_id AND snapshot_id=NEW.snapshot_id
          AND entity_id=NEW.source_id
    ) OR NOT EXISTS (
        SELECT 1 FROM entities
        WHERE project_id=NEW.project_id AND snapshot_id=NEW.snapshot_id
          AND entity_id=NEW.target_id
    );
END;

CREATE TRIGGER relation_evidence_guard
BEFORE INSERT ON relation_evidence
WHEN NOT EXISTS (
    SELECT 1 FROM snapshot_graphs
    WHERE project_id=NEW.project_id AND snapshot_id=NEW.snapshot_id
)
BEGIN
    SELECT RAISE(ABORT, 'FOREIGN KEY constraint failed')
    WHERE NOT EXISTS (
        SELECT 1 FROM relations
        WHERE project_id=NEW.project_id AND snapshot_id=NEW.snapshot_id
          AND relation_id=NEW.relation_id
    ) OR NOT EXISTS (
        SELECT 1 FROM evidence
        WHERE project_id=NEW.project_id AND snapshot_id=NEW.snapshot_id
          AND evidence_id=NEW.evidence_id
    );
END;

CREATE TRIGGER backend_mappings_entity_guard
BEFORE INSERT ON backend_mappings
WHEN NOT EXISTS (
    SELECT 1 FROM snapshot_graphs
    WHERE project_id=NEW.project_id AND snapshot_id=NEW.snapshot_id
)
BEGIN
    SELECT RAISE(ABORT, 'FOREIGN KEY constraint failed')
    WHERE NOT EXISTS (
        SELECT 1 FROM entities
        WHERE project_id=NEW.project_id AND snapshot_id=NEW.snapshot_id
          AND entity_id=NEW.entity_id
    );
END;
