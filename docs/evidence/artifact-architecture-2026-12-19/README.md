# Artifact lifecycle architecture foundation (2026-12-19)

This slice implements the stable/extensible storage architecture required by
the producer/consumer “no avoidable resource use” principle:

- `artifact/` registry (classes, kinds, codecs, TTLs, accounting buckets) and
  versioned `artifact-manifest-v2` encode/decode with deterministic gzip.
- Schema 29: `working_copies`, `storage_policy`, `artifacts.artifact_kind`,
  `snapshots.payload_format`, `runtime_runs.artifact_format`.
- Working-copy lifecycle is registered for ChangeSet staging, verification and
  scenario sandboxes, report staging, and index work. `storage maintain`
  expires active/retained copies by TTL under the maintenance lock; normal
  completion releases them; incomplete staging and failed sandboxes retain
  bounded TTLs. Report temp trees have a Drop cleanup guard. Container image
  inspection errors clean the materialized copy, and verification timeout/
  cancel now removes containers in all branches.
- `import_batch` checkpoints/reclaims its own staging free pages on publish and
  abort instead of relying on bridge callers.
- `storage policy` (`working_copy_ttl_days`, `audit_export_ttl_days`,
  `helper_cache_max_bytes`, `chunk_cache_max_bytes`, `max_state_bytes`,
  `max_working_copy_bytes`) and `storage maintain` (working copies, aged audit
  exports, over-budget helper cache, GC, reclaim) are exposed with dry-run
  default and maintenance lock/audit. `storage status` reports registry-driven
  `artifact_kinds`, `working_copies`, `unclassified_paths/bytes`,
  `graph_chunk_cache`, and disk headroom.
- GC expands version-2 manifests via `artifacts.artifact_kind`; `create_backup` copies only existing CAS objects indexed in `artifacts`
  (excluding unindexed orphan files and missing non-CAS digest roots), keeping
  complete-ledger backup semantics.
- Snapshot `header-v2`: compressed CAS manifest is the single authority for
  the complete file list; `snapshots.payload_json` stores only a small header
  without `files`; `files` is a rebuildable derived SQL projection
  (`rebuild_snapshot_file_index`). Legacy snapshots remain readable.
- Graph manifest v2: per-bucket normalized entity/relation chunks with
  per-bucket sidecars, compact bloom filters, and summaries. `GraphReader`
  parses only the small manifest, locates point/name/backend lookups through
  bloom filters, and loads chunks through a digest-keyed byte-bounded LRU cache
  shared across snapshots. Store accessors, query search/edges/entity/evidence,
  context, and cognition map read lazily; language/published counts and status
  do not load graph chunks. Legacy graph v1/SQL paths remain readable.

## Verification

- Core lib: 51 passed (schema v18→29 migration, artifact manifest codec,
  working-copy containment/expiry).
- Full API `--lib --bins --tests`: exit 0 (all suites).
- Fast lane `--lane fast --check-budget`: exit 0, 449.4 s; target-fast 6.41 GB
  / 0.95 GB duplicates (budget ok).
- `resource_invariants`: 2 passed (snapshot header single authority survives
  missing manifest; point lookup bounded to cached bucket/sidecar; summaries
  and published counts do not read graph chunks; chunk cache budget enforced).
- Bridge/query/brief/source_search/evidence_transaction/human/offline_report/
  drift_recovery/runtime/verification/scenario/changeset/cognition tests passed.
- CLI `storage_policy_and_maintain_apply_are_explicit` passed.
- `check_architecture_debt.py --check` passed (24 files over 800, SQL ratchets
  at/below baseline), `check_surface_effects.py --check` passed (41 CLI /
  70 HTTP).

## Still open (next slice)

- Runtime normalized trace/export proof dual representations were closed in
  `docs/evidence/artifact-manifests-2026-12-19/`.
- MCP/status/brief/report still materialize some full arrays before capping;
  additional projection/paging endpoints are needed.
