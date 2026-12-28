#!/usr/bin/python3 -I
"""Install only fixed signed companion files; no secret creation or DB reconfiguration."""
from pathlib import Path
import os
import stat
import subprocess
import tempfile

LIB = Path("/usr/local/libexec/tor-managed-backup")
UNITS = Path("/etc/systemd/system")
MARKER = b"# TOR_MANAGED_BACKUP_V1\n"
FILES = {
    "managed-backup.py": (LIB / "managed-backup.py", 0o644),
    "tor-managed-backup-tools.service": (UNITS / "tor-managed-backup-tools.service", 0o644),
    "tor-managed-backup.service": (UNITS / "tor-managed-backup.service", 0o644),
    "tor-managed-backup.timer": (UNITS / "tor-managed-backup.timer", 0o644),
    "backup-s3-offsite.sh": (LIB / "backup-s3-offsite.sh", 0o644),
    "managed-objects.py": (LIB / "managed-objects.py", 0o644),
    "tor-managed-objects.service": (UNITS / "tor-managed-objects.service", 0o644),
    "tor-managed-objects.timer": (UNITS / "tor-managed-objects.timer", 0o644),
    "managed-pitr.py": (LIB / "managed-pitr.py", 0o644),
    "check-pgbackrest-archive-health.py": (LIB / "check-pgbackrest-archive-health.py", 0o644),
    "tor-managed-pitr.service": (UNITS / "tor-managed-pitr.service", 0o644),
    "tor-managed-pitr.timer": (UNITS / "tor-managed-pitr.timer", 0o644),
    "tor-managed-pitr-health.service": (UNITS / "tor-managed-pitr-health.service", 0o644),
    "tor-managed-pitr-health.timer": (UNITS / "tor-managed-pitr-health.timer", 0o644),
    "managed-alerts.py": (LIB / "managed-alerts.py", 0o644),
    "tor-managed-backup-alerts.service": (UNITS / "tor-managed-backup-alerts.service", 0o644),
    "tor-managed-backup-alerts.timer": (UNITS / "tor-managed-backup-alerts.timer", 0o644),
    "managed-release.py": (LIB / "managed-release.py", 0o644),
    "tor-managed-release-backup.service": (UNITS / "tor-managed-release-backup.service", 0o644),
    "tor-managed-release-backup.timer": (UNITS / "tor-managed-release-backup.timer", 0o644),
}
ENV = {"PATH": "/usr/sbin:/usr/bin:/sbin:/bin", "LC_ALL": "C", "HOME": "/root"}


def trusted(path, directory=False):
    info = path.lstat()
    if (path.resolve(strict=True) != path or info.st_uid != info.st_gid
            or info.st_uid != 0 or info.st_mode & 0o022
            or not (stat.S_ISDIR(info.st_mode) if directory else
                    stat.S_ISREG(info.st_mode) and info.st_nlink == 1)):
        raise ValueError("untrusted_path")


def directory(path):
    for parent in reversed(path.parents):
        trusted(parent, True)
    if not os.path.lexists(path):
        path.mkdir(mode=0o755)
    trusted(path, True)


def publish(path, data, mode):
    if os.path.lexists(path):
        trusted(path)
        old = path.read_bytes()
        if old == data:
            if stat.S_IMODE(path.stat().st_mode) != mode:
                raise ValueError("unexpected_permissions")
            return
        if MARKER not in old.splitlines(keepends=True)[:3]:
            raise ValueError("unmanaged_file")
    fd, tmp = tempfile.mkstemp(prefix=".tor-backup-", dir=path.parent)
    try:
        with os.fdopen(fd, "wb") as stream:
            os.fchmod(stream.fileno(), mode)
            stream.write(data)
            stream.flush()
            os.fsync(stream.fileno())
        os.replace(tmp, path)
        fd = os.open(path.parent, os.O_RDONLY | os.O_DIRECTORY)
        try:
            os.fsync(fd)
        finally:
            os.close(fd)
    finally:
        if os.path.lexists(tmp):
            os.unlink(tmp)


def command(*args):
    subprocess.run(args, env=ENV, check=True, timeout=30,
                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def provision(payloads):
    try:
        if os.geteuid() != 0 or set(payloads) != set(FILES):
            raise ValueError("invalid_payload")
        if any(MARKER not in data.splitlines(keepends=True)[:3] for data in payloads.values()):
            raise ValueError("invalid_marker")
        # Never create a second automatic PG timer on an adopted manual installation.
        if any(os.path.lexists(UNITS / name) for name in
               ("tor-offsite-backup.service", "tor-offsite-backup.timer")):
            raise ValueError("legacy_backup_review_required")
        # /usr/local/libexec may not exist on a fresh Debian/Ubuntu installation.
        directory(LIB.parent)
        directory(LIB)
        directory(UNITS)
        # Preflight existing files before publishing any new version.
        for path, mode in FILES.values():
            if os.path.lexists(path):
                trusted(path)
                if (stat.S_IMODE(path.stat().st_mode) != mode
                        or MARKER not in path.read_bytes().splitlines(keepends=True)[:3]):
                    raise ValueError("unmanaged_file")
        for name, (path, mode) in FILES.items():
            publish(path, payloads[name], mode)
        command("systemd-analyze", "verify", str(UNITS / "tor-managed-backup.timer"),
                str(UNITS / "tor-managed-backup.service"),
                str(UNITS / "tor-managed-backup-tools.service"),
                str(UNITS / "tor-managed-objects.service"),
                str(UNITS / "tor-managed-objects.timer"),
                str(UNITS / "tor-managed-pitr.service"),
                str(UNITS / "tor-managed-pitr.timer"),
                str(UNITS / "tor-managed-pitr-health.service"),
                str(UNITS / "tor-managed-pitr-health.timer"),
                str(UNITS / "tor-managed-backup-alerts.service"),
                str(UNITS / "tor-managed-backup-alerts.timer"),
                str(UNITS / "tor-managed-release-backup.service"),
                str(UNITS / "tor-managed-release-backup.timer"))
        command("systemctl", "daemon-reload")
        command("systemctl", "enable", "--now", "tor-managed-backup.timer")
        command("systemctl", "is-active", "--quiet", "tor-managed-backup.timer")
        command("systemctl", "enable", "--now", "tor-managed-objects.timer")
        command("systemctl", "is-active", "--quiet", "tor-managed-objects.timer")
        for timer in ("tor-managed-pitr.timer", "tor-managed-pitr-health.timer",
                      "tor-managed-backup-alerts.timer", "tor-managed-release-backup.timer"):
            command("systemctl", "enable", "--now", timer)
            command("systemctl", "is-active", "--quiet", timer)
        print("TOR_BACKUP_TIMER_PROVISIONED external_backup_not_yet_proved")
        return 0
    except (OSError, ValueError, subprocess.SubprocessError):
        print("TOR_BACKUP_PROVISION_INCOMPLETE")
        return 1
