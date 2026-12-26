#!/usr/bin/python3 -I
"""Private local Rust counter snapshots. No raw Prometheus rows or credentials stored.

Only same-invocation, nondecreasing counter differences completely inside the
window contribute. A restart, missing boundary, or reset is explicit missing
coverage, never a zero or an extrapolated count.
"""
from __future__ import annotations

import http.client
import json
import os
from pathlib import Path
import re
import sqlite3
import subprocess
import sys
import tempfile
import time

LEVELS = ("unknown", "confirmed", "familiar", "changed_network")
OUTCOMES = ("admit", "would_limit_account", "would_limit_capacity",
            "limit_account", "limit_capacity")
LOGINS = ("success", "invalid_credentials", "invalid_form", "rate_limited",
          "rate_limiter_unavailable", "password_pool_busy",
          "password_worker_unavailable", "lookup_unavailable",
          "attempt_reset_unavailable", "session_unavailable")
SCALARS = (
    "tor_security_scanner_rejected_total",
    "tor_auth_honeypot_login_total",
    "tor_auth_honeypot_register_total",
    "tor_auth_honeypot_route_total",
    "tor_auth_observation_dropped_total",
)
ADMISSION = {
    f'tor_admission_total{{level="{level}",outcome="{outcome}"}}':
    f"admission.{level}.{outcome}"
    for level in LEVELS for outcome in OUTCOMES
}
LOGIN = {
    f'tor_auth_login_outcomes_total{{outcome="{outcome}"}}':
    f"login.{outcome}"
    for outcome in LOGINS
}
KEYS = {**{name: name for name in SCALARS}, **ADMISSION, **LOGIN}
GAUGE = "tor_admission_observe"
MAX_BODY = 1024 * 1024
MAX_U64 = (1 << 64) - 1
TOKEN = re.compile(r"[A-Za-z0-9_-]{32,256}\n?")
IDENTITY = re.compile(r"[a-f0-9]{32}")
WEB_GROUP = Path("/sys/fs/cgroup/system.slice/tor-web.service")
SECONDS = 86400
RETAIN = 2 * SECONDS


class Refused(ValueError):
    pass


def diagnostic(error):
    # Never include arbitrary exception text, URLs, credentials or metric rows.
    if isinstance(error, Refused) and error.args and error.args[0] in (
        "counter_format", "counter_bound", "observe_gauge", "counter_duplicate",
        "counter_missing", "web_inactive", "web_identity", "web_pid", "token_bound",
        "token_format", "metrics_denied", "metrics_unavailable", "metrics_bound",
        "web_restarted_during_scrape", "clock_regressed", "unprivileged_no_arguments",
    ):
        return error.args[0]
    for kind, label in ((subprocess.SubprocessError, "systemctl"), (KeyError, "environment"),
                        (sqlite3.Error, "sqlite"), (PermissionError, "permission"),
                        (FileNotFoundError, "missing_file"), (OSError, "io"),
                        (http.client.HTTPException, "http"), (UnicodeError, "encoding")):
        if isinstance(error, kind):
            return label
    return "invalid"


def require(condition, reason):
    if not condition:
        raise Refused(reason)


def parse_metrics(text):
    counters = {}
    observe = None
    for line in text.splitlines():
        # A fixed whitelist, no general label parsing and no raw response log.
        key, sep, value = line.partition(" ")
        if key not in KEYS and key != GAUGE:
            continue
        require(sep and re.fullmatch(r"[0-9]{1,20}", value), "counter_format")
        n = int(value)
        require(n <= MAX_U64, "counter_bound")
        if key == GAUGE:
            require(observe is None and n in (0, 1), "observe_gauge")
            observe = bool(n)
        else:
            name = KEYS[key]
            require(name not in counters, "counter_duplicate")
            counters[name] = n
    require(set(counters) == set(KEYS.values()) and observe is not None, "counter_missing")
    return counters, observe


def group_identity(group):
    # Pin a single root-managed cgroup directory across both reads. The
    # supplied systemd unit runs one tor-web process with multiple threads.
    fd = os.open(group, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
    try:
        info = os.fstat(fd)
        require(info.st_uid == 0 and not info.st_mode & 0o022, "web_identity")
        identity = os.getxattr(fd, "user.invocation_id").decode("ascii")
        require(IDENTITY.fullmatch(identity) and int(identity, 16) != 0, "web_identity")
        procs = os.open("cgroup.procs", os.O_RDONLY | os.O_NOFOLLOW, dir_fd=fd)
        with os.fdopen(procs, "rb") as stream:
            row = stream.read(64)
        require(re.fullmatch(rb"[1-9][0-9]{0,9}\n?", row), "web_pid")
        return identity, row.strip().decode("ascii")
    finally:
        os.close(fd)


def invocation():
    # Reading systemd's cgroup metadata works without system bus privileges.
    # On hosts without the v2 attribute, require the original manager check.
    try:
        return group_identity(WEB_GROUP)
    except OSError:
        pass
    text = subprocess.check_output(
        ["/usr/bin/systemctl", "show", "tor-web.service", "--no-pager",
         "-p", "InvocationID", "-p", "MainPID", "-p", "ActiveState"],
        text=True, timeout=5, stderr=subprocess.DEVNULL,
        env={"PATH": "/usr/bin:/bin", "LC_ALL": "C"},
    )
    values = dict(line.split("=", 1) for line in text.splitlines() if "=" in line)
    identity = values.get("InvocationID", "")
    require(values.get("ActiveState") == "active", "web_inactive")
    require(IDENTITY.fullmatch(identity) and int(identity, 16) != 0, "web_identity")
    require(re.fullmatch(r"[1-9][0-9]*", values.get("MainPID", "")), "web_pid")
    return identity, values["MainPID"]


def scrape(credential):
    raw = credential.read_bytes()
    require(len(raw) <= 257, "token_bound")
    token = raw.decode("ascii")
    require(TOKEN.fullmatch(token), "token_format")
    before = invocation()
    # HTTPConnection never follows redirects and never honors proxy environment.
    conn = http.client.HTTPConnection("127.0.0.1", 3000, timeout=5)
    try:
        conn.request("GET", "/metrics", headers={
            "Authorization": "Bearer " + token.rstrip("\n"),
            "Connection": "close",
        })
        response = conn.getresponse()
        require(response.status not in (401, 403, 404), "metrics_denied")
        require(response.status == 200 and
                response.getheader("Content-Type", "").startswith("text/plain"),
                "metrics_unavailable")
        payload = response.read(MAX_BODY + 1)
        require(len(payload) <= MAX_BODY, "metrics_bound")
        counters, observe = parse_metrics(payload.decode("utf-8"))
    finally:
        conn.close()
    require(invocation() == before, "web_restarted_during_scrape")
    return int(time.time()), before[0], counters, observe


def init(db):
    db.execute("""CREATE TABLE IF NOT EXISTS samples (
        minute INTEGER PRIMARY KEY,
        stamp INTEGER NOT NULL,
        invocation TEXT NOT NULL,
        counters TEXT NOT NULL,
        observe INTEGER NOT NULL CHECK(observe IN (0,1))
    )""")


def store(db, sample):
    stamp, identity, counters, observe = sample
    require(type(stamp) is int and stamp > 0 and IDENTITY.fullmatch(identity)
            and set(counters) == set(KEYS.values()) and type(observe) is bool,
            "sample_shape")
    for value in counters.values():
        require(type(value) is int and 0 <= value <= MAX_U64, "sample_value")
    last = db.execute("SELECT max(stamp) FROM samples").fetchone()[0]
    require(last is None or stamp >= last, "clock_regressed")
    # At most one sample per UTC minute. Repeated timer/manual invocation
    # cannot inflate counts or grow the database at request rate.
    db.execute("INSERT OR IGNORE INTO samples VALUES (?,?,?,?,?)",
               (stamp // 60, stamp, identity, json.dumps(counters, sort_keys=True),
                int(observe)))


def read_samples(db, start, end):
    rows = db.execute(
        "SELECT stamp,invocation,counters,observe FROM samples "
        "WHERE minute>=? AND minute<=? AND stamp>=? AND stamp<=? ORDER BY stamp",
        (start // 60, end // 60, start, end),
    )
    return [(stamp, identity, json.loads(counters), bool(observe))
            for stamp, identity, counters, observe in rows]


def summarize(samples, end, *, scrape_ok):
    start = end - SECONDS
    rows = [row for row in samples if start <= row[0] <= end]
    counts = dict.fromkeys(KEYS.values(), 0)
    covered = observed = restarts = resets = valid_pairs = 0
    longest_pair = 0
    for previous, current in zip(rows, rows[1:]):
        ptime, pid, pcounts, pobserve = previous
        ctime, cid, ccounts, cobserve = current
        seconds = ctime - ptime
        require(seconds > 0, "sample_order")
        if pid != cid:
            restarts += 1
            continue
        if pobserve != cobserve or set(pcounts) != set(counts) or set(ccounts) != set(counts):
            resets += 1
            continue
        if any(ccounts[key] < pcounts[key] for key in counts):
            resets += 1
            continue
        valid_pairs += 1
        covered += seconds
        longest_pair = max(longest_pair, seconds)
        if cobserve:
            observed += seconds
        for key in counts:
            counts[key] += ccounts[key] - pcounts[key]
    require(0 <= covered <= SECONDS, "coverage_bound")
    # Empty/unobserved is null; zero is reserved for measured deltas.
    values = counts if valid_pairs else None
    admission = None
    if values is not None:
        admission = {level: {outcome: values[f"admission.{level}.{outcome}"]
                             for outcome in OUTCOMES} for level in LEVELS}
        total = {outcome: sum(row[outcome] for row in admission.values())
                 for outcome in OUTCOMES}
        total["requests"] = sum(total.values())
        total["would_limit"] = total["would_limit_account"] + total["would_limit_capacity"]
        total["refused"] = total["limit_account"] + total["limit_capacity"]
        total["would_limit_percent"] = (
            round(100 * total["would_limit"] / total["requests"], 4)
            if total["requests"] else None)
        admission = {"total": total, "levels": admission}
    return {
        "schema": "tor.rust_security_window.v1",
        "from_epoch": start,
        "to_epoch": end,
        "requested_seconds": SECONDS,
        "covered_seconds": covered,
        "uncovered_seconds": SECONDS - covered,
        "observe_seconds": observed,
        "samples": len(rows),
        "valid_intervals": valid_pairs,
        "restart_intervals": restarts,
        "counter_reset_intervals": resets,
        "longest_valid_interval_seconds": longest_pair,
        "first_sample_epoch": rows[0][0] if rows else None,
        "last_sample_epoch": rows[-1][0] if rows else None,
        "latest_scrape_ok": scrape_ok,
        "latest_observe": rows[-1][3] if rows else None,
        "scanner_rejected": values[SCALARS[0]] if values is not None else None,
        "honeypots": {kind: values[f"tor_auth_honeypot_{kind}_total"]
                      for kind in ("login", "register", "route")} if values is not None else None,
        "auth_observation_dropped": values[SCALARS[4]] if values is not None else None,
        "login_outcomes": {kind: values[f"login.{kind}"] for kind in LOGINS}
                          if values is not None else None,
        "admission": admission,
        "note": ("Measured process-local counter deltas only. Uncovered intervals "
                 "are unknown. Observe false does not distinguish off from enforce. "
                 "Admission counts selected routes, not all HTTP or unique people."),
    }


def publish(path, report):
    fd, filename = tempfile.mkstemp(prefix=".report-", dir=path.parent)
    temporary = Path(filename)
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as out:
            os.fchmod(out.fileno(), 0o600)
            json.dump(report, out, sort_keys=True, indent=2)
            out.write("\n")
            out.flush()
            os.fsync(out.fileno())
        os.replace(temporary, path)
        fd = os.open(path.parent, os.O_DIRECTORY | os.O_RDONLY)
        try:
            os.fsync(fd)
        finally:
            os.close(fd)
    finally:
        temporary.unlink(missing_ok=True)


def collect(state, credential):
    sample = None
    reason = "invalid"
    try:
        sample = scrape(credential)
    except (OSError, ValueError, http.client.HTTPException, subprocess.SubprocessError) as error:
        reason = diagnostic(error)
    end = int(time.time())
    with sqlite3.connect(state / "samples.sqlite3", timeout=5) as db:
        init(db)
        if sample is not None:
            try:
                require(sample[0] <= end, "clock_regressed")
                store(db, sample)
            except Refused as error:
                reason = diagnostic(error)
                sample = None
        db.execute("DELETE FROM samples WHERE minute<?", ((end - RETAIN) // 60,))
        rows = read_samples(db, end - SECONDS, end)
    publish(state / "daily-rust.json", summarize(rows, end, scrape_ok=sample is not None))
    print("TOR_RUST_METRICS_OK" if sample is not None else
          "TOR_RUST_METRICS_SAMPLE_UNAVAILABLE " + reason, flush=True)
    return 0 if sample is not None else 1


def main():
    try:
        require(len(sys.argv) == 1 and os.geteuid() != 0, "unprivileged_no_arguments")
        os.umask(0o077)
        state = Path(os.environ["STATE_DIRECTORY"])
        credential = Path(os.environ["CREDENTIALS_DIRECTORY"]) / "metrics.token"
        return collect(state, credential)
    except (OSError, KeyError, ValueError, sqlite3.Error) as error:
        print("TOR_RUST_METRICS_FAILED", diagnostic(error), file=sys.stderr, flush=True)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
