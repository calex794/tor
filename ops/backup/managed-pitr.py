#!/usr/bin/python3 -I
# TOR_MANAGED_BACKUP_V1
"""Schedule physical PG18 backups only after explicit external WAL acceptance."""
from __future__ import annotations

import hashlib
import importlib.util
import json
import os
from pathlib import Path
import pwd
import re
import stat
import subprocess
import sys
import time


def load(name, file):
    path = Path(__file__).with_name(file)
    # Repository layout differs from installed companion layout.
    if not path.is_file() and file == "check-pgbackrest-archive-health.py":
        path = path.parent.parent / file
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


backup = load("managed_backup", "managed-backup.py")
health = load("archive_health", "check-pgbackrest-archive-health.py")
CONFIG = Path("/etc/pgbackrest/pgbackrest.conf")
INCLUDES = CONFIG.parent / "conf.d"
APPROVAL = backup.ROOT / "offsite-pitr-approved.json"
STATE_NAME = "pitr-health.json"
LEGACY_TIMERS = tuple(
    Path(directory) / ("tor-pgbackrest-" + name + ".timer")
    for directory in ("/etc/systemd/system", "/usr/lib/systemd/system", "/run/systemd/system")
    for name in ("full", "diff", "health")
)
DAY = 86400
WEEK = 7 * DAY
PG = {
    "pg1-path": "/var/lib/postgresql/18/main",
    "pg1-port": "5432",
    "pg1-socket-path": "/var/run/postgresql",
}
FIXED = {
    "repo1-type": "s3", "repo1-s3-uri-style": "path",
    "repo1-s3-key-type": "shared", "repo1-cipher-type": "aes-256-cbc",
}
SECRET_FIELDS = {"repo1-s3-key", "repo1-s3-key-secret", "repo1-cipher-pass"}
REQUIRED = set(FIXED) | SECRET_FIELDS | {
    "repo1-s3-bucket", "repo1-s3-endpoint", "repo1-s3-region", "repo1-path",
}
OPTIONAL = {
    "repo1-retention-full", "repo1-retention-diff", "repo1-storage-verify-tls",
    "start-fast", "compress-type", "process-max", "expire-auto",
}
IDENTITY_SQL = """
SELECT json_build_object(
 'system_id', system_identifier::text,
 'version_num', current_setting('server_version_num')::integer,
 'in_recovery', pg_is_in_recovery()
)::text FROM pg_control_system();
"""
require = backup.require


def parse_config(raw):
    sections = {}
    section = None
    for line in raw.decode("ascii").splitlines():
        if not line or line.startswith("#"):
            continue
        if line in ("[global]", "[tor]"):
            section = line[1:-1]
            require(section not in sections, "duplicate_pitr_section")
            sections[section] = {}
            continue
        key, sep, value = line.partition("=")
        require(section is not None and sep and key not in sections[section]
                and re.fullmatch(r"[A-Za-z0-9_./:+@=-]+", value),
                "invalid_pitr_config")
        sections[section][key] = value
    require(set(sections) == {"global", "tor"} and sections["tor"] == PG,
            "invalid_pitr_cluster")
    g = sections["global"]
    require(REQUIRED <= g.keys() <= REQUIRED | OPTIONAL
            and all(g.get(k) == v for k, v in FIXED.items()), "invalid_pitr_repository")
    bucket = g["repo1-s3-bucket"]
    require(re.fullmatch(r"[a-z0-9][a-z0-9.-]{1,61}[a-z0-9]", bucket)
            and ".." not in bucket and bucket != "tore", "unsafe_pitr_bucket")
    require(re.fullmatch(r"[A-Za-z0-9.-]+\.[A-Za-z0-9.-]+", g["repo1-s3-endpoint"])
            and ".." not in g["repo1-s3-endpoint"]
            and g["repo1-s3-endpoint"].split(".")[0].lower() != "tore",
            "unsafe_pitr_endpoint")
    require(re.fullmatch(r"/[A-Za-z0-9_.-]+(?:/[A-Za-z0-9_.-]+)*", g["repo1-path"])
            and all(x not in (".", "..") for x in g["repo1-path"].split("/")[1:]),
            "unsafe_pitr_repo_path")
    require(len(g["repo1-cipher-pass"]) >= 32
            and not any(g[k].startswith("REPLACE_WITH_") for k in REQUIRED),
            "invalid_pitr_secret")
    require(g.get("repo1-storage-verify-tls", "y") == "y"
            and g.get("expire-auto") == "n", "unsafe_pitr_retention_or_tls")
    require(g.get("process-max", "1") in ("1", "2")
            and g.get("start-fast", "n") in ("y", "n")
            and g.get("compress-type", "zst") in ("zst", "gz", "lz4"),
            "unsafe_pitr_resource_settings")
    return g


def trusted_directory(path):
    s = path.lstat()
    require(path.resolve(strict=True) == path and stat.S_ISDIR(s.st_mode)
            and s.st_uid == 0 and not s.st_mode & 0o022, "unsafe_pitr_directory")


def read_config():
    # The daemon and archive-push read the same fixed config. PostgreSQL may
    # read it but cannot change the approved bytes or introduce new includes.
    for path in CONFIG.parents:
        trusted_directory(path)
    require(CONFIG.resolve(strict=True) == CONFIG, "unsafe_pitr_config_path")
    if os.path.lexists(INCLUDES):
        trusted_directory(INCLUDES)
        require(not any(p.name.endswith(".conf") for p in INCLUDES.iterdir()),
                "unapproved_pitr_include")
    fd = os.open(CONFIG, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    with os.fdopen(fd, "rb") as stream:
        s = os.fstat(stream.fileno())
        require(stat.S_ISREG(s.st_mode) and s.st_nlink == 1 and s.st_uid == 0
                and s.st_gid == pwd.getpwnam("postgres").pw_gid
                and stat.S_IMODE(s.st_mode) == 0o640, "unsafe_pitr_config_mode")
        data = stream.read(65537)
    require(0 < len(data) <= 65536, "invalid_pitr_config_size")
    return data


def approved():
    require(not any(os.path.lexists(path) for path in LEGACY_TIMERS),
            "legacy_pitr_timer_review_required")
    require(os.path.lexists(APPROVAL) and os.path.lexists(CONFIG),
            "pitr_external_acceptance_required")
    raw = read_config()
    parsed = parse_config(raw)
    record = json.loads(backup.read_file(APPROVAL, 0o600))
    digest = hashlib.sha256(raw).hexdigest()
    require(isinstance(record, dict) and set(record) ==
            {"schema_version", "config_sha256", "system_id"}
            and type(record["schema_version"]) is int and record["schema_version"] == 1
            and record["config_sha256"] == digest
            and isinstance(record["system_id"], str)
            and re.fullmatch(r"[1-9][0-9]{0,19}", record["system_id"]),
            "pitr_approval_changed")
    # Reject another active TOR content bucket as the archive destination,
    # including a future bucket rename. Do not copy application credentials.
    for name in ("tor-app.env", "tor-runtime.env"):
        path = backup.ROOT / name
        if name == "tor-runtime.env" and not os.path.lexists(path):
            continue
        for line in backup.read_file(path, 0o600).decode("utf-8").splitlines():
            k, _, v = line.partition("=")
            if k in {"TOR_FREE_S3_BUCKET", "TOR_COVER_S3_BUCKET",
                     "TOR_CHAPTER_IMPORT_S3_BUCKET", "TOR_PAID_S3_BUCKET"}:
                require(v != parsed["repo1-s3-bucket"], "pitr_live_bucket_refused")
    return digest, record["system_id"]


def pg_json(sql):
    out = backup.call(
        ["/usr/sbin/runuser", "-u", "postgres", "--", "/usr/bin/env", "-i",
         "PATH=/usr/bin:/bin", "LC_ALL=C", health.PSQL, "-X", "-w", "-At",
         "-v", "ON_ERROR_STOP=1", "-h", "/var/run/postgresql", "-p", "5432",
         "-d", "tor", "-c", sql], capture=True, timeout=20, label="pitr_pg_unavailable")
    return json.loads(out)


def require_cluster(system_id):
    ident = pg_json(IDENTITY_SQL)
    require(ident.get("system_id") == system_id
            and type(ident.get("version_num")) is int
            and 180000 <= ident["version_num"] < 190000
            and ident.get("in_recovery") is False, "pitr_cluster_mismatch")
    pg = pg_json(health.SQL)
    require(pg.get("data_directory") == PG["pg1-path"]
            and pg.get("archive_mode") == "on"
            and pg.get("archive_command") == "pgbackrest --stanza=tor archive-push %p"
            and pg.get("wal_level") in ("replica", "logical")
            and type(pg.get("archive_timeout_seconds")) is int
            and 0 < pg["archive_timeout_seconds"] <= health.ARCHIVE_TIMEOUT_SECONDS,
            "pitr_wal_not_activated")
    return pg


def pgbackrest(*args, capture=False, timeout=60):
    # Explicit config and a clean environment. Never inherit live S3 keys.
    # The shared pgBackRest lock path is not split into a private /tmp.
    return backup.call(
        ["/usr/sbin/runuser", "-u", "postgres", "--", "/usr/bin/env", "-i",
         "PATH=/usr/bin:/bin", "LC_ALL=C", "/usr/bin/pgbackrest",
         "--config=" + str(CONFIG), "--stanza=tor", "--repo=1",
         "--log-level-file=off", *args],
        capture=capture, timeout=timeout, label="pitr_repository_operation_failed")


def current_catalog(data, system_id, now):
    require(isinstance(data, list) and len(data) == 1, "invalid_pitr_catalog")
    stanza = data[0]
    require(isinstance(stanza, dict), "invalid_pitr_catalog")
    require(stanza.get("name") == "tor" and stanza.get("status", {}).get("code") == 0,
            "pitr_repository_unhealthy")
    dbs = stanza.get("db", [])
    require(isinstance(dbs, list), "invalid_pitr_database_catalog")
    db = [d for d in dbs if d.get("repo-key") == 1 and d.get("version") == "18"
          and str(d.get("system-id")) == system_id]
    require(len(db) == 1 and type(db[0].get("id")) is int, "pitr_repository_cluster_mismatch")
    selected = []
    items = stanza.get("backup", [])
    require(isinstance(items, list), "invalid_pitr_backup_catalog")
    for item in items:
        require(isinstance(item, dict), "invalid_pitr_backup_receipt")
        ref = item.get("database", {})
        if ref.get("id") != db[0]["id"] or ref.get("repo-key") != 1:
            continue
        stop = item.get("timestamp", {}).get("stop")
        require(type(item.get("error")) is bool
                and item.get("type") in ("full", "diff", "incr")
                and type(stop) is int and 0 < stop <= now + 300
                and isinstance(item.get("label"), str) and item["label"],
                "invalid_pitr_backup_receipt")
        if not item["error"]:
            selected.append(item)
    require(any(b["type"] == "full" for b in selected), "pitr_initial_full_required")
    # Only current-cluster receipts participate in the schedule and health.
    return [{**stanza, "backup": selected}]


def catalog(system_id, now):
    return current_catalog(json.loads(pgbackrest("--output=json", "info", capture=True)), system_id, now)


def backup_due(data, now):
    records = data[0]["backup"]
    full = max(b["timestamp"]["stop"] for b in records if b["type"] == "full")
    last = max(b["timestamp"]["stop"] for b in records)
    if now - full >= WEEK:
        return "full"
    if now - last >= DAY:
        return "diff"
    return None


def schedule():
    pin, sid = approved()
    require_cluster(sid)
    now = int(time.time())
    pending, free = health.collect_pending(now)
    require(free >= health.MIN_FREE_PERCENT, "pitr_low_wal_disk_space")
    require(not pending or max(pending) <= health.READY_LIMIT_SECONDS,
            "pitr_wal_backlog")
    previous = catalog(sid, now)
    kind = backup_due(previous, now)
    if kind is None:
        print("TOR_PITR_BACKUP_NOT_DUE")
        return
    require(approved() == (pin, sid), "pitr_approval_changed")
    # pgBackRest itself coordinates with manual backups. Never expire old
    # backups or WAL automatically, even if an operator has set retention.
    pgbackrest("--type=" + kind, "--archive-check", "--no-expire-auto",
               "backup", timeout=5 * 3600)
    require(approved() == (pin, sid), "pitr_approval_changed")
    require_cluster(sid)
    finished = int(time.time())
    current = catalog(sid, finished)
    labels = {b.get("label") for b in previous[0]["backup"]}
    require(any(b.get("label") and b["label"] not in labels
                and b["type"] == kind and b["timestamp"]["stop"] >= now - 5
                for b in current[0]["backup"]), "pitr_new_backup_not_confirmed")
    print("TOR_PITR_PHYSICAL_BACKUP_OK type=" + kind)


def check_health():
    pin, sid = approved()
    pg = require_cluster(sid)
    now = int(time.time())
    repo = catalog(sid, now)
    ages, free = health.collect_pending(now)
    facts = health.evaluate(pg, repo, ages, free, now)
    require(approved() == (pin, sid), "pitr_approval_changed")
    backup.state_write({"approval": pin, "checked_at": now, "status": "OK",
                        "facts": facts}, STATE_NAME)
    print("TOR_PITR_HEALTH " + json.dumps(facts, sort_keys=True, separators=(",", ":")))


def local_status():
    # Freshness of a local observation, not an external proof of restore.
    try:
        pin, _ = approved()
        s = backup.state_read(STATE_NAME)
        at = s.get("checked_at")
        now = int(time.time())
        if not s:
            value = "STALE"
        elif s.get("approval") != pin or s.get("status") != "OK":
            value = "BLOCKED"
        elif type(at) is not int or at > now or now - at > 10 * 60:
            value = "STALE"
        else:
            value = "OK"
    except (OSError, ValueError, TypeError, KeyError, AttributeError):
        value = "BLOCKED"
    print("PITR_HEALTH=" + value)
    print("LOCAL_EVIDENCE_ONLY remote_restore_not_proved")
    return 0 if value == "OK" else 1


def main():
    os.umask(0o077)
    require(os.geteuid() == 0 and "GITHUB_ACTIONS" not in os.environ,
            "operator_host_required")
    require(len(sys.argv) == 2 and sys.argv[1] in ("backup", "health", "status"),
            "invalid_mode")
    if sys.argv[1] == "status":
        return local_status()
    if sys.argv[1] == "health":
        try:
            check_health()
        except (backup.Refused, health.HealthError, OSError, ValueError, TypeError,
                KeyError, AttributeError, subprocess.SubprocessError):
            backup.state_write({"status": "BLOCKED", "checked_at": int(time.time())}, STATE_NAME)
            raise
    else:
        schedule()
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (backup.Refused, health.HealthError) as failure:
        print("TOR_MANAGED_PITR_BLOCKED " + str(failure), file=sys.stderr)
        sys.exit(1)
    except (OSError, ValueError, TypeError, KeyError, AttributeError, subprocess.SubprocessError):
        print("TOR_MANAGED_PITR_FAILED", file=sys.stderr)
        sys.exit(1)
