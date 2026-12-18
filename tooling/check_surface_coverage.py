#!/usr/bin/env python3
"""Check that every public read surface is classified.

Read-only routes must appear in `docs/archmeld/contracts/surface-coverage.json`;
MCP tools/inspect kinds and CLI read commands must match the code exactly.
Writes are intentionally out of scope: the guard only prevents a read from
being added without an explicit MCP/CLI/HTTP classification.
"""
from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CONTRACT = ROOT / "docs" / "archmeld" / "contracts" / "surface-coverage.json"
MCP = ROOT / "crates" / "archmeld-api" / "src" / "mcp.rs"
ROUTER = ROOT / "crates" / "archmeld-api" / "src" / "lib.rs"
SPEC = ROOT / "crates" / "archmeld-api" / "src" / "spec.rs"


def const_strings(path: Path, name: str) -> list[str]:
    text = path.read_text(encoding="utf-8")
    match = re.search(
        rf"const {name}: &\[&str\] = &\[(.*?)\];", text, re.S
    )
    if not match:
        raise SystemExit(f"missing constant {name} in {path}")
    return re.findall(r'"([^"]+)"', match.group(1))


def cli_commands(path: Path) -> set[str]:
    text = path.read_text(encoding="utf-8")
    match = re.search(r"pub\(crate\) enum Commands \{(.*?)\n\}", text, re.S)
    if not match:
        raise SystemExit(f"missing Commands enum in {path}")
    names = re.findall(r"^\s{4}([A-Z][A-Za-z0-9]*)\(", match.group(1), re.M)
    return {
        re.sub(r"(?<!^)(?=[A-Z])", "-", name).lower() for name in names
    }


def router_operations(path: Path) -> set[tuple[str, str]]:
    text = path.read_text(encoding="utf-8")
    start = text.index("Router::new()")
    end = text.index(".layer(middleware", start)
    block = text[start:end]
    operations: set[tuple[str, str]] = set()
    cursor = 0
    while True:
        index = block.find(".route(", cursor)
        if index < 0:
            break
        quote_start = block.find('"', index)
        quote_end = block.find('"', quote_start + 1)
        route = block[quote_start + 1 : quote_end]
        next_route = block.find(".route(", quote_end)
        segment = block[quote_end : next_route if next_route >= 0 else len(block)]
        for method in re.findall(r"\b(get|post|put|delete|patch)\(", segment):
            operations.add((method.upper(), route))
        cursor = quote_end
    return operations


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    del args

    coverage = json.loads(CONTRACT.read_text(encoding="utf-8"))
    expected_tools = coverage["mcp_tools"]
    expected_kinds = coverage["mcp_inspect_kinds"]
    expected_cli = set(coverage["cli_read_commands"])
    read_ops = {
        (entry["method"].upper(), entry["path"])
        for entry in coverage["http_read_operations"]
    }

    tools = const_strings(MCP, "IMPLEMENTED_TOOLS")
    kinds = const_strings(MCP, "IMPLEMENTED_INSPECT_KINDS")
    commands = cli_commands(SPEC)
    operations = router_operations(ROUTER)

    errors: list[str] = []
    if tools != expected_tools:
        errors.append(f"MCP tools drift: code={tools} coverage={expected_tools}")
    if kinds != expected_kinds:
        errors.append(f"inspect kinds drift: code={kinds} coverage={expected_kinds}")
    missing_cli = sorted(expected_cli - commands)
    if missing_cli:
        errors.append(f"CLI read commands missing from spec: {missing_cli}")

    missing_routes = sorted(read_ops - operations)
    if missing_routes:
        errors.append(f"coverage lists routes that are not in the router: {missing_routes}")
    unclassified = sorted(
        operation
        for operation in operations
        if operation[0] == "GET" and operation not in read_ops
    )
    if unclassified:
        errors.append(f"GET routes not classified as read: {unclassified}")

    if errors:
        for error in errors:
            print(f"FAIL {error}")
        return 1
    print(
        json.dumps(
            {
                "status": "passed",
                "mcp_tools": len(tools),
                "inspect_kinds": len(kinds),
                "cli_read_commands": len(expected_cli),
                "http_read_operations": len(read_ops),
                "router_operations": len(operations),
            },
            ensure_ascii=False,
        )
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
