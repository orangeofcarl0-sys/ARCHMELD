# ADR-072: Dual-era MCP surface and bounded read-only capabilities

Status: accepted for implementation (2026-11-29).

## Context

The 2026-11-29 read-only surface review found that the MCP bridge was still a
single-era 2024-11-05 server: `initialize` was answered with a constant, the
transport was hand-written while the contract claimed SDK negotiation, and
`structuredContent`/`outputSchema`/`_meta` were absent. It also found that
`archmeld_context` wrote a CAS blob while advertising `readOnlyHint=true` and
`write_access=false`, that `inspect(snapshot)` returned the complete 571,644 B
payload, and that seven implemented read capabilities were not reachable from
MCP: snapshot file windows, runtime runs, architecture check/diff, changeset
diff, investigations, map checks and persisted review reports.

The contract pack also declared 17 tools while `check_pack.py` still required at
most 14, and `S11` still said 16.

## Decision

1. **Dual-era MCP.** The stdio bridge serves legacy and modern clients in one
   process:
   - legacy `initialize` negotiates `2024-11-05` or `2025-06-18` (unknown
     requests fall back to `2025-06-18`);
   - modern requests carry `params._meta` with
     `io.modelcontextprotocol/protocolVersion` and
     `io.modelcontextprotocol/clientCapabilities`;
   - `server/discover` returns `resultType`, `supportedVersions`,
     `capabilities`, `instructions`, `ttlMs` and `cacheScope`;
   - unsupported versions return `-32022` with `data.{supported,requested}`;
   - modern results carry `resultType:"complete"`; `tools/list` adds
     `ttlMs`/`cacheScope`; `tools/call` adds `structuredContent` and `_meta`.
   Supported versions are `2026-07-28`, `2025-06-18` and `2024-11-05`.
2. **Truthful read-only semantics.** `create_context_pack_with(store, raw,
   persist)` keeps `create_context_pack` storing the sealed pack for HTTP/CLI,
   while MCP passes `persist=false`: `context_digest` is still computed, but no
   CAS blob is written and `pack_artifact` is omitted. `readOnlyHint` and
   `content_policy.write_access=false` are therefore true.
3. **Bounded delivery.** `inspect` defaults to `summary` with
   `max_items`/`max_bytes`/`cursor`; snapshot `files` and change `operations`
   are paged. `status`/`review detail=full` cap arrays and report
   `effective_max_files`/`truncated` instead of silently ignoring limits.
   `source` defaults to 16,000 bytes. Review diff/candidate/report reads are
   bounded; changeset diffs cap operations and per-preview bytes.
4. **Read-only capability exposure.** `archmeld_source` accepts a
   snapshot-relative `path`/`line`/`context_lines` window (`read_source_file`),
   `archmeld_review` accepts `candidate_snapshot_id`/`changeset_id`/`report_id`/
   `list_reports`, `archmeld_inspect` adds `investigation` and `runtime_run`,
   and a ninth tool `archmeld_check` covers `architecture`,
   `architecture_diff` and `map`. All remain read-only; no write, approval,
   execution or secret tool is added.
5. **Surface truth.** Contract 1.1 declares 18 tools (9 implemented), the new
   operations, `outputSchema` and the bounded fields; `check_pack.py` allows up
   to 20 tools and `S11` matches. `tooling/check_surface_coverage.py` guards the
   MCP/CLI/HTTP read classification in the fast lane. `archmeld_analyze`
   (`startAnalysis`) is reported as `not_implemented_anywhere` because no
   surface implements it.

## Consequences

- Legacy clients keep working; modern 2026-07-28 clients can use
  `server/discover` and per-request `_meta` without a handshake.
- `archmeld_context` no longer produces `pack_artifact` over MCP; HTTP/CLI
  outputs are unchanged.
- `inspect(snapshot)` no longer returns the full payload by default; callers
  that need it use `detail=full` (still bounded by the caller's explicit
  limits) or page the `files` array.
- A read operation that is not classified in `surface-coverage.json` fails the
  fast lane, so an implemented read cannot silently remain unexposed.
- Deferred: byte budgets for `query` (node paging remains), review-report HTTP
  routes, MCP resources/prompts, and per-call approval (the apply surface keeps
  server-side approval and hash binding).

## Acceptance and evidence

- `cargo test -p archmeld-api --test mcp_stdio --test security_mcp --test onboard`
  covers modern discover/list/call, legacy initialize, `-32022`, missing
  `_meta`, `resultType`/`ttlMs`/`cacheScope`/`structuredContent`, context
  without CAS, source path windows, bounded snapshot inspect, review sources,
  map checks and status ops.
- `cargo test -p archmeld-core --test source_file_api --test runtime_timeline
  --test changeset_stage --test context_pack --test blueprint_rules
  --test interpretation --test cognition_map` covers the reused core paths.
- `py -3.11 tooling/check_surface_coverage.py --check` and
  `py -3.11 tooling/reseal_pack.py --check` pass; `check_pack.py` passes every
  group except the pre-existing `AT067 passed` entry that predates this slice.
- Evidence commands are recorded in `docs/evidence/` and
  `baseline/commands.ndjson`.
