# Workspace cleanup — Tier 1 + Tier 2 (2026-12-10)

## Why

The 2026-12-10 footprint audit found `target/` at 126.4 GB, `_archmeld_temp/`
at 24.2 GB and `_archmeld_tools/` at 12.6 GB. In `target/debug/deps`, 78.7 GB
was older duplicate artifact hashes; only the newest copy per artifact stem was
needed. The user approved Tier 1 + Tier 2 cleanup.

## Result

| Metric | Before | After |
|---|---:|---:|
| F: free | 49.47 GiB | **187.58 GiB** |
| `ARCHMELD-work/target` | 126,414 MB | **9,651 MB** |
| `_archmeld_temp` | 24,184 MB / 6,798 dirs | **97 MB / 112 dirs** |
| `_archmeld_tools` | 12,572 MB | **11,085 MB** |
| Deleted | — | **152.7 GB (142.22 GiB)** |
| Actions / errors | — | 19,546 / **0** |

`MANIFEST.json` lists every planned action with its path, size and file count.
`RESULT.json` records the applied totals, free-space deltas and errors.

## Removed

- `_archmeld_temp`: directories older than 2026-12-01 (self-analysis states,
  B016/B026/B031 scratch, `.tmp*` test dirs, NuGet/cargo-install temp, helper
  fixtures) and the duplicate JDK 25 installer.
- `target/debug/examples`, `target/release`, `target-linux`.
- Test-only `target/b016-trace-evidence`, `target/ui-profile-*`,
  `target/scip-tools`, `target/b026-t3`.
- `target/debug/incremental`.
- `target/debug/deps`: all but the newest file per artifact stem (Tier 2).
- `target/debug/build`: all build-script output except the newest full
  `librocksdb-sys` build (420 MB).
- `_archmeld_tools/sccache/cache` and the extracted-duplicate
  `_archmeld_tools/_dl/ghidra_*.zip`.
- `dist/build` and `dist/archive`; the release zips, VSIX, SBOM and SHA256SUMS
  were kept.

## Kept

- All tracked repository files, `.git`, `docs`, `crates` and `baseline`.
- `target/debug/deps` newest-per-stem set, `.fingerprint`, and one full RocksDB
  build, so Cargo can rebuild incrementally from a small base.
- Pinned tools (`llvm18`, `dotnet8`, `go`, JDKs, `rocksdb`, `ghidra`, fixtures).
- `dist` release artifacts.

## Safety

- `tooling/clean_workspace.py` refuses paths outside `target/`,
  `_archmeld_temp/`, `_archmeld_tools/`, `dist/` and `target-linux/`.
- Junction/symlink reparse points are unlinked, never followed. A live test
  confirmed an external junction target survived deletion of its parent.
- The run aborted if a build/test process was running; none were.
- The manifest was written before deletion and every action was size-recorded.

## Verification

- Fast lane after cleanup: `resource-cleanup-fast-lane-2026-12-10` (`--jobs 2`),
  **exit 0, 1,193 s (19m53s)**; logs in
  `baseline/logs/resource-cleanup-fast-lane-2026-12-10.*`.
- The reduced target rebuilt the fast-lane binaries from the kept newest
  artifacts + one RocksDB build. After verification `target` is 13,278 MB and
  F: free is **183.8 GiB** (still ~10% of the pre-cleanup target).

## Notes

- C: remains tight (9.6 GiB free); this cleanup targeted F:. The pinned GNU
  toolchain was auto-installed during the audit (1,435 MB), which corrected a
  stale `toolchains.lock.json` path but consumed C: space.
- `target/release`, `target-linux` and examples rebuild on demand;
  `_archmeld_temp` is scratch and will be recreated by tests.
