# ADR-073: CI exit contract, surface effects and contract truth

Status: accepted for implementation (2026-11-29).

## Context

The 2026-11-28 surface analysis left six zero-dependency items open and four
contract-truth items that required a pack revision. The concrete defects were:

- `review-diff`, `status` and `map check` all exited 0 on success; `map check`
  exited 0 for `absent`, and `status` exited 0 for a changed workspace.
- `archmeld --help` listed 22 flat commands with no indication of which commands
  write the ledger, write the workspace, launch a process or handle secrets.
- `index` called `register_project_root` (which rejects a nested state root)
  only after `create_dir_all`, `Store::open` and `index-runs/` had run.
- `init --dry-run` reported preflight counts but not the exact files and
  directories it would write.
- The design contract declares 51 operations while the live router has 62
  routes / 66 method+path operations, with `/v1/changes` vs `/v1/changesets`
  drift and no guard connecting the two.
- `_meta.provenance.untrusted_content=true` was set on every MCP result, but no
  tool declared whether it returns target content.
- `archmeld-core` said contract 1.1, `archmeld-api` said 1.0, the Health schema
  said 1.0 and OpenAPI said 1.0.0; nothing compared them.
- `/v1/capabilities` and `archmeld_capabilities` share a name while reporting
  different things, and the operator guide listed eight MCP tools although the
  build advertised nine.

## Decision

1. **Explicit CI exit contract.** Three commands gain an opt-in check mode
   implemented in `crates/archmeld-api/src/cli.rs`: `review-diff --exit-code`,
   `status --fail-on-stale` and `map check|status --exit-code`. The mapping is
   0 = no difference / fresh / `ok`, 1 = changed / stale / absent, 2 = the check
   could not run. Without the flag the historical behaviour is unchanged
   (success 0, invalid map 1, errors 1). `map maintain` rejects `--exit-code`.
   `review-diff --report` is a read of a persisted report and exits 0.
2. **Help grouping without a new command tree.** clap 4.6 has no
   per-subcommand `help_heading`; only argument-level `next_help_heading`
   exists. The top-level enum is declared in group order and `after_help` prints
   the groups and the exit contract; every command doc starts with
   `Read-only:`, `Writes ledger:`, `Writes workspace:`, `Handles secrets:` or
   `Launches a process:`. Command names are unchanged.
3. **`index` checks before writing.** `run_index_with` rejects state-inside-
   workspace and workspace-inside-state with `onboard::path_inside` before
   `create_dir_all`; a test asserts the state directory is not created.
4. **`init` lists and re-checks its writes.** `plan_init_writes` returns
   `writes[]` (AGENTS.md/CLAUDE.md with action and pre-image digest, state root,
   ledger/index export, each MCP client command). A real run recomputes and
   verifies rule pre-images immediately before writing and fails with
   `plan_stale` instead of overwriting a concurrent edit.
5. **`surface-effects.json` is the live-surface truth.**
   `docs/archmeld/contracts/surface-effects.json` classifies all 29 CLI commands
   and all 66 live HTTP operations with `effects`, `capabilities`, `scope`, and
   either `design_operation_id(s)` or `unlisted_reason`. Design operations with
   no live route are listed in `design_only` with a reason. The file is compiled
   into `archmeld-api` (same pattern as `mcp-tools.json`) and is the data source
   for the authority gate added in ADR-074.
6. **Guards in the fast lane.** `tooling/check_surface_effects.py` checks the
   CLI/router membership, the effect/capability vocabulary, design-operation
   coverage, agreement with `surface-coverage.json`, the per-tool MCP
   declarations, and one contract version across Rust and JSON. Routes are not
   renamed; drift is recorded as a design mapping or an unlisted reason.
7. **`returnsTargetContent` per tool.** Every declared tool carries
   `x-returns-target-content`; `tools/list` exposes it as
   `_meta["io.archmeld/returnsTargetContent"]`; `archmeld_capabilities` reports
   `returns_target_content` per tool. `archmeld_capabilities` is now also a
   declared tool (19 declared, 9 implemented), so the advertised meta-tool is no
   longer outside the contract.
8. **One contract version.** `CONTRACT_VERSION = "1.2"` is defined once in
   `archmeld-core` and re-exported by `archmeld-api`; the Health schema const,
   `mcp-tools.json`, `surface-effects.json` and OpenAPI `info.version` (1.2.0)
   agree. `reseal_pack.py` gains `--version`/`--date` instead of hardcoded
   values.
9. **Two capabilities surfaces are cross-linked.** `/v1/capabilities` reports
   model/adapter availability and carries a `surface` block naming
   `model_and_adapter_capabilities` and the MCP counterpart;
   `archmeld_capabilities` reports the read-only tool surface and carries
   `http_counterpart`. No route is renamed.

## Consequences

- CI can consume the three checks without a wrapper, and interactive use keeps
  the old exit codes.
- A CLI command or HTTP route that is not classified fails the fast lane; a
  route cannot silently acquire a new effect.
- The design contract and the live router no longer pretend to be identical;
  the 37 mapped operations and 14 design-only operations are explicit.
- MCP clients can tell whether a tool returns repository content without
  inferring it from the tool name.
- Pack consumers see a single contract version; the API crate can no longer
  drift on its own.
- The richer S11 exit-code table (2–130) remains the target for the planned
  command surface and is not claimed as implemented.

## Acceptance and evidence

- `cargo test -p archmeld-api --test cli_exit --test onboard --test mcp_stdio`
  covers the process-level exit mapping, help text, init plan and MCP
  declarations.
- `cargo test -p archmeld-api --bin archmeld` covers `check_exit`, the command
  tree/help text and the early `index` rejection.
- `py -3.11 tooling/check_surface_effects.py --check` and
  `py -3.11 tooling/check_surface_coverage.py --check` pass; `check_pack.py`
  passes except the pre-existing `AT067 passed` entry recorded in
  `docs/REMAINING_BLOCKERS.md`.
- `py -3.11 tooling/reseal_pack.py --write --version 1.2 --date 2026-11-29`
  followed by `--check` records the revision.
- Commands are recorded in `baseline/commands.ndjson` and `docs/evidence/`.
