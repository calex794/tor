#!/usr/bin/python3 -I
"""Explicit root-operator staging only. No restart, public access or enforcement.

Run from a reviewed, root-owned immutable checkout. The installed signed
release's existing runtime guard validates before and after the edit.
"""
from __future__ import annotations

import fcntl
import os
from pathlib import Path
import re
import secrets
import stat
import subprocess
import sys
import tempfile

ROOT = Path("/etc/tor")
APP = "tor-app.env"
RUNTIME = "tor-runtime.env"
TOKEN_FILE = ROOT / "tor-rust-metrics.token"
LOCK = Path("/run/lock/tor-one-click-release.lock")
SCRIPTS = Path("/usr/local/libexec/tor-rust-metrics")
UNITS = Path("/etc/systemd/system")
TOKEN = re.compile(rb"[A-Za-z0-9_-]{32,256}")
NAMES = (b"TOR_ADMISSION_MODE", b"TOR_METRICS_TOKEN")
SAFE_ENV = {"PATH": "/usr/sbin:/usr/bin:/sbin:/bin", "LC_ALL": "C", "HOME": "/root"}


class Refused(ValueError):
    pass


def require(condition, reason):
    if not condition:
        raise Refused(reason)


def trusted(path, *, directory=False, mode=None):
    info = path.lstat()
    require(path.resolve(strict=True) == path and info.st_uid == info.st_gid == 0
            and not info.st_mode & 0o022, "unsafe_owner_path")
    require(stat.S_ISDIR(info.st_mode) if directory else
            stat.S_ISREG(info.st_mode) and info.st_nlink == 1, "unsafe_type")
    require(mode is None or stat.S_IMODE(info.st_mode) == mode, "unsafe_mode")
    return info


def parent_chain(path):
    for parent in path.parents:
        trusted(parent, directory=True)


def read_private(path):
    trusted(path, mode=0o600)
    with path.open("rb") as stream:
        raw = stream.read(65537)
    require(0 < len(raw) <= 65536, "env_size")
    return raw


def plan(files, saved_token=None, generate=lambda: secrets.token_hex(32).encode("ascii")):
    """Preserve unrelated assignments/comments byte-for-byte; never duplicate."""
    require(APP in files and set(files) <= {APP, RUNTIME}, "env_inventory")
    locations = {}
    values = {}
    for filename, raw in files.items():
        for i, line in enumerate(raw.split(b"\n")):
            key, sep, value = line.partition(b"=")
            if sep and key in NAMES:
                require(key not in locations, "duplicate_parameter")
                locations[key] = (filename, i)
                values[key] = value
    mode = values.get(NAMES[0], b"off")
    require(mode in (b"off", b"observe"), "enforce_requires_separate_review")
    old_token = values.get(NAMES[1])
    require(old_token is None or TOKEN.fullmatch(old_token), "invalid_existing_token")
    require(saved_token is None or TOKEN.fullmatch(saved_token), "invalid_saved_token")
    require(old_token is None or saved_token is None or old_token == saved_token,
            "credential_mismatch")
    token = old_token or saved_token or generate()
    require(TOKEN.fullmatch(token), "invalid_generated_token")
    result = dict(files)
    # Modify existing locations; put absent settings in the already valid app
    # file. The runtime override pair is never created or replaced wholesale.
    for key, value in ((NAMES[0], b"observe"), (NAMES[1], token)):
        if key in locations:
            filename, index = locations[key]
            lines = result[filename].split(b"\n")
            lines[index] = key + b"=" + value
            result[filename] = b"\n".join(lines)
        else:
            raw = result[APP]
            result[APP] = raw + (b"" if raw.endswith(b"\n") else b"\n") + key + b"=" + value + b"\n"
    require(all(len(raw) <= 65536 for raw in result.values()), "env_size")
    return result, token


def sync_dir(path):
    fd = os.open(path, os.O_DIRECTORY | os.O_RDONLY | os.O_NOFOLLOW)
    try:
        os.fsync(fd)
    finally:
        os.close(fd)


def atomic_write(path, data, mode, *, replace=False):
    trusted(path.parent, directory=True)
    if os.path.lexists(path):
        trusted(path, mode=mode)
        if not replace:
            require(path.read_bytes() == data, "existing_install_differs")
            return
    fd, name = tempfile.mkstemp(prefix=".tor-metrics-", dir=path.parent)
    temporary = Path(name)
    try:
        with os.fdopen(fd, "wb") as out:
            os.fchmod(out.fileno(), mode)
            out.write(data)
            out.flush()
            os.fsync(out.fileno())
        if replace:
            os.replace(temporary, path)
        else:
            # Refuse racing/foreign destinations rather than overwrite them.
            os.link(temporary, path, follow_symlinks=False)
            temporary.unlink()
        sync_dir(path.parent)
    finally:
        temporary.unlink(missing_ok=True)


def runtime_guard():
    base = Path("/opt/tor/releases")
    trusted(base, directory=True)
    parent_chain(base)
    link = Path("/opt/tor/current")
    require(link.is_symlink() and link.lstat().st_uid == 0, "current_release")
    active = link.resolve(strict=True)
    require(active.parent == base and re.fullmatch(r"[a-f0-9]{40}", active.name), "current_release")
    trusted(active, directory=True)
    script = active / "go-live-postgres-vps.sh"
    trusted(script)
    return script


def validate(script):
    result = subprocess.run(
        ["/bin/bash", str(script), "--check-runtime"], env=SAFE_ENV,
        stdin=subprocess.DEVNULL, capture_output=True, timeout=30, check=False,
    )
    require(result.returncode == 0 and b"TOR_RUNTIME_ENV_OK" in result.stdout.splitlines(),
            "runtime_guard_refused")


def install(source):
    trusted(ROOT, directory=True, mode=0o700)
    parent_chain(ROOT)
    script = runtime_guard()
    validate(script)
    paths = {APP: ROOT / APP}
    if os.path.lexists(ROOT / RUNTIME):
        paths[RUNTIME] = ROOT / RUNTIME
    originals = {name: read_private(path) for name, path in paths.items()}
    saved = None
    if os.path.lexists(TOKEN_FILE):
        raw = read_private(TOKEN_FILE)
        require(raw.endswith(b"\n") and TOKEN.fullmatch(raw[:-1]), "invalid_saved_token")
        saved = raw[:-1]
    result, token = plan(originals, saved)
    for path in (SCRIPTS.parent, UNITS):
        parent_chain(path)
        trusted(path, directory=True)
    if not os.path.lexists(SCRIPTS):
        SCRIPTS.mkdir(mode=0o755)
        SCRIPTS.chmod(0o755)
    trusted(SCRIPTS, directory=True, mode=0o755)
    files = (
        (source / "rust-metrics.py", SCRIPTS / "collector.py", 0o755),
        (source / "tor-rust-metrics.service", UNITS / "tor-rust-metrics.service", 0o644),
        (source / "tor-rust-metrics.timer", UNITS / "tor-rust-metrics.timer", 0o644),
    )
    for origin, target, mode in files:
        trusted(origin)
        require(0 < origin.stat().st_size <= 65536, "source_size")
        atomic_write(target, origin.read_bytes(), mode)
    # The observer receives this token only, never the application's DB/S3
    # environment. No token in argv, stdout, service unit or process list.
    atomic_write(TOKEN_FILE, token + b"\n", 0o600)
    checked = subprocess.run(
        ["/usr/bin/systemd-analyze", "verify",
         str(UNITS / "tor-rust-metrics.service"), str(UNITS / "tor-rust-metrics.timer")],
        env=SAFE_ENV, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL, timeout=20, check=False,
    )
    require(checked.returncode == 0, "unit_validation")
    changed = []
    try:
        for name, path in paths.items():
            require(read_private(path) == originals[name], "concurrent_env_edit")
            if result[name] != originals[name]:
                changed.append(name)
                atomic_write(path, result[name], 0o600, replace=True)
        validate(script)
    except (OSError, ValueError, subprocess.SubprocessError):
        for name in reversed(changed):
            atomic_write(paths[name], originals[name], 0o600, replace=True)
        raise
    print("TOR_RUST_METRICS_STAGED admission=observe restart=false timer_started=false", flush=True)


def main():
    try:
        require(os.geteuid() == 0 and sys.argv[1:] == ["--stage"], "root_explicit_stage")
        os.umask(0o077)
        script = Path(__file__).absolute()
        parent_chain(script)
        trusted(script)
        # Match the existing deployment lock; no concurrent activation.
        fd = os.open(LOCK, os.O_CREAT | os.O_RDWR | os.O_NOFOLLOW, 0o600)
        try:
            trusted(LOCK, mode=0o600)
            fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
            install(script.parent)
        finally:
            os.close(fd)
        return 0
    except (Refused, OSError, ValueError, subprocess.SubprocessError):
        # Never expose values, subprocess output or raw exceptions.
        print("TOR_RUST_METRICS_STAGE_REFUSED", file=sys.stderr, flush=True)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
