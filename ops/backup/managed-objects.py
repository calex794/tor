#!/usr/bin/python3 -I
# TOR_MANAGED_BACKUP_V1
"""Scheduled DR-03 copy and verification with a pinned external destination."""
from __future__ import annotations

import hashlib
import importlib.util
import json
import os
from pathlib import Path
import re
import sys
import tempfile
import time
import subprocess
from urllib.parse import urlsplit

# The same signed companion supplies the bounded private-file and state helpers.
SPEC = importlib.util.spec_from_file_location(
    "managed_backup", Path(__file__).with_name("managed-backup.py"))
backup = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(backup)

ROOT = backup.ROOT
CONFIG = ROOT / "offsite-objects.env"
RCLONE = ROOT / "offsite-rclone.conf"
KEYS = ROOT / "offsite-recovery-keys.bundle"
APPROVAL = ROOT / "offsite-objects-approved.sha256"
WORK = Path("/run/tor-dr03")
SCRIPT = Path(__file__).with_name("backup-s3-offsite.sh")
STATE_NAME = "objects-success.json"
HOUR = 3600
DAY = 86400
NAMES = {
    "TOR_DR_PRIMARY_REMOTE", "TOR_DR_OFFSITE_REMOTE", "TOR_DR_RCLONE_CONFIG",
    "TOR_DR_AGE_RECIPIENT", "TOR_DR_SECRET_BUNDLE",
}
BUCKET_NAMES = {
    "TOR_FREE_S3_BUCKET", "TOR_COVER_S3_BUCKET", "TOR_CHAPTER_IMPORT_S3_BUCKET",
    "TOR_PAID_S3_BUCKET",
}
require = backup.require


def parse(raw):
    values = {}
    for line in raw.decode("ascii").splitlines():
        if not line or line.startswith("#"):
            continue
        name, sep, value = line.partition("=")
        require(sep and name in NAMES and name not in values
                and re.fullmatch(r"[A-Za-z0-9_./:-]+", value), "invalid_object_config")
        values[name] = value
    require(set(values) == NAMES, "missing_object_config")
    require(values["TOR_DR_RCLONE_CONFIG"] == str(RCLONE)
            and values["TOR_DR_SECRET_BUNDLE"] == str(KEYS), "invalid_object_paths")
    require(re.fullmatch(r"tor-primary-ro:[a-z0-9][a-z0-9.-]{1,61}[a-z0-9]",
                         values["TOR_DR_PRIMARY_REMOTE"])
            and ".." not in values["TOR_DR_PRIMARY_REMOTE"], "invalid_primary_bucket")
    require(re.fullmatch(r"tor-offsite-crypt:[A-Za-z0-9_-]+(?:/[A-Za-z0-9_.-]+)*",
                         values["TOR_DR_OFFSITE_REMOTE"])
            and ".." not in values["TOR_DR_OFFSITE_REMOTE"], "invalid_object_destination")
    require(re.fullmatch(r"age1[a-z0-9]{35,80}", values["TOR_DR_AGE_RECIPIENT"]),
            "invalid_age_recipient")
    return values


def live_buckets(raws):
    found = {}
    for raw in raws:
        for line in raw.decode("utf-8").splitlines():
            name, sep, value = line.partition("=")
            if name in BUCKET_NAMES:
                require(sep and name not in found and value, "ambiguous_live_bucket")
                found[name] = value
    return set(found.values())


def approved():
    require(all(os.path.lexists(path) for path in (CONFIG, RCLONE, KEYS, APPROVAL)),
            "object_repository_not_approved")
    raw = backup.read_file(CONFIG, 0o600)
    cfg = parse(raw)
    remotes = backup.read_file(RCLONE, 0o600)
    keys = backup.read_file(KEYS, 0o600)
    # Pin the independently checked recipient, both storage identities and
    # exact key inventory. Rotation requires a new approval, never silent egress.
    pin = hashlib.sha256(raw + b"\0" + remotes + b"\0" + keys).hexdigest()
    require(backup.read_file(APPROVAL, 0o600) == (pin + "\n").encode("ascii"),
            "object_repository_approval_changed")
    envs = [backup.read_file(ROOT / "tor-app.env", 0o600)]
    runtime = ROOT / "tor-runtime.env"
    if os.path.lexists(runtime):
        envs.append(backup.read_file(runtime, 0o600))
    primary = cfg["TOR_DR_PRIMARY_REMOTE"].split(":", 1)[1]
    require(live_buckets(envs) == {primary}, "live_bucket_coverage_unproved")
    return cfg, remotes, keys, pin


def check_remotes(cfg, remotes):
    # Fail closed on alias/endpoint reuse and unsafe backing types.
    # This is not a substitute for provider-side IAM and retention tests.
    source = remotes.get("tor-primary-ro", {})
    crypt = remotes.get("tor-offsite-crypt", {})
    alias, sep, path = crypt.get("remote", "").partition(":")
    dest = remotes.get(alias, {})
    bucket = path.split("/", 1)[0]
    primary = cfg["TOR_DR_PRIMARY_REMOTE"].split(":", 1)[1]
    require(source.get("type") == dest.get("type") == "s3"
            and crypt.get("type") == "crypt" and sep and bucket
            and alias not in ("tor-primary-ro", "tor-offsite-crypt")
            and bucket.lower() != primary.lower(), "unsafe_object_remote")
    for remote in (source, dest):
        endpoint = urlsplit(remote.get("endpoint", ""))
        require(remote.get("env_auth", "false").lower() == "false"
                and bool(remote.get("access_key_id")) and bool(remote.get("secret_access_key"))
                and endpoint.scheme == "https" and endpoint.hostname
                and not endpoint.username and not endpoint.password
                and not endpoint.query and not endpoint.fragment
                and endpoint.path in ("", "/")
                and remote.get("no_check_certificate", "false").lower() == "false",
                "unapproved_remote_credentials_or_endpoint")
    require(source["access_key_id"] != dest["access_key_id"]
            and source["secret_access_key"] != dest["secret_access_key"],
            "shared_object_credentials")
    require(bool(crypt.get("password"))
            and crypt.get("filename_encryption", "standard") == "standard"
            and crypt.get("no_data_encryption", "false").lower() == "false",
            "unsafe_crypt_config")


def full_due(now, state, pin):
    at = state.get("verified_at")
    return state.get("approval") != pin or type(at) is not int or at > now or now - at >= DAY


def write_input(path, data):
    with path.open("xb") as stream:
        os.fchmod(stream.fileno(), 0o600)
        stream.write(data)


def objects():
    cfg, remotes, keys, pin = approved()
    state = backup.state_read(STATE_NAME)
    now = int(time.time())
    verify = full_due(now, state, pin)
    if state.get("approval") != pin:
        state = {"approval": pin}
    # systemd's preserved root-only RuntimeDirectory shares the existing
    # DR-03 flock with manual runs. No plaintext key files on persistent disk.
    require(backup.call(["stat", "-f", "-c", "%T", str(WORK)], capture=True,
                        label="object_runtime_check_failed").strip() == b"tmpfs",
            "object_runtime_not_tmpfs")
    require(WORK.resolve(strict=True) == WORK
            and WORK.stat().st_uid == WORK.stat().st_gid == 0
            and WORK.stat().st_mode & 0o777 == 0o700, "unsafe_object_runtime")
    with tempfile.TemporaryDirectory(prefix="input.", dir=WORK) as tmp:
        path = Path(tmp)
        remote_file, key_file = path / "rclone.conf", path / "keys.bundle"
        write_input(remote_file, remotes)
        write_input(key_file, keys)
        # Bind the actual operation to the exact approved input snapshot.
        env = {**backup.SAFE_ENV, **cfg, "TOR_DR_RCLONE_CONFIG": str(remote_file),
               "TOR_DR_SECRET_BUNDLE": str(key_file)}
        parsed = backup.call(["rclone", "--config", str(remote_file), "config", "dump"],
                             capture=True, label="object_remote_config_failed")
        check_remotes(cfg, json.loads(parsed))
        mode = "--managed-verify" if verify else "--managed-copy"
        output = backup.call(["bash", str(SCRIPT), mode], env=env, capture=True,
                             timeout=5 * 3600, label="object_backup_failed")
    finished = int(time.time())
    if verify:
        # Keep the exact recovery selector in private local state for operator
        # custody. Do not log paths, keys or provider output.
        match = re.search(rb"(?m)^TOR_DR03_S3_AND_KEYS_OFFSITE_OK (recovery-keys/"
                          rb"[0-9]{8}T[0-9]{6}Z-[0-9a-f]{16}\.age)$", output)
        require(match, "object_verification_receipt_missing")
        state.update(verified_at=finished, key_archive=match.group(1).decode("ascii"))
    else:
        require(b"TOR_DR03_S3_COPY_OK" in output.splitlines(),
                "object_copy_receipt_missing")
    state.update(copied_at=finished)
    backup.state_write(state, STATE_NAME)
    if verify:
        print("TOR_OBJECTS_AND_KEYS_VERIFIED")
    print("TOR_OBJECTS_COPY_OK")


def component(now, state, pin, field, limit):
    if not state:
        return "STALE"
    if state.get("approval") != pin:
        return "BLOCKED"
    at = state.get(field)
    if type(at) is not int or at > now:
        return "STALE"
    return "OK" if now - at <= limit else "STALE"


def status():
    # Local last-success evidence only. No provider, network or DB calls.
    now = int(time.time())
    rows = []
    for authorize, filename, fields in (
        (lambda: backup.approved_environment()[1], "last-success.json",
         (("CONFIG", "configuration_at", 26 * HOUR), ("POSTGRES", "postgres_at", 26 * HOUR))),
        (lambda: approved()[3], STATE_NAME,
         (("S3_COPY", "copied_at", 2 * HOUR), ("S3_VERIFY", "verified_at", 26 * HOUR))),
    ):
        try:
            pin = authorize()
            state = backup.state_read(filename)
            group = [(name, component(now, state, pin, field, limit))
                     for name, field, limit in fields]
            if filename == "last-success.json" and group[0][1] == "OK":
                current = hashlib.sha256(backup.configuration_archive()).hexdigest()
                if current != state.get("configuration_sha256"):
                    group[0] = ("CONFIG", "STALE")
            rows.extend(group)
        except (OSError, ValueError, UnicodeError):
            rows.extend((name, "BLOCKED") for name, _, _ in fields)
    for name, value in rows:
        print(name + "=" + value)
    print("LOCAL_EVIDENCE_ONLY remote_restore_not_proved")
    return 0 if all(value == "OK" for _, value in rows) else 1


def main():
    os.umask(0o077)
    require(os.geteuid() == 0 and "GITHUB_ACTIONS" not in os.environ,
            "operator_host_required")
    require(len(sys.argv) == 2 and sys.argv[1] in ("backup", "status"), "invalid_mode")
    if sys.argv[1] == "status":
        return status()
    objects()
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except backup.Refused as failure:
        print("TOR_MANAGED_OBJECTS_BLOCKED " + str(failure), file=sys.stderr)
        sys.exit(1)
    except (OSError, ValueError, UnicodeError, TypeError, AttributeError, subprocess.SubprocessError):
        print("TOR_MANAGED_OBJECTS_FAILED", file=sys.stderr)
        sys.exit(1)
