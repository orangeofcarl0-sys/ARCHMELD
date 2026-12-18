# Resource closure — retention, diagnostics, payload/index and graph segments (2026-12-19)

Closes the resource items left open after the 2026-12-18 cleanup:

- **Automatic/default retention**: no `retention_config` row now means
  reference-guarded keep 10 with capture-time automatic pruning. A no-op pass
  (still within keep, nothing evaluated/deleted) writes no audit row. CLI:
  `archmeld storage retention --state <state> --project <p>` (read-only);
  `--keep-snapshots N --auto-prune true|false --apply` persists an override;
  flags without `--apply` preview the policy.
- **Storage diagnostics and blob accounting**: `storage status` adds
  `blob_accounting` (artifact rows/bytes, CAS files/bytes, referenced,
  unreferenced, orphan/untracked files, missing referenced objects, shared
  source/evidence blob savings), `disk_free_bytes`/`disk_total_bytes`, and
  threshold `warnings[]` (freelist > 20%, WAL > 256 MiB, state > 2 GiB,
  unreferenced CAS > 64 MiB, disk < 1 GiB warning / < 128 MiB critical);
  top-level `status` is `ok|warning|critical`.
- **Payload/index representation**: row-based entity/relation/evidence
  `payload_json` stores only fields not already in columns; reads rebuild the
  full contract object (legacy full payloads still work). Schema 26 drops the
  redundant kind/role secondary indexes.
- **P2 content-addressed graph segments (schema 27/28)**:
  `snapshot_graphs` references a primary gzip CAS manifest; entities and
  relations are normalised (project/snapshot/config/run provenance removed),
  bucketed by source path / call-site path, sorted and stored as gzip JSON
  chunks, so unchanged chunks are byte-identical across snapshots/runs and
  deduplicate by digest even when each run uses a new `run_id`. Per-run
  backend refs, evidence and diagnostics are stored in one gzip overlay per
  snapshot. Snapshot `artifact_refs` root manifest/chunks/overlay/evidence for
  GC and are removed with the snapshot. Later imports and runtime traces write
  delta rows into the relational tables and the loader merges base + overlay +
  delta. Migration 28 replaces graph child-table FKs with equivalent triggers
  for legacy snapshots; segment snapshots validate references before writes.

## Controlled measurement

`resource_lab` (ignored test, explicitly run; see `lab.log`):

```
ARCHMELD_MINGW_BIN=<path> python tooling/cargo_test.py -- \
  -p archmeld-core --test resource_lab -- --ignored --nocapture
```

Fixture: 120 files / 90,080 B source, 9,600 entities / 9,599 relations; snapshots
were compacted to settle staging free pages (the bridge import also calls
`incremental_vacuum` automatically). Second snapshot changes one file's entities
and uses a new run id.

| Metric | Previous P0 fixture (same graph shape) | This lab |
|---|---:|---:|
| First snapshot DB file | 47,362,048 B | **937,984 B (50.5x smaller)** |
| Two snapshots DB file | 94,117,888 B | **1,077,248 B (87.4x smaller)** |
| Base graph rows in `entities`/`relations` | 9,600 / 9,599 per snapshot | **0 / 0** |
| First snapshot CAS | 3,226,955 B (P0, includes export) | 413,022 B (no export proof) |
| Second snapshot CAS delta | ~+3,121,318 B (P0) | **+65,780 B** (reused chunks) |
| Freelist after settling | 0 | **0** |

The lab uses direct `import_batch` (it does not write the bridge export proof
artifact), so CAS is not directly comparable to the P0 fixture's CAS; the graph
row and DB comparison is the relevant measure. A synthetic row-representation
probe (same 9,600 entities / 9,599 relations modelled as legacy SQL rows)
measured 38,498,304 B -> 26,836,992 B (1.43x, -30.3%) from compact payloads
plus dropping `entities_by_kind`, `entities_by_role` and `relations_by_kind`.

## Tests and verification

- core lib: 47 passed (including v18->schema 28 migration + payload tests)
- api: all `--lib --bins --tests` suites exit 0
- drift_recovery: 11 passed (includes segment manifest GC after snapshot prune)
- focused suites listed in `RESULT.json`: all passed
- `test_lane.py --lane fast --check-budget`: exit 0, 1209.9 s (dependency
  rebuild after cleanup), target-fast 6.33 GB / 0.95 GB duplicates, budget ok
- `check_architecture_debt.py --check`, `check_surface_effects.py --check`,
  `reseal_pack.py --check`: passed
