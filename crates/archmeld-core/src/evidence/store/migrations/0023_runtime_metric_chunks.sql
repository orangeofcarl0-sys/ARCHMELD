-- 0023: compact chunked runtime metric samples.
--
-- A trace can contain hundreds of thousands of counter samples; one SQLite row
-- per sample dominated the ledger. New imports store each metric's samples in
-- gzip-compressed JSON chunks (pk: metric + chunk). The legacy
-- runtime_metric_samples table stays readable and cascades as before.

CREATE TABLE runtime_metric_chunks (
    project_id       TEXT NOT NULL,
    run_id           TEXT NOT NULL,
    metric_id        TEXT NOT NULL,
    chunk_seq        INTEGER NOT NULL CHECK (chunk_seq >= 0),
    first_seq        INTEGER NOT NULL CHECK (first_seq >= 0),
    sample_count     INTEGER NOT NULL CHECK (sample_count >= 1),
    payload_encoding TEXT NOT NULL CHECK (payload_encoding = 'gzip-json'),
    payload          BLOB NOT NULL,
    PRIMARY KEY (project_id, run_id, metric_id, chunk_seq),
    FOREIGN KEY (project_id, run_id, metric_id)
        REFERENCES runtime_metrics(project_id, run_id, metric_id) ON DELETE CASCADE
);
