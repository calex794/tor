#!/usr/bin/env python3
"""Verify claimed crawler origins off the request path; export only aggregates."""
from collections import Counter
import fcntl
import grp
import ipaddress
import json
import math
import os
from pathlib import Path
import pwd
import re
import socket
import stat
import subprocess
import sys
import tempfile
import time

SUFFIXES = {
    "google": ("googlebot.com",),
    "yandex": ("yandex.ru", "yandex.net", "yandex.com"),
    "bing": ("search.msn.com",),
}
STATES = ("verified", "mismatch", "unknown")
TTL = {"verified": 21600, "mismatch": 3600, "unknown": 900}
WINDOW = 3600
MAX_KEYS = 4096
MAX_LOOKUPS = 32
MAX_LINE = 512
MAX_FILE = 4 * 1024 * 1024
MAX_ROWS = 150_000
MAX_CACHE = 2 * 1024 * 1024
LABEL = re.compile(r"[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?\Z")


def require(ok, message):
    if not ok:
        raise ValueError(message)


def ip(value):
    require(isinstance(value, str) and len(value) <= 45 and "%" not in value, "bad address")
    return ipaddress.ip_address(value)


def global_address(address):
    return address.is_global and not address.is_multicast and not address.is_reserved


def hostname(value):
    require(isinstance(value, str) and len(value) <= 254, "bad hostname")
    host = value.lower().removesuffix(".")
    require(len(host) <= 253 and all(LABEL.fullmatch(s) for s in host.split(".")),
            "bad hostname")
    return host


def verify(provider, address, reverse, forward):
    """Use only the configured system resolver. Failure is not a spoof verdict."""
    if provider not in SUFFIXES or not global_address(address):
        return "unknown"
    try:
        host = hostname(reverse(str(address)))
        if not any(host.endswith("." + suffix) for suffix in SUFFIXES[provider]):
            return "mismatch"
        # Absolute DNS name avoids resolver search-domain substitution.
        addresses = {ip(v) for v in forward(host + ".")}
        if not addresses:
            return "unknown"
        return "verified" if address in addresses else "mismatch"
    except (ValueError, OSError, TypeError):
        return "unknown"


def dns_child():
    request = json.loads(sys.stdin.buffer.read(256))
    require(isinstance(request, dict) and set(request) == {"provider", "ip"}, "bad request")
    result = verify(request["provider"], ip(request["ip"]),
                    lambda address: socket.gethostbyaddr(address)[0],
                    lambda host: [v[4][0] for v in socket.getaddrinfo(
                        host, None, family=socket.AF_UNSPEC, type=socket.SOCK_STREAM)])
    print(result)


def lookup(provider, address):
    # A resolver can hang; isolate each lookup with a hard process deadline.
    try:
        result = subprocess.run(
            [sys.executable, "-I", "-B", __file__, "--dns"],
            input=json.dumps({"provider": provider, "ip": str(address)}),
            text=True, capture_output=True, timeout=4, check=True,
        ).stdout.strip()
        return result if result in STATES else "unknown"
    except (OSError, subprocess.SubprocessError):
        return "unknown"


def parse(line, now):
    row = json.loads(line)
    require(isinstance(row, dict) and set(row) == {"ts", "ip", "provider", "status", "surface"},
            "unexpected log shape")
    ts = row["ts"]
    require(type(ts) in (int, float) and math.isfinite(ts) and 0 <= ts <= now + 5,
            "invalid timestamp")
    require(row["provider"] in SUFFIXES and row["surface"] in ("page", "map")
            and type(row["status"]) is int and 100 <= row["status"] <= 599,
            "invalid log fields")
    address = ip(row["ip"])
    return ts, row["provider"], address, row["status"]


def read_regular(path, limit):
    fd = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    with os.fdopen(fd, "rb") as stream:
        meta = os.fstat(stream.fileno())
        require(stat.S_ISREG(meta.st_mode) and meta.st_size <= limit, "unsafe input")
        raw = stream.read(limit + 1)
        require(len(raw) <= limit, "oversized input")
        return raw, (meta.st_dev, meta.st_ino)


def observe(log, now):
    groups = {}
    unknown = {p: Counter() for p in SUFFIXES}
    partial = False
    invalid = 0
    count = 0
    seen = set()
    # Only current and the reviewed seven uncompressed rotations.
    paths = [log.with_name(log.name + "." + str(i)) for i in range(7, 0, -1)] + [log]
    for path in paths:
        try:
            raw, inode = read_regular(path, MAX_FILE)
        except FileNotFoundError:
            if path == log:
                raise
            continue
        except (OSError, ValueError):
            partial = True
            continue
        if inode in seen:
            partial = True
            continue
        seen.add(inode)
        if raw and not raw.endswith(b"\n"):
            partial = True
            raw = raw.rsplit(b"\n", 1)[0] if b"\n" in raw else b""
        for line in raw.splitlines():
            if count >= MAX_ROWS:
                return groups, unknown, True, invalid
            count += 1
            try:
                require(len(line) <= MAX_LINE, "oversized line")
                ts, provider, address, status = parse(line, now)
            except (ValueError, TypeError, KeyError, OverflowError):
                invalid += 1
                partial = True
                continue
            if not now - WINDOW <= ts <= now:
                continue
            key = (provider, str(address))
            if key not in groups and (len(groups) >= MAX_KEYS or not global_address(address)):
                unknown[provider]["requests"] += 1
                unknown[provider]["http_404"] += int(status == 404)
                unknown[provider]["http_5xx"] += int(status >= 500)
                if len(groups) >= MAX_KEYS:
                    partial = True
                continue
            counts = groups.setdefault(key, Counter())
            counts["requests"] += 1
            counts["http_404"] += int(status == 404)
            counts["http_5xx"] += int(status >= 500)
    # A claim log cannot establish complete traffic coverage; even an
    # apparently intact scan is labelled observed rows only.
    return groups, unknown, partial, invalid


def cached(raw, now):
    data = json.loads(raw)
    require(isinstance(data, list) and len(data) <= MAX_KEYS, "invalid cache")
    result = {}
    for row in data:
        require(isinstance(row, dict) and set(row) == {"provider", "ip", "state", "checked"},
                "invalid cache row")
        provider, address, state, checked = row["provider"], ip(row["ip"]), row["state"], row["checked"]
        require(provider in SUFFIXES and state in STATES and global_address(address)
                and type(checked) is int and 0 < checked <= now, "invalid cache value")
        key = (provider, str(address))
        if now - checked < TTL[state]:
            require(key not in result, "duplicate cache")
            result[key] = (state, checked)
    return result


def summarize(groups, unknown, cache, now, resolve):
    rows = {p: {s: Counter() for s in STATES} for p in SUFFIXES}
    for provider, counters in unknown.items():
        rows[provider]["unknown"].update(counters)
    # High-volume claims first; unverified lower-volume claims remain unknown.
    keys = sorted(groups, key=lambda k: (-groups[k]["requests"], k))
    misses = [key for key in keys if key not in cache]
    for key in misses[:MAX_LOOKUPS]:
        provider, address = key
        state = resolve(provider, ip(address))
        cache[key] = (state if state in STATES else "unknown", now)
    for key in keys:
        provider, _ = key
        state = cache.get(key, ("unknown", now))[0]
        rows[provider][state].update(groups[key])
    saved = sorted(cache.items(), key=lambda item: (-item[1][1], item[0]))[:MAX_KEYS]
    cache_rows = [{"provider": key[0], "ip": key[1], "state": state, "checked": checked}
                  for key, (state, checked) in saved]
    public = [{"provider": provider,
               "states": {state: {field: counters[field]
                                  for field in ("requests", "http_404", "http_5xx")}
                          for state, counters in states.items()}}
              for provider, states in rows.items()]
    return public, cache_rows, len(misses[:MAX_LOOKUPS])


def publish(path, value, mode, limit):
    raw = json.dumps(value, sort_keys=True, separators=(",", ":")).encode()
    require(len(raw) <= limit, "report too large")
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as handle:
        name = Path(handle.name)
        handle.write(raw)
        os.fchmod(handle.fileno(), mode)
    try:
        os.replace(name, path)
    finally:
        name.unlink(missing_ok=True)


def admission(private, public, log):
    uid = pwd.getpwnam("tor-seo-crawler").pw_uid
    gid = grp.getgrnam("tor-seo-crawler").gr_gid
    reader = grp.getgrnam("tor-seo-read").gr_gid
    require(uid != 0 and os.geteuid() == uid and os.getegid() == gid, "unexpected service user")
    for path, owner, group, mode, kind in (
        (private, uid, gid, 0o700, stat.S_ISDIR),
        (public, uid, reader, 0o2750, stat.S_ISDIR),
        (log.parent, 0, gid, 0o750, stat.S_ISDIR),
        (log, 0, gid, 0o640, stat.S_ISREG),
    ):
        meta = path.lstat()
        require(path.resolve(strict=True) == path and kind(meta.st_mode)
                and (meta.st_uid, meta.st_gid, stat.S_IMODE(meta.st_mode)) ==
                (owner, group, mode), "unsafe collector storage")
        require(not {"system.posix_acl_access", "system.posix_acl_default"}
                & set(os.listxattr(path)), "unexpected access ACL")
    # Require actual bounded filesystems, not merely logrotate preferences.
    for path, limit in ((log.parent, 40), (private, 8)):
        fs = os.statvfs(path)
        require(os.path.ismount(path)
                and 0 < fs.f_blocks * fs.f_frsize <= limit * 1024**2,
                "unbounded private storage")
    groups = set(os.getgroups()) | {gid}
    web_groups = set(os.getgrouplist("tor-web", pwd.getpwnam("tor-web").pw_gid))
    require(groups <= {gid, reader} and reader in groups
            and uid != pwd.getpwnam("tor-web").pw_uid
            and gid not in web_groups, "unsafe group membership")


def main():
    if sys.argv[1:] == ["--dns"]:
        dns_child()
        return
    require(len(sys.argv) == 1, "unexpected args")
    private = Path("/var/lib/tor-seo/crawler-private")
    public = Path("/var/lib/tor-seo/public/crawlers")
    log = Path("/var/log/tor-crawler/claims.log")
    admission(private, public, log)
    with (private / "run.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        now = int(time.time())
        cache_path = private / "cache.json"
        try:
            cache = cached(read_regular(cache_path, MAX_CACHE)[0], now)
        except FileNotFoundError:
            cache = {}
        groups, unknown, partial, invalid = observe(log, now)
        rows, saved, lookups = summarize(groups, unknown, cache, now, lookup)
        publish(cache_path, saved, 0o600, MAX_CACHE)
        publish(public / "summary.json", {
            "schema": "tor.seo.crawlers.v1", "from": now - WINDOW, "to": now,
            "partial": partial, "invalid": invalid, "lookups": lookups,
            "rows": rows,
        }, 0o640, 8192)
        print(f"TOR_SEO_CRAWLERS_OK lookups={lookups} partial={int(partial)}")


if __name__ == "__main__":
    try:
        main()
    except (ValueError, OSError, KeyError, TypeError, OverflowError, RuntimeError) as exc:
        # Never log a private address, hostname or malformed input.
        print(f"TOR_SEO_CRAWLERS_UNAVAILABLE {type(exc).__name__}", file=sys.stderr)
        raise SystemExit(2)
