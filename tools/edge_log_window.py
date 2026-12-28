"""Bounded aggregate view of tor_edge_v1. No URL, identity, raw header or log data."""
from __future__ import annotations

from collections import Counter, defaultdict
from datetime import datetime, timedelta, timezone
import json
import re

FIELDS = {"ts", "class", "route", "method", "allowed", "status", "limit",
          "rt", "urt", "upstream_status", "bytes"}
CLASSES = {"scanner_candidate", "unmatched", "crawler_claimed", "ai_crawler_claimed",
           "allowed_other", "monitoring", "local_peer"}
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


class MinuteWindow:
    """Bounded UTC buckets. Empty minutes cannot prove either loss or inactivity."""

    def __init__(self, now, minutes):
        if now.tzinfo is None or not 1 <= minutes <= 1440:
            raise ValueError("invalid window")
        self.end = now.astimezone(timezone.utc)
        self.start = self.end - timedelta(minutes=minutes)
        self.buckets = defaultdict(Counter)
        self.invalid = self.outside = self.examined = 0
        self.before_start = False

    def accept(self, row):
        self.examined += 1
        if row is None:
            self.invalid += 1
            return None
        stamp = row["ts"]
        if not self.start <= stamp <= self.end:
            self.outside += 1
            self.before_start |= stamp < self.start
            return None
        minute = stamp.astimezone(timezone.utc).replace(second=0, microsecond=0)
        data = self.buckets[minute]
        status = int(row["status"])
        limiter = row.get("limit", row.get("limiter"))
        data["requests"] += 1
        data["http_429"] += int(status == 429)
        data["http_5xx"] += int(status >= 500)
        data["would_reject"] += int(limiter == "REJECTED_DRY_RUN")
        data["rejected"] += int(limiter == "REJECTED")
        return data

    def report(self):
        minute = self.start.replace(second=0, microsecond=0)
        missing = []
        while minute < self.end:
            if (minute >= self.start and minute + timedelta(minutes=1) <= self.end
                    and minute not in self.buckets):
                missing.append(minute.isoformat())
            minute += timedelta(minutes=1)
        return {
            "invalid_lines": self.invalid, "outside_window": self.outside,
            "coverage": {
                "examined_lines": self.examined,
                "from_utc": self.start.isoformat(), "to_utc": self.end.isoformat(),
                "observed_before_start": self.before_start,
                "empty_full_minutes_utc": missing,
                "input_truncated_by_report": False,
                "note": "Empty minutes may be idle. Counts cover only the supplied files.",
            },
            "per_minute": [{"minute_utc": key.isoformat(), **self.buckets[key]}
                           for key in sorted(self.buckets)],
        }


class Latency:
    """Exact order statistic unless too many distinct millisecond values occur."""

    MAX_VALUES = 4096

    def __init__(self):
        self.samples = self.maximum = 0
        self.values = Counter()
        self.overflow = False

    def add(self, ms):
        self.samples += 1
        self.maximum = max(self.maximum, ms)
        if len(self.values) < self.MAX_VALUES or ms in self.values:
            self.values[ms] += 1
        else:
            self.overflow = True

    def report(self):
        if not self.samples:
            return None
        result = {"samples": self.samples, "max_ms": self.maximum, "p95_ms": None}
        if self.overflow:
            result["p95_unavailable"] = "distinct_value_limit"
            return result
        target = (95 * self.samples + 99) // 100
        for ms in sorted(self.values):
            target -= self.values[ms]
            if target <= 0:
                result["p95_ms"] = ms
                break
        return result


def summarize_edge(lines, *, now, minutes=15):
    window = MinuteWindow(now, minutes)
    classes, statuses, limits, routes = (Counter() for _ in range(4))
    times, upstream = defaultdict(Latency), defaultdict(Latency)
    totals = defaultdict(Counter)
    forwarded_denial = 0
    for line in lines:
        row = parse_record(line)
        minute = window.accept(row)
        if minute is None:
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
        forwarded = int(row["allowed"] == "0" and reached)
        forwarded_denial += forwarded
        minute["forwarded_denials"] += forwarded
        minute["scanner_candidates"] += int(kind == "scanner_candidate")
        times[kind].add(row["ms"])
        if row["upstream_ms"] is not None:
            upstream[kind].add(row["upstream_ms"])
    return {
        "schema": "tor.edge_window.v1", "minutes": minutes,
        "requests": sum(classes.values()), "forwarded_denials": forwarded_denial,
        **window.report(),
        "route_groups": dict(routes), "statuses": dict(statuses),
        "limiter_results": dict(limits),
        "classes": {key: {"requests": classes[key], **totals[key],
                          "request_time": times[key].report(),
                          "upstream_time": upstream[key].report()}
                    for key in sorted(classes)},
    }
