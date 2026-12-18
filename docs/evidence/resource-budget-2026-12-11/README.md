# Resource budget — Phase A/C/D1 (2026-12-11)

## Change set

- `[profile.test] debug = 0` (was 1); `dev` keeps full debuginfo.
- `test_lane.py`: `fast/core/server/parser` → `target-fast`; `full/evidence` →
  `target-canonical`; default `-j 2`; parser/full lanes use `--lib/--tests` to
  stop building examples; optional `--check-budget`.
- `cargo_test.py`: lane target defaults and fast-lane RocksDB/lld/sccache
  overrides; `build_helper` / `portable_env` set `RUSTUP_AUTO_INSTALL=0`;
  `doctor`/`lock_toolchains` fail closed instead of auto-installing.
- `install_sccache` cap 2G; `clean_workspace.py` accepts `--target-root`,
  `--only-target`, `--check` and budget thresholds.
- Fixture `TempDir` fields moved after `Store` (19 files) so Windows can delete
  the state directory; `support::tempdir` fails loud; self-analysis state is
  removed at exit unless `--keep-state`.
- Retention: delete `entities` and `index_runs` before snapshots; one
  transaction per candidate snapshot.

## Measurements

| Item | Before | After |
|---|---:|---:|
| 57 MB-class test binary | 60.4 MB (`debug=1`) | **30.9 MB (`debug=0`)** |
| core-only `target-fast` build | — | **2.33 GB / 68 exes** |
| fast lane target-fast (first) | 13.3 GB (old target) | **7.44 GB** |
| after keep-newest sweep | — | **4.77 GB / 0 duplicate** |
| second fast lane warm | 1,193 s post-cleanup | **428.5 s / 5.59 GB / 0.74 GB duplicates** |
| `_archmeld_temp` | 24.2 GB (pre-cleanup) | **176 MB / 229 dirs** |

## Verification

- `resource-budget-fast-lane-2026-12-11`: exit 0, 1,052 s; target-fast
  7.44 GB, 2.57 GB duplicates before sweep.
- `resource-budget-fast-lane-2-2026-12-11`: exit 0, **428.5 s**; target-fast
  **5.59 GB**, **0.74 GB duplicates**, `--check-budget` ok (limit 20/2/2).
- `resource-budget-fast-lane-3-2026-12-11` (after D2 Store changes): exit 0,
  **124.75 s**; target-fast **5.73 GB**, **0.86 GB duplicates**, budget ok.
- `resource-budget-fast-lane-4-2026-12-11` (D2 CLI, first run): exit 1 after a
  single `codegraph-server --lib` failure; an immediate `--lane server` rerun
  passed 4.8 s (the suite is timing-sensitive under load).
- `resource-budget-fast-lane-5-2026-12-11`: exit 0, **100.2 s**; target-fast
  **6.53 GB**, **1.24 GB duplicates**, `--check-budget` ok; this is the
  recorded D2 CLI rerun.
- `archmeld storage status --state ...`: reports page/WAL/CAS sizes and
  `journal_size_limit=64 MiB`; `storage compact` dry-run checkpoints the WAL.
- `check_surface_effects.py --check`: 36 CLI commands / 70 HTTP operations;
  `check_pack.py`: 13/14 groups, only the pre-existing AT067 not_run conflict.
- `clean_workspace --target-root target-fast --only-target --deps keep-newest
  --apply`: 2.67 GiB deleted, 0 errors; target-fast 4.77 GB, 0 duplicate.
- parser lane `--lane parser --jobs 2`: 125.9 s, exit 0; examples directory
  empty.
- `retention_deletes_entities_before_snapshot`: passed.
- Store `storage_stats_exposes_pages_wal_and_checkpoint`: passed
  (`journal_mode=wal`, `auto_vacuum=2`, `journal_size_limit>=64 MiB`).
- fail-closed probe: missing pinned toolchain raises
  `rustup toolchain install ...`; `RUSTUP_AUTO_INSTALL=0`.

## Core consolidation decision

64 of 66 `archmeld-core` test names are cited by `docs/`, `baseline/` or
`tooling/` (`--test NAME`). Merging them would break historical command paths
recorded as evidence, so the pilot is a **no-go**; the named targets stay. The
main size win comes from `debug=0`, target isolation and the duplicate sweep.

## Pending in this slice

- D2 `storage status|compact` CLI and contract/pack updates (Store checkpoint,
  journal limits and `storage_stats` are already implemented and tested).
- D3 runtime/audit/index-run retention, CAS GC CLI, migration 0022.
- Second fast lane after the sweep is complete: 428.5 s, 5.59 GB, 0.74 GB
  duplicates.
