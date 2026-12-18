# Storage maintenance D3 (2026-12-12)

## Change set

- Schema 22 (`0022_storage_maintenance.sql`): `access_audit_retention`,
  `storage_runs`, and age indexes for audit, runtime runs, index runs, jobs,
  idempotency and object pins.
- `archmeld storage gc`: global CAS mark-and-sweep with a 24h default grace,
  `BEGIN IMMEDIATE` write lock, FK-safe artifact-row deletion, `objects/tmp`
  cleanup and a `storage_runs` audit row.
- `archmeld storage prune`: opt-in `runtime_days`, `index_runs_days`,
  `audit_days`, `jobs_days`, `idempotency_days`, `events_before_sequence`.
  Every command is dry-run unless `--apply`.
- Runtime retention deletes the run's child tables (cascade), runtime
  evidence, `artifact_refs`, and observed relations that lose their only
  evidence; it retains runs cited by an object pin, claim, architecture,
  review report, job or investigation.
- Access-audit retention exports NDJSON plus a SHA256 sidecar to
  `<state>/exports/audit/` before deleting, and advances the watermark so an
  old cursor receives `resync_required`.
- Index-run retention keeps the newest row per `(project, snapshot)`; only
  older rows inside the same snapshot expire.
- `archmeld index`/`refresh` remove the intermediate `index-runs/*.ndjson`
  export on success and failure; `--keep-export` retains it.
- All `--apply` maintenance commands require an existing `state.sqlite3` and
  hold `<state>/.maintenance.lock`.

## Verification

| Command | Result |
|---|---|
| `cargo_test -- -p archmeld-core --lib` | 44 passed |
| `cargo_test -- -p archmeld-api --lib` | 6 passed |
| `cargo_test -- -p archmeld-api --bin archmeld` | 18 passed |
| `drift_recovery` | 6 passed (GC grace/run audit, audit/index/jobs/idempotency/events prune, watermark/export) |
| `runtime_causal` | 3 passed (runtime retention + pin guard + observed-relation cleanup) |
| `query_api` | 6 passed |
| `diff_review` | 11 passed |
| `cli_exit` | 7 passed (storage gc dry-run/apply/lock, prune dry-run) |
| `authority_http` / `http_contract` | 4 / 3 passed |
| `test_lane.py --lane fast --check-budget` | exit 0, 511.7 s; target-fast 6.0 GB, duplicates 0.73 GB; post-sweep 5.27 GB / 0 duplicate |
| `check_surface_effects.py --check` | passed, 38 CLI / 70 HTTP |
| `check_pack.py` | 13/14 groups; only pre-existing AT067 `not_run` conflict |
| `check_architecture_debt.py --check` | passed; `sql_store_conn_oneline` 71 (baseline 71), multiline 77 (<79), `tx` 49 (<61) |

## Real-state smoke

A copy of `target/b016-tp-state` (schema 18) was migrated through
`ledger-migrate` and opened by the new binary (schema 22):

- `storage status`: WAL mode, CAS 1,639 B, runtime run visible, maintenance
  lock absent.
- `storage prune --project project.tp.evidence --runtime-days 0 --apply`:
  1 run deleted, 1 artifact digest released, `storage_run_id` recorded.
- `storage gc --older-than-hours 0 --apply`: 1 object deleted, 1,639 B freed.
- A separate temp ledger seeded with 3 audit rows: `storage prune
  --audit-days 0 --apply` deleted 3 rows, wrote
  `exports/audit/access-audit-*.ndjson` (+ `.sha256`), digest
  `sha256:504f12de…`, and advanced `oldest_sequence` to 4.
- `storage status` then showed `storage_runs` with compact per-category
  summaries and no held maintenance lock.

## Known limits

- Migration 22 is additive but forward-only; an older binary refuses to open
  schema 22. Back up the ledger before applying maintenance on real state.
- Runtime retention leaves released CAS bytes for `storage gc` (explicit
  two-step, so a failed prune never loses bytes).
- `storage prune` audit retention is global; project-scoped audit export is
  not implemented.
- `storage gc` is global and must not run concurrently with a server that is
  writing; `--apply` fails with `ledger_busy` instead of racing.
