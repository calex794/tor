#!/usr/bin/env python3
"""Compare governed HTTP registrations to the planning OpenAPI contract.

This is static inventory, not evidence that a feature is enabled or a route
was exercised. Never generate requests to the production site.
"""
from __future__ import annotations

import json
import re
from pathlib import Path

from check_ril_routes import CLASSIFIERS, ROOT, _reference, check

METHODS = frozenset({"get", "post", "put", "patch", "delete", "head", "options", "trace"})
PREFIX = "/api/v1/"


def operation_key(path: str, method: str) -> tuple[str, str]:
    # Preserve the distinction between ordinary and catch-all parameters.
    normalized = re.sub(r"\{(\*?)[^{}]+\}", r"{\1}", path)
    return normalized, method.upper()


def index(operations: set[tuple[str, str]]) -> dict[tuple[str, str], str]:
    result = {}
    for path, method in sorted(operations):
        key = operation_key(path, method)
        if key in result:
            raise ValueError(f"ambiguous normalized operation: {method} {path}")
        result[key] = path
    return result


def compare(registrations: set[tuple[str, str]], spec: dict) -> dict:
    paths = spec["paths"]
    if not isinstance(paths, dict) or not paths:
        raise ValueError("OpenAPI paths must be a nonempty object")
    api = {(p, m) for p, m in registrations if p.startswith(PREFIX)}
    contract = {
        (path, method.upper())
        for path, value in paths.items()
        if path.startswith(PREFIX)
        for method in value
        if method in METHODS
    }
    if not api or not contract:
        raise ValueError("missing registered or contracted API operations")
    registered = index(api)
    declared = index(contract)
    common = registered.keys() & declared.keys()
    return {
        "scope": "explicit route/method registrations, not runtime enablement",
        "route_operations": len(registrations),
        "route_paths": len({p for p, _ in registrations}),
        "api_operations": len(api),
        "api_paths": len({p for p, _ in api}),
        "contract_operations": len(contract),
        "matched": [
            {"method": method, "registered": registered[(p, method)],
             "contract": declared[(p, method)]}
            for p, method in sorted(common)
        ],
        "registered_only": [
            {"method": method, "path": registered[(p, method)]}
            for p, method in sorted(registered.keys() - declared.keys())
        ],
        "contract_only": [
            {"method": method, "path": declared[(p, method)]}
            for p, method in sorted(declared.keys() - registered.keys())
        ],
    }


def inventory(root: Path = ROOT) -> dict:
    problems = check(root)
    if problems:
        raise ValueError("route governance failed:\n" + "\n".join(problems))
    source = "\n".join((root / p).read_text(encoding="utf-8") for p in CLASSIFIERS)
    registered, _, problems = _reference(source)
    if problems:
        raise ValueError("\n".join(problems))
    spec = json.loads((root / "docs/contracts/openapi-v1.json").read_text(encoding="utf-8"))
    return compare(registered, spec)


if __name__ == "__main__":
    print(json.dumps(inventory(), indent=2, ensure_ascii=False))
