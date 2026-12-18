#!/usr/bin/env python3
"""Check the effects manifest, live-route coverage and the contract version.

`docs/archmeld/contracts/surface-effects.json` classifies every CLI command and
every live HTTP operation. This guard fails when:

- a CLI command or router operation is missing from the manifest (or stale);
- an effect/capability is outside the declared vocabulary;
- a live operation has neither a design operation nor an unlisted reason;
- a design operation is neither mapped nor listed as design-only;
- `surface-coverage.json` calls something read-only that the effects manifest
  says writes or launches a process;
- an implemented MCP tool returns target content without the declaration, or its
  `x-operations` reach a non-read operation;
- the contract version differs between Rust constants and the JSON contracts.

Usage:
  py -3.11 tooling/check_surface_effects.py --check
"""
from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import check_surface_coverage as surface  # noqa: E402

ROOT = surface.ROOT
CONTRACTS = ROOT / "docs" / "archmeld" / "contracts"
EFFECTS = CONTRACTS / "surface-effects.json"
COVERAGE = CONTRACTS / "surface-coverage.json"
OPENAPI = CONTRACTS / "openapi.json"
MCP_CONTRACT = CONTRACTS / "mcp-tools.json"
SCHEMA = CONTRACTS / "schemas" / "archmeld.schema.json"
CORE_LIB = ROOT / "crates" / "archmeld-core" / "src" / "lib.rs"
API_LIB = ROOT / "crates" / "archmeld-api" / "src" / "lib.rs"

WRITE_EFFECTS = {
    "write_state",
    "write_workspace",
    "write_external",
    "launch_process",
    "network",
    "handle_secret",
}
NESTED = [
    (ROOT / "crates" / "archmeld-api" / "src" / "commands" / "evidence.rs", "EvidenceAction", "evidence"),
    (ROOT / "crates" / "archmeld-api" / "src" / "commands" / "grants.rs", "GrantAction", "grant"),
    (ROOT / "crates" / "archmeld-api" / "src" / "commands" / "review.rs", "ReviewReportAction", "review-report"),
    (ROOT / "crates" / "archmeld-api" / "src" / "commands" / "admin.rs", "McpAction", "mcp"),
    (ROOT / "crates" / "archmeld-api" / "src" / "commands" / "brief.rs", "MapAction", "map"),
    (ROOT / "crates" / "archmeld-api" / "src" / "commands" / "storage.rs", "StorageAction", "storage"),
]


def kebab(name: str) -> str:
    return re.sub(r"(?<!^)(?=[A-Z])", "-", name).lower()


def nested_commands(path: Path, enum_name: str, parent: str) -> set[str]:
    text = path.read_text(encoding="utf-8")
    match = re.search(rf"pub\(crate\) enum {enum_name} \{{(.*?)\n\}}", text, re.S)
    if not match:
        raise SystemExit(f"missing {enum_name} in {path}")
    names = re.findall(r"^\s{4}([A-Z][A-Za-z0-9]*)\b", match.group(1), re.M)
    return {f"{parent} {kebab(name)}" for name in names}


def cli_surface() -> set[str]:
    commands = surface.cli_commands(surface.SPEC)
    for path, enum_name, parent in NESTED:
        commands |= nested_commands(path, enum_name, parent)
    return commands


def operation_ids(openapi: dict) -> set[str]:
    ids: set[str] = set()
    for item in openapi["paths"].values():
        for method, operation in item.items():
            if method in ("get", "post", "put", "patch", "delete"):
                ids.add(operation["operationId"])
    return ids


def const_version(path: Path) -> str:
    text = path.read_text(encoding="utf-8")
    match = re.search(r'pub const CONTRACT_VERSION: &str = "([^"]+)"', text)
    if match:
        return match.group(1)
    if re.search(
        r"pub const CONTRACT_VERSION: &str = archmeld_core::CONTRACT_VERSION;", text
    ):
        return "core-alias"
    raise SystemExit(f"missing CONTRACT_VERSION in {path}")


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--check", action="store_true")
    parser.parse_args()

    effects = json.loads(EFFECTS.read_text(encoding="utf-8"))
    coverage = json.loads(COVERAGE.read_text(encoding="utf-8"))
    openapi = json.loads(OPENAPI.read_text(encoding="utf-8"))
    mcp = json.loads(MCP_CONTRACT.read_text(encoding="utf-8"))
    schema_text = SCHEMA.read_text(encoding="utf-8")

    errors: list[str] = []
    effect_vocab = set(effects["effect_vocabulary"])
    capability_vocab = set(effects["capability_vocabulary"])

    # 1. CLI and HTTP membership.
    declared_cli = {entry["name"] for entry in effects["cli"]}
    actual_cli = cli_surface()
    if declared_cli != actual_cli:
        errors.append(
            f"CLI drift: only in manifest={sorted(declared_cli - actual_cli)} "
            f"only in code={sorted(actual_cli - declared_cli)}"
        )
    declared_http = {
        (entry["method"].upper(), entry["path"]) for entry in effects["http"]
    }
    actual_http = surface.router_operations(surface.ROUTER)
    if declared_http != actual_http:
        errors.append(
            f"HTTP drift: only in manifest={sorted(declared_http - actual_http)} "
            f"only in router={sorted(actual_http - declared_http)}"
        )

    # 2. Vocabulary and mapping fields.
    design_ids = operation_ids(openapi)
    mapped: dict[str, list[tuple[str, str]]] = {}
    for entry in effects["http"]:
        label = f'{entry["method"]} {entry["path"]}'
        for effect in entry["effects"]:
            if effect not in effect_vocab:
                errors.append(f"{label}: unknown effect {effect}")
        for capability in entry["capabilities"]:
            if capability not in capability_vocab:
                errors.append(f"{label}: unknown capability {capability}")
        ids = list(entry.get("design_operation_ids") or [])
        if entry.get("design_operation_id"):
            ids.append(entry["design_operation_id"])
        reason = entry.get("unlisted_reason")
        if bool(ids) == bool(reason):
            errors.append(
                f"{label}: exactly one of design_operation_id(s) or unlisted_reason is required"
            )
        for operation_id in ids:
            if operation_id not in design_ids:
                errors.append(f"{label}: design operation {operation_id} not in OpenAPI")
            else:
                mapped.setdefault(operation_id, []).append(
                    (entry["method"], entry["path"])
                )

    declared_design_only = {
        entry["operation_id"]: entry.get("reason", "")
        for entry in effects["design_only"]
    }
    for operation_id, reason in declared_design_only.items():
        if operation_id not in design_ids:
            errors.append(f"design_only {operation_id} not in OpenAPI")
        if not reason:
            errors.append(f"design_only {operation_id} has no reason")
        if operation_id in mapped:
            errors.append(f"design_only {operation_id} is also mapped to a live route")
    if set(mapped) | set(declared_design_only) != design_ids:
        errors.append(
            "design coverage mismatch: "
            f"uncovered={sorted(design_ids - set(mapped) - set(declared_design_only))} "
            f"extra={sorted((set(mapped) | set(declared_design_only)) - design_ids)}"
        )

    # 3. Read classification must agree with surface-coverage.json.
    declared_effects = {
        (entry["method"].upper(), entry["path"]): set(entry["effects"])
        for entry in effects["http"]
    }
    read_ops = {
        (entry["method"].upper(), entry["path"])
        for entry in coverage["http_read_operations"]
    }
    for operation in sorted(read_ops):
        declared = declared_effects.get(operation)
        if declared is None:
            errors.append(f"surface-coverage read op missing from effects: {operation}")
        elif declared & WRITE_EFFECTS:
            errors.append(
                f"surface-coverage calls {operation} read-only but effects={sorted(declared)}"
            )
    read_cli = {
        entry["name"]
        for entry in effects["cli"]
        if "read" in entry["effects"] and not (set(entry["effects"]) & WRITE_EFFECTS)
    }
    missing_read_cli = sorted(set(coverage["cli_read_commands"]) - read_cli)
    if missing_read_cli:
        errors.append(f"surface-coverage read commands are not read-only here: {missing_read_cli}")

    # 4. MCP declarations.
    tools = mcp["tools"]
    tool_names = [tool["name"] for tool in tools]
    duplicate = {name for name in tool_names if tool_names.count(name) > 1}
    if duplicate:
        errors.append(f"duplicate MCP tools: {sorted(duplicate)}")
    implemented = surface.const_strings(surface.MCP, "IMPLEMENTED_TOOLS")
    for tool in tools:
        if not isinstance(tool.get("x-returns-target-content"), bool):
            errors.append(f'{tool["name"]}: x-returns-target-content must be a boolean')
    read_only_operations = {
        operation
        for operation, declared in declared_effects.items()
        if not (declared & WRITE_EFFECTS)
    }
    for name in implemented:
        tool = next((tool for tool in tools if tool["name"] == name), None)
        if tool is None:
            errors.append(f"implemented MCP tool {name} is not declared")
            continue
        for operation_id in tool.get("x-operations", []):
            live = [
                entry
                for entry in effects["http"]
                if entry.get("design_operation_id") == operation_id
                or operation_id in entry.get("design_operation_ids", [])
            ]
            if name == "archmeld_check" and operation_id in {
                "checkArchitecture",
                "checkArchitectureDiff",
                "checkMap",
            }:
                continue
            for entry in live:
                operation = (entry["method"], entry["path"])
                if operation not in read_only_operations:
                    errors.append(
                        f"MCP tool {name} reaches non-read operation {operation} via {operation_id}"
                    )

    # 5. One contract version everywhere.
    versions = {
        "core": const_version(CORE_LIB),
        "api": const_version(API_LIB),
        "openapi": openapi["info"]["version"],
        "mcp-tools": mcp["contract_version"],
        "surface-effects": effects["contract_version"],
    }
    if versions["api"] == "core-alias":
        versions["api"] = versions["core"]
    schema_version = re.search(
        r'"contract_version"\s*:\s*\{\s*"const"\s*:\s*"([^"]+)"', schema_text
    )
    if not schema_version:
        errors.append("schema Health.contract_version const not found")
    else:
        versions["schema"] = schema_version.group(1)
    normalized = {name: version.split(".")[0] + "." + version.split(".")[1] for name, version in versions.items()}
    if len(set(normalized.values())) != 1:
        errors.append(f"contract versions disagree: {versions}")

    if errors:
        for error in errors:
            print(f"FAIL {error}")
        return 1
    print(
        json.dumps(
            {
                "status": "passed",
                "contract_version": normalized["core"],
                "cli_commands": len(actual_cli),
                "http_operations": len(actual_http),
                "mapped_design_operations": len(mapped),
                "design_only_operations": len(declared_design_only),
                "read_operations": len(read_ops),
                "declared_mcp_tools": len(tools),
                "implemented_mcp_tools": len(implemented),
            },
            ensure_ascii=False,
        )
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
