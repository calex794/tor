#!/usr/bin/python3 -I
# TOR_MANAGED_BACKUP_V1
"""Default scheduled configuration and logical PG18 backup; never restore or prune."""
from __future__ import annotations

import fcntl
import hashlib
import io
import json
import os
from pathlib import Path
import re
import shutil
import stat
import subprocess
import sys
import tarfile
import tempfile
import time
from urllib.parse import urlsplit

ROOT = Path("/etc/tor")
STATE = Path("/var/lib/tor-managed-backup")
CACHE = "/run/tor-managed-backup/cache"
CONFIG = ROOT / "offsite-backup.env"
PASSWORD = ROOT / "offsite-restic-password"
APPROVAL = ROOT / "offsite-backup-approved.sha256"
SAFE_ENV = {"PATH": "/usr/sbin:/usr/bin:/sbin:/bin", "LC_ALL": "C", "HOME": "/root"}
PACKAGES = ("restic", "rclone", "age", "pgbackrest")
REQUIRED = {"RESTIC_REPOSITORY", "RESTIC_PASSWORD_FILE", "AWS_ACCESS_KEY_ID", "AWS_SECRET_ACCESS_KEY"}
OPTIONAL = {"AWS_REGION", "AWS_DEFAULT_REGION"}
CONFIG_FILES = (
    ("/etc/tor/tor-app.env", 0o600, True),
    ("/etc/tor/tor-migrator.env", 0o600, True),
    ("/etc/tor/tor-runtime.env", 0o600, False),
    ("/etc/tor/tor-rust-metrics.token", 0o600, False),
    ("/etc/tor/tor-release-allowed-signers", 0o644, True),
    ("/etc/systemd/system/tor-web.service", 0o644, True),
    ("/etc/systemd/system/tor-web.service.d/20-postgres.conf", 0o644, True),
    ("/etc/systemd/system/tor-web.service.d/30-runtime.conf", 0o644, False),
    ("/etc/systemd/system/tor-web.service.d/40-tor-release.conf", 0o644, False),
)
DAY = 86400


class Refused(ValueError):
    pass


def require(condition, reason):
    if not condition:
        raise Refused(reason)


def read_file(path, mode):
    """Fixed paths only; no links, aliases, unexpected permissions or huge inputs."""
    require(path.resolve(strict=True) == path, "unsafe_path")
    for parent in path.parents:
        info = parent.lstat()
        require(stat.S_ISDIR(info.st_mode) and info.st_uid == info.st_gid == 0
                and not info.st_mode & 0o022, "unsafe_parent")
    fd = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    with os.fdopen(fd, "rb") as stream:
        info = os.fstat(stream.fileno())
        require(stat.S_ISREG(info.st_mode) and info.st_nlink == 1
                and info.st_uid == info.st_gid == 0
                and stat.S_IMODE(info.st_mode) == mode, "unsafe_file")
        data = stream.read(1024 * 1024 + 1)
        require(0 < len(data) <= 1024 * 1024, "invalid_file_size")
    return data


def config_env(raw):
    """Strict assignments, never source shell. Reject live bucket and unknown keys."""
    values = {}
    for line in raw.decode("ascii").splitlines():
        if not line or line.startswith("#"):
            continue
        name, sep, value = line.partition("=")
        require(sep and name in REQUIRED | OPTIONAL and name not in values
                and re.fullmatch(r"[A-Za-z0-9_./:+@=-]+", value), "invalid_backup_config")
        values[name] = value
    require(REQUIRED <= values.keys(), "missing_backup_config")
    require(values["RESTIC_PASSWORD_FILE"] == str(PASSWORD), "invalid_password_path")
    url = values["RESTIC_REPOSITORY"]
    require(url.startswith("s3:https://"), "invalid_backup_repository")
    target = urlsplit(url[3:])
    parts = target.path.strip("/").split("/")
    require(target.hostname and target.scheme == "https" and not target.username
            and not target.password and not target.query and not target.fragment
            and len(parts) >= 2 and all(re.fullmatch(r"[A-Za-z0-9_.-]+", x)
                                       and x not in (".", "..") for x in parts)
            and "tore" not in (parts[0].lower(), target.hostname.split(".")[0].lower()),
            "invalid_backup_repository")
    return {**SAFE_ENV, **values, "RESTIC_CACHE_DIR": CACHE}


def approved_environment():
    require(os.path.lexists(CONFIG) and os.path.lexists(PASSWORD)
            and os.path.lexists(APPROVAL), "external_repository_not_approved")
    raw = read_file(CONFIG, 0o600)
    env = config_env(raw)
    secret = read_file(PASSWORD, 0o600)
    # Bind approval to exact credentials/destination and decryption material.
    pin = hashlib.sha256(raw + b"\0" + secret).hexdigest()
    require(read_file(APPROVAL, 0o600) == (pin + "\n").encode("ascii"),
            "external_repository_approval_changed")
    return env, pin


def call(args, *, env=SAFE_ENV, data=None, timeout=600, capture=False, label):
    result = subprocess.run(args, env=env, input=data, timeout=timeout, check=False,
                            stdout=subprocess.PIPE if capture else subprocess.DEVNULL,
                            stderr=subprocess.DEVNULL)
    require(result.returncode == 0, label)
    return result.stdout


def prepare_tools():
    missing = [package for package in PACKAGES if not shutil.which(package, path=SAFE_ENV["PATH"])]
    if missing:
        env = {**SAFE_ENV, "DEBIAN_FRONTEND": "noninteractive", "NEEDRESTART_MODE": "l"}
        call(["apt-get", "-q", "update"], env=env, label="package_index_failed")
        call(["apt-get", "-q", "-y", "--no-install-recommends", "--no-upgrade",
              "install", *missing], env=env, label="package_install_failed")
    for package in PACKAGES:
        require(shutil.which(package, path=SAFE_ENV["PATH"]), "dependency_missing")
    print("TOR_BACKUP_TOOLS_INSTALLED")


def check_restic():
    version = call(["restic", "version"], capture=True, label="restic_version_failed")
    match = re.match(rb"restic (\d+)\.(\d+)\.(\d+)(?:\s|$)", version)
    require(match and tuple(map(int, match.groups())) >= (0, 17, 0),
            "restic_0_17_required")


def configuration_archive(files=CONFIG_FILES):
    """Capture only application config, never the backup password or private age identity."""
    entries = {}
    output = io.BytesIO()
    with tarfile.open(fileobj=output, mode="w") as archive:
        for name, mode, required in files:
            path = Path(name)
            if not os.path.lexists(path):
                require(not required, "required_configuration_missing")
                continue
            data = read_file(path, mode)
            entries[name] = data
            info = tarfile.TarInfo(name.lstrip("/"))
            info.mode, info.uid, info.gid, info.size = mode, 0, 0, len(data)
            # Stable archive for dedup; exact bytes and modes, not wall-clock mtime.
            archive.addfile(info, io.BytesIO(data))
    require(("/etc/tor/tor-runtime.env" in entries) ==
            ("/etc/systemd/system/tor-web.service.d/30-runtime.conf" in entries),
            "runtime_pair_missing")
    return output.getvalue()


def state_read(filename="last-success.json"):
    path = STATE / filename
    if not os.path.lexists(path):
        return {}
    result = json.loads(read_file(path, 0o600))
    require(isinstance(result, dict), "invalid_backup_state")
    return result


def state_write(result, target="last-success.json"):
    fd, filename = tempfile.mkstemp(prefix=".last-success-", dir=STATE)
    try:
        with os.fdopen(fd, "w", encoding="ascii") as output:
            json.dump(result, output, sort_keys=True)
            output.flush()
            os.fsync(output.fileno())
        os.replace(filename, STATE / target)
        directory = os.open(STATE, os.O_RDONLY | os.O_DIRECTORY)
        try:
            os.fsync(directory)
        finally:
            os.close(directory)
    finally:
        if os.path.lexists(filename):
            os.unlink(filename)


def due(now, previous):
    return not isinstance(previous, int) or previous > now or now - previous >= DAY


def backup():
    env, pin = approved_environment()
    check_restic()
    # Read-only repository open; never initialize or redirect to an alternate target.
    call(["restic", "snapshots", "--json"], env=env, label="repository_unavailable")
    archive = configuration_archive()
    digest = hashlib.sha256(archive).hexdigest()
    result = state_read()
    now = int(time.time())
    if result.get("approval") != pin:
        result = {"approval": pin}
    if result.get("configuration_sha256") != digest or due(now, result.get("configuration_at")):
        call(["restic", "backup", "--stdin", "--stdin-filename", "tor-config.tar",
              "--tag", "tor-config"], env=env, data=archive, label="configuration_backup_failed")
        result.update(configuration_sha256=digest, configuration_at=int(time.time()))
        state_write(result)
        print("TOR_CONFIG_BACKUP_OK")
    # Use the same immutable operator-approved environment for PG as for config.
    # No shell sourcing; same streaming logical snapshot contract as DR-01.
    if due(now, result.get("postgres_at")):
        lock = Path("/run/lock/tor-offsite-backup.lock")
        fd = os.open(lock, os.O_CREAT | os.O_NOFOLLOW | os.O_NONBLOCK | os.O_RDWR, 0o600)
        try:
            info = os.fstat(fd)
            require(stat.S_ISREG(info.st_mode) and info.st_nlink == 1
                    and info.st_uid == info.st_gid == 0
                    and not info.st_mode & 0o077, "unsafe_pg_backup_lock")
            fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
            call(["pg_isready", "-q", "-h", "/var/run/postgresql", "-p", "5432", "-d", "tor"],
                 label="postgres_not_ready")
            call(["restic", "backup", "--stdin-from-command", "--stdin-filename", "tor-pg18.dump",
                  "--tag", "tor-pg18", "--", "/usr/bin/env", "-i",
                  "PATH=/usr/sbin:/usr/bin:/sbin:/bin", "LC_ALL=C",
                  "/usr/sbin/runuser", "-u", "postgres", "--",
                  "/usr/lib/postgresql/18/bin/pg_dump", "--host=/var/run/postgresql",
                  "--port=5432", "--username=postgres", "--dbname=tor", "--format=custom",
                  "--no-owner", "--no-acl"], env=env, timeout=5400, label="postgres_backup_failed")
            result["postgres_at"] = int(time.time())
            state_write(result)
            print("TOR_PG_BACKUP_OK")
        finally:
            os.close(fd)
    print("TOR_BACKUP_SCHEDULED_CHECK_OK")


def main():
    os.umask(0o077)
    require(os.geteuid() == 0 and "GITHUB_ACTIONS" not in os.environ,
            "operator_host_required")
    require(len(sys.argv) == 2 and sys.argv[1] in ("prepare-tools", "backup"),
            "invalid_mode")
    if sys.argv[1] == "prepare-tools":
        prepare_tools()
    else:
        backup()


if __name__ == "__main__":
    try:
        main()
    except Refused as failure:
        print("TOR_MANAGED_BACKUP_BLOCKED " + str(failure), file=sys.stderr)
        sys.exit(1)
    except (OSError, ValueError, UnicodeError, subprocess.SubprocessError):
        # Do not log paths, credentials, subprocess command arguments or raw provider output.
        print("TOR_MANAGED_BACKUP_FAILED", file=sys.stderr)
        sys.exit(1)
