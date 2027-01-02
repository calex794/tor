"""Independent static reader for the build-time RIL declaration files."""
from __future__ import annotations

import re
from pathlib import Path

REGISTRY_DIR = Path("crates/route_intelligence/route_registry")
METHODS = frozenset({"GET", "POST", "PUT", "PATCH", "DELETE", "OPTIONS", "TRACE"})
KINDS = frozenset({"Exact", "Prefix"})
SURFACES = frozenset({"Page", "Api", "Service", "Static", "TrafficSurface::Admin", "TrafficSurface::Internal"})
AREAS = frozenset({
    "Auth", "Catalog", "Dashboard", "Reading", "Social", "System",
    "ProductArea::Admin", "ProductArea::Advertising", "ProductArea::Billing",
    "ProductArea::Mail", "ProductArea::Notifications", "ProductArea::Recommendations",
    "ProductArea::Marketplace", "ProductArea::Storage",
})
COSTS = frozenset({"Read", "Free", "Write", "CostClass::ExpensiveRead", "CostClass::Background"})
WRITES = frozenset({"POST", "PUT", "PATCH", "DELETE"})
Row = tuple[str, str, str, str, str, str, str]


def parse_rows(source: str) -> list[Row]:
    rows: list[Row] = []
    seen = set()
    for line_no, line in enumerate(source.splitlines(), 1):
        if not line or line.startswith("#"):
            continue
        fields = line.split("\t")
        if len(fields) != 7:
            raise ValueError(f"line {line_no}: expected seven tab-separated fields")
        template, method, family, kind, surface, area, cost = fields
        if (not re.fullmatch(r"/[A-Za-z0-9._/{}*-]*", template)
                or not re.fullmatch(r"/[A-Za-z0-9._/-]{0,95}", family)
                or method not in METHODS or kind not in KINDS
                or surface not in SURFACES or area not in AREAS or cost not in COSTS
                or (method in WRITES and cost not in {"Write", "CostClass::ExpensiveRead"})):
            raise ValueError(f"line {line_no}: unreviewed route metadata")
        pair = (template, method)
        if pair in seen:
            raise ValueError(f"line {line_no}: duplicate route/method")
        seen.add(pair)
        rows.append((template, method, family, kind, surface, area, cost))
    if not rows:
        raise ValueError("empty route registry")
    return rows


def registry_rows(root: Path) -> list[Row]:
    directory = root / REGISTRY_DIR
    paths = sorted(directory.iterdir())
    if not any(path.name == "00-baseline.tsv" for path in paths):
        raise ValueError("missing baseline route registry")
    sources = []
    for path in paths:
        if (not re.fullmatch(r"[0-9]{2}-[a-z0-9-]+\.tsv", path.name)
                or not path.is_file() or path.is_symlink()):
            raise ValueError("unexpected route registry entry")
        source = path.read_text(encoding="utf-8")
        try:
            parse_rows(source)
        except ValueError as exc:
            raise ValueError(f"{path.name}: {exc}") from exc
        sources.append(source)
    return parse_rows("\n".join(sources))


def registered_pairs(root: Path) -> set[tuple[str, str]]:
    return {(row[0], row[1]) for row in registry_rows(root)}
