#!/usr/bin/env python3
"""Read-only bounded summary of TOR public-edge Nginx sanitized security log."""
from __future__ import annotations

import argparse
from collections import Counter
from datetime import datetime, timezone
import gzip
import ipaddress
import json
import math
from pathlib import Path
import sys

from edge_log_window import MAX_LINE, MinuteWindow, summarize_edge

FIELDS = {"ts", "ip", "method", "status", "route", "limiter", "rt"}
ROUTES = {"other", "auth", "trap", "admin", "account", "reading", "discovery", "static",
          "monitoring", "local_peer"}
METHODS = {"GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS", "other"}
MAX_SOURCES = 4096


def parse_line(line: str) -> dict | None:
    if len(line) > MAX_LINE:
        return None
    parts = line.rstrip("\n").split(" ")
    if len(parts) != len(FIELDS):
        return None
    fields = {}
    for part in parts:
        key, separator, value = part.partition("=")
        if separator != "=" or key in fields:
            return None
        fields[key] = value
    if set(fields) != FIELDS:
        return None
    try:
        stamp = datetime.fromisoformat(fields["ts"])
        if "%" in fields["ip"]:
            return None
        ip = ipaddress.ip_address(fields["ip"])
        status = int(fields["status"])
        duration = float(fields["rt"])
    except (ValueError, OverflowError):
        return None
    if (stamp.tzinfo is None or fields["method"] not in METHODS
            or fields["route"] not in ROUTES
            or not 100 <= status <= 599
            or not math.isfinite(duration) or not 0 <= duration <= 3600
            or fields["limiter"] not in {
                "", "-", "PASSED", "DELAYED", "REJECTED",
                "DELAYED_DRY_RUN", "REJECTED_DRY_RUN",
            }):
        return None
    return {"ts": stamp, "ip": ip, "method": fields["method"],
            "status": status, "route": fields["route"],
            "limiter": fields["limiter"]}


def source_label(ip: ipaddress.IPv4Address | ipaddress.IPv6Address, *, full: bool) -> str:
    if full:
        return str(ip)
    prefix = 24 if ip.version == 4 else 64
    return str(ipaddress.ip_network(f"{ip}/{prefix}", strict=False))


def summarize(lines, *, now: datetime, minutes: int = 15, show_full_ip: bool = False) -> dict:
    window = MinuteWindow(now, minutes)
    statuses, routes, limiter = Counter(), Counter(), Counter()
    suspects = Counter()
    events = untracked = 0
    for raw in lines:
        row = parse_line(raw)
        minute = window.accept(row)
        if minute is None:
            continue
        events += 1
        statuses[str(row["status"])] += 1
        routes[row["route"]] += 1
        limiter[row["limiter"] or "-"] += 1
        if row["route"] == "monitoring":
            continue
        if (row["status"] in {403, 404, 429, 444}
                or row["route"] == "trap"
                or "REJECTED" in row["limiter"]):
            minute["signals"] += 1
            source = source_label(row["ip"], full=show_full_ip)
            if source in suspects or len(suspects) < MAX_SOURCES:
                suspects[source] += 1
            else:
                untracked += 1
    return {
        "schema": "tor.nginx_security_window.v1",
        "minutes": minutes,
        "requests": events,
        "statuses": dict(sorted(statuses.items())),
        "route_groups": dict(sorted(routes.items())),
        "limiter_results": dict(sorted(limiter.items())),
        "candidate_sources": [
            {"source": key, "signals": hits}
            for key, hits in sorted(suspects.items(), key=lambda item: (-item[1], item[0]))[:10]
        ],
        "outside_window_or_invalid_lines": window.invalid + window.outside,
        "untracked_source_signals": untracked,
        "candidate_ranking_complete": untracked == 0,
        **window.report(),
        "note": "Signals are requests, not unique bots or proof of an attack.",
        "privacy": "Exact IPs shown only on explicit --show-full-ip.",
    }


def log_lines(stream):
    """Bound reads in bytes. Discard one entire overstated or torn record."""
    while chunk := stream.readline(MAX_LINE + 1):
        if len(chunk) > MAX_LINE or not chunk.endswith(b"\n"):
            while chunk and not chunk.endswith(b"\n"):
                chunk = stream.readline(MAX_LINE + 1)
            yield ""
        else:
            yield chunk.decode("utf-8", errors="replace")


def read_files(paths):
    for path in paths:
        opener = gzip.open if path.suffix == ".gz" else open
        with opener(path, "rb") as stream:
            yield from log_lines(stream)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--file", type=Path)
    parser.add_argument("--previous", type=Path, help="preceding, non-overlapping rotation (.gz allowed)")
    parser.add_argument("--edge", action="store_true", help="read the address-free tor_edge_v1 JSON log")
    parser.add_argument("--minutes", type=int, default=15)
    parser.add_argument("--show-full-ip", action="store_true",
                        help="Sensitive: reveal exact source IPs to the local operator.")
    args = parser.parse_args()
    if args.edge and args.show_full_ip:
        parser.error("--edge has no IP data")
    if args.file is None:
        args.file = Path("/var/log/nginx/tor-edge.log" if args.edge else "/var/log/nginx/tor-security.log")
    if not 1 <= args.minutes <= 1440:
        print("TOR_SECURITY_REPORT_INVALID_WINDOW", file=sys.stderr)
        return 2
    now = datetime.now(timezone.utc)
    paths = [args.file]
    try:
        if args.previous:
            if args.previous.samefile(args.file):
                parser.error("log inputs must be distinct")
            paths.insert(0, args.previous)
        lines = read_files(paths)
        if args.edge:
            result = summarize_edge(lines, now=now, minutes=args.minutes)
        else:
            result = summarize(lines, now=now, minutes=args.minutes, show_full_ip=args.show_full_ip)
    except (OSError, EOFError):
        print("TOR_SECURITY_REPORT_CANNOT_READ_LOG", file=sys.stderr)
        return 2
    result["coverage"]["input_files"] = len(paths)
    json.dump(result, sys.stdout, ensure_ascii=False, indent=2)
    sys.stdout.write("\n")
    if result["invalid_lines"] or result.get("forwarded_denials"):
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
