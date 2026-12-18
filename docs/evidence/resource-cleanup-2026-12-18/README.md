# Remaining resource cleanup (2026-12-18)

## Scope

Clean the remaining rebuildable/scratch footprint after the analysis-chain
optimizations (P0/P1a–P1e):

- legacy default Cargo `target/` tree (`target/debug` 9.4 GiB; superseded by
  `target-fast` / `target-canonical`);
- `target-canonical` old release/examples/build/duplicate deps;
- `target-fast` release/examples/build/old deps;
- `_archmeld_temp` scratch directories and loose logs/exports;
- `_archmeld_tools/sccache/cache` (binary and config kept; 2G cap remains);
- old build directories inside `target/` (captured by the global pass before
  the whole legacy tree was removed).

No tracked source/evidence, release bundle in `dist/`, pinned toolchain, or
tools root binary/language fixture was deleted. Every deletion is covered by a
`MANIFEST.json` written before removal; junction/reparse-safe removal was used
through `tooling/clean_workspace.remove_path`.

## Actions and bytes

| Pass | Deleted | Notes |
|---|---:|---|
| global (temp, sccache, old build, target subset) | 2,988,606,515 B (2.78 GiB) | `global/RESULT.json` |
| target-canonical (target + duplicate deps) | 2,324,159,222 B (2.16 GiB) | `target-canonical/RESULT.json` |
| target-fast (target + old build) | 104,640,675 B (0.10 GiB) | `target-fast/RESULT.json` |
| legacy `target/` remainder | 10,063,636,481 B (9.37 GiB / 29,480 files) | `legacy-target/MANIFEST.json` |
| `_archmeld_temp` loose files | 25,320,055 B (24.1 MiB / 3,638 files) | `temp-loose/MANIFEST.json`; root directory kept |
| target-fast deps duplicates after core-lane verification | 178,650,311 B (0.17 GiB) | `target-fast-post-core/RESULT.json` |
| **Total** | **15,685,013,259 B (14.61 GiB)** | 0 errors |

## Final footprint

- `target/`: **removed**
- `target-fast/`: **5.14 GiB / 0 duplicate** (was 5.31 GiB before final sweep)
- `target-canonical/`: **1.22 GiB / 0 duplicate**
- `_archmeld_temp`: ~2 MiB from the verification lane (root kept)
- F: free: **164.94 GiB** (was ~150.5 GiB before this cleanup)
- C: free: **14 GiB** (unchanged; no user toolchain/cache touched)

## Verification

- `python tooling/clean_workspace.py --target-root target-canonical --only-target --apply`
  and target-fast pass: 0 errors.
- Legacy tree/temp removal: junction-safe `remove_path`, manifest first.
- `python tooling/test_lane.py --lane core --check-budget`: exit 0, 333.1 s
  after cleanup (validates remaining `target-fast` artifacts).
- `check_architecture_debt.py --check` / `check_surface_effects.py --check`
  remain green; repository working tree only adds this evidence directory.

## Remaining (structural, not disk debris)

- Per-snapshot full graph rows and payload/index representation compression
  need the planned graph-segment / schema refactor.
- Default retention stays opt-in: `archmeld storage prune --snapshots-keep N
  --apply` plus `archmeld storage gc --apply`.
