#!/usr/bin/python3 -I
# TOR_MANAGED_BACKUP_V1
"""Archive committed signed V2 release bytes, never execute a release or prune."""
from __future__ import annotations

import hashlib
import importlib.util
import json
import os
from pathlib import Path
import re
import shutil
import stat
import subprocess
import sys
import tempfile
import time

SPEC = importlib.util.spec_from_file_location(
    "managed_backup", Path(__file__).with_name("managed-backup.py"))
backup = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(backup)

MODULES = Path("/usr/local/lib/tor-release-v2")
SIGNERS = backup.ROOT / "tor-release-allowed-signers"
STATE = "release-success.json"
WORK = backup.STATE / "release-stage"
CACHE = "/run/tor-managed-release-backup/cache"
SHA = re.compile(r"[0-9a-f]{40}")
DIGEST = re.compile(r"[0-9a-f]{64}")
TAG = "tor-release"
STALE_SECONDS = 35 * 60
MIN_FREE_BYTES = 256 * 1024 * 1024
require = backup.require


def trusted(path, directory=False):
    info = path.lstat()
    require(path.resolve(strict=True) == path and info.st_uid == info.st_gid == 0
            and not info.st_mode & 0o022
            and (stat.S_ISDIR(info.st_mode) if directory else
                 stat.S_ISREG(info.st_mode) and info.st_nlink == 1),
            "unsafe_release_path")
    return info


def modules():
    # Reuse the installed release protocol, not arbitrary modules from
    # the current checkout or files from an unverified archive.
    sys.dont_write_bytecode = True
    for path in (*MODULES.parents, MODULES):
        trusted(path, True)
    for path in MODULES.iterdir():
        trusted(path)
    if str(MODULES) not in sys.path:
        sys.path.insert(0, str(MODULES))
    import release_executor_v2 as executor
    import coordinated_release as coordinated
    import release_bundle_v2 as bundle
    return executor, coordinated, bundle


def observed():
    executor, coordinated, bundle = modules()
    # Read a coherent committed pointer only. Do not retain the release lock
    # during large local copies, verification, or any offsite network I/O.
    with executor.release_lock():
        journal = coordinated.Journal()
        require(journal.path.is_file(), "committed_release_missing")
        record = journal.load()
        store = executor.AppStore()
        current = store.current()
        require(record is not None and record.state == "committed"
                and record.phase == "verify" and record.candidate == current
                and record.mode in ("normal", "outage"), "committed_release_missing")
        require(bool(SHA.fullmatch(current)), "invalid_release_identity")
        source = store.release(current)
        for directory in (*source.parents, source):
            trusted(directory, True)
        require(set(p.name for p in source.iterdir()) == set(bundle.FILES),
                "release_inventory_mismatch")
        sizes = {}
        for name in bundle.FILES:
            info = trusted(source / name)
            require(0 < info.st_size <= bundle.LIMITS[name], "release_size_invalid")
            sizes[name] = info.st_size
        with bundle.open_directory(source) as fd:
            manifest = bundle.read_small(fd, bundle.MANIFEST)
        signers = backup.read_file(SIGNERS, 0o644)
        receipt = {"schema": 1, "format": "v2", "sha": current,
                   "manifest_sha256": hashlib.sha256(manifest).hexdigest(),
                   "signers_sha256": hashlib.sha256(signers).hexdigest()}
    return source, bundle, receipt, signers, sum(sizes.values())


def filename(receipt):
    return "tor-release-" + receipt["sha"] + ".tar"


def tags(receipt):
    return [TAG, "release-" + receipt["sha"], "manifest-" + receipt["manifest_sha256"],
            "signers-" + receipt["signers_sha256"]]


def catalog(env):
    raw = backup.call(["restic", "snapshots", "--json", "--tag", TAG], env=env,
                      capture=True, timeout=120, label="release_catalog_unavailable")
    rows = json.loads(raw)
    require(isinstance(rows, list) and all(isinstance(row, dict) for row in rows),
            "invalid_release_catalog")
    return rows


def matching(rows, receipt):
    # A tag is metadata, not content proof. Only a snapshot produced by a
    # successful verified local archive run and read back by ID is accepted.
    expected = set(tags(receipt))
    path = "/" + filename(receipt)
    return {row["id"] for row in rows
            if isinstance(row.get("id"), str) and DIGEST.fullmatch(row["id"])
            and isinstance(row.get("tags"), list) and set(row["tags"]) == expected
            and row.get("paths") in ([path], [path[1:]])}


def new_snapshot(raw, before, after, receipt):
    # Restic's successful JSON summary identifies the newly created snapshot.
    # A simultaneous upload by another host is not our backup receipt.
    messages = [json.loads(line) for line in raw.splitlines() if line.strip()]
    require(bool(messages) and all(isinstance(msg, dict) for msg in messages)
            and messages[-1].get("message_type") == "summary",
            "release_backup_summary_missing")
    summaries = [msg for msg in messages if msg.get("message_type") == "summary"]
    identifier = messages[-1].get("snapshot_id")
    require(len(summaries) == 1 and isinstance(identifier, str)
            and re.fullmatch(r"[0-9a-f]{8,64}", identifier)
            and not messages[-1].get("dry_run", False), "release_backup_summary_invalid")
    found = {item for item in matching(after, receipt) - matching(before, receipt)
             if item.startswith(identifier)}
    require(len(found) == 1, "release_snapshot_receipt_missing_or_ambiguous")
    return next(iter(found))


def previous_snapshot(state, pin, receipt, rows):
    if state.get("approval") != pin or state.get("receipt") != receipt:
        return None
    candidate = state.get("snapshot")
    return candidate if isinstance(candidate, str) and candidate in matching(rows, receipt) else None


def make_work():
    trusted(backup.STATE, True)
    require(stat.S_IMODE(backup.STATE.stat().st_mode) == 0o700, "unsafe_backup_state")
    WORK.mkdir(mode=0o700, exist_ok=True)
    require(stat.S_IMODE(trusted(WORK, True).st_mode) == 0o700, "unsafe_release_stage")


def reserve(total):
    disk = shutil.disk_usage(WORK)
    require(disk.free - total >= max(MIN_FREE_BYTES, disk.total // 4),
            "release_stage_low_disk")


def write(path, data):
    with path.open("xb") as stream:
        os.fchmod(stream.fileno(), 0o600)
        stream.write(data)


def snapshot_archive(env, pin, source, bundle, receipt, signers, total, before):
    make_work()
    reserve(total)
    # Runtime copy is bounded and private. If retention removes the source
    # concurrently, stage/verify fails and the next tick retries.
    with tempfile.TemporaryDirectory(prefix="release-", dir=WORK) as tmp:
        stage = Path(tmp)
        signer = stage / "allowed_signers"
        write(signer, signers)
        bundle.stage(source, stage / "release-files", receipt["sha"], signer)
        staged = stage / "release-files"
        with bundle.open_directory(staged) as fd:
            manifest = bundle.read_small(fd, bundle.MANIFEST)
        require(hashlib.sha256(manifest).hexdigest() == receipt["manifest_sha256"],
                "release_manifest_changed")
        require(hashlib.sha256(signers).hexdigest() == receipt["signers_sha256"],
                "release_signers_changed")
        write(stage / "receipt.json", (json.dumps(receipt, sort_keys=True) + "\n").encode())
        # Preserve the verifier version alongside the archive, but recovery
        # must trust its independently retained counterpart, not this copy.
        tool = MODULES / "release_bundle_v2.py"
        trusted(tool)
        write(stage / "release_bundle_v2.py", backup.read_file(tool, 0o600))
        require(backup.approved_environment()[1] == pin, "release_repository_changed")
        args = ["restic", "backup", "--json", "--stdin-from-command",
                "--stdin-filename", filename(receipt)]
        for tag in tags(receipt):
            args.extend(("--tag", tag))
        args.extend(("--", "/usr/bin/env", "-i", "PATH=/usr/bin:/bin", "LC_ALL=C",
                     "/usr/bin/tar", "--sort=name", "--mtime=@0", "--numeric-owner",
                     "--owner=0", "--group=0", "-C", str(stage), "-cf", "-",
                     "release-files", "allowed_signers", "receipt.json", "release_bundle_v2.py"))
        # No shell pipeline: restic refuses a nonzero tar exit. A complete
        # archive goes straight into the approved encrypted repository.
        summary = backup.call(args, env=env, capture=True, timeout=5400,
                              label="release_backup_failed")
    require(backup.approved_environment()[1] == pin, "release_repository_changed")
    return new_snapshot(summary, before, catalog(env), receipt)


def archive():
    env, pin = backup.approved_environment()
    env = {**env, "RESTIC_CACHE_DIR": CACHE}
    backup.check_restic()
    source, bundle, receipt, signers, total = observed()
    state = backup.state_read(STATE)
    rows = catalog(env)
    identifier = previous_snapshot(state, pin, receipt, rows)
    if identifier is None:
        identifier = snapshot_archive(env, pin, source, bundle, receipt, signers, total, rows)
    require(backup.approved_environment()[1] == pin, "release_repository_changed")
    backup.state_write({"approval": pin, "receipt": receipt, "snapshot": identifier,
                        "checked_at": int(time.time())}, STATE)
    print("TOR_RELEASE_OFFSITE_OK")


def status():
    # No provider call here; compare the last local catalog receipt against
    # the current committed identity. A newer deployment is STALE at once.
    value = "BLOCKED"
    try:
        _, pin = backup.approved_environment()
        _, _, receipt, _, _ = observed()
        state = backup.state_read(STATE)
        at = state.get("checked_at")
        now = int(time.time())
        if not state:
            value = "STALE"
        elif state.get("approval") == pin:
            value = ("OK" if state.get("receipt") == receipt
                     and isinstance(state.get("snapshot"), str)
                     and DIGEST.fullmatch(state["snapshot"])
                     and type(at) is int and 0 <= now - at <= STALE_SECONDS else "STALE")
    except (OSError, ValueError, TypeError, KeyError, AttributeError, ImportError,
            subprocess.SubprocessError):
        pass
    print("RELEASE=" + value)
    print("LOCAL_EVIDENCE_ONLY remote_restore_not_proved")
    return 0 if value == "OK" else 1


def main():
    os.umask(0o077)
    require(os.geteuid() == 0 and "GITHUB_ACTIONS" not in os.environ,
            "operator_host_required")
    require(len(sys.argv) == 2 and sys.argv[1] in ("backup", "status"), "invalid_mode")
    if sys.argv[1] == "status":
        return status()
    archive()
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except backup.Refused as failure:
        print("TOR_MANAGED_RELEASE_BACKUP_BLOCKED " + str(failure), file=sys.stderr)
        sys.exit(1)
    except (OSError, ValueError, TypeError, KeyError, AttributeError, ImportError,
            subprocess.SubprocessError):
        print("TOR_MANAGED_RELEASE_BACKUP_FAILED", file=sys.stderr)
        sys.exit(1)
