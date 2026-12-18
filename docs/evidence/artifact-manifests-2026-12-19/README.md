# Runtime trace and export proof manifests (2026-12-19)

This slice closes the remaining single/dual-representation items from the
artifact lifecycle architecture:

- **Runtime trace single authority**: `import_trace` builds one
  `runtime_trace_manifest` (`runtime_runs.artifact_format=manifest-v2`) and
  content-addressed `runtime_chunk` blobs: spans (1,024 items/chunk), links,
  and per-metric samples (4,096 samples/chunk). Manifest `summaries` carry
  counts, capture metadata, clock domains, causal diagnostics and per-chunk
  time bounds. New imports write zero rows to legacy
  `runtime_span_chunks`/`runtime_metric_chunks`/`runtime_link_chunks`; legacy
  rows and `runtime_metric_samples` remain dual-read.
- **Lazy runtime consumers**: `timeline` reads chunks through the shared
  digest-keyed bounded chunk cache and skips chunks whose manifest time bounds
  are outside `from_ns`/`to_ns`; `runtime_summary` reads counts from summaries
  without expanding chunks and reports manifest+chunk stored bytes.
- **Export proof content-defined chunks**: `Store::put_export_proof` splits
  NDJSON only at line boundaries using a content-defined FNV-1a boundary
  (minimum 4 KiB, maximum 128 KiB) into `export_chunk` blobs. The
  `export_proof` manifest records sequential indices, offsets, sizes, line
  counts, total bytes and the original NDJSON `content_digest`.
  `evidence.artifact_digest` points at the manifest; `resolve_export_proof`
  reconstructs exact original bytes (including missing final newline and empty
  input), validates chunk offsets/sizes/digests, and still reads legacy single
  compressed blobs. Unchanged line regions reuse chunk digests across
  snapshots/runs.
- **Registry/docs**: added the `export_chunk` descriptor and a registry/docs
  coverage test; updated `STORAGE_AND_TRANSACTION_MAP.md`, `OPERATOR_GUIDE.md`,
  `REMAINING_BLOCKERS.md`; resealed the specification pack.

## Verification

- Core lib: 54 passed (including artifact manifest registry/docs/chunking
  tests).
- Full API `--lib --bins --tests`: exit 0 (all suites).
- Focused integration: `resource_invariants` 4 passed (runtime manifest single
  authority/sharing, export chunk sharing/roundtrip, lazy graph, snapshot
  header), `bridge_import` 11, `runtime_causal` 3, `tracy_native` 3,
  `offline_report` 2, `scenario_trace_link` 4, `t3_stress` 2 (116.77 s;
  million-event trace + incremental storm within budgets with manifest chunks).
- Fast lane `--lane fast --check-budget`: exit 0, 470.656 s; target-fast
  6.96 GB / 1.19 GB duplicates (budget ok).
- `check_architecture_debt.py --check` passed (24 files over 800, SQL ratchets
  at/below baseline); `check_surface_effects.py --check` passed (41 CLI / 70
  HTTP); `check_surface_coverage.py` passed; `reseal_pack.py --check` passed
  (138 files).

## Still open

- MCP/status/brief/report still materialize some full arrays before capping.
- Report bundle raw-trace inclusion names the normalized runtime manifest
  rather than enumerating its chunks.
