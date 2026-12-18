-- 0025: normalized runtime trace artifacts are stored gzip-compressed in CAS.
-- Keep the original uncompressed size so runtime_summary keeps reporting the
-- raw trace size (0 means a legacy uncompressed artifact).

ALTER TABLE runtime_runs ADD COLUMN artifact_raw_size INTEGER NOT NULL DEFAULT 0;
