# ADR-074: Named principals, scoped reads, access audit and separation of duties

Status: accepted for implementation (2026-11-29).

## Context

The HTTP API authenticated exactly one bearer secret. Every authenticated caller
was therefore the same principal: it could read any authorized workspace,
approve a prepared change and apply it. `actor` was a caller-supplied string
used only for audit text; apply never compared it with the approver. Reads were
not audited. `--allow-workspace` gated four handlers, while apply, recover,
verify and accept resolved a handle from the persisted `workspace_handles`
table, so a restart without the flag still allowed write/execution routes.

ADR-073 added `surface-effects.json`, which classifies every live route with
`effects`, `capabilities` and `scope`. This ADR uses that classification for
authorization instead of re-declaring the route table in code.

## Decision

1. **Named principals and roles.** `--token` remains one admin principal
   (display name `operator`); `--principal role:name:secret[@scope]` adds named
   principals. Roles map to capability sets:
   - `read`: read
   - `propose`: read, write_state
   - `approve`: read, approve
   - `execute`: read, execute, write_state, write_workspace, launch_process,
     write_external
   - `admin`: everything, including handle_secret and admin
   A secret is stored only as the credential used for lookup; the recorded
   identifier is `pr.<sha256(secret)[..16]>`. Duplicate secrets, unknown roles
   and `--no-auth` combined with `--principal` are startup errors.
2. **Capability gate.** The auth middleware looks up `(method, path)` in the
   compiled `surface-effects.json`, requires every declared capability, and
   denies a route that is not classified. The authenticated principal is
   attached as a request extension; handlers never accept a principal from the
   body. `--no-auth` binds an anonymous admin and is reported as
   `authority.mode=disabled`.
3. **Scoped reads.** A principal may carry allowed project ids and workspace
   handles. For project/workspace-scoped routes the middleware reads
   `project_id`/`workspace_handle` from the path, query or (for writes) the
   JSON body, buffered under the existing 16 MiB limit. A scoped principal is
   denied a missing or foreign value and denied global routes.
4. **Access audit.** Migration 0021 adds `access_audit`. The middleware appends
   principal, method, path, project, status and duration for every
   authenticated request; a write failure is best effort and warns once.
   `GET /v1/audit/access?after_sequence=&limit=` returns entries after a
   sequence cursor and requires the `admin` capability.
5. **Separation of duties.** `approvals` gains `principal_id`; old rows are
   backfilled as `legacy:<actor>`. The server passes the authenticated
   approver/executor into core as separate arguments (no wire-schema change).
   When at least two principals are configured, apply rejects
   `approval.principal_id == executor principal` with
   `separation_of_duties`. A single-principal deployment keeps the old flow and
   reports `single_principal_override`; the mode is visible in
   `/v1/capabilities` and `archmeld_capabilities` is unchanged because MCP has
   no approval surface.
6. **Workspace authority consistency.** Apply, recover, verify and accept
   require the handle to be in the live `--allow-workspace` map.
   `--allow-persisted-workspaces` restores the previous restart-survival
   behaviour explicitly and is reported by `/v1/capabilities`.
7. **No new decision surface.** No approval, apply or recovery tool is added to
   MCP or the offline CLI. The new principal flags and the audit route are
   server administration, not code decisions.

## Consequences

- A read credential cannot approve, apply or launch a process; a propose
  credential cannot approve; an approve credential cannot execute.
- Two operators can separate approval from execution. The default single-token
  deployment still applies changes, but the override is visible rather than
  implicit.
- Reads are attributable to a principal and a project (when the route names
  one); the audit is append-only and readable only by an admin.
- A route added without an effects entry is denied at runtime and fails the
  fast-lane guard, so authorization cannot silently fall behind the router.
- Deferred: per-project write leases stay one writer per project; token
  rotation/expiry; audit retention and export. Verification's execution grant
  is still string-based until ADR-075 stores grants.

## Acceptance and evidence

- `cargo test -p archmeld-api --test authority_http` covers read/propose/
  approve/execute denials, project scope, the audit route and the live
  workspace allowlist.
- `cargo test -p archmeld-core --test authority_separation` covers approver ==
  executor rejection and the single-principal override.
- `cargo test -p archmeld-api --test security_http --test http_contract
  --test scenario_http --test interpretation_http --test report_http` keeps the
  existing authenticated flows green.
- `py -3.11 tooling/check_surface_effects.py --check` and
  `py -3.11 tooling/check_surface_coverage.py --check` pass.
- Commands are recorded in `baseline/commands.ndjson` and `docs/evidence/`.
