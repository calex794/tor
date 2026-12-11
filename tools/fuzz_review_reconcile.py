#!/usr/bin/env python3
"""Account for every queue item without equating trace associations with coverage."""
from collections import Counter, defaultdict
import json
from pathlib import Path

from fuzz_surface_inventory import ROOT, build_inventory, identity

MANIFEST = Path("docs/contracts/fuzz-boundary-review-v1.json")


def route_links(boundaries, inventory):
    declared = {identity(row): row["policy"] for row in inventory}
    result = {}
    for boundary in boundaries:
        for binding in boundary.get("http_bindings", []):
            key = identity(binding)
            if key not in declared or declared[key] != binding["policy"]:
                raise ValueError(f"stale explicit HTTP binding: {key}")
            if key in result:
                raise ValueError(f"duplicate explicit HTTP binding: {key}")
            result[key] = boundary["id"]
    return result


def file_links(boundaries):
    result = defaultdict(set)
    for boundary in boundaries:
        for evidence in boundary["evidence"]:
            result[evidence["path"]].add(boundary["id"])
    return result


def reconcile(inventory, boundaries):
    http = inventory["http_review_queue"]
    candidates = inventory["rust_candidate_queue"]
    links = route_links(boundaries, http)
    sources = file_links(boundaries)
    routes = []
    for row in http:
        linked = links.get(identity(row))
        routes.append({
            **row, "trace_state": "mapped" if linked else "pending",
            "boundary": linked,
        })
    lexical = []
    for row in candidates:
        associated = sorted(sources.get(row["source"], ()))
        lexical.append({
            **row, "trace_state": "file_associated" if associated else "pending",
            "related_boundaries": associated,
            "review": "pending",
        })
    return {
        "schema": "tor_fuzz_review_reconciliation_v1",
        "scope": "exact HTTP binding maps; lexical file associations only",
        "summary": {
            "http_total": len(routes),
            "http_by_trace": dict(sorted(Counter(
                row["trace_state"] for row in routes
            ).items())),
            "http_pending_by_priority": dict(sorted(Counter(
                row["priority"] for row in routes if row["trace_state"] == "pending"
            ).items())),
            "lexical_total": len(lexical),
            "lexical_by_trace": dict(sorted(Counter(
                row["trace_state"] for row in lexical
            ).items())),
            "lexical_individually_reviewed": 0,
            "coverage_claims": 0,
        },
        "http_review_queue": routes,
        "rust_candidate_queue": lexical,
    }


def current(root=ROOT):
    data = json.loads((root / MANIFEST).read_text(encoding="utf-8"))
    return reconcile(build_inventory(root), data["boundaries"])


if __name__ == "__main__":
    print(json.dumps(current(), ensure_ascii=False, indent=2))
