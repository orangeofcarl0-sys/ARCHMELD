# ADR-075: Stored execution grants for scenarios and verification

Status: accepted for implementation (2026-11-29).

## Context

`ExecutionGrant::grant(id, reason)` unconditionally set `granted=true` from two
caller-supplied strings. The HTTP scenario handler checked only that the body
said `granted=true`; the CLI did the same with `--grant-id`/`--reason`, and
verification accepted any non-empty `grant_id` and `reason`. No grant was
persisted, checked, expired or revoked, and the HTTP scenario route had no
server-side opt-in.

ADR-074 added principals, capabilities, scopes and the audit. This ADR makes
execution authority a stored object that the server and CLI both resolve.

## Decision

1. **Persisted grants.** Migration 0021 adds `execution_grants`
   (`project_id`, `grant_id`, `kind`, `workspace_handle`, `snapshot_id`,
   `issued_by`, `reason`, `scope_json`, `created_at`, `expires_at`,
   `revoked_at`). Kinds are `scenario` and `verification`.
2. **Core API.** `grants::issue_grant`, `list_grants`, `revoke_grant` and
   `check_grant`. Issuance validates project/kind/handle/reason, optional
   snapshot and expiry, is idempotent per `idempotency_key`, and records the
   canonical scope digest. Revocation is idempotent. `check_grant` rejects a
   missing, expired, revoked, wrong-kind, wrong-handle or wrong-snapshot grant
   with a `permission_denied:` message, which maps to HTTP 403.
3. **Server enforcement.** `POST /v1/scenarios` requires
   `--allow-scenario-execution` (off by default) and a stored `scenario` grant
   matching project, handle and snapshot. `verify` requires a stored
   `verification` grant and replaces the request's reason with the stored one,
   so the verification detail cannot misquote the grant. The caller's
   `execution_grant.granted` boolean is ignored.
4. **HTTP admin surface.** `POST /v1/grants` issues (capability `approve`),
   `GET /v1/grants` lists (capability `read`, optionally by project) and
   `POST /v1/grants/{grant_id}/revoke` revokes (capability `approve`). No MCP
   tool is added.
5. **Offline CLI.** `archmeld grant issue|list|revoke` manages the same table.
   `grant issue` takes `--workspace <path>` and derives the `ws.<hash>` handle
   from the canonical root with `manager::derived_workspace_handle`, which is
   the same derivation `archmeld-serve --allow-workspace` uses, so a grant
   issued offline is valid for the server and vice versa. `archmeld scenario`
   resolves the grant at run time; `--reason` is gone from the scenario command
   because the reason belongs to the grant.
6. **No self-grant.** Neither the CLI nor HTTP accepts `granted=true` as
   authority. A grant must be issued first and is checked on every execution.

## Consequences

- Execution authority is explicit, attributable (`issued_by`), time-bounded and
  revocable; a stale or wrong-scope grant fails closed.
- Existing CLI scenario invocations must add `archmeld grant issue`; the
  trace-import CLI tests do this explicitly.
- HTTP scenario execution is disabled unless the operator opts in, so an
  authenticated read/propose principal cannot start a process through the API
  without both the flag and a grant.
- `archmeld_capabilities` still reports `mcp_self_approval=false` and no
  approval/execution tool: MCP remains read-only.
- Deferred: grant renewal/rotation, a grant TTL policy, revocation that also
  cancels an already-running scenario, and per-tool MCP grants (MCP has no
  execution surface).

## Acceptance and evidence

- `cargo test -p archmeld-core --test grants` covers binding, idempotency,
  expiry, kind/handle/snapshot mismatch and revocation.
- `cargo test -p archmeld-api --test grants_http` covers issuance, listing,
  revocation, the opt-in flag and the scenario denial path.
- `cargo test -p archmeld-api --test trace_import_cli` covers the offline
  `grant issue` → `scenario` → run path and the pinned-container refusal.
- `py -3.11 tooling/check_surface_effects.py --check` and
  `py -3.11 tooling/check_surface_coverage.py --check` pass with the new
  routes and CLI leaves.
- Commands are recorded in `baseline/commands.ndjson` and `docs/evidence/`.
