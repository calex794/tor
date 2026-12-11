#!/usr/bin/env python3
"""FUZZ-04A: reproducible review queue, not proof of attack reachability.

Reuse the RIL source/handler inventory. Lexical signals outside routing are
only candidates for manual review; never claim coverage from a signal.
"""
from __future__ import annotations

from collections import Counter
import json
from pathlib import Path
import re

from check_ril_governance import INVENTORY, POLICIES, _route_calls
from check_ril_routes import ROOT, check as check_taxonomy

FIELDS = ("method", "template", "source", "handler")
WRITES = {"POST", "PUT", "PATCH", "DELETE"}
HIGH_RISK = re.compile(
    r"(?:^|[/_:])(?:auth|login|logout|register|password|session|token|grant|"
    r"purchase|checkout|refund|wallet|balance|paid|payout|subscribe|"
    r"import|upload|decrypt|encrypt|asset|pack|webhook|relay)(?:$|[/_:\-])",
    re.IGNORECASE,
)
SIGNALS = {
    "http_extractor": r"\b(?:Json|Form|Query|Path|Multipart|HeaderMap|CookieJar|RawBody)\s*(?:<|\()",
    "serialization": r"\b(?:serde_json|toml|serde_yaml|bincode)::(?:from_\w+|Deserializer)\b",
    "archive_or_compression": r"\b(?:ZipArchive|GzDecoder|ZlibDecoder|Decompressor|find_frame_compressed_size|extract_zip_text|extract_docx_text)\b",
    "xml": r"\b(?:roxmltree|quick_xml|Document::parse_with_options|ParsingOptions)\b",
    "media": r"\b(?:ImageReader|ImageDecoder|image::load_from_memory\w*|decode_image|guess_format)\b",
    "crypto": r"\b(?:Aes256Gcm|decrypt_raw|unwrap_registered_dek\w*|open_registered_\w+|URL_SAFE_NO_PAD)\b",
    "remote_object": r"\b(?:get_object|presign_verified|fetch_frame|content_range|Content-Range)\b",
    "file_or_operator": r"\b(?:std::fs|tokio::fs|File::open|read_to_end|std::env::(?:var|args)|Command::new)\b",
    "external_url": r"\b(?:Url::parse|Uri::from_str|reqwest::Client|redirect::Policy)\b",
}
PATTERNS = {name: re.compile(pattern) for name, pattern in SIGNALS.items()}


def identity(row: dict) -> tuple[str, ...]:
    values = tuple(row[field] for field in FIELDS)
    if not all(isinstance(value, str) and value for value in values):
        raise ValueError("invalid route binding identity")
    return values


def route_priority(row: dict) -> str:
    """Conservative queue priority, not a vulnerability severity."""
    if row["method"] in WRITES or row["policy"] != "public":
        return "P0-review"
    if HIGH_RISK.search(row["template"]) or HIGH_RISK.search(row["handler"]):
        return "P0-review"
    return "P1-review"


def route_rows(declared: list[dict], discovered: list[dict]) -> list[dict]:
    expected = [identity(row) for row in declared]
    found = [identity(row) for row in discovered]
    if not found or len(set(found)) != len(found) or len(set(expected)) != len(expected):
        raise ValueError("empty or duplicate route binding")
    if set(expected) != set(found):
        raise ValueError("route binding drift: reconcile RIL before fuzz review")
    if any(row.get("policy") not in POLICIES for row in declared):
        raise ValueError("unknown RIL policy")
    return [
        {**{field: row[field] for field in FIELDS}, "policy": row["policy"],
         "priority": route_priority(row), "review": "pending"}
        for row in sorted(declared, key=identity)
    ]


def lexical_candidates(source: str, text: str) -> list[dict]:
    """Record locations, not source contents or runtime values."""
    if source.endswith("/tests.rs") or "/tests/" in source:
        return []
    # Match the existing RIL production-prefix convention. Inline tests and
    # alternate cfg layouts need a later syntax-aware review.
    production = text.split("#[cfg(test)]", 1)[0]
    matches: dict[str, list[int]] = {}
    for number, line in enumerate(production.splitlines(), 1):
        if line.lstrip().startswith("//"):
            continue
        for signal, pattern in PATTERNS.items():
            if pattern.search(line):
                matches.setdefault(signal, []).append(number)
    return [
        {"source": source, "signal": signal, "lines": lines, "review": "pending"}
        for signal, lines in sorted(matches.items())
    ]


def build_inventory(root: Path = ROOT) -> dict:
    problems = check_taxonomy(root)
    if problems:
        raise ValueError("RIL taxonomy failed: " + "; ".join(problems))
    data = json.loads((root / INVENTORY).read_text(encoding="utf-8"))
    if data.get("schema") != "tor_ril08_route_policies_v1":
        raise ValueError("unexpected RIL schema")
    discovered, candidates = [], []
    files = sorted((root / "crates").glob("*/src/**/*.rs"))
    for path in files:
        source = path.relative_to(root).as_posix()
        text = path.read_text(encoding="utf-8")
        rows, issues = _route_calls(text, source)
        if issues:
            raise ValueError("; ".join(issues))
        discovered.extend(rows)
        candidates.extend(lexical_candidates(source, text))
    routes = route_rows(data["routes"], discovered)
    return {
        "schema": "tor_fuzz_surface_review_v1",
        "scope": "literal Rust route bindings and lexical Rust input candidates",
        "limitations": [
            "Registration does not prove runtime enablement or authorization.",
            "Lexical signals are not a call graph, unique input count, or coverage.",
            "Frontend, edge, implicit methods, middleware and operator inputs need review.",
        ],
        "summary": {
            "rust_source_files_scanned": len(files),
            "http_bindings": len(routes),
            "http_operations": len({(r["method"], r["template"]) for r in routes}),
            "http_paths": len({r["template"] for r in routes}),
            "http_by_method": dict(sorted(Counter(r["method"] for r in routes).items())),
            "http_by_policy": dict(sorted(Counter(r["policy"] for r in routes).items())),
            "http_by_review_priority": dict(sorted(Counter(r["priority"] for r in routes).items())),
            "candidate_files": len({r["source"] for r in candidates}),
            "candidate_signal_groups": len(candidates),
            "candidate_by_signal": dict(sorted(Counter(r["signal"] for r in candidates).items())),
        },
        "http_review_queue": routes,
        "rust_candidate_queue": candidates,
    }


if __name__ == "__main__":
    print(json.dumps(build_inventory(), indent=2, ensure_ascii=False))
