# Resource optimization P0 (2026-12-18)

## What was wrong

1. **Snapshot retention was pinned by every codegraph evidence row.**
   `retention_references` treated any `evidence` row for the snapshot as a
   reason to keep it, and every bridge import writes `evidence.kind='syntax'`.
   Even with `keep_snapshots` configured, no indexed snapshot could be pruned.
2. **Pruning a snapshot left `artifact_refs` behind.** GC still saw every
   deleted snapshot's export blob as a root, so old export NDJSON could never
   be reclaimed.
3. **Successful multi-batch imports looked like active imports.** `run_batches`
   keeps `is_final=0` rows for provenance after publish, and retention treated
   any such row as an active import; multi-batch snapshots were immortal.
4. **Failed multi-batch imports leaked staging and pinned the snapshot.**
   Earlier batches committed staging rows and `run_batches`; publish failure
   never called `abort_generation`, leaving thousands of staging rows, a
   `staging` generation and `active_import` retention reasons.
5. **Staging deletion left 40% free pages in the database file.** The ledger
   runs `auto_vacuum=INCREMENTAL` but never called `incremental_vacuum`, so a
   fresh index wrote 78 MB for 47 MB of live rows.
6. **Unchanged `index`/`refresh` re-ran the full helper/import.** Re-import
   with a new run id conflicted on entity payload `run_id`; `init` had a reuse
   path but `index`/`refresh` did not.
7. **Read-only `numeric-check` wrote CAS artifacts.** Workspace predicate
   artifacts were inserted via `put_blob` even though no verification/row
   referenced them.
8. **`storage status` did not account for several large directories**
   (`index-graph`, `codegraph`, staging, sandboxes, backups, work dirs).
9. **`index-work` could leak on helper spawn error** because the `?` skipped
   the cleanup that handled helper failure statuses.

## P0 changes

- `evidence/retention.rs`: derived `syntax` evidence no longer pins a snapshot;
  human/model/semantic evidence still does. Deleting a snapshot removes the
  evidence-owned `artifact_refs` before deleting evidence rows. `run_batches`
  only counts as active import when no published generation exists.
- `store/import.rs`: `abort_generation` deletes incomplete `run_batches` too.
- `evidence/bridge.rs`: any import error aborts the generation (clean staging,
  batch rows, failed status). Successful import reclaims free pages.
- `store/mod.rs`: `reclaim_free_pages()` uses one write transaction around
  `PRAGMA incremental_vacuum` loops (measured 35 s -> 0.1 s for 5,000 pages in
  a standalone SQLite probe); `storage_stats` reports `component_bytes` for
  state DB/WAL, objects, caches, staging, sandboxes, backups and exports.
- `commands/index.rs`: `run_index`/`run_refresh_with` reuse a clean snapshot
  when index options match (`state=reused`), without invoking the helper;
  explicit `--run-id` still forces a run. Helper spawn errors remove
  `index-work`.
- `change/predicate`: `numeric-check` hashes workspace artifacts without
  persisting them; verification runs still persist artifacts.
- `ops/storage.rs`: `storage prune --snapshots-keep N` exposes snapshot
  retention; apply checkpoints and reclaims free pages.

## Controlled measurement (120 files, 193,630 B source; 9,600 entities / 9,599 relations)

Synthetic `archmeld index` with a fake helper writing `archmeld-export-v1`;
state under an external lab directory (now removed). Before/after code on the
same fixture size:

| Metric | Before P0 | After P0 |
|---|---:|---:|
| First index DB file | 78,213,120 B (74.59 MiB) | **47,362,048 B (45.17 MiB)** |
| Freelist after index | 7,755 / 19,095 pages (40.6%) | **0** |
| WAL after index | 0 | 0 |
| CAS after first index | 3,294,155 B (export 3,074,401 B + manifest 26,124 B + source 193,630 B) | 3,226,955 B |
| Unchanged second index | conflict; 9,500 staging entities + 9,599 staging relations + 19 `run_batches` left; DB 72.9 MiB live after VACUUM | **`state=reused`, 1.65 s, no helper, no new rows/artifacts** |
| Second snapshot after one file change | 124,080,128 B file; VACUUM -> 88,637,440 B | 94,117,888 B, freelist 0 (two exports 6,100,802 B total) |
| `storage prune --snapshots-keep 1 --apply` | old snapshot retained (`evidence` reason) | 1 snapshot deleted; entities 19,200 -> 9,600; DB 47,525,888 B; `artifact_refs` 1 |
| `storage gc --older-than-hours 0 --apply` | old export stayed rooted | 3 objects / **3,034,905 B** freed; objects 6,348,273 -> 3,313,368 B |

The source CAS dedup remained intact (`text/x-python`: 121 files / 195,223 B
for two snapshots). The experiment uses a minimal synthetic graph; absolute
bytes vary with real node/relationship payload size, while the failure modes
and reclaim path are structural.

## P1a — compressed export proof

The bridge evidence artifact is now gzip-compressed NDJSON with a zero-mtime
header (identical exports still deduplicate). The decompressed bytes are
byte-for-byte identical to the export; the test reads the CAS blob with
`GzDecoder` and compares it to the original export text. Product measurement
on the same synthetic fixture: raw export ~2.67 MB became a 157,211 B
`application/gzip` artifact; total first-index CAS fell from 3,226,955 B to
376,965 B (**8.6x**), while SQLite stayed 47,362,048 B with freelist 0. The
index result's `export_digest` remains the raw NDJSON digest; evidence
`artifact_digest` is the compressed blob digest.

The one-shot helper now calls `crash_phase::clear()` on successful exit so it
no longer leaves a `codegraph/last-phase.<pid>.json` breadcrumb per process;
failed runs keep the marker for diagnosis. `cargo check --profile test -p
codegraph-server --example archmeld_export` passed.

## P1b — chunked runtime metric samples

Schema 23 adds `runtime_metric_chunks`: each metric's samples are packed as
4096-sample gzip JSON arrays (`[start_ns, end_ns, value, process_id,
thread_id]`). `runtime_summary` and `timeline` read chunks plus any legacy
`runtime_metric_samples` rows, so existing ledgers remain readable; runtime
retention cascades chunks via the metric FK. The immutable normalized trace
CAS artifact is unchanged.

T3 stress (100,000 spans + 900,000 counter samples, 1,000,000 events; raw
artifact 81,728,764 B) measured with the evidence writer enabled and the
tracked historical evidence file restored afterwards:

| Metric | Before | After |
|---|---:|---:|
| SQLite `db_size` | 169,086,976 B | **23,470,080 B (7.2x smaller)** |
| Import elapsed | 65,930 ms | **30,688 ms** |
| Raw trace artifact | 81,728,764 B | 81,728,764 B |
| Combined trace state | 250,815,740 B | **105,198,844 B (2.38x smaller)** |

## P1c — chunked runtime spans and links

Schema 24 adds `runtime_span_chunks` and `runtime_link_chunks` (gzip JSON
arrays; 1,024 items per chunk). Timeline reads chunks plus legacy
`runtime_spans`/`runtime_links` rows and resolves link clock domains from the
span map instead of the legacy FK joins. Runtime retention cascades both chunk
tables through `runtime_runs`.

T3 measurement (same test, historical evidence file restored):

| Metric | Original | P1b | **P1c** |
|---|---:|---:|---:|
| SQLite `db_size` | 169,086,976 B | 23,470,080 B | **4,812,800 B (35.1x vs original)** |
| Import elapsed | 65,930 ms | 30,688 ms | 36,912 ms |
| Raw trace artifact | 81,728,764 B | 81,728,764 B | 81,728,764 B |
| Combined trace state | 250.8 MB | 105.2 MB | **86.5 MB** |

The normalized trace artifact is now 94% of trace state; further reduction
needs raw-trace artifact compression (deferred because report trace extensions
and tests currently treat it as raw JSON).

## P1d — compressed normalized trace artifact

Schema 25 adds `runtime_runs.artifact_raw_size`. New normalized trace artifacts
are gzip-compressed JSON in CAS (`application/gzip`); `runtime_summary` keeps
`artifact_size` as the original uncompressed size (legacy rows fall back to
blob size) and adds `artifact_stored_size`. Report bundles name normalized
trace files `.json.gz`; `tracy_native` decompresses the normalized artifact to
read the native capture digest. `t3_stress` asserts stored < raw.

T3 measurement (historical evidence files restored afterwards):

| Metric | Original | P1b | P1c | **P1d** |
|---|---:|---:|---:|---:|
| SQLite `db_size` | 169,086,976 B | 23,470,080 B | 4,812,800 B | 4,812,800 B |
| Trace artifact stored | 81,728,764 B | 81,728,764 B | 81,728,764 B | **4,135,840 B** |
| Raw artifact size reported | 81,728,764 B | 81,728,764 B | 81,728,764 B | 81,728,764 B |
| Physical trace state | 250.8 MB | 105.2 MB | 86.5 MB | **8.95 MB (28x smaller)** |
| Import elapsed | 65,930 ms | 30,688 ms | 36,912 ms | 36,895 ms |

## P1e — helper cache hygiene and cache cleanup

- `codegraph-server/src/runtime_deps.rs::create_runtime_call_edges` now clears
  previous derived `RuntimeCalls` edges before regenerating and deduplicates
  within a run; re-indexing a persistent graph no longer accumulates duplicate
  edges/diagnostics. Unit test `runtime_call_edges_do_not_duplicate_across_runs`
  passed.
- The one-shot helper calls `crash_phase::sweep_orphans()` at startup and
  `crash_phase::clear()` on success, so dead/current `last-phase.<pid>.json`
  breadcrumbs no longer accumulate.
- `archmeld storage prune --project <p> --clear-index-cache [--apply]` reports
  dry-run bytes and removes rebuildable `index-graph`/`codegraph` directories
  with the normal maintenance lock/audit. Core test
  `storage_prune_can_clear_rebuildable_index_caches` and CLI dry-run test pass.

## Verification

- `cargo_test -- -p archmeld-core --lib`: 44 passed.
- `cargo_test -- -p archmeld-api --lib`: 6 passed.
- `cargo_test -- -p archmeld-api --bin archmeld`: 19 passed (includes index
  reuse with missing helper / changed options).
- `drift_recovery`: 8 passed (syntax-evidence snapshot prunable + export
  collectable; failed multi-batch import aborts and no longer pins; prior
  retention/GC cases). Import asserts `freelist_count == 0`.
- `runtime_causal`: 3 passed; `query_api`: 6 passed; `diff_review`: 11 passed;
  `verification`: 9 passed.
- `cli_exit`: 7 passed (`storage prune --snapshots-keep`, gc lock, dry-run).
- `trace_import_cli` numeric-check: passed; asserts CAS object count unchanged.
- `authority_http`: 4 passed; `http_contract`: 3 passed.
- `check_architecture_debt.py --check`: passed; `check_surface_effects.py
  --check`: 38 CLI / 70 HTTP passed.
- Fast lane (P1e code): exit 0 in 430.6 s; target-fast 6.3 GB / 1.03 GB
  duplicates, budget ok; post-sweep 5.26 GB / 0 duplicates. Earlier P1a/P1b/
  P1c/P1d fast lanes: 481.3 s / 644.4 s / 614.9 s / 482.0 s exit 0; an initial
  P1a run hit the 2 GB duplicate budget after the dependency rebuild (exit 2,
  tests all passed), and `clean_workspace --only-deps --apply` removed
  2.22 GiB before the rerun passed.

## Remaining

- Large default retention policy (opt-in `--snapshots-keep` exists; auto-prune
  is still opt-in via HTTP config).
- Full export artifact remains one full NDJSON blob per retained snapshot;
  vault/segment architecture or compressed/canonical export is a separate
  contract-versioned slice.
- P1 representation compression (short IDs, no duplicated payload JSON,
  columnar runtime samples) and P2 content-addressed graph segments remain.
