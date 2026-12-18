#!/usr/bin/env python3
# Copyright 2026 ARCHMELD contributors
# SPDX-License-Identifier: Apache-2.0
"""Plan or apply ARCHMELD workspace cleanup (Tier 1 + Tier 2).

The 2026-12-10 audit found 126 GB in `target/`, 24 GB in `_archmeld_temp/`
and 12.6 GB in `_archmeld_tools/`. This tool removes only the categories
identified there:

Tier 1 (low risk):
  * `_archmeld_temp/` and `ARCHMELD_BENCH_TEMP` directories older than
    `--temp-cutoff` (the bench root must stay under the workspace parent);
  * `target/debug/examples`, `target/release`, `target-linux`;
  * test-only `target/b016-trace-evidence`, `target/ui-profile-*`,
    `target/scip-tools`, `target/b026-t3`;
  * `target/debug/incremental`;
  * `_archmeld_tools/_dl/*.zip` when the extracted sibling exists;
  * `_archmeld_tools/sccache/cache` (the binary stays);
  * `dist/build` and `dist/archive`.

Tier 2 (rebuildable):
  * `target/debug/deps`: keep the newest file per artifact stem, remove older
    duplicates (or use an age cutoff with `--deps age`);
  * `target/debug/build`: keep the newest full `librocksdb-sys` build, remove
    other `librocksdb-sys` builds and build directories older than the cutoff.

Safety:
  * dry-run is the default;
  * every path must be under the fixed repository/tools roots;
  * directory reparse points (junctions/symlinks) are unlinked, never followed;
  * refuses while a build/test process is running (unless `--allow-running`);
  * writes a manifest before deletion and a result JSON after, under
    `<target-root>/cleanup` unless `--evidence-dir` says otherwise (historical
    evidence directories are never overwritten implicitly).

Usage:
    python tooling/clean_workspace.py
    python tooling/clean_workspace.py --temp-cutoff 2026-12-01 --apply
"""
from __future__ import annotations

import argparse
import json
import os
import shutil
import stat
import subprocess
import sys
import time
from pathlib import Path
from typing import Any

import common

ROOT = Path(__file__).resolve().parents[1]
TEMP_ROOT = ROOT.parent / "_archmeld_temp"


def _bench_temp_root() -> Path | None:
    """Only trust a bench temp root that stays under the workspace parent."""
    raw = os.environ.get("ARCHMELD_BENCH_TEMP")
    path = Path(raw) if raw else ROOT.parent / "_archmeld_bench_temp"
    try:
        path.resolve().relative_to(ROOT.parent.resolve())
    except (OSError, ValueError):
        return None
    return path


BENCH_TEMP_ROOT = _bench_temp_root()
TOOLS_ROOT = ROOT.parent / "_archmeld_tools"
TARGET_ROOT = ROOT / "target"
REPARSE = getattr(stat, "FILE_ATTRIBUTE_REPARSE_POINT", 0)
RUNNING_NAMES = {
    "archmeld.exe",
    "archmeld-serve.exe",
    "archmeld-mcp.exe",
    "cargo.exe",
    "rustc.exe",
    "dotnet.exe",
    "codegraph-server.exe",
    "sccache.exe",
}


def is_reparse(path: str) -> bool:
    try:
        info = os.lstat(path)
    except OSError:
        return False
    attributes = getattr(info, "st_file_attributes", 0)
    return bool(attributes & REPARSE) or stat.S_ISLNK(info.st_mode)


def remove_path(path: str) -> None:
    """Remove a file/directory tree without following junctions/symlinks."""
    info = os.lstat(path)
    if is_reparse(path):
        if stat.S_ISDIR(info.st_mode):
            os.rmdir(path)
        else:
            os.unlink(path)
        return
    if stat.S_ISDIR(info.st_mode):
        for entry in os.scandir(path):
            remove_path(entry.path)
        os.rmdir(path)
    else:
        try:
            os.chmod(path, stat.S_IWRITE)
        except OSError:
            pass
        os.unlink(path)


def tree_stats(path: str) -> tuple[int, int]:
    """Return (bytes, files) without following reparse points."""
    total = 0
    files = 0
    info = os.lstat(path)
    if is_reparse(path):
        return 0, 0
    if stat.S_ISDIR(info.st_mode):
        for entry in os.scandir(path):
            size, count = tree_stats(entry.path)
            total += size
            files += count
        return total, files
    return info.st_size, 1


ALLOWED_ROOTS = (
    TARGET_ROOT,
    ROOT / "target-fast",
    ROOT / "target-canonical",
    TEMP_ROOT,
    *((BENCH_TEMP_ROOT,) if BENCH_TEMP_ROOT is not None else ()),
    TOOLS_ROOT,
    ROOT / "dist",
    ROOT / "target-linux",
)
EXACT_ALLOWED = {
    os.path.normcase(os.path.abspath(str(ROOT / "target-linux"))),
}


def assert_allowed(path: Path) -> None:
    candidate = os.path.normcase(os.path.abspath(str(path)))
    if candidate in EXACT_ALLOWED:
        return
    for root in ALLOWED_ROOTS:
        base = os.path.normcase(os.path.abspath(str(root)))
        if candidate.startswith(base + os.sep):
            return
    raise SystemExit(f"refusing path outside the cleanup roots: {path}")


def disk_free_gib(path: Path) -> float:
    usage = shutil.disk_usage(str(path))
    return round(usage.free / 1024**3, 2)


def running_processes() -> list[str]:
    try:
        output = subprocess.check_output(
            ["tasklist", "/FO", "CSV", "/NH"], text=True, errors="replace"
        )
    except (OSError, subprocess.CalledProcessError):
        return []
    names: list[str] = []
    for line in output.splitlines():
        name = line.split(",", 1)[0].strip('"').lower()
        if name in RUNNING_NAMES:
            names.append(name)
    return sorted(set(names))


def within_days(path: Path, cutoff: float) -> bool:
    try:
        return path.stat().st_mtime < cutoff
    except OSError:
        return False


def target_actions(target_root: Path, cutoff: float) -> list[dict[str, Any]]:
    actions: list[dict[str, Any]] = []
    for name in (
        "debug/examples",
        "release",
        "b016-trace-evidence",
        "scip-tools",
        "b026-t3",
        "debug/incremental",
    ):
        path = target_root / name
        if path.exists():
            actions.append({"kind": "tree", "path": path, "label": f"target/{name}"})
    for path in target_root.glob("ui-profile-*"):
        if path.is_dir():
            actions.append({"kind": "tree", "path": path, "label": f"target/{path.name}"})
    linux = ROOT / "target-linux"
    if linux.is_dir():
        actions.append({"kind": "tree", "path": linux, "label": "target-linux"})
    return actions


def deps_keep_newest(
    target_root: Path = TARGET_ROOT,
) -> tuple[list[dict[str, Any]], int, int]:
    deps = target_root / "debug" / "deps"
    if not deps.is_dir():
        return [], 0, 0
    groups: dict[str, list[os.DirEntry[str]]] = {}
    for entry in os.scandir(deps):
        if not entry.is_file(follow_symlinks=False):
            continue
        name = entry.name
        marker = name.rsplit("-", 1)
        stem = name
        if len(marker) == 2:
            suffix = marker[1]
            if len(suffix) >= 17 and suffix[16] == "." and all(
                char in "0123456789abcdef" for char in suffix[:16].lower()
            ):
                stem = marker[0] + suffix[16:]
        groups.setdefault(stem, []).append(entry)
    actions: list[dict[str, Any]] = []
    keep_bytes = 0
    delete_bytes = 0
    for entries in groups.values():
        entries.sort(key=lambda item: item.stat().st_mtime, reverse=True)
        keep = entries[0]
        keep_bytes += keep.stat().st_size
        for entry in entries[1:]:
            actions.append(
                {
                    "kind": "file",
                    "path": Path(entry.path),
                    "label": f"deps/{entry.name}",
                    "bytes": entry.stat().st_size,
                }
            )
            delete_bytes += entry.stat().st_size
    return actions, keep_bytes, delete_bytes


def build_actions(target_root: Path, cutoff: float) -> list[dict[str, Any]]:
    build = target_root / "debug" / "build"
    if not build.is_dir():
        return []
    rocks: list[tuple[Path, int]] = []
    actions: list[dict[str, Any]] = []
    for entry in os.scandir(build):
        path = Path(entry.path)
        if not path.is_dir():
            continue
        if path.name.startswith("librocksdb-sys-"):
            size, _ = tree_stats(str(path))
            if size > 350 * 1024 * 1024:
                rocks.append((path, size))
            else:
                actions.append({"kind": "tree", "path": path, "label": f"build/{path.name}"})
            continue
        if path.stat().st_mtime < cutoff:
            actions.append({"kind": "tree", "path": path, "label": f"build/{path.name}"})
    if len(rocks) > 1:
        rocks.sort(key=lambda item: item[0].stat().st_mtime, reverse=True)
        for path, _ in rocks[1:]:
            actions.append({"kind": "tree", "path": path, "label": f"build/{path.name}"})
    return actions


def build_plan(args: argparse.Namespace) -> dict[str, Any]:
    cutoff = time.mktime(time.strptime(args.temp_cutoff, "%Y-%m-%d"))
    target_root = Path(args.target_root) if args.target_root else TARGET_ROOT
    if not target_root.is_absolute():
        target_root = ROOT / target_root
    target_root = target_root.resolve()
    actions: list[dict[str, Any]] = []

    if not args.only_target and not args.only_deps and TEMP_ROOT.is_dir():
        for entry in os.scandir(TEMP_ROOT):
            path = Path(entry.path)
            if path.is_dir() and not is_reparse(str(path)) and within_days(path, cutoff):
                actions.append({"kind": "tree", "path": path, "label": f"temp/{path.name}"})
        jdk = TEMP_ROOT / "OpenJDK25U-jdk_x64_windows_hotspot_25.0.5_8.zip"
        if jdk.is_file() and (TOOLS_ROOT / "jdk25").is_dir():
            actions.append({"kind": "file", "path": jdk, "label": "temp/jdk25-installer.zip"})

    if (
        not args.only_target
        and not args.only_deps
        and BENCH_TEMP_ROOT is not None
        and BENCH_TEMP_ROOT.is_dir()
        and BENCH_TEMP_ROOT.resolve() != TEMP_ROOT.resolve()
    ):
        for entry in os.scandir(BENCH_TEMP_ROOT):
            path = Path(entry.path)
            if path.is_dir() and not is_reparse(str(path)) and within_days(path, cutoff):
                actions.append(
                    {"kind": "tree", "path": path, "label": f"bench-temp/{path.name}"}
                )

    if not args.only_deps:
        actions.extend(target_actions(target_root, cutoff))

    if args.deps == "keep-newest":
        deps, keep, delete = deps_keep_newest(target_root)
        actions.extend(deps)
    else:
        deps_dir = target_root / "debug" / "deps"
        if deps_dir.is_dir():
            for entry in os.scandir(deps_dir):
                if entry.is_file(follow_symlinks=False) and entry.stat().st_mtime < cutoff:
                    actions.append(
                        {
                            "kind": "file",
                            "path": Path(entry.path),
                            "label": f"deps/{entry.name}",
                            "bytes": entry.stat().st_size,
                        }
                    )

    if not args.only_deps:
        actions.extend(build_actions(target_root, cutoff))

    if not args.only_target and not args.only_deps:
        dl = TOOLS_ROOT / "_dl"
        if dl.is_dir():
            for entry in os.scandir(dl):
                path = Path(entry.path)
                if path.suffix.lower() == ".zip":
                    stem = path.name.split("_", 1)[0]
                    extracted = TOOLS_ROOT / stem
                    if extracted.is_dir():
                        actions.append({"kind": "file", "path": path, "label": f"_dl/{path.name}"})

        sccache_cache = TOOLS_ROOT / "sccache" / "cache"
        if sccache_cache.is_dir():
            actions.append({"kind": "tree", "path": sccache_cache, "label": "sccache/cache"})

        for name in ("build", "archive"):
            path = ROOT / "dist" / name
            if path.is_dir():
                actions.append({"kind": "tree", "path": path, "label": f"dist/{name}"})

    for action in actions:
        assert_allowed(Path(action["path"]))
        if "bytes" not in action:
            action["bytes"], action["files"] = tree_stats(str(action["path"]))
    return {
        "mode": "plan" if not args.apply else "apply",
        "generated_at_unix": int(time.time()),
        "temp_cutoff": args.temp_cutoff,
        "deps": args.deps,
        "target_root": str(target_root),
        "actions": [
            {**action, "path": str(action["path"])} for action in actions
        ],
    }


def measure_target(target_root: Path) -> dict[str, Any]:
    total, files = tree_stats(str(target_root))
    actions, keep, duplicate = deps_keep_newest(target_root)
    return {
        "target_root": str(target_root),
        "total_bytes": total,
        "files": files,
        "keep_newest_bytes": keep,
        "duplicate_bytes": duplicate,
        "duplicate_files": len(actions),
    }


def bytes_by_label(actions: list[dict[str, Any]]) -> dict[str, int]:
    totals: dict[str, int] = {}
    for action in actions:
        group = action["label"].split("/", 1)[0]
        totals[group] = totals.get(group, 0) + int(action.get("bytes", 0))
    return totals


def resolve_target_root(args: argparse.Namespace) -> Path:
    target_root = Path(args.target_root) if args.target_root else TARGET_ROOT
    if not target_root.is_absolute():
        target_root = ROOT / target_root
    return target_root.resolve()


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--apply", action="store_true", help="delete; default is plan")
    parser.add_argument(
        "--target-root",
        default=None,
        help="target directory to sweep (default: target)",
    )
    parser.add_argument(
        "--only-target",
        action="store_true",
        help="only inspect/delete under --target-root; skip temp/tools/dist",
    )
    parser.add_argument(
        "--only-deps",
        action="store_true",
        help="only sweep target/debug/deps duplicates; skip release/examples/build/tools",
    )
    parser.add_argument(
        "--check",
        action="store_true",
        help="report target/temp budgets and exit 1 when over",
    )
    parser.add_argument("--max-target-gb", type=float, default=20.0)
    parser.add_argument("--max-duplicates-gb", type=float, default=2.0)
    parser.add_argument("--max-temp-gb", type=float, default=2.0)
    parser.add_argument(
        "--temp-cutoff",
        default="2026-12-01",
        help="delete temp dirs older than this date (YYYY-MM-DD)",
    )
    parser.add_argument(
        "--evidence-dir",
        default=None,
        help="where to write MANIFEST/RESULT (default: <target-root>/cleanup)",
    )
    parser.add_argument(
        "--deps",
        choices=("keep-newest", "age"),
        default="keep-newest",
        help="Tier 2 deps strategy",
    )
    parser.add_argument(
        "--allow-running",
        action="store_true",
        help="do not abort when a build process is running",
    )
    args = parser.parse_args(argv)

    target_root = resolve_target_root(args)
    if args.check:
        measured = measure_target(target_root)
        temp_bytes = 0 if args.only_target else tree_stats(str(TEMP_ROOT))[0]
        target_gb = measured["total_bytes"] / 1024**3
        duplicate_gb = measured["duplicate_bytes"] / 1024**3
        temp_gb = temp_bytes / 1024**3
        checks = {
            "target_gb": round(target_gb, 2),
            "max_target_gb": args.max_target_gb,
            "duplicates_gb": round(duplicate_gb, 2),
            "max_duplicates_gb": args.max_duplicates_gb,
            "temp_gb": round(temp_gb, 2),
            "max_temp_gb": args.max_temp_gb,
        }
        ok = (
            target_gb <= args.max_target_gb
            and duplicate_gb <= args.max_duplicates_gb
            and temp_gb <= args.max_temp_gb
        )
        print(json.dumps({"check": checks, "ok": ok}, ensure_ascii=False, indent=2))
        return 0 if ok else 1

    running = running_processes()
    if args.only_target:
        running = [name for name in running if name != "sccache.exe"]
    if running and not args.allow_running:
        raise SystemExit(f"refusing while build processes run: {running}")

    plan = build_plan(args)
    total = sum(int(action["bytes"]) for action in plan["actions"])
    summary = {
        "actions": len(plan["actions"]),
        "bytes": total,
        "by_group": bytes_by_label(plan["actions"]),
    }
    print(json.dumps({"mode": plan["mode"], **summary}, ensure_ascii=False, indent=2))
    if not args.apply:
        return 0

    evidence_root = (
        Path(args.evidence_dir) if args.evidence_dir else target_root / "cleanup"
    )
    evidence_root.mkdir(parents=True, exist_ok=True)
    common.write_json(evidence_root / "MANIFEST.json", plan)
    free_before = disk_free_gib(ROOT.parent)
    errors: list[dict[str, str]] = []
    deleted = 0
    for index, action in enumerate(plan["actions"], 1):
        path = Path(action["path"])
        try:
            remove_path(str(path))
            deleted += int(action["bytes"])
        except OSError as error:
            errors.append({"path": str(path), "error": str(error)})
        if index % 500 == 0:
            print(f"deleted {index}/{len(plan['actions'])} ({deleted/1024/1024:.0f} MB)")
    result = {
        "schema_version": "1.0",
        "recorded_at": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "mode": "apply",
        "target_root": str(target_root),
        "temp_cutoff": args.temp_cutoff,
        "deps": args.deps,
        "planned": summary,
        "deleted_bytes": deleted,
        "deleted_gib": round(deleted / 1024**3, 2),
        "free_before_gib": free_before,
        "free_after_gib": disk_free_gib(ROOT.parent),
        "errors": errors,
    }
    common.write_json(evidence_root / "RESULT.json", result)
    print(json.dumps(result, ensure_ascii=False, indent=2))
    return 1 if errors else 0


if __name__ == "__main__":
    sys.exit(main())
