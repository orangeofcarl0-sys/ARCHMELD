# .NET test PATH leak — 2026-12-02

## Symptom

The user-level `Path` had 424 entries and 31,299 characters. 399 of them were
dead `...\.dotnet\tools` paths; new shells in an unrelated Godot project failed
their startup checks once the Windows environment block grew too large.

## Root cause

Four ARCHMELD C# test paths set `DOTNET_CLI_HOME` to a per-run temporary
directory. On first run the .NET SDK appends `<DOTNET_CLI_HOME>/.dotnet/tools`
to the *persistent user PATH* unless `DOTNET_ADD_GLOBAL_TOOLS_TO_PATH=false`.
The temporary directory is deleted after the test; the PATH entry remains. The
random directory suffix defeats ordinary de-duplication.

Before the fix: 424 entries / 31,299 chars (340 under `_archmeld_temp`, 57 under
the user temp directory, 2 under `<path> After removing the 399 dead
entries: 25 entries / 1,081 chars. The live `<path><identity>\.dotnet\tools` entry
and all non-`.dotnet\tools` entries were kept.

## Fix

- `crates/archmeld-core/tests/support/mod.rs` owns `dotnet_cli_env(home)`, which
  returns `DOTNET_CLI_HOME` together with
  `DOTNET_ADD_GLOBAL_TOOLS_TO_PATH=false`. `with_dotnet_path_guard` also covers
  commands that use the real home (for example `dotnet --version` probes).
- All five C# test entry points use the helper; no test constructs
  `DOTNET_CLI_HOME` by hand.
- `crates/archmeld-core/tests/dotnet_path_guard.rs` fails if a future test adds a
  raw `DOTNET_CLI_HOME` outside the helper, and asserts the helper's pair.
- `tooling/dotnet_path.py` audits and prunes already-leaked entries. It is
  dry-run by default, only removes dead `.dotnet\tools` entries under explicit
  `--root`s, writes a JSON backup before `apply`, and verifies the write.

## Local remediation performed

```
py -3.11 tooling/dotnet_path.py apply \
  --root <path><identity><temp> \
  --root <path> \
  --root <path>
```

Backup (not in the repository):
`<path><identity>\AppData\Local\ARCHMELD\path-backups\user-path-20261202T080545Z.json`
(sha256 `d74c6e9e21105b6be4dc3d8ea24f7012b131390fd9b648481f2bca9d6c30e744`).
`RESULT.json` records the before/after hashes and counts.

Existing terminals keep their inherited PATH; open a new terminal after the
broadcast (or sign out) to observe the reduced value.

## Verify

```
cargo test -p archmeld-core --test dotnet_path_guard
py -3.11 tooling/dotnet_path.py audit --root <path> --root <archmeld-temp>
```

A controlled `dotnet build` with a brand-new `DOTNET_CLI_HOME`, the guard set,
and a byte-identical user Path before/after confirmed the mechanism, not just the
helper's presence. `dotnet-path-fast-lane-2026-12-02b` passed with exit 0.
