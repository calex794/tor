#!/usr/bin/python3 -I
# TOR SEC-DASHBOARD MANAGED V1
"""Signed V2 dashboard admission and fixed, aggregate-only Fail2ban collection."""

import fcntl
import grp
import ipaddress
import json
import os
from pathlib import Path
import pwd
import re
import sqlite3
import stat
import subprocess
import sys
import tempfile
import time

ROOT = Path("/var/lib/tor-security-dashboard")
READER = "tor-dashboard-read"
SCRIPT = Path("/usr/local/libexec/tor-security-dashboard.py")
UNITS = Path("/etc/systemd/system")
LOCK = Path("/run/lock/tor-one-click-release.lock")
DB = Path("/var/lib/fail2ban/fail2ban.sqlite3")
JAIL = "tor-wordpress"
MARKER = b"# TOR SEC-DASHBOARD MANAGED V1"
DAY = 86400
ENV = {"PATH": "/usr/sbin:/usr/bin:/sbin:/bin", "LC_ALL": "C", "HOME": "/root"}
SERVICE_NAME = "tor-security-dashboard-fail2ban.service"
TIMER_NAME = "tor-security-dashboard-fail2ban.timer"
SERVICE = b"""# TOR SEC-DASHBOARD MANAGED V1
[Unit]
Description=TOR aggregate-only Fail2ban observation
ConditionPathExists=/usr/bin/fail2ban-client

[Service]
Type=oneshot
User=root
Group=root
ExecStart=/usr/bin/python3 -I /usr/local/libexec/tor-security-dashboard.py --collect
UMask=0077
ProtectSystem=strict
ProtectHome=yes
PrivateTmp=yes
PrivateNetwork=yes
PrivateDevices=yes
NoNewPrivileges=yes
CapabilityBoundingSet=
RestrictAddressFamilies=AF_UNIX
RestrictSUIDSGID=yes
ProtectKernelTunables=yes
ProtectKernelModules=yes
ProtectControlGroups=yes
ReadWritePaths=/var/lib/tor-security-dashboard/fail2ban
MemoryMax=96M
TasksMax=16
LimitFSIZE=4194304
TimeoutStartSec=45s
Nice=10
"""
TIMER = b"""# TOR SEC-DASHBOARD MANAGED V1
[Unit]
Description=TOR Fail2ban observation every 15 minutes

[Timer]
OnCalendar=*-*-* *:00/15:00 UTC
AccuracySec=30s
Persistent=true
Unit=tor-security-dashboard-fail2ban.service

[Install]
WantedBy=timers.target
"""


class Refused(ValueError):
    pass


def require(condition):
    if not condition:
        raise Refused("dashboard operation refused")


def trusted(path, uid=0, gid=0, *, directory=False, mode=None):
    info = path.lstat()
    require(path.resolve(strict=True) == path and info.st_uid == uid
            and info.st_gid == gid and not info.st_mode & 0o022)
    require(stat.S_ISDIR(info.st_mode) if directory else
            stat.S_ISREG(info.st_mode) and info.st_nlink == 1)
    require(mode is None or stat.S_IMODE(info.st_mode) == mode)
    return info


def parent_chain(path):
    for parent in path.parents:
        trusted(parent, directory=True)


def directory(path, uid=0, gid=0, mode=0o755):
    trusted(path.parent, directory=True)
    if not os.path.lexists(path):
        path.mkdir(mode=0o700)
        os.chown(path, uid, gid)
        path.chmod(mode)
    trusted(path, uid, gid, directory=True, mode=mode)


def run(args, timeout=10):
    with tempfile.TemporaryFile() as output:
        result = subprocess.run(args, env=ENV, stdin=subprocess.DEVNULL,
                                stdout=output, stderr=subprocess.DEVNULL,
                                timeout=timeout, check=False)
        require(result.returncode == 0)
        output.seek(0)
        raw = output.read(1024 * 1024 + 1)
    require(len(raw) <= 1024 * 1024)
    return raw.decode("utf-8").strip()


def sync_dir(path):
    fd = os.open(path, os.O_DIRECTORY | os.O_RDONLY | os.O_NOFOLLOW)
    try:
        os.fsync(fd)
    finally:
        os.close(fd)


def atomic_write(path, data, mode, gid=0, *, managed=False):
    # The root writer never publishes into the tor-security-owned directory.
    trusted(path.parent, gid=path.parent.stat().st_gid, directory=True)
    have = os.path.lexists(path)
    if have:
        info = trusted(path, gid=gid, mode=mode)
        require(info.st_size <= 65536)
        before = path.read_bytes()
        if before == data:
            return
        if managed:
            require(MARKER in before.splitlines())
    fd, name = tempfile.mkstemp(prefix=".tor-dashboard-", dir=path.parent)
    temporary = Path(name)
    try:
        with os.fdopen(fd, "wb") as stream:
            os.fchown(stream.fileno(), 0, gid)
            os.fchmod(stream.fileno(), mode)
            stream.write(data)
            stream.flush()
            os.fsync(stream.fileno())
        if have:
            trusted(path, gid=gid, mode=mode)
            require(path.read_bytes() == before)
            os.replace(temporary, path)
        else:
            os.link(temporary, path, follow_symlinks=False)
            temporary.unlink()
        sync_dir(path.parent)
    finally:
        temporary.unlink(missing_ok=True)


def prepare_signed(source, candidate):
    """Only normal signed V2 activation, while the parent holds release lock."""
    try:
        require(os.geteuid() == 0 and os.environ.get("TOR_RELEASE_SIGNED_V2") == "1")
        os.umask(0o077)
        path = Path(candidate)
        parent_chain(path)
        trusted(path)
        require(path.name == "go-live-postgres-vps.sh"
                and path.parent.parent == Path("/opt/tor/releases")
                and re.fullmatch(r"[a-f0-9]{40}", path.parent.name))
        trusted(LOCK, mode=0o600)
        fd = os.open(LOCK, os.O_RDWR | os.O_NOFOLLOW)
        try:
            try:
                fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except BlockingIOError:
                pass
            else:
                raise Refused("release lock not held")
        finally:
            os.close(fd)
        require(isinstance(source, bytes) and 0 < len(source) <= 65536
                and MARKER in source.splitlines())
        compile(source, "dashboard-ops", "exec")

        web_name = run(["/usr/bin/systemctl", "show", "tor-web.service",
                        "--property=User", "--value"])
        # Legacy deployments may run tor-web as the fixed tor-deploy account.
        # Never grant a group to root or an arbitrary configured principal.
        require(web_name in ("tor-web", "tor-deploy"))
        web = pwd.getpwnam(web_name)
        require(web.pw_uid != 0 and web.pw_gid != 0)
        try:
            analyst = pwd.getpwnam("tor-security")
        except KeyError:
            run(["/usr/sbin/useradd", "--system", "--user-group",
                 "--no-create-home", "--shell", "/usr/sbin/nologin", "tor-security"])
            analyst = pwd.getpwnam("tor-security")
        analyst_group = grp.getgrnam("tor-security")
        require(analyst.pw_uid not in (0, web.pw_uid)
                and analyst.pw_gid == analyst_group.gr_gid != 0)
        try:
            reader = grp.getgrnam(READER)
        except KeyError:
            run(["/usr/sbin/groupadd", "--system", READER])
            reader = grp.getgrnam(READER)
        require(reader.gr_gid not in (0, analyst.pw_gid, web.pw_gid)
                and set(reader.gr_mem) <= {web_name}
                and not any(p.pw_gid == reader.gr_gid for p in pwd.getpwall()))
        forbidden = {analyst.pw_gid, grp.getgrnam("adm").gr_gid}
        require(not forbidden.intersection(os.getgrouplist(web_name, web.pw_gid)))

        parent_chain(ROOT)
        directory(ROOT)
        directory(ROOT / "public", analyst.pw_uid, reader.gr_gid, 0o2750)
        directory(ROOT / "fail2ban", 0, reader.gr_gid, 0o750)
        parent_chain(SCRIPT.parent)
        if not os.path.lexists(SCRIPT.parent):
            directory(SCRIPT.parent)
        trusted(SCRIPT.parent, directory=True)
        parent_chain(UNITS)
        trusted(UNITS, directory=True)
        for target, data, mode in (
                (SCRIPT, source, 0o755),
                (UNITS / SERVICE_NAME, SERVICE, 0o644),
                (UNITS / TIMER_NAME, TIMER, 0o644)):
            atomic_write(target, data, mode, managed=True)
        run(["/usr/bin/systemd-analyze", "verify",
             str(UNITS / SERVICE_NAME), str(UNITS / TIMER_NAME)], timeout=20)
        if web_name not in reader.gr_mem:
            run(["/usr/bin/gpasswd", "-a", web_name, READER])
        require(reader.gr_gid in os.getgrouplist(web_name, web.pw_gid))
        print("TOR_SECURITY_DASHBOARD_PREPARED", flush=True)
        return 0
    except (OSError, ValueError, KeyError, SyntaxError, subprocess.SubprocessError):
        print("TOR_SECURITY_DASHBOARD_PREPARE_REFUSED", file=sys.stderr, flush=True)
        return 2


def client(*args):
    return run(["/usr/bin/fail2ban-client", *args], timeout=5)


def status(text):
    require(text.splitlines()[0] == "Status for the jail: " + JAIL if text else False)
    fields = {
        "currently_failed": "Currently failed",
        "total_failed": "Total failed",
        "currently_banned": "Currently banned",
        "total_banned": "Total banned",
    }
    out = {}
    for key, label in fields.items():
        matches = re.findall(r"(?m)^[|\x60\-\s]*" + label + r":\s*([0-9]+)[ \t]*$", text)
        require(len(matches) == 1 and len(matches[0]) <= 18)
        out[key] = int(matches[0])
    # Raw addresses remain in collector memory only; never export the list.
    matches = re.findall(r"(?m)^[|\x60\- \t]*Banned IP list:[ \t]*(.*)$", text)
    addresses = None
    if len(matches) == 1:
        try:
            items = [ipaddress.ip_address(v) for v in matches[0].split()]
            if len(items) == len(set(items)) == out["currently_banned"]:
                addresses = set(items)
        except ValueError:
            pass
    return out, addresses


DURATIONS = (1, 7, 30, 90, 365)
DURATION_RE = re.compile(
    r"(\S+)\s+\d{4}-\d\d-\d\d \d\d:\d\d:\d\d\s+\+\s+(-?\d{1,12})"
    r"\s+=\s+\d{4}-\d\d-\d\d \d\d:\d\d:\d\d")


def duration_counts(text, addresses):
    if addresses is None:
        return None
    counts = {str(d): 0 for d in DURATIONS}
    counts.update(other=0, permanent=0)
    observed = set()
    for line in text.splitlines():
        match = DURATION_RE.fullmatch(line.strip())
        if not match:
            return None
        try:
            address = ipaddress.ip_address(match[1])
        except ValueError:
            return None
        if address in observed:
            return None
        observed.add(address)
        seconds = int(match[2])
        if seconds == -1:
            key = "permanent"
        elif seconds >= 0:
            days, remainder = divmod(seconds, DAY)
            key = str(days) if not remainder and days in DURATIONS else "other"
        else:
            return None
        counts[key] += 1
    return counts if observed == addresses else None


def db_counts(connection, start, end):
    # Counts of retained ban records, not an audit of every firewall action.
    row = connection.execute(
        "SELECT COUNT(*), COALESCE(SUM(CASE WHEN bancount > 1 THEN 1 ELSE 0 END), 0) "
        "FROM bans WHERE jail = ? AND timeofban >= ? AND timeofban < ?",
        (JAIL, start, end),
    ).fetchone()
    require(row is not None and all(type(n) is int and n >= 0 for n in row)
            and row[1] <= row[0])
    return {"recorded_bans": row[0], "repeat_records": row[1]}


def database_history(now):
    configured = client("get", "dbfile")
    require(configured in (str(DB), "Current database file is:\n\x60- " + str(DB)))
    parent_chain(DB)
    info = trusted(DB)
    require(info.st_size <= 256 * 1024 * 1024)
    for suffix in ("-wal", "-shm", "-journal"):
        sidecar = DB.with_name(DB.name + suffix)
        if os.path.lexists(sidecar):
            require(trusted(sidecar).st_size <= 256 * 1024 * 1024)
    purge = None
    try:
        response = client("get", "dbpurgeage")
        match = re.fullmatch(r"(?:Current database purge age is:\n\x60- )?([0-9]{1,12})(?:seconds)?", response)
        if match:
            purge = int(match[1])
    except (OSError, ValueError, subprocess.SubprocessError):
        pass
    start = now - DAY
    with sqlite3.connect(DB.as_uri() + "?mode=ro", uri=True, timeout=1) as connection:
        connection.execute("PRAGMA query_only=ON")
        connection.execute("PRAGMA trusted_schema=OFF")
        deadline = time.monotonic() + 2
        connection.set_progress_handler(lambda: int(time.monotonic() > deadline), 1000)
        result = db_counts(connection, start, now)
    return {"from": start, "to": now, "purge_age_seconds": purge, **result}


def collect():
    require(os.geteuid() == 0)
    reader = grp.getgrnam(READER)
    parent_chain(ROOT)
    trusted(ROOT, directory=True, mode=0o755)
    target = ROOT / "fail2ban"
    trusted(target, gid=reader.gr_gid, directory=True, mode=0o750)
    now = int(time.time())
    counters, addresses = status(client("status", JAIL))
    durations = None
    try:
        durations = duration_counts(client("get", JAIL, "banip", "--with-time"), addresses)
    except (OSError, ValueError, subprocess.SubprocessError):
        pass
    history = None
    try:
        history = database_history(now)
    except (OSError, ValueError, sqlite3.Error, subprocess.SubprocessError):
        pass
    report = {"version": 1, "observed_at": now, **counters,
              "active_durations": durations, "history": history}
    data = json.dumps(report, sort_keys=True, separators=(",", ":")).encode("ascii") + b"\n"
    require(len(data) <= 16384)
    atomic_write(target / "latest.json", data, 0o640, reader.gr_gid)


def main():
    try:
        require(sys.argv[1:] == ["--collect"])
        os.umask(0o077)
        collect()
    except (OSError, ValueError, KeyError, sqlite3.Error, subprocess.SubprocessError):
        print("TOR_SECURITY_FAIL2BAN_UNAVAILABLE", file=sys.stderr, flush=True)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
