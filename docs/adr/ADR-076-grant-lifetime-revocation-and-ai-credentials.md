# ADR-076: Grant lifetime policy, revocation cancellation and all-AI credentials

Status: accepted for implementation (2026-12-19)

## Context

ARCHMELD is an all-AI tool: the agent-only reviewer pilot is the accepted
validation, and a multi-agent harness may drive scenarios and verification
without a human in the loop. ADR-074/075 left three lifecycle questions open:
grants had no default or maximum lifetime and no renewal record; revoking a
grant only blocked future starts while HTTP-local cancellation could not reach
CLI runs or verification checks; and `principal.id` was derived from the bearer
secret, so rotating a secret changed the recorded identity and credentials could
not be supplied through the MCP/server environment.

## Decision

### 1. Grant lifetime policy

- Scenario grants default to 1 hour and have a normal maximum of 7 days;
  verification grants default to 24 hours and have a normal maximum of 30 days.
- Omitting an expiry applies the kind default. Callers may pass `expires_at`
  (Unix seconds) or `expires_in_seconds` (CLI `--expires-in 30m|1h|7d`), never
  both; past expiries are rejected.
- Exceeding the normal maximum requires an admin principal (HTTP `admin` role
  or the `--token` operator; CLI `--admin-override`). An admin may also issue a
  no-expiry grant, including a scenario grant, by setting `no_expiry=true` /
  `--no-expiry`; this is recorded as `expires_source=admin_no_expiry` with a
  `policy_exception`.
- `execution_grants` records `expires_source` (`default`, `explicit`,
  `admin_override`, `admin_no_expiry`, or `legacy`), `policy_exception` and
  `renewed_from`. Legacy rows with a NULL expiry retain their original
  semantics. Expiry is checked when a run starts; it does not retroactively
  cancel an already-started run (revocation does).
- Renewal never mutates an old grant: a new `grant_id` records `renewed_from`
  and must keep the original project, kind, workspace handle and snapshot scope.

### 2. Revocation cancels active runs

- Schema 30 adds `grant_id`, `state` and `cancel_requested_at` to
  `scenario_runs`, and `grant_id`/`cancel_requested_at` to `verification_runs`.
  Scenario runs register a running row during prepare and update it at
  finalize; verification runs already register a running row at prepare.
- `revoke_grant` marks the grant revoked and, in one transaction, persists
  cancellation requests for active scenario and verification runs bound to the
  grant. It returns `affected_runs[]` (kind, run_id, state, requested time) and
  `cancelled_count`; a second revoke returns `changed=false` with no new
  cancellations.
- `CancelWatcher` polls the ledger (including `execution_grants.revoked_at`)
  through a short-lived connection, so cancellation works across HTTP and CLI
  processes. The HTTP cancel-scenario endpoint also persists the request.
- Cancellation is cooperative first: Unix sends SIGTERM to the process group
  and Windows uses `taskkill /T`; a 2 second grace period is followed by the
  existing forced process-tree kill. Verification passes the same cancel flag
  into command checks and records non-run checks as `cancelled`; a cancelled
  verification never passes or accepts the ChangeSet.
- Verification is split into prepare/execute-check/finish phases so the HTTP
  handler releases the Store mutex while a check command runs; revoke and
  read-only requests therefore remain responsive and can cancel in-flight
  checks. The grant is rechecked after the running row is registered to close
  the prepare/revoke race.

### 3. Stable principals and environment credentials

- `principal.id` is derived from `role:name` rather than the secret; the secret
  is only compared by digest during authentication. Duplicate secrets and
  duplicate principal names are rejected. Rotating a secret (by restarting with
  a new value) therefore keeps approvals, grants and audit attributed to the
  same principal identity.
- `archmeld-serve` reads `ARCHMELD_TOKEN` and newline-separated
  `ARCHMELD_PRINCIPALS` from the environment when no auth flags are given;
  explicit `--token`/`--principal`/`--no-auth` take precedence. This keeps
  secrets out of argv for env-configured harnesses. There is no persistent
  credential table; rotation is a server restart with a new secret and per
  credential expiry/revocation remains deferred.
- The default all-AI deployment is a single harness principal (with the
  documented single-principal separation override); multiple AI role principals
  remain available when propose/approve/execute separation is desired.
- MCP stays a local stdio read-only surface with no token; its boundary is the
  state directory and it exposes no execution/approval tools.

## Consequences

- Running scenarios/verifications cannot outlive an explicit revocation, and
  a revoked grant cannot be used for new runs; expiry alone remains a
  start-time check.
- Admin overrides are explicit and auditable; non-admin approvals cannot widen
  lifetime policy.
- Secret rotation no longer changes principal identity; legacy approvals keep
  their old principal ids (treated as legacy records).
- The HTTP verify route no longer blocks unrelated routes while checks run.

## Acceptance and evidence

- Core: `grants` (TTL defaults/maxima, admin bypass, renewal, revoke
  affected runs/idempotency), `verification` (cancelled check fails,
  process tree reaped), `scenario_run`/`scenario_sandbox`/`causal_scenario`.
- API/CLI: `grants_http`, `scenario_http` (HTTP and cross-process CLI revoke
  cancel a running scenario), `verification_http` (accepted check and revoke
  cancelling an in-flight check), `authority_http` (env token, env principals,
  stable principal id across secret rotation), `cli_exit` (grant TTL CLI).
- Evidence: `docs/evidence/grant-lifecycle-2026-12-19/`.
