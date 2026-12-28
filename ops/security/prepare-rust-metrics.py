#!/usr/bin/python3 -I
"""Prepare private Rust metrics, never restart web or enable enforcement.

The explicit operator CLI retains its narrow staging semantics. Normal signed
V2 activation may call prepare_signed() with its embedded, signed payload
under the already-held global release lock. Both old and new runtime guards
must accept the proposed configuration.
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


def plan(files, saved_token=None, generate=lambda: secrets.token_hex(32).encode("ascii"),
         *, automatic=False):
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
    mode = values.get(NAMES[0], b"observe" if automatic else b"off")
    require(mode in ((b"off", b"observe", b"enforce") if automatic else
                     (b"off", b"observe")), "enforce_requires_separate_review")
    target_mode = mode if automatic else b"observe"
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
    for key, value in ((NAMES[0], target_mode), (NAMES[1], token)):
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
        if path.read_bytes() == data:
            return
        require(replace, "existing_install_differs")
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


def bounded_existing(path, mode):
    if not os.path.lexists(path):
        return None
    trusted(path, mode=mode)
    with path.open("rb") as stream:
        raw = stream.read(65537)
    require(len(raw) <= 65536, "existing_file_size")
    return raw


def install(source, *, automatic=False, candidate=None):
    trusted(ROOT, directory=True, mode=0o700)
    parent_chain(ROOT)
    script = runtime_guard()
    validate(script)
    if automatic:
        require(candidate is not None, "candidate_required")
        trusted(candidate)
        parent_chain(candidate)
        require(candidate.name == "go-live-postgres-vps.sh"
                and candidate.parent.parent == Path("/opt/tor/releases")
                and re.fullmatch(r"[a-f0-9]{40}", candidate.parent.name),
                "candidate_path")
        validate(candidate)
    else:
        require(candidate is None, "unexpected_candidate")
    paths = {APP: ROOT / APP}
    if os.path.lexists(ROOT / RUNTIME):
        paths[RUNTIME] = ROOT / RUNTIME
    originals = {name: read_private(path) for name, path in paths.items()}
    saved = None
    if os.path.lexists(TOKEN_FILE):
        raw = read_private(TOKEN_FILE)
        require(raw.endswith(b"\n") and TOKEN.fullmatch(raw[:-1]), "invalid_saved_token")
        saved = raw[:-1]
    result, token = plan(originals, saved, automatic=automatic)
    # The companion may not have been installed on a new VPS yet.
    parent_chain(SCRIPTS.parent)
    if not os.path.lexists(SCRIPTS.parent):
        SCRIPTS.parent.mkdir(mode=0o755)
        SCRIPTS.parent.chmod(0o755)
    trusted(SCRIPTS.parent, directory=True)
    parent_chain(UNITS)
    trusted(UNITS, directory=True)
    if not os.path.lexists(SCRIPTS):
        SCRIPTS.mkdir(mode=0o755)
        SCRIPTS.chmod(0o755)
    trusted(SCRIPTS, directory=True, mode=0o755)
    files = (
        (source / "rust-metrics.py", SCRIPTS / "collector.py", 0o755),
        (source / "tor-rust-metrics.service", UNITS / "tor-rust-metrics.service", 0o644),
        (source / "tor-rust-metrics.timer", UNITS / "tor-rust-metrics.timer", 0o644),
    )
    writes = []
    # Preflight the full inventory before mutating any files. Only the three
    # fixed managed installation paths may receive signed replacement bytes.
    for origin, target, mode in files:
        trusted(origin)
        require(0 < origin.stat().st_size <= 65536, "source_size")
        data = origin.read_bytes()
        prior = bounded_existing(target, mode)
        require(automatic or prior is None or prior == data, "existing_install_differs")
        writes.append((target, data, mode, prior))
    writes.append((TOKEN_FILE, token + b"\n", 0o600,
                   bounded_existing(TOKEN_FILE, 0o600)))
    require(saved is None or saved == token, "credential_mismatch")
    for name, path in paths.items():
        writes.append((path, result[name], 0o600, originals[name]))
    changed = []
    try:
        # Publish signed unit/collector files and the one-purpose token first.
        # Do not mutate the web environment until unit verification succeeds.
        for path, data, mode, prior in writes[:4]:
            require(bounded_existing(path, mode) == prior, "concurrent_install_edit")
            if prior != data:
                changed.append((path, data, mode, prior))
                atomic_write(path, data, mode, replace=prior is not None)
        checked = subprocess.run(
            ["/usr/bin/systemd-analyze", "verify",
             str(UNITS / "tor-rust-metrics.service"), str(UNITS / "tor-rust-metrics.timer")],
            env=SAFE_ENV, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL, timeout=20, check=False,
        )
        require(checked.returncode == 0, "unit_validation")
        for path, data, mode, prior in writes[4:]:
            require(read_private(path) == prior, "concurrent_env_edit")
            if prior != data:
                changed.append((path, data, mode, prior))
                atomic_write(path, data, mode, replace=True)
        validate(script)
        if automatic:
            validate(candidate)
    except (OSError, ValueError, subprocess.SubprocessError):
        # Restore only files we changed, not an operator's racing edit.
        # A failed restore is separately refused; the signed shell must
        # validate the runtime environment again before web cutover.
        failed = False
        for path, data, mode, prior in reversed(changed):
            try:
                current = bounded_existing(path, mode)
                if current == prior:
                    continue
                require(current == data, "concurrent_restore_edit")
                if prior is None:
                    path.unlink()
                    sync_dir(path.parent)
                else:
                    atomic_write(path, prior, mode, replace=True)
            except (OSError, ValueError):
                failed = True
        require(not failed, "restore_failed")
        raise
    if automatic:
        print("TOR_RUST_METRICS_AUTO_PREPARED", flush=True)
    else:
        print("TOR_RUST_METRICS_STAGED admission=observe restart=false timer_started=false", flush=True)


def prepare_signed(payloads, candidate):
    """Only invoked by the normal signed activation's embedded Python.

    There is no new privileged executable, sudo rule, or deployment-supplied
    archive. The parent executor holds the global lock throughout activation.
    """
    try:
        require(os.geteuid() == 0 and os.environ.get("TOR_RELEASE_SIGNED_V2") == "1",
                "signed_normal_activation")
        os.umask(0o077)
        trusted(LOCK, mode=0o600)
        fd = os.open(LOCK, os.O_RDWR | os.O_NOFOLLOW)
        try:
            try:
                fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except BlockingIOError:
                pass
            else:
                raise Refused("release_lock_not_held")
        finally:
            os.close(fd)
        require(set(payloads) == {"rust-metrics.py", "tor-rust-metrics.service",
                                  "tor-rust-metrics.timer"}, "signed_payload_inventory")
        with tempfile.TemporaryDirectory(prefix=".tor-signed-metrics-", dir="/root") as temp:
            source = Path(temp)
            for name, data in payloads.items():
                require(isinstance(data, bytes) and 0 < len(data) <= 65536, "source_size")
                path = source / name
                with path.open("xb") as out:
                    out.write(data)
            install(source, automatic=True, candidate=Path(candidate))
        return 0
    except (Refused, OSError, ValueError, subprocess.SubprocessError):
        print("TOR_RUST_METRICS_AUTO_PREPARE_REFUSED", file=sys.stderr, flush=True)
        return 2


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
