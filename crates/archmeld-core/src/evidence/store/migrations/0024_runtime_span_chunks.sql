-- 0024: compact chunked runtime spans.
--
-- Large traces carry tens of thousands of spans; one SQLite row per span still
-- dominates the ledger after metric samples were chunked. New imports store
-- spans in gzip-compressed JSON chunks while legacy runtime_spans rows remain
-- readable and cascade as before.

CREATE TABLE runtime_span_chunks (
    project_id       TEXT NOT NULL,
    run_id           TEXT NOT NULL,
    chunk_seq        INTEGER NOT NULL CHECK (chunk_seq >= 0),
    first_seq        INTEGER NOT NULL CHECK (first_seq >= 0),
    span_count       INTEGER NOT NULL CHECK (span_count >= 1),
    payload_encoding TEXT NOT NULL CHECK (payload_encoding = 'gzip-json'),
    payload          BLOB NOT NULL,
    PRIMARY KEY (project_id, run_id, chunk_seq),
    FOREIGN KEY (project_id, run_id)
        REFERENCES runtime_runs(project_id, run_id) ON DELETE CASCADE
);

-- Links reference spans through the legacy runtime_spans FK; chunked imports
-- keep links in their own chunks so they need no span rows.
CREATE TABLE runtime_link_chunks (
    project_id       TEXT NOT NULL,
    run_id           TEXT NOT NULL,
    chunk_seq        INTEGER NOT NULL CHECK (chunk_seq >= 0),
    first_seq        INTEGER NOT NULL CHECK (first_seq >= 0),
    link_count       INTEGER NOT NULL CHECK (link_count >= 1),
    payload_encoding TEXT NOT NULL CHECK (payload_encoding = 'gzip-json'),
    payload          BLOB NOT NULL,
    PRIMARY KEY (project_id, run_id, chunk_seq),
    FOREIGN KEY (project_id, run_id)
        REFERENCES runtime_runs(project_id, run_id) ON DELETE CASCADE
);
