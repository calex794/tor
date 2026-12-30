#!/usr/bin/env python3
"""SEO-01: conservative, read-only robots-header scope review.

nginx -T dumps include files separately, not an effective per-location
configuration. Treat every unreviewed robots override in that dump as a
review blocker. Never print configuration, paths, header values or secrets.
A clean inventory is not live HTTPS proof.
"""
from __future__ import annotations

import argparse
import fnmatch
import json
from pathlib import Path
import sys

from adopt_edge_vhost import directives, parse, value
from audit_edge_security import MAX_SIZE, read_nginx_local
from managed_edge_release import EdgeError

ROOT = Path(__file__).resolve().parents[1]
CANDIDATE = (
    "ops/edge/nginx-http.conf", "ops/edge/nginx-proxy.conf",
    "ops/fallback/nginx-http.conf", "ops/fallback/nginx-server.conf",
    "ops/fallback/nginx-proxy.conf",
)
# Both the existing and proposed URL namespace are accepted for this
# offline review. Only the exact internal error documents are exempt.
FALLBACK_DOCUMENTS = {
    f"/{namespace}/{name}"
    for namespace in ("_tor-fallback", "_fallback")
    for name in ("index.html", "plain.txt")
}
HEADER = "x-robots-tag"


def review(raw: str) -> dict:
    findings = set()
    fallback_count = 0

    def visit(entries, approved_error_document=False):
        nonlocal fallback_count
        for entry in entries:
            words = tuple(value(token) for token in entry.words)
            command, *args = words
            command = command.lower()
            if entry.opening is not None:
                exact_internal = (
                    len(words) == 3 and words[:2] == ("location", "=")
                    and words[2] in FALLBACK_DOCUMENTS
                    and directives(entry.children, "internal") == [()]
                )
                # Nginx named locations cannot be requested by URL. The only
                # approved addition is this fixed autonomous error document.
                exact_named = (
                    words == ("location", "@tor_fallback_document")
                    and not directives(entry.children, "proxy_pass")
                )
                visit(entry.children, exact_internal or exact_named)
                continue
            if command == "add_header" and args:
                if args[0].lower() == HEADER:
                    if (approved_error_document and len(args) == 3
                            and args[1].lower().replace(" ", "") == "noindex,nofollow"
                            and args[2] == "always"):
                        fallback_count += 1
                    else:
                        findings.add("ROBOTS_OVERRIDE_REQUIRES_SCOPE_REVIEW")
                elif "$" in args[0]:
                    findings.add("DYNAMIC_HEADER_NAME_REQUIRES_REVIEW")
            elif command == "proxy_hide_header" and args and args[0].lower() == HEADER:
                findings.add("UPSTREAM_ROBOTS_HEADER_SUPPRESSED")
            elif command in {"more_set_headers", "more_clear_headers"}:
                for arg in args:
                    name = arg.split(":", 1)[0].strip().lower()
                    if (name and fnmatch.fnmatchcase(HEADER, name)) or "$" in name:
                        findings.add("HEADER_FILTER_REQUIRES_REVIEW")

    try:
        if not isinstance(raw, str) or len(raw.encode("utf-8")) > MAX_SIZE:
            raise ValueError("configuration unavailable")
        visit(parse(raw))
    except (EdgeError, UnicodeError, ValueError, TypeError):
        return {
            "schema": "tor.seo_edge_header_review.v1",
            "result": "NOT_VERIFIED",
            "fallback_documents": 0,
            "findings": ["ROBOTS_HEADER_SCOPE_UNVERIFIED"],
        }
    return {
        "schema": "tor.seo_edge_header_review.v1",
        "result": "REVIEW_REQUIRED" if findings else "NO_UNREVIEWED_OVERRIDE_FOUND",
        "fallback_documents": fallback_count,
        "findings": sorted(findings),
    }


def check_candidate(root: Path = ROOT) -> dict:
    raw = "\n".join((root / path).read_text(encoding="utf-8") for path in CANDIDATE)
    report = review(raw)
    if report["fallback_documents"] != 3:
        report["result"] = "REVIEW_REQUIRED"
        report["findings"].append("EXPECTED_THREE_INTERNAL_FALLBACK_ROBOTS_HEADERS")
        report["findings"].sort()
    return report


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check-candidate", action="store_true",
                        help="review committed edge/fallback snippets only")
    args = parser.parse_args()
    try:
        report = check_candidate() if args.check_candidate else review(read_nginx_local())
    except (OSError, UnicodeError, ValueError):
        print("TOR_SEO_EDGE_REVIEW_UNAVAILABLE", file=sys.stderr)
        return 2
    report["scope"] = ("repository snippets; not live HTTPS" if args.check_candidate
                       else "nginx -T disk inventory; review inherited includes and live HTTPS")
    print(json.dumps(report, ensure_ascii=True, sort_keys=True))
    return 0 if report["result"] == "NO_UNREVIEWED_OVERRIDE_FOUND" else 1


if __name__ == "__main__":
    raise SystemExit(main())
