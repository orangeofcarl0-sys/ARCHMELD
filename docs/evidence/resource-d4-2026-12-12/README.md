# Resource D4 — temp, T3 and bench cleanup policy (2026-12-12)

## Change set

- `crates/archmeld-core/tests/t3_stress.rs`: after a successful import and all
  budget assertions, remove the 81.7 MB `target/b026-t3/t3-trace.json` and its
  now-empty directory. A failed run keeps the input for diagnosis;
  `ARCHMELD_KEEP_T3_TRACE=1` retains it explicitly.
- `tooling/clean_workspace.py`: also scans `ARCHMELD_BENCH_TEMP` (default
  `<workspace-parent>/_archmeld_bench_temp`) using the same age cutoff and
  junction-safe deletion. A bench root outside the workspace parent is
  ignored, so the tool cannot delete an arbitrary path.
- `clean_workspace.py` now writes MANIFEST/RESULT under
  `<target-root>/cleanup` by default (or `--evidence-dir`); it no longer
  overwrites the historical `docs/evidence/resource-cleanup-2026-12-10/`
  files when sweeping the default `target`.
- `tooling/self_analysis_run.py` already removes its scratch state at exit
  unless `--keep-state`; `support::tempdir` already fails loudly instead of
  falling back to the system temp.

## Verification

- `cargo_test -- -p archmeld-core --test t3_stress million_event`:
  passed in 114.9 s; `target/b026-t3` was removed after success.
- `python tooling/clean_workspace.py --target-root target-fast --only-target
  --check --max-target-gb 20 --max-duplicates-gb 2`: ok; target-fast 6.54 GB,
  duplicates 1.23 GB, temp 0 (target-only mode).
- `_archmeld_temp`: 213 MB (target < 500 MB).
- New `clean_workspace.py --only-deps` swept the legacy `target` without
  touching `release/`, examples or RocksDB builds: 1,530 old-hash duplicates,
  **2.55 GiB** deleted, 0 errors; `target` 12.97 → **10.41 GB**, duplicates
  **0.0 GB**; F: free 175.35 → 177.9 GiB.
- Final fast lane on `d37095f0`: exit 0, **511.7 s**; target-fast 6.0 GB,
  duplicates 0.73 GB. A final `--only-deps --apply` deleted 0.73 GiB
  (post-sweep **5.27 GB**, duplicates **0.0 GB**; F: free 178.09 GiB).
  Earlier sweeps removed 2.55 GiB from legacy `target` and 1.23 GiB from
  `target-fast`.
- Migrated `target/b016-tp-state` copy: `storage status` reports WAL 0,
  freelist 0. `storage compact` dry-run now detects the legacy
  `auto_vacuum=0` header and `--apply` performs the one-time VACUUM; the
  reopened ledger reports `auto_vacuum=2` (incremental), with a recorded
  `storage_runs(kind=compact)` row.

## Not closed

The original `b026-t2` state (952 MB, 43% freelist) is no longer on disk, so
the 952 MB → ~300 MB compaction comparison cannot be re-run from a preserved
sample. The command path is implemented and tested on small/migrated states;
a large real-state compact remains a sample-dependent verification.
