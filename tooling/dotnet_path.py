#!/usr/bin/env python3
# Copyright 2026 ARCHMELD contributors
# SPDX-License-Identifier: Apache-2.0
"""Audit and prune dead .NET global-tools entries from the user PATH.

The .NET SDK appends ``<DOTNET_CLI_HOME>/.dotnet/tools`` to the persistent user
PATH on first run unless ``DOTNET_ADD_GLOBAL_TOOLS_TO_PATH=false``. A test that
points ``DOTNET_CLI_HOME`` at a temporary directory therefore leaves one dead
entry behind per run; hundreds of such entries eventually overflow the Windows
environment block and break unrelated programs.

This tool removes only entries that are all of:

* a ``.dotnet\\tools`` path (either slash style),
* no longer an existing directory, and
* inside a root supplied with ``--root`` (or ``ARCHMELD_TEMP`` / the system
  temporary directory by default).

It never touches a live entry, a non-``.dotnet\\tools`` entry, or a dead entry
outside those roots. Dry-run is the default. ``--apply`` writes a JSON backup
(including the raw value and registry type) before changing anything and
broadcasts ``WM_SETTINGCHANGE`` afterwards. ``--restore`` puts a backup back.

Usage:
    python tooling/dotnet_path.py audit
    python tooling/dotnet_path.py audit --root <path> --json
    python tooling/dotnet_path.py apply --root <path>
    python tooling/dotnet_path.py restore %LOCALAPPDATA%/ARCHMELD/path-backups/user-path-....json
"""
from __future__ import annotations

import argparse
import ctypes
import json
import os
import sys
import tempfile
import time
from pathlib import Path
from typing import Any, Iterable

import common

REGISTRY_KEY = "Environment"
VALUE_NAME = "Path"
SUFFIX = "\\.dotnet\\tools"
REG_SZ = 1
REG_EXPAND_SZ = 2
TYPE_NAMES = {REG_SZ: "REG_SZ", REG_EXPAND_SZ: "REG_EXPAND_SZ"}


def windows_only() -> Any:
    if os.name != "nt":
        raise SystemExit("dotnet_path.py only manages the Windows user PATH")
    import winreg

    return winreg


def read_user_path() -> tuple[str, int]:
    winreg = windows_only()
    with winreg.OpenKey(
        winreg.HKEY_CURRENT_USER, REGISTRY_KEY, 0, winreg.KEY_READ
    ) as key:
        value, kind = winreg.QueryValueEx(key, VALUE_NAME)
    if not isinstance(value, str):
        raise SystemExit(f"{REGISTRY_KEY}\\{VALUE_NAME} is not a string")
    if kind not in TYPE_NAMES:
        raise SystemExit(
            f"{REGISTRY_KEY}\\{VALUE_NAME} has unsupported type {kind}; refusing"
        )
    return value, kind


def write_user_path(value: str, kind: int) -> None:
    winreg = windows_only()
    with winreg.OpenKey(
        winreg.HKEY_CURRENT_USER, REGISTRY_KEY, 0, winreg.KEY_SET_VALUE
    ) as key:
        winreg.SetValueEx(key, VALUE_NAME, 0, kind, value)
    broadcast_environment_change()


def broadcast_environment_change() -> bool:
    """Tell Explorer and new shells that the environment changed.

    Existing terminals keep their inherited copy; the caller must open a new
    one to observe the new PATH.
    """
    user32 = ctypes.windll.user32
    result = ctypes.c_size_t()
    sent = user32.SendMessageTimeoutW(
        0xFFFF,  # HWND_BROADCAST
        0x001A,  # WM_SETTINGCHANGE
        0,
        "Environment",
        0x0002,  # SMTO_ABORTIFHUNG
        5000,
        ctypes.byref(result),
    )
    return bool(sent)


def normalize(entry: str) -> str:
    return entry.replace("/", "\\").rstrip("\\")


def is_dotnet_tools(entry: str) -> bool:
    return normalize(entry).lower().endswith(SUFFIX)


def is_dead(entry: str) -> bool:
    return not Path(normalize(entry)).is_dir()


def normalized_path(value: str | Path) -> str:
    return os.path.normcase(os.path.normpath(str(value)))


def under_any_root(entry: str, roots: Iterable[Path]) -> bool:
    entry_n = normalized_path(normalize(entry))
    for root in roots:
        root_n = normalized_path(root)
        if entry_n == root_n or entry_n.startswith(root_n + "\\"):
            return True
    return False


def default_roots() -> list[Path]:
    candidates = [Path(tempfile.gettempdir())]
    for name in ("TEMP", "TMP", "ARCHMELD_TEMP"):
        value = os.environ.get(name)
        if value:
            candidates.append(Path(value))
    local = os.environ.get("LOCALAPPDATA")
    if local:
        candidates.append(Path(local) / "Temp")
    seen: set[str] = set()
    roots: list[Path] = []
    for candidate in candidates:
        key = normalized_path(candidate)
        if key not in seen:
            seen.add(key)
            roots.append(candidate)
    return roots


def plan(value: str, roots: Iterable[Path]) -> dict[str, Any]:
    entries = value.split(";")
    kept: list[str] = []
    removed: list[dict[str, Any]] = []
    for index, entry in enumerate(entries):
        if entry and is_dotnet_tools(entry) and is_dead(entry) and under_any_root(
            entry, roots
        ):
            removed.append({"index": index, "entry": entry})
        else:
            kept.append(entry)
    new_value = ";".join(kept)
    return {
        "before": summarize(value),
        "after": summarize(new_value),
        "removed_count": len(removed),
        "removed": removed,
        "kept_count": len(kept),
        "new_value": new_value,
    }


def summarize(value: str) -> dict[str, Any]:
    return {
        "chars": len(value),
        "entries": len(value.split(";")),
        "sha256": common.sha256_text(value),
    }


def backup(value: str, kind: int, result: dict[str, Any], directory: Path) -> Path:
    stamp = time.strftime("%Y%m%dT%H%M%SZ", time.gmtime())
    path = directory / f"user-path-{stamp}.json"
    payload = {
        "schema_version": "1.0",
        "captured_at_unix": int(time.time()),
        "registry_key": f"HKCU\\{REGISTRY_KEY}",
        "value_name": VALUE_NAME,
        "value_type": TYPE_NAMES[kind],
        "value_type_code": kind,
        "raw": value,
        **result,
    }
    common.write_json(path, payload)
    return path


def restore(path: Path) -> int:
    payload = common.read_json(path)
    value = payload.get("raw")
    kind = payload.get("value_type_code")
    if not isinstance(value, str) or kind not in TYPE_NAMES:
        raise SystemExit(f"{path} is not a Path backup produced by this tool")
    before = summarize(read_user_path()[0])
    write_user_path(value, kind)
    after = summarize(read_user_path()[0])
    print(
        json.dumps(
            {
                "restored": str(path),
                "before": before,
                "after": after,
                "matches_backup": after["sha256"] == summarize(value)["sha256"],
            },
            ensure_ascii=False,
            indent=2,
        )
    )
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)

    audit = sub.add_parser("audit", help="show what would be removed")
    audit.add_argument(
        "--root",
        action="append",
        type=Path,
        default=None,
        help="only remove dead entries under this root (repeatable)",
    )
    audit.add_argument("--json", action="store_true", help="JSON result")

    apply = sub.add_parser("apply", help="back up and remove the dead entries")
    apply.add_argument(
        "--root",
        action="append",
        type=Path,
        default=None,
        help="only remove dead entries under this root (repeatable)",
    )
    apply.add_argument(
        "--backup-dir",
        type=Path,
        default=None,
        help="default: %%LOCALAPPDATA%%\\ARCHMELD\\path-backups",
    )
    apply.add_argument("--json", action="store_true", help="JSON result")

    restore_parser = sub.add_parser("restore", help="restore a backup")
    restore_parser.add_argument("backup", type=Path)

    args = parser.parse_args(argv)
    if args.command == "restore":
        return restore(args.backup)

    roots = args.root or default_roots()
    value, kind = read_user_path()
    result = plan(value, roots)
    result["roots"] = [str(root) for root in roots]
    result["value_type"] = TYPE_NAMES[kind]

    if args.command == "audit":
        result["mode"] = "dry-run"
        emit(result, args.json)
        return 0

    if result["removed_count"] == 0:
        result["mode"] = "no-change"
        emit(result, args.json)
        return 0

    backup_dir = args.backup_dir or (
        Path(os.environ.get("LOCALAPPDATA", str(Path.home())))
        / "ARCHMELD"
        / "path-backups"
    )
    backup_dir.mkdir(parents=True, exist_ok=True)
    backup_path = backup(value, kind, result, backup_dir)
    current, _ = read_user_path()
    if current != value:
        raise SystemExit(
            f"PATH changed while auditing; nothing written, rerun (backup at {backup_path})"
        )
    write_user_path(result["new_value"], kind)
    reread, _ = read_user_path()
    if reread != result["new_value"]:
        write_user_path(value, kind)
        raise SystemExit(
            f"write verification failed; restored the previous value from {backup_path}"
        )
    broadcast = broadcast_environment_change()
    result["mode"] = "applied"
    result["backup"] = str(backup_path)
    result["broadcast"] = broadcast
    result["after_write"] = summarize(reread)
    emit(result, args.json)
    return 0


def emit(result: dict[str, Any], as_json: bool) -> None:
    if as_json:
        public = {
            key: value
            for key, value in result.items()
            if key != "new_value"
        }
        print(json.dumps(public, ensure_ascii=False, indent=2))
        return
    print(f"mode: {result['mode']}")
    print(f"registry: HKCU\\{REGISTRY_KEY}\\{VALUE_NAME} ({result['value_type']})")
    print(f"before: {result['before']['entries']} entries, {result['before']['chars']} chars")
    print(f"after:  {result['after']['entries']} entries, {result['after']['chars']} chars")
    print(f"removed: {result['removed_count']} dead .dotnet\\tools entries")
    print(f"kept:    {result['kept_count']} entries")
    for item in result["removed"][:10]:
        print(f"  - [{item['index']}] {item['entry']}")
    if len(result["removed"]) > 10:
        print(f"  ... {len(result['removed']) - 10} more")
    if result.get("backup"):
        print(f"backup: {result['backup']}")
    if result.get("broadcast") is False:
        print("warning: WM_SETTINGCHANGE broadcast failed; open a new terminal after sign-in")


if __name__ == "__main__":
    sys.exit(main())
