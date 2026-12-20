"""Bounded aggregate view of tor_edge_v1. No URL, identity, raw header or log data."""
from __future__ import annotations

from collections import Counter, defaultdict
from datetime import datetime, timedelta
import json
import math
import re

FIELDS = {"ts", "class", "route", "method", "allowed", "status", "limit",
          "rt", "urt", "upstream_status", "bytes"}
CLASSES = {"scanner_candidate", "unmatched", "crawler_claimed", "allowed_other"}
ROUTES = {"other", "auth", "admin", "operator", "account", "static",
          "discovery", "reading", "relay"}
METHODS = {"GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS", "other"}
LIMITS = {"", "-", "PASSED", "DELAYED", "REJECTED", "DELAYED_DRY_RUN", "REJECTED_DRY_RUN"}
MAX_LINE = 1024


def _unique(items):
    result = dict(items)
    if len(result) != len(items):
        raise ValueError("duplicate key")
    return result


def _ms(value):
    if not re.fullmatch(r"[0-9]{1,5}(?:[.][0-9]{1,3})?", value):
        raise ValueError("invalid duration")
    return round(float(value) * 1000)


def parse_record(line):
    if len(line) > MAX_LINE:
        return None
    try:
        row = json.loads(line, object_pairs_hook=_unique)
        if (not isinstance(row, dict) or set(row) != FIELDS
                or not all(isinstance(v, str) for v in row.values())
                or row["class"] not in CLASSES or row["route"] not in ROUTES
                or row["method"] not in METHODS or row["limit"] not in LIMITS
                or row["allowed"] not in {"0", "1"}
                or not re.fullmatch("[1-5][0-9]{2}", row["status"])
                or not re.fullmatch("[0-9]{1,19}", row["bytes"])):
            return None
        blocked = row["allowed"] == "0"
        if blocked != (row["class"] in {"scanner_candidate", "unmatched"}):
            return None
        stamp = datetime.fromisoformat(row["ts"])
        if stamp.tzinfo is None:
            return None
        upstream = row["upstream_status"]
        if upstream not in {"", "-"} and not re.fullmatch("[1-5][0-9]{2}", upstream):
            return None
        row["upstream_ms"] = None if row["urt"] in {"", "-"} else _ms(row["urt"])
        row["ts"] = stamp
        row["ms"] = _ms(row["rt"])
        return row
    except (ValueError, OverflowError, TypeError, RecursionError):
        return None


def _latency(values):
    if not values:
        return None
    values.sort()
    return {"samples": len(values), "p95_ms": values[math.ceil(.95 * len(values)) - 1],
            "max_ms": values[-1]}


def summarize_edge(lines, *, now, minutes=15):
    if now.tzinfo is None or not 1 <= minutes <= 1440:
        raise ValueError("invalid window")
    lower = now - timedelta(minutes=minutes)
    classes, statuses, limits, routes = (Counter() for _ in range(4))
    times, upstream = defaultdict(list), defaultdict(list)
    totals = defaultdict(Counter)
    invalid = outside = forwarded_denial = 0
    for line in lines:
        row = parse_record(line)
        if row is None:
            invalid += 1
            continue
        if not lower <= row["ts"] <= now:
            outside += 1
            continue
        group, kind = row["route"], row["class"]
        classes[kind] += 1
        routes[group] += 1
        statuses[row["status"]] += 1
        limits[row["limit"] or "-"] += 1
        stats = totals[kind]
        stats["bytes"] += int(row["bytes"])
        stats["http_5xx"] += int(row["status"].startswith("5"))
        stats["would_reject"] += int(row["limit"] == "REJECTED_DRY_RUN")
        stats["rejected"] += int(row["limit"] == "REJECTED")
        reached = row["upstream_status"] not in {"", "-"} or row["upstream_ms"] is not None
        stats["upstream"] += int(reached)
        forwarded_denial += int(row["allowed"] == "0" and reached)
        times[kind].append(row["ms"])
        if row["upstream_ms"] is not None:
            upstream[kind].append(row["upstream_ms"])
    return {
        "schema": "tor.edge_window.v1", "minutes": minutes,
        "requests": sum(classes.values()), "invalid_lines": invalid,
        "outside_window": outside, "forwarded_denials": forwarded_denial,
        "route_groups": dict(routes), "statuses": dict(statuses),
        "limiter_results": dict(limits),
        "classes": {key: {"requests": classes[key], **totals[key],
                          "request_time": _latency(times[key]),
                          "upstream_time": _latency(upstream[key])}
                    for key in sorted(classes)},
    }
