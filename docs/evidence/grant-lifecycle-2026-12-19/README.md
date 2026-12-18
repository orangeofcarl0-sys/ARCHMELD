# Execution grant lifecycle, revocation cancellation and all-AI credentials (2026-12-19)

This slice implements the product decisions recorded in ADR-076:

- **Grant lifetime policy**: scenario grants default to 1 hour with a normal
  maximum of 7 days; verification grants default to 24 hours with a normal
  maximum of 30 days. Omitting expiry applies the default; `expires_at` and
  `expires_in_seconds` (CLI `--expires-in 30m|1h|7d`) are mutually exclusive.
  Exceeding the normal maximum requires an admin principal (`admin`/`--token`
  over HTTP, `--admin-override` in the CLI). Admin may explicitly request
  `no_expiry` for either kind, including scenario, recorded as
  `expires_source=admin_no_expiry|admin_override` plus `policy_exception`.
  Legacy NULL-expiry rows are grandfathered; expiry blocks new starts without
  retroactively cancelling running work. Renewal creates a new `grant_id` with
  `renewed_from` and must keep the original scope; the old grant is immutable.
- **Revocation cancels active runs**: schema 30 adds
  `execution_grants.expires_source/policy_exception/renewed_from`,
  `scenario_runs.grant_id/state/cancel_requested_at` and
  `verification_runs.grant_id/cancel_requested_at`. `revoke_grant` persists
  cancellation requests for active scenario and verification runs in one
  transaction and returns `affected_runs[]`/`cancelled_count`; a second revoke
  is idempotent (`changed=false`, empty `affected_runs`). A ledger watcher
  mirrors persistent requests and grant revocation into runner flags across
  HTTP and CLI processes. Cancellation sends graceful termination first
  (SIGTERM / `taskkill /T`), waits 2 seconds, then forces the existing
  process-tree kill. Scenario prepare/register/finalize and verification
  prepare/finish are lifecycle-safe; cancelled verification checks record
  `state=cancelled` and never pass or accept.
- **Verification concurrency**: verification is split into
  prepare/execute-check/finish phases. The HTTP handler releases the Store
  mutex while check commands run, so revoke and read-only requests stay
  responsive; the grant is rechecked after registering the running row to close
  the prepare/revoke race.
- **All-AI credentials**: `principal.id` is derived from `role:name`, not the
  secret; secrets are matched by digest and duplicate secrets/names are
  rejected. `archmeld-serve` reads `ARCHMELD_TOKEN` and newline-separated
  `ARCHMELD_PRINCIPALS` when no auth flags are given, so rotating a secret on
  restart preserves principal identity. MCP remains local stdio read-only and
  tokenless; a single harness principal is the default all-AI deployment while
  multiple role principals remain available for separation of duties. A
  persistent credential table with per-credential expiry/revocation remains
  deferred.
- **Reviewer pilot decision**: human reviewer pilot is out of scope for this
  all-AI tool; the agent-only pilot in
  `docs/evidence/reviewer-pilot-2026-11-28/` is the accepted validation.
- Docs/contracts updated: ADR-076, `STORAGE_AND_TRANSACTION_MAP.md`,
  `OPERATOR_GUIDE.md`, `REMAINING_BLOCKERS.md`, `HANDOFF_CHECKLIST.md`,
  `REVIEWER-STUDY-PROTOCOL-2026-11-28.md`; specification pack resealed.

## Verification

- Core lib: 54 passed (schema v18->30 includes the new grant/run columns).
- Core focused: `grants` 5 passed (TTL defaults/maxima/admin bypass/renewal,
  revoke affected runs/idempotency), `verification` 10 passed (including
  cancelled check fails and reaps its process tree), `scenario_run` 2,
  `scenario_sandbox` 4, `causal_scenario` 1, `scenario_trace_link` 4 via fast
  lane.
- API full `--lib --bins --tests`: exit 0.
- API/CLI focused: `authority_http` 7 (env token/principals, stable id across
  rotation, duplicate names), `grants_http` 3 (HTTP TTL policy/admin override),
  `scenario_http` 6 (HTTP and cross-process CLI revoke cancel a running
  scenario), `verification_http` 2 (accepted check; revoke cancels in-flight
  check while Store lock is released), `cli_exit` 10 (CLI grant TTL/admin
  override), `trace_import_cli` 10.
- Fast lane `--lane fast --check-budget`: exit 0, 265.671 s; target-fast
  7.03 GB / 1.26 GB duplicates (budget ok).
- `check_architecture_debt.py --check` passed (24 files over 800; SQL counters
  at/below baseline); `check_surface_effects.py --check` passed (41 CLI / 70
  HTTP); `check_surface_coverage.py` passed; `reseal_pack.py --check` passed.

## Still open

- MCP/status/brief/report still materialize some full result arrays before
  capping; report bundle raw-trace inclusion names the runtime manifest rather
  than enumerating its chunks.
- Persistent credential table with per-credential expiry/revocation and
  host-agent provider identity remain deferred.
- `clap` subcommand headings still wait for upstream support.
